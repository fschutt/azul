//! The AZC1 box through the named reader of `azul-crypto`: a box made by hand with the framing
//! the format fixes, a golden box, what the key of an old keyring entry opens, and how big a new
//! box is.

use azul_crypto::compat::{legacy_seal_azlin_contact_box_v1, x25519_public_of};

use super::*;
use crate::crypto::keys::{MemberPublic, MemberSecret};

/// The bytes of a new box beside its JSON. TEMPORARY: the runner tells.
const ENVELOPE_OVERHEAD: usize = 0;

/// Throw-away keys and bytes of these tests.
const RECIPIENT: [u8; 32] = [0x33; 32];
const EPHEMERAL: [u8; 32] = [0x5a; 32];
const NONCE: [u8; 24] = [0xa5; 24];

/// A box of `kind` for `to`, made by hand: the magic, the kind, the recipient, the ephemeral
/// public key, the nonce, the sealed JSON.
fn boxed(kind: u8, to: &MemberPublic, json: &str) -> Vec<u8> {
    let ephemeral_public = x25519_public_of(&EPHEMERAL);
    let aad = legacy_box_aad(kind, &to.0, &ephemeral_public);
    let sealed =
        legacy_seal_azlin_contact_box_v1(legacy_box_context(kind), &EPHEMERAL, &to.0, &NONCE, &aad, json.as_bytes())
            .unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.push(kind);
    out.extend_from_slice(&to.0);
    out.extend_from_slice(&ephemeral_public);
    out.extend_from_slice(&NONCE);
    out.extend_from_slice(&sealed);
    out
}

/// The share of the golden box: share 2 of a split `01020304`, a share of the bytes 0x10 to 0x1f.
fn golden_share() -> CodeShare {
    let mut bytes = vec![2u8, 1, 2, 3, 4];
    bytes.extend(0x10u8..0x20);
    CodeShare::from_bytes(&bytes).unwrap()
}

fn golden_json() -> String {
    format!(r#"{{"v":1,"share":"{}","label":"Felix"}}"#, to_hex(&golden_share().to_bytes()))
}

fn share() -> CodeShare {
    CodeShare::split(&RecoveryCode::from_bytes([7u8; RECOVERY_CODE_LEN])).unwrap().remove(1)
}

/// The key of an old keyring entry: the X25519 key of before suite 3 only.
fn old_key(secret: [u8; 32]) -> MemberKey {
    MemberKey::from_legacy(MemberSecret::from_bytes(secret))
}

#[test]
fn the_framing_of_a_box_of_the_version_before_is_93_bytes_and_a_tag_around_the_json() {
    assert_eq!(HEADER_LEN, 4 + 1 + 32 + 32 + 24);
    assert_eq!(HEADER_LEN, 93);
    let json = golden_json();
    let bytes = boxed(KIND_SHARE, &MemberSecret::from_bytes(RECIPIENT).public(), &json);
    assert_eq!(bytes.len(), HEADER_LEN + json.len() + TAG_LEN);
}

#[test]
fn a_box_of_the_version_before_opens_with_the_x25519_part_of_a_key_and_as_nothing_else() {
    let to = MemberSecret::from_bytes(RECIPIENT);
    // One share: a split draws its polynomial at random, so a second call makes another share.
    let wanted = share();
    let json = format!(r#"{{"v":1,"share":"{}","label":"Felix"}}"#, to_hex(&wanted.to_bytes()));
    let text = format!("{SHARE_PREFIX}{}", to_hex(&boxed(KIND_SHARE, &to.public(), &json)));
    assert_eq!(share_recipient(&text), Some(to.public().id()), "the id of the old key names it");
    let (opened, label) = open_share(&text, &old_key(RECIPIENT)).unwrap();
    assert_eq!((opened, label.as_str()), (wanted, "Felix"));
    // Another X25519 key, a key with a suite 3 part only, and the share's text read as a reply.
    assert_eq!(open_share(&text, &old_key([0x34; 32])).unwrap_err(), CryptoError::WrongKey);
    assert_eq!(open_share(&text, &MemberKey::generate().unwrap()).unwrap_err(), CryptoError::WrongKey);
    let as_reply = format!("{REPLY_PREFIX}{}", &text[SHARE_PREFIX.len()..]);
    assert!(matches!(open_reply(&as_reply, &old_key(RECIPIENT)), Err(CryptoError::Damaged(_))));
}

#[test]
fn a_box_sealed_under_the_other_kinds_context_does_not_open() {
    let to = MemberSecret::from_bytes(RECIPIENT);
    let json = golden_json();
    // The kind byte says share, the key was made under the reply's context.
    let ephemeral_public = x25519_public_of(&EPHEMERAL);
    let aad = legacy_box_aad(KIND_SHARE, &to.public().0, &ephemeral_public);
    let sealed =
        legacy_seal_azlin_contact_box_v1(REPLY_BOX_CONTEXT, &EPHEMERAL, &to.public().0, &NONCE, &aad, json.as_bytes())
            .unwrap();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC);
    bytes.push(KIND_SHARE);
    bytes.extend_from_slice(&to.public().0);
    bytes.extend_from_slice(&ephemeral_public);
    bytes.extend_from_slice(&NONCE);
    bytes.extend_from_slice(&sealed);
    let text = format!("{SHARE_PREFIX}{}", to_hex(&bytes));
    assert_eq!(open_share(&text, &old_key(RECIPIENT)).unwrap_err(), CryptoError::WrongKey);
}

#[test]
fn a_key_with_both_parts_opens_a_box_of_each_version() {
    let (old, new) = (old_key(RECIPIENT), MemberKey::generate().unwrap());
    // A request key from before suite 3 that has got its suite 3 part: it keeps the old part.
    let both = old.with_strong_key().unwrap();
    assert!(both.has_legacy_key() && both.has_strong_key());
    let (old_box, new_box) = (
        format!("{REPLY_PREFIX}{}", to_hex(&boxed(KIND_REPLY, &MemberSecret::from_bytes(RECIPIENT).public(), &golden_json()))),
        seal_reply(&golden_share(), &ContactPublic::of_key(&both).unwrap()).unwrap(),
    );
    assert_eq!(open_reply(&old_box, &both).unwrap(), golden_share());
    assert_eq!(open_reply(&new_box, &both).unwrap(), golden_share());
    assert_eq!(open_reply(&new_box, &new).unwrap_err(), CryptoError::WrongKey, "another key");
}

#[test]
fn a_new_box_is_an_envelope_for_the_key_it_is_sealed_to_and_its_size_is_known() {
    let key = MemberKey::generate().unwrap();
    let public = ContactPublic::of_key(&key).unwrap();
    let sealed = seal(KIND_SHARE, &golden_share(), "Felix", &public).unwrap();
    assert_eq!(&sealed[..4], b"AZX\x01", "the AZX header, kind Envelope");
    assert_eq!(&sealed[5..7], &[0, 3], "the suite 3");
    assert_eq!(recipient_of(KIND_SHARE, &sealed).unwrap(), public.id(), "the header names the key");
    let json_len = golden_json().len();
    assert_eq!(sealed.len(), json_len + ENVELOPE_OVERHEAD, "the envelope's bytes beside the JSON");
}

// TEMPORARY: prints the vectors. Removed once they are in the tests.
#[test]
#[ignore]
fn print_vectors() {
    let to = MemberSecret::from_bytes(RECIPIENT);
    println!("VEC azc1.box {}", to_hex(&boxed(KIND_SHARE, &to.public(), &golden_json())));
    println!("VEC azc1.recipient_id {}", to.public().id());
    let key = MemberKey::generate().unwrap();
    let public = ContactPublic::of_key(&key).unwrap();
    let sealed = seal(KIND_SHARE, &golden_share(), "Felix", &public).unwrap();
    println!("VEC azc1.new_overhead {}", sealed.len() - golden_json().len());
    println!("VEC azc1.new_len {}", sealed.len());
}
