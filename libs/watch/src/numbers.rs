//! What is remembered of the alerts of one server: which numbers were here, which alerts are kept, and how many more were only counted.
//!
//! An alert has the start of its watch and a number that counts up from 1. Each start is later than the one before, so the two together only rise.
//! A number stays written down when its alert goes. Example: server A sends 1, 2 and 3, and number 1 goes to make room. Somebody brings number 1
//! again a week later: it is known, and rings no second time.
//!
//! A server that was taken over can send alerts without end. Its first ones are the evidence of the break-in, so they stay, and the later ones are
//! counted: "and 312 more since 2026-12-28 02:14 UTC".

use serde::{Deserialize, Serialize};

use crate::alert::Weight;

/// The alerts that are kept of one server. Each server has its own count, so a flood of one leaves the alerts of the others where they are.
pub const MOST_ALERTS: usize = 500;
/// The notes that go at once when there is no room.
const NOTES_AT_ONCE: usize = 100;
/// The other alerts that go at once.
const AT_ONCE: usize = 10;
/// How long the first alerts stay that a person has seen, and how many of them: somebody who works on a break-in still needs them.
const SEEN_STAY_MS: u64 = 7 * 86_400_000;
const FIRST_SEEN: usize = 100;
/// The starts of a watch that are written down.
const MOST_STARTS: usize = 256;
/// A start that is further ahead of the clock here is not a real one.
const AHEAD_MS: u64 = 86_400_000;
/// The ranges of numbers for one start. More than one range means that a number in between has not come yet.
const MOST_RANGES: usize = 64;

/// Where an alert stands in the order of its server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct At {
    pub boot: u64,
    pub number: u64,
}

/// What a number means here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// Higher than all before.
    New,
    /// Lower than the highest one, and it was never here. It is kept and rings: otherwise one alert with a very high number, signed by somebody who has
    /// the key of the server, would make its real watch unheard.
    Late,
    /// It was here, and may have gone since.
    Before,
    /// Of a start so long ago that its numbers are no longer written down. It is counted, and the watch of this server tells it.
    Forgotten,
}

/// Whether an alert came in its turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Order {
    InTurn,
    /// One with a higher number was here first.
    Late,
}

/// What became of an alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Kept,
    /// It was here before.
    Before,
    /// There is no room: the ones that are kept weigh more, or came first.
    Counted,
}

/// A kept alert, as far as the choice who goes needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Short {
    pub at: At,
    pub weight: Weight,
    pub came_ms: u64,
}

/// The alerts that were only counted, since a person looked at the ones of this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct More {
    pub count: u64,
    /// When the first one of them came.
    pub since_ms: u64,
    /// The most that one of them weighs.
    pub weight: Weight,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Start {
    boot: u64,
    /// From and to, both included, in their order.
    seen: Vec<(u64, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Numbers {
    /// All alerts of this start and of earlier ones count as known.
    forgotten: u64,
    /// In their order.
    starts: Vec<Start>,
    /// In the order in which they came.
    kept: Vec<Short>,
    more: Option<More>,
    /// How many alerts came from a start that is forgotten. It only rises.
    unknown: u64,
}

impl Numbers {
    #[must_use]
    pub fn turn(&self, at: At) -> Turn {
        if at.boot <= self.forgotten {
            return Turn::Forgotten;
        }
        let was_here = self.starts.iter().any(|start| start.boot == at.boot && start.seen.iter().any(|(from, to)| (*from..=*to).contains(&at.number)));
        let highest = self.starts.last().and_then(|start| Some(At { boot: start.boot, number: start.seen.last()?.1 }));
        if was_here {
            return Turn::Before;
        }
        match highest {
            Some(highest) if at < highest => Turn::Late,
            Some(_) | None => Turn::New,
        }
    }

    fn write_down(&mut self, at: At, now_ms: u64) {
        let place = self.starts.binary_search_by_key(&at.boot, |start| start.boot).unwrap_or_else(|place| {
            self.starts.insert(place, Start { boot: at.boot, seen: Vec::new() });
            place
        });
        let seen = &mut self.starts[place].seen;
        seen.push((at.number, at.number));
        seen.sort_unstable();
        let mut joined: Vec<(u64, u64)> = Vec::with_capacity(seen.len());
        for (from, to) in seen.iter().copied() {
            match joined.last_mut() {
                Some(last) if from <= last.1.saturating_add(1) => last.1 = last.1.max(to),
                Some(_) | None => joined.push((from, to)),
            }
        }
        // the oldest gap is given up: its numbers count as known
        while joined.len() > MOST_RANGES {
            let (from, _) = joined.remove(0);
            joined[0].0 = from;
        }
        *seen = joined;
        if self.starts.len() > MOST_STARTS {
            // Somebody with the key of the server can sign starts of the year 3000. They go first: otherwise the real watch would be unknown until then.
            match self.starts.last() {
                Some(last) if last.boot > now_ms.saturating_add(AHEAD_MS) => self.starts.truncate(MOST_STARTS),
                Some(_) | None => self.forgotten = self.starts.remove(0).boot,
            }
        }
    }

    /// How many of the alerts 1 to `count` of a start were here.
    #[must_use]
    pub fn were_here(&self, boot: u64, count: u64) -> u64 {
        let of_start = self.starts.iter().filter(|start| start.boot == boot).flat_map(|start| &start.seen);
        // both come from another server: any number is possible, the highest one too, so 1 is added after the subtraction
        of_start.filter_map(|(from, to)| (*to).min(count).checked_sub((*from).max(1))).fold(0, |sum, more| sum.saturating_add(more).saturating_add(1))
    }

    /// An alert of a forgotten start came.
    pub fn count_unknown(&mut self) {
        self.unknown = self.unknown.saturating_add(1);
    }

    #[must_use]
    pub fn unknown(&self) -> u64 {
        self.unknown
    }

    #[must_use]
    pub fn more(&self) -> Option<More> {
        self.more
    }

    /// A person has looked at the alerts of this server. Whether there was a count.
    pub fn see_more(&mut self) -> bool {
        self.more.take().is_some()
    }

    /// Whether a person has seen all kept alerts that ring.
    #[must_use]
    pub fn are_all_seen(&self, is_seen: &dyn Fn(At) -> bool) -> bool {
        self.kept.iter().filter(|kept| kept.weight > Weight::Note).all(|kept| is_seen(kept.at))
    }

    fn count(&mut self, short: &Short) {
        let more = self.more.get_or_insert(More { count: 0, since_ms: short.came_ms, weight: short.weight });
        *more = More { count: more.count.saturating_add(1), since_ms: more.since_ms.min(short.came_ms), weight: more.weight.max(short.weight) };
    }

    /// Writes down an alert that has not been here. What becomes of it, and which kept ones go to make room.
    pub fn take(&mut self, new: Short, is_seen: &dyn Fn(At) -> bool) -> (How, Vec<At>) {
        self.write_down(new.at, new.came_ms);
        if self.kept.len() < MOST_ALERTS {
            self.kept.push(new);
            return (How::Kept, Vec::new());
        }
        let mut out: Vec<Short> = self.kept.iter().filter(|kept| kept.weight == Weight::Note).take(NOTES_AT_ONCE).copied().collect();
        // a note never takes the place of something that weighs more
        if out.is_empty() && new.weight > Weight::Note {
            let mut first = 0;
            let may_go = |kept: &&Short| {
                let stays = first < FIRST_SEEN && new.came_ms.saturating_sub(kept.came_ms) < SEEN_STAY_MS;
                first += usize::from(stays);
                !stays
            };
            out = self.kept.iter().filter(|kept| is_seen(kept.at)).filter(may_go).take(AT_ONCE).copied().collect();
        }
        if out.is_empty() {
            // the newest of the lighter ones: also of these the first ones stay longest
            out = self.kept.iter().rev().filter(|kept| kept.weight < new.weight).take(AT_ONCE).copied().collect();
            out.iter().for_each(|kept| self.count(kept));
        }
        if out.is_empty() {
            self.count(&new);
            return (How::Counted, Vec::new());
        }
        self.kept.retain(|kept| !out.contains(kept));
        self.kept.push(new);
        (How::Kept, out.into_iter().map(|kept| kept.at).collect())
    }
}

/// A time as `2026-12-28 02:14 UTC`.
#[must_use]
pub fn clock(ms: u64) -> String {
    let minutes = ms / 60_000;
    // days since 1 March of the year 0; the leap day is then the last day of a year (Howard Hinnant, "chrono-compatible low-level date algorithms")
    let days = minutes / 1_440 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let year = era * 400 + year + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", minutes / 60 % 24, minutes % 60)
}

#[cfg(test)]
#[path = "numbers_test.rs"]
mod tests;
