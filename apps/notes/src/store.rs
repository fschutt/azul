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

use azul_storage::{BatchDelete, Drive, DriveError, ObjectInfo, Precondition};

use crate::{markdown, model};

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
    /// Writes the note file `key` again, whose text is `base`: `text` is the same page and says from which text it was made. A file with
    /// another text stays as it is.
    Mark { id: String, key: String, base: String, text: String },
    /// Removes the keys and everything under the prefixes (a note forever:
    /// its file, its images, its versions).
    Delete {
        id: String,
        keys: Vec<String>,
        prefixes: Vec<String>,
    },
    /// Puts `text` into the history of the page `id`, as its version of `time`.
    KeepVersion { id: String, time: u64, text: String },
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

/// What became of a file that was to say from which text it was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marking {
    Written,
    /// Another device wrote the file, or deleted it: it is to be read.
    ChangedElsewhere,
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
        /// The texts written elsewhere that the save found in the place of the one it knew. Each is a version of the note now.
        elsewhere: Vec<String>,
        /// The file has `text`, whatever failed after it was written (its version, the old file of a move).
        written: bool,
        result: Result<(), String>,
    },
    /// What a [`Job::Mark`] did; `modified`: the date of the file with `text`.
    Marked {
        id: String,
        text: String,
        modified: u64,
        result: Result<Marking, String>,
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
    let mut made: Vec<(String, String)> = Vec::new();
    let mut originals: Vec<(String, String, Option<String>)> = Vec::new();
    for (from, to) in moves {
        let objects = list_all(drive, from).map_err(|e| e.to_string())?;
        for info in objects {
            // a folder marker of a bucket is no object to copy; the folders follow their objects
            let Some(rest) = info.key.strip_prefix(from.as_str()).filter(|_| !info.key.ends_with('/')) else {
                continue;
            };
            let key = format!("{to}{rest}");
            let source = info.key.clone();
            match copy_there(drive, &info.key, &key) {
                Ok(tag) => originals.push((info.key, key.clone(), tag)),
                Err(e) => {
                    // Only while its original is there: another device that moves the notebook to the same
                    // name may be done with that one, and the copy is the page then.
                    for (from, done) in &made {
                        if drive.head(from).is_ok() {
                            let _ = drive.delete(done);
                        }
                    }
                    return Err(format!("{}: {e}", info.name()));
                }
            }
            made.push((source, key));
        }
    }
    let mut first_error = None;
    for (from, to, tag) in originals {
        if let Err(e) = delete_copied(drive, &from, &to, tag) {
            first_error.get_or_insert_with(|| format!("{from}: {e}"));
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(made.len()),
    }
}

/// Copies the object `from` to `to`, and says which version of it (its tag) was there before. A page that is
/// at `to` already with another text (another device moved the notebook too) becomes a version of it.
fn copy_there(drive: &dyn Drive, from: &str, to: &str) -> Result<Option<String>, String> {
    let tag = drive.head(from).map_err(|e| e.to_string())?.etag;
    if let (Some((_, id)), Ok(there)) = (model::parse_note_key(to), drive.get(to)) {
        if drive.get(from).is_ok_and(|mine| mine != there) {
            put_version(drive, &id, azul_storage::time::now_unix(), &there)?;
        }
    }
    drive.copy(from, to).map_err(|e| e.to_string())?;
    Ok(tag)
}

/// Deletes the object `from` that was copied to `to` in the version `tag`. When another device wrote it
/// since, what it wrote is copied first.
fn delete_copied(drive: &dyn Drive, from: &str, to: &str, mut tag: Option<String>) -> Result<(), String> {
    for _ in 0..ROUNDS {
        let done = match &tag {
            Some(tag) => drive.delete_many(&[BatchDelete::new(from).of_version(tag)]).pop().unwrap_or(Ok(())),
            None => drive.delete(from),
        };
        match done {
            Ok(()) | Err(DriveError::NotFound { .. }) => return Ok(()),
            Err(DriveError::Conflict { .. }) => tag = copy_there(drive, from, to)?,
            Err(DriveError::Unsupported(_)) => tag = None,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!("{from} keeps changing"))
}

/// One file for each page: of two (a page moved here and edited there) the newer one is the page, and the
/// texts of the others are returned, to be versions of it.
#[must_use]
pub fn one_file_per_page(mut files: Vec<FileText>) -> (Vec<FileText>, Vec<FileText>) {
    files.sort_by(|a, b| (b.modified, &b.key).cmp(&(a.modified, &a.key)));
    let mut seen = HashSet::new();
    let (mut pages, others): (Vec<FileText>, Vec<FileText>) = files
        .into_iter()
        .partition(|f| model::parse_note_key(&f.key).is_none_or(|(_, id)| seen.insert(id)));
    pages.sort_by(|a, b| a.key.cmp(&b.key));
    (pages, others)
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
            // Not one file where there were pages: the folder is away (a disk, a share). The window keeps
            // what it has.
            Ok(objects) if objects.is_empty() && !known.is_empty() => Outcome::Rescanned {
                changed: Vec::new(),
                removed: Vec::new(),
                markers: Vec::new(),
                errors: Vec::new(),
            },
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
            let save = with_new_mark(drive, save);
            let result = save_note(drive, &save);
            let (elsewhere, result) = match result {
                Ok(elsewhere) => (elsewhere, Ok(())),
                Err(e) => (Vec::new(), Err(e)),
            };
            let modified = drive.head(&save.key).ok().and_then(|i| i.modified).unwrap_or(0);
            let written = result.is_ok() || drive.get(&save.key).is_ok_and(|bytes| bytes == save.text.as_bytes());
            Outcome::Saved {
                id: save.id,
                key: save.key,
                text: save.text,
                generation: save.generation,
                modified,
                elsewhere,
                written,
                result,
            }
        }
        Job::Mark { id, key, base, text } => {
            let result = mark(drive, &key, &base, text.as_bytes()).map_err(|e| e.to_string());
            let modified = drive.head(&key).ok().and_then(|i| i.modified).unwrap_or(0);
            Outcome::Marked { id, text, modified, result }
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
        Job::KeepVersion { id, time, text } => Outcome::Done {
            result: put_version(drive, &id, time, text.as_bytes()),
            what: id,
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

/// Another device opened the page to others, and its file, which has the text of `base`, says only that: what is written now was made from the
/// same text, and says so, too. (Unless it was written together here: it says from which text.)
fn with_new_mark(drive: &dyn Drive, save: SaveJob) -> SaveJob {
    if save.old_key.as_ref().is_some_and(|old| *old != save.key) {
        return save;
    }
    // (A file that cannot be read is an error of the save itself.)
    let there = drive.get(&save.key).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
    match markdown::new_mark(&save.base, &there) {
        Some(mark) if markdown::mark_in(&save.text) == markdown::mark_in(&save.base) => {
            SaveJob { text: markdown::with_mark(&save.text, mark), base: there, ..save }
        }
        Some(_) => SaveJob { base: there, ..save },
        None => save,
    }
}

/// How often a save starts over because the file changed under it.
const ROUNDS: usize = 16;

/// Writes a note: the file, then (when it moved) the old file away and its
/// images along, then its version.
/// The texts written elsewhere that were kept as versions (see [`SaveJob::base`]).
fn save_note(drive: &dyn Drive, save: &SaveJob) -> Result<Vec<String>, String> {
    let text = save.text.as_bytes();
    let old = save.old_key.as_deref().filter(|old| *old != save.key);
    // A page that moves has no file at its new place, unless another device moved it there too.
    let base = old.is_none().then_some(save.base.as_str());
    let mut elsewhere = Vec::new();
    let mut written = false;
    for _ in 0..ROUNDS {
        if replace(drive, &save.key, base, &save.id, Some(text), &mut elsewhere)? {
            written = true;
            break;
        }
    }
    if !written {
        return Err(format!("{} keeps changing", save.key));
    }
    if let Some(old) = old {
        let mut gone = false;
        for _ in 0..ROUNDS {
            if replace(drive, old, Some(&save.base), &save.id, None, &mut elsewhere)? {
                gone = true;
                break;
            }
        }
        if !gone {
            return Err(format!("{old} keeps changing"));
        }
        if let Some((from, to)) = &save.move_assets {
            for info in list_all(drive, from).map_err(|e| e.to_string())? {
                let Some(rest) = info.key.strip_prefix(from.as_str()) else {
                    continue;
                };
                drive
                    .copy(&info.key, &format!("{to}{rest}"))
                    .and_then(|()| drive.delete(&info.key))
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    if let Some(version) = &save.version {
        let time = model::history_time(version).ok_or_else(|| format!("{version} names no version"))?;
        put_version(drive, &save.id, time, text)?;
    }
    Ok(elsewhere)
}

/// Writes `text` to the note file `key` if that has the text `base`.
fn mark(drive: &dyn Drive, key: &str, base: &str, text: &[u8]) -> Result<Marking, DriveError> {
    let there = drive.head(key).and_then(|info| Ok((drive.get(key)?, info.etag)));
    let (bytes, tag) = match there {
        Ok(there) => there,
        Err(DriveError::NotFound { .. }) => return Ok(Marking::ChangedElsewhere),
        Err(e) => return Err(e),
    };
    if String::from_utf8_lossy(&bytes) != base {
        return Ok(Marking::ChangedElsewhere);
    }
    let written = match tag {
        Some(tag) => drive.put_if(key, text, &Precondition::Matches(tag)).map(|_| ()),
        None => drive.put(key, text),
    };
    match written {
        Ok(()) => Ok(Marking::Written),
        Err(DriveError::Conflict { .. } | DriveError::NotFound { .. }) => Ok(Marking::ChangedElsewhere),
        // A drive that cannot ask: written as a save is.
        Err(DriveError::Unsupported(_)) => drive.put(key, text).map(|()| Marking::Written),
        Err(e) => Err(e),
    }
}

/// Writes `text` to the note file `key` (`None`: deletes it), in one step that holds only for the
/// version looked at; `false`: another one landed meanwhile, look again. The file as it was becomes a
/// version of the note when it is neither `base` (what the app last knew) nor `text`: another device's
/// (or program's) edit is in the history, not lost.
fn replace(
    drive: &dyn Drive,
    key: &str,
    base: Option<&str>,
    id: &str,
    text: Option<&[u8]>,
    elsewhere: &mut Vec<String>,
) -> Result<bool, String> {
    let err = |e: DriveError| e.to_string();
    let info = match drive.head(key) {
        Ok(info) => Some(info),
        Err(DriveError::NotFound { .. }) => None,
        Err(e) => return Err(err(e)),
    };
    let there = match info.as_ref().map(|_| drive.get(key)) {
        None => None,
        Some(Ok(bytes)) => Some(bytes),
        Some(Err(DriveError::NotFound { .. })) => return Ok(false),
        Some(Err(e)) => return Err(err(e)),
    };
    if let Some(bytes) = &there {
        // (A file that is not UTF-8 was read with its odd bytes replaced: compared the same way.)
        let known = base.is_some_and(|base| String::from_utf8_lossy(bytes) == base);
        if !known && Some(bytes.as_slice()) != text {
            let time = info.as_ref().and_then(|i| i.modified).unwrap_or_else(azul_storage::time::now_unix);
            put_version(drive, id, time, bytes)?;
            elsewhere.push(String::from_utf8_lossy(bytes).into_owned());
        }
    }
    let tag = info.and_then(|i| i.etag);
    let outcome = match (text, &there, &tag) {
        (Some(text), Some(bytes), _) if text == bytes.as_slice() => return Ok(true),
        (Some(text), None, _) => drive.put_if(key, text, &Precondition::Absent).map(|_| ()),
        (Some(text), Some(_), Some(tag)) => {
            drive.put_if(key, text, &Precondition::Matches(tag.clone())).map(|_| ())
        }
        (Some(text), Some(_), None) => drive.put(key, text),
        (None, None, _) => return Ok(true),
        (None, Some(_), Some(tag)) => drive
            .delete_many(&[BatchDelete::new(key).of_version(tag)])
            .pop()
            .unwrap_or(Ok(())),
        (None, Some(_), None) => drive.delete(key),
    };
    match outcome {
        Ok(()) => Ok(true),
        Err(DriveError::Conflict { .. } | DriveError::NotFound { .. }) => Ok(false),
        // A drive that cannot ask: written as before.
        Err(DriveError::Unsupported(_)) => match text {
            Some(text) => drive.put(key, text).map(|()| true).map_err(err),
            None => drive.delete(key).map(|()| true).map_err(err),
        },
        Err(e) => Err(err(e)),
    }
}

/// Keeps `text` as a version of the note `id` at `time`, or the next free second: two texts of one
/// second are two versions.
fn put_version(drive: &dyn Drive, id: &str, time: u64, text: &[u8]) -> Result<(), String> {
    for at in time..time + 3600 {
        let key = model::history_key(id, at);
        match drive.get(&key) {
            Ok(there) if there == text => return Ok(()),
            Ok(_) => {}
            Err(DriveError::NotFound { .. }) => return drive.put(&key, text).map_err(|e| e.to_string()),
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!("the note {id} has too many versions of one hour"))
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
