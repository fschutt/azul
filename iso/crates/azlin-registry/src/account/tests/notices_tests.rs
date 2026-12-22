//! S9D-09: the notices are the old ladder.

use azlin_regbase::{AccountKind, DayStart};

use super::support::{account_id, at, day, paid_row, row_of};
use crate::account::{
    derive_state, notices, Notice, NoticeKind, ENDS_SOON, LOCK_AFTER, WRITABLE_GRACE,
};
use crate::rows::{AccountRow, AccountState};
use azlin_keys::UnixTime;

/// The notice `n` of this kind.
fn notice(
    n: u8,
    kind: NoticeKind,
    since: DayStart,
    next: Option<(NoticeKind, DayStart)>,
) -> Notice {
    Notice {
        n,
        kind,
        since,
        next,
    }
}

/// S9D-09 `notices_are_the_old_ladder`: more than 7 days before the end: none; within 7 days:
/// `period_ends_soon`; at the end: `period_ended`; 14 days after: `read_only` (from the second after
/// the day); 104 days after: `locked`; each with the next step and its day, numbered in the order met.
#[test]
fn s9d_09_notices_are_the_old_ladder() {
    let row = paid_row(account_id(1), AccountKind::Personal, day(100));
    let ends_soon = notice(
        1,
        NoticeKind::PeriodEndsSoon,
        day(93),
        Some((NoticeKind::PeriodEnded, day(100))),
    );
    let ended = notice(
        2,
        NoticeKind::PeriodEnded,
        day(100),
        Some((NoticeKind::ReadOnly, day(114))),
    );
    let read_only = notice(
        3,
        NoticeKind::ReadOnly,
        day(114),
        Some((NoticeKind::Locked, day(204))),
    );
    let locked = notice(4, NoticeKind::Locked, day(204), None);
    let table = [
        // more than seven days before the end: none (the second before the seventh day included)
        (at(0, 0), vec![]),
        (at(92, 86_399), vec![]),
        // within seven days
        (at(93, 0), vec![ends_soon]),
        (at(99, 86_399), vec![ends_soon]),
        // the period's end
        (at(100, 0), vec![ends_soon, ended]),
        (at(114, 0), vec![ends_soon, ended]),
        // the grace is over: one second after its day
        (at(114, 1), vec![ends_soon, ended, read_only]),
        (at(204, 0), vec![ends_soon, ended, read_only]),
        (at(204, 1), vec![ends_soon, ended, read_only, locked]),
        (at(900, 0), vec![ends_soon, ended, read_only, locked]),
    ];
    for (now, expected) in table {
        assert_eq!(notices(&row, now), expected, "at {now:?}");
    }
}

/// The notices and the derivation agree to the second: a read-only notice is there when the state is
/// read-only or locked, a locked notice when it is locked.
#[test]
fn s9d_09_the_notices_agree_with_the_state() {
    let row = paid_row(account_id(1), AccountKind::Personal, day(100));
    let p = day(100).start().as_secs();
    for offset in [
        0,
        1,
        WRITABLE_GRACE.as_secs() - 1,
        WRITABLE_GRACE.as_secs(),
        WRITABLE_GRACE.as_secs() + 1,
        LOCK_AFTER.as_secs() - 1,
        LOCK_AFTER.as_secs(),
        LOCK_AFTER.as_secs() + 1,
        LOCK_AFTER.as_secs() + 86_400,
    ] {
        let now = UnixTime::from_secs(p + offset);
        let state = derive_state(&row, now).state;
        let list = notices(&row, now);
        let has = |kind: NoticeKind| list.iter().any(|notice| notice.kind == kind);
        assert_eq!(
            has(NoticeKind::ReadOnly),
            matches!(state, AccountState::ReadOnly | AccountState::Locked),
            "offset {offset}"
        );
        assert_eq!(
            has(NoticeKind::Locked),
            state == AccountState::Locked,
            "offset {offset}"
        );
    }
}

/// A banned account has its own two steps: `banned` with `ban_locked` next at the end of the grace,
/// then `ban_locked` with nothing next (no purge follows a ban); a ban speaks for itself and the
/// period's notices stay out.
#[test]
fn s9d_09_a_ban_has_its_own_ladder() {
    let mut row: AccountRow = paid_row(account_id(1), AccountKind::Personal, day(100));
    row.ban_until = Some(day(50));
    assert_eq!(
        notices(&row, at(10, 5)),
        vec![notice(
            1,
            NoticeKind::Banned,
            day(10),
            Some((NoticeKind::BanLocked, day(50)))
        )]
    );
    // the grace's last second: still one notice
    assert_eq!(notices(&row, at(49, 86_399)).len(), 1);
    // at the end: the second step; `banned` began no later than the end
    assert_eq!(
        notices(&row, at(50, 0)),
        vec![
            notice(
                1,
                NoticeKind::Banned,
                day(50),
                Some((NoticeKind::BanLocked, day(50)))
            ),
            notice(2, NoticeKind::BanLocked, day(50), None),
        ]
    );
    // long after, with the period lapsed too: the same two, nothing of the period
    let later = notices(&row, at(400, 0));
    assert_eq!(later.len(), 2);
    assert_eq!(later[0].kind, NoticeKind::Banned);
    assert_eq!(later[1].kind, NoticeKind::BanLocked);
}

/// No period and no ban: no notice. The words are one set, lower-case snake case.
#[test]
fn s9d_09_no_period_no_notice_and_the_words() {
    let row = row_of(account_id(1), AccountKind::Personal);
    assert!(notices(&row, at(500, 0)).is_empty());
    let words: Vec<&str> = NoticeKind::ALL.iter().map(|kind| kind.as_str()).collect();
    assert_eq!(
        words,
        [
            "period_ends_soon",
            "period_ended",
            "read_only",
            "locked",
            "banned",
            "ban_locked"
        ]
    );
    assert_eq!(ENDS_SOON.as_secs(), 7 * 86_400);
}
