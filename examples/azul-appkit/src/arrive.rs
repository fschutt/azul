//! A file arrives in an app - dropped on the window, picked in File's "Open", sent by the system
//! ("Open with", "Share to": azul's `set_open_handler`) - and every app asks the same questions
//! before a byte of it becomes a page, a contact or a task: is it a kind of file the app means
//! ([`has_extension`]), is it there and is it a file, is it small enough, are its bytes text
//! ([`decode`])? When the answer is no the reason is one set of words in the user's language
//! ([`Refusal::phrase`]): "a.png is not a text file", "huge.md is too large (9 MiB; the limit is 4
//! MiB)". Nothing is ever cut at the limit: a page, a book of addresses or a task list that
//! silently loses its end is worse than none, so a file over the limit is refused with its size.
//!
//! The numbers are each app's (which extensions, how large a file, how many at once) and are its
//! own constants; the questions and the words are the kit's, so that the apps say the same thing in
//! the same way. Plain Rust, no azul type: its tests run anywhere.

use std::{
    io::{ErrorKind, Read},
    path::Path,
    time::UNIX_EPOCH,
};

use crate::phrase::Phrase;

/// How many leading bytes [`decode`] looks at for a NUL, which no text file holds.
const SNIFF_BYTES: usize = 8 * 1024;

/// Why a file did not become what the app makes of files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// There is no such file (it was moved or deleted since it was named).
    Missing,
    /// It is a folder, or something else that is no file.
    NotAFile,
    /// It is larger than the app's limit: its size (or the limit plus one where the system would
    /// not say) and the limit, in bytes.
    TooLarge { bytes: u64, limit: u64 },
    /// Its bytes are no text (a NUL in the first 8 KiB: an image, an archive).
    NotText,
    /// It could not be read: the system's reason.
    Unreadable(String),
}

impl Refusal {
    /// The words for the user, for the file called `name` (see [`file_label`]): a message of the kit's
    /// resources (`kit-arrive-*`) and its arguments, said when it is shown.
    #[must_use]
    pub fn phrase(&self, name: &str) -> Phrase {
        match self {
            Refusal::Missing => Phrase::new("kit-arrive-missing").arg("name", name),
            Refusal::NotAFile => Phrase::new("kit-arrive-not-a-file").arg("name", name),
            Refusal::TooLarge { bytes, limit } => Phrase::new("kit-arrive-too-large")
                .arg("name", name)
                .arg("size", mebibytes(*bytes))
                .arg("limit", mebibytes(*limit)),
            Refusal::NotText => Phrase::new("kit-arrive-not-text").arg("name", name),
            Refusal::Unreadable(why) => Phrase::new("kit-arrive-unreadable")
                .arg("name", name)
                .arg("why", why.as_str()),
        }
    }
}

/// A text file read: its text and the date the file itself carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    pub text: String,
    /// The file's modification time (Unix seconds), where the system says it.
    pub modified: Option<u64>,
}

/// Whether the file's name ends in one of `extensions` (names without the dot; the case does not
/// matter). A name that is only an extension (`.md`) has none.
#[must_use]
pub fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// The name a notice calls the file by: its last part.
#[must_use]
pub fn file_label(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A size in MiB for a notice: rounded up, never 0.
#[must_use]
pub fn mebibytes(bytes: u64) -> u64 {
    bytes.div_ceil(1024 * 1024).max(1)
}

/// What is wrong with taking `path` as a file of at most `limit` bytes, found before any byte is
/// read; its size when nothing is.
///
/// # Errors
/// [`Refusal::Missing`], [`Refusal::NotAFile`], [`Refusal::TooLarge`] or [`Refusal::Unreadable`].
pub fn check(path: &Path, limit: u64) -> Result<u64, Refusal> {
    let metadata = std::fs::metadata(path).map_err(|e| unreadable(&e))?;
    if !metadata.is_file() {
        return Err(Refusal::NotAFile);
    }
    if metadata.len() > limit {
        return Err(Refusal::TooLarge {
            bytes: metadata.len(),
            limit,
        });
    }
    Ok(metadata.len())
}

/// The text of `bytes`: a byte-order mark dropped, every line end a plain `\n`, a stray invalid
/// byte shown as U+FFFD (the file is only read, never written back). A NUL in the first 8 KiB
/// means the bytes are no text.
///
/// # Errors
/// [`Refusal::NotText`] for bytes that are not text.
pub fn decode(bytes: &[u8]) -> Result<String, Refusal> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes.iter().take(SNIFF_BYTES).any(|&b| b == 0) {
        return Err(Refusal::NotText);
    }
    Ok(String::from_utf8_lossy(bytes).replace("\r\n", "\n").replace('\r', "\n"))
}

/// Reads `path` as text: at most `limit` bytes are read (a file that grows while it is read, or one
/// that claims no size, cannot take more), then decoded ([`decode`]).
///
/// # Errors
/// [`Refusal::Missing`], [`Refusal::NotAFile`], [`Refusal::TooLarge`], [`Refusal::NotText`] or
/// [`Refusal::Unreadable`] with the system's reason.
pub fn read_text(path: &Path, limit: u64) -> Result<FileText, Refusal> {
    let file = std::fs::File::open(path).map_err(|e| unreadable(&e))?;
    let metadata = file.metadata().map_err(|e| unreadable(&e))?;
    if !metadata.is_file() {
        return Err(Refusal::NotAFile);
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| unreadable(&e))?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > limit {
        return Err(Refusal::TooLarge {
            bytes: metadata.len().max(read),
            limit,
        });
    }
    Ok(FileText {
        text: decode(&bytes)?,
        modified,
    })
}

/// The refusal for a failed system call: a missing file is its own reason.
fn unreadable(e: &std::io::Error) -> Refusal {
    match e.kind() {
        ErrorKind::NotFound => Refusal::Missing,
        _ => Refusal::Unreadable(e.to_string()),
    }
}

#[cfg(test)]
#[path = "arrive_test.rs"]
mod arrive_test;
