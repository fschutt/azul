//! The signature sets of suite 3 in the team log: a device whose keys carry a signing bundle signs its
//! entries with a signature set of suite 3 and with nothing else, the bundle has one exact form, and
//! the limit of a signature holds a set. The signatures here are real (`MixedVerifier`, ML-DSA-87 and
//! Ed25519); every other test of the crate uses the fake scheme.

use azlin_seams::{max_sig_len, sign_set, AccountKind, MixedVerifier};
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::sig::{sig_keygen, sig_public_len, SigningKeys};

use super::kit::{device, member};
use super::signed::{dkeys, invite_op, trusted, SignedKit};
use crate::admit::{admit, check_keys, Invalid, Refusal};
use crate::apply::{apply, Admitted};
use crate::devices::PublicKeys;
use crate::ops::Op;
use crate::proposal::{RawEntry, Signer};
use crate::verify::verify_signatures;

/// The policy of the tests: the strongest suite, at a fixed time.
fn policy() -> Policy {
    Policy::strongest().at(1_800_000_000)
}

/// The keys of a device of suite 3: the signing keys and the public keys a log registers for them.
fn strong_keys(seed: u8) -> (SigningKeys, PublicKeys) {
    let mut rng = SeqRng::counting(seed, 1 << 16);
    let (verify, signing) = sig_keygen(SUITE_STRONG_1024, &mut rng).expect("keys of suite 3");
    let bundle = verify.to_bytes();
    let mut sign = [0u8; 32];
    sign.copy_from_slice(&bundle[..32]);
    let keys = PublicKeys {
        sign,
        kx: [seed; 32],
        pq: None,
        strong: Some(bundle),
    };
    (signing, keys)
}

/// The entry with a signature set of suite 3 of `keys` in place of the fake signature.
fn signed_by(entry: &RawEntry, keys: &SigningKeys, rng_seed: u8) -> RawEntry {
    let mut rng = SeqRng::counting(rng_seed, 1 << 16);
    let mut entry = entry.clone();
    entry.sig = sign_set(&policy(), keys, &entry.preimage, &mut rng)
        .expect("a signature set");
    entry
}

/// The production check with the strong verifier: `verify_signatures` then `admit`, at the next stamp.
fn check(kit: &SignedKit, entry: &RawEntry) -> Result<Admitted, Refusal> {
    let proposal = verify_signatures(
        &kit.state,
        entry,
        &MixedVerifier::new(policy()),
        &trusted(),
        kit.decoder(),
    )?;
    admit(&kit.state, &proposal, kit.stamp())
}

/// A team whose owner device 1 has the keys of suite 3 (the genesis was signed with them).
fn strong_team() -> (SignedKit, SigningKeys) {
    let (signing, keys) = strong_keys(1);
    let mut kit = SignedKit::empty(AccountKind::Business);
    let genesis = Op::Genesis {
        owner: member(1),
        device: device(1),
        member_keys: dkeys(101),
        device_keys: keys,
    };
    let entry = kit.entry(Signer::Device(device(1)), genesis, &[], Vec::new(), None);
    let admitted = check(&kit, &signed_by(&entry, &signing, 5)).expect("the genesis is admitted");
    assert!(apply(&mut kit.state, admitted).applied);
    kit.advance(10);
    (kit, signing)
}

#[test]
fn a_device_with_a_signing_bundle_signs_with_a_signature_set_of_suite_3() {
    let (kit, signing) = strong_team();
    let entry = kit.entry_by(1, &[], invite_op(2, &[]));
    let strong = signed_by(&entry, &signing, 6);
    assert!(
        strong.sig.len() > 4_700 && strong.sig.len() <= max_sig_len(),
        "a set of {} bytes is held by the limit",
        strong.sig.len()
    );
    assert!(check(&kit, &strong).is_ok(), "the set of the device holds");
}

#[test]
fn a_classic_signature_of_a_device_with_a_signing_bundle_is_refused() {
    let (kit, _) = strong_team();
    // The kit's own signature is a classic one (64 bytes, and the fake scheme's 32): neither is a set.
    let entry = kit.entry_by(1, &[], invite_op(2, &[]));
    assert_eq!(check(&kit, &entry).err(), Some(Refusal::BadSignature));
    let mut bare = entry.clone();
    bare.sig = vec![7; 64];
    assert_eq!(check(&kit, &bare).err(), Some(Refusal::BadSignature));
    bare.sig = Vec::new();
    assert_eq!(check(&kit, &bare).err(), Some(Refusal::BadSignature));
}

#[test]
fn a_set_of_another_key_or_of_another_entry_is_refused() {
    let (kit, signing) = strong_team();
    let (other, _) = strong_keys(2);
    let entry = kit.entry_by(1, &[], invite_op(2, &[]));
    assert_eq!(
        check(&kit, &signed_by(&entry, &other, 6)).err(),
        Some(Refusal::BadSignature),
        "a set of another device's keys"
    );
    let another = kit.entry_by(1, &[], invite_op(3, &[]));
    let mut moved = signed_by(&entry, &signing, 6);
    moved.sig = signed_by(&another, &signing, 6).sig;
    assert_eq!(
        check(&kit, &moved).err(),
        Some(Refusal::BadSignature),
        "the set of another entry"
    );
}

#[test]
fn the_signing_bundle_has_one_exact_form() {
    assert_eq!(
        PublicKeys::STRONG_LEN,
        sig_public_len(SUITE_STRONG_1024).expect("suite 3 signs"),
        "the length the log holds is the length the crypto crate says"
    );
    let (_, keys) = strong_keys(1);
    assert_eq!(check_keys(&keys), Ok(()));
    let wrong = |what: &str, change: fn(&mut PublicKeys)| {
        let mut broken = keys.clone();
        change(&mut broken);
        assert!(
            matches!(
                check_keys(&broken),
                Err(Refusal::Invalid(Invalid::Args(_)))
            ),
            "{what}"
        );
    };
    wrong("a bundle that is a byte short", |k| {
        k.strong.as_mut().expect("a bundle").pop();
    });
    wrong("a bundle that is a byte long", |k| {
        k.strong.as_mut().expect("a bundle").push(0);
    });
    wrong("a bundle that does not start with the Ed25519 key", |k| {
        k.sign[0] ^= 1;
    });
    // No bundle is a classic key: it needs none.
    assert_eq!(check_keys(&PublicKeys::classic([1; 32], [2; 32])), Ok(()));
}

#[test]
fn the_two_bundles_of_a_strong_public_are_the_keys_of_a_member() {
    let (_, keys) = strong_keys(1);
    let bundle = keys.strong.clone().expect("a bundle");
    let kem = vec![0x42; 1665];
    let member = PublicKeys::of_strong([5; 32], kem.clone(), bundle.clone()).expect("keys");
    assert_eq!(member.sign[..], bundle[..32]);
    assert_eq!(member.pq.as_deref(), Some(&kem[..]));
    assert_eq!(member.strong.as_deref(), Some(&bundle[..]));
    assert_eq!(check_keys(&member), Ok(()), "1,665 bytes fit the pq column");
    assert!(PublicKeys::of_strong([5; 32], kem, bundle[..31].to_vec()).is_none());
}
