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
    time::Duration,
};

use crate::sqlgate::resultcache::{tables_of, Tables};

/// The bit that the tables past the 63rd share.
const LAST: u32 = 63;
/// The time in which a transaction ends that wrote a table: a `COMMIT` makes the writes of this long visible, and which ones is not known.
const TRANSACTION_MS: u64 = 60_000;
/// A table whose writes changed none of this many pages in a row is a quiet one: the pages wait longer for it.
const QUIET_AFTER: u32 = 256;
/// The longest a page waits because of a write, whatever the table.
pub const LONGEST_WAIT_MS: u64 = 300_000;
/// Tables that every page touches and no page shows: sessions, caches, queues. A name that ends in `_NAME` is one of them too.
static HOUSEKEEPING: [&str; 8] = ["sessions", "session", "cache", "cache_locks", "jobs", "failed_jobs", "job_batches", "actionscheduler_actions"];
/// What the texts hold with which WordPress keeps its short-lived values and its clock in the table of the options.
static OPTIONS_HOUSEKEEPING: [&str; 3] = ["_transient_", "'cron'", "'doing_cron'"];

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

/// What a statement does to the tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Reads(Tables),
    Writes(Tables),
    /// What a transaction wrote is seen by others from now on.
    Commits,
    Nothing,
}

/// The first word of a statement, in capital letters, after spaces, comments and brackets.
fn first_word(sql: &str) -> String {
    let mut rest = sql;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '(' || c == ';');
        if let Some(comment) = rest.strip_prefix("/*").filter(|comment| !comment.starts_with(['!', 'M'])) {
            let Some((_, after)) = comment.split_once("*/") else { return String::new() };
            rest = after;
        } else if let Some(comment) = rest.strip_prefix("--").or_else(|| rest.strip_prefix('#')) {
            let Some((_, after)) = comment.split_once('\n') else { return String::new() };
            rest = after;
        } else {
            return rest.chars().take_while(|c| c.is_ascii_alphabetic()).take(16).collect::<String>().to_ascii_uppercase();
        }
    }
}

pub(crate) fn effect(sql: &str) -> Effect {
    match first_word(sql).as_str() {
        // `WITH a AS (...) DELETE ...`, `ANALYZE DELETE ...`, `BEGIN NOT ATOMIC UPDATE ...`
        "WITH" | "ANALYZE" | "EXPLAIN" | "DESCRIBE" | "DESC" | "BEGIN" if [&b"update"[..], b"delete", b"insert", b"replace"].iter().any(|word| sql.as_bytes().windows(word.len()).any(|part| part.eq_ignore_ascii_case(word))) => Effect::Writes(Tables::Unknown),
        "SELECT" | "WITH" | "TABLE" | "VALUES" => {
            let from = sql.as_bytes().windows(4).any(|word| word.eq_ignore_ascii_case(b"from"));
            match tables_of(sql) {
                // `SELECT FOUND_ROWS()`, `SELECT @@sql_mode`.
                Tables::Unknown if !from => Effect::Nothing,
                tables => Effect::Reads(tables),
            }
        }
        "INSERT" | "UPDATE" | "DELETE" | "REPLACE" => Effect::Writes(tables_of(sql)),
        "COMMIT" => Effect::Commits,
        "SET" | "USE" | "SHOW" | "DESCRIBE" | "DESC" | "EXPLAIN" | "START" | "BEGIN" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "PREPARE" | "DEALLOCATE" | "CHECK" | "ANALYZE" | "OPTIMIZE" | "KILL" => Effect::Nothing,
        // A change of the tables themselves, a call of a procedure, something new.
        _ => Effect::Writes(Tables::Unknown),
    }
}

/// What a statement means for what its connection wrote before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Before {
    /// Others see it from now on: a `COMMIT`, a transaction that begins, a statement that cannot run inside one, or the switch that makes
    /// each statement one of its own.
    Ends,
    /// This one writes as well.
    Grows,
    /// It is as it was.
    Stays,
}

pub(crate) fn before(sql: &str) -> Before {
    match effect(sql) {
        Effect::Commits => Before::Ends,
        Effect::Writes(_) => Before::Grows,
        Effect::Nothing if ["START", "BEGIN", "CHECK", "ANALYZE", "OPTIMIZE"].contains(&first_word(sql).as_str()) || crate::answers::ends_silently(sql) => Before::Ends,
        Effect::Nothing | Effect::Reads(_) => Before::Stays,
    }
}

/// The text to tell when a transaction ends whose first write was `age` ago: after a long one nobody knows which tables it wrote to, so it is a write that
/// may be to any.
pub(crate) fn end_of(age: Duration) -> &'static str {
    if age.as_millis() < u128::from(TRANSACTION_MS / 2) { "COMMIT" } else { "" }
}

/// Whether a statement may have changed what a page shows: a write, or the end of a transaction that may hold one.
#[must_use]
pub fn shows(sql: &str) -> bool {
    match effect(sql) {
        Effect::Writes(tables) => !housekeeping(sql, &tables),
        Effect::Commits => true,
        Effect::Reads(_) | Effect::Nothing => false,
    }
}

/// Whether a write is one that no page shows.
fn housekeeping(sql: &str, tables: &Tables) -> bool {
    let Tables::Known(names) = tables else { return false };
    let own = |name: &String| HOUSEKEEPING.iter().any(|known| name == known || name.strip_suffix(known).is_some_and(|before| before.ends_with('_')));
    let options = |name: &String| (name == "options" || name.ends_with("_options")) && OPTIONS_HOUSEKEEPING.iter().any(|word| sql.contains(word));
    names.iter().all(|name| own(name) || options(name))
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
