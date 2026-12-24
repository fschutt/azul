//! Which tables were written, and which ones a page reads.
//!
//! Each table of a site has a bit (the ones past the 63rd share the last). Every statement of the app and of visitors that comes through the
//! relay counts a tick up and notes it at the bits of its tables. That is all that a statement pays. A page notes the tick at which its
//! render began and, at its end, the bits that were read since: other requests may have read more tables in that time, so a page may be made
//! again without need, and never the other way round. A page is out of date when one of its bits was written after its tick.
//!
//! What cannot be told: a statement whose tables cannot be read counts for all of them. A database that is not reached through the relay
//! shows nothing here; the pages of such a site go by the clock, and by the requests that change something ([`Marks::all_changed`]).

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        PoisonError, RwLock,
    },
};

use crate::sqlgate::{
    effect::{effect, housekeeping, Effect, TRANSACTION_MS},
    resultcache::Tables,
};

/// The bit that the tables past the 63rd share.
const LAST: u32 = 63;
/// A table whose writes changed none of this many pages in a row is a quiet one: the pages wait longer for it.
const QUIET_AFTER: u32 = 256;
/// The longest a page waits because of a write, whatever the table.
pub const LONGEST_WAIT_MS: u64 = 300_000;

/// The tables a page reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reads {
    pub bits: u64,
    /// A statement could not be read: the page may read any table.
    pub all: bool,
}

impl Reads {
    /// What both read.
    #[must_use]
    pub fn and(self, other: Reads) -> Reads {
        Reads { bits: self.bits | other.bits, all: self.all || other.all }
    }

    /// Whether a table is known that the page reads.
    #[must_use]
    pub fn is_none(self) -> bool {
        self.bits == 0 && !self.all
    }
}

/// The ticks of one site.
#[derive(Debug)]
pub struct Marks {
    tick: AtomicU64,
    wrote: [AtomicU64; 64],
    /// The time of the last write of each table, for the end of a transaction.
    wrote_ms: [AtomicU64; 64],
    read: [AtomicU64; 64],
    wrote_all: AtomicU64,
    read_all: AtomicU64,
    /// How many pages in a row were made again for this table and came out the same.
    quiet: [AtomicU32; 64],
    names: RwLock<HashMap<String, u32>>,
}

impl Default for Marks {
    fn default() -> Marks {
        let zeros = || std::array::from_fn(|_| AtomicU64::new(0));
        Marks { tick: AtomicU64::new(1), wrote: zeros(), wrote_ms: zeros(), read: zeros(), wrote_all: AtomicU64::new(0), read_all: AtomicU64::new(0), quiet: std::array::from_fn(|_| AtomicU32::new(0)), names: RwLock::default() }
    }
}

impl Marks {
    /// The tick now, for the start of a render.
    #[must_use]
    pub fn now(&self) -> u64 {
        self.tick.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn bit(&self, table: &str) -> u32 {
        if let Some(bit) = self.names.read().unwrap_or_else(PoisonError::into_inner).get(table) {
            return *bit;
        }
        let mut names = self.names.write().unwrap_or_else(PoisonError::into_inner);
        let next = u32::try_from(names.len()).unwrap_or(LAST);
        if next >= LAST {
            return names.get(table).copied().unwrap_or(LAST);
        }
        *names.entry(table.to_string()).or_insert(next)
    }

    fn bits(&self, tables: &[String]) -> u64 {
        tables.iter().fold(0, |bits, table| bits | 1 << self.bit(table))
    }

    /// A statement ran, or is about to. Whoever tells it does so before AND after: a page that is made in between is of the time before.
    pub fn ran(&self, sql: &str, now_ms: u64) {
        match effect(sql) {
            Effect::Reads(tables) => self.read(&tables),
            Effect::Writes(tables) if housekeeping(sql, &tables) => {}
            Effect::Writes(tables) => self.write(&tables, now_ms),
            Effect::Commits => {
                let bits = (0..64).filter(|bit| {
                    let at = self.wrote_ms[*bit].load(Ordering::Relaxed);
                    at > 0 && now_ms.saturating_sub(at) <= TRANSACTION_MS
                });
                let tick = self.now();
                bits.for_each(|bit| {
                    self.wrote[bit].fetch_max(tick, Ordering::SeqCst);
                });
            }
            Effect::Nothing => {}
        }
    }

    /// These tables were read.
    pub fn read(&self, tables: &Tables) {
        let tick = self.now();
        match tables {
            Tables::Known(names) => each(self.bits(names), |bit| {
                self.read[bit].fetch_max(tick, Ordering::SeqCst);
            }),
            Tables::Unknown => {
                self.read_all.fetch_max(tick, Ordering::SeqCst);
            }
        }
    }

    /// These tables were written.
    pub fn write(&self, tables: &Tables, now_ms: u64) {
        let tick = self.now();
        match tables {
            Tables::Known(names) => each(self.bits(names), |bit| {
                self.wrote[bit].fetch_max(tick, Ordering::SeqCst);
                self.wrote_ms[bit].fetch_max(now_ms.max(1), Ordering::Relaxed);
            }),
            Tables::Unknown => self.all_changed(),
        }
    }

    /// Something changed, and nobody can say what.
    pub fn all_changed(&self) {
        let tick = self.now();
        self.wrote_all.fetch_max(tick, Ordering::SeqCst);
    }

    /// The tables that were read since `tick`.
    #[must_use]
    pub fn read_since(&self, tick: u64) -> Reads {
        let bits = (0..64).filter(|bit| self.read[*bit].load(Ordering::SeqCst) >= tick).fold(0, |bits, bit| bits | 1 << bit);
        Reads { bits, all: self.read_all.load(Ordering::SeqCst) >= tick }
    }

    /// The tables of `reads` that were written after `tick`; all bits when everything may have changed.
    #[must_use]
    pub fn written_since(&self, reads: Reads, tick: u64) -> u64 {
        if self.wrote_all.load(Ordering::SeqCst) > tick {
            return u64::MAX;
        }
        let of = if reads.all { u64::MAX } else { reads.bits };
        (0..64).filter(|bit| of >> bit & 1 == 1 && self.wrote[*bit].load(Ordering::SeqCst) > tick).fold(0, |bits, bit| bits | 1 << bit)
    }

    /// How long after its last render a page waits when these tables were written: `least`, and longer when all of them are quiet, at most
    /// [`LONGEST_WAIT_MS`].
    #[must_use]
    pub fn wait_ms(&self, bits: u64, least: u64) -> u64 {
        if bits == u64::MAX {
            return least;
        }
        let quiet = (0..64).filter(|bit| bits >> bit & 1 == 1).map(|bit| self.quiet[bit].load(Ordering::Relaxed)).min().unwrap_or(0);
        least.saturating_mul(1 << (quiet / QUIET_AFTER).min(8)).min(LONGEST_WAIT_MS.max(least))
    }

    /// A page was made again because of `bits`, and it `changed` or not. One that changed does not say which of several tables did it, so
    /// none of them is quiet any more.
    pub fn learn(&self, bits: u64, changed: bool) {
        if bits == u64::MAX {
            return;
        }
        each(bits, |bit| {
            // Two renders that end at the same moment may count as one: the number is only a measure.
            let quiet = if changed { 0 } else { self.quiet[bit].load(Ordering::Relaxed).saturating_add(1) };
            self.quiet[bit].store(quiet, Ordering::Relaxed);
        });
    }

    /// The names of the tables of `reads`, for a person.
    #[must_use]
    pub fn names(&self, reads: Reads) -> Vec<String> {
        let mut found: Vec<String> = self.names.read().unwrap_or_else(PoisonError::into_inner).iter().filter(|(_, bit)| reads.bits >> **bit & 1 == 1).map(|(name, _)| name.clone()).collect();
        found.sort();
        found
    }
}

fn each(bits: u64, mut with: impl FnMut(usize)) {
    let mut left = bits;
    while left != 0 {
        with(left.trailing_zeros() as usize);
        left &= left - 1;
    }
}

#[cfg(test)]
#[path = "marks_test.rs"]
mod tests;
