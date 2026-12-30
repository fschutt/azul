//! What the repair does when a disk or a server serves again: when a return stops a pass that runs, how often the
//! passes after it look for the shards that were written around the disk, and up to which time those were written.
//!
//! A pass that runs works with a view in which the disk is away, so a return stops it and the next pass begins at
//! once. But a server that comes and goes every 20 seconds must not stop every pass before it has rebuilt anything.
//! One example: another disk is dead, and its groups are at 4 of 6. So a stop is followed by work: every group at 4
//! of 6 is through, and then [`LEAST_REST`] passes or the pass ends, before a return stops one again. A return in
//! that time waits, and is not forgotten.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use azlin_proto::placement::{ClusterMap, DiskId};
use azlin_proto::units::{NodeClock, Secs, UnixSecs};
use tokio::time::Instant;

/// So many passes in a row that move nothing look first for what was written around a disk that is back. A server
/// that has just started may answer and not take a shard yet, so one look is not enough. They are 5 seconds apart.
pub(super) const LOOKS: u32 = 6;

/// So long after a return the writers may still go around the disk: each server hears of the return at its own next
/// look. What is written later than that waits for the ordinary way home, so there is an end also when somebody
/// writes all the time.
pub(super) const LATE_WRITERS_SECS: Secs = Secs::new(30);

/// How long the groups at 5 of 6, and what comes after them, are worked on before a return stops a pass again.
pub(super) const LEAST_REST: Duration = Duration::from_secs(120);

/// What had happened when somebody looked. A pass gets it from the moment before its view was made, so it knows
/// whether something changed since.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    /// How often it changed which disks are away.
    changes: u64,
    /// How often one of them came back.
    returns: u64,
}

/// Whether a return stops the pass that runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Turn {
    #[default]
    Stops,
    /// The last one stopped a pass, and there may be groups at 4 of 6 that nobody has worked on since.
    Waits,
    /// These groups are through since then.
    WaitsSince(Instant),
}

/// Whether the pass that runs has to end now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) enum Goes {
    On,
    Ends,
}

/// What the passes look for first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Homecomers {
    /// Shards that were written later are not of this return.
    pub until: UnixSecs<NodeClock>,
    looks: u32,
}

/// What came of such a look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// All of them are at home.
    Done,
    /// Some went home, and others wait.
    Moved,
    /// Some wait, and none went home.
    Stuck,
}

#[derive(Debug, Default)]
struct State {
    /// The disks that were away at the last look; none before the first.
    away: Option<BTreeSet<DiskId>>,
    seen: Seen,
    /// What the pass that began last knows of.
    pass: Seen,
    homecomers: Option<Homecomers>,
    turn: Turn,
}

#[derive(Debug, Default)]
pub(super) struct Returns {
    state: Mutex<State>,
}

/// What [`Returns::look`] saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Change {
    Nothing,
    /// Other disks are away than before, and none came back.
    Others,
    /// These serve again. The pass that runs has to end or not.
    Back(Vec<DiskId>, Goes),
    /// A disk came back before and had to wait. It is its turn now, and the pass that runs has to end.
    Waited,
}

impl Returns {
    /// Takes in which disks are away at `now`.
    pub fn look(
        &self,
        away: BTreeSet<DiskId>,
        map: &ClusterMap,
        now: UnixSecs<NodeClock>,
    ) -> Change {
        let mut state = self.held();
        if state.away.as_ref() == Some(&away) {
            return match state.give_way() {
                Goes::On => Change::Nothing,
                Goes::Ends => Change::Waited,
            };
        }
        let Some(before) = state.away.replace(away.clone()) else {
            return Change::Nothing;
        };
        state.seen.changes = state.seen.changes.saturating_add(1);
        // a disk that the operator took out of the map is not back
        let back = before.difference(&away).copied();
        let back: Vec<DiskId> = back.filter(|disk| map.disk(*disk).is_some()).collect();
        if back.is_empty() {
            return Change::Others;
        }
        state.seen.returns = state.seen.returns.saturating_add(1);
        state.homecomers = Some(Homecomers {
            until: now.plus(LATE_WRITERS_SECS),
            looks: LOOKS,
        });
        Change::Back(back, state.stop_if_its_turn())
    }

    pub fn seen(&self) -> Seen {
        self.held().seen
    }

    /// A pass begins, and `seen` is from before its view.
    pub fn begins(&self, seen: Seen) {
        self.held().pass = seen;
    }

    /// What this pass looks for first. `None` when there is nothing, and when a disk came back after the pass took
    /// its view: that is for the next pass, whose view knows the disk.
    pub fn take(&self, seen: Seen) -> Option<Homecomers> {
        let mut state = self.held();
        if state.seen.returns != seen.returns {
            return None;
        }
        state.homecomers.take()
    }

    /// How a look ended. Whether the next pass should come soon for another one.
    pub fn looked(&self, seen: Seen, before: Homecomers, look: Look) -> bool {
        let looks = match look {
            Look::Done => 0,
            Look::Moved => before.looks,
            Look::Stuck => before.looks.saturating_sub(1),
        };
        let mut state = self.held();
        // a disk that came back meanwhile begins anew
        if state.seen.returns == seen.returns {
            let next = Homecomers { looks, ..before };
            state.homecomers = (looks > 0).then_some(next);
        }
        state.homecomers.is_some()
    }

    /// The groups at 4 of 6 are through in the pass that runs.
    pub fn urgent_done(&self) {
        let mut state = self.held();
        if state.turn == Turn::Waits {
            state.turn = Turn::WaitsSince(Instant::now());
        }
    }

    /// Whether the pass ends now for a disk that came back after its view was made and had to wait.
    pub fn give_way(&self) -> Goes {
        self.held().give_way()
    }

    /// A pass went to its end.
    pub fn pass_ended(&self) {
        self.held().turn = Turn::Stops;
    }

    /// The state is whole after every step, so it still holds when somebody panicked beside it.
    fn held(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl State {
    fn give_way(&mut self) -> Goes {
        if self.seen.returns == self.pass.returns {
            Goes::On
        } else {
            self.stop_if_its_turn()
        }
    }

    fn stop_if_its_turn(&mut self) -> Goes {
        match self.turn {
            Turn::Waits => Goes::On,
            Turn::WaitsSince(at) if at.elapsed() < LEAST_REST => Goes::On,
            Turn::Stops | Turn::WaitsSince(_) => {
                self.turn = Turn::Waits;
                Goes::Ends
            }
        }
    }
}

#[cfg(test)]
#[path = "returns_test.rs"]
mod tests;
