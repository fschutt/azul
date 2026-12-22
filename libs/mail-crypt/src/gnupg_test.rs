//! The engine against GnuPG, in both directions, through the armor, the MIME reader and the writer of this crate.
//!
//! `cargo test -p azlin-mail-crypt --features gnupg gnupg_test`: it needs a `gpg` of 2.4 in the path. Every test has a
//! home folder of its own and stops its agent.

use std::{
    io::Write as _,
    path::PathBuf,
    process::{Command, Stdio},
};

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    armor::{self, Kind},
    display::{self, Lock, Seal},
    engine::{Algorithm, Validity},
    keybook::{KeyBook, Source as KeySource},
    plan,
    read::{self, OwnKeys, Reader},
    recovery,
    write::Writer,
};

const T: i64 = 1_790_000_000;

struct Gpg {
    home: PathBuf,
}

impl Gpg {
    fn new(name: &str) -> Gpg {
        let home = std::env::temp_dir().join(format!("mct-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        std::fs::write(home.join("gpg-agent.conf"), "allow-loopback-pinentry\n").unwrap();
        Gpg { home }
    }

    /// Runs gpg and gives back whether it was content, its output, and what it said.
    fn run(&self, args: &[&str], input: &[u8]) -> (bool, Vec<u8>, String) {
        let mut child = Command::new("gpg")
            .env("GNUPGHOME", &self.home)
            .env("LC_ALL", "C.UTF-8")
            .args(["--batch", "--yes", "--no-tty", "--pinentry-mode", "loopback", "--trust-model", "always", "--status-fd", "2"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("gpg");
        child.stdin.take().unwrap().write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.success(), out.stdout, String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn ok(&self, args: &[&str], input: &[u8]) -> Vec<u8> {
        let (ok, out, said) = self.run(args, input);
        assert!(ok, "gpg {args:?}: {said}");
        out
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.home.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// A key of GnuPG's: `algo` as `--quick-generate-key` names it.
    fn key(&self, user_id: &str, algo: &str) -> String {
        self.ok(&["--passphrase", "", "--faked-system-time", "1790000000", "--quick-generate-key", user_id, algo, "default", "never"], b"");
        self.fingerprint(user_id)
    }

    /// A key with a subkey for encryption.
    fn pair(&self, user_id: &str, sign: &str, encrypt: &str) -> String {
        self.ok(&["--passphrase", "", "--faked-system-time", "1790000000", "--quick-generate-key", user_id, sign, "sign", "never"], b"");
        let fpr = self.fingerprint(user_id);
        self.ok(&["--passphrase", "", "--faked-system-time", "1790000000", "--quick-add-key", &fpr, encrypt, "encr", "never"], b"");
        fpr
    }

    fn fingerprint(&self, user_id: &str) -> String {
        let list = String::from_utf8(self.ok(&["--with-colons", "--list-keys", user_id], b"")).unwrap();
        list.lines().find_map(|l| l.strip_prefix("fpr:::::::::")).unwrap().trim_end_matches(':').to_string()
    }

    fn public(&self, fpr: &str) -> Cert {
        let data = self.ok(&["--export", fpr], b"");
        Rpgp.public_keys(&data, &Limits::default()).unwrap().remove(0)
    }

    fn secret(&self, fpr: &str) -> SecretKey {
        let data = self.ok(&["--passphrase", "", "--armor", "--export-secret-keys", fpr], b"");
        recovery::import(&data, None, &Rpgp, &Limits::default()).unwrap().remove(0)
    }

    /// Takes a key of ours.
    fn take(&self, key: &SecretKey) {
        let armored = armor::write(Kind::PublicKey, &key.cert.data);
        let (ok, _, said) = self.run(&["--import"], armored.as_bytes());
        assert!(ok && said.contains("IMPORT_OK"), "{said}");
    }

    fn packets(&self, message: &[u8]) -> String {
        String::from_utf8_lossy(&self.run(&["--list-packets", "--verbose"], message).1).into_owned()
    }
}

impl Drop for Gpg {
    fn drop(&mut self) {
        let _ = Command::new("gpgconf").env("GNUPGHOME", &self.home).args(["--kill", "all"]).status();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn limits() -> Limits {
    Limits::default()
}

struct Known(Vec<Cert>);

impl Certs for Known {
    fn with_id(&self, id: KeyId) -> Vec<Cert> {
        self.0.iter().filter(|c| c.has_id(id)).cloned().collect()
    }
}

fn ours(user_id: &str) -> SecretKey {
    Rpgp.create(&NewKey { user_id: user_id.into(), created: T, expires: None }, &mut OsRng).unwrap()
}

/// The kinds of keys that are supported, with what GnuPG calls them.
static KINDS: [(&str, &str, Algorithm); 7] = [
    ("ed25519", "cv25519", Algorithm::Curve25519),
    ("rsa3072", "rsa3072", Algorithm::Rsa(3072)),
    ("nistp256", "nistp256", Algorithm::Nist(256)),
    ("nistp384", "nistp384", Algorithm::Nist(384)),
    ("nistp521", "nistp521", Algorithm::Nist(521)),
    ("brainpoolP256r1", "brainpoolP256r1", Algorithm::Brainpool(256)),
    ("brainpoolP384r1", "brainpoolP384r1", Algorithm::Brainpool(384)),
];

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn every_kind_of_key_works_in_both_directions() {
    let gpg = Gpg::new("kinds");
    let me = ours("Me <me@example.org>");
    gpg.take(&me);
    let plain = "Grüße\r\nline two\r\n".repeat(300).into_bytes();
    for (at, (sign, encrypt, algorithm)) in KINDS.iter().enumerate() {
        let user = format!("Key {at} <key{at}@example.org>");
        let fpr = gpg.pair(&user, sign, encrypt);
        let cert = gpg.public(&fpr);
        assert_eq!((cert.algorithm, cert.user_ids.clone(), cert.fingerprint.hex()), (*algorithm, vec![user], fpr.clone()), "{sign}");
        assert_eq!((cert.for_encryption(T + 1), cert.for_signing(T + 1)), (Validity::Valid, Validity::Valid));
        // GnuPG's secret key, used by us; it opens and signs.
        let key = gpg.secret(&fpr);
        assert_eq!(key.cert, cert);
        // We encrypt and sign with it; GnuPG opens and checks.
        let sealed = Rpgp.seal(&plain, &[&cert, &me.cert], Some(&key), T + 10, &mut OsRng).unwrap();
        let (ok, out, said) = gpg.run(&["--decrypt"], &sealed);
        assert!(ok && said.contains("GOODSIG") && said.contains("DECRYPTION_OKAY"), "{sign}: {said}");
        assert_eq!(out, plain, "{sign}");
        // GnuPG encrypts to it and signs with it; we open with its secret key.
        let theirs = gpg.ok(&["--sign", "--encrypt", "--local-user", &fpr, "--recipient", &fpr], &plain);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let opened = Rpgp
            .open(&theirs, &key, &Known(vec![cert.clone()]), now, &limits(), &mut OsRng)
            .unwrap_or_else(|why| panic!("{sign}: {why}\n{}", gpg.packets(&theirs)));
        assert_eq!(opened.plain.expose(), plain, "{sign}");
        assert_eq!(opened.signatures.iter().map(|f| f.status.clone()).collect::<Vec<_>>(), [Status::Good(cert.clone())], "{sign}");
        // Detached signatures, both ways.
        let data = gpg.file("data", &plain);
        let made = Rpgp.sign(&plain, &key, T + 10, &mut OsRng).unwrap();
        let sig = gpg.file("sig", &made.signature);
        let (ok, _, said) = gpg.run(&["--verify", &sig, &data], b"");
        assert!(ok && said.contains("GOODSIG"), "{sign}: {said}");
        let theirs = gpg.ok(&["--detach-sign", "--local-user", &fpr], &plain);
        let found = Rpgp.verify(&plain, &theirs, &Known(vec![cert.clone()]), now, &limits()).unwrap();
        assert_eq!(found[0].status, Status::Good(cert.clone()), "{sign}");
        assert_eq!(Rpgp.verify(&plain[1..], &theirs, &Known(vec![cert]), now, &limits()).unwrap()[0].status, Status::Bad);
    }
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn our_key_lives_in_gnupg_with_its_expiry_and_revocation() {
    let gpg = Gpg::new("own");
    let me = ours("Me <me@example.org>");
    gpg.take(&me);
    let list = |gpg: &Gpg| String::from_utf8(gpg.ok(&["--with-colons", "--faked-system-time", "1790000100", "--list-keys"], b"")).unwrap();
    let before = list(&gpg);
    assert!(before.contains(&me.cert.fingerprint.hex()) && before.contains("ed25519") && before.contains("cv25519"), "{before}");
    let later = Rpgp.set_expiry(&me, Some(T + 86_400), T + 50, &mut OsRng).unwrap();
    gpg.take(&later);
    let ends = list(&gpg)
        .lines()
        .filter(|l| l.starts_with("pub") || l.starts_with("sub"))
        .map(|l| l.split(':').nth(6).unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(ends, [(T + 86_400).to_string(), (T + 86_400).to_string()]);
    let gone = Rpgp.revoke(&later, RevocationReason::Compromised, T + 60, &mut OsRng).unwrap();
    gpg.take(&gone);
    assert!(list(&gpg).lines().any(|l| l.starts_with("pub:r:")), "{}", list(&gpg));
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn a_revoked_and_an_expired_key_of_gnupg_are_seen() {
    let gpg = Gpg::new("dead");
    let fpr = gpg.pair("Ada <ada@example.org>", "ed25519", "cv25519");
    let good = gpg.public(&fpr);
    gpg.ok(&["--passphrase", "", "--faked-system-time", "1790000500", "--quick-set-expire", &fpr, "seconds=1000", "*"], b"");
    gpg.ok(&["--passphrase", "", "--faked-system-time", "1790000500", "--quick-set-expire", &fpr, "seconds=1000"], b"");
    let short = gpg.public(&fpr);
    assert_eq!(short.expires, Some(T + 1500));
    let merged = Rpgp.merge(&good, &short, &limits()).unwrap();
    assert_eq!(merged.for_encryption(T + 1500), Validity::Expired(T + 1500));
    let revocation = std::fs::read(gpg.home.join("openpgp-revocs.d").join(format!("{fpr}.rev"))).unwrap();
    // GnuPG puts a colon in front so that nobody revokes by accident.
    let text = String::from_utf8(revocation).unwrap().replace(":-----BEGIN", "-----BEGIN");
    gpg.ok(&["--import"], text.as_bytes());
    let gone = gpg.public(&fpr);
    assert!(gone.revoked);
    assert!(Rpgp.merge(&merged, &gone, &limits()).unwrap().revoked);
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn the_recovery_file_opens_in_gnupg_with_the_code() {
    let gpg = Gpg::new("recovery");
    let me = ours("Me <me@example.org>");
    let made = recovery::make(&me, &Rpgp, &mut OsRng).unwrap();
    let (ok, _, said) = gpg.run(&["--passphrase", "WRONG", "--import"], made.file.as_bytes());
    assert!(!said.contains("SECRET_IMPORTED") || !ok, "{said}");
    let (ok, _, said) = gpg.run(&["--passphrase", made.code.expose(), "--import"], made.file.as_bytes());
    assert!(ok && said.contains("IMPORT_OK"), "{said}");
    let sealed = Rpgp.seal(b"after the loss", &[&me.cert], None, T, &mut OsRng).unwrap();
    assert_eq!(gpg.ok(&["--passphrase", made.code.expose(), "--decrypt"], &sealed), b"after the loss");
    // And ours opens it as a person types the code.
    let back = recovery::open(made.file.as_bytes(), &made.code.expose().to_lowercase(), &Rpgp, &limits()).unwrap();
    assert_eq!(back[0].secret.expose(), me.secret.expose());
    // A key that GnuPG put under a passphrase.
    let fpr = gpg.fingerprint("me@example.org");
    let theirs = gpg.ok(&["--passphrase", made.code.expose(), "--armor", "--export-secret-keys", &fpr], b"");
    assert_eq!(recovery::import(&theirs, None, &Rpgp, &limits()).err(), Some(Error::WrongPassphrase));
    let read = recovery::import(&theirs, Some(&made.code), &Rpgp, &limits()).unwrap();
    assert_eq!(read[0].cert.fingerprint, me.cert.fingerprint);
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn the_forms_of_messages_gnupg_writes_are_opened() {
    let gpg = Gpg::new("forms");
    let me = ours("Me <me@example.org>");
    gpg.take(&me);
    let plain = b"the same line again and again\n".repeat(2000);
    let open = |message: &[u8], limits: &Limits| Rpgp.open(message, &me, &NoCertsHere, T, limits, &mut OsRng).map(|o| o.plain.expose().to_vec());
    for extra in [
        &["--compress-algo", "zlib"][..],
        &["--compress-algo", "zip"],
        &["--compress-algo", "none"],
        &["--cipher-algo", "AES"],
        &["--cipher-algo", "TWOFISH"],
        &["--cipher-algo", "CAMELLIA256"],
        &["--throw-keyids"],
        &["--textmode"],
    ] {
        let mut args = vec!["--encrypt", "--recipient", "me@example.org"];
        args.extend_from_slice(extra);
        let message = gpg.ok(&args, &plain);
        let got = open(&message, &limits()).unwrap_or_else(|why| panic!("{extra:?}: {why}\n{}", gpg.packets(&message)));
        assert_eq!(got.iter().filter(|b| **b != b'\r').count(), plain.len(), "{extra:?}");
        if extra == ["--throw-keyids"] {
            assert_eq!(Rpgp.recipients(&message, &limits()).unwrap().hidden, 1);
        }
    }
    // What is refused, with its reason.
    let refused = |extra: &[&str]| {
        let mut args = vec!["--encrypt", "--recipient", "me@example.org"];
        args.extend_from_slice(extra);
        open(&gpg.ok(&args, &plain), &limits()).unwrap_err()
    };
    assert_eq!(refused(&["--cipher-algo", "3DES", "--allow-old-cipher-algos"]), Error::Refused("weak-cipher"));
    assert_eq!(refused(&["--compress-algo", "bzip2"]), Error::Refused("compression"));
    // Data that anyone could have altered. GnuPG 2.4 writes it only with an old cipher preference and this switch.
    let (ok, bare, _) = gpg.run(&["--rfc2440", "--disable-mdc", "--encrypt", "--recipient", "me@example.org"], &plain);
    if ok && gpg.packets(&bare).contains(":encrypted data packet:") && !gpg.packets(&bare).contains("mdc_method") {
        assert_eq!(open(&bare, &limits()), Err(Error::Refused("no-integrity")));
    }
    // GnuPG's own newer form (OCB), which it uses for keys that ask for it.
    let fpr = gpg.pair("Ocb <ocb@example.org>", "ed25519", "cv25519");
    let theirs = gpg.secret(&fpr);
    let message = gpg.ok(&["--encrypt", "--recipient", &fpr], &plain);
    assert!(gpg.packets(&message).contains("aead"), "{}", gpg.packets(&message));
    assert_eq!(Rpgp.open(&message, &theirs, &NoCertsHere, T, &limits(), &mut OsRng).unwrap().plain.expose(), plain);
    let mut altered = message.clone();
    let last = altered.len() - 20;
    altered[last] ^= 1;
    assert!(matches!(Rpgp.open(&altered, &theirs, &NoCertsHere, T, &limits(), &mut OsRng), Err(Error::Damaged)));
}

struct NoCertsHere;

impl Certs for NoCertsHere {
    fn with_id(&self, _: KeyId) -> Vec<Cert> {
        Vec::new()
    }
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn weak_hashes_and_weak_keys_of_gnupg_say_nothing() {
    let gpg = Gpg::new("weak");
    let fpr = gpg.pair("Old <old@example.org>", "rsa2048", "rsa2048");
    let known = Known(vec![gpg.public(&fpr)]);
    for hash in ["SHA1", "RIPEMD160"] {
        let sig = gpg.ok(&["--digest-algo", hash, "--allow-weak-digest-algos", "--detach-sign", "--local-user", &fpr], b"x");
        assert_eq!(Rpgp.verify(b"x", &sig, &known, T * 2, &limits()).unwrap()[0].status, Status::WeakHash, "{hash}");
        // The same inside an encrypted message, where the library sees it first.
        let key = gpg.secret(&fpr);
        let message =
            gpg.ok(&["--digest-algo", hash, "--allow-weak-digest-algos", "--sign", "--encrypt", "--local-user", &fpr, "--recipient", &fpr], b"x");
        let opened = Rpgp.open(&message, &key, &known, T * 2, &limits(), &mut OsRng).unwrap();
        assert_eq!(opened.signatures[0].status, Status::WeakHash, "{hash}");
    }
    let small = gpg.key("Small <small@example.org>", "rsa1024");
    let data = gpg.ok(&["--export", &small], b"");
    assert_eq!(Rpgp.public_keys(&data, &limits()), Err(Error::Refused("key-too-weak")));
    let dsa = gpg.key("Dsa <dsa@example.org>", "dsa2048");
    assert_eq!(Rpgp.public_keys(&gpg.ok(&["--export", &dsa], b""), &limits()), Err(Error::Refused("key-too-weak")));
    // A key of the 448 curves goes the same way, in GnuPG's version 5 as well.
    let (ok, _, _) = gpg.run(&["--passphrase", "", "--quick-generate-key", "Four <four@example.org>", "ed448", "default", "never"], b"");
    if ok {
        let data = gpg.ok(&["--export", "four@example.org"], b"");
        assert_eq!(Rpgp.public_keys(&data, &limits()), Err(Error::Refused("key-too-weak")));
    }
}

struct Own(SecretKey);

impl OwnKeys for Own {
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

fn mail(body: &str) -> Vec<u8> {
    format!("From: Me <me@example.org>\r\nTo: ada@example.org\r\nSubject: Secret plan\r\nMessage-ID: <1@x>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{body}\r\n").into_bytes()
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn our_pgp_mime_is_checked_and_opened_by_gnupg() {
    let gpg = Gpg::new("mime");
    let (me, limits) = (ours("Me <me@example.org>"), limits());
    gpg.take(&me);
    let ada = gpg.pair("Ada <ada@example.org>", "ed25519", "cv25519");
    let ada = gpg.public(&ada);
    let writer = Writer { engine: &Rpgp, signer: Some(&me), autocrypt: None, gossip: Vec::new(), now: T, limits: &limits };
    // Signed: the bytes of the first part, as RFC 3156 says, against the second.
    let signed = writer.signed(&mail("From here: gr\u{fc}n "), &mut OsRng).unwrap();
    let entity = crate::mime::Entity::parse(&signed, &limits).unwrap();
    let parts = entity.parts(&limits).unwrap();
    let data = gpg.file("part", parts[0]);
    let sig = gpg.file("part.asc", crate::mime::Entity::parse(parts[1], &limits).unwrap().body);
    let (ok, _, said) = gpg.run(&["--verify", &sig, &data], b"");
    assert!(ok && said.contains("GOODSIG"), "{said}");
    // Encrypted: the copies of a message with a Bcc recipient.
    let bcc = gpg.pair("Ben <ben@example.org>", "ed25519", "cv25519");
    let bcc = gpg.public(&bcc);
    let party = |address: &str, cert: &Cert| plan::Party { address: address.into(), cert: Some(cert.clone()) };
    let copies = plan::copies(&[party("ada@example.org", &ada)], &[party("ben@example.org", &bcc)], &me.cert).unwrap();
    let ids = |cert: &Cert| cert.encryption_ids[0].hex();
    for copy in &copies {
        let to: Vec<&Cert> = copy.encrypt_to.iter().collect();
        let sealed = writer.encrypted(&mail("the plan"), &to, &mut OsRng).unwrap();
        let text = String::from_utf8(sealed.clone()).unwrap();
        assert!(!text.contains("plan") && !text.contains("ben@"));
        let packets = gpg.packets(&armor::blocks(&sealed, &limits).unwrap()[0].data);
        for (who, cert, inside) in
            [("ada", &ada, copy.purpose == plan::Use::Main), ("ben", &bcc, copy.purpose == plan::Use::Bcc), ("me", &me.cert, true)]
        {
            assert_eq!(packets.contains(&format!("keyid {}", ids(cert))), inside, "{:?} {who}\n{packets}", copy.purpose);
        }
        if copy.purpose != plan::Use::Own {
            let block = armor::blocks(&sealed, &limits).unwrap().remove(0);
            let (ok, out, said) = gpg.run(&["--decrypt"], &block.data);
            assert!(ok && said.contains("GOODSIG"), "{said}");
            let out = String::from_utf8(out).unwrap();
            assert!(out.contains("Subject: Secret plan\r\n") && out.contains("the plan"), "{out}");
        }
    }
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn pgp_mime_and_inline_of_gnupg_are_read() {
    let gpg = Gpg::new("read");
    let (me, limits) = (ours("Me <me@example.org>"), limits());
    gpg.take(&me);
    let fpr = gpg.pair("Ada <ada@example.org>", "ed25519", "cv25519");
    let ada = gpg.public(&fpr);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let mut book = KeyBook::default();
    book.offer("ada@example.org", &ada, KeySource::Import, now, &Rpgp, &limits).unwrap();
    let own = Own(me);
    let head = "From: Ada <ada@example.org>\r\nTo: me@example.org\r\nSubject: Hi\r\n";
    let look = |raw: &[u8]| {
        let ask = Reader { engine: &Rpgp, own: &own, certs: &book, shown_from: "Ada <ada@example.org>", now, limits: &limits };
        let reading = read::read(raw, &ask, &mut OsRng).unwrap();
        let bar = display::bar(&reading, &book, &[]).unwrap();
        (reading, bar)
    };
    let by_ada = Seal::Signed { address: "ada@example.org".into(), verified: false };
    // multipart/signed.
    let part = "Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nGr=C3=BC=C3=9Fe=20\r\n";
    let sig = String::from_utf8(gpg.ok(&["--armor", "--detach-sign", "--local-user", &fpr], part.as_bytes())).unwrap();
    let signed = format!("{head}Content-Type: multipart/signed; micalg=pgp-sha512; protocol=\"application/pgp-signature\"; boundary=\"b\"\r\n\r\n--b\r\n{part}\r\n--b\r\nContent-Type: application/pgp-signature\r\n\r\n{sig}\r\n--b--\r\n");
    assert_eq!(look(signed.as_bytes()).1.seal, by_ada);
    assert_eq!(look(signed.replace("Gr=C3", "Fr=C3").as_bytes()).1.seal, Seal::NotValid);
    // multipart/encrypted with a protected subject, signed inside.
    let inside = "Content-Type: text/plain; charset=utf-8; protected-headers=\"v1\"\r\nSubject: The real one\r\n\r\nthe plan\r\n";
    let sealed = String::from_utf8(
        gpg.ok(&["--armor", "--sign", "--encrypt", "--local-user", &fpr, "--recipient", "me@example.org", "--recipient", &fpr], inside.as_bytes()),
    )
    .unwrap();
    let encrypted = format!("{}Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"e\"\r\n\r\n--e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--e\r\nContent-Type: application/octet-stream\r\n\r\n{sealed}\r\n--e--\r\n", head.replace("Hi", "..."));
    let (reading, bar) = look(encrypted.as_bytes());
    assert_eq!((bar.lock, bar.seal), (Lock::Encrypted, by_ada.clone()));
    let read::Content::Message(shown) = &reading.sections[0].content else { panic!() };
    let shown = String::from_utf8(shown.expose().to_vec()).unwrap();
    assert!(shown.contains("Subject: The real one\r\n") && shown.contains("the plan"), "{shown}");
    // Inline: a cleartext signature with a dash and blanks at the end, and an encrypted block.
    let clear =
        String::from_utf8(gpg.ok(&["--armor", "--clearsign", "--local-user", &fpr], "- a list  \n-----BEGIN\nend \u{fc}\n".as_bytes())).unwrap();
    let block = String::from_utf8(gpg.ok(&["--armor", "--encrypt", "--recipient", "me@example.org"], "inline text\n".as_bytes())).unwrap();
    let inline = format!("{head}Content-Type: text/plain; charset=utf-8\r\n\r\n{clear}\r\n{block}");
    let (reading, bar) = look(inline.as_bytes());
    assert_eq!((reading.sections.len(), bar.seal, bar.partly_signed, bar.lock), (2, by_ada, true, Lock::Partly));
    assert_eq!(look(inline.replace("a list", "a lost").as_bytes()).1.seal, Seal::NotValid);
}

#[test]
#[cfg_attr(not(feature = "gnupg"), ignore = "needs gpg: --features gnupg")]
fn wkd_and_autocrypt_carry_a_key_gnupg_takes() {
    let gpg = Gpg::new("carry");
    let fpr = gpg.pair("Ada <ada@example.org>", "ed25519", "cv25519");
    gpg.ok(&["--passphrase", "", "--quick-add-uid", &fpr, "Ada at work <ada@work.example>"], b"");
    let cert = gpg.public(&fpr);
    assert_eq!(cert.user_ids.len(), 2);
    let one = Rpgp.only_address(&cert, "ada@example.org", &limits()).unwrap();
    assert_eq!(one.user_ids, ["Ada <ada@example.org>"]);
    let field = crate::autocrypt::field("ada@example.org", &one, true, &limits()).unwrap();
    let header = crate::autocrypt::parse(&field.replace("\r\n", ""), &limits()).unwrap();
    let other = Gpg::new("carry2");
    let (ok, _, said) = other.run(&["--import"], &header.key);
    assert!(ok && said.contains("IMPORT_OK"), "{said}");
    // The WKD name of an address, as GnuPG makes it.
    let hash = String::from_utf8(gpg.ok(&["--with-wkd-hash", "--list-keys", &fpr], b"")).unwrap();
    let place = crate::wkd::places("ada@example.org").unwrap().direct.path;
    let name = place.split("/hu/").nth(1).unwrap().split('?').next().unwrap();
    assert!(hash.contains(&format!("{name}@example.org")) || hash.contains(name), "{name} in {hash}");
}

/// Writes what GnuPG makes into the folder `FUZZ_CORPUS`, for `fuzz_test.rs`.
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "writes files: --features gnupg, FUZZ_CORPUS")]
fn gnupg_writes_a_corpus() {
    let dir = PathBuf::from(std::env::var("FUZZ_CORPUS").expect("FUZZ_CORPUS"));
    std::fs::create_dir_all(&dir).unwrap();
    let put = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap();
    let gpg = Gpg::new("corpus");
    let me = ours("Me <me@example.org>");
    gpg.take(&me);
    put("me.sec", armor::write(Kind::PrivateKey, me.secret.expose()).as_bytes());
    let [text, part] = super::fuzz_test::SIGNED;
    for (sign, encrypt, _) in &KINDS {
        let user = format!("{sign} <{sign}@example.org>").to_lowercase();
        let fpr = gpg.pair(&user, sign, encrypt);
        put(&format!("public-{sign}.bin"), &gpg.ok(&["--export", &fpr], b""));
        put(&format!("directory-{sign}.bin"), &gpg.ok(&["--export", &fpr], b""));
        put(&format!("secret-{sign}.bin"), &gpg.ok(&["--passphrase", "", "--export-secret-keys", &fpr], b""));
        let locked = Rpgp.lock(&gpg.secret(&fpr), &SecretText::new("fuzz".into()), &mut OsRng).unwrap();
        put(&format!("secret-{sign}-locked.bin"), &locked);
        let by = ["--local-user", fpr.as_str()];
        put(&format!("signature-{sign}.bin"), &gpg.ok(&[&["--detach-sign"][..], &by].concat(), text.as_bytes()));
        put(&format!("signature-{sign}-text.bin"), &gpg.ok(&[&["--detach-sign", "--textmode"][..], &by].concat(), text.as_bytes()));
        for pack in ["none", "zlib", "zip"] {
            put(&format!("inside-{sign}-{pack}.bin"), &gpg.ok(&[&["--sign", "--compress-algo", pack][..], &by].concat(), text.as_bytes()));
        }
        put(&format!("message-{sign}.bin"), &gpg.ok(&[&["--sign", "--encrypt", "--recipient", "me@example.org"][..], &by].concat(), text.as_bytes()));
        let clear = gpg.ok(&[&["--armor", "--clearsign"][..], &by].concat(), text.as_bytes());
        put(&format!("text-{sign}.asc"), &clear);
        let head = format!("From: {user}\r\nTo: me@example.org\r\nSubject: The plan\r\nMIME-Version: 1.0\r\n");
        put(&format!("mail-{sign}-clear.eml"), &[head.as_bytes(), b"Content-Type: text/plain; charset=utf-8\r\n\r\n", &clear].concat());
        let sig = String::from_utf8(gpg.ok(&[&["--armor", "--detach-sign"][..], &by].concat(), part.as_bytes())).unwrap();
        put(
            &format!("mail-{sign}-signed.eml"),
            format!("{head}Content-Type: multipart/signed; micalg=pgp-sha512; protocol=\"application/pgp-signature\"; boundary=\"b\"\r\n\r\n--b\r\n{part}\r\n--b\r\nContent-Type: application/pgp-signature\r\n\r\n{sig}\r\n--b--\r\n").as_bytes(),
        );
        let sealed =
            String::from_utf8(gpg.ok(&[&["--armor", "--sign", "--encrypt", "--recipient", "me@example.org"][..], &by].concat(), part.as_bytes()))
                .unwrap();
        put(
            &format!("mail-{sign}-sealed.eml"),
            format!("{head}Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"e\"\r\n\r\n--e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--e\r\nContent-Type: application/octet-stream\r\n\r\n{sealed}\r\n--e--\r\n").as_bytes(),
        );
    }
    for (name, extra) in [("hidden", "--throw-keyids"), ("textmode", "--textmode")] {
        put(&format!("message-{name}.bin"), &gpg.ok(&["--encrypt", "--recipient", "me@example.org", extra], text.as_bytes()));
    }
}
