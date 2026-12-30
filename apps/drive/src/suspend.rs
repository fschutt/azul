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

use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azul::prelude::*;
use azul_storage::{
    config::{DriveEntry, DriveLocation},
    ops,
    xfer::Plan,
    Drive, DriveError,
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
    /// The items it renamed, `(from, to)`.
    pub moved: Vec<(String, String)>,
    /// The files it wrote at the target, `(source key, target key)`.
    pub copied: Vec<(String, String)>,
    /// What there is to say of those: a file that was copied, and kept where it was. What failed
    /// is tried again and says so itself.
    failed: Vec<(String, azul_appkit::l10n::Text)>,
    /// The files whose disk did not take the mark "downloaded".
    unmarked: Vec<String>,
}

impl Before {
    /// A run that a pause stopped.
    pub(crate) fn add(&mut self, report: TransferReport) {
        self.done += report.done;
        self.moved.extend(report.moved);
        let copied: HashSet<&String> = report.copied.iter().map(|(from, _)| from).collect();
        self.failed
            .extend(report.failed.into_iter().filter(|(key, _)| copied.contains(key)));
        self.copied.extend(report.copied);
        self.unmarked.extend(report.unmarked);
    }

    /// The whole transfer, `last` its last run.
    pub(crate) fn with(self, mut last: TransferReport) -> TransferReport {
        last.done += self.done;
        last.moved = self.moved.into_iter().chain(last.moved).collect();
        last.copied = self.copied.into_iter().chain(last.copied).collect();
        last.failed = self.failed.into_iter().chain(last.failed).collect();
        last.unmarked = self.unmarked.into_iter().chain(last.unmarked).collect();
        last
    }
}

/// Whether the drive of `slot` is encrypted, as this computer wrote it down. A space always is.
fn is_encrypted(slot: &Slot) -> bool {
    slot.entry.space().is_some()
        || slot
            .entry
            .encryption_record()
            .is_some_and(|record| record.encrypted)
}

/// The app was suspended for more than [`AWAY_SECONDS`] (`azul_appkit::suspend`).
pub(crate) extern "C" fn on_away(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        lock_encrypted(s);
        // A paused transfer keeps nobody waiting: the next one of other drives starts.
        actions::pump_queue(info, app, s);
    })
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

/// After a job's answer: a lock that waited for an encryption, and the paused transfers whose
/// drives are open again - by Unlock, or because the drive was added again with a code.
pub(crate) fn after_job(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.lock_when_encrypted && crate::closing::work_of(s).encrypting == 0 {
        s.lock_when_encrypted = false;
        lock_encrypted(s);
        actions::pump_queue(info, app, s);
    }
    if !s.queue.paused().is_empty() {
        go_on(info, app, s);
    }
}

/// Drive `drive_id` leaves the window: its paused transfers never go on, so they end.
pub(crate) fn drive_gone(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    for id in paused_of(s, drive_id) {
        actions::cancel_transfer(info, app, s, id);
    }
}

/// Whether `new`, which takes the id of `old`, names the same files. An Azlin drive is told by its id at
/// the token server, whatever this device wrote down of it besides; a data source with secrets of its own
/// may be another account's.
pub(crate) fn same_place(old: &DriveEntry, new: &DriveEntry) -> bool {
    match (old.azlin(), new.azlin()) {
        (Some(old), Some(new)) => old == new,
        (None, None) => {
            old.location == new.location
                && !matches!(new.location, DriveLocation::Opendal { keyring: true, .. })
        }
        _ => false,
    }
}

/// The transfers to or from `drive_id` that are paused, or will be when their thread has stopped.
pub(crate) fn paused_of(s: &DriveState, drive_id: &str) -> Vec<u64> {
    let mut ids: Vec<u64> = s
        .transfers
        .iter()
        .filter(|(_, job)| job.paused && (job.source_id == drive_id || job.target_id == drive_id))
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    ids
}

/// The transfers to or from `drive_id` let go of both their drives: a paused transfer has no end of
/// its own, and a handle holds the drive's keys, through every later Lock. A drive that is no drive of
/// the window (a folder a file was opened from) stays; it has no keys and could not be opened again.
/// A transfer whose thread runs is told to stop and pauses when it says so ([`paused`]).
pub(crate) fn pause_transfers(s: &mut DriveState, drive_id: &str) {
    let slots: HashSet<&str> = s.slots.iter().map(|slot| slot.entry.id.as_str()).collect();
    let mut theirs = Vec::new();
    for (id, job) in &mut s.transfers {
        if job.source_id != drive_id && job.target_id != drive_id {
            continue;
        }
        job.paused = true;
        job.cancel.store(true, Ordering::SeqCst);
        if slots.contains(job.source_id.as_str()) {
            job.source = None;
        }
        if slots.contains(job.target_id.as_str()) {
            job.target = None;
        }
        theirs.push(*id);
    }
    for id in theirs {
        // One that asks about a conflict counts as running and has no thread that will say it stopped. An
        // open conflict in its plan does not say so: its thread may be looking for what is left of it.
        let asked = s.popup.drop_conflict(id);
        if asked || s.queue.running().map(|job| job.id) != Some(id) {
            s.queue.pause(id);
        }
    }
}

/// The thread of transfer `id` stopped for a pause: it waits for its drives, which may be open
/// again by now.
pub(crate) fn paused(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, id: u64) {
    s.queue.pause(id);
    println!("AZDRIVE_TRANSFER {id} paused");
    go_on(info, app, s);
}

/// Whether a transfer may open drive `drive_id` again: its keys are there, and it does not wait for
/// the user's Unlock.
pub(crate) fn is_open(s: &DriveState, drive_id: &str) -> bool {
    !s.unlocks.waits_for_user(drive_id)
        && s.slot_index(drive_id).is_some_and(|index| !s.slots[index].locked())
}

/// The paused transfers whose drives are open again go on.
pub(crate) fn go_on(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    for id in s.queue.paused() {
        let Some(job) = s.transfers.get(&id) else {
            continue;
        };
        let sides = [
            (job.source_id.clone(), job.source.clone()),
            (job.target_id.clone(), job.target.clone()),
        ];
        // Both drives or none: a paused transfer keeps no drive while it waits for the other.
        if sides.iter().any(|(drive_id, held)| held.is_none() && !is_open(s, drive_id)) {
            continue;
        }
        let [source, target] =
            sides.map(|(drive_id, held)| held.or_else(|| crate::open_drive(s, &drive_id)));
        if source.is_none() || target.is_none() {
            // Its keys are there and it does not open (the reason is said): nothing would wake it again.
            actions::cancel_transfer(info, app, s, id);
            continue;
        }
        let Some(job) = s.transfers.get_mut(&id) else {
            continue;
        };
        job.source = source;
        job.target = target;
        // A flag of its own: the thread that was told to stop keeps the old one.
        job.cancel = Arc::new(AtomicBool::new(false));
        job.paused = false;
        s.queue.go_on(id);
        println!("AZDRIVE_TRANSFER {id} goes on");
    }
    actions::pump_queue(info, app, s);
}

/// `plan` without what its earlier runs did ([`Before`]). Every choice stays as the user made it, and
/// so does what each file expects at the target: a file that came there since is a conflict of the
/// run, not replaced.
///
/// # Errors
///
/// A look at the target that failed: nothing is known then, and nothing may run.
pub(crate) fn what_is_left(
    mut plan: Plan,
    before: &Before,
    target: &dyn Drive,
) -> Result<Plan, DriveError> {
    let moved: HashSet<&(String, String)> = before.moved.iter().collect();
    let copied: HashSet<(&String, &String)> =
        before.copied.iter().map(|(from, to)| (from, to)).collect();
    plan.moves.retain(|pair| !moved.contains(pair));
    plan.files
        .retain(|file| !copied.contains(&(&file.source_key, &file.target_key)));
    let mut folders = Vec::with_capacity(plan.folders.len());
    for folder in std::mem::take(&mut plan.folders) {
        if !ops::folder_exists(target, &folder)? {
            folders.push(folder);
        }
    }
    plan.folders = folders;
    Ok(plan)
}
