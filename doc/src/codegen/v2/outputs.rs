//! What a `codegen` run writes.
//!
//! A file is written only when its content differs from the file that is there: the modification time of a file that did not
//! change stays, so cargo rebuilds only what includes a file that changed (`dll/build.rs` and `azul-dll` read `dll_api_internal.rs`,
//! `dll_api_external.rs` and `reexports.rs`). Every file of a run goes through a [`StepWriter`], which keeps the path, size and SHA-256
//! of what it wrote and the lines of the log, and the run writes the list as `outputs.json` next to the files.
//!
//! A full run leaves the folder with exactly its files: a file of an earlier run that this run did not write is removed
//! ([`remove_stale`]), as the replacement of the whole folder did before.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::inputs::{sha256_hex, INPUTS_FILE, KEY_FILE};

/// The list of the files a full run wrote, with size and SHA-256, next to the files.
pub const OUTPUTS_FILE: &str = "outputs.json";

/// One file of the output tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputFile {
    /// The path relative to the output folder, with `/` between the parts.
    pub path: String,
    /// The size in bytes.
    pub bytes: u64,
    /// The SHA-256 as 64 lower-case hex digits.
    pub sha256: String,
}

/// The files that describe the tree and are not part of it: they stay when the stale files go.
fn is_control_file(rel: &str) -> bool {
    rel == KEY_FILE || rel == INPUTS_FILE || rel == OUTPUTS_FILE
}

/// What one step wrote: written through [`StepWriter::write`], reported by the scheduler.
#[derive(Debug, Default)]
pub struct StepWriter {
    dir: PathBuf,
    /// The lines of the log of the step, in the order they were made.
    pub lines: Vec<String>,
    files: Vec<OutputFile>,
    changed: usize,
    write_time: Duration,
    hash_time: Duration,
}

/// The totals of a [`StepWriter`], once the step is over.
#[derive(Debug, Default)]
pub struct WriterTotals {
    pub files: Vec<OutputFile>,
    /// How many of the files were written because they differed from the file that was there (or were not there).
    pub changed: usize,
    /// The time spent in the file system calls that wrote.
    pub write_time: Duration,
    /// The time spent hashing what was written.
    pub hash_time: Duration,
    pub lines: Vec<String>,
}

impl StepWriter {
    /// A writer into the folder `dir`.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), ..Self::default() }
    }

    /// Writes `content` to `rel` below the folder, when the file there differs, and logs the line `[OK] Generated <path> (<n> bytes)`.
    ///
    /// # Errors
    ///
    /// A path that leaves the folder, or the sentence that names the file and the reason it was not written.
    pub fn write(&mut self, rel: &str, content: &[u8]) -> Result<()> {
        let full = self.write_silent(rel, content)?;
        self.lines.push(format!("[OK] Generated {} ({} bytes)", full.display(), content.len()));
        Ok(())
    }

    /// [`Self::write`] without the line of the log, for a step that says more about its file than the size. Returns the path written.
    ///
    /// # Errors
    ///
    /// As [`Self::write`].
    pub fn write_silent(&mut self, rel: &str, content: &[u8]) -> Result<PathBuf> {
        let full = checked_join(&self.dir, rel)?;

        let started = Instant::now();
        let sha256 = sha256_hex(content);
        self.hash_time += started.elapsed();

        let started = Instant::now();
        let changed = write_if_changed(&full, content).with_context(|| format!("cannot write {}", full.display()))?;
        self.write_time += started.elapsed();

        self.changed += usize::from(changed);
        // a path written twice by one step keeps its last content, as the second write replaced the first
        self.files.retain(|file| file.path != rel);
        self.files.push(OutputFile { path: rel.to_string(), bytes: content.len() as u64, sha256 });
        Ok(full)
    }

    /// [`Self::write`] for text.
    ///
    /// # Errors
    ///
    /// As [`Self::write`].
    pub fn write_text(&mut self, rel: &str, content: &str) -> Result<()> {
        self.write(rel, content.as_bytes())
    }

    /// Adds a line to the log of the step that no file belongs to.
    pub fn note(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    /// Splits the output of a multi-file generator and writes each file under `base` (a path relative to the folder). Each section
    /// is introduced by a line `<file_marker><relative path><end_marker>` (e.g. `// ==FILE: src/foo.go ==`). Content before the
    /// first marker is ignored: generators put the first marker at the very top. Empty sections are written as empty files.
    ///
    /// # Errors
    ///
    /// Output without a single section, or as [`Self::write`].
    pub fn write_multifile(&mut self, combined: &str, file_marker: &str, end_marker: &str, base: &str) -> Result<()> {
        let mut current: Option<String> = None;
        let mut buffer = String::new();
        let mut wrote_any = false;
        for line in combined.lines() {
            if let Some(rest) = line.trim_start().strip_prefix(file_marker) {
                if let Some(path) = current.take() {
                    self.write_text(&format!("{base}/{path}"), &std::mem::take(&mut buffer))?;
                    wrote_any = true;
                }
                let path = match rest.rsplit_once(end_marker) {
                    Some((p, _)) => p.trim().to_string(),
                    None => rest.trim().to_string(),
                };
                current = Some(path);
            } else if current.is_some() {
                buffer.push_str(line);
                buffer.push('\n');
            }
        }
        if let Some(path) = current {
            self.write_text(&format!("{base}/{path}"), &buffer)?;
            wrote_any = true;
        }
        if !wrote_any {
            anyhow::bail!("multifile output had no sections (expected lines starting with {file_marker:?})");
        }
        Ok(())
    }

    /// What the step wrote.
    #[must_use]
    pub fn finish(self) -> WriterTotals {
        WriterTotals {
            files: self.files,
            changed: self.changed,
            write_time: self.write_time,
            hash_time: self.hash_time,
            lines: self.lines,
        }
    }
}

/// `dir` and the `/`-separated `rel`, refusing a path that is absolute or has a `..` in it: a generator names the files it writes and
/// a name must stay below the folder.
fn checked_join(dir: &Path, rel: &str) -> Result<PathBuf> {
    if rel.starts_with('/') || rel.starts_with('\\') {
        anyhow::bail!("the output path `{rel}` leaves the output folder");
    }
    let mut full = dir.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        let mut components = Path::new(part).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(_)), None) => full.push(part),
            _ => anyhow::bail!("the output path `{rel}` leaves the output folder"),
        }
    }
    if full == dir {
        anyhow::bail!("the output path `{rel}` names no file");
    }
    Ok(full)
}

/// Writes `content` to `path` unless the file there already holds exactly these bytes. Returns whether it wrote.
///
/// # Errors
///
/// The error of the file system when the folder or the file cannot be made.
pub fn write_if_changed(path: &Path, content: &[u8]) -> std::io::Result<bool> {
    if let Ok(meta) = fs::metadata(path) {
        if meta.is_file() && meta.len() == content.len() as u64 && fs::read(path).is_ok_and(|old| old == content) {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(true)
}

/// Removes the files of `dir` outside `written` (control files stay) and the folders that this leaves empty: a full run leaves the
/// folder with exactly its files, as the replacement of the whole folder did. Returns how many files went.
///
/// # Errors
///
/// The sentence of the file system when a file or a folder cannot be removed.
pub fn remove_stale(dir: &Path, written: &BTreeSet<String>) -> Result<usize> {
    sweep(dir, dir, written)
}

fn sweep(root: &Path, folder: &Path, written: &BTreeSet<String>) -> Result<usize> {
    let mut removed = 0usize;
    let Ok(entries) = fs::read_dir(folder) else {
        return Ok(0);
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            removed += sweep(root, &path, written)?;
            // the folder is gone when nothing is left in it
            if fs::read_dir(&path).is_ok_and(|mut left| left.next().is_none()) {
                fs::remove_dir(&path).with_context(|| format!("cannot remove {}", path.display()))?;
            }
        } else {
            let rel = path
                .strip_prefix(root)
                .map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
                .unwrap_or_default();
            if !written.contains(&rel) && !is_control_file(&rel) {
                fs::remove_file(&path).with_context(|| format!("cannot remove {}", path.display()))?;
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// The text of `outputs.json`: the key of the run and every file with its size and hash, in the order of the paths.
///
/// # Errors
///
/// The serializer's error, which a list of strings and numbers does not raise.
pub fn outputs_json(key: &str, files: &[OutputFile]) -> Result<String> {
    #[derive(Serialize)]
    struct Document<'a> {
        format: u32,
        key: &'a str,
        files: &'a [OutputFile],
    }
    let mut text = serde_json::to_string_pretty(&Document { format: 1, key, files })?;
    text.push('\n');
    Ok(text)
}

/// The list of an earlier full run in `dir`, with the key it ends in: `None` when `dir` holds none (or one that cannot be read).
#[must_use]
pub fn read_outputs(dir: &Path) -> Option<(String, Vec<OutputFile>)> {
    #[derive(Deserialize)]
    struct Document {
        key: String,
        files: Vec<OutputFile>,
    }
    let text = fs::read_to_string(dir.join(OUTPUTS_FILE)).ok()?;
    let document: Document = serde_json::from_str(&text).ok()?;
    Some((document.key, document.files))
}

/// Whether `dir` holds the finished output of the run with `key`: the key file says so and every file the list names is there with
/// its size. The size is the check here; `outputs.json` holds the hash of each file.
#[must_use]
pub fn is_up_to_date(dir: &Path, key: &str) -> Option<Vec<OutputFile>> {
    let stored = fs::read_to_string(dir.join(KEY_FILE)).ok()?;
    if stored.trim() != key {
        return None;
    }
    let (listed_key, files) = read_outputs(dir)?;
    if listed_key != key || !dir.join(INPUTS_FILE).is_file() {
        return None;
    }
    let all_there = files.iter().all(|file| {
        checked_join(dir, &file.path)
            .ok()
            .and_then(|path| fs::metadata(path).ok())
            .is_some_and(|meta| meta.is_file() && meta.len() == file.bytes)
    });
    all_there.then_some(files)
}

#[cfg(test)]
#[path = "outputs_test.rs"]
mod tests;
