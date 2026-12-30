//! Orders whose wait is over (planning/architecture.md section 7.5 "Notice and hold").
//!
//! Example: on Wednesday at noon an owner asks to remove another owner. The entry says it, and it counts from
//! Friday at noon. No second entry comes on Friday. Whoever has read the log and knows the time works it out
//! himself, with [`settle`], and everybody comes to the same answer.
//!
//! What comes out depends on the entries and on the time alone, and not on how often somebody asked: a state
//! that is settled every hour and one that is settled once after a month are equal. For that,
//!
//! - an order counts from its own time ([`Waiting::counts_from`]) and not from the moment of the call,
//! - several orders count in the order of these times, and of two with the same time the older entry is first,
//! - each of them is judged against the state of its moment: an order that is not allowed any more ends.

use std::borrow::Cow;

use azlin_seams::{ChainSeq, Stamp};

use crate::admit::still_allowed;
use crate::apply::{apply_op, effects_of, note_losses, take_back, Admitted, Mark, Out};
use crate::devices::DeviceState;
use crate::effects::{Effects, RegistryDelta, RevocationReason, RevocationSubject};
use crate::ops::{Op, Wipe};
use crate::state::{Life, TeamState};
use crate::waiting::{WaitEnd, Waiting};

/// Whether an order waits in this state whose time has come.
pub(crate) fn is_due(state: &TeamState, now: Stamp) -> bool {
    next_due(state, now).is_some()
}

/// The state in which every order counts whose wait is over at `now`. A copy is made only when there is one.
pub(crate) fn settled_to(state: &TeamState, now: Stamp) -> Cow<'_, TeamState> {
    if is_due(state, now) {
        let mut settled = state.clone();
        settle(&mut settled, now);
        Cow::Owned(settled)
    } else {
        Cow::Borrowed(state)
    }
}

fn next_due(state: &TeamState, now: Stamp) -> Option<ChainSeq> {
    if matches!(state.life, Life::Deleted { .. }) {
        return None;
    }
    let due = state
        .waiting
        .values()
        .filter(|waiting| waiting.counts_from <= now);
    let first = due.min_by_key(|waiting| (waiting.counts_from, waiting.place.seq))?;
    Some(first.place.seq)
}

/// Lets every order count whose wait is over at `now`. `admit` and `apply` do it for the stamp of their entry,
/// so nobody has to call it for them. Whoever signs or shows the state at a time calls it first: the
/// root in a signed head belongs to the state that is settled to the time of the head.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `apply`, `replay`; the metadata group before it signs a head; a device before it shows the team.
pub fn settle(state: &mut TeamState, now: Stamp) -> Effects {
    let mut all = Effects {
        applied: true,
        ..Effects::not_applied()
    };
    while let Some(asked) = next_due(state, now) {
        let Some(waiting) = state.waiting.remove(&asked) else {
            break;
        };
        all = all.and_then(count(state, &waiting));
    }
    all
}

/// The newest entry of the log is later than the signed head that covers it.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `settle_to_head`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "the newest entry came at {} (seconds since 1970), and the head that covers it was signed at {}",
    .entry.as_secs(),
    .head.as_secs()
)]
pub struct EntryAfterHead {
    /// The leader's stamp of the newest entry.
    pub entry: Stamp,
    /// The time of the head.
    pub head: Stamp,
}

/// [`settle`] for whoever compares the state with a head that the metadata group has signed at the time `head`: the
/// state that the head means is the one of its own time.
///
/// # Errors
///
/// [`EntryAfterHead`]. That is an alarm, and nothing of the server's answer is taken: an entry with the time of a day
/// in two weeks ends waits that are not over. The state is as it was then.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: a device that reads the log on (`azlin_guest_proof::compare`), a metadata node before it signs.
pub fn settle_to_head(state: &mut TeamState, head: Stamp) -> Result<Effects, EntryAfterHead> {
    match state.tip().last_at() {
        Some(entry) if entry > head => Err(EntryAfterHead { entry, head }),
        Some(_) | None => Ok(settle(state, head)),
    }
}

/// The time of one order has come.
fn count(state: &mut TeamState, waiting: &Waiting) -> Effects {
    let asked = waiting.place.seq;
    let mark = Mark {
        stamp: waiting.counts_from,
        seq: asked,
        // The entries up to the head came before this time.
        place: state.tip.next_seq().unwrap_or(asked),
    };
    let done = match still_allowed(state, waiting) {
        Ok(cosigners) => {
            let order = Admitted::that_waited(waiting, state.account, cosigners);
            let_it_count(state, waiting, &order, mark)
        }
        Err(_) => None,
    };
    let (mut out, how) = match done {
        Some(out) => {
            state.past.note_waiting_over(asked, mark.place);
            (out, WaitEnd::Counts)
        }
        None => {
            state.past.note_never_counted(asked);
            let mut out = Out::default();
            take_back(state, waiting, mark, &mut out.registry);
            (out, WaitEnd::NotAllowedAnyMore)
        }
    };
    let over = RegistryDelta::WaitingOver { seq: asked, how };
    out.registry.insert(0, over);
    state.past.note_changes(
        mark.place,
        mark.stamp,
        mark.stamp,
        &out.registry,
        &state.groups,
    );
    effects_of(&waiting.order, out)
}

/// What is still to be done of an order: a part of three of them was done with the entry.
fn let_it_count(
    state: &mut TeamState,
    waiting: &Waiting,
    order: &Admitted,
    mark: Mark,
) -> Option<Out> {
    let mut out = Out::default();
    match &waiting.order {
        Op::DeviceAdd { device, .. } => {
            let found = state.devices.get_mut(device)?;
            found.state = DeviceState::Active;
            out.registry.push(RegistryDelta::Device(found.clone()));
            Some(out)
        }
        // They are out since the entry. Now they delete their files too.
        Op::DeviceRemove { .. } => {
            let gone = state.devices.values().filter(|device| {
                device.state == DeviceState::Revoked && device.log_seq == waiting.place.seq
            });
            out.registry
                .extend(gone.map(|device| RegistryDelta::Revocation {
                    subject: RevocationSubject::Device(device.id),
                    at: mark.stamp,
                    reason: RevocationReason::DeviceRemoved,
                    wipe: Wipe::Erase,
                }));
            Some(out)
        }
        // The row says since the entry when it may be opened. It stays, and whoever opens asks the settled state.
        Op::EscrowOpen { .. } => Some(out),
        _ => {
            let before = state.reaches_of(&waiting.order, &waiting.by, mark.stamp);
            let out = apply_op(state, order, mark)?;
            note_losses(state, &waiting.order, &before, &out, mark);
            Some(out)
        }
    }
}
