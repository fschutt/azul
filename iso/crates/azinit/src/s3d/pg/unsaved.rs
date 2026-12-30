//! Chunks that no saved file has: a write of them runs, or it ended without a commit.
//!
//! One example: somebody begins an upload while a server restarts, a shard goes to another server instead, and the
//! laptop is closed. The shards stay for up to 7 days, until the upload runs out. No file loses anything when a server
//! goes down with them, so they must not hold its update. The metadata says which chunks these are.
//!
//! The metadata that a server asks is its own copy. A server that has just started may be behind, and then a chunk that
//! was saved a minute ago is not in it yet. So "no file has it" counts only when the copy had every commit from before
//! the pass ([`Freshness`]). In every other case the chunk counts like any other.

use std::sync::atomic::{AtomicUsize, Ordering};

use azlin_proto::outcome::Read;

use super::check::Catalog;

/// So many chunks one walk over the groups asks the metadata about. While more than that wait for something, a repair
/// has work to do, and it does not matter which of them no file has.
pub const MOST_ASKED: usize = 4096;

/// Whether a server's own copy of the metadata has every commit that was made before the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    UpToDate,
    MayBeBehind,
}

/// Whether a chunk that is not whole at home counts against its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Counts {
    /// A saved file has it, or nobody can say.
    Yes,
    /// No saved file has it.
    Unsaved,
}

/// What one walk over the groups knows about unsaved chunks.
#[derive(Debug)]
pub struct Unsaved {
    freshness: Freshness,
    /// So many chunks it asked about, or wanted to.
    asked: AtomicUsize,
}

impl Unsaved {
    pub fn new(freshness: Freshness) -> Unsaved {
        Unsaved {
            freshness,
            asked: AtomicUsize::new(0),
        }
    }

    /// Whether `chunk`, which is not whole at home, counts against its group.
    pub(super) async fn counts(&self, catalog: Option<&dyn Catalog>, chunk: &[u8; 16]) -> Counts {
        let (Some(catalog), Freshness::UpToDate) = (catalog, self.freshness) else {
            return Counts::Yes;
        };
        if self.asked.fetch_add(1, Ordering::Relaxed) >= MOST_ASKED {
            return Counts::Yes;
        }
        match catalog.chunk(chunk).await {
            Read::Absent => Counts::Unsaved,
            Read::Found(_) | Read::Failed(_) => Counts::Yes,
        }
    }
}

/// How far the newest member of the metadata group is, from what each of the others `said`. One that did not answer may
/// be the newest, so then nobody knows.
pub fn newest(said: impl IntoIterator<Item = Option<u64>>) -> Option<u64> {
    said.into_iter()
        .try_fold(0, |newest: u64, applied| Some(newest.max(applied?)))
}

#[cfg(test)]
#[path = "unsaved_test.rs"]
mod tests;
