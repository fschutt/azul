//! Whether another server is up, from its answers and failures: a standing that does not flap. No clock: the time comes in.

use std::{collections::VecDeque, fmt, sync::Arc};

use crate::peer::Failed;

/// The failures in a row after which a server is down.
pub const DOWN_AFTER: u32 = 3;
/// The good answers in a row after which a server that was down is up again.
pub const UP_AFTER: u32 = 3;
/// The same for a server that went down [`FLAPS`] times within [`FLAP_SECONDS`].
pub const UP_AFTER_FLAPS: u32 = 15;
pub const FLAPS: usize = 3;
pub const FLAP_SECONDS: u64 = 300;

/// How another server stands. `why` is what came of the last question about it, `tries` how many in a row had no good answer.
#[must_use]
#[derive(Clone, Debug, Default)]
pub enum Standing {
    /// Nobody has asked it yet.
    #[default]
    NotAsked,
    /// It has never given a good answer here; the first question went out at `since`.
    NoWord { since: u64, tries: u32, why: Arc<Failed> },
    /// It answers, since then without a miss.
    Up { since: u64 },
    /// It counts as up, and gives no good answer since then.
    Doubtful { since: u64, tries: u32, why: Arc<Failed> },
    /// It was up, and gives no good answer since then.
    Down { since: u64, tries: u32, why: Arc<Failed> },
    /// It counts as down, and has given `good` good answers in a row since then.
    Returning { since: u64, good: u32 },
    /// The signed list names it no more.
    Removed,
}

impl Standing {
    /// Whether questions go to it.
    #[must_use]
    pub const fn is_up(&self) -> bool {
        match self {
            Standing::Up { .. } | Standing::Doubtful { .. } => true,
            Standing::NotAsked | Standing::NoWord { .. } | Standing::Down { .. } | Standing::Returning { .. } | Standing::Removed => false,
        }
    }

    /// Whether [`Standing::is_up`] is more than a guess: it has answered, or failed often enough.
    #[must_use]
    pub const fn is_known(&self) -> bool {
        match self {
            Standing::NotAsked => false,
            Standing::NoWord { tries, .. } => *tries >= DOWN_AFTER,
            Standing::Up { .. } | Standing::Doubtful { .. } | Standing::Down { .. } | Standing::Returning { .. } | Standing::Removed => true,
        }
    }
}

impl fmt::Display for Standing {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Standing::NotAsked => out.write_str("not asked yet"),
            Standing::NoWord { why, .. } => write!(out, "no answer yet: {why}"),
            Standing::Up { .. } => out.write_str("up"),
            Standing::Doubtful { why, .. } => write!(out, "up, but the last answer is missing: {why}"),
            Standing::Down { why, .. } => write!(out, "down: {why}"),
            Standing::Returning { good, .. } => write!(out, "down, answers again ({good})"),
            Standing::Removed => out.write_str("removed from the list of servers"),
        }
    }
}

/// What one answer or failure changes.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Same,
    /// It counts as up from now on.
    Up,
    /// It counts as down from now on.
    Down,
}

/// The standing of one server with what decides about the next one. One answer brings up a server that was never seen; [`DOWN_AFTER`] failures in a row take
/// one down, and [`UP_AFTER`] good answers bring it back, or [`UP_AFTER_FLAPS`] when it went down often.
#[derive(Debug, Default)]
pub struct Watch {
    standing: Standing,
    /// When it went down, the last [`FLAPS`] times.
    drops: VecDeque<u64>,
}

impl Watch {
    pub const fn standing(&self) -> &Standing {
        &self.standing
    }

    fn is_flapping(&self, now: u64) -> bool {
        self.drops.len() >= FLAPS && self.drops.front().is_some_and(|first| now.saturating_sub(*first) < FLAP_SECONDS)
    }

    /// Whether the next answers decide something: a server that is up missed one, or one that was down answers again. One that goes up and
    /// down all the time is not asked faster for it.
    #[must_use]
    pub fn is_turning(&self, now: u64) -> bool {
        match self.standing {
            Standing::Doubtful { .. } => true,
            Standing::Returning { .. } => !self.is_flapping(now),
            Standing::NotAsked | Standing::NoWord { .. } | Standing::Up { .. } | Standing::Down { .. } | Standing::Removed => false,
        }
    }

    /// Notes a good answer or a failure at `now`.
    pub fn note(&mut self, result: Result<(), Failed>, now: u64) -> Change {
        let before = std::mem::take(&mut self.standing);
        let (standing, change) = match result {
            Ok(()) => self.answered(before, now),
            Err(why) => self.failed(before, Arc::new(why), now),
        };
        self.standing = standing;
        change
    }

    fn answered(&self, before: Standing, now: u64) -> (Standing, Change) {
        let (since, good) = match before {
            Standing::Removed => return (Standing::Removed, Change::Same),
            Standing::NotAsked | Standing::NoWord { .. } => return (Standing::Up { since: now }, Change::Up),
            Standing::Up { since } => return (Standing::Up { since }, Change::Same),
            Standing::Doubtful { .. } => return (Standing::Up { since: now }, Change::Same),
            Standing::Down { .. } => (now, 1),
            Standing::Returning { since, good } => (since, good.saturating_add(1)),
        };
        let needed = if self.is_flapping(now) { UP_AFTER_FLAPS } else { UP_AFTER };
        if good < needed { (Standing::Returning { since, good }, Change::Same) } else { (Standing::Up { since: now }, Change::Up) }
    }

    fn failed(&mut self, before: Standing, why: Arc<Failed>, now: u64) -> (Standing, Change) {
        match before {
            Standing::Removed => (Standing::Removed, Change::Same),
            Standing::NotAsked => (Standing::NoWord { since: now, tries: 1, why }, Change::Same),
            Standing::NoWord { since, tries, .. } => (Standing::NoWord { since, tries: tries.saturating_add(1), why }, Change::Same),
            Standing::Up { .. } => (Standing::Doubtful { since: now, tries: 1, why }, Change::Same),
            Standing::Doubtful { since, tries, .. } if tries.saturating_add(1) < DOWN_AFTER => (Standing::Doubtful { since, tries: tries + 1, why }, Change::Same),
            Standing::Doubtful { since, tries, .. } => {
                self.drops.push_back(now);
                while self.drops.len() > FLAPS {
                    self.drops.pop_front();
                }
                (Standing::Down { since, tries: tries.saturating_add(1), why }, Change::Down)
            }
            Standing::Down { since, tries, .. } => (Standing::Down { since, tries: tries.saturating_add(1), why }, Change::Same),
            Standing::Returning { .. } => (Standing::Down { since: now, tries: 1, why }, Change::Same),
        }
    }
}

#[cfg(test)]
#[path = "standing_test.rs"]
mod tests;
