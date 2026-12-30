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
use crate::carry::{about_the_ended, about_waiting};
use crate::devices::DeviceState;
use crate::effects::{subject_of, Effects, RegistryDelta, RevocationReason, RevocationSubject};
use crate::members::InRole;
use crate::ops::{Op, Wipe};
use crate::order::NEW_IN_THE_ROLE;
use crate::roles::Role;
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

/// Later than every time that somebody asks for.
const NEVER: Stamp = Stamp::from_secs(u64::MAX);

/// When a wait is over in a copy that [`settle_and_hold`] made with the last agreed time `until`.
pub(crate) fn held(end: Stamp, until: Stamp) -> Stamp {
    if end > until {
        NEVER
    } else {
        end
    }
}

/// [`settle`] for a server that asks "how is the team now?" while the servers cannot agree how late it is. `until` is the
/// last time that they agreed on. Every wait that is open then has no end in this copy, whatever time somebody passes
/// later.
///
/// Example: a phone that somebody brought in with Anna's paper waits until noon. From eleven on the servers do not know
/// the time. The clock of this one says three, and that may be wrong or a lie. Settled to eleven alone, the phone would
/// be in at once, because [`DeviceState::is_active_at`] compares the end of its wait with the clock of whoever asks.
///
/// What only takes away with the time goes on: a project ends, a delegation is over.
///
/// The root of such a copy belongs to no head. Nobody signs it, and nobody keeps it.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the registry glue (`team_now`).
pub fn settle_and_hold(state: &mut TeamState, until: Stamp) {
    settle(state, until);
    for waiting in state.waiting.values_mut() {
        waiting.counts_from = held(waiting.counts_from, until);
    }
    for device in state.devices.values_mut() {
        if let DeviceState::Pending { hold_until } = &mut device.state {
            *hold_until = held(*hold_until, until);
        }
        device.hold = device.hold.map(|end| held(end, until));
    }
    for open in state.pending_opens.values_mut() {
        open.ready_at = open.ready_at.map(|end| held(end, until));
    }
    for member in state.members.values_mut() {
        for since in [&mut member.in_role, &mut member.admin_since] {
            // The first days in a role are a wait too. It is over when they have passed.
            let is_new = match since {
                InRole::FromTheStart => false,
                InRole::Since(at) => at
                    .checked_add(NEW_IN_THE_ROLE)
                    .is_none_or(|end| end > until),
            };
            if is_new {
                *since = InRole::Since(NEVER);
            }
        }
        let missed = member.passkey_missed_until;
        member.passkey_missed_until = missed.map(|end| held(end, until));
        for set in &mut member.recovery {
            for end in set.barred.values_mut() {
                *end = held(*end, until);
            }
        }
    }
    state.past.hold_the_waits(until);
}

/// When the next wait of this state is over, after `until`. `None`: no more is open. It looks at the same waits as
/// [`settle_and_hold`].
///
/// Example: Bob became an admin last Monday and a new phone waits until Sunday at noon. On Saturday the answer is Sunday at
/// noon, and on Sunday evening it is Monday, when his first seven days in the role are over.
///
/// Up to this time a state that was settled to `until` says for every clock what counts. So a server that cannot say how
/// late it is needs the copy of [`settle_and_hold`] only for a later one, and gives a new entry a time before it.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the registry glue (`append`, `team_now`).
pub fn next_end(state: &TeamState, until: Stamp) -> Option<Stamp> {
    let orders = state.waiting.values().map(|waiting| waiting.counts_from);
    let devices = state
        .devices
        .values()
        .filter_map(|device| match device.state {
            DeviceState::Pending { hold_until } => Some(hold_until),
            DeviceState::Active | DeviceState::Revoked => None,
        });
    let opens = state
        .pending_opens
        .values()
        .filter_map(|open| open.ready_at);
    let people = state.members.values().flat_map(|member| {
        let first_days = match member.role {
            Role::Owner | Role::Admin => [member.in_role, member.admin_since],
            // No order asks how long somebody has one of these.
            Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => {
                [InRole::FromTheStart; 2]
            }
        };
        let first_days = first_days.map(|since| match since {
            InRole::FromTheStart => None,
            InRole::Since(at) => at.checked_add(NEW_IN_THE_ROLE),
        });
        let barred = member.recovery.iter().flat_map(|set| set.barred.values());
        first_days
            .into_iter()
            .chain([member.passkey_missed_until])
            .flatten()
            .chain(barred.copied())
    });
    orders
        .chain(devices)
        .chain(opens)
        .chain(people)
        .filter(|end| *end > until)
        .min()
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
    let mut whom = about_waiting(state, waiting);
    let waited = state.waiting.clone();
    let done = match still_allowed(state, waiting) {
        Ok(cosigners) => {
            let order = Admitted::that_waited(waiting, state.account, cosigners);
            let_it_count(state, waiting, &order, mark)
        }
        Err(_) => None,
    };
    let (mut out, how) = match done {
        Some(out) => {
            state
                .past
                .note_waiting_over(asked, WaitEnd::Counts, mark.place);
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
    // Other orders can end with this one, for example those of somebody who is out now.
    whom.extend(about_the_ended(state, &waited));
    state
        .last_day
        .note_wait_over(waiting.place, mark.stamp, whom);
    state.past.note_changes(
        mark.place,
        mark.stamp,
        mark.stamp,
        &out.registry,
        &state.groups,
    );
    effects_of(&waiting.order, subject_of(&waiting.order).1, out)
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
