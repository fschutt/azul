//! `replay`: a device's own check of a run of entries (planning/architecture.md section 5.9 "A new
//! device verifies from the latest checkpoint whose entries it can check, not from the account's first
//! entry"; "every device keeps the part of the chain it verified"; section 12 E1 "devices run their own
//! check, and the test runs both"; build unit S17, lanes W1-S17c2 and W1-S17c3).
//!
//! A device does not trust the metadata group's answer: it runs `verify_signatures`, `admit` and `apply`
//! itself, entry by entry, over the leader's stamps that the log carries (`team_log_get` returns each
//! entry with its stamp), and keeps the state those entries make. The metadata group runs the same three
//! functions on the same entries in the same order, so the two end with the same `state_hash` and the
//! first entry either of them refuses is the same one, with the same reason.
//!
//! `start` is the state to begin from: `TeamState::empty` to verify from the first entry, or the state a
//! verified checkpoint names (a device fetches the registry rows of the checkpoint, builds the state, and
//! compares `state_hash` with the checkpoint's before it trusts it). A state that stands in a restore
//! epoch (`TeamState::raise_floor`) checks the entries of that epoch and no other.

use azlin_seams::{SignatureVerifier, Stamp};

use crate::admit::{admit, Invalid, Refusal, MAX_AHEAD};
use crate::apply::apply;
use crate::decode::EntryDecoder;
use crate::effects::Effects;
use crate::proposal::{Proposal, RawEntry, TrustedKeys};
use crate::settle::settle;
use crate::state::TeamState;
use crate::verify::{as_stored, verify_signatures};

/// Applies `entries` to `start` in order, checking each as the metadata group does, at the leader's
/// stamp `stamps[i]` of the entry. The state after the last entry, or the position of the first entry
/// that is refused and why. `stamps` must have one stamp for each entry; otherwise nothing is applied
/// and the answer is a refusal at the first position that has an entry and no stamp (or a stamp and no
/// entry).
///
/// The state stands at the stamp of the newest entry. Whoever compares it with a signed head settles it to the
/// time of the head first ([`settle`]).
///
/// `now` is the reader's own time, from a source that the server cannot set: a time that the metadata group has
/// signed. An entry with a stamp that lies more than [`MAX_AHEAD`] after it is refused, and that is an alarm.
/// Example: a thief has used the cards of two contacts, and his laptop waits for 14 days. A server that works for
/// him gives the next entry the stamp of a day in two weeks. Without this check the laptop would be in at once.
///
/// Implements planning/architecture.md section 5.9 (a device verifies the chain it keeps) and section
/// 12 E1 (the same pure check on every device).
///
/// Caller: the sync client's verification of a fetched run (CHAIN-GLUE), a new device that starts from
/// a checkpoint; lane S47a runs it beside `admit` + `apply` and demands the same answer.
pub fn replay(
    start: TeamState,
    entries: &[RawEntry],
    v: &dyn SignatureVerifier,
    trusted: &TrustedKeys,
    decoder: &dyn EntryDecoder,
    stamps: &[Stamp],
    now: Stamp,
) -> Result<TeamState, (usize, Refusal)> {
    each(start, entries, stamps, |state, entry, stamp| {
        check_stamp(stamp, now)?;
        verify_signatures(state, entry, v, trusted, decoder)
    })
}

/// The leader's stamp of an entry does not lie ahead of the reader's time.
fn check_stamp(stamp: Stamp, now: Stamp) -> Result<(), Refusal> {
    match now.checked_add(MAX_AHEAD) {
        Some(latest) if stamp > latest => Err(Refusal::StampedAhead { stamp, now }),
        Some(_) | None => Ok(()),
    }
}

/// Applies one entry that this machine has checked before and reads back from its own store. Its signatures are
/// not checked a second time; everything else is, so a store with a hole in it is refused. A device never calls
/// it: what a device reads was sent by a server, and [`replay`] checks that.
///
/// The effects are those of the entry, and before them those of the orders whose wait was over by then.
///
/// Implements planning/architecture.md section 5.9 ("the metadata group applies each entry once, as it
/// arrives, into the registry's tables").
///
/// Caller: a metadata node that starts and builds the state of an account from its rows.
pub fn apply_stored(
    state: &mut TeamState,
    entry: &RawEntry,
    stamp: Stamp,
) -> Result<Effects, Refusal> {
    one(state, entry, stamp, as_stored)
}

/// [`apply_stored`] for a run of entries, in the form of [`replay`].
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: a metadata node that starts, the tests, which demand the same state as from [`replay`].
pub fn replay_stored(
    start: TeamState,
    entries: &[RawEntry],
    stamps: &[Stamp],
) -> Result<TeamState, (usize, Refusal)> {
    each(start, entries, stamps, |state, entry, _| {
        as_stored(state, entry)
    })
}

fn each(
    start: TeamState,
    entries: &[RawEntry],
    stamps: &[Stamp],
    check: impl Fn(&TeamState, &RawEntry, Stamp) -> Result<Proposal, Refusal>,
) -> Result<TeamState, (usize, Refusal)> {
    if stamps.len() != entries.len() {
        return Err((
            entries.len().min(stamps.len()),
            Refusal::Invalid(Invalid::Args("one leader stamp for each entry")),
        ));
    }
    let mut state = start;
    for (index, (entry, stamp)) in entries.iter().zip(stamps.iter()).enumerate() {
        let check = |state: &TeamState, entry: &RawEntry| check(state, entry, *stamp);
        one(&mut state, entry, *stamp, check).map_err(|why| (index, why))?;
    }
    Ok(state)
}

/// One entry: the orders whose wait is over count first, because a key may come with one of them.
fn one(
    state: &mut TeamState,
    entry: &RawEntry,
    stamp: Stamp,
    check: impl Fn(&TeamState, &RawEntry) -> Result<Proposal, Refusal>,
) -> Result<Effects, Refusal> {
    let before = settle(state, stamp);
    let proposal = check(state, entry)?;
    let admitted = admit(state, &proposal, stamp)?;
    let effects = before.and_then(apply(state, admitted));
    if effects.applied {
        Ok(effects)
    } else {
        Err(Refusal::Invalid(Invalid::StateDamaged(
            "an admitted entry did not apply",
        )))
    }
}
