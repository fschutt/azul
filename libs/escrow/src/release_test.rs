//! The officer's side of a release: what is checked before a share leaves, what the release binds.

use super::*;
use crate::agent::KeyAgent;
use crate::attest::{Measurement, SoftPlatform};
use crate::custody::Custody;
use crate::error::AttestationFault;
use crate::shares::split_seed;
use crate::testkit::{attestation_policy, platform_keys, Rig, TestRng, IMAGE_V1, IMAGE_V2, IMAGE_V3};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::SUITE_ROOT_1024;
use azul_crypto::seal::{open, peek};
use azul_crypto::sig::verify;
use azul_crypto::CryptoError;

const NONCE: [u8; 24] = [3; 24];

fn rig() -> Rig {
    Rig::new(Custody::member(2, 3).unwrap(), 31, 400)
}

#[test]
fn a_release_is_sealed_to_the_session_key_and_signed_by_the_officer() {
    let rig = rig();
    let mut rng = TestRng::new(401);
    let mut agent = rig.agent();
    let request = rig.request("T-1");
    agent.begin(request.clone(), &mut rng).unwrap();
    let release = rig.release(&mut agent, &request, 0, &mut rng);

    assert_eq!(release.officer, rig.officers[0].0.id());
    assert_eq!(release.index, 1);
    assert_eq!(release.request_id, request.id());
    assert_eq!(release.report_digest.len(), 48);
    assert_eq!(peek(&release.sealed).unwrap().suite, SUITE_ROOT_1024, "the share goes to a suite 4 session key");
    let message = release_message(&release.request_id, &release.report_digest, &release.officer, release.index, &release.sealed);
    let verdict = verify(&rig.policy, &rig.officers[0].0.verify, RELEASE_DOMAIN, &message, &release.signature);
    assert!(verdict.is_verified());
    assert_eq!(agent.accept_share(&release), Ok(()));
}

#[test]
fn the_context_and_the_message_bind_every_field() {
    let officer = KeyId([1; 16]);
    let base = release_context(&[2; 48], &[3; 48], &officer, 1);
    assert_ne!(base, release_context(&[9; 48], &[3; 48], &officer, 1), "request");
    assert_ne!(base, release_context(&[2; 48], &[9; 48], &officer, 1), "report");
    assert_ne!(base, release_context(&[2; 48], &[3; 48], &KeyId([9; 16]), 1), "officer");
    assert_ne!(base, release_context(&[2; 48], &[3; 48], &officer, 2), "index");

    let message = release_message(&[2; 48], &[3; 48], &officer, 1, b"sealed");
    assert_ne!(message, release_message(&[9; 48], &[3; 48], &officer, 1, b"sealed"), "request");
    assert_ne!(message, release_message(&[2; 48], &[9; 48], &officer, 1, b"sealed"), "report");
    assert_ne!(message, release_message(&[2; 48], &[3; 48], &KeyId([9; 16]), 1, b"sealed"), "officer");
    assert_ne!(message, release_message(&[2; 48], &[3; 48], &officer, 2, b"sealed"), "index");
    assert_ne!(message, release_message(&[2; 48], &[3; 48], &officer, 1, b"sealer"), "sealed share");
}

#[test]
fn the_parts_of_a_context_cannot_slide_into_each_other() {
    let officer = KeyId([1; 16]);
    assert_ne!(release_context(&[2; 10], &[3; 20], &officer, 1), release_context(&[2; 11], &[3; 19], &officer, 1));
    assert_ne!(release_message(&[2; 10], &[3; 20], &officer, 1, b""), release_message(&[2; 11], &[3; 19], &officer, 1, b""));
}

#[test]
fn a_share_sealed_to_one_session_key_opens_with_that_key_and_that_context_only() {
    let rig = rig();
    let mut rng = TestRng::new(402);
    let shares = split_seed(&rig.seed, &rig.custody, &mut rng).unwrap();
    let (session, session_secret) = kem_keygen(SUITE_ROOT_1024, &mut rng).unwrap();
    let (_, other_secret) = kem_keygen(SUITE_ROOT_1024, &mut rng).unwrap();
    let release = release_seed_share(&rig.policy, &shares[0], &[7; 48], &[8; 48], &session, &rig.officers[0].1, &mut rng).unwrap();
    let ctx = release_context(&[7; 48], &[8; 48], &release.officer, 1);
    let plain = open(&rig.policy, &session_secret, &ctx, &release.sealed).unwrap();
    assert_eq!(plain.as_slice(), shares[0].to_bytes().as_slice());
    assert_eq!(open(&rig.policy, &other_secret, &ctx, &release.sealed).unwrap_err(), CryptoError::WrongKey);
    let moved = release_context(&[6; 48], &[8; 48], &release.officer, 1);
    assert_eq!(open(&rig.policy, &session_secret, &moved, &release.sealed).unwrap_err(), CryptoError::AuthFailed);
}

#[test]
fn an_officer_refuses_a_stored_share_of_another_key_or_generation() {
    let rig = rig();
    let mut rng = TestRng::new(403);
    let mut agent = rig.agent();
    let request = rig.request("T-1");
    agent.begin(request.clone(), &mut rng).unwrap();
    let report = agent.attest(&NONCE, &mut rng).unwrap();
    let attest = attestation_policy();
    let check = ReportCheck { policy: &attest, attestation: &report, nonce: &NONCE };

    let mut other_key = rig.stored[0].clone();
    other_key.escrow_key_id = KeyId([9; 16]);
    assert_eq!(release_share(&rig.policy, &check, &request, &other_key, &rig.officers[0].1, &mut rng), Err(EscrowError::WrongEscrowKey));

    let mut stale = rig.stored[0].clone();
    stale.generation = rig.generation + 1;
    assert_eq!(
        release_share(&rig.policy, &check, &request, &stale, &rig.officers[0].1, &mut rng),
        Err(EscrowError::StaleGeneration { got: rig.generation + 1, want: rig.generation })
    );
    assert!(release_share(&rig.policy, &check, &request, &rig.stored[0], &rig.officers[0].1, &mut rng).is_ok());
}

#[test]
fn an_officer_releases_nothing_for_a_report_that_fails() {
    let rig = rig();
    let mut rng = TestRng::new(404);
    let request = rig.request("T-1");
    let (session, _) = kem_keygen(SUITE_ROOT_1024, &mut rng).unwrap();
    let attest = attestation_policy();
    let platform = SoftPlatform::new(platform_keys().1);
    let officer = &rig.officers[0].1;
    let report_for = |image: &[u8], rng: &mut TestRng| platform.attest(&rig.policy, &Measurement::of_image(image), &session, &NONCE, rng).unwrap();

    // The client asked with another nonce than the report carries.
    let report = report_for(IMAGE_V1, &mut rng);
    let wrong_nonce = ReportCheck { policy: &attest, attestation: &report, nonce: &[4; 24] };
    assert_eq!(
        release_share(&rig.policy, &wrong_nonce, &request, &rig.stored[0], officer, &mut rng),
        Err(EscrowError::Attestation(AttestationFault::Nonce))
    );

    // An image that is not on the signed list.
    let unlisted = report_for(IMAGE_V3, &mut rng);
    let check = ReportCheck { policy: &attest, attestation: &unlisted, nonce: &NONCE };
    assert_eq!(
        release_share(&rig.policy, &check, &request, &rig.stored[0], officer, &mut rng),
        Err(EscrowError::Attestation(AttestationFault::MeasurementNotListed))
    );

    // A report that was changed after the platform signed it.
    let mut changed = report_for(IMAGE_V1, &mut rng);
    changed.nonce = NONCE.to_vec();
    changed.measurement = Measurement::of_image(IMAGE_V2);
    let check = ReportCheck { policy: &attest, attestation: &changed, nonce: &NONCE };
    assert_eq!(
        release_share(&rig.policy, &check, &request, &rig.stored[0], officer, &mut rng),
        Err(EscrowError::Attestation(AttestationFault::PlatformSignature))
    );
}
