//! Which tables of a site were written, and when: each write counts one tick up and notes it at its tables. What was asked at an earlier tick
//! than the last write of one of its tables may be old.
//!
//! A write is noted before it goes to the database and once more when the database has answered: whoever asks in between gets what is there at
//! that moment, and it counts as old after the second note. What a transaction wrote is seen by others with its `COMMIT`, so that one notes
//! the tables of the last minute again.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, PoisonError, RwLock,
    },
};

/// The longest time between a write in a transaction and its `COMMIT` that is thought of.
const TRANSACTION_MS: u64 = 600_000;
/// The most tables that have a note of their own. A site that has more (or a text that makes names up) writes all of them at once.
const MOST_TABLES: usize = 20_000;

#[derive(Debug, Default)]
struct Mark {
    tick: AtomicU64,
    ms: AtomicU64,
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
        let tick = self.now();
        for table in tables {
            if !self.note(table, tick, now_ms) {
                let mut own = self.tables.write().unwrap_or_else(PoisonError::into_inner);
                if own.len() >= MOST_TABLES {
                    drop(own);
                    return self.all_changed(now_ms);
                }
                let mark = own.entry(Arc::from(table)).or_default();
                mark.tick.fetch_max(tick, Ordering::SeqCst);
                mark.ms.fetch_max(now_ms, Ordering::SeqCst);
            }
        }
        tick
    }

    fn note(&self, table: &str, tick: u64, now_ms: u64) -> bool {
        let tables = self.tables.read().unwrap_or_else(PoisonError::into_inner);
        let Some(mark) = tables.get(table) else { return false };
        mark.tick.fetch_max(tick, Ordering::SeqCst);
        mark.ms.fetch_max(now_ms, Ordering::SeqCst);
        true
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
            mark.tick.fetch_max(tick, Ordering::SeqCst);
            Arc::clone(name)
        });
        Some(names.collect())
    }

    /// The tick of the last write to one of `tables`; 0 when none was seen.
    #[must_use]
    pub fn last(&self, tables: &[Arc<str>]) -> u64 {
        let own = self.tables.read().unwrap_or_else(PoisonError::into_inner);
        tables.iter().filter_map(|name| own.get(name)).map(|mark| mark.tick.load(Ordering::SeqCst)).max().unwrap_or(0).max(self.all.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
#[path = "written_test.rs"]
mod tests;
