//! The size of a persistent folder against its quota. The runner adds up the bytes of a folder once a minute. Over the quota it writes that
//! down ([`crate::notes`]), which the mu-plugin of the WordPress template reads to refuse an upload, and takes the note away when the folder is
//! under the quota again. Hard enforcement needs a file system with project quotas; this is the accounting that the template relies on, and the
//! check says when it stopped counting. An app that writes on is ended when the disk gets full for all sites
//! ([`crate::runner::Runner::keep_the_disk_free`]).

use std::{io, path::Path};

use azul_storage::beneath::{
    theirs::{self, Step},
    Kind,
};

use crate::notes::Notes;

/// What a walk found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub bytes: u64,
    pub files: usize,
    /// False when the walk stopped at the cap of entries: `bytes` is then a lower bound.
    pub complete: bool,
}

/// The bytes of the files under `dir`, counting at most `max_entries` entries. A link is not followed.
#[must_use]
pub fn usage(dir: &Path, max_entries: usize) -> Usage {
    let mut usage = Usage { bytes: 0, files: 0, complete: true };
    let Ok(mut walk) = theirs::Folder::open(dir).and_then(|folder| folder.walk(max_entries)) else { return usage };
    while let Some(step) = walk.step() {
        match step {
            Step::Entry(entry) if entry.stat.kind == Kind::File => {
                usage.files += 1;
                usage.bytes = usage.bytes.saturating_add(entry.stat.size);
            }
            Step::Entry(_) => {}
            Step::Unreadable(..) | Step::TooDeep(_) | Step::TooMany => usage.complete = false,
        }
    }
    usage
}

/// What a check found and did.
#[derive(Debug)]
pub struct Check {
    pub usage: Usage,
    pub over: bool,
    /// Whether the app hears it.
    pub told: io::Result<()>,
}

/// Adds up the folder and writes down whether it is full. A folder whose walk stopped early is judged by the bytes counted so far.
#[must_use]
pub fn check(dir: &Path, notes: &Notes, quota_mb: u64, max_entries: usize) -> Check {
    let usage = usage(dir, max_entries);
    let over = usage.bytes > quota_mb.saturating_mul(1024 * 1024);
    Check { usage, over, told: notes.say_full(over) }
}

#[cfg(test)]
#[path = "quota_test.rs"]
mod tests;
