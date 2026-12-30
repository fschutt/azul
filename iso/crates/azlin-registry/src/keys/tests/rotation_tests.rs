//! S9F-06, S9F-07, S9F-09, S9F-10, S9F-13: when the credential key changes, how long the old one counts,
//! and what a change of the voters or of the map leads to (planning/architecture.md section 2.4 "The
//! credential key rotates every 30 days"; DRIFT D-11).

use azlin_creds::{
    verify_credential, CredError, Credential, CredentialIssuer, GrantClaims, Holder,
    InstalledAccount, LogRef, Scope, Scopes, Shown, VerifierNow, VerifyRules, MAX_CERT_SPAN,
};
use azlin_keys::Span;
use azlin_regbase::{
    AccountId, CredentialNonce, Exporter, LeaderTime, MemberId, Place, PolicyEpoch, SealedBlob,
};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

use super::support::*;
use crate::keys::{
    ForceWhy, KeyCmd, KeyOutcome, KeyRefusal, LiveKey, OperatorNeed, RotationPlan, RotationRules,
    RulesError, CREDENTIAL_TAIL, ROTATION_PERIOD, STAGE_LEAD,
};
use crate::rows::{KeyKind, KeyState, VoterSet};
use crate::session::expiry::MAX_CREDENTIAL_TTL;
use crate::store::{Change, RegistryRead, RegistryStore};
use crate::testkit::SeededRng;

/// Half a day and half a minute: written down here, not taken from the code.
const TAIL: u64 = 12 * 3_600 + 30;

/// S9F-06: the second at which each step is due, with a key that took over on day 0.
#[test]
fn s9f_06_the_schedule() {
    assert_eq!(CREDENTIAL_TAIL, Span::secs(TAIL));
    let mut world = World::founded(&[1, 2, 3]);
    let nothing = RotationPlan::default();
    for quiet in [at(0, 1), at(22, 0), at(22, DAY - 1)] {
        assert_eq!(world.plan(quiet), nothing, "{quiet:?}");
    }
    let stage = world.plan(at(23, 0)).stage.expect("seven days ahead");
    assert_eq!(stage.epoch, e(2));
    assert_eq!(stage.not_before, at(23, 0));
    assert_eq!(
        stage.not_after,
        at(60, TAIL),
        "it signs until day 60, and its last credential ends half a day later"
    );
    assert_eq!(
        world.plan(at(23, 0)).force,
        None,
        "it is only the day for it"
    );

    // Made, then tried; no second key while this one waits.
    let cmd = world.new_key(at(23, 0));
    assert_eq!(world.apply(&cmd, at(23, 0)), KeyOutcome::Done);
    let made = world.plan(at(23, 0));
    assert_eq!((made.stage, made.probe), (None, Some(e(2))));
    assert_eq!(world.plan(at(31, 0)).stage, None, "still the same key");
    world.lead(at(23, 0));
    assert_eq!(world.state(2), KeyState::Probed);

    // It takes over on day 30, not a second earlier.
    for quiet in [at(23, 1), at(29, 0), at(29, DAY - 1)] {
        assert_eq!(world.plan(quiet), nothing, "{quiet:?}");
    }
    assert_eq!(world.plan(at(30, 0)).activate, Some(e(2)));
    world.lead(at(30, 0));
    assert_eq!(world.active(), Some(e(2)));

    // The old one ends when its last credential has.
    assert_eq!(world.plan(at(30, TAIL - 1)), nothing);
    assert_eq!(world.plan(at(30, TAIL)).retire, [e(1)]);
    world.lead(at(30, TAIL));
    assert_eq!(world.state(1), KeyState::Retired);

    // And the next round is 30 days later.
    assert_eq!(world.plan(at(52, DAY - 1)), nothing);
    assert_eq!(world.plan(at(53, 0)).stage.map(|s| s.epoch), Some(e(3)));
}

/// S9F-06, a leader that was away: the key is made when it comes back and takes over at once, and its own
/// 30 days are whole.
#[test]
fn s9f_06_a_late_leader_makes_up_for_it() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(41, 7);
    let stage = world.plan(now).stage.expect("overdue");
    assert_eq!((stage.not_before, stage.not_after), (now, at(71, 7 + TAIL)));
    world.lead(now);
    assert_eq!(world.active(), Some(e(2)));
    // The old certificate had ended before: its row does not live longer than that.
    assert_eq!(world.row(KeyKind::Credential, 1).not_after, at(30, TAIL));
}

/// The rules that come in from the program's start make a schedule, or they are refused there.
#[test]
fn s9f_06_rules_that_are_no_schedule_are_refused() {
    let (day, week) = (Span::days(1), Span::days(7));
    assert_eq!(
        RotationRules::new(ROTATION_PERIOD, STAGE_LEAD),
        Ok(RotationRules::default())
    );
    assert_eq!(
        RotationRules::new(week, week),
        Err(RulesError::LeadNotBelowPeriod)
    );
    assert_eq!(
        RotationRules::new(CREDENTIAL_TAIL, Span::secs(1)),
        Err(RulesError::PeriodTooShort)
    );
    assert!(RotationRules::new(day, Span::hours(1)).is_ok());
    // 45 days is the longest certificate: 37 days and the lead of a week, without the half day.
    assert!(RotationRules::new(Span::days(37), week).is_ok());
    assert_eq!(
        RotationRules::new(Span::days(38), week),
        Err(RulesError::CertificateTooLong)
    );
    assert_eq!(MAX_CERT_SPAN, Span::days(45));
    assert_eq!(
        CREDENTIAL_TAIL,
        Span::secs(MAX_CREDENTIAL_TTL.as_secs() + VerifyRules::DEFAULT.skew.as_secs()),
        "the registry grants no credential that lives longer"
    );
}

/// A credential for a link, issued with this key at `from` until `until`.
fn issue(world: &mut World, key: &LiveKey, from: LeaderTime, until: LeaderTime) -> Credential {
    let anchors = world.reg.anchors().unwrap();
    let cert = key.certificate().clone();
    let issuer = CredentialIssuer::new(key.signer(), cert, &anchors, from, &mut world.ent).unwrap();
    let grant = GrantClaims {
        account: AccountId::from_bytes([1; 16]),
        member: MemberId::from_bytes([2; 16]),
        device: None,
        family: None,
        policy_epoch: PolicyEpoch::ZERO,
        scopes: Some(
            Scopes::new(vec![Scope::LogAppend {
                log: LogRef::from_bytes([3; 16]),
            }])
            .unwrap(),
        ),
        issued_at: from,
        expires_at: until,
        nonce: CredentialNonce::from_bytes([4; 16]),
        sso: None,
        holder: Holder::WhoeverHasIt,
        hardware: None,
        place: Place {
            seq: ChainSeq::new(5),
            hash: Hash48::from_bytes([6; 48]),
            restores: RestoreEpoch::ZERO,
        },
    };
    issuer.issue(grant, &mut world.ent).unwrap()
}

/// What a node says to this credential at `now`.
fn check(world: &World, credential: &Credential, now: LeaderTime) -> Result<(), CredError> {
    let exporter = Exporter::from_bytes([5; 64]);
    verify_credential(
        credential,
        &Shown {
            exporter: &exporter,
            proof: None,
        },
        &world.reg.anchors().unwrap(),
        &InstalledAccount::new(AccountId::from_bytes([1; 16]), GROUP),
        VerifierNow::trusted(now),
        &VerifyRules::DEFAULT,
    )
    .map(drop)
}

/// S9F-07: the certificate of a key lives exactly as long as the last credential it can have signed, plus
/// the clock difference, and not a second period.
#[test]
fn s9f_07_the_previous_key_lives_exactly_as_long_as_its_last_credential() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    let old = world.open(1).unwrap();
    // The last second in which key 1 signs, and the longest credential there is.
    let issued = at(29, DAY - 1);
    let ends = at(30, 12 * 3_600 - 1);
    let last = issue(&mut world, &old, issued, ends);
    world.lead(at(30, 0));
    assert_eq!(world.state(1), KeyState::Previous);

    assert_eq!(check(&world, &last, at(30, 0)), Ok(()));
    let second_before = at(30, 12 * 3_600 - 2);
    assert_eq!(check(&world, &last, second_before), Ok(()));
    assert_eq!(check(&world, &last, ends), Err(CredError::Expired));

    // The certificate outlives it by the clock difference, and then it is over. Nothing can be issued under
    // it that would show the end, so the certificate itself is looked at.
    let cert = old.certificate();
    assert_eq!(cert.not_after, at(30, TAIL));
    assert_eq!(cert.not_after, world.row(KeyKind::Credential, 1).not_after);
    let anchors = world.reg.anchors().unwrap();
    let late = CredentialIssuer::new(
        old.signer(),
        cert.clone(),
        &anchors,
        cert.not_after,
        &mut world.ent,
    );
    assert!(late.is_err(), "no node takes a credential of it any more");
}

/// S9F-09: a voter that joins later gets a copy of each key in use or waiting, and only then can it lead.
#[test]
fn s9f_09_a_new_voter_is_sealed_in() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.set_voters(&[1, 2, 3, 4]);
    let now = at(24, 0);
    let plan = world.plan(now);
    assert_eq!(
        plan.reseal,
        [
            (KeyKind::Identity, e(1), v(4)),
            (KeyKind::Credential, e(1), v(4)),
            (KeyKind::Credential, e(2), v(4)),
        ]
    );
    assert_eq!(plan.force, None, "a new voter is no reason for a new key");
    assert_eq!(
        world.open(4).unwrap_err(),
        crate::keys::KeyError::NoCopy {
            kind: KeyKind::Credential,
            epoch: e(1)
        }
    );

    let acts = world.lead(now);
    assert_eq!(acts.len(), 3);
    assert_eq!(world.plan(now), RotationPlan::default());
    assert_eq!(world.open(4).unwrap().epoch(), e(1));

    // The same copy again is a repeat; another one for a voter that has one is refused, and so is a copy for
    // somebody who is no voter.
    assert_eq!(world.apply(&acts[0], now), KeyOutcome::Stale);
    let other = SealedBlob::new(vec![9; 8]).unwrap();
    for voter in [4, 5] {
        let cmd = KeyCmd::Reseal {
            kind: KeyKind::Credential,
            epoch: e(1),
            voter: v(voter),
            blob: other.clone(),
        };
        assert_eq!(
            world.apply(&cmd, now),
            KeyOutcome::Refused(KeyRefusal::SealSet),
            "voter {voter}"
        );
    }
}

/// S9F-10: a voter that was removed still knows the key, so the group gets a new one at once.
#[test]
fn s9f_10_a_removed_voter_forces_a_rotation() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(4, 0);
    world.set_voters(&[1, 2]);
    let plan = world.plan(now);
    assert_eq!(plan.force, Some(ForceWhy::VoterRemoved));
    assert_eq!(plan.needs, [OperatorNeed::IdentityHeldByAStranger]);
    let stage = plan.stage.expect("at once, not on day 23");
    assert_eq!((stage.not_before, stage.not_after), (now, at(34, TAIL)));

    world.lead(now);
    assert_eq!(world.active(), Some(e(2)));
    let old = world.row(KeyKind::Credential, 1);
    assert_eq!(old.state, KeyState::Previous);
    assert_eq!(old.not_after, at(4, TAIL), "the short time, not day 30");
    let plan = world.plan(now);
    assert_eq!((plan.force, plan.stage), (None, None), "once, not for ever");
}

/// A key that waits and that a removed voter knows does not take over: another one is made.
#[test]
fn s9f_10_a_waiting_key_of_a_removed_voter_is_replaced() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.set_voters(&[1, 2]);
    let now = at(24, 0);
    let activate = KeyCmd::Activate { epoch: e(2) };
    assert_eq!(
        world.apply(&activate, now),
        KeyOutcome::Refused(KeyRefusal::SealSet)
    );
    world.lead(now);
    assert_eq!(world.state(2), KeyState::Retired);
    assert_eq!(world.active(), Some(e(3)));
}

/// S9F-10, the property: voters come and go in any order. As long as a removed voter knows a key that signs
/// or waits, the plan is not empty; and when the leader has done what the plan says, only voters of now hold
/// a copy of such a key, and each of them does.
#[test]
fn s9f_10_after_the_leaders_work_only_voters_hold_the_key() {
    let mut rng = SeededRng::new(0x9f10_0001);
    let mut world = World::founded(&[1, 2, 3]);
    let mut present: Vec<u64> = vec![1, 2, 3];
    let mut forced = 0;
    for round in 0..40u64 {
        let voter = 2 + rng.below(6);
        match present.iter().position(|n| *n == voter) {
            Some(place) => {
                present.remove(place);
            }
            None => present.push(voter),
        }
        world.set_voters(&present);
        let now = at(round, 0);
        let held = world.row(KeyKind::Credential, world.active().unwrap().get());
        let stranger = held.sealed.iter().any(|(v, _)| !present.contains(&v.get()));
        let plan = world.plan(now);
        assert_eq!(
            plan.force == Some(ForceWhy::VoterRemoved),
            stranger,
            "round {round}: {present:?}"
        );
        forced += u32::from(stranger);

        world.lead(now);
        let voters: VoterSet = world.reg.voters().unwrap();
        for row in world.reg.key_epochs(GROUP).unwrap() {
            if row.kind == KeyKind::Credential && !row.sealed.is_empty() {
                let holders: Vec<_> = row.sealed.iter().map(|(v, _)| *v).collect();
                assert_eq!(holders, voters.as_slice(), "round {round}: {:?}", row.epoch);
            }
        }
    }
    assert!(forced > 10, "only {forced} removals");
}

/// S9F-13: the map drops the identity key that certified the active key. The certificate does not count any
/// more, so a new key is made as soon as the group has an identity key that the map names.
#[test]
fn s9f_13_the_chain_is_rechecked_when_the_anchors_change() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(6, 0);
    world.name_identities(&[2]);
    let plan = world.plan(now);
    assert_eq!(plan.recertify, [e(1)]);
    assert_eq!(plan.force, Some(ForceWhy::ChainBroken));
    assert_eq!(plan.needs, [OperatorNeed::IdentityInMap]);
    assert_eq!(plan.stage, None, "nobody could certify it");
    let status = crate::keys::key_status(&world.reg, GROUP, v(1), now, &world.pinned()).unwrap();
    assert_eq!(status.faults, [crate::keys::KeyTrouble::ChainBroken]);

    assert_eq!(world.install(2, 2, now), KeyOutcome::Done);
    // The same public key with a fresh certificate is not enough: a new number is a new key.
    let old = world.row(KeyKind::Credential, 1).public;
    let plan = world.plan(now);
    assert_eq!(plan.stage.map(|stage| stage.epoch), Some(e(2)));
    world.lead(now);
    assert_eq!(world.active(), Some(e(2)));
    assert_ne!(world.row(KeyKind::Credential, 2).public, old);
    let plan = world.plan(now);
    assert!(plan.recertify.is_empty() && plan.needs.is_empty());
}

/// S9F-13, the end of the identity key's window: the map has named it, and only until day 10.
#[test]
fn s9f_13_the_window_of_the_identity_key_counts_now() {
    let mut world = World::founded(&[1, 2, 3]);
    let mut until_ten = window(identity_key(1).public());
    until_ten.not_after = Some(at(10, 0));
    world.set_windows(vec![until_ten]);
    assert!(world.plan(at(9, DAY - 1)).recertify.is_empty());
    assert_eq!(world.plan(at(10, 0)).recertify, [e(1)]);
}

/// Without a list of voters the plan says what is missing and is not empty.
#[test]
fn s9f_10_without_voters_the_plan_says_so() {
    let mut world = World::founded(&[1, 2, 3]);
    world
        .reg
        .commit(&[Change::PutVoters(VoterSet::empty())])
        .unwrap();
    let plan = world.plan(at(1, 0));
    assert_eq!(plan.stage, None);
    assert_eq!(plan.needs, [OperatorNeed::Voters]);

    let empty = World::new(&[1, 2, 3]);
    let plan = empty.plan(at(0, 0));
    assert_eq!(plan.force, Some(ForceWhy::NoActiveKey));
    assert_eq!(plan.needs, [OperatorNeed::FirstIdentity]);
    assert_eq!(plan.stage, None);
}
