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

use azlin_chain::SeenHead;
use azlin_seams::{SignatureVerifier, Stamp};

use crate::admit::{admit, Invalid, Refusal};
use crate::apply::apply;
use crate::decode::EntryDecoder;
use crate::effects::Effects;
use crate::proposal::{Proposal, RawEntry, TrustedKeys};
use crate::settle::settle;
use crate::state::TeamState;
use crate::verify::{as_stored, verify_signatures};

/// The signed heads that a run of entries is held against. A [`Stamp`] alone is the head that came with the entries, for
/// whoever has never seen another one.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: the sync client, for [`replay`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heads {
    /// The newest head of this log that this device has seen before, on this day or on an earlier one. `None`: it has seen
    /// none.
    pub seen: Option<SeenHead>,
    /// The time of the head that came with the entries. It covers them.
    pub now: Stamp,
}

impl From<Stamp> for Heads {
    fn from(now: Stamp) -> Heads {
        Heads { seen: None, now }
    }
}

impl Heads {
    /// Whether an entry with this stamp lies between the two heads, as far as they do not cover it.
    fn check(&self, entry: &RawEntry, stamp: Stamp) -> Result<(), Refusal> {
        if stamp > self.now {
            return Err(Refusal::StampedAhead {
                stamp,
                head: self.now,
            });
        }
        match self.seen {
            Some(seen) => seen
                .check(entry.seq, entry.epoch, stamp)
                .map_err(Refusal::StampedBeforeHead),
            None => Ok(()),
        }
    }
}

/// Applies `entries` to `start` in order, checking each as the metadata group does, at the leader's
/// stamp `stamps[i]` of the entry. The state after the last entry, or the position of the first entry
/// that is refused and why. `stamps` must have one stamp for each entry; otherwise nothing is applied
/// and the answer is a refusal at the first position that has an entry and no stamp (or a stamp and no
/// entry).
///
/// The state stands at the stamp of the newest entry. Whoever compares it with a signed head settles it to the
/// time of the head first ([`settle`]).
///
/// `heads` has the time of the signed head that covers the entries. An entry that lies after it is refused, and that
/// is an alarm: a head is signed after its entries. Example: a thief has used the cards of two contacts, and his
/// laptop waits for 14 days. A server that works for him gives the next entry the time of a day in two weeks.
/// Without this question the laptop would be in at once. Whether the head itself lies ahead of the clock is the
/// question of whoever takes the head.
///
/// The other way round, an entry that a head from yesterday does not cover did not come last month. An older stamp is
/// refused, with an alarm too: it would take a laptop out before the end of its wait, and then all its work since then
/// counts for nobody ([`SeenHead::check`]).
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
    heads: impl Into<Heads>,
) -> Result<TeamState, (usize, Refusal)> {
    let heads = heads.into();
    each(start, entries, stamps, |state, entry, stamp| {
        heads.check(entry, stamp)?;
        verify_signatures(state, entry, v, trusted, decoder)
    })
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
