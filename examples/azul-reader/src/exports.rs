//! The copies AzReader hands to other apps, and the books other apps hand to it.
//!
//! A phone has no save dialog (`FileDialog::save_bytes` answers false there): the PDF of a chapter and the file of a book are written into the app's
//! own folder, `<data root>/exports`, and shared from there (`CallbackInfo::share(ShareRequest::file(path))`); a desktop keeps its save dialog. The folder
//! keeps the last [`KEPT`] copies (the share sheet copies a file for its receiver, and a copy that was sent is no longer needed here).
//!
//! The books come the other way through the open handler (`CallbackInfo::set_open_handler`): the system gives the app a working copy of a file another app
//! opened with it or shared to it. The reader reads the whole file, so [`MAX_BOOK_BYTES`] is the most it takes from one (a diagnostic says it when a file is
//! left out; the 3 MiB of the limits' rows are well under it).

use std::path::{Path, PathBuf};

use azul::dialog::{OpenedItem, OpenedKind};

/// The folder under the data root where a copy waits for the share sheet.
pub const FOLDER: &str = "exports";

/// The copies kept in it: the oldest beyond this many are removed when a new one is written.
pub const KEPT: usize = 12;

/// The most (bytes) the reader takes from one file another app hands it: it reads the whole file into memory.
pub const MAX_BOOK_BYTES: u64 = 100 * 1024 * 1024;

/// The extension of a name is at most this long, letters and digits.
const EXTENSION_MAX: usize = 8;

/// `name` as a file name that stays in the folder: its stem cleaned as a book's title is (`library::safe_file_stem`: no separator, no control
/// character, no leading dot, at most 80 characters), its extension (letters and digits after the last dot) kept.
#[must_use]
pub fn file_name(name: &str) -> String {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension))
            if !extension.is_empty()
                && extension.len() <= EXTENSION_MAX
                && extension.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            (stem, extension)
        }
        _ => (name, ""),
    };
    let stem = crate::library::safe_file_stem(stem);
    if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    }
}

/// Whether a file of `len` bytes is more than the reader takes.
#[must_use]
pub const fn too_large(len: u64) -> bool {
    len > MAX_BOOK_BYTES
}

/// What an open request holds for the library: the paths of its FILES that arrived (each a working copy the system made in the app's folder), and the
/// reason of the first file that did not (its `error`). A link or a text is no book and is left alone; a file with neither a path nor an error is skipped.
#[must_use]
pub fn books_of(items: &[OpenedItem]) -> (Vec<PathBuf>, Option<String>) {
    let mut paths = Vec::new();
    let mut first_error = None;
    for item in items {
        if !matches!(item.kind, OpenedKind::File) {
            continue;
        }
        if let Some(why) = item.error.clone().into_option() {
            first_error.get_or_insert_with(|| why.as_str().to_string());
            continue;
        }
        if let Some(path) = item.path.clone().into_option() {
            paths.push(PathBuf::from(path.as_str()));
        }
    }
    (paths, first_error)
}

/// Whether a copy goes to the share sheet (a window of a phone, where the system can show one) or to the save dialog (every other window: a desktop
/// asks where the copy goes, whatever else it can show). `can_share` alone is no answer: a scripted run records every share, so a desktop host under
/// a scenario can "share" too, and a desktop that has a share service would send "Download" there instead of asking for a place.
#[must_use]
pub const fn by_share_sheet(phone: bool, can_share: bool) -> bool {
    phone && can_share
}

/// Writes `bytes` as the file `name` under `root`/[`FOLDER`] (the folder is made) and removes the oldest copies beyond [`KEPT`]; the path of the copy.
///
/// # Errors
/// The folder or the file could not be written.
pub fn write(root: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let dir = root.join(FOLDER);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(file_name(name));
    std::fs::write(&path, bytes)?;
    prune(&dir, KEPT);
    Ok(path)
}

/// Removes the oldest files of `dir` beyond `kept`, by modification time: what cannot be read or removed stays where it is.
pub fn prune(dir: &Path, kept: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(time) = meta.modified() else {
            continue;
        };
        if meta.is_file() {
            files.push((time, entry.path()));
        }
    }
    files.sort_by_key(|(time, _)| *time);
    let extra = files.len().saturating_sub(kept);
    for (_, path) in files.into_iter().take(extra) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
#[path = "exports_test.rs"]
mod exports_test;
