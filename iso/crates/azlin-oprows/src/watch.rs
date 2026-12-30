//! More than 20 orders in an hour that take something away are told to the operator (planning/architecture.md 4.1).
//!
//! Example: somebody has the map key of the operator for one night and locks one account after the other. The signatures are good, so every
//! server obeys. The operator's phone rings after the 21st.
//!
//! What counts is when this program saw an order, and not the day that stands in it: whoever signs can write any day.

use std::collections::VecDeque;

use azlin_proto::units::{AnyClock, Secs, UnixSecs};

/// How far back it counts.
pub const WINDOW: Secs = Secs::new(3_600);
/// So many in the window are still in order.
pub const MOST: usize = 20;
/// No more times than this are kept. The number that is told stops here.
const KEPT: usize = 1_000;

/// There were too many in the last hour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Many {
    /// How many, at most 1,000.
    pub count: usize,
}

/// Counts the orders of the last hour.
#[derive(Clone, Debug, Default)]
pub struct Watch {
    /// When each was seen, the oldest first.
    seen: VecDeque<UnixSecs<AnyClock>>,
    /// Whether the operator has heard of this hour already.
    told: bool,
}

impl Watch {
    #[must_use]
    pub const fn new() -> Watch {
        Watch {
            seen: VecDeque::new(),
            told: false,
        }
    }

    /// Takes in an order that this program has just seen for the first time. The answer is there once: with the one that is too many. Before
    /// the next one the hour has to have calmed down.
    ///
    /// A clock that is set back an hour does not start the count again.
    pub fn saw(&mut self, now: UnixSecs<AnyClock>) -> Option<Many> {
        let now = match self.seen.back() {
            Some(last) if *last > now => *last,
            _ => now,
        };
        let begins = now.get().saturating_sub(WINDOW.to_i64());
        while self.seen.front().is_some_and(|seen| seen.get() <= begins) {
            self.seen.pop_front();
        }
        if self.seen.len() < MOST {
            self.told = false;
        }
        if self.seen.len() == KEPT {
            self.seen.pop_front();
        }
        self.seen.push_back(now);
        let count = self.seen.len();
        if count <= MOST || self.told {
            return None;
        }
        self.told = true;
        Some(Many { count })
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
