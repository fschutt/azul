//! What arrives in AzNotes from outside, and what becomes of it: a text file dropped on the window,
//! picked in File's "Open a file" and (once the engine's open handler, `set_open_handler`, is on
//! master) the files the system sends to the app - "Open with", "Share to". ONE rule serves every
//! way in: a text file becomes a page of the shown notebook (`jobs::open_text_files`).
//!
//! The questions every app asks of an arriving file - the extension, whether it is there, how
//! large, whether its bytes are text, and the words for a refusal - are azul-appkit's
//! (`azul_appkit::arrive`); this module holds AzNotes' own part: which files are meant
//! ([`is_text_file`], [`TEXT_EXTENSIONS`]), the numbers ([`MAX_FILE_BYTES`], [`MAX_FILES`]) and what
//! a text file makes of a page ([`read_page`], [`lines_as_paragraphs`]). It names no azul type, so
//! its tests run anywhere. The page itself is `Note::arrived`.
//!
//! The document types the app will declare for the system (`[[app.documents]]` of scripts/demo_apps.toml,
//! in the commit that wires the open handler) are the ones of [`TEXT_EXTENSIONS`]: Markdown (`md`,
//! `markdown`) and plain text (`txt`).

use std::path::Path;

use azul_appkit::arrive::{has_extension, read_text, Refusal};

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
    has_extension(path, &TEXT_EXTENSIONS)
}

/// Whether the file is plain text (its lines are the structure) rather than Markdown.
#[must_use]
pub(crate) fn is_plain(path: &Path) -> bool {
    has_extension(path, &["txt"])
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

/// Reads `path` as a page: at most [`MAX_FILE_BYTES`] are read, decoded, and for a plain text file
/// turned into paragraphs.
///
/// # Errors
/// The kit's [`Refusal`]: missing, not a file, too large, not text, or unreadable with the system's
/// reason.
pub(crate) fn read_page(path: &Path) -> Result<Page, Refusal> {
    let read = read_text(path, MAX_FILE_BYTES)?;
    let markdown = if is_plain(path) { lines_as_paragraphs(&read.text) } else { read.text };
    Ok(Page {
        markdown,
        modified: read.modified,
    })
}

/// A text another app shared to AzNotes ("Share to", a browser's selection or a link) as a page: like a text file, each line is its own
/// paragraph. At most [`MAX_FILE_BYTES`] of it; a longer text is refused with its size, never cut.
///
/// # Errors
/// [`Refusal::TooLarge`] for a text over the limit.
pub(crate) fn shared_text_page(text: &str) -> Result<Page, Refusal> {
    let bytes = u64::try_from(text.len()).unwrap_or(u64::MAX);
    if bytes > MAX_FILE_BYTES {
        return Err(Refusal::TooLarge {
            bytes,
            limit: MAX_FILE_BYTES,
        });
    }
    Ok(Page {
        markdown: lines_as_paragraphs(text),
        modified: None,
    })
}

#[cfg(test)]
#[path = "arrive_test.rs"]
mod arrive_test;
