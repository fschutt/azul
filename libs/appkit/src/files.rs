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

use std::path::{Path, PathBuf};

use azul_pim::{
    shared_files::{self, Base, Checked},
    write_queue::{CloseHold, MainClose, Write},
};
use azul_storage::{key::System, Drive, DriveError};

/// A `file://` URL of a local path, percent-encoded, for the OS to open.
#[must_use]
pub fn file_url(path: &Path) -> String {
    #[cfg(windows)]
    let text = path.to_string_lossy().replace('\\', "/");
    #[cfg(not(windows))]
    let text = path.to_string_lossy().into_owned();
    // `C:/Users/..`: the drive letter and its colon stay as they are.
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

/// What [`open_external`] may hand to the system: a web address (`http:` / `https:`) or a file or
/// folder that exists. Anything else (`javascript:`, `file:` addresses, a made-up path, on Windows
/// a network or device path) is refused with a sentence.
pub fn external_target(target: &str) -> Result<String, String> {
    external_target_on(target, System::here())
}

/// [`external_target`] as `system` reads a path: the same text is judged the same on every host, so
/// the Windows rules are tested on a Mac.
pub(crate) fn external_target_on(target: &str, system: System) -> Result<String, String> {
    let t = target.trim();
    if is_web_address(t) {
        if t.chars().any(char::is_whitespace) {
            return Err(format!("\u{201c}{t}\u{201d} is not a web address."));
        }
        return Ok(t.to_string());
    }
    // The text is judged before the disk is asked: `exists()` of a network path makes Windows connect
    // to it and offer the user's credentials.
    if path_may_be_opened(t, system) && Path::new(t).exists() {
        return Ok(t.to_string());
    }
    Err(format!("\u{201c}{t}\u{201d} cannot be opened."))
}

/// Whether the text `t` may be a file or folder the system is asked to open, before the disk is asked
/// whether it exists. Everywhere: no `:` (it keeps `smb:`, `file:` and `javascript:` out). On
/// Windows a path is also one of the drive (`C:\...`, `C:/...`) or relative: never a network share or
/// a device (`\\server\share`, `//server/share`, `\\?\...`, `\\.\...`, `\??\...`), a stream
/// (`a.txt:s`) or a drive-relative `C:x`. `explorer <path>` runs what it is given, and a share is
/// where an attacker's `x.exe` lives (AZ-W18).
#[must_use]
pub(crate) fn path_may_be_opened(t: &str, system: System) -> bool {
    if t.is_empty() {
        return false;
    }
    if system != System::Windows {
        return !t.contains(':');
    }
    let rest = match t.as_bytes() {
        // `C:\x` and `C:/x`: a drive and a root after it.
        [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic() => &t[2..],
        _ => t,
    };
    // Windows reads both slashes as the separator, mixed too: `/\x` and `\/x` are `\\x` (a share),
    // `/\?\UNC\x` and `\/??/x` the device paths. The text is judged as Windows reads it
    // (X-DELTA-AZDRIVE-FILES-10).
    let windows: String = t.chars().map(|c| if c == '/' { '\\' } else { c }).collect();
    let network_or_device = windows.starts_with("\\\\") || windows.starts_with("\\??\\");
    !network_or_device && !rest.contains(':')
}

/// Whether `target` is a web address (`http:` / `https:`, any case).
fn is_web_address(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Opens a web address in the default browser, or a file / folder in its default app - see
/// [`external_target`] for what is passed on. Returns once the opener started.
///
/// With feature `azul` everything goes through azul's one opener: a web address through
/// `Url::open`, a file or a folder through `Url::open_path` (the target is one argument that no
/// shell parses again, so an `&` in a name stays in it).
pub fn open_external(target: &str) -> Result<(), String> {
    let target = external_target(target)?;
    open_target(&target)
}

/// [`open_external`] after the check: azul's opener.
#[cfg(feature = "azul")]
fn open_target(target: &str) -> Result<(), String> {
    if is_web_address(target) {
        return match azul::url::Url::parse(target).into_result() {
            Ok(url) if url.open() => Ok(()),
            Ok(_) => Err(format!("{target} could not be opened.")),
            Err(e) => Err(format!(
                "{target} is not a web address: {}",
                e.message.as_str()
            )),
        };
    }
    if azul::url::Url::open_path(target) {
        Ok(())
    } else {
        Err(format!("{target} could not be opened."))
    }
}

/// [`open_external`] after the check, without azul (the kit's plain-Rust build): the system's
/// opener, the target as one argument (`open` on macOS, `xdg-open` on Linux and the BSDs;
/// `explorer` for a path and `rundll32 url.dll` for a web address on Windows - never
/// `cmd /C start`, which splits a target at its `&`).
#[cfg(not(feature = "azul"))]
fn open_target(target: &str) -> Result<(), String> {
    let system = System::here();
    let mut command = if system == System::Macos {
        std::process::Command::new("open")
    } else if system == System::Windows && is_web_address(target) {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if system == System::Windows {
        std::process::Command::new("explorer")
    } else {
        std::process::Command::new("xdg-open")
    };
    command
        .arg(target)
        .spawn()
        .map(|_child| ())
        .map_err(|e| format!("{target} could not be opened: {e}"))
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
    #[test]
    fn only_web_addresses_and_existing_paths_are_handed_to_the_system() {
        assert_eq!(external_target(" https://example.org/a?b=1 "), Ok("https://example.org/a?b=1".to_string()));
        assert!(external_target("HTTP://example.org").is_ok());
        assert!(external_target("javascript:alert(1)").is_err());
        assert!(external_target("file:///etc/passwd").is_err());
        assert!(external_target("https://exa mple.org").is_err());
        assert!(external_target("").is_err());
        let dir = TempDir::new("external-target");
        let path = dir.path().display().to_string();
        assert_eq!(external_target(&path), Ok(path.clone()));
        assert!(external_target(&format!("{path}/missing")).is_err());
    }

    /// AZ-W18: Windows accepted ANY existing path, a network share and a device included -
    /// `Path::exists()` of `\\attacker\share\x.exe` makes Windows connect and offer the user's
    /// credentials, and `explorer` then opens it. The text is judged first, for Windows, on any host.
    #[test]
    fn az_w18_a_network_or_device_path_is_never_opened_on_windows_nor_asked_about() {
        for evil in [
            r"\\attacker\share\x.exe",
            "//attacker/share/x.exe",
            r"\\?\C:\Windows\notepad.exe",
            r"\\?\UNC\attacker\share\x.exe",
            r"\\.\pipe\x",
            r"\??\C:\x",
            "/??/C:/x",
            // Windows reads a mixed pair of slashes as the separator too (X-DELTA-AZDRIVE-FILES-10).
            r"/\attacker\share\x.exe",
            r"\/attacker/share/x.exe",
            r"/\?\UNC\attacker\share\x.exe",
            r"\/?/UNC/attacker/share/x.exe",
            r"\/??\GLOBALROOT\x",
            r"/\??/GLOBALROOT/x",
            r"/\.\pipe\x",
            r"C:\docs\a.txt:stream",
            "a.txt:stream",
            "C:x",
            "C:",
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            "",
        ] {
            assert!(!path_may_be_opened(evil, System::Windows), "{evil:?}");
            assert_eq!(
                external_target_on(evil, System::Windows),
                Err(format!("\u{201c}{evil}\u{201d} cannot be opened.")),
                "{evil:?}"
            );
        }
        for fine in [
            r"C:\Users\me\Documents",
            "C:/Users/me/Documents",
            "d:\\data",
            r"docs\report.docx",
            "report.docx",
            "/rooted/on/this/drive",
            r"\rooted\on\this\drive",
        ] {
            assert!(path_may_be_opened(fine, System::Windows), "{fine:?}");
        }
        // Elsewhere nothing changed: no ':' and it exists.
        for fine in ["/etc/hosts", "docs/a.txt", r"a\b"] {
            assert!(path_may_be_opened(fine, System::Linux), "{fine:?}");
            assert!(path_may_be_opened(fine, System::Macos), "{fine:?}");
        }
        for evil in [
            "smb://x/y",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "a:b",
            "",
        ] {
            assert!(!path_may_be_opened(evil, System::Linux), "{evil:?}");
            assert!(!path_may_be_opened(evil, System::Macos), "{evil:?}");
        }
    }

    /// A folder that exists is opened as before (the control of the test above), on this host.
    #[test]
    fn az_w18_an_existing_folder_of_this_system_is_still_opened() {
        let dir = TempDir::new("external-target-here");
        let path = dir.path().display().to_string();
        assert_eq!(external_target_on(&path, System::here()), Ok(path));
    }
}

#[cfg(test)]
mod file_url_tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn a_file_url_percent_encodes_the_path() {
        assert_eq!(
            file_url(Path::new("/tmp/a b/\u{fc}.txt")),
            "file:///tmp/a%20b/%C3%BC.txt"
        );
        assert_eq!(file_url(Path::new("/tmp/x#1.pdf")), "file:///tmp/x%231.pdf");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_url_percent_encodes_the_path() {
        assert_eq!(
            file_url(Path::new("C:\\Users\\a b\\x.pdf")),
            "file:///C:/Users/a%20b/x.pdf"
        );
    }
}
