//! `SyncFolder`: a folder on this computer paired with a folder of a space.
//!
//! In a space of an account the files are kept under their names, and `list` and `get` show them. In
//! a folder of a plain drive they are kept in the sync engine's own layout (an index and the
//! contents): another synced folder of the same path reads them, `list` and `get` do not show them by
//! name.
//!
//! The drive below a space of an account changes when the space gets a new key or this member
//! another role. The next pass opens the session over the new one; its state is on disk.
//!
//! A pass runs on the thread that calls `sync_now`. `start` runs passes on a thread of its own,
//! one after the other, until `stop`. The state of the pairing (the files, the problems, the
//! questions that wait) is kept on disk under the seams' state root, so a new `SyncFolder` for the
//! same two folders picks up where the last one stopped.

use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use azcloud_kit::{
    ops,
    sync::{
        drive_store::DriveStore,
        session::{FileState, Resolution, SyncSession, SyncSetup, SyncStates},
    },
};
use azlin_space_kit::Stamp;
use azul_css::{AzString, StringVec};
use azul_storage::Drive;

use crate::{
    client::of_service,
    handles::{StorageCancel, SyncFolder},
    convert::{file_entries, held, problems},
    limits,
    space::{Holder, SpaceInner},
    types::*,
};

/// The most files a synced folder moves at the same time, whatever the config says.
pub const PARALLEL_MAX: u32 = 64;

/// Where an event of a pass goes. It is called on the thread that runs the pass.
pub type EventSink = Arc<dyn Fn(StorageSyncEvent) + Send + Sync>;

type MakeSession = Box<dyn Fn(Arc<dyn Drive>) -> SyncSession + Send + Sync>;

/// The session, and the key and role of the space it was opened for.
#[derive(Clone)]
struct Opened {
    stamp: Option<Stamp>,
    session: Arc<SyncSession>,
}

pub(crate) struct FolderInner {
    /// The space or the drive on the other side.
    holder: Holder,
    /// Makes the session over a drive.
    make: MakeSession,
    session: Mutex<Opened>,
    dry_run: bool,
    poll: Duration,
    paused: AtomicBool,
    running_pass: AtomicBool,
    stop: AtomicBool,
    /// The flag of the pass that runs now, so `cancel` and `stop` can set it.
    current: Mutex<Option<StorageCancel>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    sink: Mutex<Option<EventSink>>,
}


fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A flag that is set while a pass runs and is cleared when the pass ends, however it ends.
struct PassGuard<'a>(&'a AtomicBool);

impl<'a> PassGuard<'a> {
    fn enter(flag: &'a AtomicBool) -> Option<PassGuard<'a>> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| PassGuard(flag))
    }
}

impl Drop for PassGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Drop for FolderInner {
    fn drop(&mut self) {
        // The worker holds only a weak share while it waits, so it ends by itself. It is not
        // joined here: the last share may be dropped on the worker's own thread.
        self.stop.store(true, Ordering::SeqCst);
        if let Some(current) = locked(&self.current).as_ref() {
            current.cancel();
        }
    }
}

/// A folder of a space as a key prefix: empty, or ending in `/`.
fn prefix_of(path: &str) -> Result<String, SyncError> {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    azul_storage::key::check_key(trimmed)?;
    Ok(format!("{trimmed}/"))
}

impl FolderInner {
    /// The session as it was last opened. Asks nobody.
    fn last(&self) -> Arc<SyncSession> {
        Arc::clone(&locked(&self.session).session)
    }

    /// The session over the drive as this member may use it now.
    fn session(&self) -> Result<Arc<SyncSession>, SyncError> {
        let Holder::Kit { space, service } = &self.holder else {
            return Ok(self.last());
        };
        // First the stamp, then the drive: when the key changes in between, the next pass opens a new one.
        let stamp = space.stamp().map_err(|e| of_service(service, e))?;
        // This takes uploads in and looks for what other devices wrote, too.
        let drive = self.holder.drive()?;
        let mut opened = locked(&self.session);
        if opened.stamp != Some(stamp) {
            *opened = Opened { stamp: Some(stamp), session: Arc::new((self.make)(drive)) };
        }
        Ok(Arc::clone(&opened.session))
    }

    fn clean_exclude(rules: &StringVec) -> Result<Vec<String>, SyncError> {
        let rules = rules.as_ref();
        limits::count("the exclude rules", rules.len(), limits::EXCLUDE_RULES_MAX)?;
        let mut out = Vec::with_capacity(rules.len());
        for rule in rules {
            limits::text("an exclude rule", rule.as_str(), limits::PATH_BYTES_MAX)?;
            out.push(rule.as_str().to_string());
        }
        Ok(out)
    }
}

impl SyncFolder {
    pub(crate) fn open(
        space: &SpaceInner,
        local_path: &str,
        path: &str,
        mode: SyncMode,
        config: StorageSyncConfig,
    ) -> Result<SyncFolder, SyncError> {
        limits::local_path("the folder", local_path)?;
        limits::space_path("the path in the space", path)?;
        let folder = Path::new(local_path);
        match mode {
            SyncMode::TwoWay => fs::create_dir_all(folder)?,
            SyncMode::UploadOnly => {
                if !folder.is_dir() {
                    return Err(SyncError::new(
                        SyncErrorKind::NotFound,
                        format!("{local_path} is not a folder: a backup copies a folder that exists"),
                    ));
                }
            }
        }
        let mut setup = SyncSetup::new(&space.name, &prefix_of(path)?, folder);
        setup.backup = mode == SyncMode::UploadOnly;
        setup.paused = config.paused;
        setup.exclude = FolderInner::clean_exclude(&config.exclude)?;
        let state_dir = setup.state_dir(&space.seams.state_root);
        fs::create_dir_all(&state_dir)?;
        let named = matches!(space.holder, Holder::Kit { .. });
        let device = space.seams.device.clone();
        let parallel = (config.parallel > 0).then(|| config.parallel.min(PARALLEL_MAX) as usize);
        let limit = crate::convert::limit(&config.transfer_limit_bytes);
        let make: MakeSession = Box::new(move |drive| {
            let (setup, dir) = (setup.clone(), state_dir.clone());
            let mut session = if named {
                SyncSession::named(setup, dir, &device, drive)
            } else {
                SyncSession::plain(setup, dir, &device, Arc::new(DriveStore::new(drive)))
            };
            if let Some(parallel) = parallel {
                session = session.with_parallel(parallel);
            }
            session.with_transfer_limit(limit)
        });
        let first = Opened { stamp: None, session: Arc::new(make(space.holder.drive()?)) };
        Ok(SyncFolder::wrap(FolderInner {
            holder: space.holder.clone(),
            make,
            session: Mutex::new(first),
            dry_run: config.dry_run,
            poll: space.seams.poll,
            paused: AtomicBool::new(config.paused),
            running_pass: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            current: Mutex::new(None),
            worker: Mutex::new(None),
            sink: Mutex::new(None),
        }))
    }

    fn parts(&self) -> Result<&FolderInner, SyncError> {
        self.inner().ok_or_else(|| SyncError::empty_handle("synced folder"))
    }

    /// Where the folder stands now, from what the last pass left. Asks nothing of the network.
    ///
    /// `Idle` is a promise: every file of the folder is on the drive in its newest version. A file that is
    /// left behind for any reason (in use, a name the drive cannot hold, no space, a pass that was cut) makes
    /// it `NeedsAttention`, and `pending` counts those files.
    #[must_use]
    pub fn status(&self) -> SyncStatus {
        let Ok(inner) = self.parts() else {
            return SyncStatus {
                state: SyncFolderState::Stopped,
                pending: 0,
                conflicts: 0,
                last_sync: azul_core::json::OptionI64::None,
                error: azul_css::corety::OptionString::None,
                problems: 0,
            };
        };
        let session = inner.last();
        let report = ops::sync_status(&session);
        let running = inner.running_pass.load(Ordering::SeqCst);
        // A pass that was cut could not write down that it was; the one that runs is not cut.
        let states = if running { session.states() } else { SyncStates::as_left(session.dir()) };
        // The rule AzDrive's own status line follows (`sync::standing`).
        let behind = states.behind();
        let pending = states
            .files
            .keys()
            .filter(|key| {
                matches!(
                    states.state_of(key.as_str()),
                    Some(FileState::Uploading { .. } | FileState::Downloading { .. })
                )
            })
            .count();
        let worker_runs = locked(&inner.worker).as_ref().is_some_and(|w| !w.is_finished());
        let left = behind.as_ref().map_or(0, |b| usize::try_from(b.count.saturating_add(b.others)).unwrap_or(usize::MAX));
        let needs_attention = behind.is_some()
            || report.conflicts > 0
            || report.waiting_for_answer
            || report.cannot_sync > 0
            || report.last_error.is_some();
        let state = if running {
            SyncFolderState::Syncing
        } else if inner.paused.load(Ordering::SeqCst) {
            SyncFolderState::Paused
        } else if needs_attention {
            SyncFolderState::NeedsAttention
        } else if worker_runs && report.last_pass.is_none() {
            // The first pass of a started folder is on its way: nothing is known to be on the drive yet.
            SyncFolderState::Syncing
        } else if worker_runs {
            SyncFolderState::Idle
        } else {
            SyncFolderState::Stopped
        };
        SyncStatus {
            state,
            pending: crate::convert::n(pending.max(left)),
            conflicts: report.conflicts,
            last_sync: crate::error::time(report.last_pass.and_then(|t| u64::try_from(t).ok())),
            error: crate::error::text(report.last_error),
            problems: crate::convert::n(report.problems.len()),
        }
    }

    /// Runs one pass: scan both sides, merge, upload, download. Blocks until it is done. A paused
    /// folder runs it too: `pause` holds back the passes of `start`, not this call.
    ///
    /// # Errors
    ///
    /// `Conflict` when a pass of this folder already runs, `Cancelled`, `Denied` and `Transport`
    /// as the drive answers, `Io` for a folder here that cannot be read.
    pub fn sync_now(&self) -> Result<StorageSyncReport, SyncError> {
        self.sync_now_with(StorageCancel::create())
    }

    /// `sync_now` that stops at the next file when `cancel` is set.
    ///
    /// # Errors
    ///
    /// As `sync_now`.
    pub fn sync_now_with(&self, cancel: StorageCancel) -> Result<StorageSyncReport, SyncError> {
        let inner = self.parts()?;
        run_pass(inner, cancel)
    }

    /// What a pass would do now. The same plan, nothing moved on either side.
    ///
    /// # Errors
    ///
    /// As `sync_now`.
    pub fn estimate(&self) -> Result<StorageSyncReport, SyncError> {
        let inner = self.parts()?;
        let cancel = StorageCancel::create();
        let report = ops::sync_estimate(&*inner.session()?, cancel.flag().ok_or_else(|| SyncError::empty_handle("flag"))?)?;
        Ok(StorageSyncReport::from(&report))
    }

    /// Starts passes in the background: one now, then one after each wait, until `stop`. A
    /// folder that is already started stays so.
    ///
    /// # Errors
    ///
    /// `Io` when the thread cannot be made.
    pub fn start(&self) -> Result<(), SyncError> {
        let inner = self.parts()?;
        let mut worker = locked(&inner.worker);
        if worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return Ok(());
        }
        let Some(share) = self.share() else {
            return Err(SyncError::empty_handle("synced folder"));
        };
        let weak = Arc::downgrade(&share);
        drop(share);
        inner.stop.store(false, Ordering::SeqCst);
        let handle = thread::Builder::new()
            .name("azul-sync-folder".to_string())
            .spawn(move || watch(&weak))
            .map_err(SyncError::from)?;
        *worker = Some(handle);
        Ok(())
    }

    /// Stops the passes of `start`, and the pass that runs, at its next file. Returns when the
    /// thread has ended. Called from an event callback it does not wait for itself.
    pub fn stop(&self) {
        let Ok(inner) = self.parts() else { return };
        inner.stop.store(true, Ordering::SeqCst);
        cancel_current(inner);
        let handle = locked(&inner.worker).take();
        if let Some(handle) = handle {
            if handle.thread().id() != thread::current().id() {
                // A panic of the worker is already a stopped worker.
                let _ = handle.join();
            }
        }
    }

    /// Holds back the passes of `start`. A pass that runs is finished first.
    pub fn pause(&self) {
        if let Ok(inner) = self.parts() {
            inner.paused.store(true, Ordering::SeqCst);
        }
    }

    /// Lets the passes of `start` run again.
    pub fn resume(&self) {
        if let Ok(inner) = self.parts() {
            inner.paused.store(false, Ordering::SeqCst);
        }
    }

    /// Stops the pass that runs now, at its next file. The passes of `start` go on.
    pub fn cancel(&self) {
        if let Ok(inner) = self.parts() {
            cancel_current(inner);
        }
    }

    /// Where events of passes go: the plan, each file that starts and each that ends. The sink
    /// runs on the thread of the pass and must be quick. A new sink replaces the old one.
    pub fn set_event_sink(&self, sink: EventSink) {
        if let Ok(inner) = self.parts() {
            *locked(&inner.sink) = Some(sink);
        }
    }

    /// Takes the event sink away.
    pub fn clear_event_sink(&self) {
        if let Ok(inner) = self.parts() {
            *locked(&inner.sink) = None;
        }
    }

    /// What the engine reports as a problem now, the worst first.
    #[must_use]
    pub fn problems(&self) -> SyncProblemVec {
        self.parts().map_or_else(|_| Vec::<SyncProblem>::new().into(), |inner| problems(&inner.last().problems().problems))
    }

    /// The files that changed on both sides and wait for an answer.
    #[must_use]
    pub fn conflicts(&self) -> StorageHeldConflictVec {
        let Ok(inner) = self.parts() else { return Vec::<StorageHeldConflict>::new().into() };
        let states = inner.last().states();
        let list: Vec<_> = states.conflicts().into_iter().cloned().collect();
        held(&list)
    }

    /// The files of the folder and the state of each, in path order.
    #[must_use]
    pub fn files(&self) -> StorageFileEntryVec {
        self.parts().map_or_else(
            |_| Vec::<StorageFileEntry>::new().into(),
            |inner| file_entries(&inner.last().states()),
        )
    }

    /// Answers a file that changed on both sides.
    ///
    /// # Errors
    ///
    /// `NotFound` when the file is not in conflict.
    pub fn resolve(&self, path: AzString, choice: SyncResolution) -> Result<(), SyncError> {
        let inner = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        Ok(ops::sync_resolve(&inner.last(), path.as_str(), Resolution::from(choice))?)
    }

    /// Answers the question about deleting many files: delete them too, or keep them.
    ///
    /// # Errors
    ///
    /// `Conflict` when a pass runs and would save over the answer.
    pub fn answer_mass_delete(&self, delete_too: bool) -> Result<(), SyncError> {
        Ok(self.parts()?.last().answer_mass_delete(delete_too)?)
    }

    /// Answers the pause after a burst of changes: these changes are the user's own.
    ///
    /// # Errors
    ///
    /// What the states say when they cannot be kept.
    pub fn answer_burst(&self) -> Result<(), SyncError> {
        Ok(self.parts()?.last().answer_burst()?)
    }

    /// Keeps `paths` on this device (`on`) or lets them go (not `on`). A folder ends with `/`.
    ///
    /// # Errors
    ///
    /// `LimitExceeded` for more paths than a call takes.
    pub fn pin(&self, paths: StringVec, on: bool) -> Result<(), SyncError> {
        let inner = self.parts()?;
        let keys = path_list(&paths)?;
        inner.last().pin(&keys, on)?;
        Ok(())
    }

    /// Takes the bytes of `paths` off this device. The space keeps them. The paths that were
    /// freed are returned; a path that stayed (it is pinned, or has changes not sent) is not.
    ///
    /// # Errors
    ///
    /// `LimitExceeded` for more paths than a call takes.
    pub fn free_up(&self, paths: StringVec) -> Result<StringVec, SyncError> {
        let inner = self.parts()?;
        let keys = path_list(&paths)?;
        let freed = inner.session()?.free_up(&keys)?;
        Ok(crate::convert::strings(freed.freed))
    }

    /// Brings the file `path` down when it is in the space only, and gives where it is here.
    ///
    /// # Errors
    ///
    /// `NotFound` for a file that is not in the space.
    pub fn fetch(&self, path: AzString) -> Result<AzString, SyncError> {
        let inner = self.parts()?;
        limits::space_path("the path", path.as_str())?;
        let local = inner.session()?.open(path.as_str())?;
        Ok(AzString::from(local.to_string_lossy().into_owned()))
    }

    /// Reads the files again and compares them with what the space says they are.
    ///
    /// # Errors
    ///
    /// What the drive answers.
    pub fn verify(&self) -> Result<StorageVerifyReport, SyncError> {
        let report = self.parts()?.session()?.verify()?;
        Ok(StorageVerifyReport::from(&report))
    }
}

fn path_list(paths: &StringVec) -> Result<Vec<String>, SyncError> {
    let paths = paths.as_ref();
    limits::count("the paths", paths.len(), limits::PATHS_MAX)?;
    let mut keys = Vec::with_capacity(paths.len());
    for path in paths {
        limits::space_path("a path", path.as_str())?;
        keys.push(path.as_str().to_string());
    }
    Ok(keys)
}

fn cancel_current(inner: &FolderInner) {
    if let Some(current) = locked(&inner.current).as_ref() {
        current.cancel();
    }
}

fn run_pass(inner: &FolderInner, cancel: StorageCancel) -> Result<StorageSyncReport, SyncError> {
    let Some(flag) = cancel.flag() else {
        return Err(SyncError::empty_handle("stop flag"));
    };
    let Some(_running) = PassGuard::enter(&inner.running_pass) else {
        return Err(SyncError::new(SyncErrorKind::Conflict, "a pass of this folder is already running"));
    };
    let session = inner.session()?;
    *locked(&inner.current) = Some(cancel.clone());
    let sink = locked(&inner.sink).clone();
    let outcome = if inner.dry_run {
        ops::sync_estimate(&session, flag).map(|report| StorageSyncReport::from(&report))
    } else {
        let mut deliver = |event| {
            if let Some(sink) = sink.as_ref() {
                sink(StorageSyncEvent::from(event));
            }
        };
        ops::sync_pass(&session, flag, &mut deliver).map(|pass| {
            pass.report
                .as_ref()
                .map_or_else(|| StorageSyncReport::from(&azcloud_kit::sync::SyncReport::default()), StorageSyncReport::from)
        })
    };
    *locked(&inner.current) = None;
    Ok(outcome?)
}

/// The loop of `start`: a pass, a wait, until the folder is stopped or gone.
fn watch(weak: &std::sync::Weak<FolderInner>) {
    loop {
        let Some(inner) = weak.upgrade() else { return };
        if inner.stop.load(Ordering::SeqCst) {
            return;
        }
        if !inner.paused.load(Ordering::SeqCst) {
            // A failed pass is in the states and the problem list; the next one tries again.
            let _ = run_pass(&inner, StorageCancel::create());
        }
        let wait = inner.poll;
        drop(inner);
        let until = Instant::now() + wait;
        while Instant::now() < until {
            let Some(inner) = weak.upgrade() else { return };
            if inner.stop.load(Ordering::SeqCst) {
                return;
            }
            drop(inner);
            thread::sleep(Duration::from_millis(10).min(wait));
        }
    }
}
