//! S9F-04, S9F-05, S9F-08, S9F-11: a key is tried before it signs, a key that does not work changes nothing
//! for the old one, and what has ended is wiped and stays ended (planning/architecture.md section 1.4 rule
//! 9, section 2.19 "Deleted once used").

use azlin_creds::{sign_probe, ProbedKey, SeedSigner};
use azlin_regbase::DayStart;

use super::support::*;
use crate::keys::{KeyCmd, KeyOutcome, KeyRefusal, CREDENTIAL_TAIL, STAGE_RETRY};
use crate::rows::{KeyFailure, KeyKind, KeyState, RevocationSubject, RevokeReason};
use crate::store::RegistryRead;
use crate::testkit::{signing_key, SeededRng};

fn no(refusal: KeyRefusal) -> KeyOutcome {
    KeyOutcome::Refused(refusal)
}

/// S9F-04: a key that nobody tried does not become active, and nobody can say "it works" without the key.
#[test]
fn s9f_04_activation_needs_the_probe() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(30, 0);
    let cmd = world.new_key(now);
    assert_eq!(world.apply(&cmd, now), KeyOutcome::Done);
    let activate = KeyCmd::Activate { epoch: e(2) };
    assert_eq!(world.apply(&activate, now), no(KeyRefusal::NotProbed));
    assert_eq!(world.active(), Some(e(1)));

    // A probe of another key, and the waiting key's own probe for another number.
    for (key, number) in [(signing_key(77), 2), (signing_key(78), 3)] {
        let signer = SeedSigner::new(key);
        let proof = sign_probe(
            &signer,
            ProbedKey::Credential,
            GROUP,
            e(number),
            &mut world.ent,
        )
        .unwrap();
        let claim = KeyCmd::ProbeOk { epoch: e(2), proof };
        assert_eq!(world.apply(&claim, now), no(KeyRefusal::BadProbe));
    }
    assert_eq!(world.state(2), KeyState::Staged);

    let tried = world.tried(now);
    assert!(matches!(tried, KeyCmd::ProbeOk { .. }), "{tried:?}");
    assert_eq!(world.apply(&tried, now), KeyOutcome::Done);
    assert_eq!(world.apply(&tried, now), KeyOutcome::Stale, "a repeat");
    assert_eq!(world.active(), Some(e(1)), "a probe activates nothing");
    assert_eq!(world.apply(&activate, now), KeyOutcome::Done);
    assert_eq!(world.active(), Some(e(2)));
    assert_eq!(world.state(1), KeyState::Previous);
    assert_eq!(world.apply(&activate, now), KeyOutcome::Stale, "a repeat");
}

/// S9F-04, the rules under any order of commands: 500 commands, most of them wrong for the moment. After
/// each one [`World::applied`] checks that no two keys of a kind are active, that no two are the one before,
/// and that exactly the keys in use have sealed copies. Nor does a key that ended ever come back.
#[test]
fn s9f_04_no_order_of_commands_breaks_the_rules() {
    let mut rng = SeededRng::new(0x9f04_0001);
    let mut world = World::founded(&[1, 2, 3]);
    let mut hour = 0u64;
    let mut over: Vec<u32> = Vec::new();
    let mut done = 0u32;
    for _ in 0..500 {
        hour += rng.below(30);
        let now = at(0, hour * 3_600);
        let latest = world.pins.pin(KeyKind::Credential).given_out().get();
        let epoch = e((latest + 1).saturating_sub(rng.below(4) as u32));
        let cmd = match rng.below(9) {
            0 | 1 => match world.plan(now).stage {
                Some(_) => world.new_key(now),
                None => KeyCmd::Activate { epoch },
            },
            2 | 3 => {
                let holder = world.holder();
                let pinned = world.pinned();
                let tried = crate::keys::try_waiting_key(
                    &world.reg,
                    &holder,
                    GROUP,
                    &pinned,
                    now,
                    &mut world.ent,
                );
                tried.unwrap_or(KeyCmd::Retire { epoch })
            }
            4 | 5 => KeyCmd::Activate { epoch },
            6 => KeyCmd::ProbeFailed {
                epoch,
                why: KeyFailure::ProbeTimedOut,
            },
            7 => KeyCmd::Retire { epoch },
            _ => KeyCmd::Revoke {
                kind: KeyKind::Credential,
                epoch,
                reason: RevokeReason::Compromised,
            },
        };
        if world.apply(&cmd, now) == KeyOutcome::Done {
            done += 1;
        }
        let rows = world.reg.key_epochs(GROUP).unwrap();
        for row in rows.iter().filter(|row| row.kind == KeyKind::Credential) {
            let number = row.epoch.get();
            let ended = matches!(row.state, KeyState::Retired | KeyState::Revoked);
            assert!(ended || !over.contains(&number), "{number} came back");
            if ended && !over.contains(&number) {
                over.push(number);
            }
        }
    }
    assert!(done > 40, "only {done} commands did something");
    assert!(over.len() > 5, "only {} keys ended", over.len());
}

/// S9F-05: a key whose sealed copy does not open is noted as failed, the old key goes on, and the next try
/// is a new key with a new number.
#[test]
fn s9f_05_a_failed_probe_keeps_the_old_key() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(23, 0);
    let mut cmd = world.new_key(now);
    // The leader's copy holds another key: the ticket of voter 1's copy of the first key.
    if let KeyCmd::StageCredential { sealed, .. } = &mut cmd {
        sealed[0].1 = world.row(KeyKind::Credential, 1).sealed[0].1.clone();
    }
    assert_eq!(world.apply(&cmd, now), KeyOutcome::Done);
    let tried = world.tried(now);
    assert_eq!(
        tried,
        KeyCmd::ProbeFailed {
            epoch: e(2),
            why: KeyFailure::SealOpenFailed
        }
    );
    assert_eq!(world.apply(&tried, now), KeyOutcome::Done);
    assert_eq!(world.apply(&tried, now), KeyOutcome::Stale, "a repeat");
    assert_eq!(world.active(), Some(e(1)), "the old key signs");
    assert_eq!(
        world.row(KeyKind::Credential, 2).failure,
        Some(KeyFailure::SealOpenFailed)
    );
    assert_eq!(
        world.apply(&KeyCmd::Activate { epoch: e(2) }, at(30, 0)),
        no(KeyRefusal::ProbeFailed)
    );
    // A failed key cannot be talked good afterwards.
    let signer = SeedSigner::new(signing_key(77));
    let proof = sign_probe(&signer, ProbedKey::Credential, GROUP, e(2), &mut world.ent).unwrap();
    assert_eq!(
        world.apply(&KeyCmd::ProbeOk { epoch: e(2), proof }, now),
        no(KeyRefusal::ProbeFailed)
    );

    // Not at once: a fault that stays must not fill the log. Then with the next number.
    let wait = STAGE_RETRY.as_secs();
    assert_eq!(world.plan(at(23, wait - 1)).stage, None);
    let next = world.new_key(at(23, wait));
    assert_eq!(cert_of(&next).epoch, e(3));
    assert_eq!(world.apply(&next, at(23, wait)), KeyOutcome::Done);
    let failed = world.row(KeyKind::Credential, 2);
    assert_eq!(failed.state, KeyState::Retired);
    assert!(
        failed.sealed.is_empty(),
        "the copies of the failed key are wiped"
    );
    assert_eq!(
        failed.failure,
        Some(KeyFailure::SealOpenFailed),
        "the row still says why"
    );
    world.lead(at(23, wait));
    assert_eq!(world.state(3), KeyState::Probed);
}

/// A key that was tried well and then fails a second look waits as failed again.
#[test]
fn s9f_05_a_key_can_fail_after_it_was_tried() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    assert_eq!(world.state(2), KeyState::Probed);
    let failed = KeyCmd::ProbeFailed {
        epoch: e(2),
        why: KeyFailure::VerifyFailed,
    };
    assert_eq!(world.apply(&failed, at(24, 0)), KeyOutcome::Done);
    assert_eq!(world.plan(at(30, 0)).activate, None);
    assert_eq!(
        world.apply(&KeyCmd::Activate { epoch: e(2) }, at(30, 0)),
        no(KeyRefusal::ProbeFailed)
    );
    // The key that signs cannot be failed by such a command.
    let active = KeyCmd::ProbeFailed {
        epoch: e(1),
        why: KeyFailure::Other,
    };
    assert_eq!(
        world.apply(&active, at(24, 0)),
        no(KeyRefusal::NotInThatState)
    );
}

/// S9F-08: a key loses its sealed copies the moment it stops signing, not half a day later when its last
/// credential ends. Retired is the end: nothing brings the key back and nobody gets a copy of it.
#[test]
fn s9f_08_retire_wipes_the_blobs() {
    let mut world = World::founded(&[1, 2, 3]);
    let secret_copies = world.row(KeyKind::Credential, 1).sealed;
    assert_eq!(secret_copies.len(), 3);
    world.lead(at(23, 0));
    world.lead(at(30, 0));
    let previous = world.row(KeyKind::Credential, 1);
    assert_eq!(previous.state, KeyState::Previous);
    assert!(
        previous.sealed.is_empty(),
        "the copies are gone at the change"
    );

    let end = at(30, CREDENTIAL_TAIL.as_secs());
    let retire = KeyCmd::Retire { epoch: e(1) };
    let early = at(30, CREDENTIAL_TAIL.as_secs() - 1);
    assert_eq!(world.apply(&retire, early), no(KeyRefusal::StillValid));
    assert!(world.sweep(early).retired.is_empty());
    assert_eq!(
        world.sweep(end).retired,
        [(KeyKind::Credential, e(1))],
        "its last credential has ended"
    );
    assert!(world.sweep(end).retired.is_empty(), "a second pass");
    assert_eq!(world.state(1), KeyState::Retired);
    assert_eq!(world.apply(&retire, end), KeyOutcome::Stale);

    let reseal = KeyCmd::Reseal {
        kind: KeyKind::Credential,
        epoch: e(1),
        voter: v(1),
        blob: secret_copies[0].1.clone(),
    };
    for cmd in [
        KeyCmd::Activate { epoch: e(1) },
        KeyCmd::ProbeFailed {
            epoch: e(1),
            why: KeyFailure::Other,
        },
        reseal,
    ] {
        assert_eq!(world.apply(&cmd, end), no(KeyRefusal::NotInThatState));
    }
    // The key that signs cannot be retired.
    let active = KeyCmd::Retire { epoch: e(2) };
    assert_eq!(world.apply(&active, end), no(KeyRefusal::NotInThatState));
}

/// A key that was made and never used is over when its certificate is.
#[test]
fn s9f_08_a_waiting_key_ends_with_its_certificate() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    let end = world.row(KeyKind::Credential, 2).not_after;
    assert_eq!(end, at(60, CREDENTIAL_TAIL.as_secs()));
    let before = at(60, CREDENTIAL_TAIL.as_secs() - 1);
    assert!(world.sweep(before).retired.is_empty());
    assert_eq!(world.sweep(end).retired, [(KeyKind::Credential, e(2))]);
    assert_eq!(
        world.state(1),
        KeyState::Active,
        "the clock ends no active key"
    );
}

/// S9F-11: a revoked key signs nothing from there on, the revocation row tells the nodes, and a new key is
/// made at once.
#[test]
fn s9f_11_revoke() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    assert_eq!(world.state(2), KeyState::Probed);
    let now = at(25, 3_600);
    let revoke = |epoch: u32| KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: e(epoch),
        reason: RevokeReason::Compromised,
    };
    assert_eq!(world.apply(&revoke(9), now), no(KeyRefusal::NoSuchEpoch));
    let subject = RevocationSubject::KeyEpoch(GROUP, e(1));
    assert_eq!(world.reg.revocation(&subject).unwrap(), None);

    assert_eq!(world.apply(&revoke(1), now), KeyOutcome::Done);
    assert_eq!(world.state(1), KeyState::Revoked);
    assert_eq!(world.active(), None);
    let row = world.reg.revocation(&subject).unwrap().unwrap();
    assert_eq!(row.at, DayStart::of(now));
    assert_eq!(row.reason, RevokeReason::Compromised);
    assert_eq!(
        row.prune_after,
        Some(DayStart::of(at(31, 0))),
        "its certificate ends on day 30, half a day in"
    );
    // The waiting key lay in the same memory: it goes too.
    assert_eq!(world.state(2), KeyState::Retired);
    assert_eq!(world.apply(&revoke(1), now), KeyOutcome::Stale, "twice");

    let plan = world.plan(now);
    assert_eq!(plan.force, Some(crate::keys::ForceWhy::Revoked));
    assert_eq!(plan.stage.map(|stage| stage.epoch), Some(e(3)));
    world.lead(now);
    assert_eq!(world.active(), Some(e(3)), "within the same second");
}

/// The key before the active one can be revoked as well: its credentials are out for some hours.
#[test]
fn s9f_11_the_key_before_can_be_revoked_and_the_active_one_goes_on() {
    let mut world = World::founded(&[1, 2, 3]);
    world.lead(at(23, 0));
    world.lead(at(30, 0));
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: e(1),
        reason: RevokeReason::Operator,
    };
    assert_eq!(world.apply(&revoke, at(30, 60)), KeyOutcome::Done);
    assert_eq!(world.state(1), KeyState::Revoked);
    assert_eq!(world.active(), Some(e(2)));
    assert_eq!(world.plan(at(30, 60)).force, None);
}

/// A revoked identity key certifies nothing any more, although the map still names it. It has no revocation
/// row: a row "key 1 is revoked" would hit credential key 1.
#[test]
fn s9f_11_a_revoked_identity_key_certifies_nothing() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(3, 0);
    let ready = stage_with(
        &mut world,
        1,
        signing_key(10),
        2,
        now,
        at(40, 0),
        &[1, 2, 3],
    );
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Identity,
        epoch: e(1),
        reason: RevokeReason::Compromised,
    };
    assert_eq!(world.apply(&revoke, now), KeyOutcome::Done);
    let subject = RevocationSubject::KeyEpoch(GROUP, e(1));
    assert_eq!(world.reg.revocation(&subject).unwrap(), None);
    assert_eq!(world.apply(&ready, now), no(KeyRefusal::BadCertificate));
    let plan = world.plan(now);
    assert_eq!(plan.needs, [crate::keys::OperatorNeed::IdentityRevoked]);
    assert_eq!(plan.recertify, [e(1)]);
    assert_eq!(plan.stage, None);

    // The map names a new identity key: the group goes on with it.
    world.name_identities(&[2]);
    assert_eq!(world.install(2, 2, now), KeyOutcome::Done);
    world.lead(now);
    assert_eq!(world.active(), Some(e(2)));
}
