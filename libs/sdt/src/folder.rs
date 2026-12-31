//! A folder as the files of a page: every regular file under it, each under its path from the folder
//! (`/index.html`, `/docs/a.css`). This is the one walk that AzDrive (`Package as page`, `/deploy`) and
//! `azproxy package` share, so both make the same page from the same folder.
//!
//! The walk follows nothing: a link, a socket or any file that is not a plain file is refused with its path
//! (a page built from a link could leave the folder). The folder file `.DS_Store` and AppleDouble `._*` sidecars of
//! macOS are left out; they are never part of a page, and neither is the declaration file of an app at the top of
//! the folder ([`DECLARATION_FILE`], read by [`declaration`]). A name that is not UTF-8 is refused. The walk stops
//! at the caps of [`Limits`] (the number of files and the length of a path) and says which one, before it reads any
//! file.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    app::{Declared, DECLARATION_BYTES, DECLARATION_FILE},
    error::{Result, SdtError},
    json,
    limits::Limits,
    source::{read_plain_file, DiskFile},
    writer::Input,
};

/// The file that macOS puts in every folder it has shown; it is not part of a page.
pub static LEFT_OUT: [&str; 1] = [".DS_Store"];

/// Whether `name` is a macOS metadata file (`.DS_Store` or an AppleDouble `._*` sidecar) that is never part of a page.
#[must_use]
pub fn is_left_out(name: &str) -> bool {
    LEFT_OUT.contains(&name) || (name.starts_with("._") && name.len() > 2)
}

fn name_of(path: &Path, entry: &fs::DirEntry) -> Result<String> {
    entry.file_name().into_string().map_err(|_| SdtError::input("sdt-folder-name", format!("a name in {} is not UTF-8 text", path.display())))
}

/// The files of the folder `root`, sorted by path.
///
/// # Errors
///
/// `sdt-io` when a folder cannot be read, `sdt-folder-link` for a link, `sdt-folder-kind` for something that
/// is not a plain file or a folder, `sdt-folder-name` for a name that is not UTF-8, `sdt-too-large` for a cap,
/// `sdt-input-folder` when `root` is not a folder.
pub fn inputs(root: &Path, limits: &Limits) -> Result<Vec<Input>> {
    let meta = fs::symlink_metadata(root).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", root.display())))?;
    if !meta.is_dir() {
        return Err(SdtError::input("sdt-input-folder", format!("{} is not a folder", root.display())));
    }
    let mut found: Vec<Input> = Vec::new();
    let mut pending: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        let entries = fs::read_dir(&dir).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", dir.display())))?;
        for entry in entries {
            let entry = entry.map_err(|error| SdtError::io(format!("{} cannot be read: {error}", dir.display())))?;
            let name = name_of(&dir, &entry)?;
            let path = format!("{prefix}/{name}");
            if path.len() > limits.path_bytes {
                return Err(SdtError::too_large("path-bytes", &format!("the path {path}"), path.len() as u64, limits.path_bytes as u64));
            }
            let disk = entry.path();
            let kind = fs::symlink_metadata(&disk).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", disk.display())))?.file_type();
            if kind.is_symlink() {
                return Err(SdtError::input("sdt-folder-link", format!("{} is a link: a page holds files, not links", disk.display())));
            } else if kind.is_dir() {
                pending.push((disk, path));
            } else if kind.is_file() {
                if is_left_out(&name) || (prefix.is_empty() && name == DECLARATION_FILE) {
                    continue;
                }
                if found.len() >= limits.entries {
                    return Err(SdtError::too_large("entries", "the number of files", found.len() as u64 + 1, limits.entries as u64));
                }
                found.push(Input { path, content: Box::new(DiskFile(disk)) });
            } else {
                return Err(SdtError::input("sdt-folder-kind", format!("{} is neither a file nor a folder", disk.display())));
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// What the folder declares about an app: the members `app`, `runtimes` and `requires` of the file
/// [`DECLARATION_FILE`] at its top (see [`crate::app`]). A folder without the file declares nothing and is a
/// site.
///
/// # Errors
///
/// `sdt-io` when the file cannot be read, `sdt-input-declaration` when it is a link or a folder, is over
/// [`DECLARATION_BYTES`], is no strict JSON, or says something that cannot be built (the sentence names the
/// member).
pub fn declaration(root: &Path) -> Result<Declared> {
    let path = root.join(DECLARATION_FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Declared::default()),
        Err(error) => return Err(SdtError::io(format!("{} cannot be read: {error}", path.display()))),
    };
    let refuse = |detail: String| SdtError::input("sdt-input-declaration", format!("{DECLARATION_FILE}: {detail}"));
    if !meta.is_file() {
        return Err(refuse("it must be a plain file, not a link or a folder".to_string()));
    }
    if meta.len() > DECLARATION_BYTES as u64 {
        return Err(refuse(format!("it is {} bytes, the most is {DECLARATION_BYTES}", meta.len())));
    }
    let bytes = read_plain_file(&path, Some(meta.len()), DECLARATION_BYTES as u64)?;
    let parsed = json::parse(&bytes, DECLARATION_BYTES).map_err(|error| refuse(error.detail))?;
    crate::app::declared_from_json(&parsed).map_err(refuse)
}

#[cfg(test)]
#[path = "folder_test.rs"]
mod tests;
