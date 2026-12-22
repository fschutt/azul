//! The storage jobs. Every file of the library is read and written through
//! an `azul_storage::Drive` - a `LocalDrive` on the user's AzNotes folder
//! today, an `S3Drive` on the user's bucket later, with nothing else
//! changing - and every call blocks, so a job runs on an azul `Thread`
//! (`lib.rs` spawns it) and its [`Outcome`] comes back through the
//! thread's write-back. Nothing here knows azul; the tests run the jobs on
//! a `LocalDrive` in a temporary folder.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use azul_storage::{Drive, DriveError, ObjectInfo};

use crate::model;

/// A file read from the drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    pub key: String,
    pub text: String,
    /// Its modified time, seconds since 1970 (0 when the drive does not say).
    pub modified: u64,
}

/// One kept version of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub key: String,
    /// When it was kept, seconds since 1970.
    pub time: u64,
    /// The words of its text, as far as the history counted them ([`MAX_COUNTED_VERSIONS`]); `None`: not counted.
    pub words: Option<usize>,
}

/// The most versions of one history whose words are counted (the newest ones): each is read once for it. An older version is listed
/// with its date alone.
pub const MAX_COUNTED_VERSIONS: usize = 200;

/// A note to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveJob {
    pub id: String,
    pub key: String,
    pub text: String,
    /// The file as the app last read or wrote it: another text on the drive was written elsewhere and
    /// is kept as a version before it is written over.
    pub base: String,
    /// The note's generation when the text was taken.
    pub generation: u64,
    /// The key it was written under before it moved (deleted after the
    /// write).
    pub old_key: Option<String>,
    /// Its images move with it: `(old prefix, new prefix)`.
    pub move_assets: Option<(String, String)>,
    /// Also write the text as this version.
    pub version: Option<String>,
}

/// One blocking storage task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Every note and every notebook marker.
    Load,
    /// The notes whose file changed since `known` (`(key, modified)`), the
    /// notes that are gone, the markers - edits made outside AzNotes.
    Rescan { known: Vec<(String, u64)> },
    Save(SaveJob),
    /// Removes the keys and everything under the prefixes (a note forever:
    /// its file, its images, its versions).
    Delete {
        id: String,
        keys: Vec<String>,
        prefixes: Vec<String>,
    },
    /// Writes one small text object (a notebook marker, the settings).
    PutText { key: String, text: String },
    /// Moves every object under each `(from prefix, to prefix)` to the same place under the other
    /// (a notebook renamed, or a notebook sent to the Trash): the pages, their images, the markers.
    MoveTrees { moves: Vec<(String, String)> },
    /// The versions of a note, newest first.
    History { id: String },
    /// One version's text.
    Version { id: String, key: String },
    /// Copies files the user dropped into a note's images folder; `at` is
    /// the block the images go after.
    Import {
        id: String,
        prefix: String,
        sources: Vec<PathBuf>,
        at: usize,
    },
    /// The bytes of image objects.
    Images { keys: Vec<String> },
    /// Writes the files that do not exist yet (the sample library), then
    /// loads.
    Seed { files: Vec<(String, String)> },
}

/// What a job answers, on the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Loaded {
        files: Vec<FileText>,
        markers: Vec<String>,
        errors: Vec<String>,
    },
    Rescanned {
        changed: Vec<FileText>,
        removed: Vec<String>,
        markers: Vec<String>,
        errors: Vec<String>,
    },
    Saved {
        id: String,
        key: String,
        text: String,
        generation: u64,
        modified: u64,
        /// The file had a text written elsewhere, which is a version of the note now.
        other_kept: bool,
        /// The file has `text`, whatever failed after it was written (its version, the old file of a move).
        written: bool,
        result: Result<(), String>,
    },
    Deleted {
        id: String,
        result: Result<(), String>,
    },
    /// What a [`Job::MoveTrees`] did: how many objects moved, or why not.
    Moved {
        result: Result<usize, String>,
    },
    Done {
        what: String,
        result: Result<(), String>,
    },
    History {
        id: String,
        versions: Vec<Version>,
        result: Result<(), String>,
    },
    Version {
        id: String,
        key: String,
        result: Result<String, String>,
    },
    Imported {
        id: String,
        at: usize,
        /// `(src relative to the note's folder, alt)` per image.
        images: Vec<(String, String)>,
        errors: Vec<String>,
    },
    Images {
        images: Vec<(String, Vec<u8>)>,
        errors: Vec<String>,
    },
}

/// Every object under `prefix`, all pages.
pub use azul_storage::ops::list_all;

/// The most bytes one note file may hold. A page is kilobytes and a long one a few megabytes; a
/// bigger file is left unread and named, never read into memory.
pub const MAX_NOTE_BYTES: u64 = 8 * 1024 * 1024;

/// The most notes one load reads. The rest stays on the drive, untouched, and the diagnostic says
/// how many were left out.
pub const MAX_NOTES: usize = 20_000;

/// The most problems a load names one by one; the others are counted in one more line.
const MAX_PROBLEMS: usize = 3;

/// `problems` as at most [`MAX_PROBLEMS`] lines and a count of the rest, so that a drive full of
/// unreadable files cannot fill the status line.
#[must_use]
pub fn summarize_problems(mut problems: Vec<String>) -> Vec<String> {
    if problems.len() > MAX_PROBLEMS {
        let more = problems.len() - MAX_PROBLEMS;
        problems.truncate(MAX_PROBLEMS);
        problems.push(format!("and {more} more problems"));
    }
    problems
}

/// The notes a load reads, at most [`MAX_NOTES`], and the diagnostic when some were left out.
fn capped(mut notes: Vec<&ObjectInfo>) -> (Vec<&ObjectInfo>, Option<String>) {
    if notes.len() <= MAX_NOTES {
        return (notes, None);
    }
    let left = notes.len() - MAX_NOTES;
    notes.truncate(MAX_NOTES);
    (notes, Some(format!("{left} notes past the first {MAX_NOTES} were not loaded")))
}

/// The moves a rename of the notebook `from` to `to` makes: its folder, and its twin in the Trash, so
/// that a page that comes back from the Trash finds its notebook under the new name.
#[must_use]
pub fn rename_moves(from: &str, to: &str) -> Vec<(String, String)> {
    let root = model::NOTES_ROOT;
    let trash = model::TRASH;
    vec![
        (format!("{root}{from}/"), format!("{root}{to}/")),
        (format!("{root}{trash}/{from}/"), format!("{root}{trash}/{to}/")),
    ]
}

/// The move that sends the notebook `path` to its place in the Trash (`.trash/<path>`).
#[must_use]
pub fn trash_moves(path: &str) -> Vec<(String, String)> {
    let root = model::NOTES_ROOT;
    vec![(format!("{root}{path}/"), format!("{root}{}/{path}/", model::TRASH))]
}

/// Copies every object under each `from` prefix to the same place under its `to` prefix, then deletes
/// the originals. A copy that fails undoes the copies made so far, so that no page is in two places.
/// Returns how many objects moved.
fn move_trees(drive: &dyn Drive, moves: &[(String, String)]) -> Result<usize, String> {
    let mut made: Vec<String> = Vec::new();
    let mut originals: Vec<String> = Vec::new();
    for (from, to) in moves {
        let objects = list_all(drive, from).map_err(|e| e.to_string())?;
        for info in objects {
            // a folder marker of a bucket is no object to copy; the folders follow their objects
            let Some(rest) = info.key.strip_prefix(from.as_str()).filter(|_| !info.key.ends_with('/')) else {
                continue;
            };
            let key = format!("{to}{rest}");
            if let Err(e) = drive.copy(&info.key, &key) {
                for done in &made {
                    let _ = drive.delete(done);
                }
                return Err(format!("{}: {e}", info.name()));
            }
            made.push(key);
            originals.push(info.key);
        }
    }
    let mut first_error = None;
    for key in &originals {
        if let Err(e) = drive.delete(key) {
            first_error.get_or_insert_with(|| format!("{key}: {e}"));
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(made.len()),
    }
}

fn read_text(drive: &dyn Drive, info: &ObjectInfo) -> Result<FileText, String> {
    if info.size > MAX_NOTE_BYTES {
        return Err(format!(
            "{}: {} MiB is too large, left unread (the limit is {} MiB)",
            info.name(),
            info.size / (1024 * 1024),
            MAX_NOTE_BYTES / (1024 * 1024)
        ));
    }
    drive
        .get(&info.key)
        .map(|bytes| FileText {
            key: info.key.clone(),
            text: String::from_utf8_lossy(&bytes).into_owned(),
            modified: info.modified.unwrap_or(0),
        })
        .map_err(|e| format!("{}: {e}", info.key))
}

/// The note keys and the marker notebooks among `objects`.
fn classify(objects: &[ObjectInfo]) -> (Vec<&ObjectInfo>, Vec<String>) {
    let mut notes = Vec::new();
    let mut markers = Vec::new();
    for info in objects {
        if model::parse_note_key(&info.key).is_some() {
            notes.push(info);
        } else if let Some(notebook) = model::parse_marker_key(&info.key) {
            markers.push(notebook);
        }
    }
    (notes, markers)
}

/// A file name for an imported image: the source's name with anything but
/// letters, digits, `.`, `_` and `-` replaced, prefixed with `n` so two
/// drops of `image.png` do not collide.
#[must_use]
pub fn asset_name(source: &std::path::Path, n: usize) -> String {
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let clean: String = azul_storage::key::safe_file_name(&name)
        .unwrap_or_else(|| String::from("image"))
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' })
        .collect();
    format!("{n}-{clean}")
}

/// Runs `job` against `drive` (blocking: a worker thread's body).
#[must_use]
pub fn run_job(drive: &dyn Drive, job: Job) -> Outcome {
    let err = |e: DriveError| e.to_string();
    match job {
        Job::Load => match list_all(drive, model::NOTES_ROOT) {
            Ok(objects) => {
                let (notes, markers) = classify(&objects);
                let (notes, left_out) = capped(notes);
                let mut files = Vec::new();
                let mut errors = Vec::new();
                for info in notes {
                    match read_text(drive, info) {
                        Ok(file) => files.push(file),
                        Err(e) => errors.push(e),
                    }
                }
                errors.extend(left_out);
                Outcome::Loaded {
                    files,
                    markers,
                    errors: summarize_problems(errors),
                }
            }
            Err(e) => Outcome::Loaded {
                files: Vec::new(),
                markers: Vec::new(),
                errors: vec![format!("The notes folder could not be listed: {e}")],
            },
        },
        Job::Rescan { known } => match list_all(drive, model::NOTES_ROOT) {
            Ok(objects) => {
                let (notes, markers) = classify(&objects);
                let (notes, left_out) = capped(notes);
                let known_at: HashMap<&str, u64> = known.iter().map(|(k, m)| (k.as_str(), *m)).collect();
                let present: HashSet<&str> = notes.iter().map(|i| i.key.as_str()).collect();
                let mut changed = Vec::new();
                let mut errors = Vec::new();
                for info in &notes {
                    if known_at.get(info.key.as_str()).is_some_and(|m| Some(*m) == info.modified) {
                        continue;
                    }
                    match read_text(drive, info) {
                        Ok(file) => changed.push(file),
                        Err(e) => errors.push(e),
                    }
                }
                errors.extend(left_out);
                let errors = summarize_problems(errors);
                let removed = known
                    .iter()
                    .filter(|(k, _)| !present.contains(k.as_str()))
                    .map(|(k, _)| k.clone())
                    .collect();
                Outcome::Rescanned {
                    changed,
                    removed,
                    markers,
                    errors,
                }
            }
            Err(e) => Outcome::Rescanned {
                changed: Vec::new(),
                removed: Vec::new(),
                markers: Vec::new(),
                errors: vec![e.to_string()],
            },
        },
        Job::Save(save) => {
            let result = save_note(drive, &save);
            let other_kept = matches!(result, Ok(true));
            let result = result.map(|_| ());
            let modified = drive.head(&save.key).ok().and_then(|i| i.modified).unwrap_or(0);
            let written = result.is_ok() || drive.get(&save.key).is_ok_and(|bytes| bytes == save.text.as_bytes());
            Outcome::Saved {
                id: save.id,
                key: save.key,
                text: save.text,
                generation: save.generation,
                modified,
                other_kept,
                written,
                result,
            }
        }
        Job::Delete { id, keys, prefixes } => {
            let mut result = Ok(());
            for key in &keys {
                if let Err(e) = drive.delete(key) {
                    result = Err(err(e));
                }
            }
            for prefix in &prefixes {
                match list_all(drive, prefix) {
                    Ok(objects) => {
                        for info in objects {
                            if let Err(e) = drive.delete(&info.key) {
                                result = Err(err(e));
                            }
                        }
                    }
                    Err(e) => result = Err(err(e)),
                }
            }
            Outcome::Deleted { id, result }
        }
        Job::MoveTrees { moves } => Outcome::Moved {
            result: move_trees(drive, &moves),
        },
        Job::PutText { key, text } => Outcome::Done {
            result: drive.put(&key, text.as_bytes()).map_err(err),
            what: key,
        },
        Job::History { id } => match list_all(drive, &model::history_prefix(&id)) {
            Ok(objects) => {
                let mut found: Vec<(String, u64, u64)> = objects
                    .into_iter()
                    .filter_map(|info| model::history_time(&info.key).map(|t| (info.key, t, info.size)))
                    .collect();
                found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
                let versions = found
                    .into_iter()
                    .enumerate()
                    .map(|(place, (key, time, size))| {
                        // the newest versions say their words; a file past the size limit is left unread
                        let words = (place < MAX_COUNTED_VERSIONS && size <= MAX_NOTE_BYTES)
                            .then(|| drive.get(&key).ok())
                            .flatten()
                            .map(|bytes| crate::markdown::body_words(&String::from_utf8_lossy(&bytes)));
                        Version { key, time, words }
                    })
                    .collect();
                Outcome::History {
                    id,
                    versions,
                    result: Ok(()),
                }
            }
            Err(e) => Outcome::History {
                id,
                versions: Vec::new(),
                result: Err(err(e)),
            },
        },
        Job::Version { id, key } => Outcome::Version {
            result: drive
                .get(&key)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .map_err(err),
            id,
            key,
        },
        Job::Import {
            id,
            prefix,
            sources,
            at,
        } => {
            let stamp = azul_storage::time::now_unix();
            let mut images = Vec::new();
            let mut errors = Vec::new();
            for (n, source) in sources.iter().enumerate() {
                let name = asset_name(source, usize::try_from(stamp % 100_000).unwrap_or(0) + n);
                let key = format!("{prefix}{name}");
                match azul_storage::transfer::upload_file(drive, source, &key) {
                    Ok(_) => {
                        let alt = source
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        images.push((relative_src(&key), alt));
                    }
                    Err(e) => errors.push(format!("{}: {e}", source.display())),
                }
            }
            Outcome::Imported {
                id,
                at,
                images,
                errors,
            }
        }
        Job::Images { keys } => {
            let mut images = Vec::new();
            let mut errors = Vec::new();
            for key in keys {
                match drive.get(&key) {
                    Ok(bytes) => images.push((key, bytes)),
                    Err(e) => errors.push(format!("{key}: {e}")),
                }
            }
            Outcome::Images { images, errors }
        }
        Job::Seed { files } => {
            let mut errors = Vec::new();
            for (key, text) in &files {
                match drive.head(key) {
                    Ok(_) => {}
                    Err(DriveError::NotFound { .. }) => {
                        if let Err(e) = drive.put(key, text.as_bytes()) {
                            errors.push(format!("{key}: {e}"));
                        }
                    }
                    Err(e) => errors.push(format!("{key}: {e}")),
                }
            }
            match run_job(drive, Job::Load) {
                Outcome::Loaded {
                    files,
                    markers,
                    errors: more,
                } => {
                    errors.extend(more);
                    Outcome::Loaded {
                        files,
                        markers,
                        errors: summarize_problems(errors),
                    }
                }
                other => other,
            }
        }
    }
}

/// Writes a note: the file, then (when it moved) the old file away and its
/// images along, then its version.
/// Whether a text written elsewhere was kept as a version (see [`SaveJob::base`]).
fn save_note(drive: &dyn Drive, save: &SaveJob) -> Result<bool, String> {
    let other_kept = keep_other_text(drive, save)?;
    drive.put(&save.key, save.text.as_bytes()).map_err(|e| e.to_string())?;
    if let Some(old) = save.old_key.as_deref().filter(|old| *old != save.key) {
        drive.delete(old).map_err(|e| e.to_string())?;
    }
    if let Some((from, to)) = save.move_assets.as_ref().filter(|(f, t)| f != t) {
        let objects = list_all(drive, from).map_err(|e| e.to_string())?;
        for info in objects {
            let rest = &info.key[from.len()..];
            let bytes = drive.get(&info.key).map_err(|e| e.to_string())?;
            drive
                .put(&format!("{to}{rest}"), &bytes)
                .map_err(|e| e.to_string())?;
            drive.delete(&info.key).map_err(|e| e.to_string())?;
        }
    }
    if let Some(version) = &save.version {
        drive.put(version, save.text.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(other_kept)
}

/// Keeps the file on the drive as a version when it is neither what the app last knew nor what it is
/// about to write: another device's (or program's) edit is in the history, not lost.
fn keep_other_text(drive: &dyn Drive, save: &SaveJob) -> Result<bool, String> {
    let at = save.old_key.as_deref().unwrap_or(&save.key);
    let bytes = match drive.get(at) {
        Ok(bytes) => bytes,
        Err(DriveError::NotFound { .. }) => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    // (A file that is not UTF-8 was read with its odd bytes replaced: compared the same way.)
    if bytes == save.text.as_bytes() || String::from_utf8_lossy(&bytes) == save.base {
        return Ok(false);
    }
    let modified = drive.head(at).ok().and_then(|i| i.modified);
    let time = modified.unwrap_or_else(azul_storage::time::now_unix);
    let key = free_version_key(drive, save, time)?;
    drive.put(&key, &bytes).map_err(|e| e.to_string())?;
    Ok(true)
}

/// How many seconds back a free version key is looked for.
const VERSION_KEY_TRIES: u64 = 3600;

/// The key of a version of `time` that no version has and that this save's own version will not take: the
/// stamps count whole seconds, and two texts of one second must both be kept.
fn free_version_key(drive: &dyn Drive, save: &SaveJob, time: u64) -> Result<String, String> {
    for back in 0..VERSION_KEY_TRIES {
        let key = model::history_key(&save.id, time.saturating_sub(back));
        if save.version.as_deref() == Some(key.as_str()) {
            continue;
        }
        match drive.head(&key) {
            Ok(_) => {}
            Err(DriveError::NotFound { .. }) => return Ok(key),
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!("no free version of {}", save.key))
}

/// An image key as the note's Markdown names it: relative to the note's
/// folder (`notes/Work/<id>/assets/a.png` -> `<id>/assets/a.png`).
#[must_use]
pub fn relative_src(key: &str) -> String {
    // The note's folder ends before `<id>/assets/`.
    match key.find("/assets/") {
        Some(at) => {
            let before = &key[..at];
            let id_start = before.rfind('/').map_or(0, |i| i + 1);
            key[id_start..].to_string()
        }
        None => key.to_string(),
    }
}

/// The key of an image `src` of a note in `notebook`; `None` for a URL.
#[must_use]
pub fn image_key(notebook: &str, src: &str) -> Option<String> {
    if src.contains("://") || src.starts_with("data:") || src.starts_with('/') || src.contains("..") {
        return None;
    }
    Some(if notebook.is_empty() {
        format!("{}{src}", model::NOTES_ROOT)
    } else {
        format!("{}{notebook}/{src}", model::NOTES_ROOT)
    })
}

#[cfg(test)]
#[path = "store_conflict_test.rs"]
mod store_conflict_test;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use azul_storage::LocalDrive;

    use super::*;

    /// A fresh folder under the system's temporary folder, removed when
    /// dropped.
    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Temp {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "aznotes-store-{}-{}-{}",
                std::process::id(),
                azul_storage::time::now_unix(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).expect("a temporary folder");
            Temp(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn save(id: &str, key: &str, text: &str) -> Job {
        Job::Save(SaveJob {
            id: id.to_string(),
            key: key.to_string(),
            text: text.to_string(),
            base: String::new(),
            generation: 3,
            old_key: None,
            move_assets: None,
            version: None,
        })
    }

    #[test]
    fn a_saved_note_loads_back_with_its_notebook_marker() {
        let temp = Temp::new();
        let drive = LocalDrive::new(&temp.0);
        let saved = run_job(&drive, save("a", "notes/Work/a.md", "---\ntitle: A\n---\n"));
        assert!(matches!(&saved, Outcome::Saved { result: Ok(()), generation: 3, modified, .. } if *modified > 0));
        assert_eq!(
            run_job(&drive, Job::PutText {
                key: model::marker_key("Archive"),
                text: String::new()
            }),
            Outcome::Done {
                what: "notes/Archive/.notebook".to_string(),
                result: Ok(())
            }
        );
        let Outcome::Loaded { files, markers, errors } = run_job(&drive, Job::Load) else {
            panic!("a load answers Loaded");
        };
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].key, "notes/Work/a.md");
        assert_eq!(markers, vec!["Archive".to_string()]);
    }

    #[test]
    fn a_file_over_the_limit_is_left_unread_and_named_and_the_others_load() {
        let temp = Temp::new();
        let drive = LocalDrive::new(&temp.0);
        let _ = run_job(&drive, save("a", "notes/Work/a.md", "small"));
        let big = vec![b'x'; usize::try_from(MAX_NOTE_BYTES).expect("fits") + 1];
        drive.put("notes/Work/big.md", &big).expect("a big file");
        let Outcome::Loaded { files, errors, .. } = run_job(&drive, Job::Load) else {
            panic!("a load answers Loaded");
        };
        assert_eq!(files.len(), 1, "only the small note is read");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("big.md: 8 MiB is too large"), "{errors:?}");
        assert!(errors[0].ends_with("(the limit is 8 MiB)"), "{errors:?}");
    }

    #[test]
    fn many_problems_are_three_lines_and_a_count() {
        let few = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(summarize_problems(few.clone()), few);
        let many: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        let lines = summarize_problems(many);
        assert_eq!(lines, vec!["p0", "p1", "p2", "and 7 more problems"]);
    }

    #[test]
    fn a_load_reads_at_most_the_most_notes_and_says_how_many_it_left_out() {
        let info = |n: usize| ObjectInfo {
            key: format!("notes/Work/{n}.md"),
            size: 10,
            modified: Some(1),
            etag: None,
        };
        let objects: Vec<ObjectInfo> = (0..MAX_NOTES + 5).map(info).collect();
        let (kept, left_out) = capped(objects.iter().collect());
        assert_eq!(kept.len(), MAX_NOTES);
        assert_eq!(left_out.as_deref(), Some("5 notes past the first 20000 were not loaded"));
        let (kept, left_out) = capped(objects.iter().take(MAX_NOTES).collect());
        assert_eq!((kept.len(), left_out), (MAX_NOTES, None));
    }

    #[test]
    fn a_renamed_notebook_moves_its_pages_images_markers_and_its_trash_twin() {
        let temp = Temp::new();
        let drive = LocalDrive::new(&temp.0);
        let _ = run_job(&drive, save("a", "notes/Work/Offsite/a.md", "one"));
        let _ = run_job(&drive, save("b", "notes/Work2/b.md", "two"));
        let _ = run_job(&drive, save("c", "notes/.trash/Work/c.md", "three"));
        drive.put("notes/Work/Offsite/a/assets/1-x.png", b"png").expect("an image");
        drive.put("notes/Work/Ideas/.notebook", b"").expect("a marker");
        let moved = run_job(&drive, Job::MoveTrees { moves: rename_moves("Work", "Job") });
        assert_eq!(moved, Outcome::Moved { result: Ok(4) });
        for key in [
            "notes/Job/Offsite/a.md",
            "notes/Job/Offsite/a/assets/1-x.png",
            "notes/Job/Ideas/.notebook",
            "notes/.trash/Job/c.md",
            "notes/Work2/b.md",
        ] {
            assert!(drive.head(key).is_ok(), "{key} is there");
        }
        for key in ["notes/Work/Offsite/a.md", "notes/Work/Ideas/.notebook", "notes/.trash/Work/c.md"] {
            assert!(drive.head(key).is_err(), "{key} is gone");
        }
    }

    #[test]
    fn a_notebook_sent_to_the_trash_lands_under_the_trash_and_a_sibling_stays() {
        let temp = Temp::new();
        let drive = LocalDrive::new(&temp.0);
        let _ = run_job(&drive, save("a", "notes/Work/a.md", "one"));
        let _ = run_job(&drive, save("b", "notes/Work/Offsite/b.md", "two"));
        let _ = run_job(&drive, save("c", "notes/Workshop/c.md", "three"));
        let moved = run_job(&drive, Job::MoveTrees { moves: trash_moves("Work") });
        assert_eq!(moved, Outcome::Moved { result: Ok(2) });
        assert!(drive.head("notes/.trash/Work/a.md").is_ok());
        assert!(drive.head("notes/.trash/Work/Offsite/b.md").is_ok());
        assert!(drive.head("notes/Work/a.md").is_err());
        assert!(drive.head("notes/Workshop/c.md").is_ok(), "a notebook that starts with the same letters is not inside");
    }

    #[test]
    fn a_moved_note_leaves_no_old_file_and_takes_its_images_and_a_version() {
        let temp = Temp::new();
        let drive = LocalDrive::new(&temp.0);
        let _ = run_job(&drive, save("a", "notes/Work/a.md", "one"));
        drive.put("notes/Work/a/assets/1-x.png", b"png").expect("an image");
        let moved = run_job(
            &drive,
            Job::Save(SaveJob {
                id: "a".to_string(),
                key: "notes/Home/a.md".to_string(),
                text: "two".to_string(),
                base: "one".to_string(),
                generation: 4,
                old_key: Some("notes/Work/a.md".to_string()),
                move_assets: Some(("notes/Work/a/assets/".to_string(), "notes/Home/a/assets/".to_string())),
                version: Some(model::history_key("a", 1_790_769_600)),
            }),
        );
        assert!(matches!(moved, Outcome::Saved { result: Ok(()), .. }), "{moved:?}");
        assert!(drive.head("notes/Work/a.md").is_err());
        assert_eq!(drive.get("notes/Home/a/assets/1-x.png").expect("moved"), b"png");
        assert!(drive.head("notes/Work/a/assets/1-x.png").is_err());
        let Outcome::History { versions, .. } = run_job(&drive, Job::History { id: "a".to_string() }) else {
            panic!("a history answers History");
        };
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].time, 1_790_769_600);
        assert_eq!(versions[0].words, Some(1), "the one word of the text \"two\" is counted");
        let Outcome::Version { result, .. } = run_job(
            &drive,
            Job::Version {
                id: "a".to_string(),
                key: versions[0].key.clone(),
            },
        ) else {
            panic!("a version answers Version");
        };
        assert_eq!(result, Ok("two".to_string()));
    }

    #[test]
    fn a_rescan_reads_only_changed_files_and_names_the_gone_ones() {
        let temp = Temp::new();
        let drive = LocalDrive::new(&temp.0);
        let _ = run_job(&drive, save("a", "notes/a.md", "a"));
        let _ = run_job(&drive, save("b", "notes/b.md", "b"));
        let modified = |key: &str| drive.head(key).expect("a file").modified.unwrap_or(0);
        let known = vec![
            ("notes/a.md".to_string(), modified("notes/a.md")),
            ("notes/gone.md".to_string(), 1),
        ];
        let Outcome::Rescanned { changed, removed, .. } = run_job(&drive, Job::Rescan { known }) else {
            panic!("a rescan answers Rescanned");
        };
        let keys: Vec<&str> = changed.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, vec!["notes/b.md"], "a.md is unchanged, b.md is new");
        assert_eq!(removed, vec!["notes/gone.md".to_string()]);
    }

    #[test]
    fn seeding_never_overwrites_a_file_and_deleting_takes_the_prefixes() {
        let temp = Temp::new();
        let drive = LocalDrive::new(&temp.0);
        let _ = run_job(&drive, save("a", "notes/a.md", "mine"));
        let seeded = run_job(
            &drive,
            Job::Seed {
                files: vec![
                    ("notes/a.md".to_string(), "sample".to_string()),
                    ("notes/b.md".to_string(), "sample".to_string()),
                ],
            },
        );
        let Outcome::Loaded { files, .. } = seeded else {
            panic!("a seed answers Loaded");
        };
        assert_eq!(files.len(), 2);
        assert_eq!(drive.get("notes/a.md").expect("kept"), b"mine");
        drive.put("notes/.history/a/20260930T120000Z.md", b"v").expect("a version");
        let deleted = run_job(
            &drive,
            Job::Delete {
                id: "a".to_string(),
                keys: vec!["notes/a.md".to_string()],
                prefixes: vec![model::history_prefix("a")],
            },
        );
        assert_eq!(
            deleted,
            Outcome::Deleted {
                id: "a".to_string(),
                result: Ok(())
            }
        );
        assert!(list_all(&drive, &model::history_prefix("a")).expect("a listing").is_empty());
    }

    #[test]
    fn image_sources_are_relative_to_the_notes_folder() {
        assert_eq!(relative_src("notes/Work/abc/assets/1-x.png"), "abc/assets/1-x.png");
        assert_eq!(relative_src("notes/abc/assets/1-x.png"), "abc/assets/1-x.png");
        assert_eq!(image_key("Work", "abc/assets/1-x.png"), Some("notes/Work/abc/assets/1-x.png".to_string()));
        assert_eq!(image_key("", "abc/assets/x.png"), Some("notes/abc/assets/x.png".to_string()));
        assert_eq!(image_key("Work", "https://example.org/x.png"), None);
        assert_eq!(image_key("Work", "../x.png"), None);
        assert_eq!(asset_name(std::path::Path::new("/tmp/My Photo (1).PNG"), 7), "7-My-Photo--1-.PNG");
    }
}
