//! In which hours a drive held something, and how much each day: the leader's `bucket_fill` rows, and what a reader makes
//! of them. An operator looks at them for one drive, when a customer writes and wants money back.
//!
//! The leader looks once an hour. Its first look of a day names every bucket that holds something, with its bytes, and
//! writes one row more that names no bucket: "this look is complete". Each later look writes only the buckets that began
//! to hold something or hold nothing any more. So there is about one row a day for a bucket in use and none for an empty
//! one, and an hour without a look can be told from an hour in which nothing was there.
//!
//! The bytes are sealed to the block's key, as `bucket_frozen` has them: the database holds no bucket's size in the clear.
//! What it shows is on which days a bucket held something.

use std::collections::{BTreeMap, BTreeSet};

use crate::hrana::Stmt;
use crate::units::{ByteSize, NodeClock, Secs, UnixSecs};

/// A time on the clock of the leader that looked.
type Stamp = UnixSecs<NodeClock>;

/// The seconds of an hour, and the hours of a day.
const HOUR: i64 = 3_600;
const DAY_HOURS: i64 = 24;

/// The bucket of the row that says "this look is complete".
pub const COMPLETE: &str = "";

/// What the leader wrote so far: of which day its last complete look is, and which buckets held something then.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    day: Option<i64>,
    holding: BTreeSet<String>,
}

/// What one look writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    /// The start of its hour.
    pub at: Stamp,
    /// It names every bucket that holds something.
    pub complete: bool,
    /// A bucket and its bytes; 0: it holds nothing any more.
    pub rows: Vec<(String, u64)>,
    /// What the leader has seen once these rows are written.
    pub seen: Seen,
}

/// The hour `t` is in, counted from 1970.
fn hour_of(t: Stamp) -> i64 {
    t.get().div_euclid(HOUR)
}

fn start_of(hour: i64) -> Stamp {
    Stamp::new(hour * HOUR)
}

/// The look at `buckets` (each with its bytes) at `now`, after `seen`.
#[must_use]
pub fn look(buckets: &BTreeMap<String, u64>, seen: &Seen, now: Stamp) -> Look {
    let hour = hour_of(now);
    let day = hour.div_euclid(DAY_HOURS);
    let holding: BTreeSet<String> = buckets
        .iter()
        .filter(|(_, bytes)| **bytes > 0)
        .map(|(name, _)| name.clone())
        .collect();
    let complete = seen.day != Some(day);
    let bytes = |name: &String| (name.clone(), buckets.get(name).copied().unwrap_or(0));
    let rows = if complete {
        holding.iter().map(bytes).collect()
    } else {
        holding
            .symmetric_difference(&seen.holding)
            .map(bytes)
            .collect()
    };
    Look {
        at: start_of(hour),
        complete,
        rows,
        seen: Seen {
            day: Some(day),
            holding,
        },
    }
}

/// The row of `bucket` in `block` at the hour `at`; `sealed`: its bytes, sealed, or nothing for [`COMPLETE`].
#[must_use]
pub fn insert(block: i64, bucket: &str, at: Stamp, sealed: &str) -> Stmt {
    Stmt::new(
        format!(
            "insert or replace into bucket_fill(block_id, bucket, at, sealed, received_at) values(?1,?2,?3,?4,{})",
            crate::control::DB_NOW_SQL
        ),
        crate::args![block, bucket, at, sealed],
    )
}

/// The hours of one bucket, as its rows say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fill {
    /// The hours of the complete looks at its block.
    looks: BTreeSet<i64>,
    /// Its bytes at the hours it has a row for.
    bytes: BTreeMap<i64, u64>,
    /// The newest hour a leader of its block is known to have been there.
    newest: Option<i64>,
}

/// How long a bucket held something.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hours {
    /// Hours in which it held something.
    pub held: u32,
    /// Hours nobody looked.
    pub unknown: u32,
}

impl Hours {
    /// The hours that count as used: an hour nobody looked at is one of them.
    #[must_use]
    pub const fn used(self) -> Secs {
        Secs::hours(self.held as u64 + self.unknown as u64)
    }
}

impl Fill {
    /// From the times of the complete looks and the bucket's own rows (a time and its bytes).
    #[must_use]
    pub fn new(
        looks: impl IntoIterator<Item = Stamp>,
        rows: impl IntoIterator<Item = (Stamp, u64)>,
    ) -> Fill {
        Fill {
            looks: looks.into_iter().map(hour_of).collect(),
            bytes: rows
                .into_iter()
                .map(|(t, bytes)| (hour_of(t), bytes))
                .collect(),
            newest: None,
        }
    }

    /// The same, and a leader of its block was there at `at`: the looks that found nothing new leave no row.
    #[must_use]
    pub fn looked(mut self, at: Stamp) -> Fill {
        self.newest = self.newest.max(Some(hour_of(at)));
        self
    }

    /// The hours from `from` to `to`, the begun ones included. The hour in which the bucket was found
    /// empty again counts as one that held something.
    #[must_use]
    pub fn hours(&self, from: Stamp, to: Stamp) -> Hours {
        let mut out = Hours::default();
        if to <= from {
            return out;
        }
        let (first, last) = (hour_of(from), hour_of(to.minus(Secs::new(1))));
        // the day before is read too: what was there at midnight is there until somebody looks
        let start = (first.div_euclid(DAY_HOURS) - 1) * DAY_HOURS;
        let mut holds = None;
        for hour in start..=last {
            let midnight = hour.div_euclid(DAY_HOURS) * DAY_HOURS;
            let looked = self
                .looks
                .range(midnight..midnight + DAY_HOURS)
                .next()
                .is_some();
            if hour == midnight && !looked {
                holds = None;
            }
            let before = holds;
            match self.bytes.get(&hour) {
                Some(bytes) => holds = Some(*bytes > 0),
                None if self.looks.contains(&hour) => holds = Some(false),
                None => {}
            }
            if hour < first {
                continue;
            }
            match (before, holds) {
                (Some(true), _) | (_, Some(true)) => out.held += 1,
                (_, None) => out.unknown += 1,
                (_, Some(false)) => {}
            }
        }
        out
    }

    /// The days with a row and the most bytes of each, by the day's start.
    #[must_use]
    pub fn days(&self) -> Vec<(Stamp, ByteSize)> {
        let mut days: BTreeMap<i64, u64> = BTreeMap::new();
        for (hour, bytes) in &self.bytes {
            let most = days
                .entry(hour.div_euclid(DAY_HOURS) * DAY_HOURS)
                .or_default();
            *most = (*most).max(*bytes);
        }
        days.into_iter()
            .filter(|(_, bytes)| *bytes > 0)
            .map(|(hour, bytes)| (start_of(hour), ByteSize::new(bytes)))
            .collect()
    }

    /// The first hour with something in it.
    #[must_use]
    pub fn first(&self) -> Option<Stamp> {
        let first = self.bytes.iter().find(|(_, bytes)| **bytes > 0)?;
        Some(start_of(*first.0))
    }

    /// The hour in which it was found empty and stayed so; none while it holds something.
    #[must_use]
    pub fn end(&self) -> Option<Stamp> {
        let (last, bytes) = self.bytes.iter().next_back()?;
        if *bytes == 0 {
            return Some(start_of(*last));
        }
        // a complete look after its last row did not name it
        self.looks.range(last + 1..).next().map(|h| start_of(*h))
    }

    /// The newest hour anybody looked.
    #[must_use]
    pub fn newest(&self) -> Option<Stamp> {
        self.looks
            .last()
            .copied()
            .max(self.bytes.keys().next_back().copied())
            .max(self.newest)
            .map(start_of)
    }
}

#[cfg(test)]
#[path = "tests/fill_tests.rs"]
mod tests;
