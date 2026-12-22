//! The work that blocks: every storage call runs on an azul `Thread` and answers through
//! the thread's write-back; no callback waits on a file (or, later, on S3).
//!
//! The write queue (`store::WriteQueue`) is drained one batch at a time by [`pump`]: a
//! change queues its file, `pump` starts a batch when none is in flight, the batch's answer
//! finishes it and starts the next. A batch merges with what another device wrote meanwhile
//! (`azul_pim::shared_files::save`), and [`look`] scans the folder when its watcher heard something, when
//! the window gets the focus, and now and then without a watcher; a scan and a batch never run at once.
//! On stdout, for scripts: `AZTASKS_SAVED <key>` /
//! `AZTASKS_REMOVED <key>` per write, `AZTASKS_SAVE_FAILED <key>`, `AZTASKS_ATTACHED <task>
//! <name>`, `AZTASKS_ARRIVED <task>` / `AZTASKS_GONE <task>` for a task another device added or deleted.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use azul::{prelude::*, url::Url};
use azul_appkit::arrive::{self, Refusal};
use azul_pim::{lookout, shared_files::Stamp, task_merge, task_sync};
use azul_storage::{watcher::Watcher, Drive, DriveError};

use crate::{
    model::Attachment,
    state::{self, Tasks},
    store::{self, Checked},
};

/// The most bytes of an iCalendar file the import reads. A list of thousands of to-dos is some
/// hundred KiB; a larger file is no task list and is refused with its size, never cut (the end of a
/// list that is silently lost is worse than none).
pub const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;

/// The most bytes of one attachment: the file is copied whole next to its task, so a larger one is
/// refused with its size instead of filling the memory.
pub const MAX_ATTACHMENT_BYTES: u64 = 64 * 1024 * 1024;

/// A piece of blocking work.
pub enum Job {
    /// Read what changed under `tasks/` since `seen` (empty: everything), and start a watcher on
    /// the folder `watch`.
    Scan {
        seen: HashMap<String, Stamp>,
        watch: Option<PathBuf>,
    },
    /// A batch of the write queue.
    Batch(Vec<Checked>),
    /// Copy a file next to task `task` as `key`.
    Attach {
        task: String,
        name: String,
        key: String,
        source: PathBuf,
    },
    /// Fetch `key` into `dir` and open it with the OS.
    Open { key: String, dir: PathBuf },
    /// Move the files under each `from` folder to its `to` folder.
    MoveFiles(Vec<(String, String)>),
    /// Delete the files under each folder.
    DeleteFiles(Vec<String>),
    /// Read the iCalendar file at `path` to import its to-dos (a drive on its folder: the file
    /// is the user's, outside the data tree).
    ReadImport(PathBuf),
}

/// A job's answer.
enum Outcome {
    Scanned {
        result: Result<task_sync::TaskScan, String>,
        watcher: Option<Watcher>,
    },
    Batch(store::Saved),
    Attached {
        task: String,
        name: String,
        result: Result<(String, u64), DriveError>,
    },
    Opened(Result<PathBuf, String>),
    Files(Result<usize, DriveError>),
    ImportRead {
        path: PathBuf,
        result: Result<String, Refusal>,
    },
}

/// What a thread starts with.
struct JobInit {
    drive: Arc<dyn Drive>,
    job: Option<Job>,
}

/// A thread's answer, taken out once by the write-back.
struct Done {
    outcome: Option<Outcome>,
}

fn run(drive: &dyn Drive, job: Job) -> Outcome {
    match job {
        Job::Scan { seen, watch } => {
            // The watcher first: what changes while the files are read is heard.
            let watcher = watch.and_then(|folder| lookout::watch(&folder));
            let result = task_sync::read(drive, &seen, state::now());
            // The first look of a window empties the trash of what is old in it.
            if let Some(scan) = result.as_ref().ok().filter(|_| seen.is_empty()) {
                let now = azul_storage::time::now_unix();
                if let Err(why) = store::empty_trash(drive, now, |key| scan.wants_back(key)) {
                    eprintln!("[aztasks] the trash could not be emptied: {why}");
                }
            }
            Outcome::Scanned {
                result,
                watcher,
            }
        }
        Job::Batch(batch) => Outcome::Batch(store::save(drive, batch, task_merge::merge_file)),
        Job::Attach {
            task,
            name,
            key,
            source,
        } => Outcome::Attached {
            task,
            name,
            result: store::attach_file(drive, &key, &source),
        },
        Job::Open { key, dir } => Outcome::Opened(
            store::fetch_file(drive, &key, &dir)
                .map_err(|e| e.to_string())
                .and_then(|path| open_with_os(&path).map(|()| path)),
        ),
        Job::MoveFiles(moves) => Outcome::Files(moves.iter().try_fold(0, |n, (from, to)| {
            store::move_files(drive, from, to).map(|m| n + m)
        })),
        Job::DeleteFiles(prefixes) => Outcome::Files(
            prefixes
                .iter()
                .try_fold(0, |n, p| store::delete_files(drive, p).map(|m| n + m)),
        ),
        Job::ReadImport(path) => {
            let result = arrive::read_text(&path, MAX_IMPORT_BYTES).map(|file| file.text);
            Outcome::ImportRead { path, result }
        }
    }
}

/// `file:///...` of a local path. The twin of AzDrive's `browse::file_url` (named in the
/// report: it belongs in azlin-storage, next to `uri_encode`).
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return format!(
            "file:///{}{}",
            &text[..2],
            azul_storage::sigv4::uri_encode(&text[2..], false)
        );
    }
    let absolute = if text.starts_with('/') {
        text
    } else {
        format!("/{text}")
    };
    format!("file://{}", azul_storage::sigv4::uri_encode(&absolute, false))
}

/// Opens `path` with the OS's default app.
fn open_with_os(path: &Path) -> Result<(), String> {
    let url = file_url(path);
    match Url::parse(url.as_str()).into_result() {
        Ok(url) if url.open() => Ok(()),
        Ok(_) => Err(format!("the system could not open {}", path.display())),
        Err(e) => Err(format!("{url} is not a URL: {}", e.message.as_str())),
    }
}

/// Runs on a worker thread: the blocking call, then its answer to the UI thread.
extern "C" fn job_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((drive, job)) = init
        .downcast_mut::<JobInit>()
        .and_then(|mut init| init.job.take().map(|job| (init.drive.clone(), job)))
    else {
        return;
    };
    let outcome = run(&*drive, job);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_job_done,
        RefAny::new(Done {
            outcome: Some(outcome),
        }),
    )));
}

/// Starts `job` on a thread.
pub fn spawn(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks, job: Job) {
    if !matches!(job, Job::Batch(_) | Job::Scan { .. }) {
        s.files.running += 1;
    }
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit {
                drive: s.drive.clone(),
                job: Some(job),
            }),
            app.clone(),
            job_thread,
        ),
    );
}

/// Starts the next batch of the write queue when none is in flight and no scan is on its way.
pub fn pump(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks) {
    if s.lookout.is_looking() {
        return;
    }
    if let Some(batch) = s.queue.take() {
        let batch = s.task_files.checked(batch, &s.queue);
        spawn(info, app, s, Job::Batch(batch));
    } else if s.queue.is_idle() && s.queue.failures().is_empty() && !s.doomed_files.is_empty() {
        // The tasks' own files are gone: their attachments go now.
        let prefixes = std::mem::take(&mut s.doomed_files);
        spawn(info, app, s, Job::DeleteFiles(prefixes));
    }
}

/// Scans the task files now, or once the batch on its way is done.
pub fn look(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks) {
    if !s.lookout.begin(s.queue.in_flight() > 0) {
        return;
    }
    let job = Job::Scan {
        seen: s.task_files.stamps(),
        watch: s.lookout.needs_watcher().then(|| s.root.join(crate::model::TASKS_DIR)),
    };
    spawn(info, app, s, job);
}

/// The tick's part: the watcher heard something, a scan is due, failed writes are tried again.
pub fn tick(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks) {
    if s.lookout.due(s.task_files.look_again()) {
        look(info, app, s);
    }
    if s.lookout.retry_due(!s.queue.failures().is_empty()) {
        s.queue.retry();
    }
}

/// Deletes the files under `prefixes` (deleted tasks' attachments, or one removed file by its key) once
/// the tasks' own files are written.
pub fn delete_files(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks, prefixes: Vec<String>) {
    s.doomed_files.extend(prefixes);
    pump(info, app, s);
}

/// Moves attachment folders (tasks moved to another list).
pub fn move_files(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks, moves: Vec<(String, String)>) {
    if !moves.is_empty() {
        spawn(info, app, s, Job::MoveFiles(moves));
    }
}

/// A thread's answer, on the UI thread.
extern "C" fn on_job_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(outcome) = msg
        .downcast_mut::<Done>()
        .and_then(|mut done| done.outcome.take())
    else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    // A scan that found nothing new does not build the window again.
    let mut quiet = false;
    match outcome {
        Outcome::Scanned { result, watcher } => {
            s.lookout.done(watcher);
            match result {
                Ok(scan) => {
                    for skipped in scan.skipped.iter().filter(|x| !s.skipped.contains(x)) {
                        eprintln!("[aztasks] left out {}: {}", skipped.key, skipped.reason);
                    }
                    let first = !s.read_once;
                    let shown = (s.skipped.len(), s.load_error.is_empty());
                    // the first list of an empty folder is named in the window's language
                    let first_list = azul_appkit::l10n::t("aztasks-tasks");
                    let news = s.take_scan(scan, state::now(), &first_list);
                    quiet = !first && !news.changed && shown == (s.skipped.len(), true);
                    if news.changed && s.refresh_drafts() {
                        show_drafts(&mut info);
                    }
                    if s.files.running == 0 {
                        move_files(&mut info, &handle, s, news.moves);
                    }
                    if first || news.changed {
                        crate::check_reminders(&mut info, &handle, s);
                    }
                    // the first start: there is nothing but the line for a new task, so the keyboard is in it (with tasks the
                    // single keys of the list work at once instead)
                    if first && s.tasks.is_empty() && !s.phone {
                        crate::chrome::focus_id(&mut info, crate::ids::QUICK_ADD);
                    }
                }
                Err(why) if s.read_once => {
                    // The folder is away (a disk, a share): the window keeps what it has.
                    eprintln!("[aztasks] the tasks could not be read again: {why}");
                    quiet = true;
                }
                Err(why) => {
                    s.loaded = true;
                    s.load_error = azul_appkit::l10n::t_args(
                        "aztasks-load-failed",
                        &[("why", azul_appkit::l10n::Arg::from(why))],
                    );
                    eprintln!("[aztasks] {}", s.load_error);
                }
            }
        }
        Outcome::Batch(result) => {
            // An export the user wants shared goes to the share sheet once its file has landed.
            if let Some(key) = s.pending_share.clone() {
                if result.landed.iter().any(|l| l.key == key) {
                    s.pending_share = None;
                    let path = s.root.join(&key);
                    let title = azul_appkit::l10n::t("aztasks-tasks");
                    let handed = crate::share::share_out(&mut info, &path, &title);
                    println!("AZTASKS_SHARED {} {}", path.display(), handed.word());
                    // where the platform has a sheet and it could not be shown, the notice says why; otherwise the notice of the export stands
                    if let Some(why) = handed.problem() {
                        s.notice = azul_appkit::l10n::t_args(
                            "aztasks-share-failed",
                            &[("why", azul_appkit::l10n::Arg::from(why))],
                        );
                    }
                }
            }
            for landed in &result.landed {
                println!("AZTASKS_SAVED {}", landed.key);
            }
            for (write, why) in &result.failed {
                println!("AZTASKS_SAVE_FAILED {}", write.key());
                eprintln!("[aztasks] could not write {}: {why}", write.key());
            }
            s.queue.finish(result.failed.clone());
            let news = s.take_saved(&result, state::now());
            if news.changed && s.refresh_drafts() {
                show_drafts(&mut info);
            }
        }
        Outcome::Attached { task, name, result } => {
            s.files.running = s.files.running.saturating_sub(1);
            match (result, s.index_of(&task)) {
                (Ok((name, size)), Some(i)) => {
                    // The same file was removed a moment ago: it stays.
                    let t = &s.tasks[i];
                    if let Some(key) = crate::model::attachment_key(&t.list, &t.id, &name) {
                        s.doomed_files.retain(|k| *k != key);
                        if let Some(undo) = &mut s.undo {
                            undo.prefixes.retain(|k| *k != key);
                        }
                    }
                    s.tasks[i].attachments.retain(|a| a.name != name);
                    s.tasks[i].attachments.push(Attachment { name: name.clone(), size });
                    s.save_task(i);
                    println!("AZTASKS_ATTACHED {task} {name}");
                }
                (Ok(_), None) => {}
                (Err(e), _) => {
                    s.files.last_error = azul_appkit::l10n::t_args(
                        "aztasks-attach-failed",
                        &[
                            ("name", azul_appkit::l10n::Arg::from(name.as_str())),
                            ("why", azul_appkit::l10n::Arg::from(e.to_string())),
                        ],
                    );
                }
            }
        }
        Outcome::Opened(result) => {
            s.files.running = s.files.running.saturating_sub(1);
            if let Err(e) = result {
                s.files.last_error = e;
            }
        }
        Outcome::Files(result) => {
            s.files.running = s.files.running.saturating_sub(1);
            if let Err(e) = result {
                s.files.last_error = azul_appkit::l10n::t_args(
                    "aztasks-files-failed",
                    &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                );
            }
        }
        Outcome::ImportRead { path, result } => {
            s.files.running = s.files.running.saturating_sub(1);
            s.io_message = match result {
                Ok(text) => {
                    let before = s.tasks.len();
                    let problems = s.import_tasks(&text, state::now(), &state::utc_to_local);
                    let added = s.tasks.len() - before;
                    println!("AZTASKS_IMPORTED {added} {}", path.display());
                    for p in &problems {
                        eprintln!("[aztasks] {}: {p}", path.display());
                    }
                    let file = azul_appkit::l10n::Arg::from(arrive::file_label(&path));
                    let added = azul_appkit::l10n::Arg::from(added);
                    match problems.first() {
                        None => azul_appkit::l10n::t_args(
                            "aztasks-imported",
                            &[("count", added), ("file", file)],
                        ),
                        // The reader's own words for the first problem.
                        Some(first) => azul_appkit::l10n::t_args(
                            "aztasks-imported-some",
                            &[
                                ("count", added),
                                ("file", file),
                                ("missed", azul_appkit::l10n::Arg::from(problems.len())),
                                ("first", azul_appkit::l10n::Arg::from(first.to_string())),
                            ],
                        ),
                    }
                }
                // The kit's words for a file that does not arrive (missing, a folder, too large, no text).
                Err(refusal) => {
                    azul_appkit::l10n::t_phrase(&refusal.phrase(&arrive::file_label(&path)))
                }
            };
            // The answer is a notice in the window (the import started from File's `...`, not only from
            // the settings page); the undo of a delete is gone with its line, its files go too.
            if let Some(undo) = s.undo.take() {
                delete_files(&mut info, &handle, s, undo.prefixes);
            }
            s.notice = s.io_message.clone();
        }
    }
    pump(&mut info, &handle, s);
    let failures = s.queue.failures().len();
    match s.close_hold.landed(s.is_busy(), failures) {
        Some(store::MainClose::Close) => {
            println!("AZTASKS_CLOSED_AFTER_WRITES");
            info.close_window();
        }
        Some(_) => {
            // Not lost without a word: the window stays, says so, and the next close passes.
            s.files.last_error = azul_appkit::l10n::t_args(
                "aztasks-changes-not-written",
                &[("count", azul_appkit::l10n::Arg::from(failures))],
            );
        }
        None => {}
    }
    if quiet {
        Update::DoNothing
    } else {
        Update::RefreshDom
    }
}

/// The fields' texts are the app's again (another device changed the task they show): the next build
/// shows them instead of what the fields held.
pub(crate) fn show_drafts(info: &mut CallbackInfo) {
    let revision = info.get_document_text_revision();
    info.mark_text_revision_synced(revision);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_path_becomes_a_file_url_with_its_spaces_encoded() {
        assert_eq!(
            file_url(Path::new("/tmp/AzTasks open/a b.pdf")),
            "file:///tmp/AzTasks%20open/a%20b.pdf"
        );
    }
}
