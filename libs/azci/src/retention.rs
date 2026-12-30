//! The work folders of finished jobs. The folder of a job holds the small files `spec`, `state` and `log`, and the folder `work` with a
//! copy of the checkout and what the job wrote: hundreds of MiB for one step of a workflow. [`sweep`] removes the work folder of a
//! finished job and leaves the small files, so that `status` and `logs` still answer.
//!
//! The rules, in this order:
//! - a step or a run that passed has its work folder removed by the run itself, once its files are in the workspace, in the step cache
//!   or in the folder of `--collect` (`stepwise.rs`);
//! - of the jobs that failed, were cancelled or were lost, the newest `keep_failed` keep their work folder (3 by default):
//!   the files of a failure are what a person looks at;
//! - when the work folders that are left and the logs of finished jobs together are over `max_mb` (8192 by default), the oldest
//!   go first: work folders, then logs, and the logs that a person read last. The newest finished job keeps its folder and its
//!   log. With `[storage] when_full = "fail"` the files stay and a new job is refused.
//!
//! ```toml
//! [jobs]
//! keep_failed = 3
//! max_mb = 8192
//! [storage]
//! when_full = "evict"
//! ```
//!
//! The sweep runs at the start of every command and says what it did on one line of stderr. The logs that are past their time go
//! in the same sweep (`log_keep.rs`).

use std::fs;

use crate::{
    clock::now_ms,
    job::{Job, Store},
    log_keep,
    mesh::settings::{self, WhenFull},
    process_id::{note_down, note_in, Note, Runs},
};

/// How many failed jobs keep their work folder by default.
pub const KEEP_FAILED: u64 = 3;
/// The most a setting may keep.
pub const MOST_KEEP_FAILED: u64 = 100;
/// The size the work folders of finished jobs stay under by default, in MiB.
pub const MAX_MB: u64 = 8192;
/// A job whose last sign of life is older than this has ended, in milliseconds.
pub const LOST_FOR_MS: u64 = 30 * 60 * 1000;
/// How many days the files of a workflow run stay here, when `ci.toml` says nothing.
pub const RUNS_DAYS: u64 = 14;
/// The sweep of a start looks again after this long, in milliseconds.
const EVERY_MS: u64 = 60_000;
/// The file of the AzCI folder that notes when the last sweep ran.
const STAMP: &str = "retention-stamp";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub keep_failed: usize,
    pub max_bytes: u64,
    /// What happens over the maximum.
    pub when_full: WhenFull,
}

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub folders: usize,
    pub bytes: u64,
    /// The size the folders and the logs had and the size they may have, in bytes, when the size was over its maximum.
    pub over: Option<(u64, u64)>,
    /// The logs that went for the size, and their bytes.
    pub logs: usize,
    pub log_bytes: u64,
    /// The size is over its maximum and `when_full` keeps the files: a new job is refused.
    pub full: bool,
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
        (Policy { keep_failed: keep as usize, max_bytes: mb << 20, when_full: file.storage_when_full.unwrap_or_default() }, notes)
    }
}

impl Swept {
    /// The line that says what the sweep did, `None` when zero folders and zero logs went and a new job may start.
    pub fn line(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.folders > 0 {
            let word = if self.folders == 1 { "job folder" } else { "job folders" };
            parts.push(format!("removed {} {word} of finished runs, {}", self.folders, crate::textfmt::size(self.bytes)));
        }
        if self.logs > 0 {
            let word = if self.logs == 1 { "log" } else { "logs" };
            parts.push(format!("removed {} {word} of finished jobs, {}", self.logs, crate::textfmt::size(self.log_bytes)));
        }
        if parts.is_empty() && !self.full {
            return None;
        }
        if let Some((held, may)) = self.over {
            parts.push(format!("the folders of finished jobs held {}, the maximum is {} ([jobs] max_mb of ci.toml)", crate::textfmt::size(held), crate::textfmt::size(may)));
        }
        if self.full {
            parts.push("[storage] when_full is \"fail\": a new job is refused".to_string());
        }
        Some(parts.join("; "))
    }
}

/// How a job ended: `Some(true)` for a failure, a cancel or a loss, `Some(false)` for a pass, `None` while it goes on. A job whose last
/// sign of life is older than [`LOST_FOR_MS`] has ended.
fn ended(job: &Job, at: u64) -> Option<bool> {
    log_keep::ended_at(job, at).map(|(failed, _)| failed)
}

/// The work folder and the log of a job that has ended, in bytes.
fn held_by(job: &Job) -> u64 {
    job.log_bytes() + if job.work().is_dir() { job.work_bytes() } else { 0 }
}

/// Keeps every sweep away from the files of a job until it is dropped: a step that ended is a finished job at once, and its files are taken
/// over after that. The note names this process, so the hold of a process that was killed counts for nothing.
pub struct Hold(Job);

impl Hold {
    pub fn on(job: &Job) -> Hold {
        note_down(&job.dir.join("held"), std::process::id());
        Hold(job.clone())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.dir.join("held"));
    }
}

/// Whether a process that is alive holds the files of the job. They also stay when the system does not say whether it is alive.
pub fn held(job: &Job) -> bool {
    match note_in(&job.dir.join("held")) {
        Note::Named(process) => match process.runs() {
            Runs::Yes | Runs::NotKnown(_) => true,
            Runs::No => false,
        },
        Note::NotThere => false,
        Note::NotKnown(_) => true,
    }
}

/// Whether a new job may start: with `[storage] when_full = "fail"` a store whose finished jobs hold more than `[jobs] max_mb` refuses
/// it and says so.
pub fn admit(store: &Store) -> Result<(), String> {
    let (policy, _) = Policy::load(store);
    if policy.when_full != WhenFull::Fail {
        return Ok(());
    }
    let at = now_ms();
    let held: u64 = store.jobs().iter().filter(|job| ended(job, at).is_some()).map(held_by).sum();
    if held <= policy.max_bytes {
        return Ok(());
    }
    Err(format!(
        "the folders of finished jobs hold {}, the maximum is {} ([jobs] max_mb of ci.toml), and [storage] when_full is \"fail\": the job is refused",
        crate::textfmt::size(held),
        crate::textfmt::size(policy.max_bytes)
    ))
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
    // the jobs that have ended and still have a work folder, the newest first; and the logs of the jobs that have ended
    let mut kept: Vec<(Job, bool)> = Vec::new();
    let mut logs: Vec<(Job, u64)> = Vec::new();
    let mut failed_seen = 0;
    for job in store.jobs() {
        let Some(failed) = ended(&job, at) else { continue };
        // the machine that sent it has not fetched its files yet
        if crate::ci_box::waits(&job, at) || held(&job) {
            continue;
        }
        let log = job.log_bytes();
        if log > 0 {
            logs.push((job.clone(), log));
        }
        if !job.work().is_dir() {
            continue;
        }
        if failed {
            failed_seen += 1;
            if failed_seen > policy.keep_failed {
                remove(&job, &format!("{} failed jobs keep theirs, this one is older", policy.keep_failed), &mut swept);
                continue;
            }
        }
        kept.push((job, failed));
    }
    let mut held: u64 = kept.iter().map(|(job, _)| job.work_bytes()).sum::<u64>() + logs.iter().map(|(_, bytes)| bytes).sum::<u64>();
    if held > policy.max_bytes {
        swept.over = Some((held, policy.max_bytes));
        if policy.when_full == WhenFull::Fail {
            swept.full = true;
            return swept;
        }
        // the oldest first; the newest finished job keeps its folder
        for (job, _) in kept.iter().skip(1).rev() {
            if held <= policy.max_bytes {
                break;
            }
            let bytes = job.work_bytes();
            remove(job, "the work folders of finished jobs were over their maximum, this one was the oldest", &mut swept);
            held = held.saturating_sub(bytes);
        }
        // then the logs, the oldest first: the ones that nobody read, then the ones that a person read; the newest keeps its log
        for read in [false, true] {
            for (job, bytes) in logs.iter().skip(1).rev() {
                if held <= policy.max_bytes {
                    break;
                }
                if job.pinned() == read && job.remove_log("the files of finished jobs were over their maximum ([jobs] max_mb of ci.toml), this log was the oldest").is_ok() {
                    swept.logs += 1;
                    swept.log_bytes += bytes;
                    held = held.saturating_sub(*bytes);
                }
            }
        }
    }
    swept
}

/// The disk is low: the files of finished jobs go, the oldest first, until `bytes` are free or none is left. With `[storage] when_full =
/// "fail"` they stay. The line says what went.
pub fn free_up(store: &Store, bytes: u64) -> Option<String> {
    let (mut policy, _) = Policy::load(store);
    if policy.when_full == WhenFull::Fail {
        return None;
    }
    let at = now_ms();
    let held: u64 = store.jobs().iter().filter(|job| ended(job, at).is_some()).map(held_by).sum();
    policy.max_bytes = policy.max_bytes.min(held.saturating_sub(bytes));
    let swept = sweep(store, &policy, at);
    let freed = swept.bytes + swept.log_bytes;
    // then the logs and artifacts of runs that ended, the oldest first
    let runs = if freed < bytes { crate::ci_outputs::sweep(store, u64::MAX, 0, at) } else { crate::kept_places::Kept::default() };
    // then the git packages that no run uses now: they can be fetched again
    let packages = if freed + runs.bytes < bytes { packages(store, 0) } else { 0 };
    let mut lines = Vec::new();
    if swept.folders + swept.logs + runs.count > 0 {
        let freed = crate::textfmt::size(freed + runs.bytes);
        lines.push(format!("removed {} job folders and {} logs of finished jobs and the files of {} runs, {freed}", swept.folders, swept.logs, runs.count));
    }
    if packages > 0 {
        lines.push(format!("removed git packages, {}", crate::textfmt::size(packages)));
    }
    (!lines.is_empty()).then(|| lines.join("; "))
}

/// Brings the git packages of `Cargo.lock` files under `most` bytes, says what stays although it should go, and gives the bytes that went.
fn packages(store: &Store, most: u64) -> u64 {
    let cleared = crate::git_packages::Shelf::of(&store.root).sweep(most, std::time::SystemTime::now());
    for why in &cleared.failed {
        eprintln!("AzCI: a git package stays: {why}");
    }
    cleared.bytes
}

/// What every start of azci does: the sweep once a minute, with a line on stderr when it removed folders.
pub fn sweep_at_start(store: &Store) {
    let at = now_ms();
    // a folder that holds no job yet counts the time of its logs from now, and has no log to tell about
    if !store.root.join("jobs").is_dir() {
        let _ = log_keep::kept_since(store, at);
        return;
    }
    let stamp = store.root.join(STAMP);
    let last: u64 = fs::read_to_string(&stamp).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    if at.saturating_sub(last) < EVERY_MS {
        return;
    }
    let _ = fs::write(&stamp, at.to_string());
    let (policy, notes) = Policy::load(store);
    let (logs, more) = log_keep::Policy::load(store);
    for note in notes.into_iter().chain(more) {
        eprintln!("AzCI: {note}");
    }
    // the logs that were here before the first start with the rules of the logs count from that start: one line says until when
    let (since, first) = log_keep::kept_since(store, at);
    if let Some(line) = first.then(|| log_keep::first_notice(store, &logs, at)).flatten() {
        eprintln!("AzCI: {line}");
    }
    log_keep::sweep(store, &logs, at, since);
    if let Some(line) = sweep(store, &policy, at).line() {
        eprintln!("AzCI: {line}");
    }
    let days = settings::load(store).jobs_runs_days.unwrap_or(RUNS_DAYS);
    let most = if policy.when_full == WhenFull::Fail { u64::MAX } else { policy.max_bytes };
    let runs = crate::ci_outputs::sweep(store, days, most, at);
    if runs.count > 0 {
        eprintln!("AzCI: removed the logs and artifacts of {} runs, {}", runs.count, crate::textfmt::size(runs.bytes));
    }
    let bytes = packages(store, crate::git_packages::MOST_KEPT);
    if bytes > 0 {
        eprintln!("AzCI: removed the git packages that were used longest ago, {}", crate::textfmt::size(bytes));
    }
    let kept = crate::kept_places::sweep(store, at);
    if kept.count > 0 {
        eprintln!("AzCI: removed {} files from the places they were sent to, {} ([storage] keep_days)", kept.count, crate::textfmt::size(kept.bytes));
    }
}

#[cfg(test)]
#[path = "retention_test.rs"]
mod tests;
