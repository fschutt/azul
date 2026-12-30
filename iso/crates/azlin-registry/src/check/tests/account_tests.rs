//! What an account lets its people do.

use azlin_contract::{BucketOp, DriveAccess, ReadOnlyWhy};
use azlin_keys::UnixTime;
use azlin_regbase::{AccountKind, DayStart, LeaderTime};

use crate::apply::refusal_defects;
use crate::check::{access, takes, AccountSays};
use crate::rows::{AccountRow, AccountState, Holds};
use crate::testkit::Fixture;

const OPS: [BucketOp; 5] = [
    BucketOp::Read,
    BucketOp::Write,
    BucketOp::Delete,
    BucketOp::IndexCommit,
    BucketOp::Link,
];

/// Ten seconds after midnight.
fn now() -> LeaderTime {
    UnixTime::from_secs(1_799_971_210)
}

/// The fixture's account in this state, held for these reasons.
fn row(state: AccountState, why: &[ReadOnlyWhy]) -> AccountRow {
    let fx = Fixture::personal();
    let mut row = fx.account_row(fx.account, AccountKind::Personal);
    row.state = state;
    row.holds = why.iter().fold(Holds::empty(), |holds, why| {
        holds.with(*why).expect("a reason that can be held")
    });
    row
}

#[test]
fn the_strictest_reason_counts() {
    use ReadOnlyWhy::{Archived, Closing, LockdownPending, Moving, Operator, Unknown, Unpaid};
    let read_only = DriveAccess::ReadOnly;
    let cases = [
        (AccountState::Writable, vec![], DriveAccess::Writable),
        (AccountState::Writable, vec![Unpaid], read_only(Unpaid)),
        (AccountState::ReadOnly, vec![Unpaid], read_only(Unpaid)),
        // nobody hears "not paid" when the row does not say so
        (AccountState::ReadOnly, vec![], read_only(Unknown)),
        (
            AccountState::ReadOnly,
            vec![Unpaid, Operator],
            read_only(Operator),
        ),
        (
            AccountState::ReadOnly,
            vec![Unpaid, Moving],
            read_only(Moving),
        ),
        (
            AccountState::ReadOnly,
            vec![Unpaid, LockdownPending],
            read_only(LockdownPending),
        ),
        // Unpaid alone lets the owner delete. While his account is being closed he may not.
        (AccountState::Deleting, vec![Unpaid], read_only(Closing)),
        (
            AccountState::Deleting,
            vec![LockdownPending],
            read_only(LockdownPending),
        ),
        (AccountState::Locked, vec![], DriveAccess::Closed),
        (AccountState::Archived, vec![], DriveAccess::Closed),
        (AccountState::ReadOnly, vec![Archived], DriveAccess::Closed),
    ];
    for (state, why, expected) in cases {
        assert_eq!(
            access(&row(state, &why), now()),
            expected,
            "{state:?} {why:?}"
        );
    }
}

#[test]
fn a_ban_lets_him_copy_his_files_until_its_day() {
    let today = DayStart::of(now());
    let tomorrow = today.next().expect("a day after this one");
    let mut row = row(AccountState::Writable, &[]);
    row.ban_until = Some(tomorrow);
    assert_eq!(access(&row, now()), DriveAccess::Banned);
    assert_eq!(takes(&row, now(), BucketOp::Read), Ok(()));
    assert_eq!(
        takes(&row, now(), BucketOp::Write),
        Err(AccountSays::Banned)
    );
    // from the first second of the day on nothing is given out any more
    assert_eq!(access(&row, tomorrow.start()), DriveAccess::Closed);
    // a ban opens nothing that was shut before
    row.state = AccountState::Locked;
    assert_eq!(access(&row, now()), DriveAccess::Closed);
}

#[test]
fn a_no_says_why_and_a_yes_comes_from_the_one_table() {
    for state in AccountState::VARIANTS.iter().copied() {
        for why in ReadOnlyWhy::ALL {
            let row = row(state, &[why]);
            for op in OPS {
                let taken = takes(&row, now(), op);
                assert_eq!(taken.is_ok(), access(&row, now()).permits(op));
                if let Err(says) = taken {
                    assert!(refusal_defects(&says).is_empty(), "{says:?}");
                }
            }
        }
    }
}
