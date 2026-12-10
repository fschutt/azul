//! The AZC1 box through the named reader of `azul-crypto`: a box made by hand with the framing
//! the format fixes, and the numbers of that framing.

use azul_crypto::compat::legacy_seal_azlin_contact_box_v1;

use super::*;

/// A box of `kind` for `to`, made by hand: the magic, the kind, the recipient, the ephemeral
/// public key, the nonce, the sealed JSON. Throw-away keys of this test.
fn boxed(kind: u8, to: &MemberPublic, json: &str) -> Vec<u8> {
    let (ephemeral, nonce) = ([0x5au8; 32], [0xa5u8; 24]);
    let ephemeral_public = x25519_public_of(&ephemeral);
    let aad = box_aad(kind, &to.0, &ephemeral_public);
    let sealed = legacy_seal_azlin_contact_box_v1(box_context(kind), &ephemeral, &to.0, &nonce, &aad, json.as_bytes()).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.push(kind);
    out.extend_from_slice(&to.0);
    out.extend_from_slice(&ephemeral_public);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    out
}

fn share() -> CodeShare {
    CodeShare::split(&RecoveryCode::from_bytes([7u8; RECOVERY_CODE_LEN])).unwrap().remove(1)
}

#[test]
fn the_framing_of_a_box_is_93_bytes_and_a_tag_around_the_json() {
    assert_eq!(HEADER_LEN, 4 + 1 + 32 + 32 + 24);
    assert_eq!(HEADER_LEN, 93);
    let to = MemberSecret::generate().unwrap();
    let json = format!(r#"{{"v":1,"share":"{}","label":"Felix"}}"#, to_hex(&share().to_bytes()));
    let bytes = boxed(KIND_SHARE, &to.public(), &json);
    assert_eq!(bytes.len(), HEADER_LEN + json.len() + TAG_LEN);
}

#[test]
fn a_box_made_by_hand_opens_as_a_share_and_as_nothing_else() {
    let to = MemberSecret::generate().unwrap();
    // One share: a split draws its polynomial at random, so a second call makes another share.
    let wanted = share();
    let json = format!(r#"{{"v":1,"share":"{}","label":"Felix"}}"#, to_hex(&wanted.to_bytes()));
    let text = format!("{SHARE_PREFIX}{}", to_hex(&boxed(KIND_SHARE, &to.public(), &json)));
    assert_eq!(share_recipient(&text), Some(to.public()));
    let (opened, label) = open_share(&text, &to).unwrap();
    assert_eq!((opened, label.as_str()), (wanted, "Felix"));
    // Another key, and the share's text read as a reply.
    assert_eq!(open_share(&text, &MemberSecret::generate().unwrap()).unwrap_err(), CryptoError::WrongKey);
    let as_reply = format!("{REPLY_PREFIX}{}", &text[SHARE_PREFIX.len()..]);
    assert!(matches!(open_reply(&as_reply, &to), Err(CryptoError::Damaged(_))));
}

#[test]
fn a_box_sealed_under_the_other_kinds_context_does_not_open() {
    let to = MemberSecret::generate().unwrap();
    let json = format!(r#"{{"v":1,"share":"{}"}}"#, to_hex(&share().to_bytes()));
    // The kind byte says share, the key was made under the reply's context.
    let (ephemeral, nonce) = ([0x5au8; 32], [0xa5u8; 24]);
    let ephemeral_public = x25519_public_of(&ephemeral);
    let aad = box_aad(KIND_SHARE, &to.public().0, &ephemeral_public);
    let sealed = legacy_seal_azlin_contact_box_v1(REPLY_BOX_CONTEXT, &ephemeral, &to.public().0, &nonce, &aad, json.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC);
    bytes.push(KIND_SHARE);
    bytes.extend_from_slice(&to.public().0);
    bytes.extend_from_slice(&ephemeral_public);
    bytes.extend_from_slice(&nonce);
    bytes.extend_from_slice(&sealed);
    let text = format!("{SHARE_PREFIX}{}", to_hex(&bytes));
    assert_eq!(open_share(&text, &to).unwrap_err(), CryptoError::WrongKey);
}
