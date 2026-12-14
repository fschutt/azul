//! The AZC1 box through the named reader of `azlin-crypto`: a box made by hand with the framing
//! the format fixes, a golden box, what the key of an old keyring entry opens, and how big a new
//! box is.

use azul_crypto::compat::{legacy_seal_azlin_contact_box_v1, x25519_public_of};

use super::*;
use crate::crypto::keys::{MemberPublic, MemberSecret};

/// The bytes of a new box beside its JSON: the AZX header, the keys, the nonce and the tag. Measured.
const ENVELOPE_OVERHEAD: usize = 1733;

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
    // A reply goes to a request key, a suite 3 key. A share for a contact goes to a suite 4 key
    // (contacts_file_test.rs).
    let key = MemberKey::generate().unwrap();
    let public = ContactPublic::of_key(&key).unwrap();
    let sealed = seal(KIND_REPLY, &golden_share(), "Felix", &public).unwrap();
    assert_eq!(&sealed[..4], b"AZX\x01", "the AZX header, kind Envelope");
    assert_eq!(&sealed[5..7], &[0, 3], "the suite 3");
    assert_eq!(recipient_of(KIND_REPLY, &sealed).unwrap(), public.id(), "the header names the key");
    let json_len = golden_json().len();
    assert_eq!(sealed.len(), json_len + ENVELOPE_OVERHEAD, "the envelope's bytes beside the JSON");
}

/// A box of the version before (AZC1), kept as bytes: share 2 of a split `01020304`, with the label
/// `Felix`, for the key `[0x33; 32]`, written with the ephemeral key `[0x5a; 32]` and the nonce
/// `[0xa5; 24]` by the code before the box became an envelope.
const GOLDEN_BOX: &str = concat!(
    "415a4331017b0d47d93427f8311160781c7c733fd89f88970aef490d8aa0ee19a4cb8a1b14b0d08f35b4683381489afb",
    "32825e59152d47d19bc9e050d6d5a954984c9d1e2ca5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5b54e07",
    "b6998cf2b543bbce3cc877126984534b030f78c39f17b0da3a1b9dcb009ee9adc8851000d1a01eb4247eeac8c0d8382f",
    "695734505c199a172ddd0e5400fc3061c5c9032437330d494e474532fc35694b7e24515554306e72c1",
);

/// The id the keyring names the key `[0x33; 32]` by.
const GOLDEN_RECIPIENT_ID: &str = "9bf44a63b6c2aad676253e1288435128";

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

#[test]
fn the_golden_box_is_what_the_old_sealer_makes_from_the_same_inputs() {
    let to = MemberSecret::from_bytes(RECIPIENT);
    assert_eq!(boxed(KIND_SHARE, &to.public(), &golden_json()), unhex(GOLDEN_BOX));
}

#[test]
fn the_golden_box_opens_with_the_key_of_an_old_keyring_entry_and_only_with_it() {
    let bytes = unhex(GOLDEN_BOX);
    assert_eq!(&bytes[..4], b"AZC1");
    assert_eq!(bytes.len(), HEADER_LEN + golden_json().len() + TAG_LEN);
    let (share, label) = open(KIND_SHARE, &bytes, &old_key(RECIPIENT)).unwrap();
    assert_eq!(share, golden_share());
    assert_eq!(label, "Felix");
    assert_eq!(open(KIND_SHARE, &bytes, &old_key([0x34; 32])).unwrap_err(), CryptoError::WrongKey);
    assert!(open(KIND_REPLY, &bytes, &old_key(RECIPIENT)).is_err(), "a share is not a reply");
    let text = format!("{SHARE_PREFIX}{}", GOLDEN_BOX);
    assert_eq!(share_recipient(&text).as_deref(), Some(GOLDEN_RECIPIENT_ID));
    assert_eq!(open_share(&text, &old_key(RECIPIENT)).unwrap().0, golden_share());
}
