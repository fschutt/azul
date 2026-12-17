//! The work folders of finished jobs. The folder of a job holds the small files `spec`, `state` and `log`, and the folder `work` with a
//! copy of the checkout and what the job wrote: hundreds of MiB for one step of a workflow. [`sweep`] removes the work folder of a
//! finished job and leaves the small files, so that `status` and `logs` still answer.
//!
//! The rules, in this order:
//! - a step or a run that passed has its work folder removed by the run itself, once its files are in the workspace, in the step cache
//!   or in the folder of `--collect` (`stepwise.rs`);
//! - of the jobs that failed, were cancelled or were lost, the newest `keep_failed` keep their work folder (3 by default):
//!   the files of a failure are what a person looks at;
//! - when the work folders that are left together are over `max_mb` (8192 by default), the oldest go first; the newest
//!   finished job keeps its folder.
//!
//! ```toml
//! [jobs]
//! keep_failed = 3
//! max_mb = 8192
//! ```
//!
//! The sweep runs at the start of every command and says what it did on one line of stderr.

use std::fs;

use crate::{
    clock::now_ms,
    job::{Job, Status, Store},
    mesh::settings,
};

/// How many failed jobs keep their work folder by default.
pub const KEEP_FAILED: u64 = 3;
/// The most a setting may keep.
pub const MOST_KEEP_FAILED: u64 = 100;
/// The size the work folders of finished jobs stay under by default, in MiB.
pub const MAX_MB: u64 = 8192;
/// A job whose last sign of life is older than this has ended, in milliseconds.
pub const LOST_FOR_MS: u64 = 30 * 60 * 1000;
/// The sweep of a start looks again after this long, in milliseconds.
const EVERY_MS: u64 = 60_000;
/// The file of the AzCI folder that notes when the last sweep ran.
const STAMP: &str = "retention-stamp";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub keep_failed: usize,
    pub max_bytes: u64,
}

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub folders: usize,
    pub bytes: u64,
    /// The size the folders had and the size they may have, in bytes, when the size was over its maximum.
    pub over: Option<(u64, u64)>,
}

impl Policy {
    /// The policy of `ci.toml`, each value brought into its range; the second item holds what was brought.
    pub fn load(store: &Store) -> (Policy, Vec<String>) {
        let file = settings::load(store);
        let mut notes = Vec::new();
        let keep = match file.jobs_keep_failed {
            None => KEEP_FAILED,
            Some(n) if n > MOST_KEEP_FAILED => {
                notes.push(format!("[jobs] keep_failed {n} is over the most, {MOST_KEEP_FAILED}; {MOST_KEEP_FAILED} is used"));
                MOST_KEEP_FAILED
            }
            Some(n) => n,
        };
        let (mb, note) = settings::clamp_disk_mb(file.jobs_max_mb.unwrap_or(MAX_MB), &store.root);
        notes.extend(note.map(|n| n.replace("the disk maximum", "[jobs] max_mb")));
        (Policy { keep_failed: keep as usize, max_bytes: mb << 20 }, notes)
    }
}

impl Swept {
    /// The line that says what the sweep did, `None` when zero folders went.
    pub fn line(&self) -> Option<String> {
        if self.folders == 0 {
            return None;
        }
        let word = if self.folders == 1 { "job folder" } else { "job folders" };
        let mut line = format!("removed {} {word} of finished runs, {}", self.folders, size_text(self.bytes));
        if let Some((held, may)) = self.over {
            line.push_str(&format!("; the folders of finished jobs held {}, the maximum is {} ([jobs] max_mb of ci.toml)", size_text(held), size_text(may)));
        }
        Some(line)
    }
}

/// `1.1 GiB` or `300 MiB`.
pub fn size_text(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GiB", bytes as f64 / (1u64 << 30) as f64)
    } else {
        format!("{} MiB", bytes >> 20)
    }
}

/// How a job ended: `Some(true)` for a failure, a cancel or a loss, `Some(false)` for a pass, `None` while it goes on. A job whose last
/// sign of life is older than [`LOST_FOR_MS`] has ended.
fn ended(job: &Job, at: u64) -> Option<bool> {
    let state = job.state();
    match state.status {
        Status::Passed => return Some(false),
        Status::Failed | Status::Cancelled => return Some(true),
        Status::Preparing | Status::Running | Status::Lost => {}
    }
    let beat = fs::read_to_string(job.dir.join("alive")).ok().and_then(|t| t.trim().parse::<u64>().ok());
    let last = beat.or(job.queued_ms()).unwrap_or(0);
    (at.saturating_sub(last) > LOST_FOR_MS).then_some(true)
}

/// Removes the work folders that the rules name and says how many and how much. `at` is in milliseconds.
pub fn sweep(store: &Store, policy: &Policy, at: u64) -> Swept {
    let mut swept = Swept::default();
    fn remove(job: &Job, why: &str, swept: &mut Swept) {
        let bytes = job.work_bytes();
        if job.remove_work(why).is_ok() {
            swept.folders += 1;
            swept.bytes += bytes;
        }
    }
    // the jobs that have ended and still have a work folder, the newest first
    let mut kept: Vec<(Job, bool)> = Vec::new();
    let mut failed_seen = 0;
    for job in store.jobs() {
        if !job.work().is_dir() {
            continue;
        }
        let Some(failed) = ended(&job, at) else { continue };
        if failed {
            failed_seen += 1;
            if failed_seen > policy.keep_failed {
                remove(&job, &format!("{} failed jobs keep theirs, this one is older", policy.keep_failed), &mut swept);
                continue;
            }
        }
        kept.push((job, failed));
    }
    let mut held: u64 = kept.iter().map(|(job, _)| job.work_bytes()).sum();
    if held > policy.max_bytes {
        swept.over = Some((held, policy.max_bytes));
        // the oldest first; the newest finished job keeps its folder
        for (job, _) in kept.iter().skip(1).rev() {
            if held <= policy.max_bytes {
                break;
            }
            let bytes = job.work_bytes();
            remove(job, "the work folders of finished jobs were over their maximum, this one was the oldest", &mut swept);
            held = held.saturating_sub(bytes);
        }
    }
    swept
}

/// What every start of azci does: the sweep once a minute, with a line on stderr when it removed folders.
pub fn sweep_at_start(store: &Store) {
    let at = now_ms();
    let stamp = store.root.join(STAMP);
    let last: u64 = fs::read_to_string(&stamp).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    if at.saturating_sub(last) < EVERY_MS || !store.root.join("jobs").is_dir() {
        return;
    }
    let _ = fs::write(&stamp, at.to_string());
    let (policy, notes) = Policy::load(store);
    for note in notes {
        eprintln!("AzCI: {note}");
    }
    if let Some(line) = sweep(store, &policy, at).line() {
        eprintln!("AzCI: {line}");
    }
}

#[cfg(test)]
#[path = "retention_test.rs"]
mod tests;
