//! The tick's work lists (`devices_hold_due`, `devices_unapproved_before`, `accounts_step_due`,
//! `families_idle_before`, `revocations_prunable`): each follows its row's own column at the
//! boundary, answers oldest due
//! first with ties by id, and is bounded by its limit (S9A-07's "bounded" half for the lists that
//! have no cursor). The predicates are shared by `MemRegistry` and `Overlay`, so the differential
//! test of S9A-05 cannot see a wrong boundary: these checks name it.

use azlin_keys::UnixTime;
use azlin_regbase::{AccountId, DayStart, DeviceId, FamilyId, LeaderTime};

use crate::family::first;
use crate::rows::{DeviceState, RevocationRow, RevocationSubject, RevokeReason};
use crate::store::{Overlay, RegistryRead};
use crate::testkit::Fixture;
use crate::{Change, PageLimit};

fn day(n: u64) -> DayStart {
    DayStart::of(UnixTime::from_secs(1_800_000_000 + n * 86_400))
}

fn at(secs: u64) -> LeaderTime {
    UnixTime::from_secs(secs)
}

/// A device is hold-due when it is `Pending` and `hold_until <= now`: at the second itself, not one
/// second before; an active device, a pending one without a hold and a revoked one never are.
#[test]
fn s9a_07_devices_hold_due_follows_hold_until() {
    let mut f = Fixture::personal();
    let (account, owner) = (f.account, f.owner);
    let early = f.pending_device(account, owner, at(1_000));
    let late = f.pending_device(account, owner, at(2_000));
    let same_second = f.pending_device(account, owner, at(1_000));
    let unapproved = f.add_device(account, owner, DeviceState::Pending);
    let active = f.add_device(account, owner, DeviceState::Active);
    let revoked = f.add_device(account, owner, DeviceState::Revoked);
    let mut with_hold = f.reg.device(&active).unwrap().unwrap();
    with_hold.hold_until = Some(at(500));
    f.reg.seed(&[Change::PutDevice(with_hold)]);
    let mut revoked_row = f.reg.device(&revoked).unwrap().unwrap();
    revoked_row.hold_until = Some(at(500));
    f.reg.seed(&[Change::PutDevice(revoked_row)]);
    let many = PageLimit::MAX;
    assert!(
        f.reg.devices_hold_due(at(999), many).unwrap().is_empty(),
        "one second before"
    );
    let due = f.reg.devices_hold_due(at(1_000), many).unwrap();
    let mut expected = vec![early, same_second];
    expected.sort();
    assert_eq!(due, expected, "at the second itself; ties by device id");
    assert_eq!(f.reg.devices_hold_due(at(2_000), many).unwrap().len(), 3);
    let all = f.reg.devices_hold_due(at(u64::MAX), many).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all.last(), Some(&late), "oldest hold first");
    assert!(!all.contains(&unapproved) && !all.contains(&active) && !all.contains(&revoked));
    // bounded by the limit, and the same prefix
    let one = f
        .reg
        .devices_hold_due(at(u64::MAX), PageLimit::ONE)
        .unwrap();
    assert_eq!(one, all[..1].to_vec());
}

/// An account is step-due when its `step_due` day has started: `step_due <= now`.
#[test]
fn s9a_07_accounts_step_due_follows_step_due() {
    let mut f = Fixture::new();
    let mut changes = Vec::new();
    let mut ids = Vec::new();
    for (n, step) in [Some(day(3)), Some(day(1)), None, Some(day(1)), Some(day(9))]
        .into_iter()
        .enumerate()
    {
        let id = AccountId::from_bytes([n as u8 + 1; 16]);
        let mut row = f.account_row(id, crate::base::AccountKind::Personal);
        row.step_due = step;
        changes.push(Change::PutAccount(row));
        ids.push(id);
    }
    f.reg.seed(&changes);
    let many = PageLimit::MAX;
    assert!(f
        .reg
        .accounts_step_due(
            day(1)
                .start()
                .checked_sub(azlin_keys::Span::secs(1))
                .unwrap(),
            many
        )
        .unwrap()
        .is_empty());
    // at the start of day 1: the two accounts due on day 1, ties by id
    assert_eq!(
        f.reg.accounts_step_due(day(1).start(), many).unwrap(),
        vec![ids[1], ids[3]]
    );
    // mid-day 3: day 1 first (oldest due), then day 3
    let mid = at(day(3).start().as_secs() + 100);
    assert_eq!(
        f.reg.accounts_step_due(mid, many).unwrap(),
        vec![ids[1], ids[3], ids[0]]
    );
    // an account with no step due is never listed
    assert!(!f
        .reg
        .accounts_step_due(at(u64::MAX), many)
        .unwrap()
        .contains(&ids[2]));
    assert_eq!(
        f.reg
            .accounts_step_due(at(u64::MAX), PageLimit::new(2).unwrap())
            .unwrap(),
        vec![ids[1], ids[3]]
    );
}

/// A family is idle before a day when it is not revoked and `last_used < day`: a family last used ON
/// the day is not idle; a revoked family never is. Least recently used first, ties by id.
#[test]
fn s9a_07_families_idle_before_follows_last_used() {
    let mut f = Fixture::personal();
    let (account, owner, device) = (f.account, f.owner, f.device);
    let mk = |f: &mut Fixture, last_used: u64, revoked: bool| -> FamilyId {
        let id = FamilyId::from_bytes(f.rng.bytes::<16>());
        let token = crate::testkit::TestToken::new(&mut f.rng).hash;
        let mut row = first(account, owner, device, id, token, day(0));
        row.last_used = day(last_used);
        if revoked {
            row.revoked_at = Some(day(last_used));
        }
        f.reg.seed(&[Change::PutFamily(row)]);
        id
    };
    let old_a = mk(&mut f, 2, false);
    let old_b = mk(&mut f, 2, false);
    let older = mk(&mut f, 1, false);
    let on_the_day = mk(&mut f, 5, false);
    let _revoked_old = mk(&mut f, 0, true);
    let many = PageLimit::MAX;
    // the personal fixture's own family was last used on day 0 (the fixture's today is day 0)
    let idle = f.reg.families_idle_before(day(5), many).unwrap();
    assert!(
        idle.contains(&f.family),
        "the fixture's family, last used on day 0"
    );
    assert!(
        !idle.contains(&on_the_day),
        "last used ON the day is not idle"
    );
    assert!(
        !idle.contains(&_revoked_old),
        "a revoked family is never idle"
    );
    let mut ties = [old_a, old_b];
    ties.sort();
    let pos = |id: &FamilyId| idle.iter().position(|x| x == id).unwrap();
    assert!(
        pos(&f.family) < pos(&older)
            && pos(&older) < pos(&ties[0])
            && pos(&ties[0]) < pos(&ties[1])
    );
    assert!(
        f.reg.families_idle_before(day(0), many).unwrap().is_empty(),
        "nothing was used before day 0"
    );
    assert_eq!(
        f.reg.families_idle_before(day(6), many).unwrap().len(),
        idle.len() + 1
    );
    assert_eq!(
        f.reg
            .families_idle_before(day(5), PageLimit::new(2).unwrap())
            .unwrap(),
        idle[..2].to_vec()
    );
}

/// A revocation is prunable on a day when `prune_after <= day`: on that day itself, not the day
/// before; rows with no `prune_after` are never listed.
#[test]
fn s9a_07_revocations_prunable_follows_prune_after() {
    let mut f = Fixture::new();
    let nonce = |n: u8| {
        RevocationSubject::CredentialNonce(crate::base::CredentialNonce::from_bytes([n; 16]))
    };
    let row = |n: u8, prune_after: Option<DayStart>| RevocationRow {
        subject: nonce(n),
        at: day(0),
        reason: RevokeReason::Operator,
        prune_after,
    };
    f.reg.seed(&[
        Change::PutRevocation(row(1, Some(day(4)))),
        Change::PutRevocation(row(2, Some(day(2)))),
        Change::PutRevocation(row(3, None)),
        Change::PutRevocation(row(4, Some(day(2)))),
    ]);
    let many = PageLimit::MAX;
    assert!(
        f.reg.revocations_prunable(day(1), many).unwrap().is_empty(),
        "the day before"
    );
    assert_eq!(
        f.reg.revocations_prunable(day(2), many).unwrap(),
        vec![nonce(2), nonce(4)],
        "on the day; ties by subject"
    );
    assert_eq!(
        f.reg.revocations_prunable(day(9), many).unwrap(),
        vec![nonce(2), nonce(4), nonce(1)]
    );
    assert_eq!(
        f.reg.revocations_prunable(day(9), PageLimit::ONE).unwrap(),
        vec![nonce(2)]
    );
    // the overlay answers the same boundaries over its own writes
    let mut overlay = Overlay::new(&f.reg);
    overlay.push(&[
        Change::DeleteRevocation(nonce(2)),
        Change::PutRevocation(row(5, Some(day(2)))),
    ]);
    assert_eq!(
        overlay.revocations_prunable(day(2), many).unwrap(),
        vec![nonce(4), nonce(5)]
    );
}

/// A device is an enrollment begin nobody approved when it is `Pending`, has no `hold_until` and was last
/// seen BEFORE the day: a device last seen ON the day is not; a pending device with a hold, an active one
/// and a revoked one never are. Least recently seen first, ties by device id; the overlay answers the same
/// over its own writes (S9c's `sweep_holds` asks for it: drift row X-DELTA-W1S9C-4).
#[test]
fn s9a_07_devices_unapproved_before_follows_last_seen() {
    let mut f = Fixture::personal();
    let (account, owner) = (f.account, f.owner);
    let seen = |f: &mut Fixture, state: DeviceState, last_seen: u64| -> DeviceId {
        let id = f.add_device(account, owner, state);
        let mut row = f.reg.device(&id).unwrap().unwrap();
        row.last_seen = day(last_seen);
        f.reg.seed(&[Change::PutDevice(row)]);
        id
    };
    let old_a = seen(&mut f, DeviceState::Pending, 2);
    let old_b = seen(&mut f, DeviceState::Pending, 2);
    let older = seen(&mut f, DeviceState::Pending, 1);
    let on_the_day = seen(&mut f, DeviceState::Pending, 5);
    let active = seen(&mut f, DeviceState::Active, 0);
    let revoked = seen(&mut f, DeviceState::Revoked, 0);
    let held = f.pending_device(account, owner, at(1_000));
    let mut held_row = f.reg.device(&held).unwrap().unwrap();
    held_row.last_seen = day(0);
    f.reg.seed(&[Change::PutDevice(held_row)]);
    let many = PageLimit::MAX;
    let mut ties = [old_a, old_b];
    ties.sort();

    let stale = f.reg.devices_unapproved_before(day(5), many).unwrap();
    assert_eq!(
        stale,
        vec![older, ties[0], ties[1]],
        "least recently seen first, ties by id"
    );
    for never in [on_the_day, active, revoked, held] {
        assert!(
            !stale.contains(&never),
            "{never:?} is no begin nobody approved"
        );
    }
    assert!(
        f.reg
            .devices_unapproved_before(day(1), many)
            .unwrap()
            .is_empty(),
        "last seen ON the day is not before it"
    );
    assert_eq!(
        f.reg.devices_unapproved_before(day(2), many).unwrap(),
        vec![older]
    );
    assert_eq!(
        f.reg.devices_unapproved_before(day(6), many).unwrap(),
        vec![older, ties[0], ties[1], on_the_day]
    );
    assert_eq!(
        f.reg
            .devices_unapproved_before(day(5), PageLimit::new(2).unwrap())
            .unwrap(),
        vec![older, ties[0]],
        "bounded by the limit, the same prefix"
    );

    // the overlay answers the same over its own writes: a begin revoked there is gone, one put there is in
    let mut revoked_older = f.reg.device(&older).unwrap().unwrap();
    revoked_older.state = DeviceState::Revoked;
    let added = DeviceId::from_bytes([0xad; 16]);
    let mut added_row = f.device_row(account, owner, added, DeviceState::Pending);
    added_row.last_seen = day(3);
    let mut overlay = Overlay::new(&f.reg);
    overlay.push(&[
        Change::PutDevice(revoked_older),
        Change::PutDevice(added_row),
    ]);
    assert_eq!(
        overlay.devices_unapproved_before(day(5), many).unwrap(),
        vec![ties[0], ties[1], added]
    );
    assert_eq!(
        overlay
            .devices_unapproved_before(day(5), PageLimit::ONE)
            .unwrap(),
        vec![ties[0]]
    );
}
