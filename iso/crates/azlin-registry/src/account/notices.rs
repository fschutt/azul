//! The unpaid notices (planning/architecture.md section 6.10 V7 "numbered notices"; the port of the
//! old `policy::notices`; build unit S9, lane W1-S9d).
//!
//! Each step of the ladder an account meets is a numbered notice: the apps show "notice 2", so a
//! customer can tell how far it went. [`notices`] answers every step an account has reached at the
//! leader's stamp, oldest first, each with the day it began and the next step with its day:
//!
//! | step | begins | next |
//! |---|---|---|
//! | `period_ends_soon` | 7 days before the period's end | `period_ended` at the period's end |
//! | `period_ended` | the period's end | `read_only` 14 days later |
//! | `read_only` | 14 days after the end (the first second after it) | `locked` 104 days after the end |
//! | `locked` | 104 days after the end (the first second after it) | none |
//!
//! A banned account has its own two steps instead (a ban speaks for itself: its reason and its end are
//! in the answer's ban fields): `banned`, with `ban_locked` next at the end of the grace, then
//! `ban_locked`, with nothing next: no purge follows a ban (the old ban v1 purged 30 days later; the
//! target locks and nothing more, COMMANDS2 section 12).
//!
//! `n` is the order the steps are met in, from 1. An account with no period and no ban has no
//! notice. The function is a pure function of the account's row and the stamp: the notices are
//! attached to the refresh answer by S9i and read by the apps; they carry no money and no payer.

use azlin_keys::{Span, UnixTime};
use azlin_regbase::{DayStart, LeaderTime};

use super::lifecycle::{LOCK_AFTER, WRITABLE_GRACE};
use crate::rows::AccountRow;

/// How long before the period's end the first notice shows: 7 days (the old `ENDS_SOON_SECS`; the
/// contract's reminders are 30, 7 and 1 days, and the first of the policy's notices is the second).
pub const ENDS_SOON: Span = Span::days(7);

/// The kinds of notice: a closed set of words the apps translate.
///
/// Implements planning/architecture.md section 6.10 V7.
///
/// Caller: `Notice::kind` and `Notice::next`; S9i puts the words into the refresh answer
/// (`RefreshAnswerWire::notices`), the apps pick the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NoticeKind {
    /// The period ends within 7 days.
    PeriodEndsSoon,
    /// The period has ended: the grace runs.
    PeriodEnded,
    /// The grace is over: the account takes no writes.
    ReadOnly,
    /// The read-only time is over: the account is locked.
    Locked,
    /// The account is banned: it reads until the grace ends.
    Banned,
    /// The ban's grace is over: the account is locked.
    BanLocked,
}

impl NoticeKind {
    /// Every kind, in the order of the ladder.
    pub const ALL: [NoticeKind; 6] = [
        NoticeKind::PeriodEndsSoon,
        NoticeKind::PeriodEnded,
        NoticeKind::ReadOnly,
        NoticeKind::Locked,
        NoticeKind::Banned,
        NoticeKind::BanLocked,
    ];

    /// The word of the kind: lower-case snake case.
    pub const fn as_str(self) -> &'static str {
        match self {
            NoticeKind::PeriodEndsSoon => "period_ends_soon",
            NoticeKind::PeriodEnded => "period_ended",
            NoticeKind::ReadOnly => "read_only",
            NoticeKind::Locked => "locked",
            NoticeKind::Banned => "banned",
            NoticeKind::BanLocked => "ban_locked",
        }
    }
}

/// One notice: its number, its kind, the day it began and what comes next with its day.
///
/// Implements planning/architecture.md section 6.10 V7.
///
/// Caller: `notices`; S9i, the apps ("notice 2").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    /// 1, 2, 3 ...: the order the steps are met in.
    pub n: u8,
    /// Which step.
    pub kind: NoticeKind,
    /// The day this step began.
    pub since: DayStart,
    /// The next step and the day it begins, or none.
    pub next: Option<(NoticeKind, DayStart)>,
}

/// A step before it is numbered.
struct Step {
    kind: NoticeKind,
    since: DayStart,
    next: Option<(NoticeKind, DayStart)>,
}

/// The steps in order, numbered from 1.
fn number(steps: Vec<Step>) -> Vec<Notice> {
    let mut out = Vec::with_capacity(steps.len());
    let mut n: u8 = 0;
    for step in steps {
        n = n.saturating_add(1);
        out.push(Notice {
            n,
            kind: step.kind,
            since: step.since,
            next: step.next,
        });
    }
    out
}

/// The steps of a ban: `banned` from the day it was met (never later than the grace's end), and
/// `ban_locked` once the grace is over.
fn ban_steps(until: DayStart, now: LeaderTime) -> Vec<Step> {
    let mut steps = vec![Step {
        kind: NoticeKind::Banned,
        since: DayStart::of(now).min(until),
        next: Some((NoticeKind::BanLocked, until)),
    }];
    if now >= until.start() {
        steps.push(Step {
            kind: NoticeKind::BanLocked,
            since: until,
            next: None,
        });
    }
    steps
}

/// The steps of an unpaid period: the boundaries of the lifecycle's table, so the notices and
/// `derive_state` agree to the second (`read_only` and `locked` begin one second after their day).
fn period_steps(period: DayStart, now: LeaderTime) -> Vec<Step> {
    let mut steps = Vec::new();
    // a period within a week of 1970 has its first notice from the first day there is
    let soon = period
        .minus_days(ENDS_SOON)
        .unwrap_or(DayStart::of(UnixTime::EPOCH));
    let read_only_from = period.plus_days(WRITABLE_GRACE);
    let locked_from = period.plus_days(LOCK_AFTER);
    if now >= soon.start() {
        steps.push(Step {
            kind: NoticeKind::PeriodEndsSoon,
            since: soon,
            next: Some((NoticeKind::PeriodEnded, period)),
        });
    }
    if now >= period.start() {
        steps.push(Step {
            kind: NoticeKind::PeriodEnded,
            since: period,
            next: read_only_from.map(|day| (NoticeKind::ReadOnly, day)),
        });
    }
    if let Some(from) = read_only_from {
        if now > from.start() {
            steps.push(Step {
                kind: NoticeKind::ReadOnly,
                since: from,
                next: locked_from.map(|day| (NoticeKind::Locked, day)),
            });
        }
    }
    if let Some(from) = locked_from {
        if now > from.start() {
            steps.push(Step {
                kind: NoticeKind::Locked,
                since: from,
                next: None,
            });
        }
    }
    steps
}

/// The notices of an account at the leader's stamp: every step it has reached, oldest first, numbered
/// from 1 (see the module documentation).
///
/// Implements planning/architecture.md section 6.10 V7; the port of `policy::notices`.
///
/// Caller: S9i (attached to the refresh answer and to the account's info), azctl's `account show`.
pub fn notices(a: &AccountRow, now: LeaderTime) -> Vec<Notice> {
    let steps = match (a.ban_until, a.period_until) {
        (Some(until), _) => ban_steps(until, now),
        (None, Some(period)) => period_steps(period, now),
        (None, None) => Vec::new(),
    };
    number(steps)
}
