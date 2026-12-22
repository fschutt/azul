use azul_crypto::rng::testing::SeqRng;

use super::*;
use crate::fake::FakeEngine;

fn rng() -> SeqRng {
    SeqRng::counting(1, 100_000)
}

fn message(body: &str) -> Vec<u8> {
    format!("From: Me <me@example.org>\r\nTo: ada@example.org\r\nBcc: dan@example.org\r\nSubject: Secret plan\r\nUser-Agent: AzMail\r\n{body}")
        .into_bytes()
}

fn writer<'a>(signer: Option<&'a SecretKey>, limits: &'a Limits) -> Writer<'a> {
    Writer { engine: &FakeEngine, signer, autocrypt: Some("addr=me@example.org; keydata=\r\n aGk=".into()), gossip: Vec::new(), now: 5000, limits }
}

#[test]
fn an_encrypted_message_has_the_structure_of_rfc_3156_and_says_nothing_outside() {
    let (me, ada, limits) = (FakeEngine::key(2, "me@example.org"), FakeEngine::key(1, "ada@example.org"), Limits::default());
    let raw =
        writer(Some(&me), &limits).encrypted(&message("Content-Type: text/plain\r\n\r\nthe body\r\n"), &[&ada.cert, &me.cert], &mut rng()).unwrap();
    let text = String::from_utf8(raw.clone()).unwrap();
    for hidden in ["Secret plan", "the body", "dan@", "AzMail"] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
    let entity = Entity::parse(&raw, &limits).unwrap();
    assert_eq!(entity.one("subject").unwrap().unwrap().value(), "...");
    assert_eq!(entity.one("autocrypt").unwrap().unwrap().value(), "addr=me@example.org; keydata= aGk=");
    let kind = entity.content_type().unwrap();
    assert!(kind.kind == "multipart/encrypted" && kind.param_is("protocol", "application/pgp-encrypted"));
    let parts = entity.parts(&limits).unwrap();
    assert_eq!(parts.len(), 2);
    let version = Entity::parse(parts[0], &limits).unwrap();
    assert_eq!((version.content_type().unwrap().kind.as_str(), version.body), ("application/pgp-encrypted", &b"Version: 1\r\n"[..]));
}

#[test]
fn a_kept_copy_opens_with_the_own_key_and_has_the_bcc_inside() {
    let (me, limits) = (FakeEngine::key(2, "me@example.org"), Limits::default());
    let raw = writer(Some(&me), &limits).kept(&message("\r\nthe body\r\n"), &me.cert, &mut rng()).unwrap();
    let text = String::from_utf8(raw.clone()).unwrap();
    for hidden in ["Secret plan", "the body", "dan@", "ada@", "Autocrypt"] {
        assert!(!text.contains(hidden), "{hidden} in {text}");
    }
    let block = armor::blocks(&raw, &limits).unwrap().remove(0);
    let opened = FakeEngine.open(&block.data, &me, &crate::engine::NoCerts, 5000, &limits, &mut rng()).unwrap();
    assert!(opened.signatures.is_empty());
    let inside = String::from_utf8(opened.plain.expose().to_vec()).unwrap();
    assert!(inside.contains("Bcc: dan@example.org\r\n") && inside.contains("To: ada@example.org\r\n") && inside.contains("the body"));
}

#[test]
fn what_a_server_could_change_is_sent_as_base64() {
    let limits = Limits::default();
    let long = "x".repeat(991);
    for body in ["From me", "blank at the end ", "tab\t", "gr\u{fc}n", long.as_str(), "zero\0", "cr\rcr"] {
        let raw = format!("Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{body}\r\nend\r\n");
        let out = seven_bit(raw.as_bytes(), &limits, 0).unwrap();
        let entity = Entity::parse(&out, &limits).unwrap();
        assert!(passes(entity.body) && out.is_ascii(), "{body:?}");
        assert_eq!(entity.one("content-transfer-encoding").unwrap().unwrap().value(), "base64", "{body:?}");
        assert_eq!(entity.decoded().unwrap(), format!("{body}\r\nend\r\n").into_bytes());
    }
    let good = b"Content-Type: text/plain\r\n\r\nFromage is fine\r\n- a dash\r\n";
    assert_eq!(seven_bit(good, &limits, 0).unwrap(), good);
}

#[test]
fn the_leaves_of_a_multipart_are_looked_at_one_by_one() {
    let limits = Limits::default();
    let raw = "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\r\nplain\r\n--b\r\nContent-Type: multipart/alternative; boundary=c\r\n\r\n--c\r\n\r\nFrom x\r\n--c--\r\n--b--\r\n";
    let out = String::from_utf8(seven_bit(raw.as_bytes(), &limits, 0).unwrap()).unwrap();
    assert!(out.contains("\r\n\r\nplain\r\n--b\r\n") && !out.contains("From x") && out.contains("RnJvbSB4\r\n"), "{out}");
    assert_eq!(Entity::parse(out.as_bytes(), &limits).unwrap().parts(&limits).unwrap().len(), 2);
    assert!(seven_bit("X: \u{fc}\r\n\r\nx".as_bytes(), &limits, 0).is_err());
    let shallow = Limits { mime_depth: 0, ..limits };
    assert!(matches!(seven_bit(raw.as_bytes(), &shallow, 0), Err(Error::TooLarge { what: "mime-depth", .. })));
}

#[test]
fn signing_needs_a_key_and_a_field_cannot_be_smuggled_in() {
    let (me, limits) = (FakeEngine::key(2, "me@example.org"), Limits::default());
    assert_eq!(writer(None, &limits).signed(&message("\r\nx"), &mut rng()), Err(Error::KeyMissing));
    let bad = Writer { autocrypt: Some("x\r\nBcc: y".into()), ..writer(Some(&me), &limits) };
    assert_eq!(bad.signed(&message("\r\nx"), &mut rng()), Err(Error::Malformed("autocrypt")));
}
