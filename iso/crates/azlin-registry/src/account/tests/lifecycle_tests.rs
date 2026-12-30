//! S9D-06, S9D-08 and S9D-16: the unpaid timeline, the tick, and the invariants of the derivation.

use std::collections::BTreeSet;

use azlin_contract::{BucketOp, DriveAccess, ReadOnlyWhy, WRITABLE_GRACE_SECS};
use azlin_keys::UnixTime;
use azlin_regbase::{AccountId, AccountKind, DayStart};

use super::support::{
    account_id, at, ctx_at, day, derived, done, holds_of, paid_row, row_of, World, BASE,
};
use crate::account::{
    derive_state, purge_is_due, settle, sweep_accounts, AccountWrite, DeleteFacts, Derived,
    PURGE_DUE_MAX, WRITABLE_GRACE,
};
use crate::check::access;
use crate::rows::{AccountRow, AccountState, Holds, LogAction};
use crate::store::{Change, PageLimit};
use crate::testkit::{CountingRead, SeededRng};

fn secs(n: i64) -> u64 {
    u64::try_from(n).unwrap()
}

/// S9D-06 `the_unpaid_timeline` [M]: writable until 14 days after the period (that second included),
/// read-only from then on, also after ten years; the boundary to the second; the number is the
/// contract's, which the test reads AND states literally.
#[test]
fn s9d_06_the_unpaid_timeline() {
    assert_eq!(WRITABLE_GRACE_SECS, 14 * 86_400);
    assert_eq!(WRITABLE_GRACE.as_secs(), secs(WRITABLE_GRACE_SECS));

    let period = day(100);
    let p = period.start().as_secs();
    let grace_end = p + secs(WRITABLE_GRACE_SECS);
    let row = paid_row(account_id(1), AccountKind::Personal, period);
    let none = Holds::empty();
    let unpaid = holds_of(&[ReadOnlyWhy::Unpaid]);
    let table = [
        (p - 86_400, AccountState::Writable, none),
        (p, AccountState::Writable, none),
        (grace_end - 1, AccountState::Writable, none),
        (grace_end, AccountState::Writable, none),
        (grace_end + 1, AccountState::ReadOnly, unpaid),
        (p + 104 * 86_400 + 1, AccountState::ReadOnly, unpaid),
        (p + 3_650 * 86_400, AccountState::ReadOnly, unpaid),
    ];
    for (now, state, holds) in table {
        assert_eq!(
            derived(&row, UnixTime::from_secs(now)),
            (state, holds),
            "at {now}"
        );
    }
}

/// Emil has not paid for a year, because he was ill. He still reads his files, and nothing of his went away. He can
/// delete the account and stop that again, and when he pays he writes on.
#[test]
fn an_account_unpaid_for_a_year_still_reads_and_can_be_deleted() {
    let emil = account_id(1);
    let mut world = World::with_account(&paid_row(emil, AccountKind::Personal, day(100)));
    // the tick runs every day of that year
    for today in 101..=480 {
        let pass = world.sweep(at(today, 60), 20);
        assert!(pass.purge_due.is_empty(), "day {today}");
    }
    let now = at(480, 60);
    let unpaid = (AccountState::ReadOnly, holds_of(&[ReadOnlyWhy::Unpaid]));
    let is = |world: &World| {
        let row = world.account(&emil);
        (row.state, row.holds)
    };
    let takes = |world: &World, op| access(&world.account(&emil), now).permits(op);
    assert_eq!(is(&world), unpaid);
    assert_eq!(world.account(&emil).step_due, None);
    assert!(takes(&world, BucketOp::Read) && !takes(&world, BucketOp::Write));
    assert_eq!(
        world.lines(&emil),
        [(LogAction::ReadOnly, "unpaid".to_string())]
    );

    world.delete(DeleteFacts::Requested { account: emil }, now);
    assert_eq!(world.account(&emil).state, AccountState::Deleting);
    assert!(
        takes(&world, BucketOp::Read),
        "until the two weeks are over"
    );
    assert_eq!(
        world.delete(DeleteFacts::Cancelled { account: emil }, at(485, 0)),
        done(emil, AccountWrite::Updated, unpaid.0, unpaid.1)
    );

    let mut paid = super::support::facts(emil, 1);
    paid.period_until = Some(day(900));
    world.put("he pays", paid, at(486, 0));
    assert_eq!(is(&world), (AccountState::Writable, Holds::empty()));
}

/// An account with no period never lapses, and a boundary that overflows is never reached.
#[test]
fn s9d_06_no_period_and_an_overflowing_boundary_never_lapse() {
    let row = row_of(account_id(1), AccountKind::Personal);
    for now in [0, BASE, u64::MAX] {
        assert_eq!(
            derived(&row, UnixTime::from_secs(now)),
            (AccountState::Writable, Holds::empty())
        );
    }
    let mut far = row.clone();
    far.period_until = Some(DayStart::of(UnixTime::from_secs(u64::MAX)));
    for now in [BASE, u64::MAX] {
        let settled = settle(&far, UnixTime::from_secs(now));
        assert_eq!(settled.state, AccountState::Writable);
        assert_eq!(settled.step_due, None);
    }
}

/// `settle` sets the day the next step is due: the grace's end, and none after it; a ban's
/// end counts too, and an archive mark is not moved by the lapse.
#[test]
fn s9d_06_settle_sets_the_next_step() {
    let row = paid_row(account_id(1), AccountKind::Personal, day(100));
    assert_eq!(settle(&row, at(0, 0)).step_due, Some(day(114)));
    // the boundary second itself is still writable, and the next step is that day's
    assert_eq!(settle(&row, at(114, 0)).step_due, Some(day(114)));
    let read_only = settle(&row, at(114, 1));
    assert_eq!(read_only.state, AccountState::ReadOnly);
    assert_eq!(read_only.step_due, None);
    assert_eq!(settle(&read_only, at(1_000, 1)), read_only);

    // a ban that ends before the lapse is the next step; after its end the lapse is
    let mut banned = row.clone();
    banned.ban_until = Some(day(50));
    assert_eq!(settle(&banned, at(0, 0)).step_due, Some(day(50)));
    let after_ban = settle(&banned, at(60, 0));
    assert_eq!(after_ban.state, AccountState::Locked);
    assert_eq!(after_ban.step_due, Some(day(114)));

    // an archive mark is not moved by the lapse: no lapse step for it
    let mut marked = row.clone();
    marked.state = AccountState::Archived;
    assert_eq!(settle(&marked, at(0, 0)).step_due, None);
}

/// S9D-08 `the_tick_steps_accounts_in_bounded_passes`: 100 due accounts, 20 per pass, oldest due
/// first with ties by account id, one log line per step, a repeated pass changes nothing.
#[test]
fn s9d_08_the_tick_steps_accounts_in_bounded_passes() {
    let mut world = World::new();
    let mut due: Vec<(DayStart, AccountId)> = Vec::new();
    for i in 0..100u8 {
        let account = account_id(i + 1);
        let row = paid_row(account, AccountKind::Personal, day(100 + u64::from(i % 25)));
        due.push((row.step_due.unwrap(), account));
        world.reg.seed(&[Change::PutAccount(row)]);
    }
    due.sort();
    let now = at(140, 0);

    // the pass is pure: the same answer twice
    let ctx = ctx_at(1, now);
    let first = sweep_accounts(&world.reg, &ctx, PageLimit::new(20).unwrap()).unwrap();
    let again = sweep_accounts(&world.reg, &ctx, PageLimit::new(20).unwrap()).unwrap();
    assert_eq!(first, again);

    for pass in 0..5usize {
        let applied = world.sweep_applied(now, 20);
        assert_eq!(applied.reply.stepped, 20, "pass {pass}");
        assert!(applied.reply.purge_due.is_empty());
        let stepped: Vec<AccountId> = applied
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::PutAccount(row) => Some(row.account),
                _ => None,
            })
            .collect();
        let expected: Vec<AccountId> = due[pass * 20..(pass + 1) * 20]
            .iter()
            .map(|(_, account)| *account)
            .collect();
        assert_eq!(
            stepped, expected,
            "oldest due first, ties by id, pass {pass}"
        );
        // one row and one line per step, and nothing else
        assert_eq!(applied.changes.len(), 40);
        assert!(applied.events.is_empty() && applied.effects.is_empty());
        for account in &stepped {
            let row = world.account(account);
            assert_eq!(row.state, AccountState::ReadOnly);
            assert_eq!(row.holds, holds_of(&[ReadOnlyWhy::Unpaid]));
            assert_eq!(
                world.lines(account),
                vec![(LogAction::ReadOnly, "unpaid".to_string())]
            );
        }
    }
    // everything is stepped: a pass over the same instant changes nothing
    let last = world.sweep_applied(now, 20);
    assert_eq!(last.reply.stepped, 0);
    assert!(last.changes.is_empty());
}

/// An account that is due by the day and not yet by the second is listed and not rewritten.
#[test]
fn s9d_08_an_account_already_in_its_derived_state_is_not_rewritten() {
    let row = paid_row(account_id(1), AccountKind::Personal, day(100));
    let mut world = World::with_account(&row);
    // the first second of the grace's last day: due by the day (day 114), still writable
    let early = world.sweep_applied(at(114, 0), 20);
    assert_eq!(early.reply.stepped, 0);
    assert!(early.changes.is_empty());
    // one second later the state changes: one write, one line
    let later = world.sweep_applied(at(114, 1), 20);
    assert_eq!(later.reply.stepped, 1);
    assert_eq!(later.changes.len(), 2);
    assert_eq!(world.account(&account_id(1)).state, AccountState::ReadOnly);
    // a second pass over that second: nothing is due any more
    assert!(world.sweep_applied(at(114, 1), 20).changes.is_empty());
}

/// The tick was down for half a year: one step brings the account to the state it is in.
#[test]
fn s9d_08_a_late_tick_steps_to_the_derived_state_once() {
    let row = paid_row(account_id(1), AccountKind::Personal, day(100));
    let mut world = World::with_account(&row);
    let pass = world.sweep_applied(at(300, 0), 20);
    assert_eq!(pass.reply.stepped, 1);
    let after = world.account(&account_id(1));
    assert_eq!(after.state, AccountState::ReadOnly);
    assert_eq!(after.holds, holds_of(&[ReadOnlyWhy::Unpaid]));
    assert_eq!(after.step_due, None);
    assert_eq!(
        world.lines(&account_id(1)),
        vec![(LogAction::ReadOnly, "unpaid".to_string())]
    );
    assert_eq!(world.sweep_applied(at(900, 0), 20).reply.stepped, 0);
}

/// The pass reads a bounded number of accounts: the limit plus the purge list's bound, never the
/// whole backlog; a list of due purges does not starve the lapse steps behind it.
#[test]
fn s9d_08_a_pass_is_bounded_and_purges_do_not_starve_the_steps() {
    let mut world = World::new();
    // 80 deletions whose cool-off is over (the oldest due), then 30 lapsed accounts
    for i in 0..80u8 {
        let mut row = paid_row(account_id(i + 1), AccountKind::Personal, day(1000));
        row.state = AccountState::Deleting;
        row.step_due = Some(day(10));
        world.reg.seed(&[Change::PutAccount(row)]);
    }
    for i in 0..30u8 {
        let row = paid_row(account_id(100 + i), AccountKind::Personal, day(100));
        world.reg.seed(&[Change::PutAccount(row)]);
    }
    let now = at(140, 0);
    let ctx = ctx_at(1, now);
    let counted = CountingRead::new(&world.reg);
    let applied = sweep_accounts(&counted, &ctx, PageLimit::new(20).unwrap()).unwrap();
    assert_eq!(applied.reply.stepped, 20);
    assert_eq!(applied.reply.purge_due.len(), 80);
    // at most the limit plus the purge bound of rows were read
    assert!(counted.counts().get("account").copied().unwrap_or(0) <= 20 + PURGE_DUE_MAX);
    // the purge list is bounded too
    let mut many = World::new();
    for i in 0..150u8 {
        let mut row = paid_row(account_id(i + 1), AccountKind::Personal, day(1000));
        row.state = AccountState::Deleting;
        row.step_due = Some(day(10));
        many.reg.seed(&[Change::PutAccount(row)]);
    }
    let report = many.sweep(now, 20);
    assert_eq!(report.purge_due.len(), PURGE_DUE_MAX);
    assert_eq!(report.stepped, 0);
    assert!(purge_is_due(&many.account(&account_id(1)), now));
}

// ---- S9D-16 ---------------------------------------------------------------------------------------

/// What a state takes, as the contract's table says it for a derived result: the mapping S9g builds
/// (the strictest reason of several holds wins).
fn access_of(derived: Derived) -> DriveAccess {
    match derived.state {
        AccountState::Writable => DriveAccess::Writable,
        AccountState::ReadOnly => {
            let strictest = [
                ReadOnlyWhy::LockdownPending,
                ReadOnlyWhy::Moving,
                ReadOnlyWhy::Unpaid,
                ReadOnlyWhy::Operator,
            ]
            .into_iter()
            .find(|why| derived.holds.contains(*why))
            .unwrap();
            DriveAccess::ReadOnly(strictest)
        }
        AccountState::Locked => DriveAccess::Closed,
        AccountState::Archived => DriveAccess::ReadOnly(ReadOnlyWhy::Archived),
        // it reads and cannot write (the contract has no row of its own for a deletion), unless the
        // account carries an archive mark: its live copy may be gone, so it stays closed
        AccountState::Deleting => {
            if derived.holds.contains(ReadOnlyWhy::Archived) {
                DriveAccess::ReadOnly(ReadOnlyWhy::Archived)
            } else {
                DriveAccess::ReadOnly(ReadOnlyWhy::Unpaid)
            }
        }
    }
}

/// What the facts say an account takes, restated from the raw columns with no use of the derivation:
/// `(can read, can write)`.
fn oracle(row: &AccountRow, now: UnixTime) -> (bool, bool) {
    let now = now.as_secs();
    let ban_over = row
        .ban_until
        .is_some_and(|until| now >= until.start().as_secs());
    let unpaid = row
        .period_until
        .is_some_and(|p| now > p.start().as_secs().saturating_add(14 * 86_400));
    let deleting = row.state == AccountState::Deleting && !ban_over;
    let marked = row.state == AccountState::Archived
        || (row.state == AccountState::Deleting && row.holds.contains(ReadOnlyWhy::Archived));
    let foreign = [
        ReadOnlyWhy::Operator,
        ReadOnlyWhy::LockdownPending,
        ReadOnlyWhy::Moving,
    ]
    .into_iter()
    .any(|why| row.holds.contains(why));
    if deleting && !marked {
        (true, false)
    } else if marked || ban_over {
        (false, false)
    } else {
        (true, !(unpaid || foreign))
    }
}

/// A random account row and a stamp, near the boundaries as often as not.
fn random_case(rng: &mut SeededRng) -> (AccountRow, UnixTime) {
    let kind = AccountKind::ALL[usize::try_from(rng.below(4)).unwrap()];
    let mut row = row_of(account_id(1 + u8::try_from(rng.below(200)).unwrap()), kind);
    row.state = AccountState::VARIANTS[usize::try_from(rng.below(5)).unwrap()];
    row.holds = Holds::from_bits(u8::try_from(rng.below(32)).unwrap()).unwrap();
    row.period_until = match rng.below(5) {
        0 => None,
        1 => Some(DayStart::of(UnixTime::from_secs(u64::MAX))),
        _ => Some(day(rng.below(300))),
    };
    row.ban_until = match rng.below(3) {
        0 => Some(day(rng.below(400))),
        _ => None,
    };
    let boundary = match (rng.below(4), row.period_until, row.ban_until) {
        (0, Some(p), _) => Some(p.start().as_secs().saturating_add(14 * 86_400)),
        (1, Some(p), _) => Some(p.start().as_secs().saturating_add(104 * 86_400)),
        (2, _, Some(u)) => Some(u.start().as_secs()),
        _ => None,
    };
    let now = match boundary {
        Some(b) => b.saturating_add(rng.below(3)).saturating_sub(1),
        None => BASE + rng.below(450 * 86_400),
    };
    (row, UnixTime::from_secs(now))
}

/// S9D-16 `derive_state_is_total_and_consistent`: 3,000 random rows and stamps: it never panics;
/// `Locked` is a ban that is over, with the `Operator` hold; `Writable` has no hold; `ReadOnly` has one;
/// an archive mark has the `Archived` hold; deriving the derived row gives the same result; and what
/// the state takes agrees with the contract's table of what each access takes and with an oracle
/// restated from the raw facts.
#[test]
fn s9d_16_derive_state_is_total_and_consistent() {
    let mut rng = SeededRng::new(0x9d16_0001);
    let mut states: BTreeSet<AccountState> = BTreeSet::new();
    for case in 0..3_000 {
        let (row, now) = random_case(&mut rng);
        let d = derive_state(&row, now);
        states.insert(d.state);
        match d.state {
            AccountState::Writable => assert!(d.holds.is_empty(), "case {case}: {row:?}"),
            AccountState::ReadOnly => assert!(!d.holds.is_empty(), "case {case}: {row:?}"),
            AccountState::Locked => assert!(
                row.ban_until.is_some_and(|until| now >= until.start())
                    && d.holds.contains(ReadOnlyWhy::Operator),
                "case {case}: {row:?}"
            ),
            AccountState::Archived => {
                assert!(d.holds.contains(ReadOnlyWhy::Archived), "case {case}")
            }
            AccountState::Deleting => {}
        }
        // idempotent: the derived row derives itself, and settling is stable
        let mut again = row.clone();
        again.state = d.state;
        again.holds = d.holds;
        assert_eq!(derive_state(&again, now), d, "case {case}: {row:?}");
        let settled = settle(&row, now);
        assert_eq!((settled.state, settled.holds), (d.state, d.holds));
        assert_eq!(settle(&settled, now), settled, "case {case}: {row:?}");
        // the table of what each state takes
        let access = access_of(d);
        let (can_read, can_write) = oracle(&row, now);
        assert_eq!(
            access.permits(BucketOp::Write),
            can_write,
            "case {case}: {row:?}"
        );
        assert_eq!(
            access.permits(BucketOp::Read),
            can_read,
            "case {case}: {row:?}"
        );
    }
    // the sample reaches every state
    assert_eq!(states.len(), 5, "{states:?}");
}

/// The holds other units own (`LockdownPending`, `Moving`) and the operator's are kept; the lapse's
/// own are derived and never kept; a state that is no fact is not kept.
#[test]
fn s9d_16_only_facts_are_kept() {
    let mut row = paid_row(account_id(1), AccountKind::Personal, day(100));
    // stale derived holds on a current account are dropped
    row.holds = holds_of(&[ReadOnlyWhy::Unpaid, ReadOnlyWhy::Archived]);
    row.state = AccountState::ReadOnly;
    assert_eq!(
        derived(&row, at(0, 0)),
        (AccountState::Writable, Holds::empty())
    );
    // the facts other units and the operator own are kept, and make the account read-only
    for why in [
        ReadOnlyWhy::Operator,
        ReadOnlyWhy::LockdownPending,
        ReadOnlyWhy::Moving,
    ] {
        let mut held = row.clone();
        held.holds = holds_of(&[why]);
        assert_eq!(
            derived(&held, at(0, 0)),
            (AccountState::ReadOnly, holds_of(&[why]))
        );
    }
}

/// An archive mark outranks the lapse and stays; a deletion stays until a ban's end takes the
/// account from it; the mark a deletion carries comes back with a ban.
#[test]
fn s9d_16_marks_and_deletions() {
    let mut marked = paid_row(account_id(1), AccountKind::Personal, day(100));
    marked.state = AccountState::Archived;
    for now in [at(0, 0), at(120, 0), at(500, 0)] {
        assert_eq!(
            derived(&marked, now),
            (AccountState::Archived, holds_of(&[ReadOnlyWhy::Archived]))
        );
    }
    let mut deleting = paid_row(account_id(2), AccountKind::Personal, day(100));
    deleting.state = AccountState::Deleting;
    for now in [at(0, 0), at(120, 0), at(500, 0)] {
        assert_eq!(
            derived(&deleting, now),
            (AccountState::Deleting, Holds::empty())
        );
    }
    // a finished ban takes the account from a deletion: locked, with the operator's hold
    deleting.ban_until = Some(day(50));
    assert_eq!(
        derived(&deleting, at(49, 0)),
        (AccountState::Deleting, Holds::empty())
    );
    assert_eq!(
        derived(&deleting, at(50, 0)),
        (AccountState::Locked, holds_of(&[ReadOnlyWhy::Operator]))
    );
    // a deletion that carries the archive mark is archived again
    deleting.holds = holds_of(&[ReadOnlyWhy::Archived]);
    assert_eq!(
        derived(&deleting, at(50, 0)),
        (
            AccountState::Archived,
            holds_of(&[ReadOnlyWhy::Archived, ReadOnlyWhy::Operator])
        )
    );
}

/// `purge_is_due` is about deletions only, and a ban holds the account.
#[test]
fn s9d_16_a_purge_is_due_only_for_a_deletion_without_a_ban() {
    let mut row = paid_row(account_id(1), AccountKind::Personal, day(100));
    row.step_due = Some(day(10));
    assert!(!purge_is_due(&row, at(20, 0)), "not being deleted");
    row.state = AccountState::Deleting;
    assert!(purge_is_due(&row, at(20, 0)));
    assert!(!purge_is_due(&row, at(9, 0)), "the cool-off is not over");
    row.ban_until = Some(day(500));
    assert!(!purge_is_due(&row, at(20, 0)), "a ban holds the account");
}
