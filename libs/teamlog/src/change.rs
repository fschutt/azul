//! What the entries of one change need from each other (planning/architecture.md section 7.5).
//!
//! A change of the team has up to four entries, and the leader takes all of them or none. `admit` sees one entry
//! at a time, and each of them can be right by itself while the change is wrong. Example: Anna takes her stolen
//! phone out and forgets the new key. Then the phone goes on opening what is sealed to her from now on.

use azlin_seams::{MemberId, MemberKind, Stamp};

use crate::admit::MAX_AHEAD;
use crate::apply::Actor;
use crate::ops::Op;
use crate::proposal::{RawEntry, Signer};
use crate::state::TeamState;

/// The most entries of one change.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `check_change`; `admit` (what comes in the same change as a new device).
pub const MOST_ENTRIES_OF_A_CHANGE: usize = 4;

/// Why the entries of a change do not belong together.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `check_change`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadChange {
    /// It has no entry.
    #[error("a change without an entry")]
    Empty,
    /// It has more than [`MOST_ENTRIES_OF_A_CHANGE`].
    #[error("a change has at most {MOST_ENTRIES_OF_A_CHANGE} entries")]
    TooMany,
    /// Somebody comes to the account, and his ways back in are missing. Without them his files are lost with his
    /// only device.
    #[error("a new member brings his ways back in with the first entry")]
    NoWayBackIn,
    /// A device takes another device of the person out and does not name the person's next key, although the servers know
    /// the time.
    #[error("the lock without the new key behind it is refused")]
    LockWithoutNewKey,
    /// A device signs itself out and names the next key of the person. It would know that key, and so it would
    /// be out in name only.
    #[error("a device that signs itself out makes no new key")]
    NewKeyFromTheOneWhoGoes,
    /// An entry signs the hash of names, and the sealed names are not beside it. Nobody could bring them later.
    #[error("the names that the entry signs are missing")]
    WithoutItsNames,
}

/// Whether the entries of one change belong together. `state` is the state before the change, settled to `now`.
///
/// It says no more than that. Whether each of them may enter the log is what [`crate::admit`] says.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the metadata group before it admits the first entry of a change, and the device before it sends one.
pub fn check_change(state: &TeamState, entries: &[RawEntry], now: Stamp) -> Result<(), BadChange> {
    if entries.is_empty() {
        return Err(BadChange::Empty);
    }
    if entries.len() > MOST_ENTRIES_OF_A_CHANGE {
        return Err(BadChange::TooMany);
    }
    for (index, entry) in entries.iter().enumerate() {
        if entry.names.is_some() && entry.sealed.is_none() {
            return Err(BadChange::WithoutItsNames);
        }
        match entry.op.order_in_it() {
            Op::Genesis { owner, .. } => needs_ways(entries, owner)?,
            Op::MemberJoin { member, .. } => match kind_of(state, entries, member) {
                Some(MemberKind::Person) => needs_ways(entries, member)?,
                // `admit` refuses a join without an invitation.
                Some(MemberKind::App) | None => {}
            },
            Op::DeviceRemove { .. } => {
                let (before, from_here) = entries.split_at(index);
                new_key_behind_a_lock(state, before, from_here, entry, now)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether a person comes or a program. He is in the log as invited, or the change invites him before he joins. Example: Bob
/// stands beside Anna in the kitchen, and her laptop sends his invitation and his first device together.
fn kind_of(state: &TeamState, entries: &[RawEntry], who: &MemberId) -> Option<MemberKind> {
    let invited_here = || {
        entries
            .iter()
            .find_map(|entry| match entry.op.order_in_it() {
                Op::MemberInvite { member, kind, .. } if member == who => Some(*kind),
                _ => None,
            })
    };
    let known = state.member(who).map(|found| found.kind);
    known.or_else(invited_here)
}

fn needs_ways(entries: &[RawEntry], of: &MemberId) -> Result<(), BadChange> {
    let brings = entries.iter().any(
        |entry| matches!(entry.op.order_in_it(), Op::RecoverySet { member, .. } if member == of),
    );
    if brings {
        Ok(())
    } else {
        Err(BadChange::NoWayBackIn)
    }
}

/// A device that takes another one of its person out names the next key behind it: a key that comes before would be
/// sealed while the stolen phone still counts, and a moment later it would be due again. A device that goes itself
/// names none. Whoever has no key of the person, an admin or the code on the paper, cannot name one: then it is due.
///
/// While the servers do not know the time, the lock comes alone. Example: they have lost it at eleven, and at three Anna
/// locks her stolen phone. Her laptop writes down 15:00, and `admit` takes that for the lock. A next key gives something,
/// so it has to wait until there is a time again. Until then it is due, as after a lock by an admin, and the first device
/// of Anna that can makes it. Somebody who writes down a later time on purpose gets no more than that.
fn new_key_behind_a_lock(
    state: &TeamState,
    before: &[RawEntry],
    from_here: &[RawEntry],
    lock: &RawEntry,
    now: Stamp,
) -> Result<(), BadChange> {
    let order = lock.order_in_it();
    let (Op::DeviceRemove { which, .. }, Signer::Device(signer)) = (order.op, order.signer) else {
        return Ok(());
    };
    let Some(person) = state.device(&signer).map(|device| device.member) else {
        return Ok(());
    };
    let by = Actor::Device {
        device: signer,
        member: person,
    };
    let hit = state.devices_hit_by(which, &by, now);
    let names_a_key = |entries: &[RawEntry]| {
        entries
            .iter()
            .any(|entry| matches!(entry.op.order_in_it(), Op::MemberRekey { member, .. } if *member == person))
    };
    if hit.contains(&signer) {
        return if names_a_key(before) || names_a_key(from_here) {
            Err(BadChange::NewKeyFromTheOneWhoGoes)
        } else {
            Ok(())
        };
    }
    // A device that still waited never had a key.
    let had_the_key = hit.iter().any(|id| {
        state
            .device(id)
            .is_some_and(|device| device.member == person && device.state.is_active_at(now))
    });
    let nobody_knows_the_time = now
        .checked_add(MAX_AHEAD)
        .is_some_and(|latest| lock.at > latest);
    if had_the_key && !names_a_key(from_here) && !nobody_knows_the_time {
        return Err(BadChange::LockWithoutNewKey);
    }
    Ok(())
}
