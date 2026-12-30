//! The files of a repository, walked once with caps (DESIGN 2.1). Nothing in the repository is run: the walk lists names and sizes,
//! and the readers take the bytes of one file at a time, up to a cap.
//!
//! A link is never followed (it could point out of the repository); `.git` at any depth and `.azproxy` at the top are not part of the
//! site. What is left out is listed with the reason, so the report can name it.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use crate::{source::open_plain_file, text::visible_line};

/// The caps of one walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalkLimits {
    /// The most files listed; the walk stops there and says so.
    pub max_files: usize,
    /// The most folders listed; the walk stops there and says so.
    pub max_folders: usize,
    /// The most bytes a reader takes of one file.
    pub max_file_bytes: u64,
    /// The deepest folder.
    pub max_depth: usize,
    /// Folders of these names are not entered, at any depth.
    pub not_entered: &'static [&'static str],
}

pub const DEFAULT_WALK: WalkLimits = WalkLimits { max_files: 50_000, max_folders: 50_000, max_file_bytes: 16 * 1024 * 1024, max_depth: 40, not_entered: &[] };
pub const HARD_WALK: WalkLimits = WalkLimits { max_files: 500_000, max_folders: 500_000, max_file_bytes: 256 * 1024 * 1024, max_depth: 128, not_entered: &[] };
/// The look at a folder that says what it is ([`crate::recognise`]): the packages of a tool and what lies deep are no sign, and they are most
/// of the files.
pub const LOOK_WALK: WalkLimits = WalkLimits { max_files: 50_000, max_folders: 50_000, max_file_bytes: 16 * 1024 * 1024, max_depth: 4, not_entered: &["node_modules", "vendor", "bower_components", "__pycache__", "venv", ".venv", ".cache", "target"] };

impl Default for WalkLimits {
    fn default() -> WalkLimits {
        DEFAULT_WALK
    }
}

impl WalkLimits {
    /// The same caps, each at most its hard cap and at least 1.
    #[must_use]
    pub fn capped(self) -> WalkLimits {
        WalkLimits {
            max_files: self.max_files.clamp(1, HARD_WALK.max_files),
            max_folders: self.max_folders.clamp(1, HARD_WALK.max_folders),
            max_file_bytes: self.max_file_bytes.clamp(1, HARD_WALK.max_file_bytes),
            max_depth: self.max_depth.clamp(1, HARD_WALK.max_depth),
            not_entered: self.not_entered,
        }
    }
}

/// The folder that holds what `azproxy package` writes; never part of the site.
pub const OUT_DIR: &str = ".azproxy";

/// One file: its path from the root, with `/`, and its size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walked {
    pub path: String,
    pub size: u64,
}

/// The files of a repository.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub root: PathBuf,
    /// Sorted by path.
    pub files: Vec<Walked>,
    /// What was left out, and why.
    pub skipped: Vec<(String, &'static str)>,
    /// The walk stopped at `max_files` or `max_folders`. The files of the named folder come first, before those of any folder in it.
    pub capped: bool,
    pub max_file_bytes: u64,
}

/// Walks `root`.
///
/// # Errors
///
/// The error of the disk for a folder that cannot be read.
pub fn walk(root: &Path, limits: WalkLimits) -> io::Result<Tree> {
    let limits = limits.capped();
    let mut tree = Tree { root: root.to_path_buf(), max_file_bytes: limits.max_file_bytes, ..Tree::default() };
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
    let mut folders = 0;
    'walk: while let Some((dir, prefix, depth)) = stack.pop() {
        if folders >= limits.max_folders {
            tree.capped = true;
            break;
        }
        folders += 1;
        let mut names: Vec<(String, fs::FileType, u64)> = Vec::new();
        for item in fs::read_dir(&dir)? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                tree.skipped.push((visible_line(&format!("{prefix}{}", item.file_name().to_string_lossy())), "a name that is not UTF-8"));
                continue;
            };
            let kind = item.file_type()?;
            let size = if kind.is_file() { item.metadata()?.len() } else { 0 };
            names.push((name, kind, size));
        }
        names.sort_by(|a, b| a.0.cmp(&b.0));
        let mut dirs = Vec::new();
        for (name, kind, size) in names {
            let path = format!("{prefix}{name}");
            // No page has such a name, and it would come out on a terminal or in a list as something else.
            if name.contains(char::is_control) {
                tree.skipped.push((visible_line(&path), "a control character in the name"));
                continue;
            }
            if kind.is_symlink() {
                tree.skipped.push((path, "a link (never followed)"));
            } else if kind.is_dir() {
                if name == ".git" || (depth == 0 && name == OUT_DIR) {
                    if depth > 0 {
                        tree.skipped.push((path, "a repository of its own: not packaged, and its history was not read"));
                    }
                    continue;
                }
                if limits.not_entered.contains(&name.as_str()) {
                    continue;
                }
                if depth + 1 > limits.max_depth {
                    tree.skipped.push((path, "deeper than the cap of folders"));
                    continue;
                }
                dirs.push((dir.join(&name), format!("{path}/"), depth + 1));
            } else if kind.is_file() {
                if tree.files.len() >= limits.max_files {
                    tree.capped = true;
                    break 'walk;
                }
                tree.files.push(Walked { path, size });
            } else {
                tree.skipped.push((path, "not a plain file"));
            }
        }
        stack.extend(dirs.into_iter().rev());
    }
    tree.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(tree)
}

impl Tree {
    /// Whether the file is there.
    #[must_use]
    pub fn has(&self, path: &str) -> bool {
        self.files.binary_search_by(|file| file.path.as_str().cmp(path)).is_ok()
    }

    /// Whether a file is in the folder `dir` (no slash at the end), at any depth.
    #[must_use]
    pub fn has_dir(&self, dir: &str) -> bool {
        self.starting(&format!("{dir}/")).next().is_some()
    }

    /// The files whose path starts with `prefix`.
    pub fn starting<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a Walked> + 'a {
        let from = self.files.partition_point(|file| file.path.as_str() < prefix);
        self.files[from..].iter().take_while(move |file| file.path.starts_with(prefix))
    }

    /// The files that end with `suffix` (`.php`), outside the folders that start with one of `outside` (`vendor/`).
    pub fn ending<'a>(&'a self, suffix: &'a str, outside: &'a [&'a str]) -> impl Iterator<Item = &'a Walked> + 'a {
        self.files.iter().filter(move |file| file.path.ends_with(suffix) && !outside.iter().any(|dir| file.path.starts_with(dir)))
    }

    /// The file, to be read in parts. A link that took its place after the walk is not opened: it could lead to a file of the person that is no part of
    /// the repository.
    #[must_use]
    pub fn open(&self, path: &str) -> Option<fs::File> {
        open_plain_file(&self.root.join(path), None).ok().map(|(file, _)| file)
    }

    /// The bytes of a file, when it is not larger than the cap of the walk and can be read.
    #[must_use]
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let file = self.open(path)?;
        let mut bytes = Vec::new();
        file.take(self.max_file_bytes + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= self.max_file_bytes).then_some(bytes)
    }
}

/// The folder part of a path (`a/b/c.php` is `a/b`, `c.php` is ``).
#[must_use]
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// `dir/path`, or `path` when `dir` is the top.
#[must_use]
pub fn under(dir: &str, path: &str) -> String {
    if dir.is_empty() {
        path.to_string()
    } else {
        format!("{dir}/{path}")
    }
}

/// `dir` joined with a relative `target`, `.` and `..` resolved; `None` when it leaves the root.
#[must_use]
pub fn join(dir: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = if target.starts_with('/') { Vec::new() } else { dir.split('/').filter(|part| !part.is_empty()).collect() };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
#[path = "treewalk_test.rs"]
pub(crate) mod tests;
