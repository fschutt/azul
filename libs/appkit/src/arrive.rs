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
//! the same way. Plain Rust, no azul type: its tests run anywhere - except [`opened`], the one
//! function that reads the engine's open request (feature `azul`) and hands it on as plain data
//! ([`Opened`]: files, texts, links, and the files that did not arrive with their reasons).

use std::{
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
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
    let (bytes, metadata) = read_whole(path, limit)?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    Ok(FileText {
        text: decode(&bytes)?,
        modified,
    })
}

/// Reads `path` as it is: the picture or the template that a person picked, which can be any file of
/// the disk. At most `limit` bytes are read, as [`read_text`] does.
///
/// # Errors
/// [`Refusal::Missing`], [`Refusal::NotAFile`], [`Refusal::TooLarge`] or [`Refusal::Unreadable`]
/// with the system's reason.
pub fn read_bytes(path: &Path, limit: u64) -> Result<Vec<u8>, Refusal> {
    read_whole(path, limit).map(|(bytes, _)| bytes)
}

/// The bytes of `path`, at most `limit`, and what the system says of the file. A file that says it is
/// larger is refused before it is read.
fn read_whole(path: &Path, limit: u64) -> Result<(Vec<u8>, std::fs::Metadata), Refusal> {
    let file = std::fs::File::open(path).map_err(|e| unreadable(&e))?;
    let metadata = file.metadata().map_err(|e| unreadable(&e))?;
    if !metadata.is_file() {
        return Err(Refusal::NotAFile);
    }
    if metadata.len() > limit {
        return Err(Refusal::TooLarge {
            bytes: metadata.len(),
            limit,
        });
    }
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
    Ok((bytes, metadata))
}

/// The refusal for a failed system call: a missing file is its own reason.
fn unreadable(e: &std::io::Error) -> Refusal {
    match e.kind() {
        ErrorKind::NotFound => Refusal::Missing,
        _ => Refusal::Unreadable(e.to_string()),
    }
}

// ==== What the system asked the app to open ====

/// What kind of thing the system handed over (the engine's `OpenedKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// A file: [`Item::path`] is its working copy in the app's own folder.
    File,
    /// A link (`mailto:`, `geo:` or any scheme the app declared): [`Item::text`] is the URL.
    Link,
    /// A text shared to the app: [`Item::text`] is the text.
    Text,
}

/// One thing the system handed over, as plain data (what the engine's `OpenedItem` says of it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: ItemKind,
    /// A file: the name the sender's file manager shows; empty for a link and a text.
    pub name: String,
    /// A file: the working copy, which `std::fs` opens; none where the engine could not make one ([`Item::error`] says why).
    pub path: Option<PathBuf>,
    /// A link: the URL. A text: the text. A file: empty.
    pub text: String,
    /// Why a file has no working copy (too large for a copy, the provider could not be read, the name was refused).
    pub error: Option<String>,
}

/// What a request to open something comes to for an app: the working copies of its files, its texts and its links, and the files that did
/// not arrive with the reason of each. The app decides which of them it means (its extensions, its limits) and what a text or a link is
/// to it; nothing is dropped without a word: a file that did not arrive is in [`Opened::failed`], what the engine left out beyond its limit
/// in [`Opened::skipped`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Opened {
    /// The working copies of the files, in the order the system gave them.
    pub files: Vec<PathBuf>,
    /// The texts shared to the app, in order.
    pub texts: Vec<String>,
    /// The links, in order.
    pub links: Vec<String>,
    /// The files that did not arrive: the name the sender gave and why.
    pub failed: Vec<(String, Refusal)>,
    /// How many items the engine left out beyond its limit (64 in a request); 0 for nearly every request.
    pub skipped: u32,
    /// The request is what started the app (the window is not up yet or just came up).
    pub launched_app: bool,
}

impl Opened {
    /// Sorts `items` by kind: a file with a working copy is a file, one without is a failure with the engine's reason (or
    /// [`Refusal::Missing`] where it gave none).
    #[must_use]
    pub fn from_items(items: &[Item], skipped: u32, launched_app: bool) -> Self {
        let mut out = Self {
            skipped,
            launched_app,
            ..Self::default()
        };
        for item in items {
            match item.kind {
                ItemKind::File => match (&item.path, &item.error) {
                    (Some(path), _) => out.files.push(path.clone()),
                    (None, Some(why)) if !why.trim().is_empty() => {
                        out.failed.push((item.name.clone(), Refusal::Unreadable(why.clone())));
                    }
                    (None, _) => out.failed.push((item.name.clone(), Refusal::Missing)),
                },
                ItemKind::Link => out.links.push(item.text.clone()),
                ItemKind::Text => out.texts.push(item.text.clone()),
            }
        }
        out
    }

    /// Whether there is nothing to act on or to say: no file, text, link, failure or left-out item.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.texts.is_empty()
            && self.links.is_empty()
            && self.failed.is_empty()
            && self.skipped == 0
    }

    /// The words for the files that did not arrive, one per file, for the status line.
    #[must_use]
    pub fn failures(&self) -> Vec<Phrase> {
        self.failed
            .iter()
            .map(|(name, refusal)| refusal.phrase(if name.is_empty() { "?" } else { name.as_str() }))
            .collect()
    }
}

/// What the system asks the app to open, read inside the app's open handler (`CallbackInfo::set_open_handler`); empty in any other
/// callback and where there is no request.
#[cfg(feature = "azul")]
#[must_use]
pub fn opened(info: &azul::callbacks::CallbackInfo) -> Opened {
    use azul::dialog::OpenedKind;

    let Some(request) = info.get_open_request().into_option() else {
        return Opened::default();
    };
    let items: Vec<Item> = request
        .items
        .as_ref()
        .iter()
        .map(|item| Item {
            kind: match item.kind {
                OpenedKind::File => ItemKind::File,
                OpenedKind::Url => ItemKind::Link,
                OpenedKind::Text => ItemKind::Text,
            },
            name: item.name.as_str().to_string(),
            path: item.path.clone().into_option().map(|p| PathBuf::from(p.as_str())),
            text: item.text.as_str().to_string(),
            error: item.error.clone().into_option().map(|e| e.as_str().to_string()),
        })
        .collect();
    Opened::from_items(&items, request.skipped, request.launched_app)
}

#[cfg(test)]
#[path = "arrive_test.rs"]
mod arrive_test;
