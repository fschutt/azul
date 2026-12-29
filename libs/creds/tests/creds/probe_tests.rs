//! The probe of a new key (planning/architecture.md section 1.4 rule 9): only the key itself makes it,
//! and it counts for one kind of key, one group and one number.

use azlin_creds::{sign_probe, verify_probe, Canonical, KeyProbe, ProbeFailure, ProbedKey, Signer};
use azlin_regbase::{KeyEpoch, MetaGroupId};

use crate::support::*;

const GROUP: MetaGroupId = MetaGroupId::FIRST;
const EPOCH: KeyEpoch = KeyEpoch::new(7);

#[test]
fn a_probe_counts_for_its_key_its_kind_its_group_and_its_number_only() {
    let key = signer(41);
    let sig = sign_probe(&key, ProbedKey::Credential, GROUP, EPOCH, &mut ent()).expect("a probe");
    let public = key.public();
    assert_eq!(
        verify_probe(&public, ProbedKey::Credential, GROUP, EPOCH, &sig),
        Ok(())
    );

    let refused = Err(ProbeFailure::SignerFault);
    let other = signer(42).public();
    assert_eq!(
        verify_probe(&other, ProbedKey::Credential, GROUP, EPOCH, &sig),
        refused,
        "another key"
    );
    assert_eq!(
        verify_probe(&public, ProbedKey::Identity, GROUP, EPOCH, &sig),
        refused,
        "another kind"
    );
    assert_eq!(
        verify_probe(
            &public,
            ProbedKey::Credential,
            MetaGroupId::new(1),
            EPOCH,
            &sig
        ),
        refused,
        "another group"
    );
    assert_eq!(
        verify_probe(
            &public,
            ProbedKey::Credential,
            GROUP,
            KeyEpoch::new(8),
            &sig
        ),
        refused,
        "another number"
    );
}

#[test]
fn a_probe_with_one_good_signature_of_two_is_refused() {
    let key = signer(41);
    let sig = sign_probe(&key, ProbedKey::Identity, GROUP, EPOCH, &mut ent()).expect("a probe");
    // Byte 60 lies in the Ed25519 signature, byte 2,000 in the ML-DSA-87 signature.
    for at in [60, 2_000] {
        assert_eq!(
            verify_probe(
                &key.public(),
                ProbedKey::Identity,
                GROUP,
                EPOCH,
                &with_flipped(&sig, at)
            ),
            Err(ProbeFailure::SignerFault),
            "byte {at} changed"
        );
    }
}

/// The bytes that are signed, written down by hand: a map of four entries, the kind, the group, the
/// number and the 48 bytes of the key's id.
#[test]
fn the_signed_bytes_of_a_probe_are_these() {
    let public = signer(41).public();
    let probe = KeyProbe {
        of: ProbedKey::Credential,
        group: MetaGroupId::new(2),
        epoch: EPOCH,
        key: public.id(),
    };
    let mut expected = vec![0xa4, 0x01, 0x01, 0x02, 0x02, 0x03, 0x07, 0x04, 0x58, 48];
    expected.extend_from_slice(public.id().as_bytes());
    assert_eq!(probe.canonical_bytes().expect("the bytes"), expected);
}
