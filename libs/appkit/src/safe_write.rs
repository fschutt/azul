//! Writing a file without writing over what somebody else put there.
//!
//! The data folder is synced. Between the time an app reads a document and the time it writes it, another device may have written a newer
//! one. [`write_if`] writes only when the file is still the one the app knows ([`Was`]). When it is not, nothing is written, and the app
//! gets the other content back. [`write_new`] is for exports: it never replaces a file and takes the next free name instead.
//!
//! The comparison is by content, so a file that was only copied or touched is still the same file. The last step is the drive's own
//! conditional write (`Drive::put_if`), which closes the gap between the look and the write.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
};

use azul_storage::{Drive, DriveError, Precondition};
use serde::{Deserialize, Serialize};

/// The mark of a file's content (its SHA-256).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Mark(String);

impl Mark {
    /// The mark of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(azul_storage::sigv4::sha256_hex(bytes))
    }
}

/// What the app knows of the file it is about to write.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Was {
    /// The app never saw the file: there should be none.
    #[default]
    Absent,
    /// The file had this content when the app read or wrote it the last time.
    Known(Mark),
}

/// What became of a conditional write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landed {
    /// The file has the new content now. This is its mark.
    Written(Mark),
    /// The file is another one than the app knows, and was not touched. This is what it holds.
    Changed(Vec<u8>),
}

/// How often a write starts over when the file changes under it.
const TRIES: usize = 4;
/// The most names an export tries.
const NAMES: usize = 1_000;

/// Writes `bytes` as `key` when the file there is still what `was` says.
///
/// A file that has the new content already is a success. So is one that is gone: the text of this app is the only one left.
///
/// # Errors
/// The drive's own error. Nothing was written then.
pub fn write_if(drive: &dyn Drive, key: &str, bytes: &[u8], was: &Was) -> Result<Landed, DriveError> {
    let mark = Mark::of(bytes);
    for _ in 0..TRIES {
        // the version first, the content after it: a file that changes between the two does not pass the condition
        let version = match drive.head(key) {
            Ok(info) => Some(info.etag),
            Err(DriveError::NotFound { .. }) => None,
            Err(e) => return Err(e),
        };
        let condition = match version {
            None => Some(Precondition::Absent),
            Some(tag) => {
                let there = match drive.get(key) {
                    Ok(there) => there,
                    Err(DriveError::NotFound { .. }) => continue,
                    Err(e) => return Err(e),
                };
                let here = Mark::of(&there);
                if here == mark {
                    return Ok(Landed::Written(mark));
                }
                if *was != Was::Known(here) {
                    return Ok(Landed::Changed(there));
                }
                tag.map(Precondition::Matches)
            }
        };
        let written = match &condition {
            Some(condition) => match drive.put_if(key, bytes, condition) {
                // a drive that cannot ask: the look a moment ago is what there is
                Err(DriveError::Unsupported(_)) => drive.put(key, bytes),
                other => other.map(|_| ()),
            },
            None => drive.put(key, bytes),
        };
        match written {
            Ok(()) => return Ok(Landed::Written(mark)),
            // changed at this moment: look again
            Err(DriveError::Conflict { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Err(DriveError::Conflict { key: key.to_string() })
}

/// What is known of one file.
#[derive(Debug, Default)]
struct Known {
    was: Was,
    /// The number of the newest write that landed.
    newest: u64,
    /// The file belongs to another device now, and the window's own text is under this key: the writes up to this number go there.
    parted: Option<(String, u64)>,
}

/// What an app last saw of its files, for its storage threads: shared (`Arc`), one for a window. A thread that reads a document to show it
/// says so ([`Seen::saw`]), and a save goes through [`Seen::write`]. A look that shows nothing (a list of titles) must not say so: the window
/// still has the older text.
///
/// Writes of one file wait for each other. Their threads may come in any order, so the window numbers them ([`Seen::number`]) when it sends
/// them: a write that is older than one that landed is not made.
#[derive(Debug, Default)]
pub struct Seen {
    files: Mutex<HashMap<String, Arc<Mutex<Known>>>>,
    last: AtomicU64,
}

impl Seen {
    fn file(&self, key: &str) -> Arc<Mutex<Known>> {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(files.entry(key.to_string()).or_default())
    }

    /// The number of the next write: taken by the window when it sends the text, not by the thread that writes it.
    pub fn number(&self) -> u64 {
        self.last.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// The window shows `bytes`, the content of the file `key`.
    pub fn saw(&self, key: &str, bytes: &[u8]) {
        self.saw_mark(key, Mark::of(bytes));
    }

    /// [`Seen::saw`] for content that a thread read and marked, and that the window shows only now.
    pub fn saw_mark(&self, key: &str, mark: Mark) {
        let file = self.file(key);
        let mut known = file.lock().unwrap_or_else(PoisonError::into_inner);
        known.was = Was::Known(mark);
        // what was sent before is of the text the window had then
        let sent = self.last.load(Ordering::Relaxed);
        if let Some((_, until)) = &mut known.parted {
            *until = (*until).min(sent);
        }
    }

    /// [`Seen::saw`] for a file nothing is known of yet: one the app made itself.
    pub fn made(&self, key: &str, bytes: &[u8]) {
        let file = self.file(key);
        let mut known = file.lock().unwrap_or_else(PoisonError::into_inner);
        if known.was == Was::Absent {
            known.was = Was::Known(Mark::of(bytes));
        }
    }

    /// What is known of the file `key`.
    #[must_use]
    pub fn known(&self, key: &str) -> Was {
        self.file(key).lock().unwrap_or_else(PoisonError::into_inner).was.clone()
    }

    /// The key the window's text went to when the file `key` turned out to be another device's ([`Seen::part`]): the write `number` belongs there
    /// when it was sent before the window showed the other one.
    #[must_use]
    pub fn parted(&self, key: &str, number: u64) -> Option<String> {
        let file = self.file(key);
        let known = file.lock().unwrap_or_else(PoisonError::into_inner);
        known.parted.as_ref().filter(|(_, until)| number <= *until).map(|(own, _)| own.clone())
    }

    /// The window's text of the file `key` is under the key `own` from now on. Said before the text is written there, so that a second write
    /// makes no other copy. Gives the key that was said first when two writes find the same at the same time.
    pub fn part(&self, key: &str, own: &str, number: u64) -> String {
        let file = self.file(key);
        let mut known = file.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((there, _)) = known.parted.as_ref().filter(|(_, until)| number <= *until) {
            return there.clone();
        }
        known.parted = Some((own.to_string(), u64::MAX));
        own.to_string()
    }

    /// Nothing was written under the key [`Seen::part`] gave.
    pub fn not_parted(&self, key: &str) {
        self.file(key).lock().unwrap_or_else(PoisonError::into_inner).parted = None;
    }

    /// [`write_if`] with what is known of the file. `number`: [`Seen::number`] from when the text was sent.
    ///
    /// # Errors
    /// The drive's own error.
    pub fn write(&self, drive: &dyn Drive, key: &str, bytes: &[u8], number: u64) -> Result<Landed, DriveError> {
        let file = self.file(key);
        let mut known = file.lock().unwrap_or_else(PoisonError::into_inner);
        if let (true, Was::Known(mark)) = (number < known.newest, &known.was) {
            // a newer text is in the file already
            return Ok(Landed::Written(mark.clone()));
        }
        let landed = write_if(drive, key, bytes, &known.was)?;
        if let Landed::Written(mark) = &landed {
            known.was = Was::Known(mark.clone());
            known.newest = number;
        }
        Ok(landed)
    }

    /// Whether the file is still what the app knows.
    ///
    /// # Errors
    /// The drive's own error.
    pub fn is_current(&self, drive: &dyn Drive, key: &str) -> Result<bool, DriveError> {
        // while no write of this window is at it
        let file = self.file(key);
        let known = file.lock().unwrap_or_else(PoisonError::into_inner);
        match drive.get(key) {
            Ok(bytes) => Ok(known.was == Was::Known(Mark::of(&bytes))),
            // gone, or never there: nothing would be written over
            Err(DriveError::NotFound { .. }) => Ok(true),
            Err(e) => Err(e),
        }
    }
}

/// Puts the file `key`, which is there and cannot be read, beside its place under a name of its own (`settings.json.damaged-1790000000`): what
/// it holds stays, and its place is free for the next write. Gives the name.
///
/// # Errors
/// The data folder is not on this computer, or the file cannot be renamed. It is where it was then, and must not be written over.
pub fn put_beside(drive: &dyn Drive, key: &str) -> Result<String, DriveError> {
    let path = drive.local_path(key).ok_or_else(|| DriveError::Unsupported(format!("{key}: the data folder is not on this computer")))?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_nanos());
    let aside = azul_storage::durable::set_aside(&path, &now.to_string()).map_err(|e| DriveError::Io(format!("{key}: {e}")))?;
    Ok(aside.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned()))
}

/// `key` with a number: `a/Report.docx` is `a/Report (2).docx`.
fn numbered(key: &str, n: usize) -> String {
    let (folder, name) = key.rsplit_once('/').map_or(("", key), |(f, n)| (f, n));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    let slash = if folder.is_empty() { "" } else { "/" };
    format!("{folder}{slash}{stem} ({n}){ext}")
}

/// Writes `bytes` as `key`, or under the next free name (`Report (2).docx`) when another file has it. A file with the same content is the
/// export already. Gives the key the bytes are under.
///
/// # Errors
/// The drive's own error, or [`DriveError::Conflict`] when all the names are taken. No file was replaced.
pub fn write_new(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<String, DriveError> {
    for n in 1..=NAMES {
        let name = if n == 1 { key.to_string() } else { numbered(key, n) };
        if let Landed::Written(_) = write_if(drive, &name, bytes, &Was::Absent)? {
            return Ok(name);
        }
    }
    Err(DriveError::Conflict { key: key.to_string() })
}

#[cfg(test)]
#[path = "safe_write_test.rs"]
mod safe_write_test;
