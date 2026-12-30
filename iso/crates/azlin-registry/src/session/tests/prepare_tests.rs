//! S9B-16: the leader's step before the entry (`prepare_refresh`), from the frame of azlin-creds to the command
//! that every voter applies.

use azlin_creds::{RefreshFrom, RefreshRequest as WireRequest};
use azlin_keys::EntropyError;
use azlin_regbase::{AsksFrom, ClientVersion, CredentialNonce, KeyProof, Way};
use azlin_seams::RestoreEpoch;

use crate::rows::{MemberState, ProofOnConnection};
use crate::session::{
    apply_refresh, prepare_refresh, AttestationFacts, PrepareError, RefreshCmd, RefreshOutcome,
    RefreshRefusal, RefreshRequest, RefreshSubject, SsoFacts,
};
use crate::testkit::{connection, key_proof, Fixture};

use super::support::{
    add_app, app_proof, commit, day, device_proof, device_row, grant_of, key_of, memory, nonce,
    refusal_of, stamp, text, way_cmd, with_key, FailsAfter, SeededEntropy, SCENARIO_NOW,
};

const NOW: u64 = SCENARIO_NOW;

/// The frame of whoever asks, on the connection of `shown`, as the server hands it on: it was written, sent
/// and read.
fn request(fx: &Fixture, from: RefreshFrom, shown: &ProofOnConnection) -> RefreshRequest {
    let sent = WireRequest {
        account: fx.account,
        from,
        client: ClientVersion::new(1, 2, 3),
    };
    RefreshRequest {
        wire: WireRequest::decode(&sent.encode().unwrap()).unwrap(),
        exporter: shown.exporter,
        restores: RestoreEpoch::new(2),
        sso: None,
        attestation: None,
    }
}

/// The first question of the fixture's device.
fn of_device(fx: &Fixture, shown: &ProofOnConnection) -> RefreshRequest {
    question_of_device(fx, shown, None, 1)
}

/// A question of the fixture's device.
fn question_of_device(
    fx: &Fixture,
    shown: &ProofOnConnection,
    last: Option<CredentialNonce>,
    attempt: u32,
) -> RefreshRequest {
    let from = RefreshFrom::Device {
        device: fx.device,
        proof: shown.proof.clone(),
        last,
        attempt,
    };
    request(fx, from, shown)
}

/// S9B-16: the command says what the frame says, and beside it what the server knows: the connection, the number
/// of the restore, and what the leader has verified. Only the number of the credential is new.
#[test]
fn s9b_16_the_command_says_what_the_frame_says() {
    let (mut fx, key) = with_key(0x61);
    let shown = device_proof(&fx, fx.device, &key, 0x91);
    let mut asks = question_of_device(&fx, &shown, Some(nonce(8)), 5);
    let sso = Some(SsoFacts {
        provider: text("acme"),
        auth_time: stamp(NOW - 60),
    });
    let attestation = Some(AttestationFacts {
        policy: text("platform"),
    });
    asks.sso = sso.clone();
    asks.attestation = attestation.clone();
    let cmd = prepare_refresh(&mut SeededEntropy::new(1), asks).unwrap();
    let expected = RefreshCmd {
        account: fx.account,
        subject: RefreshSubject::Device {
            device: fx.device,
            proof: shown,
            last: Some(nonce(8)),
            attempt: 5,
        },
        nonce: cmd.nonce,
        client: ClientVersion::new(1, 2, 3),
        restores: RestoreEpoch::new(2),
        sso,
        attestation,
    };
    assert_eq!(cmd, expected);

    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let shown = app_proof(&fx, member, &key, 0x92);
    let from = RefreshFrom::App {
        member,
        proof: shown.proof.clone(),
    };
    let asks = request(&fx, from, &shown);
    let cmd = prepare_refresh(&mut SeededEntropy::new(1), asks).unwrap();
    let proof = shown;
    assert_eq!(cmd.subject, RefreshSubject::App { member, proof });
}

/// Somebody with his code: his frame has the signatures of that key, and no place for one of a chip. The
/// registry knows no way of his here, so he is refused.
#[test]
fn s9b_16_a_way_back_signs_without_a_chip() {
    let fx = Fixture::personal();
    let key = key_of(0x66);
    let expected = way_cmd(&fx, fx.owner, Way::Code, &key, 0x95).subject;
    let RefreshSubject::Recovering { member, way, proof } = &expected else {
        panic!("a way back: {expected:?}");
    };
    let KeyProof {
        signature,
        hardware,
    } = proof.proof.clone();
    assert_eq!(hardware, None);
    let from = RefreshFrom::Recovering {
        member: *member,
        way: *way,
        signatures: signature,
    };
    let asks = request(&fx, from, proof);
    let cmd = prepare_refresh(&mut SeededEntropy::new(3), asks).unwrap();
    assert_eq!(cmd.subject, expected);
    let applied = apply_refresh(&fx.reg, &memory(), &fx.ctx(7, NOW), &cmd).unwrap();
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
}

/// The same seed gives the same command; another seed gives another number.
#[test]
fn s9b_16_prepare_is_deterministic_per_seed() {
    let (fx, key) = with_key(0x64);
    let shown = device_proof(&fx, fx.device, &key, 0x96);
    let make =
        |seed: u64| prepare_refresh(&mut SeededEntropy::new(seed), of_device(&fx, &shown)).unwrap();
    assert_eq!(make(5), make(5));
    assert_ne!(make(5).nonce, make(6).nonce);
    assert_eq!(make(5).subject, make(6).subject);
}

/// When the random source fails there is no command. A credential without a number of its own could never be
/// revoked alone.
#[test]
fn s9b_16_a_failing_random_source_is_an_error_and_never_a_number_of_zeroes() {
    let (fx, key) = with_key(0x65);
    let shown = device_proof(&fx, fx.device, &key, 0x97);
    let ask = |draws: usize| prepare_refresh(&mut FailsAfter::new(draws), of_device(&fx, &shown));
    let exhausted = PrepareError::Entropy(EntropyError::Exhausted);
    assert_eq!(ask(0).unwrap_err(), exhausted);
    let cmd = ask(1).unwrap();
    assert_ne!(cmd.nonce, CredentialNonce::from_bytes([0; 16]));
}

/// The server fills in the connection itself. A frame that somebody wrote down on another connection proves
/// nothing on this one.
#[test]
fn s9b_16_a_frame_from_another_connection_is_refused() {
    let (fx, key) = with_key(0x67);
    let shown = device_proof(&fx, fx.device, &key, 0x98);
    let mut asks = of_device(&fx, &shown);
    asks.exporter = connection(0x99);
    let cmd = prepare_refresh(&mut SeededEntropy::new(4), asks).unwrap();
    let applied = apply_refresh(&fx.reg, &memory(), &fx.ctx(7, NOW), &cmd).unwrap();
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
}

/// Four questions of a laptop through the frames: the first answer comes, the second one is lost, and the third
/// question names the first credential once more, with the next number.
#[test]
fn s9b_03_a_lost_answer_through_the_frames() {
    let (mut fx, key) = with_key(0x68);
    let mut entropy = SeededEntropy::new(0x303);
    let mut holds = None;
    for (connection, attempt, comes) in [(1, 1, true), (2, 1, false), (3, 2, true), (4, 1, true)] {
        let from = AsksFrom::Device {
            device: fx.device,
            last: holds,
            attempt,
        };
        let shown = key_proof(&from, &fx.account, connection, &key);
        let asks = question_of_device(&fx, &shown, holds, attempt);
        assert_eq!(asks.wire.from.says(), from);
        let cmd = prepare_refresh(&mut entropy, asks).unwrap();
        let unix = NOW + u64::from(connection);
        let applied = apply_refresh(&fx.reg, &memory(), &fx.ctx(7, unix), &cmd).unwrap();
        assert!(matches!(applied.reply, RefreshOutcome::Granted(_)));
        commit(&mut fx, &applied);
        let row = device_row(&fx, fx.device);
        let last = row.last_given.unwrap();
        assert_eq!(last.named, holds);
        assert_eq!((last.attempt, last.gave), (attempt, cmd.nonce));
        assert_eq!(row.twice_on, None);
        if comes {
            holds = Some(grant_of(&applied).facts.nonce);
        }
    }
}
