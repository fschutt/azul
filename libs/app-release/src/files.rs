//! The hash of a file, and the record of the files of an installed version. Going back to a version checks it against its record: it has
//! not been through the chain since it was installed.
//!
//! ```text
//! azlin-app-files 1
//! file <SHA-384> x AzWriter-linux
//! file <SHA-384> - share/metainfo/io.azlin.docs.metainfo.xml
//! ```

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use azul_crypto::hash::{HashRole, Hasher};

use crate::{
    package::plain_path,
    refusal::{refuse, Refusal, Why},
    text::{self, Lines},
};

const KIND: &str = "azlin-app-files";

/// One block of a file.
const BLOCK: usize = 256 * 1024;

/// The SHA-384 and the size of what `source` gives.
///
/// # Errors
///
/// The error of a read.
pub fn sha384_of(mut source: impl std::io::Read) -> std::io::Result<([u8; 48], u64)> {
    let mut hasher = Hasher::for_role(HashRole::Content);
    let mut block = vec![0u8; BLOCK];
    let mut size = 0u64;
    loop {
        let read = match source.read(&mut block) {
            Ok(0) => break,
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&block[..read]);
        size += read as u64;
    }
    let hash = hasher
        .finalize()
        .bytes
        .try_into()
        .map_err(|_| std::io::Error::other("the hash of a file is no SHA-384"))?;
    Ok((hash, size))
}

/// The SHA-384 and the size of the file `path`.
///
/// # Errors
///
/// [`Why::Damaged`] when it cannot be read.
pub fn sha384_of_file(path: &Path) -> Result<([u8; 48], u64), Refusal> {
    std::fs::File::open(path)
        .and_then(sha384_of)
        .map_err(|e| Refusal::disk(path, &e, Why::Damaged))
}

/// One file of a version.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    /// Relative to the folder of the version, with `/`.
    pub path: String,
    pub sha384: [u8; 48],
    /// Whether it is a program.
    pub runs: bool,
}

/// The name of the record in the folder of a version.
pub const FILE: &str = "files.sha384";

/// The text of the record.
#[must_use]
pub fn record(entries: &[Entry]) -> String {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort();
    let mut out = format!("{KIND} 1\n");
    for e in sorted {
        out.push_str(&format!(
            "file {} {} {}\n",
            text::hex(&e.sha384),
            if e.runs { "x" } else { "-" },
            e.path
        ));
    }
    out
}

/// Reads [`record`].
///
/// # Errors
///
/// [`Why::Changed`]: it is not the record that was written.
pub fn read_record(text: &str) -> Result<Vec<Entry>, Refusal> {
    let changed = |why: String| Refusal::new(Why::Changed, why);
    let mut lines = Lines::open(text, KIND).map_err(|e| changed(e.detail))?;
    let mut entries = Vec::new();
    while let Some(line) = lines.take_if("file") {
        let mut words = line.splitn(3, ' ');
        let sha384 = words.next().and_then(text::sha384_from_hex);
        let runs = words.next().and_then(|w| match w {
            "x" => Some(true),
            "-" => Some(false),
            _ => None,
        });
        let path = words.next().filter(|p| plain_path(p).is_some());
        let (Some(sha384), Some(runs), Some(path)) = (sha384, runs, path) else {
            return Err(changed(format!("a line of the record is none: {line:?}")));
        };
        entries.push(Entry {
            path: path.to_string(),
            sha384,
            runs,
        });
    }
    lines.end().map_err(|e| changed(e.detail))?;
    if entries.is_empty() {
        return Err(changed("the record names no file".to_string()));
    }
    Ok(entries)
}

/// Whether every file of `entries` is in `folder` as it was installed. Files that were added do not count.
///
/// # Errors
///
/// [`Why::Changed`] naming the first file that is not.
pub fn check(folder: &Path, entries: &[Entry]) -> Result<(), Refusal> {
    for e in entries {
        let path: PathBuf = folder.join(&e.path);
        let is_file = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
        let same = is_file
            && std::fs::File::open(&path)
                .and_then(|f| sha384_of(f.take(crate::list::FILE_MAX)))
                .is_ok_and(|(hash, _)| hash == e.sha384);
        if !same {
            return refuse(
                Why::Changed,
                format!("{} is not the file that was installed", path.display()),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
