//! Entries that stand in the list and do not count yet (planning/architecture.md section 7.5 "Notice and
//! hold").
//!
//! Example: a program on Anna's computer makes Mallory a manager. No passkey signed that, so the entry waits
//! for 24 hours. All managers read about it at once, and one of them ends it with a `stop`.
//!
//! **When a wait ends.** An entry that counts from noon on counts before each entry that the leader stamps with
//! noon or later. It does not matter whether the node looks at noon exactly ([`settle`]) or only when the next
//! entry comes ([`crate::admit()`] does the same). So everybody who reads the list gets the same state.
//!
//! **At the end the rules are asked again**, with the log of the team as it stood at that time:
//!
//! - whoever signed the entry has to belong to the team still, with this device, and he has to have the right
//!   still. Example: the computer with the program was taken out in the evening;
//! - nobody who would get a right was taken out in the meantime. Example: the group "leads" becomes manager
//!   tomorrow, and Bob leaves it tonight. With his old place in the log of the team he would be a manager.
//!   Whoever wants to give a right to a group that somebody leaves every day signs with a passkey, and then the
//!   entry counts at once.
//!
//! An order of a guest is judged by the member list alone, because not everybody can read the log of his
//! account.
//!
//! **A newer order about the same thing** that counts already ends an older one that waits. Example: Anna
//! makes Bob a viewer while his grant as a manager waits.

use azlin_known::Read;
use azlin_policy::ExternalSharing;
use azlin_seams::{mutant, AccountRole, ChainSeq, Stamp};
use azlin_teamlog::Heads;

use crate::admit::{caps_of, AccountView, SpaceRefusal};
use crate::apply::{
    perform, plan, Counted, KeysCome, ReplayRefusal, SpaceDelta, SpaceEffects, WaitEnd,
};
use crate::grant::Grantee;
use crate::keep::Keep;
use crate::ops::{GrantTo, SpaceOp};
use crate::places;
use crate::proposal::EntryText;
use crate::role::SpaceRole;
use crate::state::{Actor, Authority, EntryRecord, SpaceState, WaitOver, Waiting};

/// The most orders of one person that may wait in a space at the same time.
///
/// Example: a program on the computer of a manager lets in one stranger after the other, without a passkey. Without
/// a limit the list would be full, and nobody new could come in before somebody has stopped them all.
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 7.5.
///
/// Caller: `admit` (one more order that waits is refused at the bound).
pub const MOST_WAITING: usize = 64;

/// Whether one more order of this person may wait.
pub(crate) fn has_room(state: &SpaceState, who: &Actor) -> Result<(), SpaceRefusal> {
    let his = state.waiting.values().filter(|waiting| waiting.by == *who);
    if his.count() < MOST_WAITING || mutant!("spaces_waits_unlimited") {
        Ok(())
    } else {
        Err(SpaceRefusal::TooManyWait)
    }
}

/// What an order is about. Of two orders about the same thing the newer one counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    /// What this grantee may do.
    Grantee(Grantee),
    /// How long old versions stay.
    History,
    /// The lock of new objects.
    NewObjects,
}

fn about(op: &SpaceOp) -> Option<About> {
    match op {
        SpaceOp::Grant { to, .. } => Some(About::Grantee(to.grantee())),
        SpaceOp::Revoke { grantee } => Some(About::Grantee(*grantee)),
        SpaceOp::Keep(Keep::History { .. }) => Some(About::History),
        SpaceOp::Keep(Keep::NewObjects { .. }) => Some(About::NewObjects),
        SpaceOp::Create { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => None,
    }
}

/// What became of the waits whose time is over.
#[derive(Debug)]
pub(crate) struct Settled {
    /// The state after them.
    pub(crate) state: SpaceState,
    /// Each of these entries, in the order in which they ended.
    pub(crate) ends: Vec<(ChainSeq, WaitEnd)>,
    pub(crate) effects: SpaceEffects,
}

/// The entry whose wait is over at `now` and ended first. In an archived space the time stands still.
fn next_due(state: &SpaceState, now: Stamp) -> Option<Waiting> {
    let until = state.archived.map_or(now, |archived| archived.min(now));
    let due = state
        .waiting
        .values()
        .filter(|waiting| waiting.counts_from <= until);
    due.min_by_key(|waiting| (waiting.counts_from, waiting.place.seq))
        .copied()
}

/// Ends every wait whose time is over at `now`, in a copy of the state. `judge` says how each one ends. `None`
/// when there is none.
fn settled_by<E>(
    state: &SpaceState,
    now: Stamp,
    judge: impl Fn(&SpaceState, &Waiting) -> Result<WaitEnd, E>,
) -> Result<Option<Settled>, E> {
    if next_due(state, now).is_none() {
        return Ok(None);
    }
    let mut state = state.clone();
    let mut ends = Vec::new();
    let mut effects = SpaceEffects::applied();
    while let Some(waiting) = next_due(&state, now) {
        let how = judge(&state, &waiting)?;
        let how = if end(&mut state, waiting.place.seq, how, &mut effects) {
            how
        } else {
            end(
                &mut state,
                waiting.place.seq,
                WaitEnd::NotAllowedAnyMore,
                &mut effects,
            );
            WaitEnd::NotAllowedAnyMore
        };
        ends.push((waiting.place.seq, how));
    }
    Ok(Some(Settled {
        state,
        ends,
        effects,
    }))
}

/// The same, judged by the rules and the log of the team.
pub(crate) fn settled(
    state: &SpaceState,
    account: &dyn AccountView,
    now: Stamp,
) -> Result<Option<Settled>, SpaceRefusal> {
    settled_by(state, now, |state, waiting| judge(state, account, waiting))
}

/// An entry waits whose time is over, and its row does not say how the wait ended.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoOutcome {
    /// That entry.
    pub(crate) entry: ChainSeq,
}

/// The same with the outcomes that were kept. See [`crate::apply_stored`].
pub(crate) fn settled_as_stored(
    state: &SpaceState,
    now: Stamp,
) -> Result<Option<Settled>, NoOutcome> {
    settled_by(state, now, |state, waiting| {
        let entry = waiting.place.seq;
        match state.stored_ends.get(&entry) {
            Some(how @ (WaitEnd::Counts | WaitEnd::NotAllowedAnyMore)) => Ok(*how),
            // Such an end comes with an entry of the list, and that one stands before this moment.
            Some(WaitEnd::Stopped | WaitEnd::Overtaken) | None => Err(NoOutcome { entry }),
        }
    })
}

/// How a wait ends whose time is over.
fn judge(
    state: &SpaceState,
    account: &dyn AccountView,
    waiting: &Waiting,
) -> Result<WaitEnd, SpaceRefusal> {
    if let Some(how) = state.stored_ends.get(&waiting.place.seq) {
        return Ok(*how);
    }
    let Some(record) = state.chain.get(waiting.place.seq) else {
        return Ok(WaitEnd::NotAllowedAnyMore);
    };
    let is_right = mutant!("spaces_wait_ends_unjudged")
        || (may_still_sign(state, account, record, waiting)?
            && leaves_a_manager(state, &record.op)
            && !places::lost_while_it_waited(state, account, record, waiting.counts_from)?);
    Ok(if is_right {
        WaitEnd::Counts
    } else {
        WaitEnd::NotAllowedAnyMore
    })
}

/// Whether whoever signed the entry could sign it at the end of the wait too.
fn may_still_sign(
    state: &SpaceState,
    account: &dyn AccountView,
    record: &EntryRecord,
    waiting: &Waiting,
) -> Result<bool, SpaceRefusal> {
    let actor = record.actor;
    if actor.account != state.account {
        return Ok(match record.authority {
            Authority::Manager => caps_of(state, &actor, &[]).can_manage(),
            // These are rights of the space's own account, or orders that never wait.
            Authority::AdminOverride
            | Authority::Creator
            | Authority::SelfLeave
            | Authority::AdminRevoke
            | Authority::OwnOrder => false,
        });
    }
    let then = match account.signer_at(record.signer, waiting.counts_from) {
        Read::Known(then) => then,
        Read::NotThere => return Ok(false),
        Read::NotKnown(_) => return Err(SpaceRefusal::TeamLogUnreadable),
    };
    let facts = then.facts;
    let is_there = facts.device == record.signer
        && facts.account == actor.account
        && facts.member == actor.member
        && facts.device_active
        && facts.member_active;
    let is_admin = matches!(facts.account_role, AccountRole::Owner | AccountRole::Admin);
    let has_the_right = match record.authority {
        Authority::Manager => caps_of(state, &actor, &then.groups).can_manage(),
        // He gave a manager to a space that had none. In the meantime it can have got one.
        Authority::AdminOverride => {
            let mut managers = state.managers_since.values();
            is_admin && !managers.any(|since| *since >= waiting.asked_at)
        }
        Authority::Creator
        | Authority::SelfLeave
        | Authority::AdminRevoke
        | Authority::OwnOrder => false,
    };
    let shares_outside = match &record.op {
        SpaceOp::Grant {
            to: GrantTo::Guest { .. } | GrantTo::Capability(_),
            ..
        } => then.external_sharing == ExternalSharing::Allowed,
        SpaceOp::Grant { .. }
        | SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => true,
    };
    Ok(is_there && has_the_right && shares_outside)
}

/// Whether the space has a manager after this order. A grant can take the role from its grantee.
fn leaves_a_manager(state: &SpaceState, op: &SpaceOp) -> bool {
    match op {
        SpaceOp::Grant { to, role, .. } if role.word() != SpaceRole::Manager => {
            let grantee = to.grantee();
            let mut managers = state.managers_since.keys();
            !state.managers_since.contains_key(&grantee) || managers.any(|other| *other != grantee)
        }
        SpaceOp::Grant { .. }
        | SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => true,
    }
}

/// Ends the wait of the entry `seq`. When it counts, its order is carried out as of the time from which it
/// counts. `false`: the state has no such entry that waits, or the order does not fit it, and the state stays
/// as it was.
pub(crate) fn end(
    state: &mut SpaceState,
    seq: ChainSeq,
    how: WaitEnd,
    out: &mut SpaceEffects,
) -> bool {
    let Some(waiting) = state.waiting.get(&seq).copied() else {
        return false;
    };
    let over = SpaceDelta::WaitingOver {
        place: waiting.place,
        how,
    };
    match how {
        WaitEnd::Counts => {
            let Some(record) = state.chain.get(seq).cloned() else {
                return false;
            };
            let Some(newest) = state.chain.head().map(|head| head.seq) else {
                return false;
            };
            let (Some(plan), Some(next)) = (plan(state, &record.op), newest.next()) else {
                return false;
            };
            state.waiting.remove(&seq);
            out.rows.push(over);
            let counted = Counted {
                place: waiting.place,
                since: newest,
                next,
                at: waiting.counts_from,
                signer: record.signer,
                actor: record.actor,
                team: record.team,
                keys: KeysCome::Later,
            };
            perform(state, plan, &counted, out);
            overtake(state, &record.op, seq, out);
        }
        WaitEnd::Stopped | WaitEnd::Overtaken | WaitEnd::NotAllowedAnyMore => {
            state.waiting.remove(&seq);
            out.rows.push(over);
        }
    }
    state.stored_ends.remove(&seq);
    state.waits_over.insert(
        seq,
        WaitOver {
            counts_from: waiting.counts_from,
            how,
        },
    );
    true
}

/// The order of the entry `seq` counts now. Every older one about the same thing that waits is over.
pub(crate) fn overtake(
    state: &mut SpaceState,
    op: &SpaceOp,
    seq: ChainSeq,
    out: &mut SpaceEffects,
) {
    let Some(newer) = about(op) else {
        return;
    };
    let is_about_the_same = |(older, _): &(&ChainSeq, &Waiting)| {
        let record = state.chain.get(**older);
        record.and_then(|record| about(&record.op)) == Some(newer)
    };
    let older = state.waiting.range(..seq).filter(is_about_the_same);
    let older: Vec<ChainSeq> = older.map(|(older, _)| *older).collect();
    for older in older {
        end(state, older, WaitEnd::Overtaken, out);
    }
}

/// Ends every wait whose time is over at `now`, and says what follows from it. Without such an entry the
/// state stays as it was and the effects are empty.
///
/// `account` is the account of the space, with the log of its team at least up to `now`. The node calls it
/// when the time of an entry has come, and before it works with a list that it has read from its store. A
/// device calls it with its clock before it asks [`crate::Writers`]. The next entry of the list would do the
/// same.
///
/// The keys for a new reader are in `SpaceEffects::later`: the device that wrote the entry is long gone, and
/// another one brings them.
///
/// # Errors
///
/// [`SpaceRefusal::TeamLogUnreadable`]: nobody can say now who could sign what. Try again; the state stays as
/// it was.
///
/// Implements planning/architecture.md section 7.5 (a hold ends by itself).
///
/// Caller: the node's timer and the device's check of a member list (SPACES-APPLY, CLIENT).
pub fn settle(
    state: &mut SpaceState,
    account: &dyn AccountView,
    now: Stamp,
) -> Result<SpaceEffects, SpaceRefusal> {
    if !account.same_account(state.account) {
        return Err(SpaceRefusal::WrongAccount);
    }
    let settled = settled(state, account, now)?;
    Ok(take_over(state, settled))
}

/// The same for whoever has read a list up to a head that the metadata group has signed, at the time `head`.
///
/// It asks first whether the newest entry is older than the head. Example: Mallory's right as a manager waits for 24
/// hours, and a server that works for him gives the next entry the time of tomorrow. The wait would be over for
/// everybody who reads that entry. But no server can sign a head before the time of its entries, and no device
/// takes a head that lies ahead of the time that it knows.
///
/// # Errors
///
/// [`SpaceRefusal::AfterHead`]: an alarm. The entries have changed the state already, so whoever hears this goes back to
/// the state that he had before he read them. Otherwise the errors of [`settle`].
///
/// Implements planning/architecture.md section 7.5 (a hold ends by itself).
///
/// Caller: a device after it has read the entries that came with a head (SPACE-KIT, CLIENT).
pub fn settle_to_head(
    state: &mut SpaceState,
    account: &dyn AccountView,
    head: Stamp,
) -> Result<SpaceEffects, SpaceRefusal> {
    if let Some(entry) = state.chain.last_at() {
        came_before(entry, head)?;
    }
    settle(state, account, head)
}

/// Whether an entry fits the signed heads that a device goes by. It is not later than the head that came with it, and not
/// older than a head from before that does not cover it. Ask this for every entry that a server sends, before
/// [`crate::admit`].
///
/// Example: Anna's telephone has seen the list of last night, and Bob was in it. Today a server shows the entry that took
/// him out, with the time of last month. The head of last night says that this is not true.
///
/// # Errors
///
/// [`SpaceRefusal::AfterHead`] and [`SpaceRefusal::StampedBeforeHead`], both alarms.
///
/// Implements planning/architecture.md section 5.9 (a device verifies the chain it keeps).
///
/// Caller: [`crate::replay`]; a device that reads a member list entry by entry (CLIENT, SPACE-KIT).
pub fn fits_the_heads(
    entry: &EntryText,
    stamp: Stamp,
    heads: impl Into<Heads>,
) -> Result<(), SpaceRefusal> {
    let Heads { seen, now } = heads.into();
    came_before(stamp, now)?;
    match seen {
        Some(seen) if !mutant!("spaces_seen_head_unchecked") => seen
            .check(entry.seq, entry.epoch, stamp)
            .map_err(SpaceRefusal::StampedBeforeHead),
        Some(_) | None => Ok(()),
    }
}

/// Whether an entry came before the signed head that covers it.
pub(crate) fn came_before(entry: Stamp, head: Stamp) -> Result<(), SpaceRefusal> {
    if entry <= head || mutant!("spaces_head_unchecked") {
        Ok(())
    } else {
        Err(SpaceRefusal::AfterHead { entry, head })
    }
}

/// The same for a list that the node reads from its rows: each wait ends as its row says ([`crate::Judged`]),
/// and nobody is asked again. Call it after [`crate::apply_stored`] of all entries, with the time up to which
/// the node had ended the waits when it wrote the rows.
///
/// # Errors
///
/// [`ReplayRefusal::NotApplied`]: the time of this entry has come, and its row does not say how the wait ended.
/// The state stays as it was.
///
/// Implements planning/architecture.md section 7.5 and section 5.9.
///
/// Caller: the node, when it reads a member list from its rows (SPACES-APPLY).
pub fn settle_stored(state: &mut SpaceState, now: Stamp) -> Result<SpaceEffects, ReplayRefusal> {
    match settled_as_stored(state, now) {
        Ok(settled) => Ok(take_over(state, settled)),
        Err(NoOutcome { entry }) => Err(ReplayRefusal::NotApplied { at: entry }),
    }
}

/// Puts the state after the waits into the place of the one before them.
fn take_over(state: &mut SpaceState, settled: Option<Settled>) -> SpaceEffects {
    let Some(settled) = settled else {
        return SpaceEffects::applied();
    };
    *state = settled.state;
    let mut effects = settled.effects;
    if let Some(row) = state.row() {
        effects.rows.insert(0, SpaceDelta::Space(row));
    }
    effects
}
