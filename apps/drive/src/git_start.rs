//! Whether AzDrive starts git in a folder.
//!
//! git starts the programs that the settings of a repository name: `core.fsmonitor` and `filter.x.clean` run with a plain `git status`. In a synced
//! folder these settings come down from the drive, so another member writes them. The person typed `/status` in a shared folder, and a program of
//! somebody else ran (S0592).
//!
//! | What the person does | What happens |
//! | --- | --- |
//! | `/status`, "Show changes" before a switch | AzDrive reads the repository itself ([`crate::git_repo::status`]) |
//! | `/log`, a switch to a branch, the check-out of a pull request | [`may_start`], then git with words of ours |
//! | `/git fetch`, `/sh git fetch` | [`may_start`], then git with the words of the person |
//!
//! In a synced folder git does not start at all: the settings can change between the look and the start. In any other folder the settings are looked at
//! first, and those that can start a program count only when the person has set the same ones for all repositories.

use std::path::{Path, PathBuf};

use azcloud_kit::sync::session::SyncSetup;
use azlin_foreign_folder::{start::NoStart, NoPlace, Repository};
use azul_appkit::l10n::{Phrase, Text};

/// Whose words git gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Words {
    /// A line that AzDrive wrote. It is the name of a command of git, so no alias counts, and it leaves submodules alone.
    Ours,
    /// What the person typed.
    Typed,
}

/// What starts in the terminal of the command bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Start {
    /// A line that the shell of the person reads. The person typed it, or it is one of our own without a value.
    Line(String, Words),
    /// git with these words, and no shell reads them: one of them can be a name that somebody else chose.
    Git(Vec<String>),
}

impl Start {
    /// [`may_start`] for this one.
    pub(crate) fn may_begin(&self, dir: &Path, synced: &[PathBuf]) -> Result<(), NoGit> {
        match self {
            Start::Line(line, words) => may_start(dir, synced, line, *words),
            Start::Git(_) => may_start(dir, synced, "", Words::Ours),
        }
    }
}

/// Why git is not started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoGit {
    /// The folder, or the repository it belongs to, is in this folder that is synced with a drive.
    Synced(PathBuf),
    /// The settings of the folder give a typed word a meaning of their own: `alias.st = !program`.
    Alias(String),
    /// The repository has submodules. Each has settings of its own, and a typed `git status` obeys those too.
    Submodules,
    /// The settings can start a program, or they were not read.
    Settings(NoStart),
}

impl NoGit {
    /// What the person reads.
    pub(crate) fn text(&self) -> Text {
        match self {
            NoGit::Synced(_) => Text::key("azdrive-git-none-synced"),
            NoGit::Alias(name) => Phrase::new("azdrive-git-none-alias").arg("name", name.clone()).into(),
            NoGit::Submodules => Text::key("azdrive-git-none-submodules"),
            NoGit::Settings(why) => Phrase::new("azdrive-git-none-settings").arg("why", why.to_string()).into(),
        }
    }
}

/// The folders of this computer that a drive writes into. A backup goes one way, from here to the drive.
pub(crate) fn synced_folders(setups: &[SyncSetup]) -> Vec<PathBuf> {
    setups.iter().filter(|setup| !setup.backup).map(|setup| setup.folder.clone()).collect()
}

/// Refuses a place in one of the `synced` folders, whatever links lead there.
fn not_synced(at: &Path, synced: &[PathBuf]) -> Result<(), NoGit> {
    // a synced folder that is not there holds nothing, and its name is compared as it is
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let at = real(at);
    match synced.iter().find(|folder| at.starts_with(real(folder))) {
        Some(folder) => Err(NoGit::Synced(folder.clone())),
        None => Ok(()),
    }
}

/// Whether git may start in `dir` with `line`. It reads files, so it is asked on a worker thread.
///
/// # Errors
/// Why it may not.
pub(crate) fn may_start(dir: &Path, synced: &[PathBuf], line: &str, words: Words) -> Result<(), NoGit> {
    not_synced(dir, synced)?;
    let repository = match Repository::around(dir) {
        Ok(found) => found,
        // `git clone` and `git init`. A repository without the name `.git` is found by no git that AzDrive starts (`safe.bareRepository`).
        Err(NoPlace::None(_)) => return Ok(()),
        Err(why) => return Err(NoGit::Settings(NoStart::Place(why))),
    };
    // a worktree can belong to a repository in another folder
    not_synced(&repository.place.folder, synced)?;
    not_synced(&repository.place.common, synced)?;
    repository.before_git().map_err(NoGit::Settings)?;
    match words {
        Words::Ours => Ok(()),
        Words::Typed => obeys_no_other_settings(&repository, line),
    }
}

/// What still counts when the person chooses the words: an alias of the repository, and the settings of its submodules.
fn obeys_no_other_settings(repository: &Repository, line: &str) -> Result<(), NoGit> {
    let aliases = repository.settings.0.iter().filter(|one| one.section == "alias").map(|one| one.part.as_ref().unwrap_or(&one.name));
    for alias in aliases {
        if line.split_whitespace().any(|word| word.eq_ignore_ascii_case(alias)) {
            return Err(NoGit::Alias(alias.clone()));
        }
    }
    let is_there = |path: PathBuf| std::fs::symlink_metadata(path).is_ok();
    let listed = repository.place.top.as_ref().is_some_and(|top| is_there(top.join(".gitmodules")));
    if listed || is_there(repository.place.common.join("modules")) {
        return Err(NoGit::Submodules);
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[path = "git_start_test.rs"]
mod tests;
