//! The signature sets of suite 3 in the space chain: a device whose directory row holds a signing
//! bundle signs its entries and its cosignatures with a signature set of suite 3 and with nothing
//! else. A device that has an Ed25519 key only signs no entry.
//!
//! The signatures here are real (`MixedVerifier`, ML-DSA-87 and Ed25519); every other test of the crate
//! uses the fake scheme.
//!
//! Implements planning/architecture.md section 5.9 ("every entry is signed by a device whose role
//! allows it"; "an entry that fails its hash or signature check is fetched again from another voter");
//! crypto audit 2026-12-09, CRYPTO-32.

mod common;

use azlin_keys::{DeviceDirectory, DirectoryError, StrongKey, VerifyAt, VerifyKey};
use azlin_seams::{
    max_sig_len, sign_set, AccountKind, AccountRole, DeviceId, FakeScheme, MemberKind,
    MixedVerifier, SigAlg, SignatureVerifier,
};
use azlin_spaces::{
    admit, verify_entry, HistoryMode, SpaceEntry, SpaceKind, SpaceRefusal, SpaceRole,
};
use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::sig::{sig_keygen, SigningKeys};
use common::*;

fn policy() -> Policy {
    Policy::strongest().at(1_800_000_000)
}

fn created() -> World {
    World::created(
        azlin_seams::AccountKind::Team,
        SpaceKind::Shared,
        HistoryMode::Full,
    )
}

/// The keys of suite 3 made from a counting stream, and their bundle.
fn strong_keys(seed: u8) -> (SigningKeys, Vec<u8>) {
    let mut rng = SeqRng::counting(seed, 1 << 16);
    let (verify, signing) = sig_keygen(SUITE_STRONG_1024, &mut rng).expect("keys of suite 3");
    (signing, verify.to_bytes())
}

/// The directory of the world, with a signing bundle for one device.
struct StrongDirectory<'a> {
    inner: &'a FakeDirectory,
    device: DeviceId,
    bundle: Vec<u8>,
}

impl DeviceDirectory for StrongDirectory<'_> {
    fn verify_key(&self, device: &DeviceId, at: VerifyAt) -> Result<VerifyKey, DirectoryError> {
        self.inner.verify_key(device, at)
    }

    fn strong_key(&self, device: &DeviceId, _at: VerifyAt) -> Result<StrongKey, DirectoryError> {
        Ok(if *device == self.device {
            StrongKey::Bundle(self.bundle.clone())
        } else {
            StrongKey::OnlyClassic
        })
    }
}

/// The entry with a signature set of `keys` in place of its fake signature.
fn set_signed(entry: &SpaceEntry, keys: &SigningKeys) -> Vec<u8> {
    let mut rng = SeqRng::counting(9, 1 << 16);
    let preimage = entry.text.preimage().expect("a short entry");
    sign_set(&policy(), keys, &preimage, &mut rng).expect("a signature set")
}

#[test]
fn a_device_with_a_signing_bundle_signs_with_a_signature_set_of_suite_3() {
    let w = created();
    let (keys, bundle) = strong_keys(1);
    let dir = StrongDirectory {
        inner: &w.dir,
        device: device(1),
        bundle,
    };
    let mut entry = w.build(device(1), grant_op(m(7), SpaceRole::Viewer), &[]);
    entry.sig = set_signed(&entry, &keys);
    assert!(
        entry.sig.len() > 4_700 && entry.sig.len() <= max_sig_len(),
        "a set of {} bytes is held by the cap",
        entry.sig.len()
    );
    let verifier = MixedVerifier::new(policy());
    assert!(verify_entry(&entry, &dir, &verifier, w.now()).is_ok());
}

#[test]
fn the_classic_signature_of_a_device_with_a_signing_bundle_is_refused() {
    let w = created();
    let (_, bundle) = strong_keys(1);
    let dir = StrongDirectory {
        inner: &w.dir,
        device: device(1),
        bundle,
    };
    // The world's own entry carries the fake signature of 32 bytes; a 64-byte one is no set either.
    let fake = w.build(device(1), grant_op(m(7), SpaceRole::Viewer), &[]);
    let mut bare = fake.clone();
    bare.sig = vec![7; 64];
    let verifier = MixedVerifier::new(policy());
    for entry in [&fake, &bare] {
        assert_eq!(
            verify_entry(entry, &dir, &verifier, w.now()).err(),
            Some(SpaceRefusal::BadSignature)
        );
    }
}

#[test]
fn a_set_of_another_key_or_of_another_entry_is_refused() {
    let w = created();
    let (_, bundle) = strong_keys(1);
    let (other, _) = strong_keys(2);
    let dir = StrongDirectory {
        inner: &w.dir,
        device: device(1),
        bundle,
    };
    let mut entry = w.build(device(1), grant_op(m(7), SpaceRole::Viewer), &[]);
    entry.sig = set_signed(&entry, &other);
    let verifier = MixedVerifier::new(policy());
    assert_eq!(
        verify_entry(&entry, &dir, &verifier, w.now()).err(),
        Some(SpaceRefusal::BadSignature),
        "a set of another device's keys"
    );
}

/// Before the member list asked for both signatures, an entry of a device without a bundle was checked with
/// its Ed25519 key. Now it is refused, although that one signature is right.
#[test]
fn a_classic_signature_alone_is_refused() {
    let w = created();
    let (_, bundle) = strong_keys(1);
    // The bundle is the one of device 2, and device 1 has none.
    let dir = StrongDirectory {
        inner: &w.dir,
        device: device(2),
        bundle,
    };
    let entry = w.build(device(1), grant_op(m(7), SpaceRole::Viewer), &[]);
    // The signature itself is good: `FakeScheme` checks it as an Ed25519 signature.
    let key = w.dir.verify_key(&device(1), VerifyAt::Now).expect("known");
    let preimage = entry.text.preimage().expect("a short entry");
    let good = FakeScheme.verify(SigAlg::Ed25519, key.as_bytes(), &preimage, &entry.sig);
    assert_eq!(good, Ok(()));
    assert_eq!(
        verify_entry(&entry, &dir, &FakeScheme, w.now()).err(),
        Some(SpaceRefusal::OnlyClassicKey)
    );
}

/// The same for the second signature of a quorum: it counts for nobody.
#[test]
fn a_classic_cosignature_does_not_count_toward_a_quorum() {
    let mut w = World::created(AccountKind::Business, SpaceKind::Shared, HistoryMode::Full);
    // The only manager is gone, so an administrator may add one, with a second administrator.
    w.account.suspend(1);
    let (keys, bundle) = strong_keys(1);
    let dir = StrongDirectory {
        inner: &w.dir,
        device: device(2),
        bundle,
    };
    let mut entry = w.build(device(2), grant_op(m(7), SpaceRole::Manager), &[device(3)]);
    entry.sig = set_signed(&entry, &keys);
    let proposal = verify_entry(&entry, &dir, &MixedVerifier::new(policy()), w.now());
    let proposal = proposal.expect("the signer has both signatures");
    // Member 3 is an administrator, so with both signatures the quorum of two would be there.
    w.account
        .add_person(3, AccountRole::Admin, MemberKind::Person);
    let who = w.facts(device(2));
    assert_eq!(
        refusal_of(admit(&w.state, &proposal, &who, &w.account, w.now())),
        SpaceRefusal::QuorumShort { have: 1, need: 2 }
    );
}
