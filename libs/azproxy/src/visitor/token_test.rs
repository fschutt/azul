use azul_crypto::rng::OsRng;
use serde_json::json;

use super::*;
use crate::visitor::access::Settings;

const NOW: u64 = 1_800_000_000;

fn access(site: &str) -> Access {
    Access::first(site, vec![crate::records::ForServer::alone("00112233445566778899aabbccddeeff")], Settings::default(), NOW, &mut OsRng).unwrap()
}

#[test]
fn a_sealed_text_opens_for_its_purpose_its_host_and_its_ring_only() {
    let mut access = access("a.example.org");
    let ring = Ring::new(&access).unwrap();
    let claims = json!({"u": "7", "c": {"user.id": 7}});
    let text = ring.seal(Purpose::Token, &claims, NOW).unwrap();
    assert_eq!(ring.open(Purpose::Token, &text, NOW), Some(claims.clone()));
    assert_eq!(ring.seal(Purpose::Token, &claims, NOW).unwrap(), text, "the same claims are the same token");
    for other in [Purpose::Session, Purpose::Flow, Purpose::Mail, Purpose::Invite, Purpose::Challenge, Purpose::Known, Purpose::Share] {
        assert_eq!(ring.open(other, &text, NOW), None, "{other:?}");
        assert_ne!(ring.seal(other, &claims, NOW).unwrap(), text);
    }
    // The same keys under another host.
    access.site = "b.example.org".to_string();
    assert_eq!(Ring::new(&access).unwrap().open(Purpose::Token, &text, NOW), None);
    assert_eq!(format!("{ring:?}"), "Ring(a.example.org, 1 keys)");
}

#[test]
fn no_changed_byte_passes() {
    let ring = Ring::new(&access("a.example.org")).unwrap();
    let text = ring.seal(Purpose::Token, &json!({"u": "7"}), NOW).unwrap();
    let bytes = crate::acme::unbase64(&text, true).unwrap();
    for at in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        assert_eq!(ring.open(Purpose::Token, &base64url(&changed), NOW), None, "byte {at}");
    }
    for cut in 0..bytes.len() {
        assert_eq!(ring.open(Purpose::Token, &base64url(&bytes[..cut]), NOW), None, "cut at {cut}");
    }
    assert!(ring.seal(Purpose::Token, &json!({"u": "x".repeat(MAX_TEXT)}), NOW).is_err());
}

#[test]
fn a_person_has_one_id_for_the_life_of_the_site_and_another_one_elsewhere() {
    let first = access("a.example.org");
    let id = Ring::new(&first).unwrap().subject(&[b"idp", b"https://id.example.org", b"7"]);
    assert_eq!(id.len(), 32);
    let later = first.rotated(NOW, &mut OsRng).unwrap().signed_out(NOW + 1, &mut OsRng).unwrap();
    assert_eq!(Ring::new(&later).unwrap().subject(&[b"idp", b"https://id.example.org", b"7"]), id);
    assert_ne!(Ring::new(&first).unwrap().subject(&[b"idp", b"https://id.example.or", b"g7"]), id);
    assert_ne!(Ring::new(&access("a.example.org")).unwrap().subject(&[b"idp", b"https://id.example.org", b"7"]), id);
}

#[test]
fn a_key_opens_until_the_last_session_under_it_has_ended_and_no_longer() {
    use crate::visitor::access::{KEY_LEAD_SECONDS, MAX_SESSION_HOURS};
    let two = access("a.example.org").rotated(NOW, &mut OsRng).unwrap();
    let ring = Ring::new(&two).unwrap();
    let old = ring.seal(Purpose::Session, &json!({"u": "7"}), NOW).unwrap();
    let new = ring.seal(Purpose::Session, &json!({"u": "7"}), NOW + KEY_LEAD_SECONDS).unwrap();
    assert_ne!(old, new);
    let end = NOW + KEY_LEAD_SECONDS + MAX_SESSION_HOURS * 3_600 + KEY_LEAD_SECONDS;
    assert!(ring.open(Purpose::Session, &old, end - 1).is_some());
    assert_eq!(ring.open(Purpose::Session, &old, end), None);
    assert!(ring.open(Purpose::Session, &new, end).is_some());
}
