//! What the people of an account hear about it, and that it fits to what they can do.

use azlin_contract::ReadOnlyWhy;
use azlin_creds::AccountNotice;
use azlin_keys::{Span, UnixTime};
use azlin_regbase::{AccountKind, DayStart};

use super::support::{account_id, at, day, paid_row, row_of};
use crate::account::{derive_state, notice, WRITABLE_GRACE};
use crate::rows::{AccountRow, AccountState, Holds};

/// Paid until the hundredth day.
fn paid() -> AccountRow {
    paid_row(account_id(1), AccountKind::Personal, day(100))
}

#[test]
fn the_people_hear_a_week_before_that_the_paid_time_ends() {
    let ends_soon = AccountNotice::EndsSoon { ends_on: day(100) };
    let ended = AccountNotice::Ended {
        ended_on: day(100),
        read_only_from: day(114),
    };
    let read_only = AccountNotice::ReadOnly { ended_on: day(100) };
    for (now, expected) in [
        (at(0, 0), None),
        (at(92, 86_399), None),
        (at(93, 0), Some(ends_soon)),
        (at(99, 86_399), Some(ends_soon)),
        (at(100, 0), Some(ended)),
        (at(114, 0), Some(ended)),
        (at(114, 1), Some(read_only)),
        (at(9_000, 0), Some(read_only)),
    ] {
        assert_eq!(notice(&paid(), now), expected, "at {now:?}");
    }
}

/// Somebody pays: the line goes away with the next credential.
#[test]
fn after_a_payment_nobody_hears_of_it_any_more() {
    let mut account = paid();
    assert!(notice(&account, at(105, 0)).is_some());
    account.period_until = Some(day(465));
    assert_eq!(notice(&account, at(105, 0)), None);
}

/// Whoever hears that he can only read can only read, to the second, and years later too.
#[test]
fn the_notice_says_what_the_account_does() {
    let end = day(100).start().as_secs();
    let grace = WRITABLE_GRACE.as_secs();
    let years = Span::days(3_650).as_secs();
    for later in [0, 1, grace - 1, grace, grace + 1, years] {
        let now = UnixTime::from_secs(end + later);
        let state = derive_state(&paid(), now).state;
        match notice(&paid(), now) {
            Some(AccountNotice::ReadOnly { .. }) => assert_eq!(state, AccountState::ReadOnly),
            Some(AccountNotice::Ended { .. }) => assert_eq!(state, AccountState::Writable),
            other => panic!("{later} seconds later: {other:?}"),
        }
    }
}

/// A payment would not open a banned account, so its people hear of the ban alone.
#[test]
fn a_banned_account_says_when_it_closes_and_nothing_of_the_money() {
    let mut account = paid();
    account.ban_until = Some(day(50));
    let closes = AccountNotice::Banned { closes_on: day(50) };
    for now in [at(10, 5), at(49, 86_399), at(50, 0), at(400, 0)] {
        assert_eq!(notice(&account, now), Some(closes), "at {now:?}");
    }
}

/// The owner is deleting his account, and it was paid until yesterday. A payment would not end the deletion, so nobody is
/// asked for one.
///
/// Emil had not paid for years, and his files lie in the archive. He signs in and sees no file. He hears why, also after he
/// has begun to delete the account, because stopping that does not bring the files back.
#[test]
fn an_account_that_a_payment_does_not_bring_back_says_nothing_of_the_money() {
    let state = |state| AccountRow { state, ..paid() };
    let mut archived_and_deleting = state(AccountState::Deleting);
    archived_and_deleting.holds = Holds::empty().with(ReadOnlyWhy::Archived).unwrap();
    for (account, expected) in [
        (state(AccountState::Deleting), None),
        (state(AccountState::Archived), Some(AccountNotice::Archived)),
        (archived_and_deleting, Some(AccountNotice::Archived)),
    ] {
        for now in [at(95, 0), at(101, 0), at(200, 0)] {
            assert_eq!(derive_state(&account, now).state, account.state);
            assert_eq!(
                notice(&account, now),
                expected,
                "{:?} at {now:?}",
                account.state
            );
        }
    }
}

#[test]
fn an_account_that_nobody_pays_for_has_no_notice() {
    let account = row_of(account_id(1), AccountKind::Personal);
    assert_eq!(notice(&account, at(500, 0)), None);
}

/// The first and the last day that a row can hold.
#[test]
fn an_end_at_the_edge_of_the_calendar_is_no_fault() {
    let first = paid_row(account_id(1), AccountKind::Personal, day(3));
    let ends_soon = AccountNotice::EndsSoon { ends_on: day(3) };
    assert_eq!(notice(&first, at(0, 0)), Some(ends_soon));
    let last = DayStart::of(UnixTime::from_secs(u64::MAX));
    let last = paid_row(account_id(1), AccountKind::Personal, last);
    assert_eq!(notice(&last, at(500, 0)), None);
}
