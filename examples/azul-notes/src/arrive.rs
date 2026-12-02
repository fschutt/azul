//! What arrives in AzNotes from outside, and what becomes of it: a text file dropped on the window,
//! picked in File's "Open a file", and (once the engine's open handler, `set_open_handler`, is on
//! master) the files the system sends to the app - "Open with", "Share to". ONE rule serves every
//! way in: a text file becomes a page of the shown notebook (`jobs::open_text_files`).
//!
//! This module is the plain part of that rule and names no azul type, so its tests run anywhere:
//! which files are meant ([`is_text_file`]), how many at once ([`MAX_FILES`]), how large
//! ([`MAX_FILE_BYTES`]), what their bytes make of them ([`decode`], [`lines_as_paragraphs`]) and the
//! reason a refused file is named by ([`Refusal`]). The page itself is `Note::arrived`.
//!
//! The document types the app will declare for the system (`[[app.documents]]` of scripts/demo_apps.toml,
//! in the commit that wires the open handler) are the ones of [`TEXT_EXTENSIONS`]: Markdown (`md`,
//! `markdown`) and plain text (`txt`).

use std::{io::Read, path::Path, time::UNIX_EPOCH};

/// The most bytes of one file that becomes a page. A page is some kilobytes and a whole book 1 to 2
/// MiB of text, so a larger file is no note: it is refused with the reason, never cut (a page that
/// silently loses its end is worse than no page).
pub(crate) const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// The most files one arrival turns into pages (a drop of a whole folder of text files); the rest
/// is named in the notice.
pub(crate) const MAX_FILES: usize = 50;

/// The names (without the dot) of the files AzNotes reads as pages: the document types it
/// declares.
pub(crate) static TEXT_EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];

/// How many leading bytes are looked at for a NUL, which no text file holds.
const SNIFF_BYTES: usize = 8 * 1024;

/// Why a file did not become a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The file is larger than [`MAX_FILE_BYTES`] (`bytes` is its size, or the limit plus one where
    /// the system would not say).
    TooLarge { bytes: u64 },
    /// Its bytes are no text (a NUL in the first 8 KiB: an image, an archive).
    NotText,
    /// The file could not be read: the system's reason.
    Unreadable(String),
}

/// A file read as a page: its Markdown and the date the file itself carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    pub markdown: String,
    /// The file's modification time (Unix seconds), where the system says it.
    pub modified: Option<u64>,
}

/// Whether the file's name says it is one AzNotes reads (the case of the extension does not
/// matter).
#[must_use]
pub(crate) fn is_text_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| TEXT_EXTENSIONS.iter().any(|t| t.eq_ignore_ascii_case(e)))
}

/// Whether the file is plain text (its lines are the structure) rather than Markdown.
#[must_use]
pub(crate) fn is_plain(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
}

/// The name a notice calls the file by.
#[must_use]
pub(crate) fn file_label(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// The text of `bytes`: a byte-order mark dropped, every line end a plain `\n`, a stray invalid
/// byte shown as U+FFFD (the file is only read, never written back). A NUL in the first 8 KiB
/// means the bytes are no text.
///
/// # Errors
/// [`Refusal::NotText`] for bytes that are not text.
pub(crate) fn decode(bytes: &[u8]) -> Result<String, Refusal> {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes.iter().take(SNIFF_BYTES).any(|&b| b == 0) {
        return Err(Refusal::NotText);
    }
    Ok(String::from_utf8_lossy(bytes).replace("\r\n", "\n").replace('\r', "\n"))
}

/// The Markdown a plain text file is read as: each line its own paragraph. Markdown would join the
/// lines of a paragraph into one, and "milk" over "eggs" is a list, not a sentence; blank lines
/// only separate and are dropped.
#[must_use]
pub(crate) fn lines_as_paragraphs(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8 + 1);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(line);
    }
    out.push('\n');
    out
}

/// Reads `path` as a page: at most [`MAX_FILE_BYTES`] are read (a file that grows while it is read,
/// or one that claims no size, cannot take more), decoded, and for a plain text file turned into
/// paragraphs.
///
/// # Errors
/// [`Refusal::TooLarge`], [`Refusal::NotText`], or [`Refusal::Unreadable`] with the system's reason.
pub(crate) fn read_page(path: &Path) -> Result<Page, Refusal> {
    let unreadable = |e: std::io::Error| Refusal::Unreadable(e.to_string());
    let file = std::fs::File::open(path).map_err(unreadable)?;
    let metadata = file.metadata().map_err(unreadable)?;
    if metadata.is_dir() {
        return Err(Refusal::Unreadable("is a folder".to_string()));
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(unreadable)?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > MAX_FILE_BYTES {
        return Err(Refusal::TooLarge {
            bytes: metadata.len().max(read),
        });
    }
    let text = decode(&bytes)?;
    let markdown = if is_plain(path) { lines_as_paragraphs(&text) } else { text };
    Ok(Page { markdown, modified })
}

/// A size in MiB for a notice: rounded up, never 0.
#[must_use]
pub(crate) fn mebibytes(bytes: u64) -> u64 {
    bytes.div_ceil(1024 * 1024).max(1)
}

#[cfg(test)]
#[path = "arrive_test.rs"]
mod arrive_test;
