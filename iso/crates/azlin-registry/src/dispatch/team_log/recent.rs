//! The states of the teams that a server used last, up to a limit.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use azlin_teamlog::TeamState;

use super::state::TeamStates;
use crate::entries::LogMark;

/// The memory of a server for the states of teams. The program makes one at its start and hands it to the orders and to the questions.
///
/// The limit counts members, devices and groups, because a state grows with them: each member and each device has about 8 KB of public
/// keys. The state that was used last always stays, also when it is larger than the limit alone. Otherwise a server would read the whole
/// log of its largest account again for each question.
#[derive(Debug)]
pub struct RecentTeams {
    most: usize,
    /// The one that was used last is the last one.
    held: Mutex<Vec<Held>>,
}

#[derive(Debug)]
struct Held {
    mark: LogMark,
    size: usize,
    state: Arc<TeamState>,
}

impl RecentTeams {
    /// A memory for teams with `most` members, devices and groups together. 20,000 of them take about 160 MB.
    #[must_use]
    pub const fn new(most: usize) -> RecentTeams {
        RecentTeams {
            most,
            held: Mutex::new(Vec::new()),
        }
    }

    /// Whoever panicked while he held the lock left a list whose states are still right: each is found by its whole mark.
    fn held(&self) -> MutexGuard<'_, Vec<Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The state itself counts as one, so there is no way to keep any number of small ones.
fn size_of(state: &TeamState) -> usize {
    let people = state.members().count();
    let devices = state.devices().count();
    people
        .saturating_add(1)
        .saturating_add(devices)
        .saturating_add(state.groups().len())
}

impl TeamStates for RecentTeams {
    fn at(&self, mark: &LogMark) -> Option<Arc<TeamState>> {
        let mut held = self.held();
        let place = held.iter().position(|one| one.mark == *mark)?;
        let one = held.remove(place);
        let state = Arc::clone(&one.state);
        held.push(one);
        Some(state)
    }

    fn keep(&self, mark: &LogMark, state: Arc<TeamState>) {
        let size = size_of(&state);
        let mut held = self.held();
        held.retain(|one| one.mark != *mark);
        // The state before the newest change is asked for by questions that began before it, so it is not thrown away at once.
        held.push(Held {
            mark: mark.clone(),
            size,
            state,
        });
        let mut all = held
            .iter()
            .fold(0usize, |sum, one| sum.saturating_add(one.size));
        while all > self.most && held.len() > 1 {
            all = all.saturating_sub(held.remove(0).size);
        }
    }
}

#[cfg(test)]
#[path = "recent_test.rs"]
mod tests;
