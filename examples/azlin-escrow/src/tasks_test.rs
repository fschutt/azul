//! Reshare and rotation as tasks of the key agent: the officers release, the agent joins, the task
//! runs, the audit record is in the log, and the new generation or the new key works afterwards.

use crate::agent::{KeyAgent, Outcome, SoftAgent, TaskResult};
use crate::attest::Attestation;
use crate::audit::{hex, AuditRecord, LogSink, MemorySink, SinkError};
use crate::custody::Custody;
use crate::error::EscrowError;
use crate::release::{release_share, ReportCheck, ShareRelease};
use crate::request::{RecoveryRequest, Task};
use crate::rotate::{Handover, MemberWrap, INITIAL_GENERATION};
use crate::shares::{OfficerSecrets, SealedShare};
use crate::testkit::{attestation_policy, Rig, TestRng};
use crate::wrap::{open_recovered, wrap_member_key};
use azul_crypto::registry::SUITE_STRONG_1024;

const NOW: u64 = 1_800_000_000;
const BOB_KEY: &[u8] = b"the member key of Bob (a throw-away test value)";

/// A log that refuses every record.
struct FailingSink;

impl LogSink for FailingSink {
    fn append(&mut self, _record: &AuditRecord) -> Result<(), SinkError> {
        Err(SinkError("sink-full"))
    }
}

fn rig(key_byte: u8) -> Rig {
    Rig::new(Custody::member(2, 3).unwrap(), key_byte, 800)
}

fn handover_for(rng: &mut TestRng) -> (Handover, Vec<OfficerSecrets>) {
    let custody = Custody::member(2, 3).unwrap();
    let (bundles, secrets): (Vec<_>, Vec<_>) = (0..3).map(|_| OfficerSecrets::generate(&[SUITE_STRONG_1024], SUITE_STRONG_1024, rng).unwrap()).unzip();
    (Handover::new(custody, bundles).unwrap(), secrets)
}

fn two_wraps(rig: &Rig, rng: &mut TestRng) -> Vec<MemberWrap> {
    let ada = MemberWrap { member_id: rig.member_id.clone(), wrap: rig.wrap.clone() };
    let bob = MemberWrap { member_id: b"member-bob".to_vec(), wrap: wrap_member_key(&rig.policy, b"member-bob", BOB_KEY, &rig.escrow, rng).unwrap() };
    vec![ada, bob]
}

/// The release of one officer: any stored share, any secrets, a report of the running agent.
fn release_by(rig: &Rig, agent: &mut SoftAgent, request: &RecoveryRequest, stored: &SealedShare, officer: &OfficerSecrets, nonce_byte: u8, rng: &mut TestRng) -> ShareRelease {
    let nonce = [nonce_byte; 24];
    let report: Attestation = agent.attest(&nonce, rng).unwrap();
    let attest = attestation_policy();
    let check = ReportCheck { policy: &attest, attestation: &report, nonce: &nonce };
    release_share(&rig.policy, &check, request, stored, officer, rng).unwrap()
}

/// A whole task with the rig's own officers `officers` (0 based).
fn run_task(rig: &Rig, task: Task, officers: &[usize], sink: &mut dyn LogSink, rng: &mut TestRng) -> (SoftAgent, Result<Outcome, EscrowError>) {
    let mut agent = rig.agent();
    let request = RecoveryRequest::new(rig.escrow.id(), rig.generation, "T-9 officers change", task).unwrap();
    agent.begin(request.clone(), rng).unwrap();
    for officer in officers {
        let nonce_byte = u8::try_from(*officer).unwrap() + 1;
        let release = release_by(rig, &mut agent, &request, &rig.stored[*officer], &rig.officers[*officer].1, nonce_byte, rng);
        agent.accept_share(&release).unwrap();
    }
    let result = agent.finish(NOW, sink, rng);
    (agent, result)
}

/// A recovery of the member key with the new officers of a handover, on an agent of the new
/// generation or the new key.
fn recover_with_new_officers(rig: &Rig, agent: &mut SoftAgent, request: &RecoveryRequest, stored: &[SealedShare], officers: &[OfficerSecrets], rng: &mut TestRng) -> Vec<u8> {
    agent.begin(request.clone(), rng).unwrap();
    for i in [0, 2] {
        let release = release_by(rig, agent, request, &stored[i], &officers[i], u8::try_from(i).unwrap() + 1, rng);
        agent.accept_share(&release).unwrap();
    }
    let outcome = agent.finish(NOW, &mut MemorySink::new(), rng).unwrap();
    match outcome.result {
        TaskResult::Recovered { envelope, .. } => envelope,
        other => panic!("the task gave {other:?}, not a recovered key"),
    }
}

#[test]
fn the_agent_reshares_to_new_officers_and_the_next_generation_recovers_the_member_key() {
    let rig = rig(71);
    let mut rng = TestRng::new(801);
    let (handover, officers) = handover_for(&mut rng);
    let mut sink = MemorySink::new();
    let (agent, result) = run_task(&rig, Task::Reshare { handover: handover.clone() }, &[0, 1], &mut sink, &mut rng);
    let outcome = result.unwrap();
    let TaskResult::Reshared(reshared) = &outcome.result else {
        panic!("the task gave {:?}, not a reshare", outcome.result);
    };
    assert_eq!(reshared.generation, rig.generation + 1);
    assert_eq!(reshared.sealed.len(), 3);

    // The audit record is in the log, verifies, and names the task, the generation and the officers.
    assert_eq!(sink.records(), [outcome.audit.clone()].as_slice());
    outcome.audit.verify(&rig.policy, &rig.audit_verify(), SUITE_STRONG_1024).unwrap();
    let text = &outcome.audit.text;
    for line in ["task: reshare\n", "new-generation: 2\n", "new-custody: 2-of-3\n"] {
        assert!(text.contains(line), "the record has {line:?}");
    }
    for (i, officer) in handover.officers().iter().enumerate() {
        let line = format!("new-officer: {} {}\n", i + 1, hex(&officer.id().0));
        assert!(text.contains(line.as_str()), "the record has {line:?}");
    }

    // Everything the task held is wiped: two old shares, three new ones, the seed, both KEM secrets.
    assert!(agent.is_empty());
    let wiped = agent.last_wipe().unwrap();
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("share"), 5);
    assert_eq!(wiped.count("seed"), 1);
    assert_eq!(wiped.count("escrow-secret"), 2);

    // An agent of generation 2 with the new roster takes the new shares and opens the old wrap.
    let mut config = rig.config();
    config.generation = reshared.generation;
    config.roster = handover.roster();
    let mut next = SoftAgent::new(config).unwrap();
    let request = RecoveryRequest::new(
        rig.escrow.id(),
        reshared.generation,
        "T-10 after the reshare",
        Task::Recover { member_id: rig.member_id.clone(), wrap: rig.wrap.clone(), new_key: rig.new_public.clone() },
    )
    .unwrap();
    let envelope = recover_with_new_officers(&rig, &mut next, &request, &reshared.sealed, &officers, &mut rng);
    let plain = open_recovered(&rig.policy, &rig.new_secret, &rig.member_id, &rig.escrow.id(), &envelope).unwrap();
    assert_eq!(plain.as_slice(), rig.member_key.as_slice());
}

#[test]
fn after_a_reshare_the_old_generation_is_refused_by_the_agent_and_by_the_officers_client() {
    let rig = rig(72);
    let mut rng = TestRng::new(802);
    let (handover, officers) = handover_for(&mut rng);
    let (_, result) = run_task(&rig, Task::Reshare { handover: handover.clone() }, &[0, 1], &mut MemorySink::new(), &mut rng);
    let outcome = result.unwrap();
    let TaskResult::Reshared(reshared) = &outcome.result else {
        panic!("the task gave {:?}, not a reshare", outcome.result);
    };

    // An agent of the new generation does not begin a request of the old one.
    let mut config = rig.config();
    config.generation = reshared.generation;
    config.roster = handover.roster();
    let mut next = SoftAgent::new(config).unwrap();
    let old_request = rig.request("T-11 with the old generation");
    assert_eq!(next.begin(old_request.clone(), &mut rng), Err(EscrowError::StaleGeneration { got: rig.generation, want: reshared.generation }));

    // An agent of the old generation does not begin a request of the new one.
    let mut old_agent = rig.agent();
    let new_request = RecoveryRequest::new(
        rig.escrow.id(),
        reshared.generation,
        "T-12 with the new generation",
        Task::Recover { member_id: rig.member_id.clone(), wrap: rig.wrap.clone(), new_key: rig.new_public.clone() },
    )
    .unwrap();
    assert_eq!(old_agent.begin(new_request.clone(), &mut rng), Err(EscrowError::StaleGeneration { got: reshared.generation, want: rig.generation }));

    // An officer's client does not release a share of the old generation for the new request.
    let mut running = SoftAgent::new({
        let mut config = rig.config();
        config.generation = reshared.generation;
        config.roster = handover.roster();
        config
    })
    .unwrap();
    running.begin(new_request.clone(), &mut rng).unwrap();
    let report = running.attest(&[7; 24], &mut rng).unwrap();
    let attest = attestation_policy();
    let check = ReportCheck { policy: &attest, attestation: &report, nonce: &[7; 24] };
    assert_eq!(
        release_share(&rig.policy, &check, &new_request, &rig.stored[0], &rig.officers[0].1, &mut rng),
        Err(EscrowError::StaleGeneration { got: rig.generation, want: reshared.generation })
    );
    // The new share of the same officer slot is released.
    assert!(release_share(&rig.policy, &check, &new_request, &reshared.sealed[0], &officers[0], &mut rng).is_ok());
}

#[test]
fn a_log_that_refuses_the_record_gets_no_new_shares_out() {
    let rig = rig(73);
    let mut rng = TestRng::new(803);
    let (handover, _) = handover_for(&mut rng);
    let (agent, result) = run_task(&rig, Task::Reshare { handover }, &[0, 1], &mut FailingSink, &mut rng);
    assert_eq!(result, Err(EscrowError::Sink("sink-full")));
    assert!(agent.is_empty());
    let wiped = agent.last_wipe().unwrap();
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("share"), 5, "the fresh shares were made and wiped, and none left");
}

#[test]
fn the_agent_rotates_the_key_and_every_wrap_and_the_new_key_recovers_a_member() {
    let rig = rig(74);
    let mut rng = TestRng::new(804);
    let wraps = two_wraps(&rig, &mut rng);
    let (handover, officers) = handover_for(&mut rng);
    let mut sink = MemorySink::new();
    let (agent, result) = run_task(&rig, Task::Rotate { handover: handover.clone(), wraps: wraps.clone() }, &[1, 2], &mut sink, &mut rng);
    let outcome = result.unwrap();
    let TaskResult::Rotated(rotated) = &outcome.result else {
        panic!("the task gave {:?}, not a rotation", outcome.result);
    };
    assert_ne!(rotated.escrow.id(), rig.escrow.id());
    assert_eq!(rotated.generation, INITIAL_GENERATION);
    assert_eq!(rotated.wraps.len(), 2);
    assert_eq!(rotated.sealed.len(), 3);

    assert_eq!(sink.records(), [outcome.audit.clone()].as_slice());
    outcome.audit.verify(&rig.policy, &rig.audit_verify(), SUITE_STRONG_1024).unwrap();
    let text = &outcome.audit.text;
    for line in [
        "task: rotate\n".to_owned(),
        format!("new-escrow-key: {}\n", hex(&rotated.escrow.id().0)),
        "new-generation: 1\n".to_owned(),
        "wraps: 2\n".to_owned(),
        "new-custody: 2-of-3\n".to_owned(),
        format!("escrow-key: {}\n", hex(&rig.escrow.id().0)),
    ] {
        assert!(text.contains(line.as_str()), "the record has {line:?}");
    }

    // Wiped: the two old shares and the three new ones, the old seed and the new one, both KEM secrets
    // of the task, the two member keys.
    assert!(agent.is_empty());
    let wiped = agent.last_wipe().unwrap();
    assert!(wiped.all_zeroed());
    assert_eq!(wiped.count("share"), 5);
    assert_eq!(wiped.count("seed"), 1);
    assert_eq!(wiped.count("new-seed"), 1);
    assert_eq!(wiped.count("escrow-secret"), 2);
    assert_eq!(wiped.count("member-key"), 2);

    // An agent of the new key takes the new shares and recovers Ada from her new wrap.
    let mut config = rig.config();
    config.escrow = rotated.escrow.clone();
    config.generation = rotated.generation;
    config.roster = handover.roster();
    let mut next = SoftAgent::new(config).unwrap();
    let request = RecoveryRequest::new(
        rotated.escrow.id(),
        rotated.generation,
        "T-13 after the rotation",
        Task::Recover { member_id: rig.member_id.clone(), wrap: rotated.wraps[0].wrap.clone(), new_key: rig.new_public.clone() },
    )
    .unwrap();
    let envelope = recover_with_new_officers(&rig, &mut next, &request, &rotated.sealed, &officers, &mut rng);
    let plain = open_recovered(&rig.policy, &rig.new_secret, &rig.member_id, &rotated.escrow.id(), &envelope).unwrap();
    assert_eq!(plain.as_slice(), rig.member_key.as_slice());

    // The old agent does not begin a request for the new key.
    let mut old_agent = rig.agent();
    assert_eq!(old_agent.begin(request, &mut rng), Err(EscrowError::WrongEscrowKey));
}

#[test]
fn a_rotation_with_a_wrap_of_another_key_does_not_start_and_with_a_damaged_wrap_gives_nothing() {
    let rig = rig(75);
    let mut rng = TestRng::new(805);
    let (handover, _) = handover_for(&mut rng);
    let other = Rig::new(Custody::member(2, 3).unwrap(), 76, 806);

    let foreign = vec![MemberWrap { member_id: other.member_id.clone(), wrap: other.wrap.clone() }];
    let request = RecoveryRequest::new(rig.escrow.id(), rig.generation, "T", Task::Rotate { handover: handover.clone(), wraps: foreign }).unwrap();
    let mut agent = rig.agent();
    assert_eq!(agent.begin(request, &mut rng), Err(EscrowError::WrongEscrowKey));
    assert!(agent.is_empty());

    let mut wraps = two_wraps(&rig, &mut rng);
    let last = wraps[1].wrap.len() - 1;
    wraps[1].wrap[last] ^= 1;
    let mut sink = MemorySink::new();
    let (agent, result) = run_task(&rig, Task::Rotate { handover, wraps }, &[0, 1], &mut sink, &mut rng);
    assert_eq!(result, Err(EscrowError::WrapDoesNotOpen));
    assert!(sink.records().is_empty());
    assert!(agent.is_empty());
    assert!(agent.last_wipe().unwrap().all_zeroed());
}
