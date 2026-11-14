//! S9B-19 `the_tick_sweeps_idle_families` and the sweep's part of S9B-08 (`the_join_deadline`): the
//! tick's bounded pass that revokes the families that lapsed.

use azlin_regbase::{AccountId, DayStart, FamilyId, Generation};

use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::family;
use crate::rows::{AccountState, DeviceState, FamilyRow, RevokeReason};
use crate::session::{sweep_families, SweepReport, SWEEP_WINDOW};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::testkit::{CountingRead, FaultyRead, Fixture};

use super::support::{at, commit, day, edit_account, edit_family, family_row, second_account};

/// The sweep's day: today is the fixture's day.
fn sweep_now() -> u64 {
    at(0, 3_600)
}

fn ctx(fx: &Fixture) -> ApplyCtx {
    fx.ctx(9, sweep_now())
}

fn sweep(fx: &Fixture, limit: usize) -> Applied<SweepReport> {
    sweep_families(&fx.reg, &ctx(fx), PageLimit::new(limit).unwrap()).unwrap()
}

/// A device of the primary account's owner with a family held once, last used on `last_used`.
fn add_idle(fx: &mut Fixture, last_used: DayStart) -> FamilyId {
    let (account, owner) = (fx.account, fx.owner);
    let device = fx.add_device(account, owner, DeviceState::Active);
    let (family, _token) = fx.add_family(device).unwrap();
    edit_family(fx, family, |row| {
        row.generation = Generation::new(1);
        row.created_at = last_used;
        row.rotated_at = last_used;
        row.last_used = last_used;
    });
    family
}

/// A family nobody ever held, made on `made`.
fn add_never_held(fx: &mut Fixture, made: DayStart) -> FamilyId {
    let (account, owner) = (fx.account, fx.owner);
    let device = fx.add_device(account, owner, DeviceState::Active);
    let (family, _token) = fx.add_family(device).unwrap();
    edit_family(fx, family, |row| {
        row.created_at = made;
        row.rotated_at = made;
        row.last_used = made;
    });
    family
}

/// The families a pass revoked, in the order of its changes.
fn revoked_by(applied: &Applied<SweepReport>) -> Vec<FamilyId> {
    applied
        .changes
        .iter()
        .map(|change| match change {
            Change::PutFamily(row) => row.family,
            other => panic!("a sweep writes only families: {other:?}"),
        })
        .collect()
}

/// The primary account with ten idle families (pairs share a day, so the tie is broken by id), a
/// second, PAID account with two idle families that are older than all of them, and one family
/// already revoked: the ids the first account's families are expected to go in.
fn ten_idle_and_a_paid_account() -> (Fixture, Vec<FamilyId>, Vec<FamilyId>) {
    let mut fx = Fixture::personal();
    let mut mine: Vec<(DayStart, FamilyId)> = Vec::new();
    for i in 0..10i64 {
        let last_used = day(-300 + i / 2);
        let family = add_idle(&mut fx, last_used);
        mine.push((last_used, family));
    }
    // one more, already revoked: it is no candidate
    let revoked = add_idle(&mut fx, day(-350));
    edit_family(&mut fx, revoked, |row| {
        *row = family::revoke(row, day(-100), RevokeReason::Lockdown);
    });
    // the paid account, whose families come FIRST in the list (older) and are skipped
    let (paid_account, _device, paid_family, _token) = second_account(&mut fx);
    let mut row = fx.reg.account(&paid_account).unwrap().unwrap();
    row.period_until = Some(day(10));
    fx.reg.seed(&[Change::PutAccount(row)]);
    edit_family(&mut fx, paid_family, |row| {
        row.generation = Generation::new(1);
        row.created_at = day(-400);
        row.rotated_at = day(-400);
        row.last_used = day(-400);
    });
    let mut paid = vec![paid_family];
    let (paid_account2, _, paid_family2, _) = second_account(&mut fx);
    let mut row = fx.reg.account(&paid_account2).unwrap().unwrap();
    row.period_until = Some(day(10));
    fx.reg.seed(&[Change::PutAccount(row)]);
    edit_family(&mut fx, paid_family2, |row| {
        row.generation = Generation::new(1);
        row.created_at = day(-399);
        row.rotated_at = day(-399);
        row.last_used = day(-399);
    });
    paid.push(paid_family2);
    mine.sort();
    (
        fx,
        mine.into_iter().map(|(_, family)| family).collect(),
        paid,
    )
}

/// S9B-19 `the_tick_sweeps_idle_families`: with a limit of 3 over ten idle families, a pass revokes the
/// three OLDEST-DUE by (last_used, family id) with reason `Idle`; families of paid accounts and
/// families already revoked are skipped and do not count against the limit; four passes finish the
/// list and a fifth finds nothing; no log line and no event is written (a lapsed family has no live
/// credential).
#[test]
fn s9b_19_the_tick_sweeps_idle_families() {
    let (mut fx, order, paid) = ten_idle_and_a_paid_account();
    let today = day(0);
    for (pass, expected) in order.chunks(3).enumerate() {
        let applied = sweep(&fx, 3);
        assert_eq!(
            revoked_by(&applied),
            expected,
            "pass {pass}: the oldest due first"
        );
        for change in &applied.changes {
            let Change::PutFamily(row) = change else {
                panic!("{change:?}")
            };
            assert_eq!(row.revoked_at, Some(today));
            assert_eq!(row.reason, Some(RevokeReason::Idle));
        }
        assert!(applied.events.is_empty() && applied.effects.is_empty());
        let report = applied.reply;
        assert_eq!(report.idle, expected.len());
        assert_eq!(report.never_opened, 0);
        assert_eq!(report.revoked(), expected.len());
        assert_eq!(
            report.more,
            expected.len() == 3 && pass < 3,
            "pass {pass}: {report:?}"
        );
        commit(&mut fx, &applied);
    }
    // the list is finished
    let last = sweep(&fx, 3);
    assert!(last.changes.is_empty(), "nothing is left to revoke");
    assert_eq!(last.reply.revoked(), 0);
    // the paid account's families were never touched
    for family in paid {
        assert_eq!(
            family_row(&fx, family).revoked_at,
            None,
            "a paid account keeps its families"
        );
    }
    // the primary account's current family is not idle
    assert_eq!(family_row(&fx, fx.family).revoked_at, None);
}

/// The same input gives the same changes (determinism), on two copies, and a pass changes nothing in
/// the registry it reads.
#[test]
fn s9b_19_a_pass_is_deterministic_and_pure() {
    let (fx, _, _) = ten_idle_and_a_paid_account();
    let before = crate::digest::registry_digest(&fx.reg).unwrap();
    let left = sweep_families(&fx.reg.clone(), &ctx(&fx), PageLimit::new(3).unwrap()).unwrap();
    let right = sweep_families(&fx.reg.clone(), &ctx(&fx), PageLimit::new(3).unwrap()).unwrap();
    assert_eq!(left, right);
    assert_eq!(crate::digest::registry_digest(&fx.reg).unwrap(), before);
    // a larger limit takes the same families first, in the same order
    let more = sweep(&fx, 7);
    assert_eq!(&revoked_by(&more)[..3], &revoked_by(&left)[..]);
    assert_eq!(more.reply.revoked(), 7);
}

/// The limit is the number of families REVOKED, not looked at; a limit above the number due revokes
/// them all.
#[test]
fn s9b_19_the_limit_counts_revocations() {
    let (fx, order, _) = ten_idle_and_a_paid_account();
    let all = sweep(&fx, 1_000);
    assert_eq!(revoked_by(&all), order);
    assert!(!all.reply.more);
    let one = sweep(&fx, 1);
    assert_eq!(revoked_by(&one), &order[..1]);
    assert!(one.reply.more);
}

/// The idle rule's boundary through the sweep: 90 days idle is not enough, 91 is, and a family that is
/// not yet old enough to be a candidate is not looked at.
#[test]
fn s9b_19_the_boundary_days() {
    let mut fx = Fixture::personal();
    let kept = [add_idle(&mut fx, day(-89)), add_idle(&mut fx, day(-90))];
    let swept = [add_idle(&mut fx, day(-91)), add_idle(&mut fx, day(-500))];
    let applied = sweep(&fx, 10);
    let mut got = revoked_by(&applied);
    got.sort();
    let mut expected = swept.to_vec();
    expected.sort();
    assert_eq!(got, expected);
    commit(&mut fx, &applied);
    for family in kept {
        assert_eq!(family_row(&fx, family).revoked_at, None);
    }
    // a paid account's grace: 91 days idle with the period ended 14 days ago is kept, 15 days is not
    let mut fx = Fixture::personal();
    let grace_14 = add_idle(&mut fx, day(-91));
    edit_account(&mut fx, |row| row.period_until = Some(day(-14)));
    assert!(sweep(&fx, 10).changes.is_empty());
    assert_eq!(family_row(&fx, grace_14).revoked_at, None);
    edit_account(&mut fx, |row| row.period_until = Some(day(-15)));
    assert_eq!(revoked_by(&sweep(&fx, 10)), vec![grace_14]);
}

/// S9B-08 (the sweep's part): a family nobody ever held is revoked with reason `NeverOpened` once its
/// join deadline passed, on a paid account and on a locked one too; one made 7 days ago is not yet
/// due; a locked account keeps its IDLE families.
#[test]
fn s9b_08_the_sweep_revokes_families_nobody_held() {
    let mut fx = Fixture::personal();
    let due = add_never_held(&mut fx, day(-8));
    let not_yet = add_never_held(&mut fx, day(-7));
    let long_ago = add_never_held(&mut fx, day(-60));
    let applied = sweep(&fx, 10);
    let mut got = revoked_by(&applied);
    got.sort();
    let mut expected = vec![due, long_ago];
    expected.sort();
    assert_eq!(got, expected);
    assert_eq!(applied.reply.never_opened, 2);
    assert_eq!(applied.reply.idle, 0);
    for change in &applied.changes {
        let Change::PutFamily(row) = change else {
            panic!("{change:?}")
        };
        assert_eq!(row.reason, Some(RevokeReason::NeverOpened));
        assert_eq!(row.revoked_at, Some(day(0)));
    }
    commit(&mut fx, &applied);
    assert_eq!(family_row(&fx, not_yet).revoked_at, None);

    // paid: the join deadline holds all the same
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.period_until = Some(day(300)));
    let due = add_never_held(&mut fx, day(-8));
    let swept = sweep(&fx, 10);
    assert_eq!(revoked_by(&swept), vec![due]);
    assert_eq!(swept.reply.never_opened, 1);

    // locked: the never-held family goes, the idle one stays
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.state = AccountState::Locked);
    let due = add_never_held(&mut fx, day(-8));
    let idle = add_idle(&mut fx, day(-400));
    let swept = sweep(&fx, 10);
    assert_eq!(revoked_by(&swept), vec![due]);
    assert_eq!(
        family_row(&fx, idle).revoked_at,
        None,
        "a locked account keeps its idle families"
    );
    // a family refreshed once is not subject to the deadline
    let mut fx = Fixture::personal();
    let held = add_idle(&mut fx, day(-8));
    assert!(sweep(&fx, 10).changes.is_empty());
    assert_eq!(family_row(&fx, held).revoked_at, None);
}

/// The work of a pass is bounded: one list read (at most `SWEEP_WINDOW` ids), one read per family
/// looked at, one per account met; no page of any other table.
#[test]
fn s9b_19_a_pass_is_bounded() {
    let (fx, _, _) = ten_idle_and_a_paid_account();
    let counting = CountingRead::new(&fx.reg);
    let applied = sweep_families(&counting, &ctx(&fx), PageLimit::new(3).unwrap()).unwrap();
    let counts = counting.counts();
    assert_eq!(counts.get("families_idle_before"), Some(&1));
    assert_eq!(counts.get("family").copied(), Some(applied.reply.examined));
    assert!(
        counts.get("account").copied().unwrap_or(0) <= 3,
        "{counts:?}"
    );
    for table_page in [
        "members_page",
        "devices_page",
        "families_page",
        "accounts_page",
        "log_page",
        "revocations_page",
    ] {
        assert_eq!(counts.get(table_page), None, "{table_page}");
    }

    // a table of 1,200 idle families: a pass looks at no more than the window
    let mut fx = Fixture::personal();
    let (account, owner) = (fx.account, fx.owner);
    let device = fx.add_device(account, owner, DeviceState::Active);
    let mut seeded: Vec<Change> = Vec::new();
    for i in 0..1_200u16 {
        let mut id = [0u8; 16];
        id[..2].copy_from_slice(&i.to_be_bytes());
        id[15] = 0x5a;
        let first = family::first(
            account,
            owner,
            device,
            FamilyId::from_bytes(id),
            azlin_regbase::TokenHash::from_bytes([i as u8; 32]),
            day(-300),
        );
        seeded.push(Change::PutFamily(FamilyRow {
            generation: Generation::new(1),
            ..first
        }));
    }
    fx.reg.seed(&seeded);
    let applied = sweep(&fx, 5);
    assert_eq!(applied.reply.revoked(), 5);
    assert!(applied.reply.examined <= SWEEP_WINDOW.get());
    assert!(applied.reply.more);
}

/// A window full of paid accounts' families hides the rest: the pass looks at the window, revokes
/// nothing and says there is more. (The stated limit of a pass: the store lists the least recently
/// used first and has no cursor; DRIFT X-DELTA-W1S9B-14.)
#[test]
fn s9b_19_a_window_of_paid_families_is_reported_not_hidden() {
    let mut fx = Fixture::personal();
    let (account, owner) = (fx.account, fx.owner);
    edit_account(&mut fx, |row| row.period_until = Some(day(500)));
    let device = fx.add_device(account, owner, DeviceState::Active);
    let mut seeded: Vec<Change> = Vec::new();
    for i in 0..SWEEP_WINDOW.get() as u16 {
        let mut id = [0u8; 16];
        id[..2].copy_from_slice(&i.to_be_bytes());
        id[15] = 0x6b;
        let first = family::first(
            account,
            owner,
            device,
            FamilyId::from_bytes(id),
            azlin_regbase::TokenHash::from_bytes([i as u8; 32]),
            day(-300),
        );
        seeded.push(Change::PutFamily(FamilyRow {
            generation: Generation::new(1),
            ..first
        }));
    }
    fx.reg.seed(&seeded);
    let applied = sweep(&fx, 3);
    assert_eq!(applied.reply.revoked(), 0);
    assert_eq!(applied.reply.examined, SWEEP_WINDOW.get());
    assert!(applied.reply.more, "the window was full: there may be more");
}

/// A family whose account is gone is a broken invariant, not a family to sweep or to skip; a failed
/// read at any point of a pass is an error, never a pass that revoked less.
#[test]
fn s9b_19_a_broken_registry_and_a_failed_read_are_errors() {
    let mut fx = Fixture::personal();
    let owner = fx.owner;
    let orphan_account = AccountId::from_bytes([0x66; 16]);
    let orphan = family::first(
        orphan_account,
        owner,
        fx.device,
        FamilyId::from_bytes([0x67; 16]),
        azlin_regbase::TokenHash::from_bytes([0x68; 32]),
        day(-200),
    );
    fx.reg.seed(&[Change::PutFamily(FamilyRow {
        generation: Generation::new(1),
        ..orphan
    })]);
    let result = sweep_families(&fx.reg, &ctx(&fx), PageLimit::new(3).unwrap());
    assert_eq!(
        result,
        Err(ApplyError::Invariant(Invariant::new(
            "family_without_account"
        )))
    );

    let (fx, _, _) = ten_idle_and_a_paid_account();
    let counting = CountingRead::new(&fx.reg);
    let baseline = sweep_families(&counting, &ctx(&fx), PageLimit::new(3).unwrap()).unwrap();
    let reads = counting.total();
    for nth in 1..=reads {
        let faulty = FaultyRead::new(&fx.reg, nth);
        assert_eq!(
            sweep_families(&faulty, &ctx(&fx), PageLimit::new(3).unwrap()),
            Err(ApplyError::Store(StoreError::Unavailable)),
            "read {nth} of {reads}"
        );
    }
    let faulty = FaultyRead::new(&fx.reg, reads + 1);
    assert_eq!(
        sweep_families(&faulty, &ctx(&fx), PageLimit::new(3).unwrap()).unwrap(),
        baseline
    );
    // a limit of zero is no limit: the page limit refuses it before a pass can start
    assert_eq!(PageLimit::new(0), Err(StoreError::BadPage));
}
