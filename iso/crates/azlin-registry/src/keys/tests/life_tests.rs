//! S9F-04, S9F-05, S9F-08, S9F-11: a key is tried before it signs, a key that does not work changes nothing
//! for the old one, and what has ended is wiped and stays ended (planning/architecture.md section 1.4 rule
//! 9, section 2.19 "Deleted once used").

use azlin_creds::{sign_probe, ProbedKey, SeedSigner};
use azlin_regbase::{AnchorSet, DayStart, LeaderTime, LogIndex, MetaGroupId, SignedBytes};

use super::support::*;
use crate::account::{
    apply_key_revocation, AccountRefusal, AccountWrite, KeyRevocationCmd, KeyRevocationFacts,
    KeyRevocationOutcome, KeyRevocationVerifier, OperatorError, RevokedKind,
};
use crate::apply::ApplyCtx;
use crate::digest::registry_digest;
use crate::keys::{KeyCmd, KeyOutcome, KeyRefusal, CREDENTIAL_TAIL, STAGE_RETRY};
use crate::rows::{KeyFailure, KeyKind, KeyState, RevocationSubject, RevokeReason};
use crate::store::{Change, RegistryRead, RegistryStore};
use crate::testkit::{end_group_key, filler_signer, signing_key, SeededRng};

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
        let what = rng.below(9);
        let cmd = match what {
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
            _ => KeyCmd::Retire { epoch },
        };
        let did_something = if what == 8 {
            let revoked = world.revoke(KeyKind::Credential, epoch.get(), now);
            revoked == Ok(AccountWrite::Updated)
        } else {
            world.apply(&cmd, now) == KeyOutcome::Done
        };
        if did_something {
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
    let credential = KeyKind::Credential;
    assert_eq!(
        world.revoke(credential, 9, now),
        Err(AccountRefusal::NoSuchKey)
    );
    let subject = RevocationSubject::KeyEpoch(GROUP, e(1));
    assert_eq!(world.reg.revocation(&subject).unwrap(), None);

    assert_eq!(world.revoke(credential, 1, now), Ok(AccountWrite::Updated));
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
    let twice = world.revoke(credential, 1, now);
    assert_eq!(twice, Ok(AccountWrite::Unchanged));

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
    let revoked = world.revoke(KeyKind::Credential, 1, at(30, 60));
    assert_eq!(revoked, Ok(AccountWrite::Updated));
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
    let revoked = world.revoke(KeyKind::Identity, 1, now);
    assert_eq!(revoked, Ok(AccountWrite::Updated));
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

/// What the check of the operator's signature says.
struct Says(Result<KeyRevocationFacts, OperatorError>);

impl KeyRevocationVerifier for Says {
    fn verify(
        &self,
        _signed: &SignedBytes,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<KeyRevocationFacts, OperatorError> {
        self.0
    }
}

/// What the order does to the group of `world` when the check says this.
fn said(world: &mut World, says: Says, now: LeaderTime) -> KeyRevocationOutcome {
    let ctx = world.ctx(now);
    let cmd = KeyRevocationCmd {
        signed: SignedBytes::new(b"a row of the operator".to_vec()).unwrap(),
    };
    let applied = apply_key_revocation(&world.reg, &says, &ctx, &cmd).unwrap();
    world.reg.commit(&applied.changes).unwrap();
    applied.reply
}

/// One of three servers is in the hands of somebody else, and it leads. It sends a row that the operator has not
/// signed. The two others refuse it, and the key signs on. If such an order ended a key, this one server could
/// end one after the other, and nobody could sign in any more.
#[test]
fn a_word_that_the_operator_has_not_signed_ends_no_key() {
    let mut world = World::founded(&[1, 2, 3]);
    let before = registry_digest(&world.reg).unwrap();
    let forged = said(&mut world, Says(Err(OperatorError::BadSignature)), at(3, 0));
    assert_eq!(
        forged,
        KeyRevocationOutcome::Refused(AccountRefusal::BadOperatorRow)
    );
    assert_eq!(registry_digest(&world.reg).unwrap(), before);
    world.open(1).expect("the key is there and signs");
}

/// The word says what kind of key it is about. The payments key and the keys of the group are looked up in
/// other places, and a word about one kind does not look in the place of the other.
#[test]
fn a_word_about_one_kind_of_key_ends_none_of_the_other() {
    let mut world = World::founded(&[1, 2, 3]);
    let payments = filler_signer(0x61);
    let mut anchors = world.reg.anchors().unwrap();
    anchors.payments = vec![window(&payments)];
    world.reg.commit(&[Change::PutAnchors(anchors)]).unwrap();
    let before = registry_digest(&world.reg).unwrap();
    let credential = world.key_id(KeyKind::Credential, 1);
    let identity = world.key_id(KeyKind::Identity, 1);
    for (of, key) in [
        (RevokedKind::Group, payments.id()),
        (RevokedKind::Payments, credential),
        (RevokedKind::Payments, identity),
    ] {
        let facts = KeyRevocationFacts {
            of,
            key,
            from: at(2, 0),
            signed_at: DayStart::of(at(3, 0)),
        };
        assert_eq!(
            said(&mut world, Says(Ok(facts)), at(3, 0)),
            KeyRevocationOutcome::Refused(AccountRefusal::NoSuchKey),
            "{of:?}"
        );
        assert_eq!(registry_digest(&world.reg).unwrap(), before, "{of:?}");
    }
}

/// A key of the group ends in the moment in which its word arrives. A date in it that lies before or after this
/// moment changes nothing about that: what a thief has signed cannot be told from what the group has signed.
#[test]
fn a_key_of_the_group_ends_at_once_whatever_date_stands_in_the_word() {
    for from in [at(0, 0), at(3, 0), at(300, 0)] {
        let mut world = World::founded(&[1, 2, 3]);
        let facts = KeyRevocationFacts {
            of: RevokedKind::Group,
            key: world.key_id(KeyKind::Credential, 1),
            from,
            signed_at: DayStart::of(at(3, 0)),
        };
        said(&mut world, Says(Ok(facts)), at(3, 0));
        assert_eq!(world.state(1), KeyState::Revoked);
        assert!(world.row(KeyKind::Credential, 1).sealed.is_empty());
        assert!(world.open(1).is_err(), "{from:?}");
    }
}

/// Two metadata groups have keys of their own. The word about a key of the first one finds nothing in the second.
#[test]
fn a_word_ends_a_key_in_its_own_group_only() {
    let world = World::founded(&[1, 2, 3]);
    let key = world.key_id(KeyKind::Credential, 1);
    let ctx = ApplyCtx::new(MetaGroupId::new(1), LogIndex::new(99), at(3, 0));
    let applied = end_group_key(&world.reg, &ctx, key).unwrap();
    assert_eq!(
        applied.reply,
        KeyRevocationOutcome::Refused(AccountRefusal::NoSuchKey)
    );
    assert!(applied.changes.is_empty());
}
