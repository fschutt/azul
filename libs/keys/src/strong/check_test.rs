//! The check of an envelope by a server that has no key: what it lets through and what it refuses.

use super::check::Expected;
use super::*;
use crate::ids::{Epoch, SpaceId};
use crate::seam::SeededEntropy;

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

fn plans(epoch: u32) -> Ctx {
    let epoch = Epoch::new(epoch).expect("an epoch");
    Ctx { of: Holds::Space(SpaceId::from_bytes([9; 16])), epoch, key: KeyId::from_bytes([4; 32]) }
}

fn sealed(by: &Device, to: &Device, ctx: &Ctx) -> StrongEnvelope {
    let target = Target { to: &to.public.kem, ctx };
    let signer = Signer { device: &by.id, keys: &by.keys };
    wrap(&Policy::strongest(), &target, b"the key of the space", &signer, &mut SeededEntropy::from_u64(5)).expect("sealed")
}

#[test]
fn the_long_id_of_a_key_begins_with_the_id_in_the_envelope() {
    let bob = device(2);
    let id = KeyId::of_kem(&bob.public.kem);
    assert_eq!(id, KeyId::of_sealing(bob.public.kem.suite, &bob.public.kem.bytes));
    let envelope = sealed(&device(1), &bob, &plans(7));
    assert_eq!(id.as_bytes()[..16], envelope.rcpt().expect("a head").0);
    assert_ne!(id, KeyId::of_kem(&device(3).public.kem));
    // The suite is part of it: the same bytes under another suite are another key.
    assert_ne!(id, KeyId::of_sealing(SuiteId(2), &bob.public.kem.bytes));
}

#[test]
fn a_server_takes_the_envelope_of_the_device_that_signed_the_entry_and_no_other() {
    let policy = Policy::strongest();
    let (anna, bob, carol) = (device(1), device(2), device(3));
    let ctx = plans(7);
    let envelope = sealed(&anna, &bob, &ctx);
    let to = KeyId::of_kem(&bob.public.kem);
    let expected = Expected { ctx: &ctx, to: &to, signer: &anna.id, keys: &anna.public.verify };
    assert_eq!(envelope.check(&policy, &expected), Ok(()));

    // The key of last week, the envelope of somebody else, an envelope to somebody else.
    let (older, for_carol) = (plans(6), KeyId::of_kem(&carol.public.kem));
    let wrong = [
        (Expected { ctx: &older, ..expected }, StrongError::CtxMismatch),
        (Expected { signer: &carol.id, ..expected }, StrongError::OtherSigner),
        (Expected { to: &for_carol, ..expected }, StrongError::OtherRecipient),
    ];
    for (expected, why) in wrong {
        assert_eq!(envelope.check(&policy, &expected), Err(why));
    }

    // Bob's program would take it for one of a newer program, and never call it damaged.
    let mut of_no_suite = envelope.clone();
    of_no_suite.sealed[6] = 0x7f;
    let why = StrongError::Crypto(CryptoError::UnknownSuite(0x7f));
    assert_eq!(of_no_suite.check(&policy, &expected), Err(why));

    // Carol puts Anna's number on an envelope that she signed herself.
    let forged = sealed(&Device { id: anna.id, ..carol }, &bob, &ctx);
    assert!(matches!(forged.check(&policy, &expected), Err(StrongError::Unverified(_))));
}

#[test]
fn a_changed_byte_beside_a_signed_entry_is_found_without_a_key() {
    let policy = Policy::strongest();
    let (anna, bob) = (device(1), device(2));
    let ctx = plans(7);
    let to = KeyId::of_kem(&bob.public.kem);
    let expected = Expected { ctx: &ctx, to: &to, signer: &anna.id, keys: &anna.public.verify };
    let bytes = sealed(&anna, &bob, &ctx).to_bytes();
    let mut taken = 0;
    for at in (0..bytes.len()).step_by(97) {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        if let Ok(envelope) = StrongEnvelope::from_bytes(&policy, &changed) {
            taken += 1;
            assert!(envelope.check(&policy, &expected).is_err(), "byte {at}");
        }
    }
    assert!(taken > 10, "most changes are not seen before the signature");
}
