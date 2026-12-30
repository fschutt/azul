//! The text forms of the strong lane: a contact card, a request, a share and a reply. The keys are
//! made from fixed seeds and are throw-away test keys.

use super::recovery::{seal_share, split, ContactsSecret};
use super::texts::*;
use super::*;
use crate::envelope::RecoveryMethod;
use crate::ids::MemberId;
use crate::recovery::contacts::hex_lower;
use crate::recovery::{ContactKey, RecoveryError, RequestKey, MAX_TEXT_LEN};
use crate::seam::SeededEntropy;

struct Party {
    keys: StrongKeys,
    device: DeviceId,
}

fn party(seed: u64, device: u8) -> Party {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("strong keys");
    Party { keys, device: DeviceId::from_bytes([device; 16]) }
}

fn public_of(party: &Party) -> StrongPublic {
    party.keys.public().expect("public keys")
}

fn directory(parties: &[&Party]) -> MapStrongDirectory {
    let mut dir = MapStrongDirectory::new();
    for party in parties {
        dir.insert_active(party.device, public_of(party).verify);
    }
    dir
}

fn signer(party: &Party) -> Signer<'_> {
    Signer { device: &party.device, keys: &party.keys }
}

fn share_ctx() -> Ctx {
    Ctx::recovery(&MemberId::from_bytes([7u8; 16]), RecoveryMethod::Share)
}

/// A share of a fixed code, sealed by `owner` to `contact`.
fn sealed_share(owner: &Party, contact: &Party) -> (StrongEnvelope, Vec<u8>) {
    let secret = ContactsSecret::generate(&mut SeededEntropy::from_u64(1)).expect("a secret");
    let shares = split(&secret, 2, 3, &mut SeededEntropy::from_u64(2)).expect("shares");
    let sealed = seal_share(&Policy::strongest(), &shares[0], &public_of(contact).kem, &share_ctx(), &signer(owner), &mut SeededEntropy::from_u64(3)).expect("sealed");
    (sealed, shares[0].to_bytes().to_vec())
}

#[test]
fn a_contact_card_is_4291_bytes_of_hex_under_its_prefix_and_marker() {
    let card = public_of(&party(1, 1));
    let text = contact_text(&card);
    assert!(text.starts_with("azlin-contact:s3:"));
    assert_eq!(text.len(), "azlin-contact:s3:".len() + 2 * 4291);
    assert!(text.len() < MAX_TEXT_LEN);
    assert_eq!(contact_from_text(&text).expect("reads back"), card);
    // A paste: white space around it and line breaks inside it.
    let broken: Vec<&str> = text.as_bytes().chunks(76).map(|line| core::str::from_utf8(line).expect("ascii")).collect();
    let pasted = format!("  {}\n", broken.join("\n"));
    assert_eq!(contact_from_text(&pasted).expect("a paste"), card);
}

#[test]
fn a_request_is_the_kem_key_of_suite_3() {
    let kem = public_of(&party(2, 2)).kem;
    let text = request_text(&kem).expect("a text");
    assert!(text.starts_with("azlin-recover:s3:"));
    assert_eq!(text.len(), "azlin-recover:s3:".len() + 2 * 1665);
    assert_eq!(request_from_text(&text).expect("reads back"), kem);
    // A key of another suite has no text.
    let other = KemPublic { suite: SuiteId(1), bytes: vec![0u8; 32] };
    assert_eq!(request_text(&other), Err(StrongError::Crypto(CryptoError::UnknownSuite(1))));
    // A text of the right marker and a wrong length is refused.
    let short = format!("azlin-recover:s3:{}", "00".repeat(1664));
    assert_eq!(request_from_text(&short), Err(StrongError::Malformed("text-request-length")));
}

#[test]
fn a_share_and_a_reply_are_a_sealed_envelope_as_text() {
    let policy = Policy::strongest();
    let (owner, contact) = (party(1, 1), party(2, 2));
    let (sealed, share_bytes) = sealed_share(&owner, &contact);
    let size = sealed.to_bytes().len();
    assert!((6_000..7_000).contains(&size), "a strong share is about 6.6 KB, not {size}");

    let text = share_text(&sealed).expect("a text");
    assert!(text.starts_with("azlin-share:s3:"));
    assert_eq!(text.len(), "azlin-share:s3:".len() + 2 * size);
    assert!(text.len() < MAX_TEXT_LEN);
    let back = share_from_text(&policy, &text).expect("reads back");
    assert_eq!(back.to_bytes(), sealed.to_bytes());
    // The contact opens what the text carried.
    let dir = directory(&[&owner]);
    let opened = super::recovery::open_share(&policy, &back, &contact.keys, &share_ctx(), &dir, VerifyAt::Now).expect("opens");
    assert_eq!(opened.to_bytes().to_vec(), share_bytes);

    let reply = reply_text(&sealed).expect("a reply");
    assert!(reply.starts_with("azlin-share-reply:s3:"));
    assert_eq!(reply_from_text(&policy, &reply).expect("reads back").to_bytes(), sealed.to_bytes());
    // One form is not the other.
    assert_eq!(share_from_text(&policy, &reply), Err(StrongError::Code(RecoveryError::TextPrefix)));
    assert_eq!(reply_from_text(&policy, &text), Err(StrongError::Code(RecoveryError::TextPrefix)));
}

#[test]
fn only_a_share_has_a_share_text() {
    let policy = Policy::strongest();
    let (owner, contact) = (party(1, 1), party(2, 2));
    let member_key_ctx = Ctx::member_key(&MemberId::from_bytes([7u8; 16]));
    let other = wrap(&policy, &Target { to: &public_of(&contact).kem, ctx: &member_key_ctx }, b"a member key of thirty-two bytes", &signer(&owner), &mut SeededEntropy::from_u64(4)).expect("a wrap");
    assert_eq!(share_text(&other), Err(StrongError::Code(RecoveryError::WrongCtx)));
    assert_eq!(reply_text(&other), Err(StrongError::Code(RecoveryError::WrongCtx)));
    // A text that somebody made by hand is refused on reading as well.
    let forged = format!("azlin-share:s3:{}", hex_lower(&other.to_bytes()));
    assert_eq!(share_from_text(&policy, &forged), Err(StrongError::Code(RecoveryError::WrongCtx)));
}

#[test]
fn the_old_forms_and_the_strong_forms_are_told_apart() {
    let strong = contact_text(&public_of(&party(1, 1)));
    let kind = text_kind(&strong).expect("a kind");
    assert_eq!(kind, TextKind { form: TextForm::Contact, strong: true });
    assert!(!kind.rotate());

    let old = format!("azlin-contact:{}", "ab".repeat(32));
    let kind = text_kind(&old).expect("a kind");
    assert_eq!(kind, TextKind { form: TextForm::Contact, strong: false });
    assert!(kind.rotate());

    for (prefix, form) in [("azlin-recover:", TextForm::Request), ("azlin-share:", TextForm::Share), ("azlin-share-reply:", TextForm::Reply)] {
        assert_eq!(text_kind(&format!("{prefix}s3:00")), Ok(TextKind { form, strong: true }));
        assert_eq!(text_kind(&format!("{prefix}00")), Ok(TextKind { form, strong: false }));
    }

    // The old readers refuse a strong text, and these readers refuse an old one.
    assert!(ContactKey::from_text(&strong).is_err());
    assert!(RequestKey::from_text(&format!("azlin-recover:s3:{}", "00".repeat(32))).is_err());
    assert_eq!(contact_from_text(&old), Err(StrongError::Malformed("text-marker")));

    // Another suite is an error, a wrong prefix is an error, a text over the limit is an error.
    assert_eq!(text_kind("azlin-contact:s4:00"), Err(StrongError::Malformed("text-marker")));
    assert_eq!(text_kind("azlin-nothing:00"), Err(StrongError::Code(RecoveryError::TextPrefix)));
    assert_eq!(text_kind(&"a".repeat(MAX_TEXT_LEN + 1)), Err(StrongError::Code(RecoveryError::TextTooLong)));
}

#[test]
fn a_wrong_text_is_an_error_and_never_a_panic() {
    let text = contact_text(&public_of(&party(1, 1)));
    let prefix = "azlin-contact:s3:";
    // Upper case digits, an odd count, a cut, a tail, nothing after the marker.
    let upper = format!("{prefix}{}", text[prefix.len()..].to_uppercase());
    assert_eq!(contact_from_text(&upper), Err(StrongError::Code(RecoveryError::TextDigit)));
    assert_eq!(contact_from_text(&text[..text.len() - 1]), Err(StrongError::Code(RecoveryError::TextLength)));
    assert!(contact_from_text(&text[..text.len() - 2]).is_err());
    assert!(contact_from_text(&format!("{text}00")).is_err());
    assert_eq!(contact_from_text(prefix), Err(StrongError::Code(RecoveryError::TextLength)));
    assert_eq!(contact_from_text(&format!("{text}{}", "0".repeat(MAX_TEXT_LEN))), Err(StrongError::Code(RecoveryError::TextTooLong)));
    assert!(contact_from_text("azlin-contact:s3:\u{e9}").is_err());
    // A cut anywhere is an error.
    for cut in (0..text.len()).step_by(211) {
        assert!(contact_from_text(&text[..cut]).is_err(), "cut at {cut}");
    }
}
