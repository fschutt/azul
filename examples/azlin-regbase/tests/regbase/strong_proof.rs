//! CRYPTO-40, the strong key proof: a signature set of the suite over the proof body. The keys are
//! throw-away test keys made from a counting stream.

use azlin_regbase::{
    sign_strong_key_proof, verify_strong_key_proof, AccountId, Challenge, DeviceId, KeyProof,
    ProofError, ProofPurpose, StrongColumns, StrongKeyProof,
};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::sig::{sig_keygen, sigset_len, SigSet, SigningKeys, VerifyKeys};
use azul_crypto::{RngError, SuiteId};

fn stream(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 1 << 16)
}

fn account(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

fn subject(n: u8) -> [u8; 16] {
    *DeviceId::from_bytes([n; 16]).as_bytes()
}

fn challenge(n: u8) -> Challenge {
    Challenge::from_bytes([n; 16])
}

/// A device: its signing keys and the keys its `sig_pub` column gives, read back from the bytes
/// of the column as a registry reads them.
fn device(seed: u8) -> (SigningKeys, VerifyKeys) {
    let (verify, keys) = sig_keygen(SUITE_STRONG_1024, &mut stream(seed)).unwrap();
    let column = verify.to_bytes();
    assert_eq!(column.len(), 2624);
    (
        keys,
        VerifyKeys::from_bytes(SUITE_STRONG_1024, &column).unwrap(),
    )
}

fn proof_for(purpose: ProofPurpose, keys: &SigningKeys) -> StrongKeyProof {
    sign_strong_key_proof(
        purpose,
        &account(1),
        &subject(2),
        &challenge(3),
        keys,
        &mut stream(50),
    )
    .unwrap()
}

fn verify(
    purpose: ProofPurpose,
    public: &VerifyKeys,
    proof: &StrongKeyProof,
) -> Result<(), ProofError> {
    verify_strong_key_proof(purpose, &account(1), &subject(2), public, proof)
}

#[test]
fn crypto_40_a_proof_for_exactly_this_purpose_account_subject_and_challenge_verifies() {
    let (keys, public) = device(7);
    for purpose in ProofPurpose::ALL {
        let proof = proof_for(purpose, &keys);
        assert_eq!(proof.challenge, challenge(3));
        // the set of suite 3 is 4,765 bytes: Ed25519 and ML-DSA-87
        assert_eq!(proof.signature().len(), 4765);
        assert_eq!(
            proof.signature().len(),
            sigset_len(SUITE_STRONG_1024).unwrap()
        );
        assert_eq!(verify(purpose, &public, &proof), Ok(()));
    }
}

#[test]
fn crypto_40_a_proof_for_another_purpose_account_subject_challenge_or_key_is_bad() {
    let (keys, public) = device(7);
    let proof = proof_for(ProofPurpose::Refresh, &keys);
    // purpose: the three purposes have three domains
    for other in [ProofPurpose::EnrollFinish, ProofPurpose::AppRefresh] {
        assert_eq!(
            verify(other, &public, &proof),
            Err(ProofError::Bad),
            "{other:?}"
        );
    }
    let purpose = ProofPurpose::Refresh;
    assert_eq!(
        verify_strong_key_proof(purpose, &account(9), &subject(2), &public, &proof),
        Err(ProofError::Bad)
    );
    assert_eq!(
        verify_strong_key_proof(purpose, &account(1), &subject(9), &public, &proof),
        Err(ProofError::Bad)
    );
    let other_challenge =
        StrongKeyProof::from_parts(challenge(9), SUITE_STRONG_1024, proof.signature()).unwrap();
    assert_eq!(
        verify(purpose, &public, &other_challenge),
        Err(ProofError::Bad)
    );
    // another device's key
    let (_, other_public) = device(8);
    assert_eq!(verify(purpose, &other_public, &proof), Err(ProofError::Bad));
}

#[test]
fn crypto_40_both_signatures_of_the_set_must_hold_and_the_set_must_be_complete() {
    let (keys, public) = device(7);
    let purpose = ProofPurpose::Refresh;
    let proof = proof_for(purpose, &keys);
    let set = SigSet::from_bytes(proof.signature(), &Default::default()).unwrap();
    assert_eq!(set.records.len(), 2);
    let rebuilt = |set: &SigSet| {
        StrongKeyProof::from_parts(challenge(3), set.suite, &set.to_bytes()).unwrap()
    };
    // each of the two signatures changed
    for i in 0..2 {
        let mut broken = set.clone();
        broken.records[i].bytes[5] ^= 1;
        assert_eq!(
            verify(purpose, &public, &rebuilt(&broken)),
            Err(ProofError::Bad),
            "{i}"
        );
    }
    // the Ed25519 signature alone verifies by itself and is no proof of the suite
    let mut one = set.clone();
    one.records.truncate(1);
    let one = StrongKeyProof::from_parts(challenge(3), SUITE_STRONG_1024, &one.to_bytes());
    assert_eq!(one, Err(ProofError::SetLength));
    // the same records under the header of another suite are no proof under this key
    let mut other = set.clone();
    other.suite = SUITE_ROOT_1024;
    let relabelled =
        StrongKeyProof::from_parts(challenge(3), SUITE_STRONG_1024, &other.to_bytes()).unwrap();
    assert_eq!(verify(purpose, &public, &relabelled), Err(ProofError::Bad));
    // the untouched set verifies, so the failures above are the changes
    assert_eq!(verify(purpose, &public, &rebuilt(&set)), Ok(()));
}

#[test]
fn crypto_40_a_signature_set_of_the_wrong_length_never_reaches_the_verifier() {
    let (keys, _) = device(7);
    let proof = proof_for(ProofPurpose::Refresh, &keys);
    let bytes = proof.signature();
    assert!(StrongKeyProof::from_parts(challenge(3), SUITE_STRONG_1024, bytes).is_ok());
    for bad in [
        &bytes[..bytes.len() - 1],
        &bytes[1..],
        &[][..],
        &[0u8; 64][..],
    ] {
        assert_eq!(
            StrongKeyProof::from_parts(challenge(3), SUITE_STRONG_1024, bad),
            Err(ProofError::SetLength)
        );
    }
    let mut long = bytes.to_vec();
    long.push(0);
    assert_eq!(
        StrongKeyProof::from_parts(challenge(3), SUITE_STRONG_1024, &long),
        Err(ProofError::SetLength)
    );
    // the length is the suite's: a set of suite 3 is no set of the root suite, and an unknown suite has none
    assert_eq!(
        StrongKeyProof::from_parts(challenge(3), SUITE_ROOT_1024, bytes),
        Err(ProofError::SetLength)
    );
    assert_eq!(
        StrongKeyProof::from_parts(challenge(3), SuiteId(999), bytes),
        Err(ProofError::SetLength)
    );
    // a proof of the 64-byte kind is no strong proof
    let old = KeyProof::from_parts(challenge(3), &[1u8; 64]).unwrap();
    assert_eq!(
        StrongKeyProof::from_parts(challenge(3), SUITE_STRONG_1024, old.signature.as_bytes()),
        Err(ProofError::SetLength)
    );
}

#[test]
fn crypto_40_no_randomness_is_no_proof_and_debug_prints_the_length_only() {
    struct NoRandom;
    impl azul_crypto::Rng for NoRandom {
        fn fill(&mut self, _out: &mut [u8]) -> Result<(), RngError> {
            Err(RngError)
        }
    }
    let (keys, public) = device(7);
    assert_eq!(
        sign_strong_key_proof(
            ProofPurpose::Refresh,
            &account(1),
            &subject(2),
            &challenge(3),
            &keys,
            &mut NoRandom
        ),
        Err(ProofError::Sign)
    );
    let proof = proof_for(ProofPurpose::Refresh, &keys);
    let text = format!("{proof:?}");
    assert!(text.contains("len 4765"), "{text}");
    assert!(text.len() < 100, "{text}");
    assert_eq!(verify(ProofPurpose::Refresh, &public, &proof), Ok(()));
}

#[test]
fn crypto_40_the_keys_of_a_proof_come_from_the_sig_pub_column_of_a_row() {
    // The row as a registry stores it: both bundles under the suite (4,291 bytes). The keys that
    // check a proof are read back from the `sig_pub` column.
    let (verify_keys, keys) = sig_keygen(SUITE_STRONG_1024, &mut stream(7)).unwrap();
    let (kem_public, _) = kem_keygen(SUITE_STRONG_1024, &mut stream(8)).unwrap();
    let stored =
        StrongColumns::new(SUITE_STRONG_1024, kem_public.bytes, verify_keys.to_bytes()).unwrap();
    let row = StrongColumns::from_bytes(&stored.to_bytes()).unwrap();
    assert_eq!(row.to_bytes().len(), 4291);
    let from_row = VerifyKeys::from_bytes(row.suite(), row.sig_pub()).unwrap();
    assert_eq!(from_row, verify_keys);
    let proof = proof_for(ProofPurpose::EnrollFinish, &keys);
    assert_eq!(verify(ProofPurpose::EnrollFinish, &from_row, &proof), Ok(()));
}
