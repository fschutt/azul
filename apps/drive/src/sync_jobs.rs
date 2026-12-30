//! AzDrive's folder sync on worker threads (azlin-cloud-kit's `sync::session`) and what starts it.
//!
//! - One [`SyncJob`] per azul `Thread`: a PASS of a synced drive (its progress streamed back
//!   at most ten times a second while it runs), a cloud-only file OPENED (downloaded - and
//!   decrypted - first), files PINNED or FREED ("Free up space"), a conflict ANSWERED. The
//!   answers come back as [`SyncOutcome`]s ([`on_outcome`], on the UI thread).
//! - At the window's start every synced drive shows the states it kept (they outlive the
//!   app) and gets a pass; then a timer polls every synced drive that is not paused every
//!   `$AZDRIVE_SYNC_POLL` seconds (30 by default): a pass that finds nothing new is one
//!   conditional read of the drive (a HEAD of the plain index; an encrypted drive's own
//!   index polls its manifest) and a scan of the folder.
//! - A drive's calls go through the drive the window holds: an Azlin drive refreshes its
//!   credentials under the drive's keyring lock (azlin-cloud-kit's `AzlinAccount`, as
//!   `SharedKeyring::with_drive_token` does), so two AzDrive windows never spend one drive
//!   token twice. No call here takes the drive token itself.
//! - Plain drives sync through the plain index and blobs (`DriveStore`); an encrypted drive
//!   by name through its own index, or - "local copies: encrypted" - into the AZL1 object cache
//!   below its encryption (feature `encryption`).

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration as StdDuration, Instant},
};

use azcloud_kit::sync::{
    drive_store::DriveStore,
    session::{device_name, Freed, Pass, Resolution, SyncSession, SyncSetup, SyncStates},
    SyncEvent,
};
use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    prelude::*,
    sensor::NetworkState,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul::file::FilePath;
use azul_appkit::{
    client_health::Device,
    l10n::{Phrase, Text},
};
use azul_storage::{
    key,
    start_places::{self, StartPlace},
    Drive,
};

use crate::{
    browse::{self, Place},
    go,
    jobs::{Job, Outcome},
    l10n::cloud_error_text,
    spawn,
    sync_view::{self, DriveSync, Running, SyncAction, SyncDialog},
    DriveState, Popup,
};

// ==== The worker's side ====

/// What a pass has done so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PassProgress {
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// The file moving now (its key under the pairing), and whether it goes up.
    pub moving: Option<(String, bool)>,
}

impl PassProgress {
    /// Takes in an event of the pass; whether it should be told at once (the plan).
    fn hear(&mut self, event: &SyncEvent) -> bool {
        match event {
            SyncEvent::Planned {
                up_files,
                up_bytes,
                down_files,
                down_bytes,
            } => {
                self.files_total += up_files + down_files;
                self.bytes_total += up_bytes + down_bytes;
                true
            }
            SyncEvent::Started { key, up, .. } => {
                self.moving = Some((key.clone(), *up));
                false
            }
            SyncEvent::Finished { bytes, .. } => {
                self.files_done += 1;
                self.bytes_done += bytes;
                self.moving = None;
                false
            }
        }
    }
}

/// A synced drive as a job takes it: its pairing, its state folder and the drive.
pub(crate) struct SyncWork {
    pub setup: SyncSetup,
    pub dir: PathBuf,
    pub drive: Arc<dyn Drive>,
    /// An Azlin drive's encryption seam: whether it is encrypted.
    #[cfg(feature = "encryption")]
    pub auto: Option<Arc<azul_storage::AutoEncrypted>>,
    /// Its AZL1 objects kept on this computer (encrypted local copies).
    #[cfg(feature = "encryption")]
    pub objects: Option<Arc<azcloud_kit::sync::objects::ObjectCache>>,
    /// Files over this many bytes wait for a pass on a free network, either way (a metered
    /// network, a weak computer: [`sync_view::transfer_hold`]).
    pub transfer_limit: Option<u64>,
    /// Small files moved at once (the computer's health: [`crate::health::transfers`]).
    pub parallel: usize,
    /// The drive's members as its last look saw them: the user's own devices, whose files need
    /// no quarantine mark (files from any other device get one).
    pub own_devices: Vec<String>,
    /// The device name its conflict copies say instead of this computer's: an E2E device's
    /// (several "computers" sync in one process).
    pub device: Option<String>,
    /// How long a pass waits for a quiet folder instead of [`settle`]: an E2E device's.
    pub settle: Option<StdDuration>,
    /// Its passes tell their named points to the sync's fault seam, where a scenario crashes
    /// or pauses them: an E2E device's (never a user's drive).
    pub fault_points: bool,
    /// Its sync engine's clock is this many seconds off this computer's: an E2E device's.
    pub clock: f64,
    /// The drive's newest restore announcement (an Azlin drive's token server tells it): a
    /// pass that meets an older index takes it as that restore, not as a rollback to refuse.
    pub restore: Option<azcloud_kit::sync::RestoreNotice>,
    /// The drive of a space hears of a restore when it looks at its storage, also in the middle of a pass. So the pass asks.
    pub restores: Option<azcloud_kit::sync::session::RestoresOf>,
}

impl SyncWork {
    pub(crate) fn new(setup: SyncSetup, dir: PathBuf, drive: Arc<dyn Drive>) -> SyncWork {
        SyncWork {
            setup,
            dir,
            drive,
            #[cfg(feature = "encryption")]
            auto: None,
            #[cfg(feature = "encryption")]
            objects: None,
            transfer_limit: None,
            parallel: crate::health::transfers(100),
            own_devices: Vec::new(),
            device: None,
            settle: None,
            fault_points: false,
            clock: 0.0,
            restore: None,
            restores: None,
        }
    }

    fn drive_id(&self) -> String {
        self.setup.drive_id.clone()
    }

    /// The session (on the worker: an Azlin drive decides on its first call whether it is
    /// encrypted), with the work's transfer limit, its transfers at once and the settle time
    /// that lets a burst of changes (a checkout, an unzip) go as one batch; a file still being
    /// written after that (an export that never stops) waits for a later pass.
    pub(crate) fn session(&self) -> SyncSession {
        let session = self
            .drive_session()
            .with_own_devices(&self.own_devices)
            .with_transfer_limit(self.transfer_limit)
            .with_parallel(self.parallel)
            .with_settle(settle())
            // An E2E device's settle is the sync scenarios' (a file written within it waits,
            // listed as settling); the folder's quiet wait before a pass stays the app's.
            .with_file_settle(self.settle.unwrap_or_else(settle))
            .with_clock(self.clock)
            .with_restore(self.restore.clone());
        let session = match &self.restores {
            Some(restores) => session.with_restores(Arc::clone(restores)),
            None => session,
        };
        if !self.fault_points {
            return session;
        }
        // An E2E device's restore announcement comes from its stand-in server.
        let session = match crate::e2e::restore_of(&self.setup.drive_id) {
            Some(notice) => session.with_restore(Some(notice)),
            None => session,
        };
        let folder = self.setup.folder.clone();
        session.with_points(Arc::new(move |name: &str| {
            azcloud_kit::sync::faults::point(&folder, name);
        }))
    }

    /// The session of the drive's kind.
    fn drive_session(&self) -> SyncSession {
        let device = self.device.clone().unwrap_or_else(device_name);
        #[cfg(feature = "encryption")]
        {
            if let Some(auto) = &self.auto {
                let unopened = |why: azul_storage::DriveError| {
                    SyncSession::plain(
                        self.setup.clone(),
                        self.dir.clone(),
                        &device,
                        Arc::new(Unopened(why)),
                    )
                };
                let mut problem = None;
                if !auto.state().is_decided() {
                    let probe = azul_storage::ListRequest::folder("").with_max_keys(1);
                    // A drive that cannot be opened (its key is not on this device, no
                    // connection) is of no known kind: no session may guess one (a plain one
                    // reads an encrypted drive as one without an index), so the pass fails
                    // with the drive's own answer and changes nothing.
                    problem = self.drive.list(&probe).err();
                }
                let encrypted_copies = self.setup.local_copies
                    == azcloud_kit::sync::session::LocalCopies::Encrypted;
                match session_plan(auto.state(), encrypted_copies && self.objects.is_some()) {
                    SessionPlan::Unopened => {
                        // An Azlin drive is encrypted, always: one that is not (new, made before
                        // the encryption, a bucket that hides its key files) takes no file, so
                        // no plain session may start on it - its pass fails with the drive's
                        // own answer.
                        let why = auto
                            .unencrypted_refusal()
                            .or(problem)
                            .unwrap_or_else(|| azul_storage::DriveError::Denied {
                                message: String::from("the drive could not be opened"),
                            });
                        return unopened(why);
                    }
                    SessionPlan::EncryptedCopies => {
                        if let Some(objects) = &self.objects {
                            return SyncSession::encrypted_copies(
                                self.setup.clone(),
                                self.dir.clone(),
                                &device,
                                self.drive.clone(),
                                objects.clone(),
                            );
                        }
                    }
                    SessionPlan::Named => {}
                }
                return SyncSession::named(
                    self.setup.clone(),
                    self.dir.clone(),
                    &device,
                    self.drive.clone(),
                );
            }
        }
        SyncSession::plain(
            self.setup.clone(),
            self.dir.clone(),
            &device,
            Arc::new(DriveStore::new(self.drive.clone())),
        )
    }
}

/// A sync task on a worker thread.
pub(crate) enum SyncJob {
    /// One pass of a synced drive, until it ends or `cancel`.
    Pass {
        work: SyncWork,
        cancel: Arc<AtomicBool>,
    },
    /// A file opened (its key under the pairing): brought down first when it is in the cloud.
    Open { work: SyncWork, key: String },
    /// Files and folders always kept on this device (`on`), or no longer.
    Pin {
        work: SyncWork,
        keys: Vec<String>,
        on: bool,
    },
    /// "Free up space" for files and folders.
    FreeUp { work: SyncWork, keys: Vec<String> },
    /// A conflict answered.
    Resolve {
        work: SyncWork,
        key: String,
        choice: Resolution,
    },
    /// Files and folders deleted from the drive with the next pass (kept in the cloud only, or
    /// shown from a plain drive's sync index).
    Delete { work: SyncWork, keys: Vec<String> },
    /// A file on this device opened: used now (the size cap frees it last).
    Touch { work: SyncWork, key: String },
    /// A rename in a plain synced drive's own listing: in the synced folder (cloud-only files
    /// come down first); the next pass moves them on the drive.
    Rename {
        work: SyncWork,
        from: String,
        to: String,
    },
    /// Cloud-only files brought down (a copy, move or download of them waits for it).
    Fetch { work: SyncWork, keys: Vec<String> },
    /// The burst guard's question answered: "these changes are mine".
    AnswerBurst { work: SyncWork },
    /// The mass delete's question answered: delete them too, or keep them.
    /// `shown`: the identity of the question the dialog showed (`MassDelete::identity`), `None`
    /// when it showed none: the answer is for that question and no other (X-DELTA-AZDRIVE-SYNC-14).
    AnswerMassDelete {
        work: SyncWork,
        delete_too: bool,
        shown: Option<String>,
    },
    /// "Send again": files kept after the drive deleted them elsewhere go up next pass.
    SendKept { work: SyncWork, keys: Vec<String> },
    /// The read-back of both sides (azlin-cloud-kit's `sync::verify`): damaged copies healed from
    /// good ones; its report kept in the state folder.
    Verify { work: SyncWork },
    /// Files moved into the synced folder at `key`: copied now, each source removed once a pass
    /// committed its copy (azlin-cloud-kit's `sync::movein`).
    MoveIn {
        work: SyncWork,
        from: PathBuf,
        key: String,
    },
}

impl SyncJob {
    /// Whether a close would cut this task off half done: it changes files of the synced folder
    /// one after the other (a delete, a rename, a conflict's answer, "Free up space", files moved
    /// in), outside a pass the sync view counts. The match is exhaustive on purpose: a new task
    /// does not compile until someone decides whether a close waits for it
    /// (X-DELTA-AZDRIVE-FILES-30; `Job::cuts_data`).
    pub(crate) fn cuts_data(&self) -> bool {
        match self {
            SyncJob::Delete { .. }
            | SyncJob::Rename { .. }
            | SyncJob::MoveIn { .. }
            | SyncJob::Resolve { .. }
            | SyncJob::FreeUp { .. } => true,
            // A pass is counted by the sync view; the rest write a small state file or bring a
            // file down, and a cut leaves each file whole or absent.
            SyncJob::Pass { .. }
            | SyncJob::Open { .. }
            | SyncJob::Pin { .. }
            | SyncJob::Touch { .. }
            | SyncJob::Fetch { .. }
            | SyncJob::AnswerBurst { .. }
            | SyncJob::AnswerMassDelete { .. }
            | SyncJob::SendKept { .. }
            | SyncJob::Verify { .. } => false,
        }
    }
}

/// What a pass did, in counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PassDone {
    pub up: usize,
    pub down: usize,
    pub deleted: usize,
    pub conflicts: usize,
    pub cloud_only: usize,
    pub freed: usize,
    /// The burst guard's pause (azlin-cloud-kit's `guard`): uploads held back, downloads went on.
    pub paused: Option<azcloud_kit::sync::guard::Pause>,
    /// What the drive's index uses that this version does not know (D43).
    pub newer_format: Vec<String>,
    /// Files whose transfer waited for a free network (a metered one held them back).
    pub held: usize,
    /// Files the pass's scan read and hashed (the others kept their base's hash): what a scenario counts.
    #[cfg(any(test, feature = "test-hooks"))]
    pub hashed: usize,
}

impl PassDone {
    fn of(pass: &Pass) -> PassDone {
        let mut done = PassDone {
            down: pass.fetched.len(),
            freed: pass.freed.len(),
            conflicts: pass.states.conflicts().len(),
            cloud_only: pass
                .states
                .files
                .values()
                .filter(|r| r.cloud_only)
                .count(),
            ..PassDone::default()
        };
        if let Some(report) = &pass.report {
            done.up = report.files_up;
            done.down += report.files_down;
            done.deleted = report.deleted_here + report.deleted_there;
            done.paused.clone_from(&report.paused);
            done.newer_format.clone_from(&report.newer_format);
            #[cfg(any(test, feature = "test-hooks"))]
            {
                done.hashed = report.hashed;
            }
        }
        done.held = pass.held.len();
        done
    }
}

/// What a pin, a "Free up space" or an answer did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncChange {
    Pinned(bool),
    Freed,
    Resolved(Resolution),
    Deleted,
    Touched,
    Renamed,
    Fetched,
    /// A guard's question answered (the next pass does it).
    Answered,
    /// Kept files will go up again (the next pass sends them): how many.
    SentAgain(usize),
    /// The read-back ran.
    Verified,
    /// Files were moved in (their sources wait for the drive).
    MovedIn,
}

/// A sync job's answer, on the UI thread.
pub(crate) enum SyncOutcome {
    /// How far a pass got (its thread still runs).
    Progress {
        drive_id: String,
        progress: PassProgress,
    },
    /// A pass ended: what it did, or why it failed; the states either way.
    Passed {
        drive_id: String,
        result: Result<PassDone, String>,
        states: SyncStates,
    },
    /// A file opened: where it is on this computer, or why not; and where the user's own work that
    /// stood at the read-only copy's place was put aside (X-DELTA-AZDRIVE-SYNC-2).
    Opened {
        drive_id: String,
        key: String,
        result: Result<PathBuf, Text>,
        kept_edit: Option<PathBuf>,
        states: SyncStates,
    },
    /// A pin, a "Free up space", an answer: what to say (or why not), the states after.
    Changed {
        drive_id: String,
        done: SyncChange,
        result: Result<Text, Text>,
        states: SyncStates,
    },
}

/// What "Free up space" says.
fn freed_text(freed: &Freed) -> Text {
    let text = Text::from(Phrase::new("azdrive-sync-freed").arg("count", freed.freed.len()));
    match freed.kept.first() {
        Some((key, why)) => text.then(" ").then(
            Phrase::new("azdrive-sync-freed-kept")
                .arg("name", key::last_segment(key))
                .arg("why", why.as_str()),
        ),
        None => text,
    }
}

/// The session an Azlin drive in a state gets. There is no plain one among them: a pass on a
/// drive that is not (yet) known to be encrypted fails with the drive's own answer and changes
/// nothing (X-AR5b-3).
#[cfg(feature = "encryption")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionPlan {
    /// The drive is not open or takes no file: every call of the pass answers why.
    Unopened,
    /// Through the drive's names, its files' encrypted copies kept on this computer.
    EncryptedCopies,
    /// Through the drive's names.
    Named,
}

/// The session of an Azlin drive in `state`; `encrypted_copies`: whether the pairing keeps its
/// files' encrypted copies and this computer has the place for them.
#[cfg(feature = "encryption")]
pub(crate) fn session_plan(
    state: azul_storage::trust::EncState,
    encrypted_copies: bool,
) -> SessionPlan {
    use azul_storage::trust::SyncKind;
    match state.sync_kind() {
        SyncKind::Refused | SyncKind::NotYet => SessionPlan::Unopened,
        SyncKind::Named if encrypted_copies => SessionPlan::EncryptedCopies,
        SyncKind::Named => SessionPlan::Named,
    }
}

/// A drive that could not be opened: every call answers why it could not.
#[cfg(feature = "encryption")]
struct Unopened(azul_storage::DriveError);

#[cfg(feature = "encryption")]
impl Unopened {
    fn refused<T>(&self) -> azcloud_kit::CloudResult<T> {
        Err(azcloud_kit::CloudError::Drive(self.0.clone()))
    }
}

#[cfg(feature = "encryption")]
impl azcloud_kit::RemoteStore for Unopened {
    fn get_unless(
        &self,
        _key: &str,
        _etag: Option<&str>,
    ) -> azcloud_kit::CloudResult<azcloud_kit::store::Conditional> {
        self.refused()
    }

    fn fetch(&self, _key: &str, _size: u64) -> azcloud_kit::CloudResult<Option<Vec<u8>>> {
        self.refused()
    }

    fn put(&self, _key: &str, _data: &[u8]) -> azcloud_kit::CloudResult<String> {
        self.refused()
    }

    fn put_if(
        &self,
        _key: &str,
        _data: &[u8],
        _if_match: Option<&str>,
    ) -> azcloud_kit::CloudResult<Option<String>> {
        self.refused()
    }

    fn head(&self, _key: &str) -> azcloud_kit::CloudResult<Option<u64>> {
        self.refused()
    }

    fn delete(&self, _key: &str) -> azcloud_kit::CloudResult<()> {
        self.refused()
    }

    fn list(&self, _prefix: &str) -> azcloud_kit::CloudResult<Vec<azcloud_kit::store::RemoteObject>> {
        self.refused()
    }
}

/// Runs `job`; a pass tells its progress through `emit` while it runs.
pub(crate) fn run(job: SyncJob, emit: &mut dyn FnMut(Outcome)) -> Outcome {
    let outcome = match job {
        SyncJob::Pass { work, cancel } => {
            let session = work.session();
            let drive_id = work.drive_id();
            let mut progress = PassProgress::default();
            let mut last: Option<Instant> = None;
            // A pass that unwinds (a test harness crashed it at a fault point, or a bug) ends
            // as a failed pass, so the drive does not wait for it forever; the states are read
            // again from the state folder, as after a restart.
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                session.pass(&cancel, &mut |event| {
                    let now = progress.hear(&event);
                    let due =
                        last.is_none_or(|at| at.elapsed() >= StdDuration::from_millis(100));
                    if now || due {
                        last = Some(Instant::now());
                        emit(Outcome::Sync(SyncOutcome::Progress {
                            drive_id: drive_id.clone(),
                            progress: progress.clone(),
                        }));
                    }
                })
            }));
            let result = match caught {
                Ok(result) => result,
                Err(payload) => {
                    // A crash on one of the pass's worker threads arrives as its scope's panic:
                    // the seam still knows the point.
                    let recorded = azcloud_kit::sync::faults::take_crashed(&work.setup.folder);
                    let point =
                        azcloud_kit::sync::faults::crashed_at(payload.as_ref()).or(recorded);
                    let why = match point {
                        Some(point) => format!("{}{point}", crate::e2e::CRASHED),
                        None => format!(
                            "the pass panicked: {}",
                            payload
                                .downcast_ref::<&str>()
                                .map(|s| (*s).to_string())
                                .or_else(|| payload.downcast_ref::<String>().cloned())
                                .unwrap_or_default()
                        ),
                    };
                    return Outcome::Sync(SyncOutcome::Passed {
                        drive_id,
                        result: Err(why),
                        states: session.interrupted(),
                    });
                }
            };
            match result {
                Ok(pass) => SyncOutcome::Passed {
                    drive_id,
                    result: Ok(PassDone::of(&pass)),
                    states: pass.states,
                },
                Err(e) => SyncOutcome::Passed {
                    drive_id,
                    result: Err(e.to_string()),
                    states: session.states(),
                },
            }
        }
        SyncJob::Open { work, key } => {
            let session = work.session();
            let (result, kept_edit) = match session.open_keeping_edits(&key) {
                Ok(opened) => (Ok(opened.path), opened.kept_edit),
                Err(e) => (Err(cloud_error_text(&e)), None),
            };
            SyncOutcome::Opened {
                drive_id: work.drive_id(),
                key,
                result,
                kept_edit,
                states: session.states(),
            }
        }
        SyncJob::Pin { work, keys, on } => {
            let session = work.session();
            let result = session
                .pin(&keys, on)
                .map(|_| {
                    let said = if on {
                        "azdrive-sync-pinned"
                    } else {
                        "azdrive-sync-unpinned"
                    };
                    Text::from(Phrase::new(said).arg("count", keys.len()))
                })
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Pinned(on),
                result,
                states: session.states(),
            }
        }
        SyncJob::FreeUp { work, keys } => {
            let session = work.session();
            let result = session
                .free_up(&keys)
                .map(|freed| freed_text(&freed))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Freed,
                result,
                states: session.states(),
            }
        }
        SyncJob::Delete { work, keys } => {
            let session = work.session();
            let result = session
                .delete(&keys)
                .map(|deleted| {
                    Text::from(Phrase::new("azdrive-sync-deleted").arg("count", deleted.len()))
                })
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Deleted,
                result,
                states: session.states(),
            }
        }
        SyncJob::Touch { work, key } => {
            let session = work.session();
            let result = session
                .touch(&key)
                .map(|()| Text::plain(key))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Touched,
                result,
                states: session.states(),
            }
        }
        SyncJob::Rename { work, from, to } => {
            let session = work.session();
            let result = session
                .rename(&from, &to)
                .map(|()| Text::plain(to.clone()))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Renamed,
                result,
                states: session.states(),
            }
        }
        SyncJob::Fetch { work, keys } => {
            let session = work.session();
            let result = keys
                .iter()
                .try_for_each(|key| session.open(key).map(|_| ()))
                .map(|()| Text::from(Phrase::new("azdrive-sync-fetched").arg("count", keys.len())))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Fetched,
                result,
                states: session.states(),
            }
        }
        SyncJob::AnswerBurst { work } => {
            let session = work.session();
            let result = session
                .answer_burst()
                .map(|()| Text::plain("burst mine"))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Answered,
                result,
                states: session.states(),
            }
        }
        SyncJob::AnswerMassDelete {
            work,
            delete_too,
            shown,
        } => {
            let session = work.session();
            let answered = match &shown {
                Some(shown) => session.answer_mass_delete_shown(delete_too, shown),
                None => session.answer_mass_delete(delete_too),
            };
            let result = answered
                .map(|()| {
                    Text::plain(if delete_too {
                        "mass-delete delete"
                    } else {
                        "mass-delete keep"
                    })
                })
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Answered,
                result,
                states: session.states(),
            }
        }
        SyncJob::SendKept { work, keys } => {
            let session = work.session();
            let result = session
                .send_kept(&keys)
                .map(|()| Text::from(Phrase::new("azdrive-sync-sent-again").arg("count", keys.len())))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::SentAgain(keys.len()),
                result,
                states: session.states(),
            }
        }
        SyncJob::Verify { work } => {
            let session = work.session();
            let result = session
                .verify()
                .map(|report| {
                    Text::plain(format!(
                        "checked={} mismatches={} healed={} unread={} changed={} rotted={} \
                         restored={}",
                        report.checked,
                        report.mismatches.len(),
                        report.healed.len(),
                        report.unread.len(),
                        report.changed.len(),
                        report.rotted.len(),
                        report.restored.len()
                    ))
                })
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Verified,
                result,
                states: session.states(),
            }
        }
        SyncJob::MoveIn { work, from, key } => {
            let session = work.session();
            let result = session
                .move_in(&from, &key)
                .map(|copied| Text::plain(format!("{} {key}", copied.len())))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::MovedIn,
                result,
                states: session.states(),
            }
        }
        SyncJob::Resolve { work, key, choice } => {
            let session = work.session();
            let result = session
                .resolve(&key, choice)
                .map(|()| Text::plain(key.clone()))
                .map_err(|e| cloud_error_text(&e));
            SyncOutcome::Changed {
                drive_id: work.drive_id(),
                done: SyncChange::Resolved(choice),
                result,
                states: session.states(),
            }
        }
    };
    Outcome::Sync(outcome)
}

// ==== The UI thread's side ====

/// How long a pass waits for its folder to be quiet first: `$AZDRIVE_SYNC_SETTLE_MS`
/// (scripts, a test build), else two seconds - long enough for a checkout or an unzip to finish
/// its burst, short enough that a saved file still goes up at once.
pub(crate) fn settle() -> StdDuration {
    let millis = test_switch("AZDRIVE_SYNC_SETTLE_MS")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(2_000);
    StdDuration::from_millis(millis)
}

/// A timing switch of the scripts: read in a test build (`test-hooks`) only - a shipped AzDrive
/// polls and settles at its own pace whatever its environment says (X-AR5b-24).
fn test_switch(name: &str) -> Option<String> {
    switch_in(cfg!(feature = "test-hooks"), std::env::var(name).ok())
}

/// `value` of a script's switch where `test_build` reads switches, else nothing.
#[must_use]
pub(crate) fn switch_in(test_build: bool, value: Option<String>) -> Option<String> {
    value.filter(|_| test_build)
}

/// Whether the poll asks a drive again: not when its last pass needs the user to sign in to it
/// again (this device was removed, its session is gone) - every try would be refused. The status
/// line says so; Resume, "Sync now" or the app's next start try once more.
#[must_use]
pub(crate) fn polled(states: &SyncStates) -> bool {
    states
        .last_problem
        .as_ref()
        .is_none_or(|p| p.user_error().class() != azcloud_kit::user_errors::Class::ReAuth)
}

/// How often the timer polls every synced drive: `$AZDRIVE_SYNC_POLL` seconds (scripts, a test
/// build), else 30.
pub(crate) fn poll_secs() -> u64 {
    test_switch("AZDRIVE_SYNC_POLL")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or(30)
}

/// The store takes the pairings as the settings have them now, which drives name their files
/// and the drives on this computer.
pub(crate) fn publish(s: &DriveState) {
    let roots: Vec<(String, PathBuf)> = (0..s.slots.len())
        .filter_map(|i| Some((s.slots[i].entry.id.clone(), s.local_root(i)?)))
        .collect();
    s.sync_view.store.set_pairs(
        &s.settings.synced,
        &|drive_id: &str| sync_view::names_its_files(s, drive_id),
        roots,
    );
}

/// The folder the pairings' states are kept in: `<cache>/sync`.
pub(crate) fn state_root(s: &DriveState) -> Option<PathBuf> {
    s.cache_dir.as_ref().map(|dir| dir.join("sync"))
}

/// At the window's start: every synced drive's states as they were kept, the poll timer, a
/// first pass of each drive that is not paused.
pub(crate) fn start(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    // The search asks the store (its SyncLookup) from now on: no Status column while nothing
    // syncs.
    s.sync = Arc::new(s.sync_view.store.clone());
    note_network(s, NetworkState::query());
    let Some(root) = state_root(s) else {
        return;
    };
    publish(s);
    for setup in s.settings.synced.clone() {
        let states = SyncStates::as_left(&setup.state_dir(&root));
        s.sync_view.store.set_states(&setup.drive_id, states);
        s.sync_view.drives.entry(setup.drive_id.clone()).or_default();
        sync_view::say_status(s, &setup.drive_id);
    }
    if s.settings.synced.is_empty() {
        return;
    }
    start_timer(info, app, s);
    for setup in s.settings.synced.clone() {
        if !setup.paused {
            request_pass(info, app, s, &setup.drive_id);
        }
    }
}

fn start_timer(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if !s.sync_view.watch_timer {
        s.sync_view.watch_timer = true;
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(app.clone(), on_watch_timer, get_time)
                .with_interval(Duration::System(SystemTimeDiff::from_millis(WATCH_MS))),
        );
    }
    if s.sync_view.timer {
        return;
    }
    s.sync_view.timer = true;
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_sync_timer, get_time).with_interval(Duration::System(
            SystemTimeDiff::from_millis(poll_secs() * 1000),
        )),
    );
}

/// How often the watch timer looks at what the folders' watchers heard.
const WATCH_MS: u64 = 1000;

extern "C" fn on_watch_timer(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut callback_info = info.callback_info;
    let app = data.clone();
    let Some(mut s) = data.downcast_mut::<DriveState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    // The drives heard at once read their keys (if they must) in one quiet round.
    s.unlocks.gathering = true;
    for drive_id in heard_changes(&mut s) {
        println!("AZDRIVE_SYNC_HEARD {drive_id}");
        request_pass(&mut callback_info, &app, &mut s, &drive_id);
    }
    s.unlocks.gathering = false;
    crate::unlock::flush(&mut callback_info, &app, &mut s);
    TimerCallbackReturn::continue_unchanged()
}

/// The synced drives whose folder changed since the last look: a watcher per folder of a drive
/// that is not paused (started on the first look, a folder that cannot be watched is left to
/// the poll), the watchers of the others stopped.
fn heard_changes(s: &mut DriveState) -> Vec<String> {
    let wanted: Vec<(String, PathBuf)> = s
        .settings
        .synced
        .iter()
        .filter(|p| !p.paused && crate::e2e::watches(&p.drive_id))
        .map(|p| (p.drive_id.clone(), p.folder.clone()))
        .collect();
    s.sync_view
        .watchers
        .retain(|id, _| wanted.iter().any(|(wanted, _)| wanted == id));
    let mut heard = Vec::new();
    for (drive_id, folder) in wanted {
        if !s.sync_view.watchers.contains_key(&drive_id) {
            match azcloud_kit::sync::watcher::Watcher::start(&folder) {
                Ok(watcher) => {
                    s.sync_view.watchers.insert(drive_id.clone(), watcher);
                }
                Err(_) => continue,
            }
        }
        let woke = s
            .sync_view
            .watchers
            .get(&drive_id)
            .and_then(|w| w.wait(StdDuration::ZERO, StdDuration::ZERO));
        if woke.is_some() {
            heard.push(drive_id);
        }
    }
    heard
}

extern "C" fn on_sync_timer(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut callback_info = info.callback_info;
    let app = data.clone();
    let Some(mut s) = data.downcast_mut::<DriveState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let changed = conditions_changed(&mut s, NetworkState::query(), crate::health::read());
    let due: Vec<String> = s
        .settings
        .synced
        .iter()
        .filter(|p| !p.paused && polled(&s.sync_view.store.states(&p.drive_id)))
        .map(|p| p.drive_id.clone())
        .collect();
    // The poll's drives read their keys (if they must) in one quiet round.
    s.unlocks.gathering = true;
    for drive_id in due {
        request_pass(&mut callback_info, &app, &mut s, &drive_id);
    }
    s.unlocks.gathering = false;
    crate::unlock::flush(&mut callback_info, &app, &mut s);
    if changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// Keeps `network` as the network now; a change prints `AZDRIVE_NETWORK <kind> connected=..
/// metered=.. constrained=.. hotspot=..`. Whether it changed.
fn note_network(s: &mut DriveState, network: NetworkState) -> bool {
    if s.sync_view.network == Some(network) {
        return false;
    }
    s.sync_view.network = Some(network);
    // An account that opens later knows it too.
    #[cfg(feature = "encryption")]
    s.keyrings.accounts().note_network(network.connected);
    println!(
        "AZDRIVE_NETWORK {:?} connected={} metered={} constrained={} hotspot={}",
        network.kind, network.connected, network.metered, network.constrained, network.hotspot
    );
    true
}

/// The poll's reading of the network and of the computer (its client health's parts): on a
/// change every synced drive says its status again, and a pass that runs without the limit the
/// new network or computer sets stops before its next file (and runs again with it). Whether
/// either changed.
fn conditions_changed(s: &mut DriveState, network: NetworkState, device: Device) -> bool {
    let (network_before, device_before) = (s.sync_view.network, s.sync_view.device);
    let network_changed = note_network(s, network);
    let device_changed = crate::health::note(s, device);
    if !network_changed && !device_changed {
        return false;
    }
    for setup in s.settings.synced.clone() {
        let held = sync_view::transfer_hold(Some(&network), Some(&device), &setup);
        let was =
            sync_view::transfer_hold(network_before.as_ref(), device_before.as_ref(), &setup);
        if held.is_some() && held != was {
            if let Some(sync) = s.sync_view.drives.get_mut(&setup.drive_id) {
                if let Some(running) = &sync.running {
                    running.cancel.store(true, Ordering::SeqCst);
                    sync.again = true;
                }
            }
        }
        sync_view::say_status(s, &setup.drive_id);
    }
    true
}

/// The computer woke from sleep, or its network changed: every synced drive that is not
/// paused (and whose sign-in is not refused) gets a full pass now instead of at the next poll.
/// How many were asked.
pub(crate) fn woke(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) -> usize {
    let due: Vec<String> = s
        .settings
        .synced
        .iter()
        .filter(|p| !p.paused && polled(&s.sync_view.store.states(&p.drive_id)))
        .map(|p| p.drive_id.clone())
        .collect();
    println!("AZDRIVE_SYNC_WOKE {}", due.len());
    for drive_id in &due {
        request_pass(info, app, s, drive_id);
    }
    due.len()
}

/// Synced drive `drive_id` as a job takes it; `None` (with a message, or the keyring asked
/// for its keys - the next poll syncs) when it cannot be opened now.
fn work_of(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) -> Option<SyncWork> {
    let setup = sync_view::setup_of(s, drive_id)?.clone();
    let Some(root) = state_root(s) else {
        s.warn(Text::key("azdrive-sync-why-no-cache"));
        return None;
    };
    let index = s.slot_index(drive_id)?;
    if s.slots[index].locked() {
        crate::unlock(info, app, s, index);
        return None;
    }
    let drive = crate::open_slot(s, index)?;
    let mut work = SyncWork::new(setup.clone(), setup.state_dir(&root), drive);
    // An Azlin drive's restore announcement, as its last refresh answered it.
    work.restore = s.slots[index]
        .azlin
        .as_ref()
        .and_then(|azlin| azlin.restore_notice());
    #[cfg(feature = "encryption")]
    if let Some(space) = s.slots[index].space.clone() {
        work.restores = Some(Arc::new(move || space.restore_notice()));
    }
    if let Some(devices) = s.devices.get(drive_id) {
        work.own_devices.clone_from(&devices.members);
    }
    work.device = crate::e2e::device_name_of(drive_id);
    work.settle = crate::e2e::settle_of(drive_id);
    work.fault_points = work.device.is_some();
    work.clock = crate::e2e::clock_of(drive_id).unwrap_or(0.0);
    // An E2E device's fellow devices on its remote are the same user's.
    if let Some(devices) = crate::e2e::own_devices_of(drive_id) {
        work.own_devices = devices;
    }
    #[cfg(feature = "encryption")]
    {
        work.auto = s.slots[index].auto.clone();
        work.objects = s.slots[index].objects.clone();
    }
    Some(work)
}

/// A pass of synced drive `drive_id` now - or, while one runs, right after it.
pub(crate) fn request_pass(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    // A drive that takes none of what a pass sends (a ban, a pending lockdown, a lock, an
    // encrypted drive being moved): its sync rests, the status line says why. A move ends by
    // itself: the drive's state is asked again (at most every ten minutes), and the poll after
    // the look that says it is over runs the pass.
    // A pairing made before a source that cannot commit a sync was refused (AZ-CN4) takes no pass:
    // it would send the folder up as plain files and fail at the commit, pass after pass.
    if sync_view::pair_refusal_of(s, drive_id).is_some() {
        sync_view::say_status(s, drive_id);
        return;
    }
    if !crate::access::takes_passes(s, drive_id) {
        if crate::access::waits_for_move(s, drive_id) {
            ask_drive_status(info, app, s, drive_id);
        }
        sync_view::say_status(s, drive_id);
        return;
    }
    // A pairing from before the rule of `pair_with`, or a folder that has become a link to the home folder since.
    let home = user_home();
    if let Some(Err(why)) = sync_view::setup_of(s, drive_id).map(|setup| not_a_start_place(&setup.folder, home.as_deref())) {
        s.warn(why);
        sync_view::say_status(s, drive_id);
        return;
    }
    if let Some(sync) = s.sync_view.drives.get_mut(drive_id) {
        if sync.running.is_some() {
            sync.again = true;
            return;
        }
    }
    // A pass never asks for the drive's keys. Before the person's first action that needs a
    // credential nothing is read: the drive waits for Unlock. After it the keys are read quietly
    // (a poll's drives in one round), and the pass follows once they are in; keys only a prompt
    // hands over wait for the user's Unlock (`unlock.rs`).
    if s.slot_index(drive_id).is_some_and(|index| s.slots[index].locked()) {
        crate::unlock::read_quietly(info, app, s, &[drive_id.to_string()]);
        sync_view::say_status(s, drive_id);
        return;
    }
    let Some(mut work) = work_of(info, app, s, drive_id) else {
        return;
    };
    // A metered or low-data network holds the big files back ("Paused (metered network)"), and
    // so does a weak computer; a weak computer moves fewer files at once.
    work.transfer_limit = sync_view::transfer_hold(
        s.sync_view.network.as_ref(),
        s.sync_view.device.as_ref(),
        &work.setup,
    );
    work.parallel = crate::health::health_of(s).map_or(work.parallel, crate::health::transfers);
    let cancel = Arc::new(AtomicBool::new(false));
    s.sync_view.drives.entry(drive_id.to_string()).or_default().running = Some(Running {
        cancel: cancel.clone(),
        progress: PassProgress::default(),
    });
    println!("AZDRIVE_SYNC_STARTED {drive_id}");
    sync_view::say_status(s, drive_id);
    spawn(info, app, s, Job::Sync(SyncJob::Pass { work, cancel }));
}

/// Pairs drive `drive_id`'s folder `prefix` with `folder` on this computer, which must lie in
/// a drive this window shows (Home, a folder added as a drive); the first pass starts and the
/// folder opens. `Err` says what is wrong.
pub(crate) fn pair(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    folder: &str,
    prefix: &str,
) -> Result<(), Text> {
    pair_with(info, app, s, drive_id, folder, prefix, |_| {})
}

/// The folder a pairing is asked for, typed: a whole path, with no `..` in it. The checks
/// that follow it ("lies in a drive this window shows", "not inside another pairing") compare paths
/// by their names, so `~/AzDrive/../../etc` was "inside Home" and `create_dir_all` made it where
/// the `..` led (X-DELTA-AZDRIVE-FILES-32). It is none that the system starts programs from; `home` is the person's home folder.
pub(crate) fn pair_folder(folder: &str, home: Option<&Path>) -> Result<PathBuf, Text> {
    if folder.is_empty() {
        return Err(Text::key("azdrive-sync-pair-type-folder"));
    }
    let folder = PathBuf::from(folder);
    if !folder.is_absolute()
        || folder.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return Err(Text::key("azdrive-sync-pair-whole-path"));
    }
    not_a_start_place(&folder, home)?;
    Ok(folder)
}

/// The home folder of the person: what lies in it is read at each login.
fn user_home() -> Option<PathBuf> {
    crate::path_of(FilePath::get_home_dir().into_option())
}

/// Refuses a folder whose files the system starts by itself: the home folder, `~/.config`, `~/Library`. Another member's `.zshrc` came
/// down into a synced home folder and ran with the next terminal, and the person's keys went up to all members (S0031).
fn not_a_start_place(folder: &Path, home: Option<&Path>) -> Result<(), Text> {
    start_places::check(folder, home).map_err(|why| start_place_text(folder, &why))
}

/// What the person reads when their folder is refused.
fn start_place_text(folder: &Path, why: &StartPlace) -> Text {
    match why {
        StartPlace::Home => Text::key("azdrive-sync-pair-home"),
        StartPlace::Reads(place) => Phrase::new("azdrive-sync-pair-starts").arg("place", place.clone()).into(),
        StartPlace::Unknown(e) => Text::plain(format!("{}: {e}", folder.display())),
    }
}

/// [`pair`] with the pairing's settings changed by `edit` before its first pass (a backup
/// pairing, on-demand files, what this device leaves out).
pub(crate) fn pair_with(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    folder: &str,
    prefix: &str,
    edit: impl FnOnce(&mut SyncSetup),
) -> Result<(), Text> {
    // The one funnel of every pairing (the menu, the ribbon, the backup wizard, an E2E command):
    // a source that cannot commit a sync is refused here before a single file goes up (AZ-CN4).
    if let Some(why) = s
        .slot_index(drive_id)
        .and_then(|index| sync_view::pair_refusal(&s.slots[index].entry))
    {
        return Err(Text::key(why));
    }
    let folder = pair_folder(folder, user_home().as_deref())?;
    let prefix = azcloud_kit::sync::remote::normalize_prefix(prefix)
        .map_err(|e| Text::plain(e.to_string()))?;
    if sync_view::setup_of(s, drive_id).is_some() {
        return Err(Text::key("azdrive-sync-pair-synced"));
    }
    if let Some(other) = s
        .settings
        .synced
        .iter()
        .find(|p| folder.starts_with(&p.folder) || p.folder.starts_with(&folder))
    {
        return Err(Phrase::new("azdrive-sync-pair-taken")
            .arg("folder", other.folder.display().to_string())
            .into());
    }
    let Some(place) = local_place(s, &folder) else {
        return Err(Text::key("azdrive-sync-pair-not-shown"));
    };
    if s.cache_dir.is_none() {
        return Err(Text::key("azdrive-sync-why-no-cache"));
    }
    std::fs::create_dir_all(&folder)
        .map_err(|e| Text::plain(format!("{}: {e}", folder.display())))?;
    let mut setup = SyncSetup::new(drive_id, &prefix, &folder);
    edit(&mut setup);
    // A pairing made now is a new one: the base an earlier pairing of this folder left (Stop keeps
    // the state folder) would turn what was deleted while it was off into deletes on the drive, and
    // the generation it remembers would refuse a drive that was replaced, for ever (AZ-S15).
    if let Some(root) = state_root(s) {
        azcloud_kit::sync::session::forget_base(&setup.state_dir(&root))
            .map_err(|e| Text::plain(e.to_string()))?;
    }
    s.settings.synced.push(setup);
    publish(s);
    crate::save_settings(info, app, s);
    s.sync_view.drives.entry(drive_id.to_string()).or_default();
    println!("AZDRIVE_SYNC_PAIRED {drive_id} {}", folder.display());
    start_timer(info, app, s);
    request_pass(info, app, s, drive_id);
    go(info, app, s, place, true);
    Ok(())
}

/// The place of `folder` in a drive on this computer.
fn local_place(s: &DriveState, folder: &Path) -> Option<Place> {
    let drives: Vec<(String, PathBuf)> = (0..s.slots.len())
        .filter_map(|i| Some((s.slots[i].entry.id.clone(), s.local_root(i)?)))
        .collect();
    browse::place_of_path(folder, &drives)
}

/// "Stop syncing": the pairing is forgotten (a pass running stops); the files stay on both
/// sides, the states in the cache folder.
pub(crate) fn stop(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    if let Some(sync) = s.sync_view.drives.remove(drive_id) {
        if let Some(running) = sync.running {
            running.cancel.store(true, Ordering::SeqCst);
        }
    }
    s.settings.synced.retain(|p| p.drive_id != drive_id);
    publish(s);
    crate::save_settings(info, app, s);
    println!("AZDRIVE_SYNC_STOPPED {drive_id}");
    s.info(Text::key("azdrive-sync-stopped"));
}

/// Answers the conflict of `key` (D52), on a worker thread; a pass follows.
pub(crate) fn resolve(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    key: &str,
    choice: Resolution,
) {
    if let Some(work) = work_of(info, app, s, drive_id) {
        spawn(
            info,
            app,
            s,
            Job::Sync(SyncJob::Resolve {
                work,
                key: key.to_string(),
                choice,
            }),
        );
    }
}

/// Opens `entry` of drive `drive` through its pairing when the sync must bring it first: a
/// cloud-only file, an encrypted copy, or - in an encrypted drive's own listing - a file whose
/// copy is in the synced folder. Whether it did (else the window opens it as usual).
pub(crate) fn open_if_synced(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive: &str,
    entry: &browse::Entry,
) -> bool {
    if entry.is_folder {
        return false;
    }
    let Some((drive_id, rel)) = sync_view::pair_at(s, drive, &entry.key) else {
        return false;
    };
    let Some(state) = s.sync_view.store.states(&drive_id).state_of(&rel) else {
        return false;
    };
    // A file changed here and on the drive asks which version to keep.
    if state == azcloud_kit::sync::session::FileState::Conflict {
        sync_view::ask_conflict(s, &drive_id, &rel);
        return true;
    }
    let local_view = s.is_local_drive(drive);
    let through_sync = match state {
        azcloud_kit::sync::session::FileState::CloudOnly
        | azcloud_kit::sync::session::FileState::OnDeviceEncrypted => true,
        // The drive's own listing: the synced copy opens (it may hold changes not up yet).
        _ => !local_view,
    };
    if !through_sync {
        // On this device already: it opens as it is, and is used now (the size cap frees the
        // least recently used first) - quietly: a drive whose keys are still in the keyring is
        // not unlocked for it.
        let locked = s
            .slot_index(&drive_id)
            .is_none_or(|index| s.slots[index].locked());
        if !locked {
            if let Some(work) = work_of(info, app, s, &drive_id) {
                spawn(info, app, s, Job::Sync(SyncJob::Touch { work, key: rel }));
            }
        }
        return false;
    }
    let Some(work) = work_of(info, app, s, &drive_id) else {
        return true;
    };
    s.info(Phrase::new("azdrive-opening").arg("name", entry.name.as_str()));
    spawn(info, app, s, Job::Sync(SyncJob::Open { work, key: rel }));
    true
}

/// What a pass's guards said, against the states `before` it: a new burst pause or mass delete
/// is printed (`AZDRIVE_SYNC_BURST <drive> burst|encryption <changes>`, `AZDRIVE_SYNC_MASS_DELETE
/// <drive> here|there <count>`) and asked once (the next question); a newer drive format is the
/// drive's problem "Update the app..." (azlin-cloud-kit's table: the status line, one notification).
fn guards_seen(
    info: &mut CallbackInfo,
    s: &mut DriveState,
    drive_id: &str,
    before: &SyncStates,
) {
    let after = s.sync_view.store.states(drive_id);
    if let Some(pause) = after.burst.as_ref().filter(|_| before.burst.is_none()) {
        let reason = match pause.reason {
            azcloud_kit::sync::guard::PauseReason::Burst => "burst",
            azcloud_kit::sync::guard::PauseReason::Encryption => "encryption",
        };
        println!("AZDRIVE_SYNC_BURST {drive_id} {reason} {}", pause.changes);
        s.sync_view.asked.remove(&format!("{drive_id}\nburst"));
    }
    if let Some(asked) = after
        .mass_delete
        .as_ref()
        .filter(|_| before.mass_delete.is_none())
    {
        println!(
            "AZDRIVE_SYNC_MASS_DELETE {drive_id} {} {}",
            if asked.here { "here" } else { "there" },
            asked.count
        );
        s.sync_view.asked.remove(&format!("{drive_id}\nmass"));
    }
    if !after.newer_format.is_empty() && after.newer_format != before.newer_format {
        let problem = azcloud_kit::UserError {
            code: azcloud_kit::user_errors::Code::NewerFormat,
            retry_after: None,
            request_id: None,
            detail: after.newer_format.join(", "),
        };
        crate::problems::drive_problem_for(info, s, drive_id, problem);
    }
}

/// "Free up space" for `keys` (files, folders ending in `/`) of synced drive `drive_id`, on a
/// worker thread, as the ribbon's command does for the selection. Whether the job started (the
/// drive could be opened).
pub(crate) fn free_up(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    keys: Vec<String>,
) -> bool {
    let Some(work) = work_of(info, app, s, drive_id) else {
        return false;
    };
    spawn(info, app, s, Job::Sync(SyncJob::FreeUp { work, keys }));
    true
}

/// `from` (outside the synced folder) moved into synced drive `drive_id` at `key`, on a worker
/// thread. Whether the job started.
pub(crate) fn move_in(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    from: PathBuf,
    key: String,
) -> bool {
    let Some(work) = work_of(info, app, s, drive_id) else {
        return false;
    };
    spawn(info, app, s, Job::Sync(SyncJob::MoveIn { work, from, key }));
    true
}

/// The read-back of synced drive `drive_id`, on a worker thread. Whether the job started.
pub(crate) fn verify(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) -> bool {
    let Some(work) = work_of(info, app, s, drive_id) else {
        return false;
    };
    spawn(info, app, s, Job::Sync(SyncJob::Verify { work }));
    true
}

/// Cloud-only `keys` of synced drive `drive_id` brought down, on a worker thread (as a copy of
/// them waits for). Whether the job started.
pub(crate) fn fetch(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    keys: Vec<String>,
) -> bool {
    let Some(work) = work_of(info, app, s, drive_id) else {
        return false;
    };
    spawn(info, app, s, Job::Sync(SyncJob::Fetch { work, keys }));
    true
}

/// The answer to the burst guard's question: "these changes are mine" (the next pass sends
/// them), on a worker thread.
pub(crate) fn answer_burst(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    if let Some(work) = work_of(info, app, s, drive_id) {
        spawn(info, app, s, Job::Sync(SyncJob::AnswerBurst { work }));
    }
}

/// "Send again" for `drive_id`: every file its problem list keeps after the drive deleted
/// it elsewhere goes up with the next pass, on a worker thread. Whether there was any.
pub(crate) fn send_kept(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) -> bool {
    let keys = match sync_view::setup_of(s, drive_id).map(|setup| sync_view::kept_keys(s, setup)) {
        Some(Ok(keys)) => keys,
        // The base cannot be read: the click says why (it used to do nothing and say nothing).
        Some(Err(why)) => {
            s.warn(Phrase::new("azdrive-sync-kept-unreadable").arg("why", why.to_string()));
            return false;
        }
        None => Vec::new(),
    };
    if keys.is_empty() {
        return false;
    }
    match work_of(info, app, s, drive_id) {
        Some(work) => {
            spawn(info, app, s, Job::Sync(SyncJob::SendKept { work, keys }));
            true
        }
        None => false,
    }
}

/// The answer to the mass delete's question: delete them too, or keep them.
pub(crate) fn answer_mass_delete(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    delete_too: bool,
) {
    // The question the dialog showed, as the store held it at the click: the answer is for it, not
    // for whatever a pass has asked by the time the worker runs.
    let shown = s
        .sync_view
        .store
        .states(drive_id)
        .mass_delete
        .as_ref()
        .map(azcloud_kit::sync::MassDelete::identity);
    if let Some(work) = work_of(info, app, s, drive_id) {
        spawn(
            info,
            app,
            s,
            Job::Sync(SyncJob::AnswerMassDelete {
                work,
                delete_too,
                shown,
            }),
        );
    }
}

/// A rename of `key` (a file, or a folder ending in `/`) to `to` in a plain synced drive's own
/// listing of `drive`: through the sync - whether it did (else the drive renames it).
pub(crate) fn rename_if_synced(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive: &str,
    key: &str,
    to: &str,
) -> bool {
    if !sync_view::from_index(s, drive, key) {
        return false;
    }
    let (Some((drive_id, from)), Some((_, to))) =
        (sync_view::pair_at(s, drive, key), sync_view::pair_at(s, drive, to))
    else {
        return false;
    };
    if let Some(work) = work_of(info, app, s, &drive_id) {
        spawn(info, app, s, Job::Sync(SyncJob::Rename { work, from, to }));
    }
    true
}

/// A copy, move or download (an upload too) as it is queued.
pub(crate) struct Transfer {
    pub kind: crate::fileops::TransferKind,
    pub source: (String, Arc<dyn Drive>),
    pub items: Vec<crate::fileops::SourceItem>,
    pub target: (String, Arc<dyn Drive>),
    pub target_prefix: String,
    pub target_name: String,
    pub auto: Option<crate::fileops::ConflictChoice>,
    /// The user action it is part of: its notice says what the transfer does.
    pub action: u64,
}

/// The synced folder of synced drive `drive_id`.
fn synced_folder(s: &DriveState, drive_id: &str) -> Option<PathBuf> {
    sync_view::setup_of(s, drive_id).map(|p| p.folder.clone())
}

/// A transfer whose source or target is a plain synced drive's own listing (its sync index's
/// files, which the bucket does not hold under their names) reads from - and writes to - the
/// synced folder on this computer; the next pass takes the change to the drive. Cloud-only
/// files of its source come down first: the transfer waits for them (`None`; it is queued again
/// when they are here).
pub(crate) fn route_transfer(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    mut t: Transfer,
) -> Option<Transfer> {
    let source_synced = t
        .items
        .first()
        .is_some_and(|item| sync_view::from_index(s, &t.source.0, &item.key));
    if source_synced {
        let found: Vec<(String, String)> = t
            .items
            .iter()
            .map_while(|item| sync_view::pair_at(s, &t.source.0, &item.key))
            .collect();
        let pair = found.first().map(|(d, _)| d.clone());
        let one = found.len() == t.items.len() && found.windows(2).all(|w| w[0].0 == w[1].0);
        if let (Some(drive_id), true) = (pair, one) {
            let states = s.sync_view.store.states(&drive_id);
            let cloud: Vec<String> = found
                .iter()
                .flat_map(|(_, rel)| {
                    states
                        .files
                        .iter()
                        .filter(|(key, record)| {
                            record.cloud_only
                                && (*key == rel || (rel.ends_with('/') && key.starts_with(rel.as_str())))
                        })
                        .map(|(key, _)| key.clone())
                        .collect::<Vec<_>>()
                })
                .collect();
            if !cloud.is_empty() {
                let work = work_of(info, app, s, &drive_id)?;
                // The action's notice says why it waits.
                s.toasts.report(
                    t.action,
                    crate::Message {
                        kind: crate::MessageKind::Info,
                        text: Phrase::new("azdrive-sync-downloading-first")
                            .arg("count", cloud.len())
                            .into(),
                    },
                );
                s.sync_view.waiting_transfer = Some(t);
                spawn(info, app, s, Job::Sync(SyncJob::Fetch { work, keys: cloud }));
                return None;
            }
            let Some(folder) = synced_folder(s, &drive_id) else {
                return Some(t);
            };
            t.items = t
                .items
                .iter()
                .zip(found)
                .map(|(item, (_, rel))| crate::fileops::SourceItem {
                    key: rel,
                    ..item.clone()
                })
                .collect();
            t.source = (
                format!("sync:{drive_id}"),
                Arc::new(azul_storage::LocalDrive::without_manifest(folder).links_inside()),
            );
        }
    }
    if sync_view::from_index(s, &t.target.0, &t.target_prefix) {
        if let Some((drive_id, rel)) = sync_view::pair_at(s, &t.target.0, &t.target_prefix) {
            if let Some(folder) = synced_folder(s, &drive_id) {
                t.target = (
                    format!("sync:{drive_id}"),
                    Arc::new(azul_storage::LocalDrive::without_manifest(folder).links_inside()),
                );
                t.target_prefix = rel;
            }
        }
    }
    Some(t)
}

/// A transfer ended: one that went through a synced folder (`sync:<drive>`) is taken to the
/// drive by a pass now.
pub(crate) fn transfer_done(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    source_id: &str,
    target_id: &str,
) {
    for id in [source_id, target_id] {
        if let Some(drive_id) = id.strip_prefix("sync:") {
            let drive_id = drive_id.to_string();
            request_pass(info, app, s, &drive_id);
            refresh_if_showing(info, app, s, &drive_id);
        }
    }
}

/// The selected `items` of drive `drive` that the sync deletes (asked first: "Delete from the
/// drive?"): every item of a pairing when one of them is in the cloud only (its bytes are not
/// here to move to the trash), or a plain synced drive's own listing (the sync index's names).
/// The items left for the usual delete (none when the sync took them).
pub(crate) fn delete_through_sync(
    s: &mut DriveState,
    drive: &str,
    items: Vec<crate::fileops::SourceItem>,
) -> Vec<crate::fileops::SourceItem> {
    // Every item in one pairing, or the usual delete takes them all.
    let found: Vec<(String, String)> = items
        .iter()
        .map_while(|item| sync_view::pair_at(s, drive, &item.key))
        .collect();
    let one_pairing = found.len() == items.len() && found.windows(2).all(|w| w[0].0 == w[1].0);
    let Some(drive_id) = found.first().map(|(d, _)| d.clone()).filter(|_| one_pairing) else {
        return items;
    };
    let states = s.sync_view.store.states(&drive_id);
    let cloud_only = found.iter().any(|(_, rel)| {
        states.state_of(rel) == Some(azcloud_kit::sync::session::FileState::CloudOnly)
    });
    let keys: Vec<String> = found.into_iter().map(|(_, rel)| rel).collect();
    let from_index = items
        .first()
        .is_some_and(|item| sync_view::from_index(s, drive, &item.key));
    if !cloud_only && !from_index {
        return items;
    }
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Sync(SyncDialog::Delete { drive_id, keys }));
    }
    Vec::new()
}

/// "Delete from the drive?" said yes: `keys` of the pairing of `drive_id` go, on a worker
/// thread; a pass follows.
pub(crate) fn delete(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    keys: Vec<String>,
) {
    if let Some(work) = work_of(info, app, s, drive_id) {
        spawn(info, app, s, Job::Sync(SyncJob::Delete { work, keys }));
    }
}

/// What a look at an Azlin drive's status found (the token server's word): the synced drives
/// of `azlin_id` are "Read-only (payment due)" while it says they take no writes.
pub(crate) fn drive_status_seen(s: &mut DriveState, azlin_id: &str, read_only: bool) {
    let ids: Vec<String> = s
        .slots
        .iter()
        .filter(|slot| slot.entry.azlin().is_some_and(|id| id == azlin_id))
        .map(|slot| slot.entry.id.clone())
        .collect();
    for id in ids {
        if read_only {
            s.sync_view.payment_due.insert(id.clone());
        } else {
            s.sync_view.payment_due.remove(&id);
        }
        if sync_view::setup_of(s, &id).is_some() {
            sync_view::say_status(s, &id);
        }
    }
}

/// How long a refused write waits before it asks the token server about its drive again.
const STATUS_ASK_SECS: u64 = 600;

/// A pass of an Azlin drive was refused a write: its token server is asked for the drive's
/// status (at most every ten minutes) - the status line says "Read-only (payment due)" by its
/// word, never by a guess.
fn ask_drive_status(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let Some(index) = s.slot_index(drive_id) else {
        return;
    };
    let Some(azlin_id) = s.slots[index].entry.azlin().map(str::to_string) else {
        return;
    };
    let now = crate::actions::now_secs();
    let asked = s.sync_view.asked_status.get(drive_id).copied();
    if asked.is_some_and(|at| now.saturating_sub(at) < STATUS_ASK_SECS) {
        return;
    }
    s.sync_view.asked_status.insert(drive_id.to_string(), now);
    crate::periods::start_redemptions(info, app, s, Some(&azlin_id));
}

/// Runs a sync command of the ribbon, a menu or the Options for `drive` (`None`: the drive the
/// window shows).
pub(crate) fn run_action(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive: Option<String>,
    what: SyncAction,
) {
    let selected = matches!(what, SyncAction::KeepOnDevice | SyncAction::FreeUpSpace)
        .then(|| sync_view::selected_keys(s))
        .flatten();
    let Some(drive_id) = drive
        .or_else(|| selected.as_ref().map(|(d, _)| d.clone()))
        .or_else(|| sync_view::target_drive(s))
    else {
        return;
    };
    match what {
        SyncAction::Pair => sync_view::ask_pair(s, &drive_id),
        SyncAction::Now => {
            // The user's own "Sync now" of a drive whose keys wait for them: read them, asking.
            if crate::unlock::waits_for_user(s, &drive_id) {
                if let Some(index) = s.slot_index(&drive_id) {
                    crate::unlock(info, app, s, index);
                }
                return;
            }
            // A guard's question waiting: asked again.
            let states = s.sync_view.store.states(&drive_id);
            if states.burst.is_some() || states.mass_delete.is_some() {
                s.sync_view.asked.remove(&format!("{drive_id}\nburst"));
                s.sync_view.asked.remove(&format!("{drive_id}\nmass"));
                sync_view::ask_next_question(s);
            }
            request_pass(info, app, s, &drive_id);
        }
        SyncAction::KeepOnDevice => {
            let Some((_, keys)) = selected else { return };
            let states = s.sync_view.store.states(&drive_id);
            let all_kept = keys.iter().all(|k| states.is_pinned(k));
            if let Some(work) = work_of(info, app, s, &drive_id) {
                spawn(
                    info,
                    app,
                    s,
                    Job::Sync(SyncJob::Pin {
                        work,
                        keys,
                        on: !all_kept,
                    }),
                );
            }
        }
        SyncAction::FreeUpSpace => {
            let Some((_, keys)) = selected else { return };
            if let Some(work) = work_of(info, app, s, &drive_id) {
                spawn(info, app, s, Job::Sync(SyncJob::FreeUp { work, keys }));
            }
        }
        SyncAction::Pause => {
            let Some(setup) = s.settings.synced.iter_mut().find(|p| p.drive_id == drive_id) else {
                return;
            };
            setup.paused = !setup.paused;
            let paused = setup.paused;
            // What changes while it rests is seen by the first pass after.
            s.sync_view.drives.entry(drive_id.clone()).or_default().passed = false;
            if paused {
                if let Some(running) = s.sync_view.drives.get(&drive_id).and_then(|d| d.running.as_ref())
                {
                    running.cancel.store(true, Ordering::SeqCst);
                }
            }
            publish(s);
            crate::save_settings(info, app, s);
            println!(
                "AZDRIVE_SYNC_{} {drive_id}",
                if paused { "PAUSED" } else { "RESUMED" }
            );
            sync_view::say_status(s, &drive_id);
            if !paused {
                request_pass(info, app, s, &drive_id);
            }
        }
        SyncAction::Stop => {
            if s.popup.is_none() {
                s.popups_opened += 1;
                s.popup.open(Popup::Sync(SyncDialog::Stop { drive_id }));
            }
        }
        SyncAction::SendKept => {
            send_kept(info, app, s, &drive_id);
        }
        SyncAction::Trash => sync_view::open_trash(s, &drive_id),
        SyncAction::OpenFolder => {
            let folder = sync_view::setup_of(s, &drive_id).map(|p| p.folder.clone());
            match folder.and_then(|f| local_place(s, &f)) {
                Some(place) => go(info, app, s, place, true),
                None => s.warn(Text::key("azdrive-sync-folder-not-shown")),
            }
        }
    }
}

/// The folder the window shows lies in pairing `drive_id`: it is listed again (new files, the
/// states of its rows).
fn refresh_if_showing(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    if s.find.is_some() {
        return;
    }
    if sync_view::place_in_pair(s).is_some_and(|(d, _)| d == drive_id) {
        crate::start_listing(info, app, s, true);
    }
}

/// A sync job's answer.
/// What the window shows of drive `drive_id`'s sync and around it: its status line, whether a
/// pass runs, its files' states, the notices and the dialogs. A poll's pass that leaves all of it
/// as it was asks for no new DOM; every pass used to rebuild the window (once a second under a
/// one-second poll).
#[derive(PartialEq)]
struct Shown {
    said: String,
    running: bool,
    states: Arc<SyncStates>,
    notices: u64,
    message: bool,
    popups: u64,
    popup: bool,
}

impl Shown {
    fn of(s: &DriveState, drive_id: &str) -> Self {
        let sync = s.sync_view.drives.get(drive_id);
        Self {
            said: sync.map(|d| d.said.clone()).unwrap_or_default(),
            running: sync.is_some_and(|d| d.running.is_some()),
            states: s.sync_view.store.states(drive_id),
            notices: s.toasts.last_id,
            message: s.message.is_some(),
            popups: s.popups_opened,
            popup: s.popup.is_some(),
        }
    }
}

/// Takes a sync job's outcome; whether the window shows something new (a finished pass that
/// changed nothing shown does not).
pub(crate) fn on_outcome(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    outcome: SyncOutcome,
) -> bool {
    let passed = match &outcome {
        SyncOutcome::Passed { drive_id, .. } => Some((drive_id.clone(), Shown::of(s, drive_id))),
        _ => None,
    };
    take_outcome(info, app, s, outcome);
    passed.is_none_or(|(drive_id, before)| Shown::of(s, &drive_id) != before)
}

fn take_outcome(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, outcome: SyncOutcome) {
    match outcome {
        SyncOutcome::Progress { drive_id, progress } => {
            s.sync_view
                .store
                .set_moving(&drive_id, progress.moving.clone());
            if let Some(running) = s
                .sync_view
                .drives
                .get_mut(&drive_id)
                .and_then(|d| d.running.as_mut())
            {
                running.progress = progress;
            }
            sync_view::say_status(s, &drive_id);
        }
        SyncOutcome::Passed {
            drive_id,
            result,
            states,
        } => {
            let sync: &mut DriveSync = s.sync_view.drives.entry(drive_id.clone()).or_default();
            sync.running = None;
            sync.passed = true;
            let again = std::mem::take(&mut sync.again);
            // An Azlin drive decided by now whether it is encrypted: its own listing may name
            // its files.
            publish(s);
            let before = s.sync_view.store.states(&drive_id);
            s.sync_view.store.set_moving(&drive_id, None);
            s.sync_view.store.set_states(&drive_id, states);
            crate::e2e::pass_ended(&drive_id, &result);
            match &result {
                Ok(done) => println!(
                    "AZDRIVE_SYNC_DONE {drive_id} up={} down={} deleted={} conflicts={} \
                     cloud_only={} freed={} paused={} newer_format={} held={}",
                    done.up,
                    done.down,
                    done.deleted,
                    done.conflicts,
                    done.cloud_only,
                    done.freed,
                    done.paused.is_some(),
                    done.newer_format.len(),
                    done.held
                ),
                Err(e) => println!(
                    "AZDRIVE_SYNC_FAILED {drive_id} {}",
                    azul_storage::scrub::scrub_url(&e.to_string())
                ),
            }
            guards_seen(info, s, &drive_id, &before);
            // A refused write: the token server says whether the drive is read-only.
            if result.is_err() && s.sync_view.store.states(&drive_id).read_only {
                ask_drive_status(info, app, s, &drive_id);
            }
            let after = s.sync_view.store.states(&drive_id);
            sync_view::print_changes(&drive_id, &before, &after);
            sync_view::say_status(s, &drive_id);
            refresh_if_showing(info, app, s, &drive_id);
            sync_view::ask_next_question(s);
            let paused = sync_view::setup_of(s, &drive_id).is_none_or(|p| p.paused);
            if again && !paused {
                request_pass(info, app, s, &drive_id);
            }
        }
        SyncOutcome::Opened {
            drive_id,
            key,
            result,
            kept_edit,
            states,
        } => {
            replace_states(s, &drive_id, states);
            match result {
                Ok(path) => {
                    println!("AZDRIVE_SYNC_OPENED {drive_id} {key}");
                    s.clear_notice();
                    // The user's own work, found where the read-only copy goes, is said, with
                    // where it is: it is not deleted (AZ-U13, X-DELTA-AZDRIVE-SYNC-2).
                    if let Some(edit) = kept_edit {
                        s.info(
                            Phrase::new("azdrive-open-edit-kept")
                                .arg("name", key::last_segment(&key))
                                .arg("path", edit.display().to_string()),
                        );
                    }
                    if let Err(e) = crate::open_with_os(&path) {
                        s.error(e);
                    }
                }
                Err(e) => s.error(
                    Phrase::new("azdrive-sync-open-failed")
                        .arg("name", key::last_segment(&key))
                        .then(" ")
                        .then(e),
                ),
            }
            refresh_if_showing(info, app, s, &drive_id);
        }
        SyncOutcome::Changed {
            drive_id,
            done,
            result,
            states,
        } => {
            replace_states(s, &drive_id, states);
            crate::e2e::change_ended(&drive_id);
            match (done, result) {
                (_, Err(e)) => s.error(e),
                (SyncChange::Pinned(on), Ok(text)) => {
                    println!("AZDRIVE_SYNC_PINNED {drive_id} {}", if on { "on" } else { "off" });
                    s.info(text);
                    // A pinned file in the cloud comes down with the next pass.
                    if on {
                        request_pass(info, app, s, &drive_id);
                    }
                }
                (SyncChange::Freed, Ok(text)) => {
                    println!("AZDRIVE_SYNC_FREED {drive_id}");
                    s.info(text);
                    // The open preview read the bytes that are gone: it says so now.
                    s.clear_preview();
                    crate::actions::request_preview(info, app, s);
                }
                (SyncChange::Deleted, Ok(text)) => {
                    println!("AZDRIVE_SYNC_DELETED {drive_id}");
                    s.info(text);
                    request_pass(info, app, s, &drive_id);
                }
                (SyncChange::Touched, Ok(_)) => {}
                (SyncChange::Renamed, Ok(to)) => {
                    println!("AZDRIVE_SYNC_RENAMED {drive_id} {to}");
                    request_pass(info, app, s, &drive_id);
                }
                (SyncChange::Fetched, Ok(text)) => {
                    println!("AZDRIVE_SYNC_FETCHED {drive_id}");
                    // The preview of a file whose bytes came down shows them now.
                    s.clear_preview();
                    crate::actions::request_preview(info, app, s);
                    // The copy, move or download that waited for them: its own notice goes on
                    // with what it does now, so the fetch raises none of its own.
                    match s.sync_view.waiting_transfer.take() {
                        Some(waiting) => crate::actions::enqueue_routed(info, app, s, waiting),
                        None => s.info(text),
                    }
                }
                (SyncChange::Verified, Ok(what)) => {
                    println!("AZDRIVE_SYNC_VERIFIED {drive_id} {what}");
                }
                (SyncChange::MovedIn, Ok(what)) => {
                    println!("AZDRIVE_SYNC_MOVED_IN {drive_id} {what}");
                    // The copies go up now; their sources go once they landed.
                    request_pass(info, app, s, &drive_id);
                }
                (SyncChange::Answered, Ok(what)) => {
                    println!("AZDRIVE_SYNC_ANSWERED {drive_id} {what}");
                    request_pass(info, app, s, &drive_id);
                }
                (SyncChange::SentAgain(count), Ok(text)) => {
                    println!("AZDRIVE_SYNC_SENT_AGAIN {drive_id} {count}");
                    s.info(text);
                    request_pass(info, app, s, &drive_id);
                }
                (SyncChange::Resolved(choice), Ok(key)) => {
                    let word = match choice {
                        Resolution::KeepMine => "mine",
                        Resolution::TakeTheirs => "theirs",
                        Resolution::KeepBoth => "both",
                    };
                    println!("AZDRIVE_SYNC_RESOLVED {drive_id} {word} {key}");
                    request_pass(info, app, s, &drive_id);
                }
            }
            refresh_if_showing(info, app, s, &drive_id);
        }
    }
}

/// The states a job answered with take the place of the drive's (the changes printed).
fn replace_states(s: &mut DriveState, drive_id: &str, states: SyncStates) {
    let before = s.sync_view.store.states(drive_id);
    s.sync_view.store.set_states(drive_id, states);
    let after = s.sync_view.store.states(drive_id);
    sync_view::print_changes(drive_id, &before, &after);
    sync_view::say_status(s, drive_id);
}
