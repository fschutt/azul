//! What the sampler reads of the spool folder: the names, sizes and ages of the files, never their
//! content. The folder is of the group `azlin` and the sampler is in it (see the contract of the
//! mail to the drive).
//!
//! | file | meaning |
//! |---|---|
//! | `<name>.azx` | a sealed message that waits to be uploaded or deleted |
//! | `<name>.ack` | the upload was read back |
//! | `<name>.err` | why a file is not done |

use std::{collections::HashSet, fs, path::Path, time::UNIX_EPOCH};

use azlin_metrics::{Kind, Limits, Sample};

/// The most entries of the folder that are looked at. More is a sign that the other two sides are
/// stuck; the numbers then say "at least" and the count is not exact.
pub const ENTRIES_MAX: usize = 200_000;

fn age(now: u64, modified: Option<std::time::SystemTime>) -> u64 {
    let at = modified.and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(now, |d| d.as_secs());
    now.saturating_sub(at)
}

/// The samples of the spool folder at `dir`. A folder that cannot be read gives none (the sampler
/// says so; the other samples still count).
#[must_use]
pub fn samples(dir: &Path, now: u64, limits: &Limits) -> Vec<Sample> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut sealed: Vec<(String, u64, u64)> = Vec::new();
    let mut acked: HashSet<String> = HashSet::new();
    let mut newest_ack: Option<u64> = None;
    let mut failed = 0u64;
    for entry in entries.flatten().take(ENTRIES_MAX) {
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        if let Some(stem) = name.strip_suffix(".azx") {
            sealed.push((stem.to_string(), meta.len(), age(now, meta.modified().ok())));
        } else if let Some(stem) = name.strip_suffix(".ack") {
            acked.insert(stem.to_string());
            let seconds = age(now, meta.modified().ok());
            newest_ack = Some(newest_ack.map_or(seconds, |a| a.min(seconds)));
        } else if name.ends_with(".err") {
            failed += 1;
        }
    }
    let files = sealed.len() as u64;
    let bytes: u64 = sealed.iter().map(|(_, size, _)| *size).sum();
    let oldest_unsynced = sealed.iter().filter(|(stem, _, _)| !acked.contains(stem)).map(|(_, _, seconds)| *seconds).max().unwrap_or(0);
    let mut out = Vec::new();
    let mut put = |name: &str, value: u64| {
        if let Ok(sample) = Sample::new(name, &[], Kind::Gauge, value as f64, limits) {
            out.push(sample);
        }
    };
    put("drive.spool.files", files);
    put("drive.spool.bytes", bytes);
    put("drive.unsynced.oldest.seconds", oldest_unsynced);
    put("drive.failed.files", failed);
    if let Some(seconds) = newest_ack {
        put("drive.ack.age.seconds", seconds);
    }
    out
}
