//! The error type: stable codes, small size, and the conversion from `azlin-crypto`.

use super::*;

#[test]
fn display_is_the_code_and_the_numbers() {
    assert_eq!(EscrowError::Custody { field: "k", value: 1, min: 2, max: 3 }.to_string(), "escrow-custody field=k value=1 min=2 max=3");
    assert_eq!(EscrowError::SuiteTooWeak { suite: 2, needed: 3 }.to_string(), "escrow-suite-too-weak suite=2 needed=3");
    assert_eq!(EscrowError::RepeatedShare(4).to_string(), "escrow-repeated-share index=4");
    assert_eq!(EscrowError::TooFewShares { have: 1, need: 2 }.to_string(), "escrow-too-few-shares have=1 need=2");
    assert_eq!(EscrowError::StaleGeneration { got: 1, want: 2 }.to_string(), "escrow-stale-generation got=1 want=2");
    assert_eq!(EscrowError::Attestation(AttestationFault::Nonce).to_string(), "escrow-attestation reason=nonce");
    assert_eq!(EscrowError::Sink("full").to_string(), "escrow-sink code=full");
    assert_eq!(EscrowError::from(CryptoError::AuthFailed).to_string(), "escrow-crypto crypto-auth-failed");
}

#[test]
fn every_error_has_its_own_code() {
    let all = [
        EscrowError::from(CryptoError::AuthFailed),
        EscrowError::Custody { field: "n", value: 0, min: 2, max: 255 },
        EscrowError::SuiteTooWeak { suite: 1, needed: 3 },
        EscrowError::Malformed("x"),
        EscrowError::TooLarge { what: "x", len: 2, max: 1 },
        EscrowError::WrongEscrowKey,
        EscrowError::StaleGeneration { got: 0, want: 1 },
        EscrowError::SeedMismatch,
        EscrowError::TooFewShares { have: 0, need: 2 },
        EscrowError::WrapDoesNotOpen,
        EscrowError::NoRecovery,
        EscrowError::RecoveryRunning,
        EscrowError::Attestation(AttestationFault::Malformed),
        EscrowError::ReleaseNotBound,
        EscrowError::OfficerNotListed,
        EscrowError::OfficerSignature,
        EscrowError::RepeatedShare(1),
        EscrowError::ShareDoesNotOpen,
        EscrowError::AuditSignature,
        EscrowError::Sink("x"),
    ];
    let mut codes: Vec<&str> = all.iter().map(EscrowError::code).collect();
    codes.sort_unstable();
    let before = codes.len();
    codes.dedup();
    assert_eq!(codes.len(), before, "the codes are unique");
    assert!(codes.iter().all(|code| !code.is_empty()));
}

#[test]
fn a_crypto_error_keeps_its_code_and_can_be_read_back() {
    let error = EscrowError::from(CryptoError::UnknownSuite(999));
    assert_eq!(error.code(), "crypto-unknown-suite");
    assert_eq!(error.crypto(), Some(&CryptoError::UnknownSuite(999)));
    assert_eq!(EscrowError::SeedMismatch.crypto(), None);
    assert_eq!(EscrowError::from(RngError).crypto(), Some(&CryptoError::Rng));
}

#[test]
fn every_attestation_fault_has_its_own_code() {
    let all = [
        AttestationFault::ListNotAuthentic,
        AttestationFault::PlatformSignature,
        AttestationFault::Nonce,
        AttestationFault::SessionKey,
        AttestationFault::MeasurementNotListed,
        AttestationFault::Malformed,
    ];
    let mut codes: Vec<&str> = all.iter().map(|fault| fault.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), all.len());
}

#[test]
fn the_error_stays_small() {
    assert!(std::mem::size_of::<EscrowError>() <= 64, "{} bytes", std::mem::size_of::<EscrowError>());
}
