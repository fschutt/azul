//! A compiled module of the tool store that stays what the store gave. Stock Wasmer replaces a compiled module it cannot load, for
//! example one made for a CPU that has more than this one, with a compile of its own, and does not say so (run 49296382484). For the
//! engine inside AzCI that must not touch the stored file, so the file of the store is never the file the engine works on:
//!
//! * the stored file stays in the folder of the store, read-only, under its digest;
//! * the engine gets a hard link to it, or a copy where a link is not possible, as its file in its own cache;
//! * a replacement by the engine (a new file under the same name) leaves the stored file as it is, and a write into the file itself
//!   is refused by the read-only mode;
//! * after the run the stored file is checked against its size and time, and against its digest when either differs, and the
//!   replacement is said.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::replicate;

/// A stored compiled module that an engine was given.
#[derive(Clone, Debug)]
pub struct Kept {
    /// What the line of the log calls it (the name of the program or of its atom).
    label: String,
    /// The file of the store, `blobs/sha384-<hex>`.
    stored: PathBuf,
    /// The file the engine works on.
    used: PathBuf,
    /// `sha384:<hex>`, from the name of the stored file.
    digest: String,
    size: u64,
    modified: Option<SystemTime>,
    /// The engine's file is a hard link to the stored one. A copy cannot be told from a replacement.
    linked: bool,
}

/// The digest a stored file is named by: `sha384-<hex>` is `sha384:<hex>`. `None` for another name.
fn digest_of_name(stored: &Path) -> Option<String> {
    let name = stored.file_name()?.to_str()?;
    let hex = name.strip_prefix("sha384-")?;
    (hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("sha384:{hex}"))
}

/// Gives the engine the stored file `stored` as `to`. A file that is at `to` stays, and no record of it is kept (`None`).
pub fn place_kept(stored: &Path, to: &Path, label: &str) -> Result<Option<Kept>, String> {
    if to.exists() {
        return Ok(None);
    }
    let digest = digest_of_name(stored).ok_or_else(|| format!("{}: a stored compiled module is named by its sha384", stored.display()))?;
    let failed = |e: std::io::Error| format!("{}: {e}", to.display());
    fs::create_dir_all(to.parent().ok_or("no folder")?).map_err(failed)?;
    // nobody writes into the stored file from here on
    let mut mode = fs::metadata(stored).map_err(|e| format!("{}: {e}", stored.display()))?.permissions();
    mode.set_readonly(true);
    fs::set_permissions(stored, mode).map_err(|e| format!("{}: {e}", stored.display()))?;
    let part = to.with_extension(format!("bin.{}.part", std::process::id()));
    let _ = fs::remove_file(&part);
    let linked = fs::hard_link(stored, &part).is_ok();
    if !linked {
        fs::copy(stored, &part).map_err(failed)?;
    }
    fs::rename(&part, to).map_err(failed)?;
    let found = fs::metadata(stored).map_err(|e| format!("{}: {e}", stored.display()))?;
    Ok(Some(Kept {
        label: label.to_string(),
        stored: stored.to_path_buf(),
        used: to.to_path_buf(),
        digest,
        size: found.len(),
        modified: found.modified().ok(),
        linked,
    }))
}

/// Whether two files are one file on the disk.
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Whether two files hold the same bytes: the answer on a disk that lacks an identity per file.
#[cfg(any(not(unix), test))]
fn same_bytes(a: &Path, b: &Path) -> bool {
    let sizes = (fs::metadata(a).map(|m| m.len()), fs::metadata(b).map(|m| m.len()));
    match sizes {
        (Ok(one), Ok(other)) if one == other => match (replicate::sha384_of(a), replicate::sha384_of(b)) {
            (Ok(one), Ok(other)) => one == other,
            _ => false,
        },
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(a: &Path, b: &Path) -> bool {
    same_bytes(a, b)
}

impl Kept {
    /// The lines to say after a run, none when the file is as it was given. The stored file is never changed here.
    pub fn check(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let as_given = fs::metadata(&self.stored).is_ok_and(|m| m.len() == self.size && m.modified().ok() == self.modified);
        if !as_given {
            match replicate::sha384_of(&self.stored) {
                Ok(found) if found == self.digest => {}
                Ok(found) => lines.push(format!(
                    "{}: the stored compiled module {} was changed, it has {} now: delete it so that the store gives it again",
                    self.label,
                    self.stored.display(),
                    found.chars().take(19).collect::<String>()
                )),
                Err(why) => lines.push(format!("{}: the stored compiled module cannot be read any more: {why}", self.label)),
            }
        }
        if self.linked && !same_file(&self.stored, &self.used) {
            lines.push(format!(
                "{}: the engine replaced the compiled module of the store with one of its own; the stored file {} is as it was",
                self.label,
                self.stored.display()
            ));
        }
        lines
    }
}

#[cfg(test)]
#[path = "artifact_guard_test.rs"]
mod tests;
