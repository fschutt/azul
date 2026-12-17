//! The walk of `azproxy package`: the plain files of the folder that holds the site, each under its path from that folder, and the
//! refusals that need only the names (design section 3, checks 10 and 11). The walk follows nothing, so a link, a socket or a name that
//! is not UTF-8 text stops it with the path. It stops at the caps of [`Limits`] and names the setting that raises each one, before
//! it reads a file.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    app::DECLARATION_FILE,
    error::{Kind, Result, SdtError},
    folder::LEFT_OUT,
    limits::{bytes_text, raise_text, Limits},
    path::{check_path, fold, secret_name},
    pattern::Pattern,
    source::{read_plain_file, Content},
};

/// One file the walk found.
#[derive(Clone, Debug)]
pub struct Walked {
    /// The path from the root of the site, starting with `/`.
    pub path: String,
    pub disk: PathBuf,
    /// The length the walk saw: the writer refuses the file when it is another one later.
    pub len: u64,
}

/// The bytes of a [`Walked`] file, read again at the time the writer wants them, and only if the path is still the plain file the walk saw.
#[derive(Clone, Debug)]
pub struct Plain {
    pub disk: PathBuf,
    pub len: u64,
    pub cap: u64,
}

impl Content for Plain {
    fn len(&self) -> Result<u64> {
        Ok(self.len)
    }

    fn read(&self) -> Result<Vec<u8>> {
        read_plain_file(&self.disk, Some(self.len), self.cap)
    }
}

impl Walked {
    /// The content of this file for the writer.
    #[must_use]
    pub fn content(&self, limits: &Limits) -> Plain {
        Plain { disk: self.disk.clone(), len: self.len, cap: limits.entry_bytes }
    }
}

/// The patterns of `[package] exclude`: a path that matches one is left out, and so is everything under a folder that matches one.
#[derive(Clone, Debug, Default)]
pub struct Excludes {
    patterns: Vec<Pattern>,
}

impl Excludes {
    /// Reads the patterns; one without a leading `/` or `*` is a path from the root of the site (`wp-content/uploads/*` is `/wp-content/uploads/*`).
    ///
    /// # Errors
    ///
    /// `sdt-toml-value` for a pattern that cannot be read.
    pub fn new(texts: &[String]) -> Result<Excludes> {
        let mut patterns = Vec::with_capacity(texts.len());
        for text in texts {
            let full = if text.starts_with('/') || text.starts_with('*') { text.clone() } else { format!("/{text}") };
            let pattern = Pattern::parse(&full).map_err(|why| SdtError::input("sdt-toml-value", format!("sdt.toml [package] exclude: {text:?} is no pattern ({why}); examples: \"*.map\", \"/drafts/*\"")))?;
            patterns.push(pattern);
        }
        Ok(Excludes { patterns })
    }

    /// Whether the file at `path` is left out.
    #[must_use]
    pub fn holds_file(&self, path: &str) -> bool {
        self.patterns.iter().any(|pattern| pattern.matches(path).is_some() || (!pattern.has_star() && path.strip_prefix(pattern.text()).is_some_and(|rest| rest.starts_with('/'))))
    }

    /// Whether everything under the folder `dir` is left out (the walk then does not enter it).
    #[must_use]
    pub fn holds_dir(&self, dir: &str) -> bool {
        let inside = format!("{dir}/");
        self.patterns.iter().any(|pattern| pattern.matches(dir).is_some() || (pattern.text().ends_with('*') && pattern.matches(&inside).is_some()))
    }
}

/// What the walk found.
#[derive(Debug)]
pub struct Walk {
    /// Sorted by path.
    pub files: Vec<Walked>,
    pub total: u64,
}

fn name_of(dir: &Path, entry: &fs::DirEntry) -> Result<String> {
    entry.file_name().into_string().map_err(|_| SdtError::input("sdt-folder-name", format!("a name in {} is not UTF-8 text: rename it", dir.display())))
}

/// The plain files under `root`. A file named in `skip_top` that lies directly in `root` is left out (the `sdt.toml` of a folder that is
/// its own root), and so is `.DS_Store` anywhere.
///
/// # Errors
///
/// `sdt-io` when a folder cannot be read, `sdt-folder-link`, `sdt-folder-kind` and `sdt-folder-name` for what the walk refuses,
/// `sdt-too-large` for a cap (the sentence names the setting), `sdt-pack-twin` for two paths that are one name on a disk that folds case,
/// `sdt-reject-path-*` for a path that is not in the form a page holds.
pub fn walk(root: &Path, excludes: &Excludes, skip_top: &[&str], limits: &Limits) -> Result<Walk> {
    let hard = Limits::hard();
    let mut files: Vec<Walked> = Vec::new();
    let mut total: u64 = 0;
    let mut pending: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        let entries = fs::read_dir(&dir).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", dir.display())))?;
        for entry in entries {
            let entry = entry.map_err(|error| SdtError::io(format!("{} cannot be read: {error}", dir.display())))?;
            let name = name_of(&dir, &entry)?;
            let path = format!("{prefix}/{name}");
            let disk = entry.path();
            let meta = fs::symlink_metadata(&disk).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", disk.display())))?;
            let kind = meta.file_type();
            if kind.is_dir() {
                if !excludes.holds_dir(&path) {
                    pending.push((disk, path));
                }
                continue;
            }
            if !kind.is_file() {
                if excludes.holds_file(&path) || excludes.holds_dir(&path) {
                    continue;
                }
                if kind.is_symlink() {
                    return Err(SdtError::input("sdt-folder-link", format!("{} is a link: a page holds files, not links; copy the file in, or leave it out with [package] exclude", disk.display())));
                }
                return Err(SdtError::input("sdt-folder-kind", format!("{} is neither a file nor a folder: leave it out with [package] exclude", disk.display())));
            }
            if LEFT_OUT.contains(&name.as_str()) || (prefix.is_empty() && skip_top.contains(&name.as_str())) || excludes.holds_file(&path) {
                continue;
            }
            if path.len() > limits.path_bytes {
                return Err(SdtError::cap("path-bytes", format!("the path {path} is {} bytes", path.len()), raise_text(limits.path_bytes as u64, path.len() as u64, hard.path_bytes as u64, false), "rename the folder"));
            }
            if files.len() >= limits.entries {
                return Err(SdtError::cap("entries", format!("the folder holds more than {} files", limits.entries), raise_text(limits.entries as u64, files.len() as u64 + 1, hard.entries as u64, false), "leave files out with [package] exclude"));
            }
            if meta.len() > limits.entry_bytes {
                return Err(SdtError::cap("entry-bytes", format!("{path} is {}", bytes_text(meta.len())), raise_text(limits.entry_bytes, meta.len(), hard.entry_bytes, true), "leave it out with [package] exclude"));
            }
            total = total.saturating_add(meta.len());
            if total > limits.unpacked_bytes {
                return Err(SdtError::cap("unpacked-bytes", format!("the files of the folder are more than {} together", bytes_text(limits.unpacked_bytes)), raise_text(limits.unpacked_bytes, total, hard.unpacked_bytes, true), "leave files out with [package] exclude"));
            }
            files.push(Walked { path, disk, len: meta.len() });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut folded: HashMap<String, &str> = HashMap::with_capacity(files.len());
    for file in &files {
        check_path(&file.path, limits.path_bytes).map_err(|error| SdtError { detail: format!("{}: rename the file", error.detail), ..error })?;
        if let Some(first) = folded.insert(fold(&file.path), &file.path) {
            return Err(SdtError::input("sdt-pack-twin", format!("the files {} and {} are one name on a disk that folds case: rename one", &first[1..], &file.path[1..])));
        }
    }
    Ok(Walk { files, total })
}

/// Whether a path that the walk found lies under one of the paths the owner allowed (`/.env` allows that file, `/config/` allows a folder).
#[must_use]
pub fn is_allowed(path: &str, allow: &[String]) -> bool {
    allow.iter().any(|entry| {
        let entry = entry.trim_end_matches('/');
        path == entry || path.strip_prefix(entry).is_some_and(|rest| rest.starts_with('/'))
    })
}

/// The first file whose name looks like a secret and that the owner did not name (design check 11): `.env`, `*.pem`, `id_*`, `.git/`.
///
/// # Errors
///
/// `sdt-secret-name`, with both ways out: leave the file out or name it.
pub fn check_secret_names(files: &[Walked], allow: &[String], label: &dyn Fn(&str) -> String) -> Result<()> {
    let mut hits = files.iter().filter(|file| !is_allowed(&file.path, allow)).filter_map(|file| secret_name(&file.path).map(|pattern| (file, pattern)));
    let Some((file, pattern)) = hits.next() else { return Ok(()) };
    let more = hits.count();
    let also = if more == 0 { String::new() } else { format!(" ({more} more files have such names)") };
    Err(SdtError {
        kind: Kind::SecretName,
        code: "sdt-secret-name",
        rule: 0,
        detail: format!(
            "{} looks like a secret (it matches {pattern}){also}: leave it out with [package] exclude = [\"{}\"], or put it in on purpose with allow = [\"{}\"] in [package] (or --allow {})",
            label(&file.path),
            file.path,
            file.path,
            file.path
        ),
    })
}

/// The declaration file of the old container form at the top of a folder.
///
/// # Errors
///
/// `sdt-pack-folder` when it is there.
pub fn check_old_declaration(folder: &Path, root: &Path) -> Result<()> {
    for dir in [folder, root] {
        let path = dir.join(DECLARATION_FILE);
        if fs::symlink_metadata(&path).is_ok() {
            return Err(SdtError::input(
                "sdt-pack-folder",
                format!("{DECLARATION_FILE} moved into sdt.toml: write [client.app] and [[client.runtimes]] there (azproxy template init az-app shows the shape), and remove {}", path.display()),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "pack_walk_test.rs"]
mod tests;
