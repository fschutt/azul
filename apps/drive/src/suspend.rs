//! The encrypted drives while their user is away: the screen locked or dark, the machine asleep.
//!
//! After [`AWAY_SECONDS`] every open encrypted drive is locked as the user's Lock does it
//! ([`crate::unlock::lock`]): its keys leave the memory, and the drive waits for Unlock. What still
//! ran on it held the keys too, so it stops first:
//! - a transfer stops inside the file it copies, where a Cancel stops it - what landed stays, the
//!   rest is not written, a move retired only what landed - and waits, paused, in the queue. Once
//!   its drives are open again it goes on with what is left ([`what_is_left`]): under the choices
//!   the user made, and never over a file that came since;
//! - a sync pass stops between two files and runs again after Unlock, as after every lock;
//! - an encryption is not stopped: the drive is locked when it ended.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use azul::prelude::*;
use azul_storage::{
    ops,
    xfer::{Choice, Plan, PlannedFile},
    Drive, DriveError, ObjectInfo,
};

use crate::{
    actions,
    fileops::TransferReport,
    with_state, DriveState, Slot,
};

/// An absence of more seconds than these locks the encrypted drives.
pub(crate) const AWAY_SECONDS: u64 = 5;

/// What the runs of a transfer before its pauses did: its end tells it with the last one's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Before {
    pub done: usize,
    pub moved: Vec<(String, String)>,
}

impl Before {
    /// A run that a pause stopped.
    pub(crate) fn add(&mut self, report: TransferReport) {
        self.done += report.done;
        self.moved.extend(report.moved);
    }

    /// The whole transfer, `last` its last run.
    pub(crate) fn with(self, mut last: TransferReport) -> TransferReport {
        last.done += self.done;
        last.moved = self.moved.into_iter().chain(last.moved).collect();
        last
    }
}

/// Whether the drive of `slot` is encrypted, as this computer wrote it down.
fn is_encrypted(slot: &Slot) -> bool {
    slot.entry
        .encryption_record()
        .is_some_and(|record| record.encrypted)
}

/// The app was suspended for more than [`AWAY_SECONDS`] (`azul_appkit::suspend`).
pub(crate) extern "C" fn on_away(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |_, _, s| lock_encrypted(s))
}

/// Locks every open encrypted drive; what runs on it stops first.
pub(crate) fn lock_encrypted(s: &mut DriveState) {
    let due: Vec<String> = s
        .slots
        .iter()
        .filter(|slot| !slot.locked() && is_encrypted(slot))
        .map(|slot| slot.entry.id.clone())
        .collect();
    if due.is_empty() {
        return;
    }
    if crate::closing::work_of(s).encrypting > 0 {
        s.lock_when_encrypted = true;
        return;
    }
    // The pane may show a page of one of them.
    s.clear_preview();
    for drive_id in &due {
        pause_transfers(s, drive_id);
        if let Some(index) = s.indexes.get(drive_id) {
            index.cancel.store(true, Ordering::SeqCst);
        }
        if let Some(running) = s
            .sync_view
            .drives
            .get(drive_id)
            .and_then(|drive| drive.running.as_ref())
        {
            running.cancel.store(true, Ordering::SeqCst);
        }
        crate::unlock::lock(s, drive_id);
    }
    println!("AZDRIVE_AWAY_LOCKED {}", due.len());
}

/// After a job's answer: a lock that waited for an encryption.
pub(crate) fn after_job(s: &mut DriveState) {
    if s.lock_when_encrypted && crate::closing::work_of(s).encrypting == 0 {
        s.lock_when_encrypted = false;
        lock_encrypted(s);
    }
}

/// The transfers to or from `drive_id` let go of the drive. One whose thread runs is told to stop
/// and pauses when it says so ([`paused`]).
fn pause_transfers(s: &mut DriveState, drive_id: &str) {
    let running = s.queue.running().map(|job| job.id);
    let mut idle = Vec::new();
    for (id, job) in &mut s.transfers {
        if job.source_id != drive_id && job.target_id != drive_id {
            continue;
        }
        job.paused = true;
        job.cancel.store(true, Ordering::SeqCst);
        if job.source_id == drive_id {
            job.source = None;
        }
        if job.target_id == drive_id {
            job.target = None;
        }
        // Running, but it waits for the answer of a conflict: no thread will say it stopped.
        let asks = job.plan.as_ref().is_some_and(|plan| plan.unresolved().is_some());
        if running != Some(*id) || asks {
            idle.push(*id);
        }
    }
    for id in idle {
        let _asked = s.popup.drop_conflict(id);
        s.queue.pause(id);
    }
}

/// The thread of transfer `id` stopped for a pause: it waits for its drives, which may be open
/// again by now.
pub(crate) fn paused(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, id: u64) {
    s.queue.pause(id);
    println!("AZDRIVE_TRANSFER {id} paused");
    go_on(info, app, s);
}

/// The paused transfers whose drives are open again go on.
pub(crate) fn go_on(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let waiting = s.queue.paused();
    for id in waiting {
        let Some((source_id, target_id)) = s
            .transfers
            .get(&id)
            .map(|job| (job.source_id.clone(), job.target_id.clone()))
        else {
            continue;
        };
        let handle = |s: &mut DriveState, have: bool, drive_id: &str| {
            if have {
                return None;
            }
            let open = s
                .slot_index(drive_id)
                .is_some_and(|index| !s.slots[index].locked());
            open.then(|| crate::open_drive(s, drive_id)).flatten()
        };
        let (has_source, has_target) = s
            .transfers
            .get(&id)
            .map_or((true, true), |job| (job.source.is_some(), job.target.is_some()));
        let source = handle(s, has_source, &source_id);
        let target = handle(s, has_target, &target_id);
        let Some(job) = s.transfers.get_mut(&id) else {
            continue;
        };
        if job.source.is_none() {
            job.source = source;
        }
        if job.target.is_none() {
            job.target = target;
        }
        if job.source.is_none() || job.target.is_none() {
            continue;
        }
        // A flag of its own: the thread that was told to stop keeps the old one.
        job.cancel = Arc::new(AtomicBool::new(false));
        job.paused = false;
        s.queue.go_on(id);
        println!("AZDRIVE_TRANSFER {id} goes on");
    }
    actions::pump_queue(info, app, s);
}

/// `plan` without what its earlier runs did: the renames in `moved` and the files that are at the
/// target. Every choice stays as the user made it, and so does what each file expects at the
/// target: a file that came there since is a conflict of the run, not replaced.
///
/// # Errors
///
/// A look at a drive that failed: nothing is known then, and nothing may run.
pub(crate) fn what_is_left(
    mut plan: Plan,
    moved: &[(String, String)],
    source: &dyn Drive,
    target: &dyn Drive,
) -> Result<Plan, DriveError> {
    plan.moves.retain(|(from, _)| !moved.iter().any(|(gone, _)| gone == from));
    let mut left = Vec::with_capacity(plan.files.len());
    for file in std::mem::take(&mut plan.files) {
        if !landed(&file, source, target)? {
            left.push(file);
        }
    }
    plan.files = left;
    let mut folders = Vec::with_capacity(plan.folders.len());
    for folder in std::mem::take(&mut plan.folders) {
        if !ops::folder_exists(target, &folder)? {
            folders.push(folder);
        }
    }
    plan.folders = folders;
    Ok(plan)
}

/// What is at `key`, `None` for nothing.
fn look(drive: &dyn Drive, key: &str) -> Result<Option<ObjectInfo>, DriveError> {
    match drive.head(key) {
        Ok(info) => Ok(Some(info)),
        Err(DriveError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether an earlier run put `file` at the target: something of its size is there, and it is not
/// the file the user chose to replace.
fn landed(file: &PlannedFile, source: &dyn Drive, target: &dyn Drive) -> Result<bool, DriveError> {
    if file.conflict && !matches!(file.choice, Some(Choice::Replace | Choice::KeepBoth)) {
        // Skipped: the run says so again.
        return Ok(false);
    }
    let Some(there) = look(target, &file.target_key)? else {
        return Ok(false);
    };
    if file.conflict && file.choice == Some(Choice::Replace) {
        let as_planned = match (&file.target_etag, &there.etag) {
            (Some(then), Some(now)) => then == now,
            _ => file.target_size == Some(there.size) && file.target_modified == there.modified,
        };
        if as_planned {
            return Ok(false);
        }
    }
    let size = match file.size {
        Some(size) => Some(size),
        None => look(source, &file.source_key)?.map(|info| info.size),
    };
    // No size at all: the source is gone, a move took it away after it landed.
    Ok(size.is_none_or(|size| size == there.size))
}
