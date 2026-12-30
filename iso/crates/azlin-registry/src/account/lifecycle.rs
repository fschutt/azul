//! The account's life: the ONE derivation of an account's state, and the tick that brings the stored
//! state up to date (planning/architecture.md section 5.3 `state`, `ban_until`; section 4.1 flows ("a
//! period ends unpaid, a downgrade"); section 5.17 deleting; section 6.10 V7; build unit S9, lane
//! W1-S9d).
//!
//! # The unpaid timeline (the contract's, which the apps show)
//!
//! For an account paid until the day `P` (`period_until`):
//!
//! | the leader's stamp `now` | state | why it takes no writes |
//! |---|---|---|
//! | `now <= P + 14 days` | writable | |
//! | `P + 14 days < now <= P + 104 days` | read-only | `Unpaid` |
//! | `now > P + 104 days` | locked | `Archived` |
//!
//! The boundaries are exact to the second: `P + 14 days` itself is still writable, one second later
//! it is read-only (the old `read_only_due` was `now > P + grace`). An account with no period never
//! lapses. A sum that overflows is a boundary that is never reached.
//!
//! # `derive_state`
//!
//! [`derive_state`] is TOTAL and PURE: a function of the account's row and the leader's stamp, the
//! only derivation of what an account's state is. It reads four facts of the row and keeps what no
//! other column can say:
//!
//! - `period_until` and `ban_until` (the lapse above, and the end of a ban's grace: `now >=
//!   ban_until` locks the account with the operator's hold);
//! - the stored `holds` that are FACTS this module does not derive and keeps: `Operator` (set by an
//!   operator's `Lock`; a finished ban adds it too, DRIFT X-DELTA-W1S9D-10), `LockdownPending` and
//!   `Moving` (other units'); `Unpaid` and the lapse's `Archived` are DERIVED and never kept, so a
//!   payment lifts exactly the lapse;
//! - the stored `state` where it is a fact: `Archived` (an operator's archive mark: the live copy
//!   may be gone, so nothing but an operator's release leaves it) and `Deleting` (the cool-off of
//!   section 5.17: only a cancel, a ban's end or the purge leaves it). A deletion that carries an
//!   archive mark keeps the `Archived` hold: `Deleting` with that hold takes no read either (S9g
//!   reads the hold; DRIFT X-DELTA-W1S9D-14).
//!
//! The rows it returns satisfy, for every row and every stamp (S9D-16): `Writable` has no hold;
//! `ReadOnly` has a hold; `Locked` has the `Archived` or the `Operator` hold; `derive_state` of a
//! row whose state and holds are its own derivation is the same derivation. A finished ban beats a
//! deletion (DRIFT X-DELTA-W1S9D-8): the account is locked, and the owner asks again after an
//! unban.
//!
//! # The tick
//!
//! The stored state is what the credential checks of S9b and S9g read, so it must not lag: every
//! write of an account row runs [`settle`] on it, and the tick ([`sweep_accounts`]) settles the
//! accounts whose next step is due. `reg_account.step_due` is the day start on which an account's
//! stored state first can be out of date: the first day on which a lapse boundary, or the end of a
//! ban, falls (DRIFT X-DELTA-W1S9D-12); the store lists the accounts with `step_due <= now`, oldest
//! first (`RegistryRead::accounts_step_due`). At the first second of a boundary day the derived
//! state can still equal the stored one (the lapse begins one second after `P + 14 days`): such an
//! account is listed and left as it is until the second that changes it.
//!
//! Nothing here deletes anything (section 6.10 V7: "an active user's data is never deleted by
//! policy"): the steps are a state and a log line each.

use azlin_contract::ReadOnlyWhy;
use azlin_keys::Span;
use azlin_regbase::{AccountId, DayStart, LeaderTime, SmallText};

use super::held::noted;
use super::{ban, delete};
use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::rows::{AccountRow, AccountState, Holds, LogAction, LogActor, LogLine};
use crate::store::{Change, PageLimit, RegistryRead};

/// After its period ends an account stays writable this long: 14 days (the contract's
/// `WRITABLE_GRACE_SECS`).
///
/// Implements planning/architecture.md section 6.10 V7 and the contract's unpaid timeline.
///
/// Caller: `derive_state`, `notices`, the S9D-06 table (which also compares it with the contract's
/// constant).
pub const WRITABLE_GRACE: Span = Span::days(14);

/// A read-only account is kept this long for its files to be copied: 90 days (the contract's
/// `READ_ONLY_SECS`).
///
/// Caller: the S9D-06 table (which checks `WRITABLE_GRACE + READ_ONLY_SPAN == LOCK_AFTER`).
pub const READ_ONLY_SPAN: Span = Span::days(90);

/// An unpaid account is locked this long after its period ends: 104 days (the contract's
/// `LOCK_AFTER_SECS`: the grace and the read-only time).
///
/// Caller: `derive_state`, `notices`.
pub const LOCK_AFTER: Span = Span::days(104);

/// The most accounts one pass of the tick reports as due for purge. A deletion whose cool-off is
/// over stays listed until S46 purges it; a pass reads up to this many more due accounts than it may
/// step, so up to this many unpurged deletions cannot starve the steps of other accounts. A backlog
/// of more than this many unpurged deletions older than those steps would (the store's due list has
/// no cursor): S9i alerts on a long `purge_due` (DRIFT X-DELTA-W1S9D-12).
pub const PURGE_DUE_MAX: usize = 100;

// ---- the words of the log lines ---------------------------------------------------------------

/// The closed list of details of the log lines this module writes (`reg_account_log.detail` is "a
/// word of the writing unit's closed list": no amount, no currency, no payer, no free text: D37,
/// section 5.15 R1 and R3).
///
/// Implements planning/architecture.md section 5.15 (R1, R3) and D37.
///
/// Caller: every log line of `lifecycle`, `operator`, `delete`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Detail {
    /// No detail (the empty text).
    Plain,
    /// The paid period ran out (a read-only or locked step).
    Unpaid,
    /// A payment lifted the lapse.
    Paid,
    /// A ban's grace ended.
    BanEnded,
    /// A ban ended a deletion.
    Banned,
    /// The operator set a hold.
    Set,
    /// The operator cleared a hold.
    Cleared,
    /// The operator paused the account's public links.
    LinksOff,
    /// The operator switched the account's public links back on.
    LinksOn,
    /// The operator marked the account archived.
    Marked,
    /// The operator released the archive mark.
    Released,
    /// The operator closed the account for everybody.
    Closed,
    /// The operator opened it again.
    Reopened,
    /// The operator blocked one link of the account.
    LinkBlocked,
    /// The operator let it open again.
    LinkUnblocked,
}

impl Detail {
    /// Every detail, in declaration order.
    pub const ALL: [Detail; 15] = [
        Detail::Plain,
        Detail::Unpaid,
        Detail::Paid,
        Detail::BanEnded,
        Detail::Banned,
        Detail::Set,
        Detail::Cleared,
        Detail::LinksOff,
        Detail::LinksOn,
        Detail::Marked,
        Detail::Released,
        Detail::Closed,
        Detail::Reopened,
        Detail::LinkBlocked,
        Detail::LinkUnblocked,
    ];

    /// The word of the detail: lower-case snake case, or the empty text for [`Detail::Plain`].
    pub const fn as_str(self) -> &'static str {
        match self {
            Detail::Plain => "",
            Detail::Unpaid => "unpaid",
            Detail::Paid => "paid",
            Detail::BanEnded => "ban_ended",
            Detail::Banned => "banned",
            Detail::Set => "set",
            Detail::Cleared => "cleared",
            Detail::LinksOff => "links_off",
            Detail::LinksOn => "links_on",
            Detail::Marked => "marked",
            Detail::Released => "released",
            Detail::Closed => "closed",
            Detail::Reopened => "reopened",
            Detail::LinkBlocked => "link_blocked",
            Detail::LinkUnblocked => "link_unblocked",
        }
    }
}

/// One line of an account's log: the day of the leader's stamp, what happened, who (`None`: not
/// recorded), and the detail's word.
///
/// A detail that is not a valid text is a broken invariant, never a silent empty line.
///
/// Caller: the apply functions of this module.
pub(crate) fn log_line(
    account: AccountId,
    now: LeaderTime,
    action: LogAction,
    by: Option<LogActor>,
    detail: Detail,
) -> Result<LogLine, ApplyError> {
    let detail = SmallText::new(detail.as_str()).map_err(|_| Invariant::new("log_detail"))?;
    Ok(LogLine {
        account,
        at: DayStart::of(now),
        action,
        by,
        detail,
    })
}

// ---- the derivation ---------------------------------------------------------------------------

/// Where an account stands: the state, and the reasons it takes no writes.
///
/// Implements planning/architecture.md section 5.3 (`state`).
///
/// Caller: `derive_state`, `settle`; S9b and S9g read the stored result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Derived {
    /// The state.
    pub state: AccountState,
    /// The reasons the account takes no writes.
    pub holds: Holds,
}

/// How far an account has lapsed: current, read-only, or locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Lapse {
    /// Not past the grace.
    Current,
    /// Past the grace, within the read-only time.
    ReadOnly,
    /// Past the read-only time.
    Locked,
}

/// The lapse of a period at `now` (the table of the module documentation).
fn lapse_at(period: Option<DayStart>, now: LeaderTime) -> Lapse {
    let Some(period) = period else {
        return Lapse::Current;
    };
    if let Some(locked_from) = period.plus_days(LOCK_AFTER) {
        if now > locked_from.start() {
            return Lapse::Locked;
        }
    }
    if let Some(read_only_from) = period.plus_days(WRITABLE_GRACE) {
        if now > read_only_from.start() {
            return Lapse::ReadOnly;
        }
    }
    Lapse::Current
}

/// `holds` plus `why`. `ReadOnlyWhy::Unknown` is no hold, so adding it changes nothing; this module
/// never adds it.
pub(crate) fn plus(holds: Holds, why: ReadOnlyWhy) -> Holds {
    holds.with(why).unwrap_or(holds)
}

/// The holds this module keeps as facts and never derives: the operator's, a pending lockdown's,
/// a move's and a closing's.
pub(crate) fn kept(holds: Holds) -> Holds {
    let mut out = Holds::empty();
    for why in [
        ReadOnlyWhy::Operator,
        ReadOnlyWhy::LockdownPending,
        ReadOnlyWhy::Moving,
        ReadOnlyWhy::Closing,
    ] {
        if holds.contains(why) {
            out = plus(out, why);
        }
    }
    out
}

/// Whether the account carries an operator's archive mark: its state is `Archived`, or it is being
/// deleted and the `Archived` hold was carried through (DRIFT X-DELTA-W1S9D-14).
fn marked(row: &AccountRow) -> bool {
    row.state == AccountState::Archived
        || (row.state == AccountState::Deleting && row.holds.contains(ReadOnlyWhy::Archived))
}

/// The state of an account at the leader's stamp `now`, and the reasons it takes no writes: a total,
/// pure function of the row (see the module documentation for the rules and the invariants the
/// result keeps).
///
/// Implements planning/architecture.md section 5.3 (`state`, `ban_until`), section 5.17 (deleting)
/// and section 6.10 V7.
///
/// Caller: `settle`, `operator::apply_operator` (`ArchiveMark`), the checks of S9b and S9g (through
/// the stored state the tick keeps equal to it).
pub fn derive_state(a: &AccountRow, now: LeaderTime) -> Derived {
    let ban_over = ban::is_over(a.ban_until, now);
    let archive_mark = marked(a);
    let mut holds = kept(a.holds);
    if archive_mark {
        holds = plus(holds, ReadOnlyWhy::Archived);
    }
    if ban_over {
        holds = plus(holds, ReadOnlyWhy::Operator);
    }
    // a deletion's cool-off: it reads and cannot write; a finished ban takes the account from it
    if a.state == AccountState::Deleting && !ban_over {
        return Derived {
            state: AccountState::Deleting,
            holds,
        };
    }
    // the operator's archive mark outranks the lapse: it leaves only by the operator's release
    if archive_mark {
        return Derived {
            state: AccountState::Archived,
            holds,
        };
    }
    let lapse = lapse_at(a.period_until, now);
    match lapse {
        Lapse::Current => {}
        Lapse::ReadOnly => holds = plus(holds, ReadOnlyWhy::Unpaid),
        Lapse::Locked => holds = plus(holds, ReadOnlyWhy::Archived),
    }
    let state = if ban_over || lapse == Lapse::Locked {
        AccountState::Locked
    } else if holds.is_empty() {
        AccountState::Writable
    } else {
        AccountState::ReadOnly
    };
    Derived { state, holds }
}

/// The day start on which the stored state of `row` can first be out of date, or `None` when no
/// time-driven step is ahead: the next lapse boundary (not for an archive mark, which the lapse does
/// not move) or the end of a ban.
fn next_step_due(row: &AccountRow, now: LeaderTime) -> Option<DayStart> {
    let lapse = if row.state == AccountState::Archived {
        None
    } else {
        next_lapse_step(row.period_until, now)
    };
    let ban_end = row.ban_until.filter(|until| now < until.start());
    match (lapse, ban_end) {
        (Some(lapse), Some(ban_end)) => Some(lapse.min(ban_end)),
        (Some(lapse), None) => Some(lapse),
        (None, ban_end) => ban_end,
    }
}

/// The day start of the next lapse boundary after `now`: the day of the first second a read-only
/// account's state differs (the grace's end), then the locked one's.
fn next_lapse_step(period: Option<DayStart>, now: LeaderTime) -> Option<DayStart> {
    let period = period?;
    let read_only_from = period.plus_days(WRITABLE_GRACE)?;
    if now <= read_only_from.start() {
        return Some(read_only_from);
    }
    let locked_from = period.plus_days(LOCK_AFTER)?;
    if now <= locked_from.start() {
        return Some(locked_from);
    }
    None
}

/// The row with its state and holds brought up to `now` ([`derive_state`]) and its next step set:
/// what every write of an account row stores, so the stored state never lags a boundary the writer
/// can see. A row being deleted keeps its `step_due` (the day the cool-off ends: the purge's).
///
/// Implements planning/architecture.md section 5.3 (`state`) and DRIFT X-DELTA-W1S9A-5
/// (`step_due`).
///
/// Caller: `entitlement::apply_entitlement`, `operator::apply_operator`, `delete::apply_delete`,
/// `sweep_accounts`; the other units that write an account row (S9c's lockdown hold) run it too.
pub fn settle(a: &AccountRow, now: LeaderTime) -> AccountRow {
    let derived = derive_state(a, now);
    let mut row = a.clone();
    row.state = derived.state;
    row.holds = derived.holds;
    if derived.state != AccountState::Deleting {
        row.step_due = next_step_due(&row, now);
    }
    row
}

// ---- the log lines of a step ------------------------------------------------------------------

/// A row's lapse, as its holds show it: the `Archived` hold is a lock (the lapse's and an archive
/// mark's alike, carried through a deletion too), the `Unpaid` hold is read-only.
fn lapse_of_row(row: &AccountRow) -> Lapse {
    if row.holds.contains(ReadOnlyWhy::Archived) {
        Lapse::Locked
    } else if row.holds.contains(ReadOnlyWhy::Unpaid) {
        Lapse::ReadOnly
    } else {
        Lapse::Current
    }
}

/// The lines the step of a stored row from `before` to `after` earns (both settled at `now`): a
/// `read_only` or `locked` line when the lapse deepened, an `unlocked` line when it was lifted (a
/// payment), a `ban_locked` line when a ban's end locked the account.
///
/// DRIFT X-DELTA-W1S9D-19: an account that was held by an operator's lock when its ban ended gets
/// the `ban_locked` line only when the state moved to locked.
///
/// Caller: `sweep_accounts`, `entitlement::apply_entitlement`, `operator::apply_operator`.
pub(crate) fn step_lines(
    before: &AccountRow,
    after: &AccountRow,
    now: LeaderTime,
    by: LogActor,
) -> Result<Vec<LogLine>, ApplyError> {
    let mut lines = Vec::new();
    let was = lapse_of_row(before);
    let is = lapse_of_row(after);
    if is > was {
        let action = if is == Lapse::Locked {
            LogAction::Locked
        } else {
            LogAction::ReadOnly
        };
        lines.push(log_line(
            after.account,
            now,
            action,
            Some(by),
            Detail::Unpaid,
        )?);
    } else if is < was {
        lines.push(log_line(
            after.account,
            now,
            LogAction::Unlocked,
            Some(by),
            Detail::Paid,
        )?);
    }
    let newly_held = !before.holds.contains(ReadOnlyWhy::Operator);
    let newly_locked = before.state != AccountState::Locked && after.state == AccountState::Locked;
    if ban::is_over(after.ban_until, now) && (newly_held || newly_locked) {
        lines.push(log_line(
            after.account,
            now,
            LogAction::BanLocked,
            Some(by),
            Detail::BanEnded,
        )?);
    }
    Ok(lines)
}

// ---- the tick ---------------------------------------------------------------------------------

/// What one pass of the tick did: how many accounts it stepped, and the accounts whose deletion's
/// cool-off is over and that wait for S46's purge.
///
/// Implements planning/architecture.md section 5.17 steps 2 and 3 ("then the metadata group purges
/// it").
///
/// Caller: `sweep_accounts`; S9i's tick hands `purge_due` to S46 (the purge), the stats to azctl.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSweep {
    /// How many accounts the pass wrote.
    pub stepped: u32,
    /// The accounts whose cool-off is over, oldest due first (at most [`PURGE_DUE_MAX`]); the pass
    /// changes nothing about them.
    pub purge_due: Vec<AccountId>,
}

/// One bounded pass of the tick over the accounts whose next step is due at the leader's stamp:
/// each is brought up to date ([`settle`]) with one row write and the line of its step, at most
/// `limit` per pass, oldest due first (ties by account id); an account already in its derived state
/// is not rewritten; an account being deleted whose cool-off is over is only listed.
///
/// A pass over the same stamp, committed, changes nothing the second time. The pass reads at most
/// `limit` plus [`PURGE_DUE_MAX`] accounts (a page of the store, never more than `PAGE_MAX`). A
/// failed read is an error, never an account that is not there.
///
/// Implements planning/architecture.md section 4.1 flows ("a period ends unpaid, a downgrade") and
/// section 5.17.
///
/// Caller: S9i's tick (`dispatch/tick.rs`), which commits the changes and hands `purge_due` on.
pub fn sweep_accounts(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    limit: PageLimit,
) -> Result<Applied<AccountSweep>, ApplyError> {
    let scan = PageLimit::new(limit.get().saturating_add(PURGE_DUE_MAX))?;
    let due = view.accounts_step_due(ctx.now, scan)?;
    let mut changes: Vec<Change> = Vec::new();
    let mut stepped: usize = 0;
    let mut purge_due: Vec<AccountId> = Vec::new();
    for id in due {
        if stepped >= limit.get() && purge_due.len() >= PURGE_DUE_MAX {
            break;
        }
        let Some(row) = view.account(&id)? else {
            // an index that names an account with no row is damage, not an account that is gone
            return Err(ApplyError::Store(StoreError::Corrupt(
                "a due account has no row",
            )));
        };
        if delete::purge_is_due(&row, ctx.now) {
            if purge_due.len() < PURGE_DUE_MAX {
                purge_due.push(id);
            }
            continue;
        }
        if stepped >= limit.get() {
            continue;
        }
        let settled = settle(&row, ctx.now);
        if settled == row {
            // due by the day, not yet by the second: the boundary day's first second
            continue;
        }
        let settled = noted(view, settled)?;
        let lines = step_lines(&row, &settled, ctx.now, LogActor::System)?;
        stepped = stepped.saturating_add(1);
        changes.push(Change::PutAccount(settled));
        changes.extend(lines.into_iter().map(Change::AppendLog));
    }
    let stepped =
        u32::try_from(stepped).map_err(|_| ApplyError::Invariant(Invariant::new("sweep_count")))?;
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountSweep { stepped, purge_due },
    })
}
