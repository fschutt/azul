//! Sync a folder against a drive: a pass, an estimate, the status and the answer to a conflict.

use std::sync::atomic::AtomicBool;

use azul_storage::verbs::OpsError;
use serde::Serialize;

use crate::sync::{
    problems::Problem,
    session::{Resolution, SyncSession},
    SyncEvent, SyncReport,
};

/// What one pass did.
#[derive(Clone, Debug, Serialize)]
pub struct SyncPassReport {
    /// The pass's own report: the counts, the conflicts, the problems. `None` when the pass ended
    /// before it had one.
    pub report: Option<SyncReport>,
    /// The files the pass downloaded on demand.
    pub fetched: Vec<String>,
    /// The files whose local copy the pass freed.
    pub freed: Vec<String>,
    /// The files the pass held back and asked about.
    pub held: Vec<String>,
}

/// Where a synced folder stands, without running a pass.
#[derive(Clone, Debug, Serialize)]
pub struct SyncStatusReport {
    /// The files the folder knows of.
    pub files: u64,
    /// The files changed on both sides, waiting for an answer.
    pub conflicts: u64,
    /// The files that could not be synced.
    pub cannot_sync: u64,
    /// The bytes held on this device.
    pub local_bytes: u64,
    /// When the last pass ended, seconds since 1970.
    pub last_pass: Option<i64>,
    /// What the last pass failed with, as a sentence.
    pub last_error: Option<String>,
    /// Whether the drive accepts only reads for this login.
    pub read_only: bool,
    /// Whether a question about many deletes or a burst of changes waits for an answer.
    pub waiting_for_answer: bool,
    /// Whether the pairing is paused.
    pub paused: bool,
    /// What the engine reports as a problem now, the worst first.
    pub problems: Vec<Problem>,
}

/// Runs one pass: scan, merge, upload, download. `on_event` is called for the plan and for each
/// transfer; it runs on the thread that called this. `cancel` stops the pass at the next file.
///
/// # Errors
///
/// What the pass failed with, as an `OpsError`: `TryLater` for a network or service failure,
/// `Denied` for a login the service refused, `Cancelled` when `cancel` stopped it.
pub fn sync_pass(
    session: &SyncSession,
    cancel: &AtomicBool,
    on_event: &mut dyn FnMut(SyncEvent),
) -> Result<SyncPassReport, OpsError> {
    let pass = session.pass(cancel, on_event)?;
    Ok(SyncPassReport {
        report: pass.report,
        fetched: pass.fetched,
        freed: pass.freed,
        held: pass.held,
    })
}

/// What a pass would do now: the same plan, nothing moved, nothing changed on either side. The
/// report's `planned` lists the files and its counts say how many bytes would travel.
///
/// # Errors
///
/// As [`sync_pass`].
pub fn sync_estimate(session: &SyncSession, cancel: &AtomicBool) -> Result<SyncReport, OpsError> {
    Ok(session.estimate(cancel)?)
}

/// Where the folder stands now. It reads the files the last pass left and asks nothing of the
/// network.
#[must_use]
pub fn sync_status(session: &SyncSession) -> SyncStatusReport {
    let states = session.states();
    let problems = session.problems();
    SyncStatusReport {
        files: states.files.len() as u64,
        conflicts: states.conflicts().len() as u64,
        cannot_sync: states.cannot_sync() as u64,
        local_bytes: states.local_bytes(),
        last_pass: states.last_pass,
        last_error: states.last_error.clone(),
        read_only: states.read_only,
        waiting_for_answer: states.burst.is_some() || states.mass_delete.is_some(),
        paused: session.setup().paused,
        problems: problems.problems,
    }
}

/// Answers a held conflict: keep this device's file, take the drive's, or keep both.
///
/// # Errors
///
/// `NotFound` when the file is not in conflict, and whatever the sync folder's files say.
pub fn sync_resolve(
    session: &SyncSession,
    path: &str,
    choice: Resolution,
) -> Result<(), OpsError> {
    Ok(session.resolve(path, choice)?)
}
