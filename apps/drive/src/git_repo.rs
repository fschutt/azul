//! The git side of a folder on this computer: which repository holds it, the branch it is on (or
//! the commit of a detached HEAD), whether its work tree has uncommitted changes, how far the
//! branch is ahead of and behind its upstream, the local branches for the quick switcher, and
//! whether a switch to another branch would keep the changes or lose them. No azul types:
//! `ui_git` runs these on a worker thread and the address row shows the answer.
//!
//! The folder can come from somebody else, by a shared drive for example, and its git settings
//! can name programs. `azlin-foreign-folder` reads the repository and starts none of them. It
//! writes only in a folder of its own, so a look never wakes a watcher of `.git`.
//!
//! A huge repository stays cheap ([`Limits`]): with more tracked files than the limit the change
//! scan is not run, a scan that takes too long is stopped, and the ahead / behind counts end at a
//! limit. What could not be told is said ([`Changes::Unknown`]) and not guessed.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use azlin_foreign_folder::{
    changes::{self, Apart, Between, How, Limits, New, NotKnown, Renames},
    Head, Kind, NoPlace, Repository,
};

/// How often a quick repository is looked at again where no cheap watcher of its work tree
/// exists (`ui_git`: every system but macOS).
pub const POLL_EVERY: Duration = Duration::from_secs(10);
/// A look that took this long or longer is not repeated by that poll: the repository is looked
/// at on the events alone (another folder, F5, a command, a ref or index write).
pub const POLL_MAX_LOOK: Duration = Duration::from_millis(500);

/// Whether a repository whose last look took `took` and ended `since` ago is due for another
/// look by the poll.
#[must_use]
pub fn poll_due(took: Duration, since: Duration) -> bool {
    took < POLL_MAX_LOOK && since >= POLL_EVERY
}

/// The signs of a commit that the chip shows (as many as git shows).
const SHORT_ID: usize = 7;

/// The uncommitted changes of a work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changes {
    /// A bare repository: there is no work tree to change.
    NoWorkTree,
    /// Nothing uncommitted.
    Clean,
    /// `changed` tracked files differ from the last commit (staged or not) and `untracked`
    /// files or folders are new to git (a new folder counts once).
    Dirty { changed: usize, untracked: usize },
    /// Not looked at, or the look did not finish.
    Unknown(NotKnown),
}

/// What the address row's branch chip says about the repository holding a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    pub head: Head,
    /// The work tree's root; `None` for a bare repository.
    pub work_dir: Option<PathBuf>,
    /// The repository's own folder (`.git`, a linked worktree's `.git/worktrees/<name>`).
    pub git_dir: PathBuf,
    /// The folder the worktrees share (refs, objects); `git_dir` for an ordinary repository.
    pub common_dir: PathBuf,
    /// A linked worktree (`git worktree add`): its `.git` is a file naming its git folder.
    pub linked_worktree: bool,
    pub changes: Changes,
    /// The upstream's short name (`origin/main`), when the branch has one.
    pub upstream: Option<String>,
    /// Ahead / behind the upstream; `None` without one (or when its commit is missing).
    pub ahead_behind: Option<Apart>,
}

impl RepoInfo {
    /// A bare repository (no work tree).
    #[must_use]
    pub fn bare(&self) -> bool {
        self.work_dir.is_none()
    }

    /// The files whose change means the chip is out of date: HEAD and the index of this work
    /// tree, the packed refs, the branch's ref and its upstream's, the last fetch. Edits in the
    /// work tree itself are a watcher's (`ui_git`).
    #[must_use]
    pub fn watched_files(&self) -> Vec<PathBuf> {
        let mut files = vec![
            self.git_dir.join("HEAD"),
            self.git_dir.join("index"),
            self.common_dir.join("packed-refs"),
            self.common_dir.join("FETCH_HEAD"),
        ];
        if let Some(branch) = self.head.branch() {
            files.push(self.common_dir.join("refs").join("heads").join(branch));
        }
        if let Some(upstream) = &self.upstream {
            files.push(self.common_dir.join("refs").join("remotes").join(upstream));
        }
        files
    }
}

/// The modification time and length of each of `files` (`None`: not there): two stamps differ
/// when one of the files was written, created or removed. The length catches a rewrite within
/// the file system's time resolution (HEAD going from `main` to `other`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp(Vec<Option<(SystemTime, u64)>>);

/// [`Stamp`] of `files` now.
#[must_use]
pub fn stamp(files: &[PathBuf]) -> Stamp {
    Stamp(
        files
            .iter()
            .map(|file| {
                let meta = std::fs::metadata(file).ok()?;
                Some((meta.modified().ok()?, meta.len()))
            })
            .collect(),
    )
}

/// The repository holding `dir`, as the chip shows it; `None` when no repository holds it. A folder
/// without `.git` that holds the files of a repository itself is none: its settings would count for
/// whoever opens it.
///
/// # Errors
/// A repository is there and it is not read: a damaged HEAD, a link in the place of a folder, a
/// `.git` file that names the repository of somebody else.
pub fn probe(dir: &Path, limits: &Limits) -> Result<Option<RepoInfo>, String> {
    Ok(status(dir, limits)?.map(|found| found.info))
}

/// The most changed files that `/status` names. The others are counted.
const FILES_NAMED: usize = 200;

/// How the repository of a folder stands: what `/status` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub info: RepoInfo,
    /// The changed files as `git status --short` writes them: ` M notes.txt`, `?? new/`.
    pub files: Vec<String>,
    /// How many more there are.
    pub more: usize,
}

/// One change as `git status --short` writes it. The first sign is for the next commit, the second one for the files on the disk.
fn short_line(change: &changes::Change) -> String {
    let path = &change.path;
    let (sign, name) = match &change.how {
        How::Conflict => return format!("UU {path}"),
        How::New => return format!("?? {path}"),
        How::Added => ('A', path.clone()),
        How::Modified => ('M', path.clone()),
        How::Deleted => ('D', path.clone()),
        How::OtherKind => ('T', path.clone()),
        How::Renamed { from } => ('R', format!("{from} -> {path}")),
        How::Copied { from } => ('C', format!("{from} -> {path}")),
    };
    match change.between {
        Between::CommitAndIndex => format!("{sign}  {name}"),
        Between::IndexAndFiles => format!(" {sign} {name}"),
    }
}

/// The repository holding `dir` with its changed files, read by AzDrive: git is not started.
///
/// # Errors
/// As [`probe`].
pub fn status(dir: &Path, limits: &Limits) -> Result<Option<Standing>, String> {
    let repository = match Repository::around(dir) {
        Ok(found) => found,
        Err(NoPlace::None(_)) => return Ok(None),
        Err(why) => return Err(why.to_string()),
    };
    let found = scan(&repository, limits);
    let (files, more) = found.as_ref().map_or((Vec::new(), 0), |found| {
        let named = found.list.iter().take(FILES_NAMED).map(short_line).collect();
        (named, found.more + found.list.len().saturating_sub(FILES_NAMED))
    });
    let changes = match found {
        Ok(found) if found.known == 0 && found.new == 0 => Changes::Clean,
        Ok(found) => Changes::Dirty {
            changed: found.known,
            untracked: found.new,
        },
        Err(NotKnown::NoFiles) => Changes::NoWorkTree,
        Err(why) => Changes::Unknown(why),
    };
    let (upstream, ahead_behind) = match (&repository.head, repository.upstream()) {
        (Head::Branch { commit, .. }, Some((upstream, theirs))) => (
            Some(upstream),
            theirs.and_then(|theirs| repository.apart(commit, theirs, limits).ok()),
        ),
        _ => (None, None),
    };
    let place = &repository.place;
    let info = RepoInfo {
        head: repository.head.clone(),
        work_dir: place.top.clone(),
        git_dir: place.folder.clone(),
        common_dir: place.common.clone(),
        linked_worktree: place.kind == Kind::Worktree,
        changes,
        upstream,
        ahead_behind,
    };
    Ok(Some(Standing { info, files, more }))
}

/// The uncommitted changes, as the chip and the check before a switch count them: a new folder is
/// one entry, and a file with a new name is one that went and one that came.
fn scan(repository: &Repository, limits: &Limits) -> Result<changes::Changes, NotKnown> {
    repository.changes(limits, New::ByFolder, Renames::AsTwo)
}

/// A local branch for the quick switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// Its short name (`feature/login`).
    pub name: String,
    /// Its newest commit's time (seconds since 1970; 0 without a commit).
    pub tip_time: i64,
    /// HEAD is on it.
    pub current: bool,
}

/// The local branches of the repository holding `dir`: the current one first, then the newest
/// commit first (`git branch --sort=-committerdate`), then by name. A new repository's unborn
/// branch is listed as the current one.
///
/// # Errors
/// No repository holds `dir`, or it is not read.
pub fn branches(dir: &Path) -> Result<Vec<Branch>, String> {
    let repository = Repository::around(dir).map_err(|e| e.to_string())?;
    let current = repository.head.branch();
    let mut list: Vec<Branch> = repository
        .tips(&Limits::default())
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|tip| Branch {
            current: current == Some(tip.name.as_str()),
            name: tip.name,
            tip_time: tip.time,
        })
        .collect();
    if let Head::Unborn(name) = &repository.head {
        list.push(Branch {
            name: name.clone(),
            tip_time: 0,
            current: true,
        });
    }
    sort_branches(&mut list);
    Ok(list)
}

/// The switcher's order: the current branch, then the newest tip, then by name.
pub fn sort_branches(list: &mut [Branch]) {
    list.sort_by(|a, b| {
        b.current
            .cmp(&a.current)
            .then(b.tip_time.cmp(&a.tip_time))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// The branches whose name holds every term typed (case and accents folded, as the search
/// matches), in their order.
#[must_use]
pub fn filter_branches<'a>(list: &'a [Branch], query: &str) -> Vec<&'a Branch> {
    list.iter()
        .filter(|b| crate::rank::name_matches(&b.name, query))
        .collect()
}

/// The first signs of a commit (`a1b2c3d`).
#[must_use]
pub fn short_id(commit: &str) -> String {
    commit.chars().take(SHORT_ID).collect()
}

/// What a switch to another branch would do with the work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchPlan {
    /// HEAD is on that branch already.
    Current,
    /// No such local branch.
    NoSuchBranch,
    /// A bare repository: there is no work tree to switch.
    NoWorkTree,
    /// Nothing uncommitted: a plain switch.
    Clean,
    /// Uncommitted changes in files the branch leaves as they are: git switches and they come
    /// along (`changed` tracked files, `untracked` new ones).
    Carry { changed: usize, untracked: usize },
    /// Uncommitted changes in files the branch has differently (or new files it would
    /// overwrite): git refuses. The first files, and how many more.
    Blocked { files: Vec<String>, more: usize },
    /// The changes could not be checked (size cap, deadline, too many paths, an error).
    Unknown(NotKnown),
}

/// Files a blocked switch names; the rest are counted.
const BLOCKED_SHOWN: usize = 8;

/// What switching the repository holding `dir` to the local branch `target` would do with its
/// uncommitted changes, by git's rule: a switch keeps local changes when none of their files
/// differs between the two commits, and refuses otherwise (and when a new file would be
/// overwritten). The check is on paths only: where git could still carry a change (the edit
/// equals the branch's version), this says Blocked - it never promises a switch git refuses.
///
/// # Errors
/// No repository holds `dir`, or it is not read. Or its settings can start a program: the switch runs git, which obeys them.
pub fn plan_switch(dir: &Path, target: &str, limits: &Limits) -> Result<SwitchPlan, String> {
    let repository = Repository::around(dir).map_err(|e| e.to_string())?;
    repository.before_git().map_err(|e| e.to_string())?;
    if repository.head.branch() == Some(target) {
        return Ok(SwitchPlan::Current);
    }
    // git makes no branch with such a name, but a repository can be written by hand: `git switch` would read it as an option
    let Some(theirs) = repository.branch(target).filter(|_| !target.starts_with('-')) else {
        return Ok(SwitchPlan::NoSuchBranch);
    };
    let found = match scan(&repository, limits) {
        Ok(found) => found,
        Err(NotKnown::NoFiles) => return Ok(SwitchPlan::NoWorkTree),
        Err(why) => return Ok(SwitchPlan::Unknown(why)),
    };
    if found.list.is_empty() {
        return Ok(SwitchPlan::Clean);
    }
    if found.more > 0 {
        return Ok(SwitchPlan::Unknown(NotKnown::TooManyFiles(found.list.len() + found.more)));
    }
    // A branch without commits has no files.
    let differing = match repository.differing(repository.head.commit(), theirs, limits) {
        Ok(differing) => differing,
        Err(why) => return Ok(SwitchPlan::Unknown(why)),
    };
    let mut blocked: Vec<String> = found
        .list
        .into_iter()
        .map(|change| change.path)
        .filter(|path| differing.iter().any(|other| paths_overlap(path, other)))
        .collect();
    // A file that was staged and then edited again is in the list twice, one after the other.
    blocked.dedup();
    if blocked.is_empty() {
        return Ok(SwitchPlan::Carry {
            changed: found.known,
            untracked: found.new,
        });
    }
    let more = blocked.len().saturating_sub(BLOCKED_SHOWN);
    Ok(SwitchPlan::Blocked {
        files: blocked.into_iter().take(BLOCKED_SHOWN).collect(),
        more,
    })
}

/// Whether two repository paths (`/`-separated) name the same file or one lies in the other (a
/// new folder collapsed to its name holds every file under it).
#[must_use]
pub fn paths_overlap(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('/');
    let b = b.trim_end_matches('/');
    let under = |inner: &str, outer: &str| {
        inner.len() > outer.len()
            && inner.starts_with(outer)
            && inner.as_bytes()[outer.len()] == b'/'
    };
    a == b || under(a, b) || under(b, a)
}

/// The chip's words for a repository: the branch (or the short commit), whether to show the
/// dirty dot, whether the changes are unknown, and the counts against the upstream (`↑2 ↓1`,
/// `↑1000+` at the cap; empty without an upstream or when nothing is apart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipText {
    pub name: String,
    pub detached: bool,
    pub dirty: bool,
    pub unknown: bool,
    pub counts: String,
}

/// [`ChipText`] of `info`.
#[must_use]
pub fn chip_text(info: &RepoInfo) -> ChipText {
    let (name, detached) = match &info.head {
        Head::Branch { name, .. } | Head::Unborn(name) => (name.clone(), false),
        Head::Commit(commit) => (short_id(commit), true),
    };
    let counts = match info.ahead_behind {
        Some(ab) if ab.ahead > 0 || ab.behind > 0 => {
            let plus = if ab.capped { "+" } else { "" };
            let mut parts = Vec::new();
            if ab.ahead > 0 {
                parts.push(format!("\u{2191}{}{plus}", ab.ahead));
            }
            if ab.behind > 0 {
                parts.push(format!("\u{2193}{}{plus}", ab.behind));
            }
            parts.join(" ")
        }
        _ => String::new(),
    };
    ChipText {
        name,
        detached,
        dirty: matches!(info.changes, Changes::Dirty { .. }),
        unknown: matches!(info.changes, Changes::Unknown(_)),
        counts,
    }
}
