//! Broken input: every reader gets data that is almost right, broken at random places. None may panic, run for
//! long, or call something good that was changed.
//!
//! A normal test run feeds each reader a few inputs from fixed seeds. The long run:
//!
//! ```text
//! FUZZ_CORPUS=dir cargo test -p azlin-mail-crypt --features gnupg gnupg_writes_a_corpus -- --ignored
//! FUZZ_CORPUS=dir FUZZ_SECS=600 FUZZ_JOBS=2 cargo test --release -p azlin-mail-crypt the_long_run -- --ignored --nocapture
//! ```
//!
//! The corpus is optional: files named `<reader>-<anything>`, and `me.sec`, the secret key that opens them.

use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use azul_crypto::rng::OsRng;
use pgp::packet::PacketTrait;

use super::*;
use crate::{
    armor::{self, Kind},
    autocrypt, custody, inline, keybook,
    keybook::KeyBook,
    mime::Entity,
    protect,
    read::{self, OwnKeys, Reader},
    recovery, wkd,
    write::Writer,
};

const T: i64 = 1_790_000_000;
/// When everything is read: later than the corpus was made.
const NOW: i64 = 1_900_000_000;
/// A case that takes longer is a finding.
const SLOW: Duration = Duration::from_secs(20);

/// Random numbers that are the same for the same seed (SplitMix64).
struct Rand(u64);

impl Rand {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number below `end`; 0 for 0.
    fn below(&mut self, end: usize) -> usize {
        usize::try_from(self.next() % (end.max(1) as u64)).unwrap()
    }

    fn range(&mut self, len: usize) -> Range {
        let start = self.below(len + 1);
        let most = [4, 64, 4096][self.below(3)];
        (start, (start + self.below(most) + 1).min(len))
    }
}

type Range = (usize, usize);

static WORDS: [&[u8]; 22] = [
    b"-----BEGIN PGP MESSAGE-----\r\n",
    b"-----END PGP MESSAGE-----\r\n",
    b"-----BEGIN PGP SIGNED MESSAGE-----\r\nHash: SHA512\r\n\r\n",
    b"-----BEGIN PGP SIGNATURE-----\r\n\r\n",
    b"-----BEGIN PGP PUBLIC KEY BLOCK-----\r\n\r\n",
    b"\r\n\r\n",
    b"\r\n",
    b"\n",
    b"- ",
    b"--",
    b"=",
    b"; boundary=\"b\"",
    b"Content-Type: multipart/mixed; boundary=b\r\n",
    b"Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n",
    b"Content-Type: message/rfc822\r\n",
    b"Content-Transfer-Encoding: base64\r\n",
    b"From: x@example.org\r\n",
    b"HP-Outer: Subject: ...\r\n",
    b"Autocrypt: addr=ada@example.org; keydata=AAAA\r\n",
    b"\"",
    b"(",
    b"\0",
];

/// `seed`, broken in one to five places; one of twelve stays whole.
fn broken(seeds: &[Vec<u8>], r: &mut Rand) -> Vec<u8> {
    let mut data = seeds[r.below(seeds.len())].clone();
    if r.below(12) == 0 {
        return data;
    }
    for _ in 0..=r.below(5) {
        let at = r.below(data.len());
        let (from, to) = r.range(data.len());
        match r.below(12) {
            0 | 1 if !data.is_empty() => data[at] ^= 1 << r.below(8),
            2 if !data.is_empty() => data[at] = r.next() as u8,
            3 if !data.is_empty() => data[at] = [0, 1, 0x7f, 0x80, 0xbf, 0xc0, 0xdf, 0xe0, 0xfe, 0xff][r.below(10)],
            4 => drop(data.drain(from..to)),
            5 => {
                let copy = data[from..to].to_vec();
                data.splice(at..at, copy);
            }
            6 => {
                let new: Vec<u8> = (0..=r.below(24)).map(|_| r.next() as u8).collect();
                data.splice(at..at, new);
            }
            7 => {
                let other = &seeds[r.below(seeds.len())];
                let (a, b) = r.range(other.len());
                data.splice(from..to, other[a..b].to_vec());
            }
            8 => data.truncate(at),
            // A length that lies.
            9 => {
                let big: &[u8] =
                    [&[0xff, 0xff, 0xff, 0xff][..], &[0x7f, 0xff, 0xff, 0xff], &[0, 0], &[0x80, 0, 0, 0], &[0xff, 0, 0, 0, 1]][r.below(5)];
                for (byte, new) in data.iter_mut().skip(at).zip(big) {
                    *byte = *new;
                }
            }
            10 => drop(data.splice(at..at, WORDS[r.below(WORDS.len())].iter().copied())),
            // Whole packets left out, doubled or moved.
            _ => {
                let ranges: Vec<_> =
                    packets::frame(&data, &Limits::default()).map(|all| all.into_iter().map(|p| p.range).collect()).unwrap_or_default();
                if ranges.len() > 1 {
                    let mut order: Vec<usize> = (0..ranges.len()).collect();
                    let (a, b) = (r.below(order.len()), r.below(order.len()));
                    match r.below(3) {
                        0 => drop(order.remove(a)),
                        1 => order.insert(b, a),
                        _ => order.swap(a, b),
                    }
                    data = order.into_iter().flat_map(|n| data[ranges[n].clone()].to_vec()).collect();
                }
            }
        }
    }
    data.truncate(1 << 20);
    data
}

/// What the readers work with.
struct Bench {
    me: SecretKey,
    ada: SecretKey,
    book: KeyBook,
    /// Ada's key and those of the corpus.
    known: Vec<Cert>,
    limits: Limits,
    /// A session key, and its packet for `me`.
    session: Vec<u8>,
    session_packet: Vec<u8>,
}

struct Own<'a>(&'a SecretKey);

impl OwnKeys for Own<'_> {
    fn with_ids(&self, ids: &[KeyId]) -> Result<Vec<Fingerprint>, Error> {
        Ok(ids.iter().filter(|id| self.0.cert.has_id(**id)).take(1).map(|_| self.0.cert.fingerprint.clone()).collect())
    }
    fn all(&self) -> Result<Vec<Fingerprint>, Error> {
        Ok(vec![self.0.cert.fingerprint.clone()])
    }
    fn open(&self, _: &Fingerprint) -> Result<SecretKey, Error> {
        Ok(SecretKey { cert: self.0.cert.clone(), secret: self.0.secret.duplicate() })
    }
}

impl Certs for Bench {
    fn with_id(&self, id: KeyId) -> Vec<Cert> {
        self.known.iter().filter(|cert| cert.has_id(id)).take(4).cloned().collect()
    }
}

/// Every text that was signed, by Ada and by the keys of the corpus. A good signature over anything else is a
/// finding.
pub(super) static SIGNED: [&str; 2] =
    ["The plan stands.\r\nSee you at eight.\r\n", "Content-Type: text/plain; charset=utf-8\r\n\r\nThe plan stands.\r\n"];
const PASSPHRASE: &str = "fuzz";
const MAIL: &str = "From: Ada <ada@example.org>\r\nTo: me@example.org, Ben <ben@example.net>\r\nSubject: The plan\r\nMessage-ID: <1@example.org>\r\nDate: Mon, 21 Sep 2026 12:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\nThe plan stands.\r\n";

impl Bench {
    fn new(corpus: Option<&PathBuf>) -> Bench {
        // The costs of a passphrase have a test of their own; here they would only take the time.
        let limits = Limits { s2k_bytes: 1 << 20, s2k_memory_kib: 1 << 10, ..Limits::default() };
        let new = |id: &str| Rpgp.create(&NewKey { user_id: id.into(), created: T, expires: None }, &mut OsRng).unwrap();
        let kept = corpus.and_then(|dir| std::fs::read(dir.join("me.sec")).ok());
        let me = kept.map_or_else(|| new("Me <me@example.org>"), |file| recovery::import(&file, None, &Rpgp, &Limits::default()).unwrap().remove(0));
        let ada = new("Ada <ada@example.org>");
        let mut book = KeyBook::default();
        book.offer("ada@example.org", &ada.cert, keybook::Source::Import, T, &Rpgp, &limits).unwrap();
        let mut known = vec![ada.cert.clone()];
        for file in files(corpus, "public") {
            known.extend(Rpgp.public_keys(&file, &limits).unwrap_or_default());
        }
        let session = vec![7u8; 32];
        let judged = read_cert(&me.cert).unwrap();
        let packet = PublicKeyEncryptedSessionKey::from_session_key_v3(
            &mut Source::new(&mut OsRng),
            &session.clone().into(),
            SymmetricKeyAlgorithm::AES256,
            &judged.key.public_subkeys[0].key,
            false,
        )
        .unwrap();
        let mut session_packet = Vec::new();
        packet.to_writer_with_header(&mut session_packet).unwrap();
        Bench { me, ada, book, known, limits, session, session_packet }
    }

    /// `inside` properly encrypted to `me`, whatever it is.
    fn sealed(&self, inside: &[u8]) -> Vec<u8> {
        let mut out = self.session_packet.clone();
        let data = SymmetricKeyAlgorithm::AES256.encrypt_protected(&mut Source::new(&mut OsRng), &self.session, inside).unwrap();
        out.extend_from_slice(&[0xd2, 0xff]);
        out.extend_from_slice(&u32::try_from(data.len() + 1).unwrap().to_be_bytes());
        out.push(1);
        out.extend(data);
        out
    }

    fn open(&self, message: &[u8]) {
        if let Ok(opened) = Rpgp.open(message, &self.me, self, NOW, &self.limits, &mut OsRng) {
            for found in &opened.signatures {
                self.is_known(&found.status, opened.plain.expose());
            }
        }
    }

    /// A good signature is one over a text that was signed. Line ends are not part of a text signature.
    fn is_known(&self, status: &Status, text: &[u8]) {
        if matches!(status, Status::Good(_)) {
            let bare = |text: &[u8]| text.iter().copied().filter(|b| *b != b'\r').collect::<Vec<u8>>();
            assert!(
                SIGNED.iter().any(|known| bare(known.as_bytes()) == bare(text)),
                "a changed text has a good signature: {:?}",
                String::from_utf8_lossy(text)
            );
        }
    }

    fn public(&self, data: &[u8]) {
        for cert in Rpgp.public_keys(data, &self.limits).unwrap_or_default() {
            // What passed once is stable: it reads again as itself, and everything else takes it.
            assert_eq!(Rpgp.public_keys(&cert.data, &self.limits).as_deref(), Ok(std::slice::from_ref(&cert)));
            assert_eq!(Rpgp.merge(&cert, &cert, &self.limits).as_ref(), Ok(&cert));
            if let Some(address) = cert.address() {
                Rpgp.only_address(&cert, &address, &self.limits).unwrap();
            }
            let sealed = Rpgp.seal(b"x", &[&cert], None, T + 100, &mut OsRng);
            if cert.for_encryption(T + 100) == crate::engine::Validity::Valid && cert.created <= T + 100 {
                assert!(sealed.is_ok() || cert.algorithm != crate::engine::Algorithm::Curve25519, "{sealed:?}");
            }
            // A key that a stranger changed never keeps Ada's name.
            if cert.has_address("ada@example.org") && cert.data != self.ada.cert.data {
                assert!(cert.fingerprint == self.ada.cert.fingerprint || cert.user_ids.iter().all(|id| id != "Ada <ada@example.org>"), "{cert:?}");
            }
        }
    }

    fn secret(&self, data: &[u8]) {
        for passphrase in [None, Some(SecretText::new(PASSPHRASE.into()))] {
            for key in Rpgp.secret_keys(data, passphrase.as_ref(), &self.limits).unwrap_or_default() {
                let _ = Rpgp.sign(b"x", &key, T + 100, &mut OsRng);
            }
        }
    }

    fn verify(&self, signature: &[u8]) {
        for text in SIGNED.iter().map(|t| t.as_bytes()).chain([&b"another text"[..]]) {
            for found in Rpgp.verify(text, signature, self, NOW, &self.limits).unwrap_or_default() {
                self.is_known(&found.status, text);
            }
        }
    }

    fn mail(&self, raw: &[u8]) {
        let look = read::look(raw, &self.limits);
        let own = Own(&self.me);
        let ask = Reader { engine: &Rpgp, own: &own, certs: self, shown_from: "Ada <ada@example.org>", now: NOW, limits: &self.limits };
        if let Ok(reading) = read::read(raw, &ask, &mut OsRng) {
            let encrypted = reading.sections.iter().any(|s| s.encrypted);
            assert!(look.encrypted || !encrypted, "encrypted, and it does not look like it from outside");
            let _ = crate::display::bar(&reading, &self.book, &[]);
            let _ = crate::display::Rules::of(&reading, look);
            for section in &reading.sections {
                if let read::Content::Message(bytes) = &section.content {
                    let entity = Entity::parse(bytes.expose(), &self.limits).unwrap();
                    let _ = autocrypt::gossip(&entity, &["ben@example.net".into()], "ada@example.org", &self.limits);
                }
            }
        }
        for mode in [protect::Mode::Clear, protect::Mode::Cipher, protect::Mode::Kept] {
            let _ = protect::protect(raw, mode, &[], &self.limits);
        }
        if let Ok(entity) = Entity::parse(raw, &self.limits) {
            let _ = (entity.content_type(), entity.decoded(), autocrypt::of_message(&entity, &self.limits));
            for part in entity.parts(&self.limits).unwrap_or_default() {
                if let Ok(part) = Entity::parse(part, &self.limits) {
                    let _ = protect::as_message(&entity, &part, true);
                }
            }
        }
    }

    fn text(&self, text: &[u8]) {
        for block in armor::blocks(text, &self.limits).unwrap_or_default() {
            // What was read can be written and read again.
            assert_eq!(armor::data_of(armor::write(block.kind, &block.data).as_bytes(), block.kind, &self.limits).as_ref(), Ok(&block.data));
        }
        let _ = inline::pieces(text, &self.limits);
        for kind in [Kind::PublicKey, Kind::PrivateKey, Kind::Message, Kind::Signature] {
            let _ = armor::data_of(text, kind, &self.limits);
        }
    }

    fn field(&self, value: &[u8]) {
        let value = String::from_utf8_lossy(value);
        if let Ok(header) = autocrypt::parse(&value, &self.limits) {
            assert!(crate::address::normal(&header.address).as_deref() == Some(&header.address));
        }
        let mut book = self.book.clone();
        let mail = format!("Autocrypt: {}\r\n{MAIL}", value.replace(['\r', '\n'], ""));
        let header = Entity::parse(mail.as_bytes(), &self.limits).ok().and_then(|e| autocrypt::of_message(&e, &self.limits));
        let _ = book.saw_message("ada@example.org", T + 50, header.as_ref(), T + 100, &Rpgp, &self.limits);
        let held = &book.contact("ada@example.org").unwrap().key;
        assert_eq!(held.as_ref().unwrap().cert.fingerprint, self.ada.cert.fingerprint, "a field exchanged the key");
    }

    fn book(&self, json: &[u8]) {
        if let Ok((book, _)) = KeyBook::from_json(json, &Rpgp, &self.limits) {
            let again = book.to_json(&self.limits).unwrap();
            assert_eq!(KeyBook::from_json(&again, &Rpgp, &self.limits).unwrap(), (book, 0));
        }
        let files = OneFile(json);
        let ring = azul_storage::keyring::MemoryKeyring::new();
        let custody = custody::Custody { files: &files, ring: &ring, engine: &Rpgp, scope: "fuzz".into(), limits: &self.limits };
        let _ = (custody.list(), custody.open(&self.me.cert.fingerprint));
    }

    fn directory(&self, body: &[u8]) {
        struct Server<'a>(&'a [u8], u8);
        impl wkd::Fetch for Server<'_> {
            fn get(&mut self, _: &wkd::Url, _: usize) -> wkd::Answer {
                self.1 = self.1.wrapping_add(1);
                match self.0.first().map(|b| b % 7) {
                    Some(0) => wkd::Answer::Response { status: 302, location: Some(String::from_utf8_lossy(self.0).into_owned()), body: Vec::new() },
                    Some(1) if self.1 == 1 => wkd::Answer::NoSuchName,
                    _ => wkd::Answer::Response { status: 200, location: None, body: self.0.to_vec() },
                }
            }
        }
        if let Ok(Some(cert)) = wkd::look_up("ada@example.org", &mut Server(body, 0), &Rpgp, &self.limits) {
            assert!(cert.has_address("ada@example.org") && cert.user_ids.len() == 1);
        }
    }
}

struct OneFile<'a>(&'a [u8]);

impl custody::KeyFiles for OneFile<'_> {
    fn read(&self, _: &str) -> std::io::Result<Option<Vec<u8>>> {
        Ok(Some(self.0.to_vec()))
    }
    fn write(&self, _: &str, _: &[u8]) -> std::io::Result<()> {
        Ok(())
    }
    fn remove(&self, _: &str) -> std::io::Result<()> {
        Ok(())
    }
}

/// The files of the corpus for one reader.
fn files(corpus: Option<&PathBuf>, reader: &str) -> Vec<Vec<u8>> {
    let mut paths: Vec<PathBuf> =
        corpus.and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths.retain(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with(&format!("{reader}-"))));
    paths.iter().map(|path| std::fs::read(path).unwrap()).collect()
}

/// A reader: its name, what it starts from, and what it does with an input.
struct Target {
    name: &'static str,
    seeds: Vec<Vec<u8>>,
    run: fn(&Bench, &[u8]),
}

fn targets(b: &Bench, corpus: Option<&PathBuf>) -> Vec<Target> {
    let ada = &b.ada;
    let rng = &mut OsRng;
    let writer = |signer| Writer {
        engine: &Rpgp,
        signer,
        autocrypt: Some(autocrypt::field("ada@example.org", &ada.cert, true, &b.limits).unwrap()),
        gossip: vec![autocrypt::gossip_line("ben@example.net", &ada.cert, &b.limits).unwrap()],
        now: T,
        limits: &b.limits,
    };
    let expiring = Rpgp.set_expiry(ada, Some(T + 9999), T + 1, rng).unwrap();
    let revoked = Rpgp.revoke(&expiring, RevocationReason::Superseded, T + 2, rng).unwrap();
    let locked = Rpgp.lock(ada, &SecretText::new(PASSPHRASE.into()), rng).unwrap();
    let signatures: Vec<Vec<u8>> = SIGNED.iter().map(|text| Rpgp.sign(text.as_bytes(), ada, T + 3, rng).unwrap().signature).collect();
    let messages = vec![
        Rpgp.seal(SIGNED[0].as_bytes(), &[&b.me.cert], Some(ada), T + 3, rng).unwrap(),
        Rpgp.seal(SIGNED[1].as_bytes(), &[&b.me.cert, &ada.cert], None, T + 3, rng).unwrap(),
    ];
    // The packets inside an encrypted message: a signed text, plain and compressed.
    let secret = read_secret(ada).unwrap().0;
    let inside = |compression: Option<CompressionAlgorithm>| {
        let mut builder = MessageBuilder::from_bytes("", SIGNED[0].as_bytes().to_vec());
        if let Some(compression) = compression {
            builder.compression(compression);
        }
        builder.sign(&secret.primary_key, Password::empty(), HashAlgorithm::Sha512);
        builder.to_vec(&mut Source::new(&mut OsRng)).unwrap()
    };
    let insides = vec![inside(None), inside(Some(CompressionAlgorithm::ZLIB)), inside(Some(CompressionAlgorithm::ZIP))];
    let mails = vec![
        writer(Some(ada)).signed(MAIL.as_bytes(), rng).unwrap(),
        writer(Some(ada)).encrypted(MAIL.as_bytes(), &[&b.me.cert], rng).unwrap(),
        writer(None).encrypted(MAIL.as_bytes(), &[&b.me.cert], rng).unwrap(),
        writer(None).kept(MAIL.as_bytes(), &b.me.cert, rng).unwrap(),
        format!("{MAIL}{}{}", armor::write(Kind::Message, &messages[0]), armor::write(Kind::PublicKey, &ada.cert.data)).into_bytes(),
        format!(
            "{MAIL}-----BEGIN PGP SIGNED MESSAGE-----\r\nHash: SHA512\r\n\r\n- -- \r\nThe plan stands.\r\n{}after\r\n",
            armor::write(Kind::Signature, &signatures[0])
        )
        .into_bytes(),
    ];
    let mut texts = mails.clone();
    texts.extend([armor::write(Kind::Message, &messages[0]), armor::write(Kind::PrivateKey, &locked)].map(String::into_bytes));
    let public = vec![ada.cert.data.clone(), expiring.cert.data.clone(), revoked.cert.data.clone()];
    let fields = public
        .iter()
        .map(|data| autocrypt::field("ada@example.org", &Rpgp.public_keys(data, &b.limits).unwrap()[0], true, &b.limits).unwrap().into_bytes())
        .collect();
    let mut book = b.book.clone();
    let other = Rpgp.create(&NewKey { user_id: "ada@example.org".into(), created: T, expires: None }, rng).unwrap();
    book.offer("ada@example.org", &other.cert, keybook::Source::Autocrypt, T, &Rpgp, &b.limits).unwrap();
    let mut all = vec![
        Target { name: "text", seeds: texts, run: Bench::text },
        Target { name: "mail", seeds: mails, run: Bench::mail },
        Target { name: "public", seeds: public.clone(), run: Bench::public },
        Target { name: "secret", seeds: vec![ada.secret.expose().to_vec(), locked], run: Bench::secret },
        Target { name: "message", seeds: messages, run: Bench::open },
        Target { name: "inside", seeds: insides, run: |b, data| b.open(&b.sealed(data)) },
        Target { name: "signature", seeds: signatures, run: Bench::verify },
        Target { name: "field", seeds: fields, run: Bench::field },
        Target { name: "book", seeds: vec![b.book.to_json(&b.limits).unwrap(), book.to_json(&b.limits).unwrap()], run: Bench::book },
        Target {
            name: "directory",
            seeds: public.into_iter().chain([b"\0https://openpgpkey.example.org/x".to_vec(), b"/hu/x".to_vec()]).collect(),
            run: Bench::directory,
        },
    ];
    for target in &mut all {
        target.seeds.extend(files(corpus, target.name));
    }
    all
}

/// What one reader went through.
#[derive(Default)]
struct Tally {
    runs: u64,
    slowest: Duration,
    findings: Vec<String>,
}

thread_local! {
    /// What the last panic of this thread said.
    static SAID: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Feeds a reader until `runs` inputs or `until`.
fn feed(bench: &Bench, target: &Target, seed: u64, runs: u64, until: Option<Instant>) -> Tally {
    let mut r = Rand(seed);
    let mut tally = Tally::default();
    while tally.runs < runs && until.is_none_or(|end| Instant::now() < end) {
        let input = broken(&target.seeds, &mut r);
        let start = Instant::now();
        let ended = catch_unwind(AssertUnwindSafe(|| (target.run)(bench, &input)));
        let took = start.elapsed();
        tally.runs += 1;
        tally.slowest = tally.slowest.max(took);
        if ended.is_err() || took > SLOW {
            tally.findings.push(format!(
                "{} seed {seed:#x} run {} ({took:?}) {}\n{}",
                target.name,
                tally.runs,
                SAID.take(),
                armor::write(Kind::Message, &input)
            ));
            if tally.findings.len() >= 20 {
                break;
            }
        }
    }
    tally
}

#[test]
fn a_few_broken_inputs_of_every_reader() {
    let bench = Bench::new(None);
    for target in targets(&bench, None) {
        let tally = feed(&bench, &target, 0x5eed, 60, None);
        assert!(tally.findings.is_empty(), "{}", tally.findings.join("\n"));
    }
}

/// The inputs are what they should be: whole, each does what its reader is for.
#[test]
fn the_seeds_are_whole() {
    let bench = Bench::new(None);
    let good = |data: &[u8]| {
        Rpgp.open(data, &bench.me, &bench, NOW, &bench.limits, &mut OsRng).unwrap().signatures.iter().any(|f| matches!(f.status, Status::Good(_)))
    };
    for target in targets(&bench, None) {
        for (at, seed) in target.seeds.iter().enumerate() {
            match target.name {
                "inside" => assert!(good(&bench.sealed(seed)), "inside {at}"),
                "message" => assert_eq!(good(seed), at == 0),
                "public" => assert_eq!(Rpgp.public_keys(seed, &bench.limits).unwrap().len(), 1),
                "signature" => {
                    assert!(matches!(Rpgp.verify(SIGNED[at].as_bytes(), seed, &bench, NOW, &bench.limits).unwrap()[0].status, Status::Good(_)))
                }
                _ => (target.run)(&bench, seed),
            }
        }
    }
}

/// A signature over a hash that can be forged, inside an encrypted message.
#[test]
fn a_weak_hash_inside_a_message_says_nothing() {
    let bench = Bench::new(None);
    let secret = read_secret(&bench.ada).unwrap().0;
    let mut builder = MessageBuilder::from_bytes("", SIGNED[0].as_bytes().to_vec());
    builder.sign(&secret.primary_key, Password::empty(), HashAlgorithm::Sha512);
    let whole = builder.to_vec(&mut Source::new(&mut OsRng)).unwrap();
    let packets: Vec<_> = packets::frame(&whole, &bench.limits).unwrap().into_iter().map(|p| p.range).collect();
    let [notice, text, signature] = packets.as_slice() else { panic!("{}", packets.len()) };
    for hash in [1u8, 2, 3] {
        let mut weak = [&whole[notice.clone()], &whole[text.clone()], &whole[signature.clone()]].concat();
        // Behind the two bytes of the header: version, type, hash; and version, type, algorithm, hash.
        (weak[notice.start + 4], weak[signature.start + 5]) = (hash, hash);
        let opened = Rpgp.open(&bench.sealed(&weak), &bench.me, &bench, NOW, &bench.limits, &mut OsRng).unwrap();
        assert_eq!(opened.plain.expose(), SIGNED[0].as_bytes());
        // Nobody read who made it: it was turned away before the library got it.
        let nobody = Found { issuer: Issuer { id: None, fingerprint: None }, status: Status::WeakHash, made: 0 };
        assert_eq!(opened.signatures, [nobody], "{hash}");
    }
    let opened = Rpgp.open(&bench.sealed(&whole), &bench.me, &bench, NOW, &bench.limits, &mut OsRng).unwrap();
    assert!(matches!(opened.signatures[0].status, Status::Good(_)));
}

#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "runs for FUZZ_SECS seconds a reader")]
fn the_long_run() {
    let number = |name: &str, otherwise: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(otherwise);
    let (secs, jobs) = (number("FUZZ_SECS", 60), number("FUZZ_JOBS", 1));
    let seed = number("FUZZ_SEED", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    let corpus = std::env::var("FUZZ_CORPUS").ok().map(PathBuf::from);
    let bench = Bench::new(corpus.as_ref());
    // The messages of the panics are in the findings.
    std::panic::set_hook(Box::new(|what| SAID.set(what.to_string())));
    let mut findings = Vec::new();
    for target in targets(&bench, corpus.as_ref()) {
        let until = Instant::now() + Duration::from_secs(secs);
        let all = Mutex::new(Tally::default());
        std::thread::scope(|scope| {
            for job in 0..jobs {
                let (bench, target, all) = (&bench, &target, &all);
                scope.spawn(move || {
                    let one = feed(bench, target, seed ^ (job << 48), u64::MAX, Some(until));
                    let mut all = all.lock().unwrap();
                    all.runs += one.runs;
                    all.slowest = all.slowest.max(one.slowest);
                    all.findings.extend(one.findings);
                });
            }
        });
        let all = all.into_inner().unwrap();
        println!(
            "FUZZ {} seeds {} runs {} slowest {:?} findings {} (seed {seed})",
            target.name,
            target.seeds.len(),
            all.runs,
            all.slowest,
            all.findings.len()
        );
        findings.extend(all.findings);
    }
    let _ = std::panic::take_hook();
    assert!(findings.is_empty(), "{}", findings.join("\n"));
}
