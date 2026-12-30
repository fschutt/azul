//! Deleting an account on request: the state facts of the cool-off (planning/architecture.md section
//! 5.17 "Deleting an account on request" steps 1 to 3; build unit S9, lane W1-S9d).
//!
//! The steps of section 5.17 and who does them:
//!
//! 1. the owner (a business: the admin quorum) signs `account_delete` in the team log: S46 verifies
//!    the signed entry and hands this module [`DeleteFacts::Requested`];
//! 2. the account goes to `deleting` for [`DELETE_COOLOFF`]: it reads but cannot write, every member
//!    and admin is told (the team log's notice, S46), and the owner can cancel
//!    ([`DeleteFacts::Cancelled`]): THIS MODULE;
//! 3. then the metadata group purges it: `sweep_accounts` lists the account in `purge_due` once the
//!    cool-off is over and changes NOTHING else; the purge is S46's;
//! 4. the registry rows go (S46), and the rest of the steps are S46's and S43's.
//!
//! The rules this module adds, each a drift row (X-DELTA-W1S9D-8, -11, -14, -18):
//!
//! - the cool-off is never shorter than 14 times 24 hours: the registry keeps days, so the day the
//!   purge is due is the first day start at or after the request's stamp plus [`DELETE_COOLOFF`];
//! - a request on an account that carries a ban is refused (a ban holds the account), and a ban set
//!   on an account being deleted ends the deletion; a payment, an entitlement or a lapse never does;
//! - an account the operator marked archived keeps its mark through a deletion (the `Archived` hold
//!   is carried): a cancel does not bring a locked account with no live copy back as writable, and
//!   the account takes no read while it is being deleted (the hold says so; S9g reads it);
//! - a cancel is accepted until the purge happens, also after the cool-off (a cancel only ever keeps
//!   data);
//! - `entry_hash` of the facts names the team-log entry; no column holds it (the log's detail is a
//!   closed word), so it is S46's journal's, not the registry's.

use azlin_contract::ReadOnlyWhy;
use azlin_keys::Span;
use azlin_regbase::{AccountId, DayStart, LeaderTime};

use super::held::noted;
use super::lifecycle::{kept, log_line, plus, settle, Detail};
use super::refusal::{
    refused, unchanged, AccountOutcome, AccountRefusal, AccountReply, AccountWrite,
};
use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant};
use crate::rows::{AccountRow, AccountState, Holds, LogAction};
use crate::store::{Change, RegistryRead};

/// The cool-off between the request and the purge: 14 days.
///
/// Implements planning/architecture.md section 5.17 step 2 ("for a 14-day cool-off").
///
/// Caller: `purge_day`.
pub const DELETE_COOLOFF: Span = Span::days(14);

/// What S46 hands over after it verified the signed `account_delete` entry of the team log: the
/// account, and the hash of the entry (S46's journal key; this module does not store it).
///
/// Implements planning/architecture.md section 5.17 steps 1 and 2.
///
/// Seam: constructed by S46's glue (COMMON-W1R R5: a facts type of an iso crate is built by the glue
/// of the unit that owns the signed entry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteFacts {
    /// The owner asked for the account to be deleted.
    Requested {
        /// The account.
        account: AccountId,
        /// The hash of the team-log entry that asked.
        entry_hash: [u8; 32],
    },
    /// The owner took the request back.
    Cancelled {
        /// The account.
        account: AccountId,
        /// The hash of the team-log entry that cancelled.
        entry_hash: [u8; 32],
    },
}

/// The day the purge of a deletion requested at `now` is due: the first day start at or after
/// `now` plus [`DELETE_COOLOFF`], so the owner always has the whole cool-off. `None` when the sum
/// overflows.
///
/// Implements planning/architecture.md section 5.17 step 2 and DRIFT X-DELTA-W1S9D-11.
///
/// Caller: `apply_delete`.
pub fn purge_day(now: LeaderTime) -> Option<DayStart> {
    let end = now.checked_add(DELETE_COOLOFF)?;
    let day = DayStart::of(end);
    if day.start() == end {
        Some(day)
    } else {
        day.next()
    }
}

/// Whether the purge of an account is due at `now`: it is being deleted, carries no ban (a ban holds
/// the account) and its cool-off's end (its `step_due`) has been reached.
///
/// Implements planning/architecture.md section 5.17 step 3.
///
/// Caller: `lifecycle::sweep_accounts`; S46 checks it again before it purges.
pub fn purge_is_due(row: &AccountRow, now: LeaderTime) -> bool {
    row.state == AccountState::Deleting
        && row.ban_until.is_none()
        && row.step_due.is_some_and(|day| day.start() <= now)
}

/// The holds a deletion carries from the row it starts from: the facts the lifecycle keeps, and the
/// `Archived` hold of an operator's archive mark (the lapse's own holds are derived again after a
/// cancel and are not carried).
fn carried(row: &AccountRow) -> Holds {
    let holds = kept(row.holds);
    if row.state == AccountState::Archived {
        plus(holds, ReadOnlyWhy::Archived)
    } else {
        holds
    }
}

/// The row of an account that stops being deleted, not yet settled: the archive mark comes back as
/// the state it was, the rest is derived again.
///
/// Caller: `apply_delete` (a cancel), `ban::banned` (a ban ends the deletion).
pub(crate) fn leave_deleting(row: &AccountRow) -> AccountRow {
    let mut edited = row.clone();
    edited.state = if row.holds.contains(ReadOnlyWhy::Archived) {
        AccountState::Archived
    } else {
        AccountState::Writable
    };
    edited.step_due = None;
    edited
}

/// Applies the facts of a deletion: a request moves the account to `deleting` and sets the day its
/// purge is due; a cancel brings it back to the state it derives. A request on an account that is
/// being deleted is a repeat and changes nothing; a cancel of an account that is not being deleted
/// is `Conflict(not_deleting)`.
///
/// Implements planning/architecture.md section 5.17 steps 1 to 3.
///
/// Caller: S46's glue (`account_delete` in the team log, after it verified the entry); S9i's
/// dispatcher.
pub fn apply_delete(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    f: &DeleteFacts,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    match f {
        DeleteFacts::Requested { account, .. } => request(view, ctx, account),
        DeleteFacts::Cancelled { account, .. } => cancel(view, ctx, account),
    }
}

/// A request for the account to be deleted.
fn request(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let Some(row) = view.account(account)? else {
        return Ok(refused(AccountRefusal::NoSuchAccount));
    };
    if row.state == AccountState::Deleting {
        return Ok(unchanged(&row));
    }
    if row.ban_until.is_some() {
        return Ok(refused(AccountRefusal::AccountBanned));
    }
    let Some(purge) = purge_day(ctx.now) else {
        return Err(ApplyError::Invariant(Invariant::new("purge_day")));
    };
    let mut edited = row.clone();
    edited.holds = carried(&row);
    edited.state = AccountState::Deleting;
    edited.step_due = Some(purge);
    let after = noted(view, settle(&edited, ctx.now))?;
    let line = log_line(
        *account,
        ctx.now,
        LogAction::DeleteRequested,
        None,
        Detail::Plain,
    )?;
    let reply = AccountReply::of(&after, AccountWrite::Updated);
    Ok(Applied {
        changes: vec![Change::PutAccount(after), Change::AppendLog(line)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountOutcome::Done(reply),
    })
}

/// A cancel of the request.
fn cancel(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let Some(row) = view.account(account)? else {
        return Ok(refused(AccountRefusal::NoSuchAccount));
    };
    if row.state != AccountState::Deleting {
        return Ok(refused(AccountRefusal::NotDeleting));
    }
    let after = noted(view, settle(&leave_deleting(&row), ctx.now))?;
    // the lapse is not logged here: it did not step, the deletion had set it aside (the notices read
    // the period, not the log)
    let line = log_line(
        *account,
        ctx.now,
        LogAction::DeleteCancelled,
        None,
        Detail::Plain,
    )?;
    let reply = AccountReply::of(&after, AccountWrite::Updated);
    Ok(Applied {
        changes: vec![Change::PutAccount(after), Change::AppendLog(line)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountOutcome::Done(reply),
    })
}
