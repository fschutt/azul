use azul_crypto::rng::testing::SeqRng;

use super::*;
use crate::{
    display::{bar, Bar, Lock, Quote, Remote, Rules, Seal},
    engine::Certs,
    fake::FakeEngine,
    keybook::{KeyBook, Source},
    write::Writer,
};

const ADA: &str = "Ada <ada@example.org>";
const NOW: i64 = 5000;

struct Own(Vec<SecretKey>);

impl OwnKeys for Own {
    fn with_ids(&self, ids: &[KeyId]) -> Result<Vec<Fingerprint>, Error> {
        Ok(self.0.iter().filter(|k| ids.iter().any(|id| k.cert.has_id(*id))).map(|k| k.cert.fingerprint.clone()).collect())
    }
    fn all(&self) -> Result<Vec<Fingerprint>, Error> {
        Ok(self.0.iter().map(|k| k.cert.fingerprint.clone()).collect())
    }
    fn open(&self, key: &Fingerprint) -> Result<SecretKey, Error> {
        let found = self.0.iter().find(|k| k.cert.fingerprint == *key).ok_or(Error::KeyMissing)?;
        Ok(SecretKey { cert: found.cert.clone(), secret: found.secret.duplicate() })
    }
}

fn ada() -> SecretKey {
    FakeEngine::key(1, ADA)
}

fn me() -> SecretKey {
    FakeEngine::key(2, "Me <me@example.org>")
}

fn eve() -> SecretKey {
    FakeEngine::key(6, "Eve <eve@evil.org>")
}

fn rng() -> SeqRng {
    SeqRng::counting(1, 100_000)
}

fn book(keys: &[(&str, SecretKey)]) -> KeyBook {
    let mut book = KeyBook::default();
    for (address, key) in keys {
        book.offer(address, &key.cert, Source::Import, NOW, &FakeEngine, &Limits::default()).unwrap();
    }
    book
}

fn friends() -> KeyBook {
    book(&[("ada@example.org", ada()), ("eve@evil.org", eve())])
}

fn mail(from: &str, subject: &str, body: &str) -> Vec<u8> {
    format!(
        "From: {from}\r\nTo: me@example.org\r\nSubject: {subject}\r\nMessage-ID: <1@x>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

fn writer<'a>(signer: Option<&'a SecretKey>, limits: &'a Limits) -> Writer<'a> {
    Writer { engine: &FakeEngine, signer, autocrypt: None, gossip: Vec::new(), now: NOW, limits }
}

fn read_as(raw: &[u8], from: &str, certs: &dyn Certs, own: Vec<SecretKey>) -> Reading {
    let limits = Limits::default();
    let own = Own(own);
    let ask = Reader { engine: &FakeEngine, own: &own, certs, shown_from: from, now: NOW, limits: &limits };
    read(raw, &ask, &mut rng()).unwrap()
}

fn read_mine(raw: &[u8]) -> Reading {
    read_as(raw, ADA, &friends(), vec![me()])
}

fn shown(section: &Section) -> String {
    match &section.content {
        Content::Message(m) => String::from_utf8(m.expose().to_vec()).unwrap(),
        Content::Closed(why) => format!("closed {why:?}"),
    }
}

fn said(reading: &Reading) -> Bar {
    bar(reading, &friends(), &[crate::custody::OwnKey { cert: me().cert, address: "me@example.org".into(), saved: false }]).unwrap()
}

fn signed_by_ada() -> Seal {
    Seal::Signed { address: "ada@example.org".into(), verified: false }
}

fn sealed(signer: Option<&SecretKey>, from: &str, body: &str) -> Vec<u8> {
    writer(signer, &Limits::default()).encrypted(&mail(from, "Secret", body), &[&me().cert], &mut rng()).unwrap()
}

#[test]
fn a_message_without_pgp_has_no_sections() {
    let reading = read_mine(&mail(ADA, "Hi", "hello"));
    assert!(reading.sections.is_empty() && bar(&reading, &friends(), &[]).is_none());
    assert_eq!(Rules::of(&reading, look(&mail(ADA, "Hi", "hello"), &Limits::default())), Rules::USUAL);
}

#[test]
fn an_encrypted_and_signed_message_is_opened_with_its_subject() {
    let raw = sealed(Some(&ada()), ADA, "the plan");
    let text = String::from_utf8(raw.clone()).unwrap();
    assert!(!text.contains("Secret") && !text.contains("the plan") && text.contains("Subject: ...\r\n"));
    let reading = read_mine(&raw);
    assert_eq!(reading.sections.len(), 1);
    let section = shown(&reading.sections[0]);
    assert!(section.contains("Subject: Secret\r\n") && section.contains("the plan"), "{section}");
    assert!(reading.sections[0].has_fields);
    assert_eq!(said(&reading), Bar { lock: Lock::Encrypted, seal: signed_by_ada(), partly_signed: false, other_sender: false });
}

#[test]
fn a_signed_message_covers_its_exact_bytes() {
    let limits = Limits::default();
    let raw = writer(Some(&ada()), &limits).signed(&mail(ADA, "Hello", "From here on: ü \nend  "), &mut rng()).unwrap();
    assert!(raw.is_ascii());
    assert_eq!(said(&read_mine(&raw)), Bar { lock: Lock::None, seal: signed_by_ada(), partly_signed: false, other_sender: false });
    // The same message with bare line feeds, as a program may have stored it.
    let bare: Vec<u8> = raw.iter().copied().filter(|b| *b != b'\r').collect();
    assert_eq!(said(&read_mine(&bare)).seal, signed_by_ada());
    // One changed character of the signed part, header or body.
    let text = String::from_utf8(raw).unwrap();
    for (from, to) in [
        ("Subject: Hello\r\nMessage-ID: <1@x>\r\nContent-Type: text", "Subject: Hallo\r\nMessage-ID: <1@x>\r\nContent-Type: text"),
        ("base64\r\n\r\nR", "base64\r\n\r\nS"),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
        assert_eq!(said(&read_mine(text.replace(from, to).as_bytes())).seal, Seal::NotValid);
    }
}

#[test]
fn text_beside_a_signed_part_is_a_section_of_its_own() {
    let limits = Limits::default();
    let raw = String::from_utf8(writer(Some(&ada()), &limits).signed(&mail(ADA, "Hello", "Pay 10"), &mut rng()).unwrap()).unwrap();
    let start = raw.find("Content-Type: multipart/signed").unwrap();
    let wrapped = format!(
        "From: {ADA}\r\nSubject: Hello\r\nContent-Type: multipart/mixed; boundary=list\r\n\r\n--list\r\nContent-Type: text/plain\r\n\r\nPay 1000\r\n--list\r\n{}\r\n--list--\r\n",
        &raw[start..]
    );
    let reading = read_mine(wrapped.as_bytes());
    assert_eq!(reading.sections.len(), 2);
    assert!(shown(&reading.sections[0]).contains("Pay 1000") && !shown(&reading.sections[0]).contains("Pay 10\r\n"));
    assert_eq!(reading.sections[0].signature, Signature::None);
    assert!(shown(&reading.sections[1]).contains("Pay 10\r\n"));
    let bar = said(&reading);
    assert!(bar.partly_signed);
    assert_eq!(bar.seal, signed_by_ada());
}

#[test]
fn a_signature_counts_for_the_sender_only() {
    // Eve signs with her own key and writes Ada into From.
    let reading = read_mine(&sealed(Some(&eve()), ADA, "x"));
    assert_eq!(said(&reading).seal, Seal::Other { address: "eve@evil.org".into() });
    // Two senders, or one the window does not show: nobody's signature is the sender's.
    let raw = String::from_utf8(sealed(Some(&ada()), ADA, "x")).unwrap();
    let two = raw.replacen("From: ", "From: Eve <eve@evil.org>\r\nFrom: ", 1);
    assert_eq!(said(&read_mine(two.as_bytes())).seal, Seal::Other { address: "ada@example.org".into() });
    let reading = read_as(raw.as_bytes(), "Eve <eve@evil.org>", &friends(), vec![me()]);
    assert_eq!(said(&reading).seal, Seal::Other { address: "ada@example.org".into() });
}

#[test]
fn a_stolen_text_in_a_new_message_is_marked_and_not_quoted() {
    // Eve takes a message of Ada to me and sends it on in her own name.
    let raw = String::from_utf8(sealed(None, ADA, "the plan")).unwrap();
    let stolen = raw.replacen(&format!("From: {ADA}"), "From: Eve <eve@evil.org>", 1);
    let reading = read_as(stolen.as_bytes(), "Eve <eve@evil.org>", &friends(), vec![me()]);
    assert!(said(&reading).other_sender);
    let limits = Limits::default();
    assert_eq!(Rules::of(&reading, look(stolen.as_bytes(), &limits)).quote, Quote::Nothing);
    // Wrapped beside a harmless text: two documents, and no quote either.
    let start = raw.find("Content-Type: multipart/encrypted").unwrap();
    let wrapped = format!(
        "From: Eve <eve@evil.org>\r\nContent-Type: multipart/mixed; boundary=w\r\n\r\n--w\r\nContent-Type: text/html\r\n\r\n<img src=\"https://evil.org/\r\n--w\r\n{}\r\n--w\r\nContent-Type: text/html\r\n\r\n\">\r\n--w--\r\n",
        &raw[start..]
    );
    let reading = read_as(wrapped.as_bytes(), "Eve <eve@evil.org>", &friends(), vec![me()]);
    let texts: Vec<String> = reading.sections.iter().map(shown).collect();
    assert_eq!(texts.len(), 3);
    assert_eq!(texts.iter().filter(|t| t.contains("the plan") && t.contains("evil.org/")).count(), 0);
    let rules = Rules::of(&reading, look(wrapped.as_bytes(), &limits));
    assert_eq!((rules.remote, rules.quote, rules.keep_text, rules.answers_by_itself), (Remote::SecondStep, Quote::Nothing, false, false));
    assert_eq!(said(&reading).lock, Lock::Partly);
    // The honest message is quoted.
    let honest = Rules::of(&read_mine(raw.as_bytes()), look(raw.as_bytes(), &limits));
    assert_eq!((honest.quote, honest.answer_encrypted, honest.remote), (Quote::All, true, Remote::SecondStep));
}

#[test]
fn an_encrypted_part_inside_related_or_html_is_not_opened() {
    let raw = String::from_utf8(sealed(None, ADA, "the plan")).unwrap();
    let start = raw.find("Content-Type: multipart/encrypted").unwrap();
    for kind in ["related", "alternative", "report"] {
        let wrapped = format!(
            "From: {ADA}\r\nContent-Type: multipart/{kind}; boundary=w\r\n\r\n--w\r\nContent-Type: text/html\r\n\r\n<p>\r\n--w\r\n{}\r\n--w--\r\n",
            &raw[start..]
        );
        let reading = read_mine(wrapped.as_bytes());
        assert!(reading.sections.iter().all(|s| !shown(s).contains("the plan")), "{kind}");
        let rules = Rules::of(&reading, look(wrapped.as_bytes(), &Limits::default()));
        assert_eq!(rules.remote, Remote::SecondStep, "{kind}: it still has an encrypted part");
    }
    let html = format!("From: {ADA}\r\nContent-Type: text/html\r\n\r\n<pre>\r\n{}</pre>\r\n", armor::write(Kind::Message, b"\xffx"));
    assert!(read_mine(html.as_bytes()).sections.is_empty());
}

#[test]
fn a_message_that_is_not_for_me_says_whom_it_is_for() {
    let raw = sealed(None, ADA, "x");
    let reading = read_as(&raw, ADA, &friends(), vec![eve()]);
    assert_eq!(said(&reading).lock, Lock::Closed(Closed::NoKey(me().cert.encryption_ids)));
    assert_eq!(reading.sections.len(), 1);
}

fn with_data(raw: &[u8], change: impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let block = armor::blocks(raw, &Limits::default()).unwrap().remove(0);
    let new = armor::write(block.kind, &change(&block.data));
    [&raw[..block.range.start], new.as_bytes(), &raw[block.range.end..]].concat()
}

#[test]
fn an_altered_message_and_one_without_integrity_show_nothing() {
    let raw = sealed(Some(&ada()), ADA, "the plan");
    let altered = with_data(&raw, |data| {
        let text = String::from_utf8_lossy(&data[1..]).into_owned();
        let at = text.find("\"sealed\":\"").unwrap() + 40;
        let mut data = data.to_vec();
        data[at] = if data[at] == b'A' { b'B' } else { b'A' };
        data
    });
    let bare = with_data(&raw, FakeEngine::without_integrity);
    for (raw, why) in [(altered, Error::Damaged), (bare, Error::Refused("no-integrity"))] {
        let reading = read_mine(&raw);
        assert_eq!(said(&reading), Bar { lock: Lock::Closed(Closed::Error(why)), seal: Seal::None, partly_signed: false, other_sender: false });
    }
}

#[test]
fn hidden_recipients_are_tried_with_the_own_keys() {
    let raw = with_data(&sealed(None, ADA, "the plan"), FakeEngine::with_hidden_recipients);
    let reading = read_as(&raw, ADA, &friends(), vec![eve(), me()]);
    assert!(shown(&reading.sections[0]).contains("the plan"));
    let reading = read_as(&raw, ADA, &friends(), vec![eve()]);
    assert_eq!(said(&reading).lock, Lock::Closed(Closed::NoKey(Vec::new())));
}

#[test]
fn weak_unknown_changed_revoked_and_expired_are_told_apart() {
    let limits = Limits::default();
    let raw = writer(Some(&ada()), &limits).signed(&mail(ADA, "Hello", "x"), &mut rng()).unwrap();
    for hash in ["MD5", "SHA1", "RIPEMD160"] {
        assert_eq!(said(&read_mine(&with_data(&raw, |sig| FakeEngine::over_hash(sig, hash)))).seal, Seal::Weak, "{hash}");
    }
    let nobody = KeyBook::default();
    let reading = read_as(&raw, ADA, &nobody, vec![]);
    assert_eq!(bar(&reading, &nobody, &[]).unwrap().seal, Seal::UnknownKey(Some(ada().cert.fingerprint.key_id())));
    // The contact has another key, and this one waits.
    let mut changed = book(&[("ada@example.org", FakeEngine::key(8, ADA))]);
    changed.offer("ada@example.org", &ada().cert, Source::Autocrypt, NOW, &FakeEngine, &limits).unwrap();
    let reading = read_as(&raw, ADA, &changed, vec![]);
    assert_eq!(bar(&reading, &changed, &[]).unwrap().seal, Seal::KeyChanged { address: "ada@example.org".into(), key: ada().cert.fingerprint });
    let mut verified = friends();
    verified.verify("ada@example.org", &ada().cert.fingerprint, NOW);
    assert_eq!(
        bar(&read_as(&raw, ADA, &verified, vec![]), &verified, &[]).unwrap().seal,
        Seal::Signed { address: "ada@example.org".into(), verified: true }
    );
    for (key, seal) in [
        (
            FakeEngine.revoke(&ada(), crate::engine::RevocationReason::Compromised, NOW, &mut rng()).unwrap(),
            Seal::Revoked { address: "ada@example.org".into() },
        ),
        (FakeEngine.set_expiry(&ada(), Some(NOW - 1), NOW, &mut rng()).unwrap(), Seal::Expired { address: "ada@example.org".into() }),
    ] {
        let mut book = friends();
        book.offer("ada@example.org", &key.cert, Source::Wkd, NOW, &FakeEngine, &limits).unwrap();
        assert_eq!(bar(&read_as(&raw, ADA, &book, vec![]), &book, &[]).unwrap().seal, seal);
    }
}

#[test]
fn signed_first_and_encrypted_after_is_read_as_both() {
    let limits = Limits::default();
    let signed = String::from_utf8(writer(Some(&ada()), &limits).signed(&mail(ADA, "Hello", "x"), &mut rng()).unwrap()).unwrap();
    let inner = &signed[signed.find("Content-Type: multipart/signed").unwrap()..];
    let data = FakeEngine.seal(inner.as_bytes(), &[&me().cert], None, NOW, &mut rng()).unwrap();
    let raw = format!(
        "From: {ADA}\r\nSubject: ...\r\nContent-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=e\r\n\r\n--e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n--e\r\nContent-Type: application/octet-stream\r\n\r\n{}\r\n--e--\r\n",
        armor::write(Kind::Message, &data)
    );
    let reading = read_mine(raw.as_bytes());
    assert_eq!(said(&reading), Bar { lock: Lock::Encrypted, seal: signed_by_ada(), partly_signed: false, other_sender: false });
    assert!(shown(&reading.sections[0]).contains("Subject: Hello\r\n"));
    // What stands above the signed part inside is nobody's word: no key is taken from there.
    let data = FakeEngine.seal(format!("To: carl@example.org\r\nAutocrypt-Gossip: addr=carl@example.org; keydata=AAAA\r\n{inner}").as_bytes(), &[&me().cert], None, NOW, &mut rng()).unwrap();
    let head = raw.split_once("-----BEGIN PGP MESSAGE").unwrap().0;
    let reading = read_mine(format!("{head}{}\r\n--e--\r\n", armor::write(Kind::Message, &data)).as_bytes());
    assert_eq!(said(&reading).seal, signed_by_ada());
    let covered = String::from_utf8(reading.gossip_from.unwrap().expose().to_vec()).unwrap();
    assert!(covered.contains("hello") || covered.contains("Subject: Hello"), "{covered}");
    assert!(!covered.contains("Gossip") && !covered.contains("carl"), "{covered}");
}

#[test]
fn a_signature_around_an_encrypted_part_is_not_the_texts() {
    let limits = Limits::default();
    let raw = sealed(None, ADA, "the plan");
    let wrapped = writer(Some(&eve()), &limits).signed(&raw, &mut rng()).unwrap();
    let reading = read_mine(&wrapped);
    assert_eq!(said(&reading), Bar { lock: Lock::Encrypted, seal: Seal::None, partly_signed: false, other_sender: false });
}

#[test]
fn inline_pgp_is_cut_into_sections() {
    let data = FakeEngine.seal("grüße".as_bytes(), &[&me().cert], Some(&ada()), NOW, &mut rng()).unwrap();
    let text = "signed text";
    let sig = FakeEngine.sign(text.as_bytes(), &ada(), NOW, &mut rng()).unwrap().signature;
    let body = format!(
        "before\r\n{}between\r\n-----BEGIN PGP SIGNED MESSAGE-----\r\nHash: SHA512\r\n\r\n{text}\r\n{}",
        armor::write(Kind::Message, &data),
        armor::write(Kind::Signature, &sig)
    );
    let reading = read_mine(&mail(ADA, "Hi", &body));
    let kinds: Vec<(bool, bool)> = reading.sections.iter().map(|s| (s.encrypted, s.signature == Signature::Sender(ada().cert))).collect();
    assert_eq!(kinds, [(false, false), (true, true), (false, false), (false, true)]);
    assert!(shown(&reading.sections[1]).ends_with("grüße"));
    let bar = said(&reading);
    assert_eq!((bar.lock, bar.partly_signed), (Lock::Partly, true));
    // Webmail sends the same twice; the text is read, the HTML is not.
    let both = format!("From: {ADA}\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n--a\r\nContent-Type: text/plain\r\n\r\n{}\r\n--a\r\nContent-Type: text/html\r\n\r\n<p>x\r\n--a--\r\n", armor::write(Kind::Message, &data));
    let reading = read_mine(both.as_bytes());
    assert_eq!(reading.sections.len(), 1);
    assert_eq!(said(&reading).lock, Lock::Encrypted);
}

#[test]
fn a_cut_or_strange_structure_is_said_and_never_a_panic() {
    let raw = sealed(Some(&ada()), ADA, "the plan");
    for end in (0..raw.len()).step_by(7) {
        let limits = Limits::default();
        let own = Own(vec![me()]);
        let ask = Reader { engine: &FakeEngine, own: &own, certs: &friends(), shown_from: ADA, now: NOW, limits: &limits };
        if let Ok(reading) = read(&raw[..end], &ask, &mut rng()) {
            for section in &reading.sections {
                assert!(end > raw.len() - 60 || !shown(section).contains("the plan"), "{end}");
            }
        }
        let _ = look(&raw[..end], &limits);
    }
}

#[test]
fn encryption_is_seen_from_outside_through_encodings_and_nesting() {
    let limits = Limits::default();
    let armored = armor::write(Kind::Message, b"\xffx");
    use base64::Engine as _;
    let hidden = base64::engine::general_purpose::STANDARD.encode(&armored);
    let cases = [
        String::from_utf8(sealed(None, ADA, "x")).unwrap(),
        format!("Content-Type: text/plain\r\n\r\n{armored}"),
        format!("Content-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\n\r\n{hidden}\r\n"),
        format!("Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: message/rfc822\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--b--", base64::engine::general_purpose::STANDARD.encode(format!("Content-Type: text/html\r\n\r\n{armored}"))),
        String::from("Content-Type: Application/PKCS7-mime; name=smime.p7m\r\n\r\nx"),
        // Broken on purpose: judged by its words.
        String::from("Content-Type: a/b\r\nContent-Type: multipart/encrypted; protocol=\"APPLICATION/PGP-encrypted\"\r\n\r\nx"),
    ];
    for raw in &cases {
        assert!(look(raw.as_bytes(), &limits).encrypted, "{raw}");
        assert!(!Rules::from_outside(look(raw.as_bytes(), &limits)).keep_text);
    }
    assert_eq!(look(&mail(ADA, "Hi", "a PGP message"), &limits), Look::default());
}

#[test]
fn the_number_of_opened_parts_is_capped() {
    let data = armor::write(Kind::Message, &FakeEngine.seal(b"x", &[&me().cert], None, NOW, &mut rng()).unwrap());
    let reading = read_mine(&mail(ADA, "Hi", &data.repeat(12)));
    let open = reading.sections.iter().filter(|s| matches!(s.content, Content::Message(_))).count();
    assert_eq!((reading.sections.len(), open), (12, 8));
}

/// The subject inside a signed part is the message's only when the sender signed it.
#[test]
fn a_foreign_signature_does_not_change_the_subject() {
    let limits = Limits::default();
    for (signer, subject) in [(ada(), "Inside"), (eve(), "Outside")] {
        let raw = writer(Some(&signer), &limits).signed(&mail(ADA, "Inside", "x"), &mut rng()).unwrap();
        let raw = String::from_utf8(raw).unwrap().replacen("Subject: Inside\r\n", "Subject: Outside\r\n", 1);
        let section = shown(&read_mine(raw.as_bytes()).sections[0]);
        assert!(section.contains(&format!("Subject: {subject}\r\n")) && section.matches("Subject: ").count() == 1, "{section}");
    }
}
