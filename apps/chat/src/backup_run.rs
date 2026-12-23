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
use azul_appkit::l10n::{t, t_args, Arg};
use azul_chat_core::{
    backup::{Backup, BackupError, Found, HistoryKey},
    seal::SealKey,
    space::Index,
    store::Store,
};
use azul_storage::LocalDrive;

use crate::{
    identity::STORE_PURPOSE,
    ui::{wall_ms, BackupState, ChatApp, Kept},
};

/// How often a copy runs while the backup is on (ms).
pub(crate) const EVERY_MS: u64 = 60_000;

/// What a thread does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Work {
    Push,
    Restore,
    /// A restore with the key somebody just typed: it is kept only when it opened something.
    TryKey,
}

/// Why a copy or a restore stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Why {
    /// The folder of the team drive is not there.
    NoFolder,
    /// The folder of the team drive.
    Drive(String),
    /// The chats on this device.
    Store(String),
    Key,
    NoRandom,
}

impl From<BackupError> for Why {
    fn from(e: BackupError) -> Why {
        match e {
            BackupError::Drive(detail) => Why::Drive(detail),
            BackupError::Store(e) => Why::Store(e.to_string()),
            BackupError::Seal(_) => Why::Key,
            BackupError::NoRandom => Why::NoRandom,
        }
    }
}

impl Why {
    /// "The backup failed: ..".
    #[must_use]
    pub(crate) fn words(&self) -> String {
        let why = match self {
            Why::NoFolder => t("azchat-backup-why-no-folder"),
            Why::Drive(detail) => t_args("azchat-backup-why-drive", &[("detail", Arg::from(detail.clone()))]),
            Why::Store(detail) => t_args("azchat-backup-why-store", &[("detail", Arg::from(detail.clone()))]),
            Why::Key => t("azchat-backup-why-key"),
            Why::NoRandom => t("azchat-no-random"),
        };
        t_args("azchat-backup-failed", &[("why", Arg::from(why))])
    }
}

/// How the last copy to the team drive ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum LastCopy {
    /// None ended in this run: nobody knows yet what the drive holds.
    #[default]
    NotLooked,
    /// All that was here at `ms` is there.
    At { ms: u64 },
    /// All of it but `unread` pieces that do not read on this device.
    Partly { ms: u64, unread: usize },
    /// It stopped; `before` is the last one of this run that did not.
    Failed { why: Why, before: Option<u64> },
}

/// How the backup stands. Every place that says it matches this.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    NoDrive,
    Off,
    NoKey,
    NotLooked,
    Failed(Why),
    /// Something is not even on this device's disk.
    Unkept,
    /// So many segments are not in the drive.
    Behind(usize),
    /// Everything is there but so many pieces that do not read on this device.
    Unread(usize),
    /// Everything is in the drive.
    Whole,
}

impl BackupState {
    pub(crate) fn standing(&self) -> Standing {
        if !self.signed_in {
            return Standing::NoDrive;
        }
        if !self.on {
            return Standing::Off;
        }
        if !self.has_key {
            return Standing::NoKey;
        }
        match &self.last {
            LastCopy::Failed { why, .. } => Standing::Failed(why.clone()),
            LastCopy::NotLooked | LastCopy::At { .. } | LastCopy::Partly { .. } if self.unkept > 0 => Standing::Unkept,
            LastCopy::NotLooked | LastCopy::At { .. } | LastCopy::Partly { .. } if self.waiting > 0 => Standing::Behind(self.waiting),
            LastCopy::NotLooked => Standing::NotLooked,
            LastCopy::At { .. } => Standing::Whole,
            LastCopy::Partly { unread, .. } => Standing::Unread(*unread),
        }
    }

    /// Another drive or another key: what was known of the copy is about the one before, and so is what a thread that runs will say.
    pub(crate) fn forget_copy(&mut self) {
        self.last = LastCopy::NotLooked;
        self.turn += 1;
    }

    /// A copy went through that began with `taken` segments waiting; `unread` pieces do not read on this device.
    fn copied(&mut self, unread: usize, taken: usize, now: u64) -> Told {
        self.waiting = self.waiting.saturating_sub(taken);
        let was = std::mem::take(&mut self.last);
        if unread == 0 {
            self.last = LastCopy::At { ms: now };
            return Told::Nothing;
        }
        self.last = LastCopy::Partly { ms: now, unread };
        match was {
            LastCopy::Partly { unread: known, .. } if known == unread => Told::Known,
            LastCopy::Partly { .. } | LastCopy::NotLooked | LastCopy::At { .. } | LastCopy::Failed { .. } => Told::News,
        }
    }

    /// A copy stopped.
    fn stopped(&mut self, why: Why) -> Told {
        let (before, told) = match &self.last {
            LastCopy::At { ms } | LastCopy::Partly { ms, .. } => (Some(*ms), Told::News),
            LastCopy::Failed { why: known, before } => (*before, if *known == why { Told::Known } else { Told::News }),
            LastCopy::NotLooked => (None, Told::News),
        };
        self.last = LastCopy::Failed { why, before };
        told
    }
}

/// Whether the end of a copy is said in the window: a copy runs every minute, and the storage page says how it stands all the time.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// All is well.
    Nothing,
    /// The one before ended the same way.
    Known,
    News,
}

/// What a thread found.
pub(crate) enum Outcome {
    /// The segments written to the drive, and the pieces that do not read here.
    Pushed { segments: usize, unread: usize },
    Restored(Found),
    Failed(Why),
}

/// What a restore came to.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Restored {
    /// The drive holds no backup.
    Nothing,
    /// There is one, and this key opens none of it.
    WrongKey,
    /// There is one, and a newer AzChat wrote all of it.
    Newer,
    All { spaces: usize, records: usize },
    Partly { spaces: usize, records: usize, left_out: LeftOut },
    /// It was read and could not be written on this device; `words` say why.
    NotKept { words: String },
}

/// What of a backup was not restored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LeftOut {
    /// Pieces that did not open or read.
    pub(crate) pieces: usize,
    /// Pieces of a newer AzChat.
    pub(crate) newer: usize,
    /// Conversations that no list of a device names: their messages are there, and nobody knows what they are called or how to join them.
    pub(crate) unnamed: usize,
    /// Devices under another key.
    pub(crate) others: usize,
}

impl Restored {
    #[must_use]
    pub(crate) fn words(&self) -> String {
        match self {
            Restored::Nothing => t("azchat-restore-nothing"),
            Restored::WrongKey => t("azchat-restore-wrong-key"),
            Restored::Newer => t("azchat-restore-newer"),
            Restored::NotKept { words } => words.clone(),
            Restored::All { spaces, records } => restored_words(*spaces, *records),
            Restored::Partly { spaces, records, left_out } => {
                let mut said = restored_words(*spaces, *records);
                let LeftOut { pieces, newer, unnamed, others } = *left_out;
                for (count, key) in [
                    (pieces, "azchat-restore-pieces"),
                    (newer, "azchat-restore-newer-pieces"),
                    (unnamed, "azchat-restore-unnamed"),
                    (others, "azchat-restore-others"),
                ] {
                    if count > 0 {
                        said = format!("{said} {}", t_args(key, &[("count", Arg::from(count))]));
                    }
                }
                said
            }
        }
    }
}

fn restored_words(spaces: usize, records: usize) -> String {
    t_args("azchat-restored", &[("spaces", Arg::from(spaces)), ("records", Arg::from(records))])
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
    /// The segments that waited when it began.
    taken: usize,
    /// Which drive and key it is about ([`BackupState::turn`]).
    turn: u64,
    on_done: WriteBackCallbackType,
}

struct Reply {
    work: Work,
    outcome: Outcome,
    taken: usize,
    turn: u64,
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
        taken: s.backup.waiting,
        turn: s.backup.turn,
        on_done,
    };
    s.backup.busy = true;
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(init), app.clone(), backup_thread));
    true
}

extern "C" fn backup_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init.downcast_ref::<Init>().map(|i| {
        (i.work, i.root.clone(), i.store_key.duplicate(), i.writer.clone(), i.drive_dir.clone(), i.history.duplicate(), i.index.clone(), i.rooms.clone(), i.taken, i.turn, i.on_done)
    }) else {
        return;
    };
    let (work, root, store_key, writer, drive_dir, history, index, rooms, taken, turn, on_done) = job;
    let outcome = match run(work, &root, store_key, &writer, &drive_dir, &history, &index, &rooms) {
        Ok(outcome) => outcome,
        Err(why) => Outcome::Failed(why),
    };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_done, RefAny::new(Some(Reply { work, outcome, taken, turn })))));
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
) -> Result<Outcome, Why> {
    // a folder that was renamed or is not mounted would be made anew, in a place that no drive keeps in sync
    if !drive_dir.is_dir() {
        return Err(Why::NoFolder);
    }
    let drive = LocalDrive::new(drive_dir);
    let backup = Backup::new(&drive, history.bytes(), writer)?;
    match work {
        Work::Push => {
            let store = Store::open(root, store_key, writer).map_err(BackupError::from)?;
            let already = backup.already()?;
            let (mut segments, mut unread) = (0, 0);
            for room in rooms {
                let pushed = backup.push_room(&store, room, already)?;
                segments += pushed.segments;
                unread += pushed.unread;
            }
            backup.push_index(index)?;
            Ok(Outcome::Pushed { segments, unread })
        }
        Work::Restore | Work::TryKey => Ok(Outcome::Restored(backup.restore()?)),
    }
}

/// A thread is done: the state learns what it did.
pub(crate) extern "C" fn on_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = msg.downcast_mut::<Option<Reply>>().and_then(|mut reply| reply.take()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match done(s, reply) {
        TypedKey::Opens(key) => crate::actions::keep_history_key(s, &mut info, key),
        TypedKey::None | TypedKey::Unproven => {}
    }
    Update::RefreshDom
}

/// What a thread showed about a key that somebody typed.
#[must_use]
enum TypedKey {
    /// None was tried.
    None,
    /// It opened something of the drive: it is this device's from now on.
    Opens(HistoryKey),
    /// Nothing says that it is the right one: it is back in its field.
    Unproven,
}

/// Puts a reply into the state.
fn done(s: &mut ChatApp, reply: Reply) -> TypedKey {
    let Reply { work, outcome, taken, turn } = reply;
    s.backup.busy = false;
    if turn != s.backup.turn {
        // the drive or the key is another one meanwhile
        return TypedKey::None;
    }
    let opens = match &outcome {
        Outcome::Restored(found) => found.opened > 0,
        Outcome::Pushed { .. } | Outcome::Failed(_) => false,
    };
    let typed = match (work, s.history.take()) {
        (Work::TryKey, Some(key)) if opens => TypedKey::Opens(key),
        (Work::TryKey, Some(key)) => {
            s.backup.has_key = false;
            s.backup.entering = Some(key.text());
            TypedKey::Unproven
        }
        (Work::TryKey, None) => TypedKey::Unproven,
        (Work::Push | Work::Restore, key) => {
            s.history = key;
            TypedKey::None
        }
    };
    take_in(s, work, outcome, taken);
    typed
}

fn take_in(s: &mut ChatApp, work: Work, outcome: Outcome, taken: usize) {
    match outcome {
        Outcome::Pushed { segments, unread } => {
            match s.backup.copied(unread, taken, wall_ms()) {
                Told::News => s.notice = t_args("azchat-backup-unread", &[("count", Arg::from(unread))]),
                Told::Known | Told::Nothing => {}
            }
            if segments > 0 {
                println!("AZCHAT_BACKUP {segments}");
            }
        }
        Outcome::Restored(found) => {
            let restored = fold_restored(s, found);
            s.notice = restored.words();
            match &restored {
                Restored::NotKept { words } => eprintln!("[azchat] restored and not kept: {words}"),
                Restored::Nothing => println!("AZCHAT_RESTORED 0 0"),
                Restored::WrongKey => println!("AZCHAT_RESTORE_WRONG_KEY"),
                Restored::Newer => println!("AZCHAT_RESTORE_NEWER"),
                Restored::All { spaces, records } | Restored::Partly { spaces, records, .. } => println!("AZCHAT_RESTORED {spaces} {records}"),
            }
            let ids: Vec<String> = s.index.spaces.iter().map(|sp| sp.id.clone()).collect();
            for id in ids {
                crate::engine::track(s, &id, false);
            }
            if s.current.is_none() {
                s.current = s.index.spaces.first().map(|sp| sp.id.clone());
            }
        }
        Outcome::Failed(why) => {
            let words = why.words();
            let told = match work {
                Work::Push => s.backup.stopped(why),
                Work::Restore | Work::TryKey => Told::News,
            };
            match told {
                Told::News => s.notice = words,
                Told::Known | Told::Nothing => {}
            }
        }
    }
}

/// The restored conversations folded into the app: the spaces it lacks are listed, the records it lacks are kept and then applied.
fn fold_restored(s: &mut ChatApp, found: Found) -> Restored {
    let Found { index, rooms, gone, opened, skipped: pieces, newer, others } = found;
    let is_empty = index.spaces.is_empty() && rooms.iter().all(|(_, records)| records.is_empty());
    if is_empty && pieces == 0 {
        match (opened, newer, others) {
            (0, 0, 0) | (1.., 0, _) => return Restored::Nothing,
            (0, 0, _) => return Restored::WrongKey,
            (0, _, _) => return Restored::Newer,
            // what there is beside the newer pieces is empty: they are named below
            (1.., _, _) => {}
        }
    }
    let mut left_out = LeftOut { pieces, newer, unnamed: 0, others };
    let before = s.index.spaces.len();
    s.index.merge(&index);
    let spaces = s.index.spaces.len().saturating_sub(before);
    let mut records = 0;
    let mut not_kept = None;
    for (room, theirs) in rooms {
        if s.index.find(&room).is_none() {
            // one that this person left is missing on purpose
            if !theirs.is_empty() && !gone.contains(&room) && !s.index.gone.contains(&room) {
                left_out.unnamed += 1;
            }
            continue;
        }
        let known = s.logs.get(&room);
        let fresh: Vec<_> = theirs.into_iter().filter(|record| known.is_none_or(|log| !log.has(&record.id))).collect();
        // on the disk first: what is only shown would count as "there already" when the restore is tried again
        if !fresh.is_empty() {
            match s.write_down(&room, &fresh) {
                Kept::Whole => {}
                Kept::NoList(why) | Kept::Not(why) => {
                    not_kept = Some(why);
                    continue;
                }
                Kept::NoStore => {
                    not_kept = Some(t("azchat-restore-no-store"));
                    continue;
                }
            }
        }
        let log = s.logs.entry(room.clone()).or_default();
        for record in &fresh {
            log.apply(record);
        }
        records += fresh.len();
        if let Some(newest) = fresh.iter().map(|r| r.entry.ts).max() {
            if let Some(sp) = s.index.find_mut(&room) {
                sp.active = sp.active.max(newest);
            }
        }
    }
    if let Some(Err(e)) = s.store.as_ref().map(|store| store.write_index(&s.index)) {
        not_kept = Some(t_args("azchat-store-failed", &[("why", Arg::from(e.to_string()))]));
    }
    if let Some(words) = not_kept {
        Restored::NotKept { words }
    } else if left_out == LeftOut::default() {
        Restored::All { spaces, records }
    } else {
        Restored::Partly { spaces, records, left_out }
    }
}

/// Every [`EVERY_MS`]: a copy, when one can run.
extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let shows_more = match data.downcast_mut::<ChatApp>() {
        Some(mut guard) => {
            let unkept = guard.unkept.len();
            guard.keep_again();
            let started = can_push(&guard) && begin(&mut guard, &mut info.callback_info, &app, Work::Push);
            started || guard.unkept.len() != unkept
        }
        None => false,
    };
    if shows_more {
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

#[cfg(test)]
#[path = "backup_run_test.rs"]
mod backup_run_test;
