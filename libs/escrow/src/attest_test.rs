//! Attestation: the measurement, the signed list, the report and what an officer's client refuses.

use super::*;
use crate::testkit::{attestation_policy, platform_keys, release_keys, signed_list, TestRng, IMAGE_V1, IMAGE_V2, IMAGE_V3};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::sig::sig_keygen;

const NONCE: [u8; 24] = [5; 24];

fn session_key(stream: u64) -> KemPublic {
    kem_keygen(SUITE_ROOT_1024, &mut TestRng::new(stream)).unwrap().0
}

fn platform() -> SoftPlatform {
    SoftPlatform::new(platform_keys().1)
}

fn report_of(image: &[u8], nonce: &[u8]) -> Attestation {
    platform().attest(&Policy::strongest(), &Measurement::of_image(image), &session_key(1), nonce, &mut TestRng::new(9)).unwrap()
}

fn refused(fault: AttestationFault) -> EscrowError {
    EscrowError::Attestation(fault)
}

#[test]
fn a_measurement_is_the_sha_384_of_the_image() {
    // FIPS 180-4 example: SHA-384("abc").
    let known = "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7";
    let measurement = Measurement::of_image(b"abc");
    assert_eq!(measurement.hex(), known);
    assert_eq!(measurement.as_bytes().len(), 48);
    assert_eq!(Measurement::from_bytes(measurement.as_bytes()).unwrap(), measurement);
    assert_eq!(Measurement::from_bytes(&[0; 47]), Err(EscrowError::Malformed("escrow-measurement-length")));
    assert_eq!(Measurement::from_bytes(&[0; 49]), Err(EscrowError::Malformed("escrow-measurement-length")));
}

#[test]
fn a_signed_list_verifies_with_the_release_keys_and_only_with_those() {
    let policy = Policy::strongest();
    let list = signed_list(&policy);
    list.verify(&policy, &release_keys().0).unwrap();
    let (stranger, _) = sig_keygen(SUITE_STRONG_1024, &mut TestRng::new(55)).unwrap();
    assert_eq!(list.verify(&policy, &stranger), Err(refused(AttestationFault::ListNotAuthentic)));
    assert_eq!(list.measurements().len(), 2);
    assert_eq!(list.signature().suite, SUITE_STRONG_1024);
}

#[test]
fn a_list_that_was_changed_after_signing_does_not_verify() {
    let policy = Policy::strongest();
    let mut list = signed_list(&policy);
    list.measurements.push(Measurement::of_image(IMAGE_V3));
    assert_eq!(list.verify(&policy, &release_keys().0), Err(refused(AttestationFault::ListNotAuthentic)));
}

#[test]
fn a_list_holds_the_measurements_it_names_and_no_other() {
    let list = signed_list(&Policy::strongest());
    assert!(list.contains(&Measurement::of_image(IMAGE_V1)));
    assert!(list.contains(&Measurement::of_image(IMAGE_V2)));
    assert!(!list.contains(&Measurement::of_image(IMAGE_V3)));
}

#[test]
fn a_list_is_never_empty_and_never_longer_than_its_cap() {
    let policy = Policy::strongest();
    let (_, keys) = release_keys();
    let mut rng = TestRng::new(56);
    assert_eq!(MeasurementList::sign(&policy, &keys, Vec::new(), &mut rng), Err(EscrowError::Malformed("escrow-measurement-list")));
    let many: Vec<Measurement> = (0..=MAX_MEASUREMENTS).map(|i| Measurement::of_image(&i.to_be_bytes())).collect();
    assert_eq!(
        MeasurementList::sign(&policy, &keys, many, &mut rng),
        Err(EscrowError::TooLarge { what: "escrow-measurements", len: MAX_MEASUREMENTS + 1, max: MAX_MEASUREMENTS })
    );
    let full: Vec<Measurement> = (0..MAX_MEASUREMENTS).map(|i| Measurement::of_image(&i.to_be_bytes())).collect();
    assert!(MeasurementList::sign(&policy, &keys, full, &mut rng).is_ok());
}

#[test]
fn a_report_names_the_image_the_session_key_and_the_nonce() {
    let base = report_of(IMAGE_V1, &NONCE);
    let other_image = report_of(IMAGE_V2, &NONCE);
    let other_nonce = report_of(IMAGE_V1, &[6; 24]);
    let mut other_key = base.clone();
    other_key.session_key = session_key(2);
    assert_ne!(base.digest(), other_image.digest());
    assert_ne!(base.digest(), other_nonce.digest());
    assert_ne!(base.digest(), other_key.digest());
    assert_eq!(base.digest(), report_of(IMAGE_V1, &NONCE).digest());
    assert_eq!(base.digest().len(), 48);
}

#[test]
fn the_platform_asks_for_a_nonce_of_16_to_64_bytes() {
    let policy = Policy::strongest();
    let measurement = Measurement::of_image(IMAGE_V1);
    let key = session_key(1);
    let mut rng = TestRng::new(9);
    for len in [0, 1, 15, 65, 200] {
        let nonce = vec![7u8; len];
        assert_eq!(platform().attest(&policy, &measurement, &key, &nonce, &mut rng), Err(refused(AttestationFault::Nonce)), "len {len}");
    }
    for len in [MIN_NONCE, 17, MAX_NONCE] {
        let nonce = vec![7u8; len];
        assert!(platform().attest(&policy, &measurement, &key, &nonce, &mut rng).is_ok(), "len {len}");
    }
}

#[test]
fn a_good_report_passes_and_gives_its_digest() {
    let policy = Policy::strongest();
    let report = report_of(IMAGE_V1, &NONCE);
    assert_eq!(attestation_policy().check(&policy, &report, &NONCE).unwrap(), report.digest());
}

#[test]
fn a_report_with_another_nonce_is_refused() {
    let policy = Policy::strongest();
    let report = report_of(IMAGE_V1, &NONCE);
    assert_eq!(attestation_policy().check(&policy, &report, &[6; 24]), Err(refused(AttestationFault::Nonce)));
    assert_eq!(attestation_policy().check(&policy, &report, &[5; 23]), Err(refused(AttestationFault::Nonce)));
    assert_eq!(attestation_policy().check(&policy, &report, &[]), Err(refused(AttestationFault::Nonce)));
}

#[test]
fn a_report_that_was_changed_after_the_platform_signed_it_is_refused() {
    let policy = Policy::strongest();
    let good = report_of(IMAGE_V1, &NONCE);
    let mut image = good.clone();
    image.measurement = Measurement::of_image(IMAGE_V2);
    let mut key = good.clone();
    key.session_key = session_key(2);
    for (name, report) in [("image", image), ("session key", key)] {
        assert_eq!(attestation_policy().check(&policy, &report, &NONCE), Err(refused(AttestationFault::PlatformSignature)), "{name}");
    }
}

#[test]
fn a_report_signed_by_another_platform_is_refused() {
    let policy = Policy::strongest();
    let (_, stranger) = sig_keygen(SUITE_STRONG_1024, &mut TestRng::new(57)).unwrap();
    let report = SoftPlatform::new(stranger)
        .attest(&policy, &Measurement::of_image(IMAGE_V1), &session_key(1), &NONCE, &mut TestRng::new(9))
        .unwrap();
    assert_eq!(attestation_policy().check(&policy, &report, &NONCE), Err(refused(AttestationFault::PlatformSignature)));
}

#[test]
fn an_image_that_is_not_on_the_list_is_refused() {
    let policy = Policy::strongest();
    let report = report_of(IMAGE_V3, &NONCE);
    assert_eq!(attestation_policy().check(&policy, &report, &NONCE), Err(refused(AttestationFault::MeasurementNotListed)));
    assert_eq!(attestation_policy().check_image(&policy, &Measurement::of_image(IMAGE_V3)), Err(refused(AttestationFault::MeasurementNotListed)));
    assert!(attestation_policy().check_image(&policy, &Measurement::of_image(IMAGE_V2)).is_ok());
}

#[test]
fn a_list_signed_by_another_release_lane_is_refused() {
    let policy = Policy::strongest();
    let (_, stranger) = sig_keygen(SUITE_STRONG_1024, &mut TestRng::new(58)).unwrap();
    let forged = MeasurementList::sign(&policy, &stranger, vec![Measurement::of_image(IMAGE_V3)], &mut TestRng::new(59)).unwrap();
    let attest = AttestationPolicy::new(platform_keys().0, release_keys().0, forged);
    let report = report_of(IMAGE_V3, &NONCE);
    assert_eq!(attest.check(&policy, &report, &NONCE), Err(refused(AttestationFault::ListNotAuthentic)));
    assert_eq!(attest.check_image(&policy, &Measurement::of_image(IMAGE_V3)), Err(refused(AttestationFault::ListNotAuthentic)));
}

#[test]
fn a_session_key_of_another_suite_than_4_is_refused() {
    let policy = Policy::strongest();
    let weak = kem_keygen(SUITE_STRONG_1024, &mut TestRng::new(3)).unwrap().0;
    let report = platform().attest(&policy, &Measurement::of_image(IMAGE_V1), &weak, &NONCE, &mut TestRng::new(9)).unwrap();
    assert_eq!(attestation_policy().check(&policy, &report, &NONCE), Err(refused(AttestationFault::SessionKey)));
    let mut damaged = report_of(IMAGE_V1, &NONCE);
    damaged.session_key.bytes.pop();
    assert_eq!(attestation_policy().check(&policy, &damaged, &NONCE), Err(refused(AttestationFault::SessionKey)));
}

#[test]
fn a_measurement_of_the_wrong_length_is_refused() {
    let policy = Policy::strongest();
    let mut report = report_of(IMAGE_V1, &NONCE);
    report.measurement = Measurement(vec![1; 5]);
    assert_eq!(attestation_policy().check(&policy, &report, &NONCE), Err(refused(AttestationFault::Malformed)));
}

#[test]
fn the_double_of_the_platform_never_prints_its_keys() {
    assert_eq!(format!("{:?}", platform()), "SoftPlatform(..)");
}

#[test]
fn every_fault_has_a_stable_code() {
    let all = [
        (AttestationFault::ListNotAuthentic, "list-not-authentic"),
        (AttestationFault::PlatformSignature, "platform-signature"),
        (AttestationFault::Nonce, "nonce"),
        (AttestationFault::SessionKey, "session-key"),
        (AttestationFault::MeasurementNotListed, "measurement-not-listed"),
        (AttestationFault::Malformed, "malformed"),
    ];
    for (fault, code) in all {
        assert_eq!(fault.code(), code);
        assert_eq!(fault.to_string(), code);
    }
}
