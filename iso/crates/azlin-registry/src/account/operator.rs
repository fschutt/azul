//! The operator's orders about an account: lock, unlock, ban, unban, close, reopen, public links, one link,
//! the archive mark, and an erased account that goes once more after a restore (planning/architecture.md section 4.1 "operator rows
//! that take access away are signed too", section 1.2 rule 7 "authority is a signature, never a row"; storage
//! protocol 8.10; COMMANDS2 section 12).
//!
//! Each order carries the signature of a map key that may sign orders. Whoever can write into the control
//! database, or has stolen a token of AzCtl, can neither lock an account nor lift a ban. [`apply_operator`]
//! checks the order through the seam [`OperatorVerifier`] and applies it to the account's row. The orders
//! about one account have numbers (`reg_account.operator_seq`), so an old order that is sent again changes
//! nothing: a `Ban` that an `Unban` followed is never applied again.
//!
//! The actions (`azlin-oprows` has the text that is signed):
//!
//! | action | what it does to the account's row |
//! |---|---|
//! | `Lock` | the `Operator` hold: the account reads but cannot write |
//! | `Unlock` | takes that hold away (not a finished ban's lock: only `Unban` lifts a ban) |
//! | `Ban { until }` | `ban_until`: reads until the day, then locks (`ban`) |
//! | `Unban` | clears `ban_until`, and the lock a finished ban made |
//! | `Door(Closed)` | `door`: no device, no app and no link reads or writes; only a way back opens |
//! | `Door(Open)` | takes that away: the state and the holds count again |
//! | `LinksDisabled(b)` | `links_disabled`, nothing else |
//! | `Link { link, is }` | the row beside this one link ([`crate::share_rows::BlockRow`]); the account's row keeps the number |
//! | `ArchiveMark` | state `Archived`: the account is closed. Only for one that is not paid for, or whose ban is over |
//! | `ArchiveRelease` | takes the archive mark away: the account derives its state again |
//! | `EraseAgain { day }` | the deletion of an erased account that came back with a restored copy begins again |
//!
//! A row changes the account's own columns and then the account is SETTLED (`lifecycle::settle`): the
//! state, the holds and the next step follow the facts. A row that would change nothing (a `Lock` on
//! a locked account, an `Unban` with no ban) and one that is refused (an `ArchiveMark` on an account
//! that somebody pays for) leave their sequence number and nothing else (DRIFT X-DELTA-W1S9D-15).
//!
//! `EraseAgain` settles no row: the account is closed from then on, and its rows go ([`crate::erase`]). It
//! counts only when the journal of deletions has a line for the account with the same day. So with this order
//! nobody, not even the operator, can erase an account that did not ask for it.
//!
//! The order of the checks: the signature (a row that does not verify says nothing about which
//! accounts exist), the account, the sequence number, then the action's own rules.

use azlin_cluster_map::keys::{key_trust, MapTrust};
use azlin_contract::ReadOnlyWhy;
use azlin_erasure::NotAgain;
use azlin_keys::Span;
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountId, DayStart, LeaderTime, SignedBytes};

use super::ban;
use super::entitlement::issued_too_late;
use super::held::noted;
use super::lifecycle::{derive_state, log_line, plus, settle, step_lines, Detail};
use super::refusal::{refused, stale, AccountOutcome, AccountRefusal, AccountReply, AccountWrite};
use crate::apply::{Applied, ApplyCtx};
use crate::dispatch::links::look::{under_id, UnderId};
use crate::erase::once_more;
use crate::error::{ApplyError, StoreError};
use crate::rows::{AccountDoor, AccountRow, AccountState, LogAction, LogActor};
use crate::share_rows::{block_of, BlockRow, LinkBlock, ShareFact, ShareRowOf};
use crate::store::{Change, RegistryRead};

/// How many new keys of a link the operator's order follows. Each new key gives the link a new id, and the maker can have changed it after
/// somebody has reported it. Behind so many the order is refused, and the operator turns all links of the account off.
const NEW_KEYS_MOST: usize = 10_000;

/// So far the number and the day of an order may lie ahead of the time of its entry. An order that is further ahead is refused, and its number is
/// not used up.
///
/// Example: somebody has the operator's map key for an hour and signs an order about Emil's account with the highest number that there is. If it
/// counted, every later order would be an old one, and nobody could unlock the account again.
pub const ORDER_AHEAD_MOST: Span = Span::days(1);

/// What the operator does to an account (COMMANDS2 section 12: `lock`, `unlock`, `ban`, `unban`,
/// `archive`; and the public links the reports of five devices paused, section 3.9).
///
/// Implements planning/architecture.md section 4.1 and COMMANDS2 section 12.
///
/// Seam: whoever implements [`OperatorVerifier`] makes it of `azlin_oprows::Does`, which has the same cases.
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
    /// Closes the account for everybody, or opens it again.
    Door(AccountDoor),
    /// Pauses (`true`) or switches back on (`false`) the account's public links.
    LinksDisabled(bool),
    /// Blocks one link that somebody has reported, or lets it open again.
    Link {
        /// The link, by the id in the address.
        link: PublicLinkId,
        /// What it is from now on.
        is: LinkBlock,
    },
    /// Marks an account archived that nobody pays for, or whose ban is over. It is closed then, and its live copy may be moved to
    /// offline storage. No date does this, only this order.
    ArchiveMark,
    /// Takes the archive mark away.
    ArchiveRelease,
    /// The account was erased, and a restored copy has brought it back: it goes once more.
    EraseAgain {
        /// The day in its line of the journal of deletions.
        day: DayStart,
    },
}

/// What an operator row says, once its signature is verified: the account, the action, the
/// account's sequence number and the day the operator signed it.
///
/// Implements planning/architecture.md section 4.1 (DRIFT D-8 of the brief: the sequence number is
/// the anti-replay field the plan does not name).
///
/// Seam: whoever implements [`OperatorVerifier`] makes it of an `azlin_oprows::AccountOrder` that he has checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperatorFacts {
    /// The account the row is about.
    pub account: AccountId,
    /// What the operator does.
    pub action: OperatorAction,
    /// The account's sequence number of the row: it must be higher than the account's
    /// `operator_seq` to apply, so numbers start at 1. The operator's program takes the second in which it signs, or one more than the
    /// highest number that it knows. See [`ORDER_AHEAD_MOST`].
    pub seq: u64,
    /// The day the operator signed the row. A ban is judged by it, and a day more than a day ahead is refused.
    pub signed_at: DayStart,
}

/// Why an operator row did not verify: the verifier's answer; the apply turns every one into
/// `forbidden`, `bad_operator_row`.
///
/// Seam: whoever implements [`OperatorVerifier`] or [`super::KeyRevocationVerifier`] makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OperatorError {
    /// The bytes do not decode as an operator row.
    #[error("the operator row does not decode")]
    Malformed,
    /// The registry knows no map key with this name that the root key vouches for, or it may sign no orders.
    #[error("the signing key is no map key that may sign orders")]
    UnknownKey,
    /// The time of the entry lies before or behind the days on which the key is good.
    #[error("the signing key is not good at this time")]
    KeyWindow,
    /// The signing key is revoked.
    #[error("the operator key is revoked")]
    KeyRevoked,
    /// The signature does not verify.
    #[error("the signature does not verify")]
    BadSignature,
}

/// The seam that checks a signed order of the operator.
///
/// `trust` has the map keys that the registry holds, as far as the root key of the cluster vouches for them.
/// Whoever implements this keeps no answer between two calls, uses no clock but `now`, and takes the keys from
/// nowhere but `trust`: every server of the group applies the order on its own, and all have to come to the
/// same rows.
///
/// Implements planning/architecture.md section 4.1 and section 1.2 rule 7.
///
/// Seam: azinit implements it over `azlin-oprows`; the tests of this module use a double.
pub trait OperatorVerifier {
    /// The facts of `signed`, or the reason it does not verify.
    fn verify(
        &self,
        signed: &SignedBytes,
        trust: &MapTrust,
        now: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError>;
}

/// The map keys that the registry holds, as far as the root key vouches for them. A group that has taken no map
/// yet knows no root key, so no order of the operator counts there.
///
/// Every server of the group reads the same rows, so all know the same keys, whatever the database of the maps
/// says to one of them.
pub(super) fn map_trust(view: &impl RegistryRead) -> Result<MapTrust, StoreError> {
    Ok(key_trust(view.issuer()?.as_ref(), &view.map_keys()?, &[]))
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

/// `Door`: the column, unless it already says so. Nothing is deleted, and no hold and no ban changes.
fn door(row: &AccountRow, door: AccountDoor) -> Option<Edit> {
    if row.door == door {
        return None;
    }
    let mut edited = row.clone();
    edited.door = door;
    let detail = match door {
        AccountDoor::Closed => Detail::Closed,
        AccountDoor::Open => Detail::Reopened,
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
    signed: DayStart,
    now: LeaderTime,
) -> Result<Option<Edit>, AccountRefusal> {
    let Some(edited) = ban::banned(row, until, signed, now)? else {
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

/// `ArchiveMark`: only for an account that is not paid for or whose ban is over, by what it derives at
/// the leader's stamp (which is what the account IS even when the tick has not written it yet). An
/// account that is archived already is a repeat.
///
/// Example: the operator mistypes the id and names Emil's account, for which Emil pays every month. The
/// order is refused, and Emil goes on working.
fn archive_mark(row: &AccountRow, now: LeaderTime) -> Result<Option<Edit>, AccountRefusal> {
    if row.state == AccountState::Archived {
        return Ok(None);
    }
    let is = derive_state(row, now);
    if is.state != AccountState::Locked && !is.holds.contains(ReadOnlyWhy::Unpaid) {
        return Err(AccountRefusal::StillPaid);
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

/// `EraseAgain`: the deletion begins once more ([`once_more`]).
///
/// The account leaves the list of those with a step to do, as at the first beginning: a deletion can wait for
/// years because of a legal hold.
fn erase_again(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    row: &AccountRow,
    seq: u64,
    day: DayStart,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let refused = |why| Ok(only_heard(row, seq, AccountOutcome::Refused(why)));
    let mut changes = match once_more(view, ctx.now, row.account, day) {
        Ok(changes) => changes,
        Err(NotAgain::UnderWay) => {
            let reply = AccountReply::of(row, AccountWrite::Unchanged);
            return Ok(only_heard(row, seq, AccountOutcome::Done(reply)));
        }
        Err(NotAgain::NotErased) => return refused(AccountRefusal::NotErased),
        Err(NotAgain::Banned) => return refused(AccountRefusal::AccountBanned),
        Err(NotAgain::Gone) => return refused(AccountRefusal::NoSuchAccount),
        Err(NotAgain::Store(why)) => return Err(ApplyError::Store(why)),
    };
    let after = AccountRow {
        operator_seq: seq,
        step_due: None,
        ..row.clone()
    };
    let reply = AccountReply::of(&after, AccountWrite::Updated);
    changes.push(Change::PutAccount(after));
    changes.push(Change::AppendLog(log_line(
        row.account,
        ctx.now,
        LogAction::DeleteRequested,
        Some(LogActor::Operator),
        Detail::Plain,
    )?));
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountOutcome::Done(reply),
    })
}

/// The link that shows today what `link` has shown. `None`: the account has no such link.
fn link_today(
    view: &impl RegistryRead,
    account: &AccountId,
    link: PublicLinkId,
) -> Result<Option<PublicLinkId>, StoreError> {
    let mut link = link;
    for _ in 0..NEW_KEYS_MOST {
        match under_id(view, account, &link)? {
            Some(UnderId::Link(_)) => return Ok(Some(link)),
            Some(UnderId::Replaced(old)) => link = old.to,
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// `Link`: the row beside the link. The other links of the account stay as they are.
///
/// Example: somebody reports a poster with a link. Before the operator reads it, the maker gives the link a new key, and so a new address. The
/// order names the old one, and the block falls on the new one.
fn link_block(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    row: &AccountRow,
    seq: u64,
    link: PublicLinkId,
    is: LinkBlock,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let Some(link) = link_today(view, &row.account, link)? else {
        let refused = AccountOutcome::Refused(AccountRefusal::NoSuchLink);
        return Ok(only_heard(row, seq, refused));
    };
    if block_of(view, &row.account, &link)? == is {
        let reply = AccountReply::of(row, AccountWrite::Unchanged);
        return Ok(only_heard(row, seq, AccountOutcome::Done(reply)));
    }
    let after = AccountRow {
        operator_seq: seq,
        ..row.clone()
    };
    let reply = AccountReply::of(&after, AccountWrite::Updated);
    let block = BlockRow {
        link,
        is,
        at: ctx.now,
    };
    let detail = match is {
        LinkBlock::Blocked => Detail::LinkBlocked,
        LinkBlock::NotBlocked => Detail::LinkUnblocked,
    };
    let line = log_line(
        row.account,
        ctx.now,
        LogAction::OperatorHold,
        Some(LogActor::Operator),
        detail,
    )?;
    Ok(Applied {
        changes: vec![
            Change::PutAccount(after),
            Change::PutShareRow(ShareRowOf {
                account: row.account,
                fact: ShareFact::Block(block),
            }),
            Change::AppendLog(line),
        ],
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountOutcome::Done(reply),
    })
}

/// Whether an order lies further ahead than [`ORDER_AHEAD_MOST`], by its number or by its day.
fn is_ahead(facts: &OperatorFacts, now: LeaderTime) -> bool {
    let last = now.as_secs().saturating_add(ORDER_AHEAD_MOST.as_secs());
    facts.seq > last || issued_too_late(facts.signed_at, now)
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
/// account's `operator_seq` is `Stale { current }` and changes nothing (a replay); a row of the day after tomorrow is refused and
/// changes nothing either ([`ORDER_AHEAD_MOST`]); a row whose action
/// would change nothing or is refused leaves its number (`only_heard`); otherwise the account's row is written with
/// the new sequence number, settled, together with the lines of the action and of the steps it
/// caused. It emits no event and no effect. `EraseAgain` and `Link` go their own way (`erase_again`, `link_block`).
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
    let trust = map_trust(view)?;
    let facts = match ver.verify(&cmd.signed, &trust, ctx.now) {
        Ok(facts) => facts,
        Err(_) => return Ok(refused(AccountRefusal::BadOperatorRow)),
    };
    let Some(row) = view.account(&facts.account)? else {
        return Ok(refused(AccountRefusal::NoSuchAccount));
    };
    if facts.seq <= row.operator_seq {
        return Ok(stale(row.operator_seq));
    }
    if is_ahead(&facts, ctx.now) {
        return Ok(refused(AccountRefusal::IssuedInTheFuture));
    }
    let edit = match facts.action {
        OperatorAction::Lock => Ok(lock(&row)),
        OperatorAction::Unlock => Ok(unlock(&row, ctx.now)),
        OperatorAction::Ban { until } => ban_edit(&row, until, facts.signed_at, ctx.now),
        OperatorAction::Unban => Ok(unban(&row, ctx.now)),
        OperatorAction::Door(to) => Ok(door(&row, to)),
        OperatorAction::LinksDisabled(disabled) => Ok(links(&row, disabled)),
        OperatorAction::Link { link, is } => {
            return link_block(view, ctx, &row, facts.seq, link, is);
        }
        OperatorAction::ArchiveMark => archive_mark(&row, ctx.now),
        OperatorAction::ArchiveRelease => Ok(archive_release(&row)),
        OperatorAction::EraseAgain { day } => {
            return erase_again(view, ctx, &row, facts.seq, day);
        }
    };
    // `Ok(None)`: the action changes nothing. An error: its own rules say no.
    let edit = match edit {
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
