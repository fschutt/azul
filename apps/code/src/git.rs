//! The branch a folder is checked out at, for the status bar (VSCode's
//! "main" at its left), and the changes of the source control view
//! ([`status`]). The folder can come from somebody else, and its git
//! settings can name programs: `azlin-foreign-folder` reads the repository,
//! starts none of them and needs no git on the machine, so a phone has the
//! view too. All of it runs on the drive thread.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use azlin_foreign_folder::{
    changes::{self, Between, How, Limits, New, NotKnown, Renames},
    Head, NoPlace, Repository,
};

/// How long the changes of one repository may take: the person asked for them, and a big one on a slow disk takes its time.
const LOOK: Duration = Duration::from_secs(30);
/// The same for all repositories of a folder of projects together.
const LOOK_AT_ALL: Duration = Duration::from_secs(60);
/// The signs of a commit that stand for it.
const SHORT_ID: usize = 7;

/// The branch of the repository `folder` is in (its own `.git`, else the nearest folder above it with one), or the first signs
/// of the commit when it is on none; `None` outside a repository.
#[must_use]
pub fn branch(folder: &Path) -> Option<String> {
    Repository::around(folder).ok().map(|repository| branch_of(&repository.head))
}

fn branch_of(head: &Head) -> String {
    match head {
        Head::Branch { name, .. } | Head::Unborn(name) => name.clone(),
        Head::Commit(commit) => commit.chars().take(SHORT_ID).collect(),
    }
}

// ==== The changes ====

/// The most changes the source control view lists; the rest are counted.
pub const MAX_CHANGES: usize = 500;

/// What happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    /// Both sides changed it and the merge has not been resolved.
    Conflicted,
}

impl ChangeKind {
    /// The letter VS Code puts at the end of the row (`M`, `A`, `D`, `R`, `C`, `U`, `!`).
    #[must_use]
    pub const fn letter(self) -> &'static str {
        match self {
            ChangeKind::Modified => "M",
            ChangeKind::Added => "A",
            ChangeKind::Deleted => "D",
            ChangeKind::Renamed => "R",
            ChangeKind::Copied => "C",
            ChangeKind::Untracked => "U",
            ChangeKind::Conflicted => "!",
        }
    }

    /// The key of the words that name it (`azcode-change-modified`), for the row's accessible name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ChangeKind::Modified => "azcode-change-modified",
            ChangeKind::Added => "azcode-change-added",
            ChangeKind::Deleted => "azcode-change-deleted",
            ChangeKind::Renamed => "azcode-change-renamed",
            ChangeKind::Copied => "azcode-change-copied",
            ChangeKind::Untracked => "azcode-change-untracked",
            ChangeKind::Conflicted => "azcode-change-conflicted",
        }
    }
}

/// One changed file: what happened, whether it is in the index (staged), where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub kind: ChangeKind,
    /// In the index: the change is staged for the next commit.
    pub staged: bool,
    /// The path relative to the repository's root, as `git status` says it (a new folder ends with `/`).
    pub path: String,
    /// Where a renamed or copied file came from.
    pub from: Option<String>,
}

/// The changes of a repository as the view lists them: a file changed in the index and again in the work tree is two, the staged
/// one first.
fn listed(found: Vec<changes::Change>) -> Vec<Change> {
    found
        .into_iter()
        .map(|change| {
            let (kind, from) = match change.how {
                How::Modified | How::OtherKind => (ChangeKind::Modified, None),
                How::Added => (ChangeKind::Added, None),
                How::Deleted => (ChangeKind::Deleted, None),
                How::Renamed { from } => (ChangeKind::Renamed, Some(from)),
                How::Copied { from } => (ChangeKind::Copied, Some(from)),
                How::Conflict => (ChangeKind::Conflicted, None),
                How::New => (ChangeKind::Untracked, None),
            };
            Change { kind, staged: change.between == Between::CommitAndIndex, path: change.path, from }
        })
        .collect()
}

/// What a look at a folder came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// There is a repository, and it was not read: why.
    Unavailable(String),
    /// The folder is in no repository.
    NoRepository,
    /// The folder is no repository but holds some (a folder of projects): each one's branch and how many files
    /// it lists as changed, the most a few dozen ([`MAX_REPOS`]).
    Repositories(Vec<RepoSummary>),
    /// The repository's state: the branch, the changes (at most [`MAX_CHANGES`]; how many more
    /// there were), and the folder's place in the repository (`""` at the root, else `src/app/`):
    /// the prefix a change's path has before it is the workspace's key.
    Repository {
        branch: Option<String>,
        changes: Vec<Change>,
        more: usize,
        prefix: String,
    },
}

/// The deepest folder below a workspace that is looked into for repositories (1 is a folder of repositories, 2 a folder
/// of folders of them).
pub const REPO_DEPTH: usize = 2;
/// The most repositories a folder of projects lists (the rest are counted by the note under them).
pub const MAX_REPOS: usize = 80;
/// The most folders looked into while the repositories are searched.
const MAX_REPO_SCAN: usize = 2000;

/// How many files of a repository have a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Count {
    Known(usize),
    /// Why not: it took too long, for example.
    NotKnown(String),
}

/// A repository found below the workspace's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSummary {
    /// Its folder, relative to the workspace's, folders joined by `/`.
    pub path: String,
    /// The branch it is on.
    pub branch: Option<String>,
    /// How many changes the view lists for it.
    pub changes: Count,
}

/// Whether a folder has a `.git`: a folder, or the file of a worktree or a submodule.
fn has_git(folder: &Path) -> bool {
    std::fs::symlink_metadata(folder.join(".git")).is_ok_and(|meta| meta.is_dir() || meta.is_file())
}

/// The folders of repositories at most [`REPO_DEPTH`] levels below `folder` (relative paths, sorted). A folder with a
/// `.git` is a repository and is not looked into; hidden folders and the build folders are skipped.
#[must_use]
pub fn find_repos(folder: &Path) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut scanned = 0_usize;
    let mut level: Vec<(PathBuf, String)> = vec![(folder.to_path_buf(), String::new())];
    for _ in 0..REPO_DEPTH {
        let mut next: Vec<(PathBuf, String)> = Vec::new();
        for (dir, rel) in &level {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut names: Vec<(String, PathBuf)> = entries
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter_map(|e| e.file_name().into_string().ok().map(|n| (n, e.path())))
                .filter(|(n, _)| !n.starts_with('.') && !matches!(n.as_str(), "node_modules" | "target" | "vendor" | "build" | "dist"))
                .collect();
            names.sort();
            for (name, path) in names {
                scanned += 1;
                if scanned > MAX_REPO_SCAN || found.len() >= MAX_REPOS {
                    return found;
                }
                let rel_path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
                if has_git(&path) {
                    found.push(rel_path);
                } else {
                    next.push((path, rel_path));
                }
            }
        }
        level = next;
    }
    found.sort();
    found
}

/// The key of a file of the repository at `scope` (a folder of the workspace, `""` for the workspace itself) whose key
/// inside the repository is `key`.
#[must_use]
pub fn scoped_key(scope: &str, key: &str) -> String {
    if scope.is_empty() {
        key.to_string()
    } else {
        format!("{}/{key}", scope.trim_end_matches('/'))
    }
}

/// The state of the repository `folder` is in.
#[must_use]
pub fn status(folder: &Path) -> Status {
    let repository = match Repository::around(folder) {
        Ok(found) => found,
        // maybe a folder of repositories
        Err(NoPlace::None(_)) => return repositories_below(folder),
        Err(why) => return Status::Unavailable(why.to_string()),
    };
    let limits = Limits { time: LOOK, ..Limits::default() };
    let found = match repository.changes(&limits, New::ByFolder, Renames::Found) {
        Ok(found) => found,
        Err(why) => return Status::Unavailable(why.to_string()),
    };
    let mut changes = listed(found.list);
    let more = changes.len().saturating_sub(MAX_CHANGES) + found.more;
    changes.truncate(MAX_CHANGES);
    let prefix = repository.place.top.as_deref().map(|top| prefix_of(top, folder)).unwrap_or_default();
    Status::Repository { branch: Some(branch_of(&repository.head)), changes, more, prefix }
}

/// The place of `folder` in the repository whose files are at `top`: `""` for the top itself, else `src/app/`.
fn prefix_of(top: &Path, folder: &Path) -> String {
    let folder = std::fs::canonicalize(folder).map_or_else(|_| folder.to_path_buf(), azlin_foreign_folder::place::plain);
    let parts = folder.strip_prefix(top).unwrap_or(Path::new(""));
    parts.components().map(|part| format!("{}/", part.as_os_str().to_string_lossy())).collect()
}

/// What a folder that is no repository holds: its repositories with their branches and change counts, or nothing.
fn repositories_below(folder: &Path) -> Status {
    let repos = find_repos(folder);
    if repos.is_empty() {
        return Status::NoRepository;
    }
    let end = Instant::now() + LOOK_AT_ALL;
    let summaries = repos.into_iter().map(|path| summary(folder, path, end)).collect();
    Status::Repositories(summaries)
}

fn summary(folder: &Path, path: String, end: Instant) -> RepoSummary {
    let at = folder.join(&path);
    // one that is damaged leads to the repository around the workspace, which is another one
    let is_here = |found: &Repository| found.place.top.as_deref().is_none_or(|top| prefix_of(top, &at).is_empty());
    let repository = match Repository::around(&at) {
        Ok(found) if is_here(&found) => found,
        Ok(_) => return RepoSummary { path, branch: None, changes: Count::NotKnown(NoPlace::None(at).to_string()) },
        Err(why) => return RepoSummary { path, branch: None, changes: Count::NotKnown(why.to_string()) },
    };
    let limits = Limits { time: Limits::default().time.min(end.saturating_duration_since(Instant::now())), ..Limits::default() };
    let changes = match repository.changes(&limits, New::ByFolder, Renames::Found) {
        Ok(found) => Count::Known(found.list.len() + found.more),
        // one without files has no changes
        Err(NotKnown::NoFiles) => Count::Known(0),
        Err(why) => Count::NotKnown(why.to_string()),
    };
    RepoSummary { path, branch: Some(branch_of(&repository.head)), changes }
}

/// A change's path as a workspace key: its path less the folder's place in the repository; `None`
/// when the change lies outside the workspace's folder.
#[must_use]
pub fn workspace_key<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    path.strip_prefix(prefix).filter(|rest| !rest.is_empty())
}

#[cfg(test)]
#[path = "git_test.rs"]
mod tests;

#[cfg(test)]
#[path = "git_status_test.rs"]
mod status;

#[cfg(test)]
#[path = "git_repos_test.rs"]
mod repos;
