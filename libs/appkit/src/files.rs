//! File jobs: what an app asks of its data folder, run on a drive.
//!
//! An app never touches files from a callback. It hands a list of jobs to
//! [`crate::ui::spawn_file_jobs`] (feature `azul`), which runs them here on
//! an azul `Thread` against the data root's drive (an azlin-storage
//! `LocalDrive` today, the user's `S3Drive` later) and hands the outcomes
//! back to the UI thread. The jobs are the things the apps need: write
//! a file, read a file, read every file of a folder with a suffix (all
//! contacts), delete a file. What a person works on is written with
//! [`FileJob::PutIf`], an export with [`FileJob::PutNew`]
//! ([`crate::safe_write`]). Errors come back as sentences for the user.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub use azul_pim::write_queue::{CloseHold, MainClose};
use azul_pim::{
    shared_files::{self, Base, Checked},
    write_queue::Write,
};
use azul_storage::{
    beneath::{Foreign, NoRel, Rel, Stopped, Who},
    Drive, DriveError,
};

use crate::safe_write::{self, Landed, Was};

/// One thing to do in the data folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileJob {
    /// Create or replace the file.
    Put { key: String, bytes: Vec<u8> },
    /// Create or replace the file when it is still what the app knows (`was`). For everything a person works on: another device may have
    /// written it since. The answer is [`FileOutcome::Put`], or [`FileOutcome::Changed`] with nothing written.
    PutIf { key: String, bytes: Vec<u8>, was: Was },
    /// Create the file, under the next free name when there is one already (`Report (2).pdf`). For exports. The answer is
    /// [`FileOutcome::Put`] with the key it got.
    PutNew { key: String, bytes: Vec<u8> },
    /// Write a file of the shared task store that was `base` when the app read it (`None`: a new task):
    /// what another app or device changed in it since is merged in (`azul_pim::shared_files`). Its
    /// outcome is a [`FileOutcome::Put`].
    PutTask {
        key: String,
        bytes: Vec<u8>,
        base: Option<Vec<u8>>,
    },
    /// Read the file; a missing file is not an error (`Ok(None)`).
    Get { key: String },
    /// Read every file under `prefix` (any depth) whose key ends with `suffix`.
    GetAll { prefix: String, suffix: String },
    /// Remove the file; a missing file is not an error.
    Delete { key: String },
}

/// What a job did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOutcome {
    Put {
        key: String,
        result: Result<(), String>,
    },
    /// A [`FileJob::PutIf`] found another file than the app knows. Nothing was written. `theirs` is what the file holds.
    Changed { key: String, theirs: Vec<u8> },
    Got {
        key: String,
        result: Result<Option<Vec<u8>>, String>,
    },
    GotAll {
        prefix: String,
        /// `(key, bytes)` in key order.
        files: Vec<(String, Vec<u8>)>,
        /// The files that could not be read, one sentence each.
        errors: Vec<String>,
    },
    Deleted {
        key: String,
        result: Result<(), String>,
    },
}

impl FileOutcome {
    /// The first error of this outcome, if any.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        match self {
            FileOutcome::Put { result, .. } | FileOutcome::Deleted { result, .. } => {
                result.as_ref().err().cloned()
            }
            FileOutcome::Changed { key, .. } => Some(DriveError::Conflict { key: key.clone() }.to_string()),
            FileOutcome::Got { result, .. } => result.as_ref().err().cloned(),
            FileOutcome::GotAll { errors, .. } => errors.first().cloned(),
        }
    }
}

/// The writes an app has on their way through file jobs (`ui::spawn_file_jobs`), and its
/// window's close held while they land: a close request waits, the answer of the last write
/// closes the window, and writes that failed are said once before the next close passes. For
/// apps that write without azlin-pim's write queue (AzContacts, AzPaint); the decision is the
/// queue's [`CloseHold`].
#[derive(Debug, Clone, Default)]
pub struct PendingWrites {
    /// Batches of writes spawned and not answered yet.
    in_flight: usize,
    /// Writes that did not land.
    failed: usize,
    /// The close held for them.
    hold: CloseHold,
}

impl PendingWrites {
    /// A batch of writes was spawned.
    pub fn started(&mut self) {
        self.in_flight += 1;
    }

    /// A batch's answer: `Some(Close)` when a held close goes now, `Some(Tell)` when writes
    /// failed (the window stays and says so), `None` otherwise.
    pub fn answered(&mut self, outcomes: &[FileOutcome]) -> Option<MainClose> {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.failed += outcomes.iter().filter(|o| o.error().is_some()).count();
        self.hold.landed(self.in_flight > 0, self.failed)
    }

    /// The window is asked to close: what the request does now.
    pub fn close_requested(&mut self) -> MainClose {
        self.hold.request(self.in_flight > 0, self.failed)
    }

    /// Writes that did not land.
    #[must_use]
    pub fn failed(&self) -> usize {
        self.failed
    }

    /// Batches of writes spawned and not answered yet: what a status line says "saving" by and what a
    /// scenario waits on instead of a fixed time.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }
}

/// Every key under `prefix`, at any depth, in key order (all pages: azlin-storage's
/// `ops::list_all`). The error is boxed: a `DriveError` is large, the service's answer sits in it.
pub fn list_all(drive: &dyn Drive, prefix: &str) -> Result<Vec<String>, Box<DriveError>> {
    let mut keys: Vec<String> = azul_storage::ops::list_all(drive, prefix)?
        .into_iter()
        .map(|o| o.key)
        .collect();
    keys.sort();
    Ok(keys)
}

/// Runs one job.
pub fn run_job(drive: &dyn Drive, job: FileJob) -> FileOutcome {
    match job {
        FileJob::Put { key, bytes } => {
            let result = drive.put(&key, &bytes).map_err(|e| e.to_string());
            FileOutcome::Put { key, result }
        }
        FileJob::PutIf { key, bytes, was } => match safe_write::write_if(drive, &key, &bytes, &was) {
            Ok(Landed::Written(_)) => FileOutcome::Put { key, result: Ok(()) },
            Ok(Landed::Changed(theirs)) => FileOutcome::Changed { key, theirs },
            Err(e) => FileOutcome::Put { key, result: Err(e.to_string()) },
        },
        FileJob::PutNew { key, bytes } => match safe_write::write_new(drive, &key, &bytes) {
            Ok(key) => FileOutcome::Put { key, result: Ok(()) },
            Err(e) => FileOutcome::Put { key, result: Err(e.to_string()) },
        },
        FileJob::PutTask { key, bytes, base } => {
            // A task that was there and is not any more may be in another list now.
            let at = if base.is_some() { azul_pim::task_sync::key_now(drive, &key) } else { key.clone() };
            let batch = vec![Checked::alone(Write::Put { key: at, bytes }, base.map_or(Base::Absent, Base::Bytes))];
            let saved = shared_files::save(drive, batch, azul_pim::task_merge::merge_file);
            let result = saved.failed.into_iter().next().map_or(Ok(()), |(_, why)| Err(why));
            FileOutcome::Put { key, result }
        }
        FileJob::Get { key } => {
            let result = match drive.get(&key) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(DriveError::NotFound { .. }) => Ok(None),
                Err(e) => Err(e.to_string()),
            };
            FileOutcome::Got { key, result }
        }
        FileJob::GetAll { prefix, suffix } => {
            let mut files = Vec::new();
            let mut errors = Vec::new();
            match list_all(drive, &prefix) {
                Ok(keys) => {
                    for key in keys.into_iter().filter(|k| k.ends_with(&suffix)) {
                        match drive.get(&key) {
                            Ok(bytes) => files.push((key, bytes)),
                            // Deleted between the listing and the read: not there.
                            Err(DriveError::NotFound { .. }) => {}
                            Err(e) => errors.push(e.to_string()),
                        }
                    }
                }
                Err(e) => errors.push(e.to_string()),
            }
            FileOutcome::GotAll {
                prefix,
                files,
                errors,
            }
        }
        FileJob::Delete { key } => {
            let result = match drive.delete(&key) {
                Ok(()) | Err(DriveError::NotFound { .. }) => Ok(()),
                Err(e) => Err(e.to_string()),
            };
            FileOutcome::Deleted { key, result }
        }
    }
}

/// Runs the jobs in order (a later job sees what an earlier one wrote).
pub fn run_jobs(drive: &dyn Drive, jobs: Vec<FileJob>) -> Vec<FileOutcome> {
    jobs.into_iter().map(|job| run_job(drive, job)).collect()
}

/// A file the user picked OUTSIDE the data tree (a file to import): the
/// folder to open a drive at and the job that reads the file there (its
/// key is the file's name). `None` for a path without a file name or with
/// a name that is not UTF-8. The drive keeps no manifest
/// (`LocalDrive::without_manifest`), so the user's folder gets no `.azlin/`.
#[must_use]
pub fn outside_read(path: &Path) -> Option<(PathBuf, FileJob)> {
    let name = path.file_name()?.to_str()?.to_string();
    let folder = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    Some((folder, FileJob::Get { key: name }))
}

/// Reads a file outside the data tree NOW (before the window opens: a file
/// named on the command line), the same way: [`outside_read`] on a drive
/// without a manifest. A missing file is an error here.
pub fn read_outside(path: &Path) -> Result<Vec<u8>, String> {
    let Some((folder, job)) = outside_read(path) else {
        return Err(format!("{} is not a file", path.display()));
    };
    match run_job(&azul_storage::LocalDrive::without_manifest(folder), job) {
        FileOutcome::Got {
            result: Ok(Some(bytes)),
            ..
        } => Ok(bytes),
        FileOutcome::Got { result: Ok(None), .. } => {
            Err(format!("{} does not exist", path.display()))
        }
        other => Err(other
            .error()
            .unwrap_or_else(|| format!("{} could not be read", path.display()))),
    }
}

/// Why a file that a document names beside itself was not read.
#[derive(Debug)]
pub enum NotBeside {
    /// The name is no path below the document's folder: `../x`, `/etc/x`, `.git/config`.
    Name(NoRel),
    /// It is a link, a folder or a device, or it is not there.
    Stopped(Stopped),
    /// It is longer than the caller takes.
    TooLong,
    /// The disk could not read it to the end.
    Disk(std::io::Error),
}

impl std::fmt::Display for NotBeside {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(why) => write!(f, "{why}"),
            Self::Stopped(why) => write!(f, "{why}"),
            Self::TooLong => f.write_str("the file is too long"),
            Self::Disk(why) => write!(f, "{why}"),
        }
    }
}

/// Reads the file that the document `document` names as `named`, for example a picture of a Markdown file. Whoever wrote the document
/// chose the name, and the folder may be theirs too: only a file below the folder is read, and no link in it is followed, for it can lead
/// to any file of the person. `most`: the bytes the caller takes.
///
/// What was read is still a file that the document's author chose. The caller looks at what it is before it goes into anything that is
/// sent on.
///
/// # Errors
/// [`NotBeside`].
pub fn read_beside(document: &Path, named: &str, most: usize) -> Result<Vec<u8>, NotBeside> {
    let at = Rel::parse(named).map_err(NotBeside::Name)?;
    let folder = document.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let (file, _) = Foreign::open_chosen(folder, Who::Stranger).and_then(|folder| folder.read(&at)).map_err(NotBeside::Stopped)?;
    let mut bytes = Vec::new();
    // one byte more than is taken: a file that is still written can be longer than its size says
    file.take((most as u64).saturating_add(1)).read_to_end(&mut bytes).map_err(NotBeside::Disk)?;
    if bytes.len() > most {
        return Err(NotBeside::TooLong);
    }
    Ok(bytes)
}

/// Opens an address that stood in a text: a web address in the browser, a mail address in the mail program, a phone number on the
/// phone. azul's opener decides which addresses are opened (`core/src/opener.rs`).
///
/// # Errors
/// The sentence for the person: the address is of another kind (`file:`, a program's own), or no program took it.
#[cfg(feature = "look")]
pub fn open_link(address: &str) -> Result<(), String> {
    let address = address.trim();
    if azul::url::Url::parse(address).into_result().is_ok_and(|url| url.open()) {
        return Ok(());
    }
    let is_ours = address.split_once(':').is_some_and(|(scheme, _)| {
        ["https", "http", "mailto", "tel", "azlin"].iter().any(|ours| scheme.eq_ignore_ascii_case(ours))
    });
    let key = if is_ours { "kit-link-no-program" } else { "kit-link-refused" };
    Err(crate::l10n::t_args(key, &[("address", crate::l10n::Arg::from(shown(address)))]))
}

/// Opens a file in its program, or a folder in the file manager. A Windows share is not opened: its `x.exe` would start.
///
/// # Errors
/// The sentence for the person: it is not there, not on this computer, or no program took it.
#[cfg(feature = "look")]
pub fn open_file(path: &Path) -> Result<(), String> {
    // a relative path is one of the folder the app runs in; the disk is not asked for it
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if whole.to_str().is_some_and(azul::url::Url::open_path) {
        return Ok(());
    }
    Err(crate::l10n::t_args("kit-file-not-opened", &[("path", crate::l10n::Arg::from(shown(&whole.to_string_lossy())))]))
}

/// The part of an address or a path that a notice has room for.
#[cfg(feature = "look")]
fn shown(text: &str) -> String {
    const MOST: usize = 120;
    let mut short: String = text.chars().filter(|c| !c.is_control()).take(MOST).collect();
    if text.chars().nth(MOST).is_some() {
        short.push('\u{2026}');
    }
    short
}

#[cfg(test)]
mod tests {
    use azul_storage::LocalDrive;

    use azul_storage::testing::TempDir;
    use super::*;

    fn put(key: &str, text: &str) -> FileJob {
        FileJob::Put {
            key: key.to_string(),
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn landed(key: &str) -> FileOutcome {
        FileOutcome::Put { key: key.to_string(), result: Ok(()) }
    }

    #[test]
    fn a_close_waits_for_the_writes_on_their_way_and_goes_with_the_last_answer() {
        let mut writes = PendingWrites::default();
        assert_eq!(writes.close_requested(), MainClose::Close, "nothing on its way");
        writes.started();
        writes.started();
        assert_eq!(writes.close_requested(), MainClose::Wait);
        assert_eq!(writes.answered(&[landed("a")]), None, "one batch still on its way");
        assert_eq!(writes.answered(&[landed("b")]), Some(MainClose::Close));
    }

    #[test]
    fn the_batches_on_their_way_are_counted_until_each_is_answered() {
        let mut writes = PendingWrites::default();
        assert_eq!(writes.in_flight(), 0);
        writes.started();
        writes.started();
        assert_eq!(writes.in_flight(), 2);
        writes.answered(&[landed("a")]);
        assert_eq!(writes.in_flight(), 1);
        writes.answered(&[landed("b")]);
        assert_eq!(writes.in_flight(), 0);
        writes.answered(&[landed("c")]);
        assert_eq!(writes.in_flight(), 0, "an answer nobody waited for does not go below zero");
    }

    #[test]
    fn a_write_that_did_not_land_is_said_once_and_the_next_close_passes() {
        let mut writes = PendingWrites::default();
        writes.started();
        let refused = FileOutcome::Put { key: "a".into(), result: Err("disk full".into()) };
        assert_eq!(writes.answered(&[refused]), None, "no close was asked for");
        assert_eq!(writes.failed(), 1);
        assert_eq!(writes.close_requested(), MainClose::Tell);
        assert_eq!(writes.close_requested(), MainClose::Close);
    }

    #[test]
    fn a_picked_file_outside_the_data_tree_is_read_by_name_and_its_folder_gets_no_manifest() {
        let dir = TempDir::new("files-outside");
        let file = dir.path().join("Report 2026.docx");
        std::fs::write(&file, b"PK").expect("the fixture");
        let (folder, job) = outside_read(&file).expect("a file name");
        assert_eq!(folder, dir.path());
        assert_eq!(
            job,
            FileJob::Get {
                key: "Report 2026.docx".to_string()
            }
        );
        let out = run_job(&LocalDrive::without_manifest(&folder), job);
        assert_eq!(
            out,
            FileOutcome::Got {
                key: "Report 2026.docx".to_string(),
                result: Ok(Some(b"PK".to_vec()))
            }
        );
        assert_eq!(read_outside(&file), Ok(b"PK".to_vec()));
        assert!(read_outside(&dir.path().join("missing.md")).is_err());
        assert!(
            !dir.path().join(azul_storage::manifest::MANIFEST_DIR).exists(),
            "reading a picked file left a manifest in the user's folder"
        );
        assert_eq!(outside_read(Path::new("/")), None);
    }

    #[test]
    fn a_written_file_reads_back_and_a_missing_one_is_none() {
        let dir = TempDir::new("files-rw");
        let drive = LocalDrive::new(dir.path());
        let out = run_jobs(
            &drive,
            vec![
                put("calculator/history.jsonl", "{}\n"),
                FileJob::Get {
                    key: "calculator/history.jsonl".to_string(),
                },
                FileJob::Get {
                    key: "calculator/missing.json".to_string(),
                },
            ],
        );
        assert_eq!(out[0].error(), None);
        assert_eq!(
            out[1],
            FileOutcome::Got {
                key: "calculator/history.jsonl".to_string(),
                result: Ok(Some(b"{}\n".to_vec()))
            }
        );
        assert_eq!(
            out[2],
            FileOutcome::Got {
                key: "calculator/missing.json".to_string(),
                result: Ok(None)
            }
        );
        assert!(dir
            .path()
            .join("calculator")
            .join("history.jsonl")
            .is_file());
    }

    #[test]
    fn get_all_reads_every_file_with_the_suffix_in_key_order() {
        let dir = TempDir::new("files-all");
        let drive = LocalDrive::new(dir.path());
        run_jobs(
            &drive,
            vec![
                put("contacts/b.vcf", "B"),
                put("contacts/a.vcf", "A"),
                put("contacts/settings.json", "{}"),
                put("calculator/x.vcf", "not a contact"),
            ],
        );
        let out = run_job(
            &drive,
            FileJob::GetAll {
                prefix: "contacts/".to_string(),
                suffix: ".vcf".to_string(),
            },
        );
        match out {
            FileOutcome::GotAll { files, errors, .. } => {
                assert!(errors.is_empty(), "{errors:?}");
                let keys: Vec<&str> = files.iter().map(|(k, _)| k.as_str()).collect();
                assert_eq!(keys, vec!["contacts/a.vcf", "contacts/b.vcf"]);
                assert_eq!(files[0].1, b"A".to_vec());
            }
            other => panic!("not a GotAll: {other:?}"),
        }
    }

    #[test]
    fn get_all_of_a_folder_that_does_not_exist_yet_is_empty_not_an_error() {
        let dir = TempDir::new("files-empty");
        let drive = LocalDrive::new(dir.path());
        let out = run_job(
            &drive,
            FileJob::GetAll {
                prefix: "contacts/".to_string(),
                suffix: ".vcf".to_string(),
            },
        );
        assert_eq!(
            out,
            FileOutcome::GotAll {
                prefix: "contacts/".to_string(),
                files: Vec::new(),
                errors: Vec::new()
            }
        );
    }

    #[test]
    fn deleting_removes_the_file_and_deleting_twice_is_fine() {
        let dir = TempDir::new("files-delete");
        let drive = LocalDrive::new(dir.path());
        let delete = || FileJob::Delete {
            key: "contacts/a.vcf".to_string(),
        };
        let out = run_jobs(&drive, vec![put("contacts/a.vcf", "A"), delete(), delete()]);
        assert_eq!(out[1].error(), None);
        assert_eq!(out[2].error(), None);
        assert!(!dir.path().join("contacts").join("a.vcf").exists());
    }

    #[test]
    fn a_key_that_leaves_the_root_is_refused_with_a_sentence() {
        let dir = TempDir::new("files-bad");
        let drive = LocalDrive::new(dir.path());
        let out = run_job(&drive, put("../escape.txt", "x"));
        let error = out.error().expect("refused");
        assert!(error.contains("not a valid name"), "{error}");
    }
}
