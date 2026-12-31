//! What is remembered of the alerts of one server: which numbers were here, which alerts are kept, and how many more were only counted.
//!
//! An alert has the start of its watch and a number that counts up from 1. Each start is later than the one before, so the two together only rise.
//! A number stays written down when its alert goes. Example: server A sends 1, 2 and 3, and number 1 goes to make room. Somebody brings number 1
//! again a week later: it is known, and rings no second time.
//!
//! A server that was taken over can send alerts without end. Its first ones are the evidence of the break-in, so they stay, and the later ones are
//! counted: "and 312 more since 2026-12-28 02:14 UTC". Each kind of alert has places of its own ([`crate::room`]), so a program that can cause one
//! kind only leaves the places of the others free.
//!
//! What goes and was not seen by a person is always counted, a note too. Notes that say the same thing again and again are one [`Line`]: somebody signs in
//! 40 times a day from home, and once from another address. These are two lines, and the second one stays where it is.
//!
//! In a full room, whoever has the most places gives one to another. Example: an app below `azrun` starts 40 programs and fills the room. Then a program
//! starts below `azci`. It takes the place of the newest one of `azrun`, which is counted.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{alert::Weight, room::Room, tell::MOST_WAITING};

/// The alerts that are kept of one server. Each server has its own count, so a flood of one leaves the alerts of the others where they are.
pub const MOST_ALERTS: usize = 500;
/// How long the first half of a room stays after a person has seen it: somebody who works on a break-in still needs these alerts.
const SEEN_STAY_MS: u64 = 7 * 86_400_000;
/// The starts of a watch that are written down.
const MOST_STARTS: usize = 256;
/// A start that is further ahead of the clock here is not a real one.
const AHEAD_MS: u64 = 86_400_000;
/// The ranges of numbers for one start. More than one range means that a number in between has not come yet: its alert waits on the other server while one
/// that needs more rights goes first. Each alert that can wait like this has a place here, so it still counts as new when it comes.
const MOST_RANGES: usize = 192;
const _: () = assert!(MOST_RANGES > MOST_WAITING / 2);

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
    /// the key of the server, would make its real watch unheard. What any program can cause comes late too, when a sign-in went ahead of it.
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
    /// Its room is full: the ones that are kept there weigh more, or came first.
    Counted,
}

/// Alerts that are one line: the newest one is kept and stands for all. The times are those of the server that saw it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// The same for all alerts of the line, and for no other alert of the network.
    pub name: String,
    pub first_ms: u64,
    pub last_ms: u64,
    pub times: u64,
}

impl Line {
    /// Example: `37x, 2026-12-28 02:14 UTC - 2026-12-29 08:00 UTC`.
    #[must_use]
    pub fn words(&self) -> String {
        format!("{}x, {} - {}", self.times, clock(self.first_ms), clock(self.last_ms))
    }
}

/// A kept alert, as far as the choice who goes needs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Short {
    pub at: At,
    pub room: Room,
    pub weight: Weight,
    pub came_ms: u64,
    pub line: Option<Line>,
    /// Who made it ([`crate::alert::What::maker`]).
    pub maker: String,
}

/// Whether an alert that a person has seen may go for another one: the first half of a room stays for a while.
fn may_go(room: Room, now_ms: u64) -> impl FnMut(&&Short) -> bool {
    let mut first = 0;
    move |kept| {
        let stays = first < room.places() / 2 && now_ms.saturating_sub(kept.came_ms) < SEEN_STAY_MS;
        first += usize::from(stays);
        !stays
    }
}

/// The newest alert of the one who has the most places in a full room, when the maker of the new alert has fewer. It never weighs more than the new one.
fn of_the_loudest<'a>(room: &'a [Short], new: &Short) -> Option<&'a Short> {
    let mut places: BTreeMap<&str, usize> = BTreeMap::new();
    room.iter().for_each(|kept| *places.entry(&kept.maker).or_default() += 1);
    let own = places.get(new.maker.as_str()).copied().unwrap_or(0);
    let (loudest, _) = places.into_iter().max_by_key(|(_, count)| *count).filter(|(_, count)| *count > own + 1)?;
    room.iter().rev().find(|kept| kept.maker == loudest && kept.weight <= new.weight)
}

/// The alerts of one weight that were only counted, since a person looked at the ones of this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct More {
    pub count: u64,
    /// When the first one of them came.
    pub since_ms: u64,
    /// What each of them weighs. Three hundred notes do not look like three hundred critical alerts.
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
    /// At most one of each weight, the heaviest first.
    more: Vec<More>,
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
    pub fn more(&self) -> &[More] {
        &self.more
    }

    /// A person has looked at alerts of this server. The count of the ones that ring goes when all kept ones that ring are seen, the count of the notes
    /// when all are. Whether a count went.
    pub fn see_more(&mut self, is_seen: &dyn Fn(At) -> bool) -> bool {
        let (before, kept) = (self.more.len(), &self.kept);
        self.more.retain(|more| !kept.iter().filter(|kept| kept.weight > Weight::Note || more.weight == Weight::Note).all(|kept| is_seen(kept.at)));
        self.more.len() < before
    }

    /// The lines that are here, each with the alert that stands for it.
    pub fn lines(&self) -> impl Iterator<Item = (At, &Line)> {
        self.kept.iter().filter_map(|kept| Some((kept.at, kept.line.as_ref()?)))
    }

    /// Counts an alert that has no place. A line counts as one.
    fn count(&mut self, short: &Short) {
        let since_ms = short.line.as_ref().map_or(short.came_ms, |line| line.first_ms.min(short.came_ms));
        match self.more.iter_mut().find(|more| more.weight == short.weight) {
            Some(more) => (more.count, more.since_ms) = (more.count.saturating_add(1), more.since_ms.min(since_ms)),
            None => self.more.push(More { count: 1, since_ms, weight: short.weight }),
        }
        self.more.sort_by_key(|more| std::cmp::Reverse(more.weight));
    }

    /// Puts the alert into its line, when that is here. The alert that stood for the line until now goes.
    fn join(&mut self, new: &mut Short) -> Option<At> {
        let line = new.line.as_mut()?;
        let (place, held) = self.kept.iter().enumerate().find_map(|(place, kept)| Some((place, kept.line.as_ref().filter(|held| held.name == line.name)?)))?;
        (line.first_ms, line.last_ms) = (line.first_ms.min(held.first_ms), line.last_ms.max(held.last_ms));
        line.times = line.times.saturating_add(held.times);
        Some(self.kept.remove(place).at)
    }

    /// How many alerts about something that nobody has seen yet still find a place in this room, without one of them that is only counted.
    #[must_use]
    pub fn free(&self, room: Room, now_ms: u64, is_seen: &dyn Fn(At) -> bool) -> usize {
        let taken = self.kept.iter().filter(|kept| kept.room == room);
        let seen = taken.clone().filter(|kept| is_seen(kept.at)).filter(may_go(room, now_ms)).count();
        room.places().saturating_sub(taken.count()) + seen
    }

    /// Writes down an alert that has not been here. What becomes of it, and which kept one of the same room goes to make a place.
    pub fn take(&mut self, mut new: Short, is_seen: &dyn Fn(At) -> bool) -> (How, Option<At>) {
        self.write_down(new.at, new.came_ms);
        if let Some(out) = self.join(&mut new) {
            self.kept.push(new);
            return (How::Kept, Some(out));
        }
        let room: Vec<Short> = self.kept.iter().filter(|kept| kept.room == new.room).cloned().collect();
        if room.len() < new.room.places() {
            self.kept.push(new);
            return (How::Kept, None);
        }
        let mut out = room.iter().find(|kept| kept.weight == Weight::Note);
        out.iter().filter(|kept| !is_seen(kept.at)).for_each(|kept| self.count(kept));
        // a note never takes the place of something that weighs more
        if out.is_none() && new.weight > Weight::Note {
            out = room.iter().filter(|kept| is_seen(kept.at)).find(may_go(new.room, new.came_ms));
        }
        if out.is_none() {
            // the newest of the lighter ones: also of these the first ones stay longest
            out = room.iter().rev().find(|kept| kept.weight < new.weight).or_else(|| of_the_loudest(&room, &new));
            out.iter().for_each(|kept| self.count(kept));
        }
        let Some(out) = out else {
            self.count(&new);
            return (How::Counted, None);
        };
        self.kept.retain(|kept| kept != out);
        self.kept.push(new);
        (How::Kept, Some(out.at))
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
