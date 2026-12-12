//! The key agent on the software double: the loop, what it refuses, the wipe and the log.

use super::*;
use crate::attest::MeasurementList;
use crate::audit::{MemorySink, SinkError};
use crate::custody::owner_root_custody;
use crate::error::AttestationFault;
use crate::release::{release_seed_share, release_share, ReportCheck};
use crate::shares::{split_seed, OfficerSecrets};
use crate::testkit::{attestation_policy, audit_keys, platform_keys, release_keys, BrokenRng, Rig, TestRng, IMAGE_V1, IMAGE_V2, IMAGE_V3};
use crate::wrap::open_recovered;
use azul_crypto::kem::{kem_keygen, kem_secret_len};
use azul_crypto::registry::{SUITE_HYBRID_768, SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::seal::{peek, seal_to};
use azul_crypto::sig::{sig_keygen, sign};

const NONCE: [u8; 24] = [3; 24];
const NOW: u64 = 1_800_000_000;

/// A log that refuses every record.
struct FailingSink;

impl LogSink for FailingSink {
    fn append(&mut self, _record: &AuditRecord) -> Result<(), SinkError> {
        Err(SinkError("sink-full"))
    }
}

fn rig() -> Rig {
    Rig::new(Custody::member(2, 3).unwrap(), 41, 500)
}

fn recovered(outcome: &Outcome) -> (&[u8], &[u8]) {
    match &outcome.result {
        TaskResult::Recovered { member_id, envelope } => (member_id.as_slice(), envelope.as_slice()),
        other => panic!("the task gave {other:?}, not a recovered key"),
    }
}

/// A running agent and its request.
fn started(rig: &Rig, rng: &mut TestRng) -> (SoftAgent, RecoveryRequest) {
    let mut agent = rig.agent();
    let request = rig.request("T-7 recover");
    agent.begin(request.clone(), rng).unwrap();
    (agent, request)
}

/// A whole recovery with the officers `officers` (0 based). Gives the agent and what `finish` gave.
fn run(rig: &Rig, officers: &[usize], sink: &mut dyn LogSink, rng: &mut TestRng) -> (SoftAgent, Result<Outcome, EscrowError>) {
    let (mut agent, request) = started(rig, rng);
    for officer in officers {
        let release = rig.release(&mut agent, &request, *officer, rng);
        agent.accept_share(&release).unwrap();
    }
    let result = agent.finish(NOW, sink, rng);
    (agent, result)
}

/// A release the officer's client would never make: any plaintext, any claimed index.
fn forge(rig: &Rig, report: &Attestation, request: &RecoveryRequest, officer: usize, index: u8, plain: &[u8], rng: &mut TestRng) -> ShareRelease {
    let secrets = &rig.officers[officer].1;
    let id = secrets.sign.verify_keys().bundle_id();
    let digest = report.digest();
    let ctx = release_context(&request.id(), &digest, &id, index);
    let sealed = seal_to(&rig.policy, &report.session_key, &ctx, plain, rng).unwrap();
    let message = release_message(&request.id(), &digest, &id, index, &sealed);
    let signature = sign(&rig.policy, &secrets.sign, RELEASE_DOMAIN, &message, rng).unwrap();
    ShareRelease { officer: id, index, request_id: request.id(), report_digest: digest, sealed, signature }
}

#[test]
fn two_of_three_officers_recover_the_member_key_to_the_members_new_key() {
    let rig = rig();
    let mut rng = TestRng::new(501);
    let mut agent = rig.agent();
    assert!(agent.is_empty());
    assert!(agent.last_wipe().is_none());
    let request = rig.request("T-100 member lost the device");
    assert_eq!(agent.begin(request.clone(), &mut rng), Ok(request.id()));
    assert!(!agent.is_empty());
    let first = rig.release(&mut agent, &request, 0, &mut rng);
    let third = rig.release(&mut agent, &request, 2, &mut rng);
    agent.accept_share(&first).unwrap();
    agent.accept_share(&third).unwrap();
    let mut sink = MemorySink::new();
    let outcome = agent.finish(NOW, &mut sink, &mut rng).unwrap();

    let (member_id, envelope) = recovered(&outcome);
    assert_eq!(member_id, rig.member_id.as_slice());
    assert_eq!(peek(envelope).unwrap().suite, SUITE_STRONG_1024);
    let plain = open_recovered(&rig.policy, &rig.new_secret, &rig.member_id, &rig.escrow.id(), envelope).unwrap();
    assert_eq!(plain.as_slice(), rig.member_key.as_slice(), "the member key, sealed to the member's new key");
    assert!(agent.is_empty());
}

#[test]
fn the_audit_record_is_in_the_log_and_verifies_with_the_signature_set() {
    let rig = rig();
    let mut rng = TestRng::new(502);
    let mut sink = MemorySink::new();
    let (_, result) = run(&rig, &[0, 2], &mut sink, &mut rng);
    let outcome = result.unwrap();

    assert_eq!(sink.records(), [outcome.audit.clone()].as_slice(), "exactly one record, the one that came back");
    outcome.audit.verify(&rig.policy, &rig.audit_verify(), SUITE_STRONG_1024).unwrap();
    assert_eq!(outcome.audit.signature.suite, SUITE_STRONG_1024);

    let request = rig.request("T-7 recover");
    let text = &outcome.audit.text;
    let wanted = [
        "azlin-escrow audit v1\n".to_owned(),
        "ticket: T-7 recover\n".to_owned(),
        format!("request: {}\n", hex(&request.id())),
        "task: recover\n".to_owned(),
        format!("escrow-key: {}\n", hex(&rig.escrow.id().0)),
        "generation: 1\n".to_owned(),
        "custody: 2-of-3\n".to_owned(),
        format!("agent-image: {}\n", Measurement::of_image(IMAGE_V1).hex()),
        format!("time: {NOW}\n"),
        format!("officer: 1 {}\n", hex(&rig.officers[0].0.id().0)),
        format!("officer: 3 {}\n", hex(&rig.officers[2].0.id().0)),
        format!("member: {}\n", hex(&rig.member_id)),
        format!("new-key: {}\n", hex(&rig.new_public.key_id().0)),
    ];
    for line in &wanted {
        assert!(text.contains(line.as_str()), "the record has the line {line:?}");
    }
    assert!(!text.contains(&hex(&rig.member_key)), "the record never holds the member key");
    assert!(!text.contains(&hex(rig.seed.expose())), "the record never holds the seed");
}

#[test]
fn a_log_that_refuses_the_record_gets_no_key_out_and_the_agent_still_wipes() {
    let rig = rig();
    let mut rng = TestRng::new(503);
    let (agent, result) = run(&rig, &[0, 1], &mut FailingSink, &mut rng);
    assert_eq!(result, Err(EscrowError::Sink("sink-full")));
    assert!(agent.is_empty());
    let report = agent.last_wipe().unwrap();
    assert!(report.all_zeroed());
    assert_eq!(report.count("member-key"), 1, "the key had been opened, and it was wiped");
    assert_eq!(report.count("seed"), 1);
}

#[test]
fn the_agent_reports_every_buffer_it_wiped_and_each_one_is_zero() {
    let rig = rig();
    let mut rng = TestRng::new(504);
    let (agent, result) = run(&rig, &[0, 1], &mut MemorySink::new(), &mut rng);
    assert!(result.is_ok());
    assert!(agent.is_empty());
    let report = agent.last_wipe().unwrap();
    assert!(report.all_zeroed());
    assert_eq!(report.buffers().len(), 8);
    assert_eq!(report.count("share"), 2);
    assert_eq!(report.count("share-plain"), 2);
    assert_eq!(report.count("seed"), 1);
    assert_eq!(report.count("escrow-secret"), 1);
    assert_eq!(report.count("session-secret"), 1);
    assert_eq!(report.count("member-key"), 1);
    let len_of = |what: &str| report.buffers().iter().find(|buffer| buffer.what == what).map(|buffer| buffer.len);
    assert_eq!(len_of("share"), Some(65));
    assert_eq!(len_of("share-plain"), Some(65));
    assert_eq!(len_of("seed"), Some(64));
    assert_eq!(len_of("member-key"), Some(rig.member_key.len()));
    assert_eq!(len_of("escrow-secret"), Some(kem_secret_len(SUITE_ROOT_1024).unwrap()));
    assert_eq!(len_of("session-secret"), Some(kem_secret_len(SUITE_ROOT_1024).unwrap()));
}

#[test]
fn an_agent_is_empty_before_and_after_and_can_run_another_recovery() {
    let rig = rig();
    let mut rng = TestRng::new(505);
    let mut sink = MemorySink::new();
    let mut agent = rig.agent();
    for ticket in ["T-1 first", "T-2 second"] {
        assert!(agent.is_empty());
        let request = rig.request(ticket);
        agent.begin(request.clone(), &mut rng).unwrap();
        for officer in [0, 1] {
            let release = rig.release(&mut agent, &request, officer, &mut rng);
            agent.accept_share(&release).unwrap();
        }
        agent.finish(NOW, &mut sink, &mut rng).unwrap();
        assert!(agent.is_empty());
    }
    assert_eq!(sink.records().len(), 2);
    assert_ne!(sink.records()[0].text, sink.records()[1].text);
}

#[test]
fn an_agent_whose_image_is_not_on_the_signed_list_does_not_start() {
    let rig = rig();
    let mut rng = TestRng::new(506);
    let mut config = rig.config();
    config.measurement = Measurement::of_image(IMAGE_V3);
    let mut agent = SoftAgent::new(config).unwrap();
    assert_eq!(agent.begin(rig.request("T"), &mut rng), Err(EscrowError::Attestation(AttestationFault::MeasurementNotListed)));
    assert!(agent.is_empty());
}

#[test]
fn an_agent_whose_list_was_signed_by_another_release_lane_does_not_start() {
    let rig = rig();
    let mut rng = TestRng::new(507);
    let (_, stranger) = sig_keygen(SUITE_STRONG_1024, &mut TestRng::new(508)).unwrap();
    let forged = MeasurementList::sign(&rig.policy, &stranger, vec![Measurement::of_image(IMAGE_V1)], &mut rng).unwrap();
    let mut config = rig.config();
    config.attestation = AttestationPolicy::new(platform_keys().0, release_keys().0, forged);
    let mut agent = SoftAgent::new(config).unwrap();
    assert_eq!(agent.begin(rig.request("T"), &mut rng), Err(EscrowError::Attestation(AttestationFault::ListNotAuthentic)));
    assert!(agent.is_empty());
}

#[test]
fn an_officers_client_refuses_an_agent_whose_image_is_not_on_its_list() {
    let rig = rig();
    let mut rng = TestRng::new(509);
    let (mut agent, request) = started(&rig, &mut rng);
    let report = agent.attest(&NONCE, &mut rng).unwrap();
    // This officer accepts the image v2 only; the agent runs v1.
    let only_v2 = MeasurementList::sign(&rig.policy, &release_keys().1, vec![Measurement::of_image(IMAGE_V2)], &mut rng).unwrap();
    let strict = AttestationPolicy::new(platform_keys().0, release_keys().0, only_v2);
    let check = ReportCheck { policy: &strict, attestation: &report, nonce: &NONCE };
    assert_eq!(
        release_share(&rig.policy, &check, &request, &rig.stored[0], &rig.officers[0].1, &mut rng),
        Err(EscrowError::Attestation(AttestationFault::MeasurementNotListed))
    );
}

#[test]
fn a_report_is_issued_for_a_nonce_of_16_to_64_bytes_and_for_a_running_recovery_only() {
    let rig = rig();
    let mut rng = TestRng::new(510);
    let mut agent = rig.agent();
    assert_eq!(agent.attest(&NONCE, &mut rng), Err(EscrowError::NoRecovery));
    let request = rig.request("T");
    agent.begin(request, &mut rng).unwrap();
    assert_eq!(agent.attest(&[1; 15], &mut rng), Err(EscrowError::Attestation(AttestationFault::Nonce)));
    assert_eq!(agent.attest(&[1; 65], &mut rng), Err(EscrowError::Attestation(AttestationFault::Nonce)));
    let report = agent.attest(&[1; 16], &mut rng).unwrap();
    assert_eq!(report.measurement, Measurement::of_image(IMAGE_V1));
    assert_eq!(report.session_key.suite, SUITE_ROOT_1024);
    assert!(attestation_policy().check(&rig.policy, &report, &[1; 16]).is_ok());
}

#[test]
fn an_agent_issues_at_most_one_report_for_each_possible_officer() {
    let rig = rig();
    let mut rng = TestRng::new(511);
    let (mut agent, _) = started(&rig, &mut rng);
    for _ in 0..MAX_REPORTS {
        agent.attest(&NONCE, &mut rng).unwrap();
    }
    assert_eq!(
        agent.attest(&NONCE, &mut rng),
        Err(EscrowError::TooLarge { what: "escrow-reports", len: MAX_REPORTS + 1, max: MAX_REPORTS })
    );
}

#[test]
fn a_share_of_another_escrow_key_gives_a_seed_mismatch_and_no_key() {
    let rig = rig();
    let mut rng = TestRng::new(512);
    let foreign = split_seed(&crate::testkit::seed_of(99), &rig.custody, &mut rng).unwrap();
    let (mut agent, request) = started(&rig, &mut rng);
    // The honest share of officer 1 and a share of another key's split from officer 2.
    let honest = rig.release(&mut agent, &request, 0, &mut rng);
    agent.accept_share(&honest).unwrap();
    let report = agent.attest(&NONCE, &mut rng).unwrap();
    let wrong = release_seed_share(&rig.policy, &foreign[1], &request.id(), &report.digest(), &report.session_key, &rig.officers[1].1, &mut rng).unwrap();
    agent.accept_share(&wrong).unwrap();

    let mut sink = MemorySink::new();
    assert_eq!(agent.finish(NOW, &mut sink, &mut rng), Err(EscrowError::SeedMismatch));
    assert!(sink.records().is_empty(), "nothing is logged and nothing is released");
    assert!(agent.is_empty());
    let wiped = agent.last_wipe().unwrap();
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("share"), 2);
    assert_eq!(wiped.count("session-secret"), 1);
}

#[test]
fn shares_that_all_belong_to_another_escrow_key_give_a_seed_mismatch() {
    let rig = rig();
    let mut rng = TestRng::new(513);
    let foreign = split_seed(&crate::testkit::seed_of(98), &rig.custody, &mut rng).unwrap();
    let (mut agent, request) = started(&rig, &mut rng);
    for (officer, share) in foreign.iter().take(2).enumerate() {
        let report = agent.attest(&NONCE, &mut rng).unwrap();
        let release = release_seed_share(&rig.policy, share, &request.id(), &report.digest(), &report.session_key, &rig.officers[officer].1, &mut rng).unwrap();
        agent.accept_share(&release).unwrap();
    }
    assert_eq!(agent.finish(NOW, &mut MemorySink::new(), &mut rng), Err(EscrowError::SeedMismatch));
    assert!(agent.is_empty());
    assert!(agent.last_wipe().unwrap().all_zeroed());
}

#[test]
fn a_repeated_share_index_is_refused_and_changes_nothing() {
    let rig = rig();
    let mut rng = TestRng::new(514);
    let (mut agent, request) = started(&rig, &mut rng);
    let first = rig.release(&mut agent, &request, 0, &mut rng);
    agent.accept_share(&first).unwrap();
    assert_eq!(agent.accept_share(&first), Err(EscrowError::RepeatedShare(1)), "a replay");
    let again = rig.release(&mut agent, &request, 0, &mut rng);
    assert_eq!(agent.accept_share(&again), Err(EscrowError::RepeatedShare(1)), "a fresh release of the same index");

    let second = rig.release(&mut agent, &request, 1, &mut rng);
    agent.accept_share(&second).unwrap();
    let outcome = agent.finish(NOW, &mut MemorySink::new(), &mut rng).unwrap();
    let (_, envelope) = recovered(&outcome);
    let plain = open_recovered(&rig.policy, &rig.new_secret, &rig.member_id, &rig.escrow.id(), envelope).unwrap();
    assert_eq!(plain.as_slice(), rig.member_key.as_slice());
}

#[test]
fn a_share_that_does_not_open_with_the_session_key_is_refused() {
    let rig = rig();
    let mut rng = TestRng::new(515);
    let shares = split_seed(&rig.seed, &rig.custody, &mut rng).unwrap();
    let (mut agent, request) = started(&rig, &mut rng);
    let report = agent.attest(&NONCE, &mut rng).unwrap();
    // Signed by the right officer, sealed to a key that is not the agent's session key.
    let (elsewhere, _) = kem_keygen(SUITE_ROOT_1024, &mut rng).unwrap();
    let release = release_seed_share(&rig.policy, &shares[0], &request.id(), &report.digest(), &elsewhere, &rig.officers[0].1, &mut rng).unwrap();
    assert_eq!(agent.accept_share(&release), Err(EscrowError::ShareDoesNotOpen));
}

#[test]
fn a_sealed_plaintext_that_is_no_share_is_refused_and_the_plaintext_is_wiped() {
    let rig = rig();
    let mut rng = TestRng::new(516);
    let shares = split_seed(&rig.seed, &rig.custody, &mut rng).unwrap();
    let (mut agent, request) = started(&rig, &mut rng);
    let report = agent.attest(&NONCE, &mut rng).unwrap();
    let short = forge(&rig, &report, &request, 0, 1, &[1; 10], &mut rng);
    assert_eq!(agent.accept_share(&short), Err(EscrowError::Malformed("escrow-share-length")));
    // A share of index 2 sealed under a release that says index 1.
    let relabelled = forge(&rig, &report, &request, 0, 1, shares[1].to_bytes().as_slice(), &mut rng);
    assert_eq!(agent.accept_share(&relabelled), Err(EscrowError::Malformed("escrow-share-index")));
    agent.abort();
    let wiped = agent.last_wipe().unwrap();
    assert_eq!(wiped.count("share-plain"), 2);
    assert_eq!(wiped.count("share"), 0);
    assert!(wiped.all_zeroed());
}

#[test]
fn a_release_that_is_not_bound_to_this_request_or_a_report_it_issued_is_refused() {
    let rig = rig();
    let mut rng = TestRng::new(517);
    let shares = split_seed(&rig.seed, &rig.custody, &mut rng).unwrap();
    let (mut agent, request) = started(&rig, &mut rng);
    let report = agent.attest(&NONCE, &mut rng).unwrap();

    let other_request = rig.request("T-8 another request");
    let release = rig.release(&mut agent, &other_request, 0, &mut rng);
    assert_eq!(agent.accept_share(&release), Err(EscrowError::ReleaseNotBound), "a release for another request");

    let unissued = release_seed_share(&rig.policy, &shares[0], &request.id(), &[0; 48], &report.session_key, &rig.officers[0].1, &mut rng).unwrap();
    assert_eq!(agent.accept_share(&unissued), Err(EscrowError::ReleaseNotBound), "a report the agent never issued");
}

#[test]
fn a_release_of_an_officer_who_is_not_listed_or_holds_another_index_is_refused() {
    let rig = rig();
    let mut rng = TestRng::new(518);
    let shares = split_seed(&rig.seed, &rig.custody, &mut rng).unwrap();
    let (mut agent, request) = started(&rig, &mut rng);
    let report = agent.attest(&NONCE, &mut rng).unwrap();

    let (_, outsider) = OfficerSecrets::generate(&[SUITE_STRONG_1024], SUITE_STRONG_1024, &mut rng).unwrap();
    let from_outsider = release_seed_share(&rig.policy, &shares[0], &request.id(), &report.digest(), &report.session_key, &outsider, &mut rng).unwrap();
    assert_eq!(agent.accept_share(&from_outsider), Err(EscrowError::OfficerNotListed), "an officer who is not on the roster");

    let wrong_slot = release_seed_share(&rig.policy, &shares[0], &request.id(), &report.digest(), &report.session_key, &rig.officers[1].1, &mut rng).unwrap();
    assert_eq!(agent.accept_share(&wrong_slot), Err(EscrowError::OfficerNotListed), "officer 2 releasing the slot of officer 1");
}

#[test]
fn a_release_that_was_changed_after_the_officer_signed_it_is_refused() {
    let rig = rig();
    let mut rng = TestRng::new(519);
    let (mut agent, request) = started(&rig, &mut rng);
    let good = rig.release(&mut agent, &request, 0, &mut rng);

    let mut sealed = good.clone();
    let last = sealed.sealed.len() - 1;
    sealed.sealed[last] ^= 1;
    assert_eq!(agent.accept_share(&sealed), Err(EscrowError::OfficerSignature), "the sealed share");

    let mut signature = good.clone();
    signature.signature.records[0].bytes[0] ^= 1;
    assert_eq!(agent.accept_share(&signature), Err(EscrowError::OfficerSignature), "the signature");

    let mut suite = good.clone();
    suite.signature.suite = SUITE_ROOT_1024;
    assert_eq!(agent.accept_share(&suite), Err(EscrowError::OfficerSignature), "the suite of the signature");

    assert_eq!(agent.accept_share(&good), Ok(()), "the release itself is fine");
}

#[test]
fn fewer_shares_than_the_threshold_give_no_key_and_the_agent_wipes() {
    let rig = rig();
    for officers in [vec![], vec![1]] {
        let mut rng = TestRng::new(520);
        let mut sink = MemorySink::new();
        let (agent, result) = run(&rig, &officers, &mut sink, &mut rng);
        assert_eq!(result, Err(EscrowError::TooFewShares { have: officers.len(), need: 2 }));
        assert!(sink.records().is_empty());
        assert!(agent.is_empty());
        let wiped = agent.last_wipe().unwrap();
        assert!(wiped.all_zeroed());
        assert_eq!(wiped.count("share"), officers.len());
    }
}

#[test]
fn a_request_for_another_escrow_key_or_generation_does_not_start() {
    let rig = rig();
    let other = Rig::new(Custody::member(2, 3).unwrap(), 42, 521);
    let mut rng = TestRng::new(522);
    let mut agent = rig.agent();

    let task = Task::Recover { member_id: rig.member_id.clone(), wrap: rig.wrap.clone(), new_key: rig.new_public.clone() };
    let foreign_key = RecoveryRequest::new(other.escrow.id(), rig.generation, "T", task.clone()).unwrap();
    assert_eq!(agent.begin(foreign_key, &mut rng), Err(EscrowError::WrongEscrowKey));

    let stale = RecoveryRequest::new(rig.escrow.id(), rig.generation + 1, "T", task).unwrap();
    assert_eq!(agent.begin(stale, &mut rng), Err(EscrowError::StaleGeneration { got: rig.generation + 1, want: rig.generation }));

    let task = Task::Recover { member_id: rig.member_id.clone(), wrap: other.wrap.clone(), new_key: rig.new_public.clone() };
    let foreign_wrap = RecoveryRequest::new(rig.escrow.id(), rig.generation, "T", task).unwrap();
    assert_eq!(agent.begin(foreign_wrap, &mut rng), Err(EscrowError::WrongEscrowKey), "a wrap of another escrow key");
    assert!(agent.is_empty());
}

#[test]
fn one_recovery_runs_at_a_time_and_every_call_needs_one() {
    let rig = rig();
    let mut rng = TestRng::new(523);
    let mut agent = rig.agent();
    let request = rig.request("T");
    let release = ShareRelease {
        officer: rig.officers[0].0.id(),
        index: 1,
        request_id: request.id(),
        report_digest: vec![0; 48],
        sealed: Vec::new(),
        signature: sign(&rig.policy, &rig.officers[0].1.sign, RELEASE_DOMAIN, b"x", &mut rng).unwrap(),
    };
    assert_eq!(agent.accept_share(&release), Err(EscrowError::NoRecovery));
    assert_eq!(agent.finish(NOW, &mut MemorySink::new(), &mut rng).unwrap_err(), EscrowError::NoRecovery);
    agent.abort();
    assert!(agent.last_wipe().is_none(), "an abort with nothing running wipes nothing");

    agent.begin(request.clone(), &mut rng).unwrap();
    assert_eq!(agent.begin(request, &mut rng), Err(EscrowError::RecoveryRunning));
    assert!(!agent.is_empty(), "the first recovery is still running");
}

#[test]
fn an_abort_wipes_what_a_running_recovery_holds() {
    let rig = rig();
    let mut rng = TestRng::new(524);
    let (mut agent, request) = started(&rig, &mut rng);
    let release = rig.release(&mut agent, &request, 0, &mut rng);
    agent.accept_share(&release).unwrap();
    agent.abort();
    assert!(agent.is_empty());
    let wiped = agent.last_wipe().unwrap();
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("share"), 1);
    assert_eq!(wiped.count("share-plain"), 1);
    assert_eq!(wiped.count("session-secret"), 1);
    assert_eq!(wiped.count("seed"), 0, "the seed was never joined");
    assert_eq!(agent.finish(NOW, &mut MemorySink::new(), &mut rng).unwrap_err(), EscrowError::NoRecovery);
}

#[test]
fn a_wrap_that_the_rebuilt_key_does_not_open_gives_no_key() {
    let rig = rig();
    let mut rng = TestRng::new(525);
    let mut damaged = rig.wrap.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    let cases = [("a damaged wrap", rig.member_id.clone(), damaged), ("another member's id", b"member-bob".to_vec(), rig.wrap.clone())];
    for (name, member_id, wrap) in cases {
        let task = Task::Recover { member_id, wrap, new_key: rig.new_public.clone() };
        let request = RecoveryRequest::new(rig.escrow.id(), rig.generation, "T", task).unwrap();
        let mut agent = rig.agent();
        agent.begin(request.clone(), &mut rng).unwrap();
        for officer in [0, 1] {
            let release = rig.release(&mut agent, &request, officer, &mut rng);
            agent.accept_share(&release).unwrap();
        }
        let mut sink = MemorySink::new();
        assert_eq!(agent.finish(NOW, &mut sink, &mut rng), Err(EscrowError::WrapDoesNotOpen), "{name}");
        assert!(sink.records().is_empty(), "{name}");
        assert!(agent.is_empty(), "{name}");
        let wiped = agent.last_wipe().unwrap();
        assert!(wiped.all_zeroed(), "{name}");
        assert_eq!(wiped.count("seed"), 1, "{name}");
        assert_eq!(wiped.count("escrow-secret"), 1, "{name}");
        assert_eq!(wiped.count("member-key"), 0, "{name}");
    }
}

#[test]
fn a_failing_random_source_starts_nothing() {
    let rig = rig();
    let mut agent = rig.agent();
    let error = agent.begin(rig.request("T"), &mut BrokenRng).unwrap_err();
    assert_eq!(error.crypto(), Some(&azul_crypto::CryptoError::Rng));
    assert!(agent.is_empty());
}

#[test]
fn a_roster_that_does_not_fit_the_custody_is_refused() {
    let rig = rig();
    let check = |change: &dyn Fn(&mut AgentConfig)| {
        let mut config = rig.config();
        change(&mut config);
        SoftAgent::new(config).unwrap_err()
    };
    assert_eq!(check(&|config| drop(config.roster.pop())), EscrowError::Malformed("escrow-roster-size"));
    assert_eq!(check(&|config| config.roster[0].index = 0), EscrowError::Malformed("escrow-roster-index"));
    assert_eq!(check(&|config| config.roster[0].index = 4), EscrowError::Malformed("escrow-roster-index"));
    assert_eq!(check(&|config| config.roster[1].index = 1), EscrowError::Malformed("escrow-roster-repeated"));
    assert_eq!(
        check(&|config| config.roster[1].keys = config.roster[0].keys.clone()),
        EscrowError::Malformed("escrow-roster-repeated"),
        "one officer on two slots"
    );
    let (weak_keys, _) = sig_keygen(SUITE_HYBRID_768, &mut TestRng::new(526)).unwrap();
    assert_eq!(check(&|config| config.roster[2].keys = weak_keys.clone()), EscrowError::Malformed("escrow-roster-suite"));
    assert_eq!(check(&|config| config.audit_signer = audit_keys(SUITE_HYBRID_768).1), EscrowError::Malformed("escrow-audit-signer-suite"));
}

#[test]
fn the_agent_never_prints_a_key() {
    let rig = rig();
    let mut agent = rig.agent();
    assert!(format!("{agent:?}").contains("running: false"));
    agent.begin(rig.request("T"), &mut TestRng::new(527)).unwrap();
    let text = format!("{agent:?}");
    assert!(text.contains("running: true"));
    assert!(text.starts_with("SoftAgent"));
}

#[test]
fn the_owners_root_loop_runs_two_of_three_with_suite_4_officers_and_a_suite_4_audit_signature() {
    let rig = Rig::new(owner_root_custody(), 51, 600);
    assert_eq!((rig.custody.k(), rig.custody.n()), (2, 3));
    for stored in &rig.stored {
        assert_eq!(peek(&stored.envelope).unwrap().suite, SUITE_ROOT_1024, "a share of the owner's root is sealed at suite 4");
    }
    let mut rng = TestRng::new(601);
    let mut sink = MemorySink::new();
    let (agent, result) = run(&rig, &[1, 2], &mut sink, &mut rng);
    let outcome = result.unwrap();
    assert_eq!(outcome.audit.signature.suite, SUITE_ROOT_1024);
    outcome.audit.verify(&rig.policy, &rig.audit_verify(), SUITE_ROOT_1024).unwrap();
    assert_eq!(outcome.audit.verify(&rig.policy, &rig.audit_verify(), SUITE_STRONG_1024), Err(EscrowError::AuditSignature));
    assert_eq!(sink.records().len(), 1);
    let (_, envelope) = recovered(&outcome);
    let plain = open_recovered(&rig.policy, &rig.new_secret, &rig.member_id, &rig.escrow.id(), envelope).unwrap();
    assert_eq!(plain.as_slice(), rig.member_key.as_slice());
    assert!(agent.is_empty());
    assert!(agent.last_wipe().unwrap().all_zeroed());

    // An agent for the owner's root does not take a suite 3 audit key.
    let mut config = rig.config();
    config.audit_signer = audit_keys(SUITE_STRONG_1024).1;
    assert_eq!(SoftAgent::new(config).unwrap_err(), EscrowError::Malformed("escrow-audit-signer-suite"));
}
