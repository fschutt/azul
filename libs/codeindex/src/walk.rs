//! The directory walk of a root: every file the index cares about, in parallel, with its size and
//! modification time (the keys of the cache). It skips `target/`, `.git/`, `node_modules/`,
//! `vendor/` (Go: only when asked), hidden directories and files over the size cap. Symbolic
//! links are not followed. The walk is the only place the index lists directories.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::UNIX_EPOCH;

use crate::limits::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Rust,
    Go,
    /// `Cargo.toml`
    CargoToml,
    /// `go.mod`
    GoMod,
    /// `go.work`
    GoWork,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    /// The path below the root, with `/` as the separator.
    pub rel: String,
    pub size: u64,
    /// Nanoseconds since the Unix epoch, 0 when the system does not say.
    pub mtime_ns: u64,
    pub kind: FileKind,
}

/// What the walk cut, as data. The app words it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WalkNote {
    /// A file over the size cap was left out.
    FileTooLarge { rel: String, size: u64, cap: u64 },
    /// The root has more files than the cap; the rest are left out.
    TooManyFiles { cap: u32 },
    /// A path over the length cap was left out.
    PathTooLong { bytes: usize },
    /// A directory could not be read.
    Unreadable { rel: String },
    /// A directory below the depth cap was left out.
    TooDeep { rel: String },
    /// A path that is not UTF-8 was left out.
    NotUtf8,
}

#[derive(Clone, Debug)]
pub struct WalkOpts {
    pub max_file_bytes: u64,
    pub max_files: u32,
    /// Walk into `vendor/` (Go repositories that vendor their modules).
    pub include_vendor: bool,
    pub threads: usize,
}

impl Default for WalkOpts {
    fn default() -> WalkOpts {
        WalkOpts {
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_files: DEFAULT_MAX_FILES_PER_ROOT,
            include_vendor: false,
            threads: 4,
        }
    }
}

pub struct WalkResult {
    /// Sorted by `rel`.
    pub files: Vec<FileEntry>,
    pub notes: Vec<WalkNote>,
}

struct Shared {
    stack: Vec<(PathBuf, String, u32)>,
    active: usize,
}

fn kind_of(name: &str) -> Option<FileKind> {
    match name {
        "Cargo.toml" => return Some(FileKind::CargoToml),
        "go.mod" => return Some(FileKind::GoMod),
        "go.work" => return Some(FileKind::GoWork),
        _ => {}
    }
    if let Some(dot) = name.rfind('.') {
        match &name[dot + 1..] {
            "rs" => return Some(FileKind::Rust),
            "go" => return Some(FileKind::Go),
            _ => {}
        }
    }
    None
}

fn skip_dir(name: &str, include_vendor: bool) -> bool {
    if name.starts_with('.') {
        return true;
    }
    match name {
        "target" | "node_modules" => true,
        "vendor" => !include_vendor,
        _ => false,
    }
}

pub fn mtime_ns(md: &fs::Metadata) -> u64 {
    match md.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos().min(u64::MAX as u128) as u64,
            Err(_) => 0,
        },
        Err(_) => 0,
    }
}

/// Walks `root`. Never fails: what cannot be read is a note.
pub fn walk(root: &Path, opts: &WalkOpts) -> WalkResult {
    let shared = Mutex::new(Shared { stack: vec![(root.to_path_buf(), String::new(), 0)], active: 0 });
    let cv = Condvar::new();
    let results: Mutex<Vec<(Vec<FileEntry>, Vec<WalkNote>)>> = Mutex::new(Vec::new());
    let threads = opts.threads.clamp(1, 64);
    std::thread::scope(|s| {
        for _ in 0..threads {
            let b = std::thread::Builder::new().stack_size(1 << 20);
            let _ = b.spawn_scoped(s, || {
                let mut files: Vec<FileEntry> = Vec::new();
                let mut notes: Vec<WalkNote> = Vec::new();
                loop {
                    let job = {
                        let mut g = match shared.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        loop {
                            if let Some(j) = g.stack.pop() {
                                g.active += 1;
                                break Some(j);
                            }
                            if g.active == 0 {
                                break None;
                            }
                            g = match cv.wait(g) {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                        }
                    };
                    let Some((dir, rel, depth)) = job else { break };
                    let mut subdirs: Vec<(PathBuf, String, u32)> = Vec::new();
                    match fs::read_dir(&dir) {
                        Ok(rd) => {
                            for e in rd.flatten() {
                                let name_os = e.file_name();
                                let Some(name) = name_os.to_str() else {
                                    notes.push(WalkNote::NotUtf8);
                                    continue;
                                };
                                let Ok(ft) = e.file_type() else { continue };
                                if ft.is_dir() {
                                    if skip_dir(name, opts.include_vendor) {
                                        continue;
                                    }
                                    if depth + 1 > MAX_DIR_DEPTH {
                                        notes.push(WalkNote::TooDeep { rel: format!("{}{}", rel, name) });
                                        continue;
                                    }
                                    subdirs.push((e.path(), format!("{}{}/", rel, name), depth + 1));
                                } else if ft.is_file() {
                                    let Some(kind) = kind_of(name) else { continue };
                                    let path = e.path();
                                    if path.as_os_str().len() > DEFAULT_MAX_PATH_BYTES {
                                        notes.push(WalkNote::PathTooLong { bytes: path.as_os_str().len() });
                                        continue;
                                    }
                                    let Ok(md) = e.metadata() else { continue };
                                    let size = md.len();
                                    if size > opts.max_file_bytes {
                                        notes.push(WalkNote::FileTooLarge { rel: format!("{}{}", rel, name), size, cap: opts.max_file_bytes });
                                        continue;
                                    }
                                    files.push(FileEntry { path, rel: format!("{}{}", rel, name), size, mtime_ns: mtime_ns(&md), kind });
                                }
                            }
                        }
                        Err(_) => notes.push(WalkNote::Unreadable { rel: rel.clone() }),
                    }
                    let mut g = match shared.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    g.stack.extend(subdirs);
                    g.active -= 1;
                    cv.notify_all();
                }
                if let Ok(mut r) = results.lock() {
                    r.push((files, notes));
                }
            });
        }
    });
    let mut files = Vec::new();
    let mut notes = Vec::new();
    for (f, n) in results.into_inner().unwrap_or_default() {
        files.extend(f);
        notes.extend(n);
    }
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    if files.len() > opts.max_files as usize {
        files.truncate(opts.max_files as usize);
        notes.push(WalkNote::TooManyFiles { cap: opts.max_files });
    }
    WalkResult { files, notes }
}

#[cfg(test)]
#[path = "walk_test.rs"]
mod tests;
