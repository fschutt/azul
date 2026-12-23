//! Which tables of a site were written, and when: each write counts one tick up and notes it at its tables. What was asked at an earlier tick
//! than the last write of one of its tables may be old.
//!
//! A write is noted before it goes to the database and once more when the database has answered: whoever asks in between gets what is there at
//! that moment, and it counts as old after the second note. What a transaction wrote is seen by others with its `COMMIT`, so that one notes
//! the tables of the last minute again.
//!
//! A write that names its rows ([`super::rows`]) is noted with them, for the answers about other rows are as good as before.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError, RwLock,
    },
};

use super::rows::Rows;

/// The longest time between a write in a transaction and its `COMMIT` that is thought of.
pub const TRANSACTION_MS: u64 = 600_000;
/// The most tables that have a note of their own. A site that has more (or a text that makes names up) writes all of them at once.
const MOST_TABLES: usize = 20_000;

/// The writes to single rows that are remembered for a table. The oldest one of more counts for the whole table.
pub(super) const MOST_ROWS: usize = 256;

#[derive(Debug, Default)]
struct Mark {
    /// The last write to the table as a whole.
    tick: AtomicU64,
    /// The last write of any kind.
    any: AtomicU64,
    ms: AtomicU64,
    /// The writes to single rows since, the oldest first.
    rows: Mutex<VecDeque<(u64, Rows)>>,
}

impl Mark {
    fn note(&self, tick: u64, now_ms: u64, rows: Option<&Rows>) {
        match rows {
            None => drop(self.tick.fetch_max(tick, Ordering::SeqCst)),
            Some(rows) => {
                let mut all = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
                // A write is noted twice, and a clock is written every minute. Another thread may have noted a later one meanwhile.
                let have = all.iter().position(|(_, other)| other == rows).and_then(|at| all.remove(at)).map_or(0, |(at, _)| at);
                all.push_back((tick.max(have), rows.clone()));
                if let Some((oldest, _)) = (all.len() > MOST_ROWS).then(|| all.pop_front()).flatten() {
                    self.tick.fetch_max(oldest, Ordering::SeqCst);
                }
            }
        }
        self.any.fetch_max(tick, Ordering::SeqCst);
        self.ms.fetch_max(now_ms, Ordering::SeqCst);
    }

    /// Whether something was written after `tick` that a question about `rows` may see.
    fn is_newer(&self, tick: u64, rows: Option<&Rows>) -> bool {
        if self.any.load(Ordering::SeqCst) <= tick {
            return false;
        }
        let Some(rows) = rows else { return true };
        // The rows first: one that is pushed out meanwhile counts in the tick then.
        self.rows.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|(at, written)| *at > tick && !written.is_apart_from(rows)) || self.tick.load(Ordering::SeqCst) > tick
    }
}

#[derive(Debug, Default)]
pub struct Written {
    tick: AtomicU64,
    /// The last write that nobody could name the tables of, and the time of the last one that may be part of a transaction.
    all: AtomicU64,
    all_ms: AtomicU64,
    tables: RwLock<HashMap<Arc<str>, Mark>>,
}

impl Written {
    /// A new tick, for the start of a question.
    #[must_use]
    pub fn now(&self) -> u64 {
        self.tick.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// These tables were written, or are about to be. Returns the tick of it.
    pub fn write<'a>(&self, tables: impl Iterator<Item = &'a str>, now_ms: u64) -> u64 {
        self.note(tables, now_ms, None)
    }

    /// These rows of one table were written, or are about to be.
    pub fn write_rows(&self, table: &str, rows: &Rows, now_ms: u64) -> u64 {
        self.note([table].into_iter(), now_ms, Some(rows))
    }

    fn note<'a>(&self, tables: impl Iterator<Item = &'a str>, now_ms: u64, rows: Option<&Rows>) -> u64 {
        let tick = self.now();
        for table in tables {
            if let Some(mark) = self.tables.read().unwrap_or_else(PoisonError::into_inner).get(table) {
                mark.note(tick, now_ms, rows);
                continue;
            }
            let mut own = self.tables.write().unwrap_or_else(PoisonError::into_inner);
            if own.len() >= MOST_TABLES {
                drop(own);
                return self.all_changed(now_ms);
            }
            own.entry(Arc::from(table)).or_default().note(tick, now_ms, rows);
        }
        tick
    }

    /// Something was written, and nobody can say what. `now_ms` is 0 for a write that is seen by everybody already.
    pub fn all_changed(&self, now_ms: u64) -> u64 {
        let tick = self.now();
        self.all.fetch_max(tick, Ordering::SeqCst);
        self.all_ms.fetch_max(now_ms, Ordering::SeqCst);
        tick
    }

    /// A transaction ended: what it wrote is seen from now on. Returns the tables that may be meant, `None`
    /// for all of them.
    pub fn commits(&self, now_ms: u64) -> Option<Vec<Arc<str>>> {
        let all_ms = self.all_ms.load(Ordering::SeqCst);
        if all_ms > 0 && now_ms.saturating_sub(all_ms) <= TRANSACTION_MS {
            self.all_changed(0);
            return None;
        }
        let tick = self.now();
        let tables = self.tables.read().unwrap_or_else(PoisonError::into_inner);
        let late = tables.iter().filter(|(_, mark)| {
            let ms = mark.ms.load(Ordering::SeqCst);
            ms > 0 && now_ms.saturating_sub(ms) <= TRANSACTION_MS
        });
        let names = late.map(|(name, mark)| {
            mark.note(tick, 0, None);
            Arc::clone(name)
        });
        Some(names.collect())
    }

    /// Whether something was written after `tick` that the answer to a question about `tables` may show; `rows` when it is about these rows alone.
    #[must_use]
    pub fn is_newer(&self, tables: &[Arc<str>], tick: u64, rows: Option<&Rows>) -> bool {
        let own = self.tables.read().unwrap_or_else(PoisonError::into_inner);
        self.all.load(Ordering::SeqCst) > tick || tables.iter().filter_map(|name| own.get(name)).any(|mark| mark.is_newer(tick, rows))
    }

    /// The tick of the last write to one of `tables`; 0 when none was seen.
    #[must_use]
    pub fn last(&self, tables: &[Arc<str>]) -> u64 {
        let own = self.tables.read().unwrap_or_else(PoisonError::into_inner);
        tables.iter().filter_map(|name| own.get(name)).map(|mark| mark.any.load(Ordering::SeqCst)).max().unwrap_or(0).max(self.all.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
#[path = "written_test.rs"]
mod tests;
