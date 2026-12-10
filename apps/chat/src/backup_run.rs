//! The backup of the conversations into the team drive, and the restore from it, on threads (a drive can be slow: never on the
//! window's thread). The team drive is the folder on this computer that AzDrive keeps in sync (`drive_dir`); the segments are sealed
//! under the history key before they are written (azlin-chat-core's `backup`), so the drive and whoever reads it see no text.
//!
//! A copy runs once a minute while the backup is on, and when the person asks. A restore reads every device's folders of the drive and
//! folds the records the device lacks into its logs and its store.

use std::path::PathBuf;

use azul::{
    callbacks::{CallbackInfo, TimerCallbackInfo, TimerCallbackReturn, WriteBackCallbackType},
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::l10n::{t_args, Arg};
use azul_chat_core::{
    backup::{Backup, HistoryKey},
    log::Log,
    seal::SealKey,
    space::Index,
    store::{Loaded, Store},
};
use azul_storage::LocalDrive;

use crate::{
    identity::STORE_PURPOSE,
    ui::{wall_ms, ChatApp},
};

/// How often a copy runs while the backup is on (ms).
pub(crate) const EVERY_MS: u64 = 60_000;

/// What a thread does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
    Push,
    Restore,
}

/// What a thread found.
pub(crate) enum Outcome {
    /// The segments written to the drive and the segments the drive lacks no longer.
    Pushed { segments: usize },
    /// The index and the conversations of the drive.
    Restored { index: Index, rooms: Vec<(String, Loaded)> },
    Failed(String),
}

struct Init {
    work: Work,
    root: PathBuf,
    /// The key the store is sealed under (derived from the device's identity here, so the thread never holds the identity).
    store_key: SealKey,
    writer: String,
    drive_dir: PathBuf,
    history: HistoryKey,
    index: Index,
    rooms: Vec<String>,
    on_done: WriteBackCallbackType,
}

struct Reply {
    work: Work,
    outcome: Outcome,
}

/// Whether a copy can run now: a team drive is set, the backup is on, the key and the store are here, and none runs.
pub(crate) fn can_push(s: &ChatApp) -> bool {
    !s.sample && s.backup.signed_in && s.backup.on && s.backup.has_key && !s.backup.busy && s.identity.is_some() && s.store.is_some()
}

/// Starts `work` on a thread. False: it cannot start (no drive, no key, no identity, one runs already).
pub(crate) fn begin(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny, work: Work) -> bool {
    if s.backup.busy || !s.backup.signed_in {
        return false;
    }
    let (Some(me), Some(drive_dir), Some(history)) = (s.identity.as_ref(), s.drive_dir.clone(), s.history.as_ref()) else {
        return false;
    };
    if s.store.is_none() {
        return false;
    }
    let Ok(store_key) = SealKey::derive(me.to_secret_json().as_bytes(), STORE_PURPOSE) else {
        return false;
    };
    let init = Init {
        work,
        root: s.data_root.clone(),
        store_key,
        writer: s.me.clone(),
        drive_dir,
        history: history.duplicate(),
        index: s.index.clone(),
        rooms: s.index.spaces.iter().map(|sp| sp.id.clone()).collect(),
        on_done,
    };
    s.backup.busy = true;
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(init), app.clone(), backup_thread));
    true
}

extern "C" fn backup_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init.downcast_ref::<Init>().map(|i| {
        (i.work, i.root.clone(), i.store_key.duplicate(), i.writer.clone(), i.drive_dir.clone(), i.history.duplicate(), i.index.clone(), i.rooms.clone(), i.on_done)
    }) else {
        return;
    };
    let (work, root, store_key, writer, drive_dir, history, index, rooms, on_done) = job;
    let outcome = match run(work, &root, store_key, &writer, &drive_dir, &history, &index, &rooms) {
        Ok(outcome) => outcome,
        Err(why) => Outcome::Failed(why),
    };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_done, RefAny::new(Reply { work, outcome }))));
}

#[allow(clippy::too_many_arguments)]
fn run(
    work: Work,
    root: &std::path::Path,
    store_key: SealKey,
    writer: &str,
    drive_dir: &std::path::Path,
    history: &HistoryKey,
    index: &Index,
    rooms: &[String],
) -> Result<Outcome, String> {
    let drive = LocalDrive::new(drive_dir);
    let backup = Backup::new(&drive, history.bytes(), writer).map_err(|e| e.to_string())?;
    match work {
        Work::Push => {
            let store = Store::open(root, store_key, writer).map_err(|e| e.to_string())?;
            let mut segments = 0;
            for room in rooms {
                segments += backup.push_room(&store, room).map_err(|e| e.to_string())?.segments;
            }
            backup.push_index(index).map_err(|e| e.to_string())?;
            Ok(Outcome::Pushed { segments })
        }
        Work::Restore => {
            let index = backup.restore_index().map_err(|e| e.to_string())?;
            let mut restored = Vec::new();
            for room in backup.rooms().map_err(|e| e.to_string())? {
                let loaded = backup.restore_room(&room).map_err(|e| e.to_string())?;
                restored.push((room, loaded));
            }
            Ok(Outcome::Restored { index, rooms: restored })
        }
    }
}

/// A thread is done: the state learns what it did.
pub(crate) extern "C" fn on_done(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some((work, outcome)) = msg.downcast_mut::<Reply>().map(|mut r| {
        let outcome = std::mem::replace(&mut r.outcome, Outcome::Failed(String::new()));
        (r.work, outcome)
    }) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    s.backup.busy = false;
    match outcome {
        Outcome::Pushed { segments } => {
            s.backup.waiting = 0;
            s.backup.last_ms = wall_ms();
            if work == Work::Push && segments > 0 {
                println!("AZCHAT_BACKUP {segments}");
            }
        }
        Outcome::Restored { index, rooms } => {
            let (spaces, records) = fold_restored(s, index, rooms);
            s.notice = t_args("azchat-restored", &[("spaces", Arg::from(spaces)), ("records", Arg::from(records))]);
            println!("AZCHAT_RESTORED {spaces} {records}");
            let ids: Vec<String> = s.index.spaces.iter().map(|sp| sp.id.clone()).collect();
            for id in ids {
                crate::engine::track(s, &id, false);
            }
            if s.current.is_none() {
                s.current = s.index.spaces.first().map(|sp| sp.id.clone());
            }
        }
        Outcome::Failed(why) => {
            s.notice = t_args("azchat-backup-failed", &[("why", Arg::from(why))]);
        }
    }
    Update::RefreshDom
}

/// The restored conversations folded into the app: the spaces it lacks are listed, the records it lacks are applied and kept. How many
/// spaces and records were new.
fn fold_restored(s: &mut ChatApp, index: Index, rooms: Vec<(String, Loaded)>) -> (usize, usize) {
    let before = s.index.spaces.len();
    s.index.merge(&index);
    let spaces = s.index.spaces.len().saturating_sub(before);
    let mut total = 0;
    for (room, loaded) in rooms {
        if s.index.find(&room).is_none() {
            continue;
        }
        let log = s.logs.entry(room.clone()).or_insert_with(Log::new);
        let mut fresh = Vec::new();
        for record in loaded.records {
            if !log.has(&record.id) {
                log.apply(&record);
                fresh.push(record);
            }
        }
        total += fresh.len();
        if let Some(newest) = fresh.iter().map(|r| r.entry.ts).max() {
            if let Some(sp) = s.index.find_mut(&room) {
                sp.active = sp.active.max(newest);
            }
        }
        s.keep(&room, &fresh);
    }
    crate::actions::save_index(s);
    (spaces, total)
}

/// Every [`EVERY_MS`]: a copy, when one can run.
extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let started = match data.downcast_mut::<ChatApp>() {
        Some(mut guard) => can_push(&guard) && begin(&mut guard, &mut info.callback_info, &app, Work::Push),
        None => false,
    };
    if started {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// Starts the timer of the copies (once, with the window).
pub(crate) fn start_timer(info: &mut CallbackInfo, app: &RefAny) {
    let timer = Timer::create(app.clone(), tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(EVERY_MS)));
    info.add_timer(TimerId::unique(), timer);
}
