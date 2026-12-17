//! The size of a persistent folder against its quota. The runner adds up the bytes of a folder once a minute; over the quota it
//! writes the file `.azrun-full` into the folder, which the mu-plugin of the WordPress template reads to refuse an upload, and
//! removes it when the folder is under the quota again. Hard enforcement needs a file system with project quotas; this is the
//! accounting that the template relies on, and the check says when it stopped counting.

use std::{
    fs,
    path::Path,
};

/// The marker file a folder over its quota holds.
pub const FULL_MARKER: &str = ".azrun-full";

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
    let mut pending = vec![dir.to_path_buf()];
    let mut seen = 0usize;
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            seen += 1;
            if seen > max_entries {
                usage.complete = false;
                return usage;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                usage.files += 1;
                usage.bytes += entry.metadata().map_or(0, |meta| meta.len());
            }
        }
    }
    usage
}

/// What a check found and did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check {
    pub usage: Usage,
    pub over: bool,
}

/// Adds up the folder and sets or removes the marker. A folder whose walk stopped early is judged by the bytes counted so far.
pub fn check(dir: &Path, quota_mb: u64, max_entries: usize) -> Check {
    let usage = usage(dir, max_entries);
    let over = usage.bytes > quota_mb.saturating_mul(1024 * 1024);
    let marker = dir.join(FULL_MARKER);
    if over {
        if !marker.exists() {
            let _ = fs::write(&marker, b"the folder is over its quota\n");
        }
    } else if marker.exists() {
        let _ = fs::remove_file(&marker);
    }
    Check { usage, over }
}

#[cfg(test)]
#[path = "quota_test.rs"]
mod tests;
