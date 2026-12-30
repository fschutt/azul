//! The operator's rows: lock, unlock, ban, unban, public links, the archive mark (planning/
//! architecture.md section 4.1 "operator rows that take access away are signed too", section 1.2 rule
//! 7 "authority is a signature, never a row"; COMMANDS2 section 12; build unit S9, lane W1-S9d).
//!
//! Link blocks, takedowns, bans, legal holds and operator-wide revocations carry the operator key's
//! signature, and nodes ignore unsigned ones: a Turso insider or a leaked AzCtl token can neither
//! lock an account nor lift a ban. [`apply_operator`] verifies the row through the seam
//! [`OperatorVerifier`] and applies it to the account's row; a row is ordered by a per-account
//! sequence number (`reg_account.operator_seq`), so a REPLAYED old row changes nothing: a `Ban` that
//! an `Unban` followed is never applied again.
//!
//! The seven actions (the same seven as S45d's `AccountAction`; the mapping is the glue's):
//!
//! | action | what it does to the account's row |
//! |---|---|
//! | `Lock` | the `Operator` hold: the account reads but cannot write |
//! | `Unlock` | takes that hold away (not a finished ban's lock: only `Unban` lifts a ban) |
//! | `Ban { until }` | `ban_until`: reads until the day, then locks (`ban`) |
//! | `Unban` | clears `ban_until`, and the lock a finished ban made |
//! | `LinksDisabled(b)` | `links_disabled`, nothing else |
//! | `ArchiveMark` | state `Archived`, from a locked account only |
//! | `ArchiveRelease` | takes the archive mark away: the account derives its state again |
//!
//! A row changes the account's own columns and then the account is SETTLED (`lifecycle::settle`): the
//! state, the holds and the next step follow the facts. A row that would change nothing (a `Lock` on
//! a locked account, an `Unban` with no ban) and one that is refused (an `ArchiveMark` on an account
//! that is not locked) leave their sequence number and nothing else (DRIFT X-DELTA-W1S9D-15).
//!
//! The order of the checks: the signature (a row that does not verify says nothing about which
//! accounts exist), the account, the sequence number, then the action's own rules.

use azlin_contract::ReadOnlyWhy;
use azlin_regbase::{AccountId, AnchorSet, DayStart, LeaderTime, SignedBytes};

use super::ban;
use super::held::noted;
use super::lifecycle::{derive_state, log_line, plus, settle, step_lines, Detail};
use super::refusal::{refused, stale, AccountOutcome, AccountRefusal, AccountReply, AccountWrite};
use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::rows::{AccountRow, AccountState, LogAction, LogActor};
use crate::store::{Change, RegistryRead};

/// What the operator does to an account (COMMANDS2 section 12: `lock`, `unlock`, `ban`, `unban`,
/// `archive`; and the public links the reports of five devices paused, section 3.9).
///
/// Implements planning/architecture.md section 4.1 and COMMANDS2 section 12.
///
/// Seam: constructed by the S45-INT-5 glue from S45d's `AccountAction`, the same seven variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorAction {
    /// The account reads but cannot write.
    Lock,
    /// Takes the operator's lock away.
    Unlock,
    /// Its links stop at once, it reads (never writes) until the day, then it locks.
    Ban {
        /// The day the grace ends.
        until: DayStart,
    },
    /// Lifts the ban.
    Unban,
    /// Pauses (`true`) or switches back on (`false`) the account's public links.
    LinksDisabled(bool),
    /// Marks a locked account archived: its live copy may be moved to offline storage.
    ArchiveMark,
    /// Takes the archive mark away.
    ArchiveRelease,
}

/// What an operator row says, once its signature is verified: the account, the action, the
/// account's sequence number and the day the operator signed it.
///
/// Implements planning/architecture.md section 4.1 (DRIFT D-8 of the brief: the sequence number is
/// the anti-replay field the plan does not name).
///
/// Seam: constructed by the S45-INT-5 glue from S45d's verified `AccountRow` of `azlin-oprows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperatorFacts {
    /// The account the row is about.
    pub account: AccountId,
    /// What the operator does.
    pub action: OperatorAction,
    /// The account's sequence number of the row: it must be higher than the account's
    /// `operator_seq` to apply, so numbers start at 1.
    pub seq: u64,
    /// The day the operator signed the row (carried for the glue and azctl; DRIFT X-DELTA-W1S9D-15:
    /// no rule here reads it).
    pub signed_at: DayStart,
}

/// Why an operator row did not verify: the verifier's answer; the apply turns every one into
/// `forbidden`, `bad_operator_row`.
///
/// Seam: constructed by the S45-INT-5 glue from the verification of `azlin-keycert`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OperatorError {
    /// The bytes do not decode as an operator row.
    #[error("the operator row does not decode")]
    Malformed,
    /// The signing key is not an operator key of the anchors.
    #[error("the signing key is not an operator key of the anchors")]
    UnknownKey,
    /// No window of the signing key covers the leader's stamp.
    #[error("no window of the operator key covers the leader's stamp")]
    KeyWindow,
    /// The signing key is revoked.
    #[error("the operator key is revoked")]
    KeyRevoked,
    /// The signature does not verify.
    #[error("the signature does not verify")]
    BadSignature,
}

/// The seam that verifies a signed operator row against the group's anchors at the leader's stamp.
///
/// The implementation must not keep a verdict between calls, must use no clock but `now`, and must
/// not read the anchors from anywhere but its argument (X-D-08: every voter reaches the same
/// verdict).
///
/// Implements planning/architecture.md section 4.1 and section 1.2 rule 7.
///
/// Seam: implemented by the S45-INT-5 glue over `azlin-oprows` and `azlin-keycert`; the tests of
/// this module use a double.
pub trait OperatorVerifier {
    /// The facts of `signed`, or the reason it does not verify.
    fn verify(
        &self,
        signed: &SignedBytes,
        anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError>;
}

/// The command that carries a signed operator row to the metadata group (the verb `operator_row_put`,
/// X-D-03).
///
/// Implements planning/architecture.md section 4.1.
///
/// Caller: S9i's dispatcher (`Command::OperatorRow`); the leader's replay of signed `ctl` rows
/// (S45).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperatorRowCmd {
    /// The signed row, verbatim.
    pub signed: SignedBytes,
}

/// What an action does: the account's row after it (not yet settled) and the lines it earns.
struct Edit {
    /// The edited row.
    row: AccountRow,
    /// The lines of the action itself.
    lines: Vec<(LogAction, Detail)>,
}

/// `Lock`: the operator's hold, unless it is set.
fn lock(row: &AccountRow) -> Option<Edit> {
    if row.holds.contains(ReadOnlyWhy::Operator) {
        return None;
    }
    let mut edited = row.clone();
    edited.holds = plus(row.holds, ReadOnlyWhy::Operator);
    Some(Edit {
        row: edited,
        lines: vec![(LogAction::OperatorHold, Detail::Set)],
    })
}

/// `Unlock`: the operator's hold away, unless it is not set or a finished ban holds the account (only
/// an unban lifts a ban).
fn unlock(row: &AccountRow, now: LeaderTime) -> Option<Edit> {
    if !row.holds.contains(ReadOnlyWhy::Operator) || ban::is_over(row.ban_until, now) {
        return None;
    }
    let mut edited = row.clone();
    edited.holds = row.holds.without(ReadOnlyWhy::Operator);
    Some(Edit {
        row: edited,
        lines: vec![(LogAction::OperatorHold, Detail::Cleared)],
    })
}

/// `LinksDisabled`: the column, unless it already says so.
fn links(row: &AccountRow, disabled: bool) -> Option<Edit> {
    if row.links_disabled == disabled {
        return None;
    }
    let mut edited = row.clone();
    edited.links_disabled = disabled;
    let detail = if disabled {
        Detail::LinksOff
    } else {
        Detail::LinksOn
    };
    Some(Edit {
        row: edited,
        lines: vec![(LogAction::OperatorHold, detail)],
    })
}

/// `Ban`: `ban_until` (the rules of `ban::banned`), and a line for the deletion the ban ended.
fn ban_edit(
    row: &AccountRow,
    until: DayStart,
    now: LeaderTime,
) -> Result<Option<Edit>, AccountRefusal> {
    let Some(edited) = ban::banned(row, until, now)? else {
        return Ok(None);
    };
    let mut lines = vec![(LogAction::Ban, Detail::Plain)];
    if row.state == AccountState::Deleting {
        lines.push((LogAction::DeleteCancelled, Detail::Banned));
    }
    Ok(Some(Edit { row: edited, lines }))
}

/// `Unban`: the rules of `ban::unbanned`.
fn unban(row: &AccountRow, now: LeaderTime) -> Option<Edit> {
    ban::unbanned(row, now).map(|edited| Edit {
        row: edited,
        lines: vec![(LogAction::Unban, Detail::Plain)],
    })
}

/// `ArchiveMark`: from a locked account only (the state it derives at the leader's stamp, which is
/// what the account IS even when the tick has not written it yet); an account that is archived
/// already is a repeat.
fn archive_mark(row: &AccountRow, now: LeaderTime) -> Result<Option<Edit>, AccountRefusal> {
    if row.state == AccountState::Archived {
        return Ok(None);
    }
    if derive_state(row, now).state != AccountState::Locked {
        return Err(AccountRefusal::NotLocked);
    }
    let mut edited = row.clone();
    edited.state = AccountState::Archived;
    Ok(Some(Edit {
        row: edited,
        lines: vec![(LogAction::Archived, Detail::Marked)],
    }))
}

/// `ArchiveRelease`: the mark away (the account derives its state again); an account with no mark is
/// a repeat. The mark of an account that is being deleted is the `Archived` hold it carries.
fn archive_release(row: &AccountRow) -> Option<Edit> {
    let mut edited = row.clone();
    match row.state {
        AccountState::Archived => edited.state = AccountState::Writable,
        AccountState::Deleting if row.holds.contains(ReadOnlyWhy::Archived) => {
            edited.holds = row.holds.without(ReadOnlyWhy::Archived);
        }
        _ => return None,
    }
    Some(Edit {
        row: edited,
        lines: vec![(LogAction::ArchiveRestored, Detail::Released)],
    })
}

/// The edit an action makes to a row: `Ok(None)` when it changes nothing, a refusal when its own
/// rules say no.
fn edit_for(
    row: &AccountRow,
    action: OperatorAction,
    now: LeaderTime,
) -> Result<Option<Edit>, AccountRefusal> {
    match action {
        OperatorAction::Lock => Ok(lock(row)),
        OperatorAction::Unlock => Ok(unlock(row, now)),
        OperatorAction::Ban { until } => ban_edit(row, until, now),
        OperatorAction::Unban => Ok(unban(row, now)),
        OperatorAction::LinksDisabled(disabled) => Ok(links(row, disabled)),
        OperatorAction::ArchiveMark => archive_mark(row, now),
        OperatorAction::ArchiveRelease => Ok(archive_release(row)),
    }
}

/// What a signed row leaves that changes nothing or is refused: its number.
///
/// *Example:* row 7 archives an account, and is refused because the account is not locked. A year later
/// nobody pays for the account, and it is locked. Somebody sends row 7 again. If the account did not know
/// the number, it would be archived then.
fn only_heard(row: &AccountRow, seq: u64, reply: AccountOutcome) -> Applied<AccountOutcome> {
    let heard = AccountRow {
        operator_seq: seq,
        ..row.clone()
    };
    Applied {
        changes: vec![Change::PutAccount(heard)],
        events: Vec::new(),
        effects: Vec::new(),
        reply,
    }
}

/// Applies a signed operator row to the account's row (see the module documentation).
///
/// A row that does not verify is `Forbidden(bad_operator_row)` and changes nothing; a row for an
/// account that does not exist is `NotFound`; a row whose sequence number is not higher than the
/// account's `operator_seq` is `Stale { current }` and changes nothing (a replay); a row whose action
/// would change nothing or is refused leaves its number (`only_heard`); otherwise the account's row is written with
/// the new sequence number, settled, together with the lines of the action and of the steps it
/// caused. It emits no event and no effect.
///
/// Implements planning/architecture.md section 4.1 and section 1.2 rule 7; DRIFT D-8 of the brief.
///
/// Caller: S9i's dispatcher (`operator_row_put`), the leader's replay of signed `ctl` rows (S45).
pub fn apply_operator<V>(
    view: &impl RegistryRead,
    ver: &V,
    ctx: &ApplyCtx,
    cmd: &OperatorRowCmd,
) -> Result<Applied<AccountOutcome>, ApplyError>
where
    V: OperatorVerifier + ?Sized,
{
    let anchors = view.anchors()?;
    let facts = match ver.verify(&cmd.signed, &anchors, ctx.now) {
        Ok(facts) => facts,
        Err(_) => return Ok(refused(AccountRefusal::BadOperatorRow)),
    };
    let Some(row) = view.account(&facts.account)? else {
        return Ok(refused(AccountRefusal::NoSuchAccount));
    };
    if facts.seq <= row.operator_seq {
        return Ok(stale(row.operator_seq));
    }
    let edit = match edit_for(&row, facts.action, ctx.now) {
        Ok(Some(edit)) => edit,
        Ok(None) => {
            let reply = AccountReply::of(&row, AccountWrite::Unchanged);
            return Ok(only_heard(&row, facts.seq, AccountOutcome::Done(reply)));
        }
        Err(refusal) => {
            let reply = AccountOutcome::Refused(refusal);
            return Ok(only_heard(&row, facts.seq, reply));
        }
    };
    let mut edited = edit.row;
    edited.operator_seq = facts.seq;
    let after = noted(view, settle(&edited, ctx.now))?;
    let mut changes = vec![Change::PutAccount(after.clone())];
    // a deletion in progress sets the lapse aside: a row that leaves it as it is logs no lapse step
    if row.state != AccountState::Deleting || after.state != AccountState::Deleting {
        changes.extend(
            step_lines(&row, &after, ctx.now, LogActor::Operator)?
                .into_iter()
                .map(Change::AppendLog),
        );
    }
    for (action, detail) in edit.lines {
        changes.push(Change::AppendLog(log_line(
            row.account,
            ctx.now,
            action,
            Some(LogActor::Operator),
            detail,
        )?));
    }
    let reply = AccountReply::of(&after, AccountWrite::Updated);
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountOutcome::Done(reply),
    })
}
