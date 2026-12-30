//! The key of a file request, from a manager to somebody who may only send files.

use super::check::{Expected, SealedBy};
use super::hierarchy::new_group_key;
use super::request::{open_request_key, request_ctx, wrap_request_key, Kept, NoRequestKey, RequestKey};
use super::space::ENVELOPE_MOST;
use super::*;
use crate::ids::{Epoch, RequestId};
use crate::seam::SeededEntropy;
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::registry::SUITE_HYBRID_768;

struct Device {
    id: DeviceId,
    keys: StrongKeys,
    public: StrongPublic,
}

fn device(number: u8) -> Device {
    let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(u64::from(number))).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).expect("keys");
    let public = keys.public().expect("public halves");
    Device { id: DeviceId::from_bytes([number; 16]), keys, public }
}

/// A key pair to which files are sealed: its public half.
fn key(seed: u64) -> KemPublic {
    new_group_key(STRONG_SUITE, &mut SeededEntropy::from_u64(seed)).expect("a key").0
}

const INBOX: RequestId = RequestId::from_bytes([7; 16]);

fn seal_inbox(manager: &Device, inbox: &KemPublic, to: &Device) -> StrongEnvelope {
    let signer = Signer { device: &manager.id, keys: &manager.keys };
    let mut ent = SeededEntropy::from_u64(5);
    wrap_request_key(&Policy::strongest(), &INBOX, inbox, &to.public.kem, &signer, &mut ent).expect("sealed")
}

fn open_with(mail: &Device, envelope: &StrongEnvelope, request: &RequestId, by: &Device, kept: Kept) -> Result<RequestKey, NoRequestKey> {
    let by = SealedBy { device: &by.id, keys: &by.public.verify };
    open_request_key(&Policy::strongest(), envelope, request, &by, kept, mail.keys.kem_secret())
}

/// Opens the first envelope for a request.
fn open_as(mail: &Device, envelope: &StrongEnvelope, request: &RequestId, by: &Device) -> Result<RequestKey, StrongError> {
    open_with(mail, envelope, request, by, Kept::NoneYet).map_err(|why| match why {
        NoRequestKey::Envelope(why) => why,
        NoRequestKey::AnotherKey { .. } => panic!("no key was kept"),
    })
}

#[test]
fn somebody_who_may_only_send_files_gets_the_key_of_his_request() {
    let (manager, mail, inbox) = (device(1), device(2), key(3));
    let envelope = seal_inbox(&manager, &inbox, &mail);
    let opened = open_as(&mail, &envelope, &INBOX, &manager).expect("opens");
    assert_eq!(opened, RequestKey { id: KeyId::of_kem(&inbox), key: inbox.clone() });

    // The server compares it with the key in the list of the space, and needs no secret for that.
    let (listed, to) = (KeyId::of_sealing(inbox.suite, &inbox.bytes), KeyId::of_kem(&mail.public.kem));
    let ctx = request_ctx(&INBOX, &listed);
    assert_eq!(ctx.to_string(), format!("request/{INBOX}/1/{listed}"));
    let expected = Expected { ctx: &ctx, to: &to, signer: &manager.id, keys: &manager.public.verify };
    assert_eq!(envelope.check(&Policy::strongest(), &expected), Ok(()));
    let read = StrongEnvelope::from_bytes(&Policy::strongest(), &envelope.to_bytes()).expect("an envelope");
    assert_eq!(read, envelope);
}

#[test]
fn the_key_of_a_request_fits_into_a_message() {
    let envelope = seal_inbox(&device(1), &key(3), &device(2)).to_bytes();
    assert!(envelope.len() <= ENVELOPE_MOST, "{} bytes", envelope.len());
}

#[test]
fn a_key_that_the_manager_did_not_seal_is_not_taken() {
    let (manager, server, mail, inbox) = (device(1), device(9), device(2), key(3));
    // A hacked server wants to read what the mail server sends. It seals a key of its own to him.
    let mut own = seal_inbox(&server, &key(4), &mail);
    assert_eq!(open_as(&mail, &own, &INBOX, &manager), Err(StrongError::OtherSigner));
    own.signer = manager.id;
    assert!(matches!(open_as(&mail, &own, &INBOX, &manager), Err(StrongError::Unverified(_))));

    // It takes the one of another request, and one for another receiver.
    let envelope = seal_inbox(&manager, &inbox, &mail);
    let scans = RequestId::from_bytes([8; 16]);
    assert_eq!(open_as(&mail, &envelope, &scans, &manager), Err(StrongError::CtxMismatch));
    let mut renamed = envelope.clone();
    renamed.ctx = request_ctx(&scans, &envelope.ctx.key);
    assert!(matches!(open_as(&mail, &renamed, &scans, &manager), Err(StrongError::Unverified(_))));
    assert_eq!(open_as(&device(3), &envelope, &INBOX, &manager), Err(StrongError::OtherRecipient));
}

#[test]
fn another_key_of_the_same_manager_for_the_same_request_is_an_alarm() {
    let (manager, server, mail) = (device(1), device(9), device(2));
    let (inbox, other) = (key(3), key(4));
    let first = open_as(&mail, &seal_inbox(&manager, &inbox, &mail), &INBOX, &manager).expect("the first key");
    let kept = Kept::Is(first.id);

    // The same key, sealed once more, for example for a second look after a restart.
    let again = seal_inbox(&manager, &inbox, &mail);
    assert_eq!(open_with(&mail, &again, &INBOX, &manager, kept), Ok(first.clone()));

    // The same manager seals another key. Everything in this envelope is right except that it is not the first.
    let second = seal_inbox(&manager, &other, &mail);
    assert_eq!(open_as(&mail, &second, &INBOX, &manager).expect("a good envelope").key, other);
    let alarm = NoRequestKey::AnotherKey { kept: first.id, sealed: KeyId::of_kem(&other) };
    assert_eq!(open_with(&mail, &second, &INBOX, &manager, kept), Err(alarm));

    // A server that seals a key by itself is no alarm about the manager: the envelope is only refused.
    let own = seal_inbox(&server, &other, &mail);
    let refused = NoRequestKey::Envelope(StrongError::OtherSigner);
    assert_eq!(open_with(&mail, &own, &INBOX, &manager, kept), Err(refused));
}

#[test]
fn a_manager_sees_at_once_that_the_key_of_a_request_is_too_weak() {
    let (manager, mail) = (device(1), device(2));
    let (weak, _) = kem_keygen_from_seed(SUITE_HYBRID_768, &[5; 32]).expect("a weaker key pair");
    let signer = Signer { device: &manager.id, keys: &manager.keys };
    let mut ent = SeededEntropy::from_u64(5);
    let sealed = wrap_request_key(&Policy::strongest(), &INBOX, &weak, &mail.public.kem, &signer, &mut ent);
    assert!(matches!(sealed, Err(StrongError::Crypto(CryptoError::Refused(_)))), "{sealed:?}");

    // A device with other rules has sealed it all the same. The receiver sees it before his first file.
    let inside = [&weak.suite.0.to_be_bytes()[..], &weak.bytes].concat();
    let ctx = request_ctx(&INBOX, &KeyId::of_kem(&weak));
    let target = Target { to: &mail.public.kem, ctx: &ctx };
    let envelope = wrap(&Policy::strongest(), &target, &inside, &signer, &mut ent).expect("sealed");
    let opened = open_as(&mail, &envelope, &INBOX, &manager);
    assert!(matches!(opened, Err(StrongError::Crypto(CryptoError::Refused(_)))), "{opened:?}");
}

#[test]
fn the_key_inside_is_the_one_that_the_envelope_names() {
    let (manager, mail, inbox) = (device(1), device(2), key(3));
    let named = KeyId::of_kem(&inbox);
    let signer = Signer { device: &manager.id, keys: &manager.keys };
    let seal = |ctx: &Ctx, inside: &[u8]| {
        let target = Target { to: &mail.public.kem, ctx };
        wrap(&Policy::strongest(), &target, inside, &signer, &mut SeededEntropy::from_u64(6)).expect("sealed")
    };
    let bytes = |key: &KemPublic| [&key.suite.0.to_be_bytes()[..], &key.bytes].concat();
    let ctx = request_ctx(&INBOX, &named);

    assert_eq!(open_as(&mail, &seal(&ctx, &bytes(&inbox)), &INBOX, &manager).expect("opens").key, inbox);
    assert_eq!(open_as(&mail, &seal(&ctx, &bytes(&key(4))), &INBOX, &manager), Err(StrongError::CtxMismatch));
    assert_eq!(open_as(&mail, &seal(&ctx, &[0]), &INBOX, &manager), Err(StrongError::Malformed("request-key")));
    let short = &bytes(&inbox)[..100];
    assert!(matches!(open_as(&mail, &seal(&ctx, short), &INBOX, &manager), Err(StrongError::Crypto(_))));
    let second = Ctx { epoch: Epoch::new(2).expect("a number"), ..ctx };
    assert_eq!(open_as(&mail, &seal(&second, &bytes(&inbox)), &INBOX, &manager), Err(StrongError::CtxMismatch));
}
