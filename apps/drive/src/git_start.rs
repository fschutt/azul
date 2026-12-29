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
use azlin_foreign_folder::{
    settings::Settings,
    start::{NoStart, IN_A_TERMINAL},
    NoPlace, Repository,
};
use azul_appkit::l10n::{Phrase, Text};

use crate::command_line::{git_calls, leaves_the_folder};

/// Whose words git gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Words {
    /// A line that AzDrive wrote. It has a command of git itself, so no alias counts, and it leaves submodules alone.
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
    /// The line goes to another folder first, and nobody has looked at that one.
    AnotherFolder,
    /// The settings of the repository can start a program, or they were not read.
    Repository(NoStart),
}

impl NoGit {
    /// What the person reads.
    pub(crate) fn text(&self) -> Text {
        match self {
            NoGit::Synced(_) => Text::key("azdrive-git-none-synced"),
            NoGit::AnotherFolder => Text::key("azdrive-git-none-another-folder"),
            NoGit::Repository(NoStart::Inside(_)) => Text::key("azdrive-git-none-inside"),
            NoGit::Repository(why) => Phrase::new("azdrive-git-none-settings").arg("why", why.to_string()).into(),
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
    if words == Words::Typed && leaves_the_folder(line) {
        return Err(NoGit::AnotherFolder);
    }
    let repository = match Repository::around(dir) {
        Ok(found) => found,
        // `git clone` and `git init`. A repository without the name `.git` is found by no git that AzDrive starts (`safe.bareRepository`).
        Err(NoPlace::None(_)) => return Ok(()),
        Err(why) => return Err(NoGit::Repository(NoStart::Place(why))),
    };
    // a worktree can belong to a repository in another folder
    not_synced(&repository.place.folder, synced)?;
    not_synced(&repository.place.common, synced)?;
    // drop: what git is told before its words stands in the line already (`IN_A_TERMINAL`), or in the variables of the shell
    match words {
        Words::Ours => drop(repository.before_git().map_err(NoGit::Repository)?),
        Words::Typed => {
            for command in typed_commands(line) {
                drop(repository.before_typed(command).map_err(NoGit::Repository)?);
            }
        }
    }
    Ok(())
}

/// The commands of git that start a hook: `pre-commit`, `pre-push`, `post-checkout`.
static WITH_HOOKS: &[&str] =
    &["am", "checkout", "cherry-pick", "commit", "merge", "pull", "push", "rebase", "revert", "switch", "worktree"];

/// What becomes of the hooks, those of the repository and those that the person has for all repositories. git in the command bar starts none, because
/// another member can have written them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hooks {
    /// The line starts git without a command that has hooks, or there are none.
    NoneMissed,
    /// There can be some, and they do not run. A commit without its `pre-commit` is a surprise, so the bar says it.
    LeftOut,
}

/// Whether `start` in `dir` leaves hooks out that the person has. It reads files, so it is asked on a worker thread, after [`may_start`].
pub(crate) fn hooks_of(dir: &Path, start: &Start) -> Hooks {
    hooks_with(dir, start, Repository::settings_of_the_person)
}

/// [`hooks_of`] with the settings that `of_the_person` reads.
fn hooks_with(dir: &Path, start: &Start, of_the_person: impl FnOnce(&Repository) -> Result<Settings, NoStart>) -> Hooks {
    let commands = match start {
        Start::Line(line, Words::Typed) => typed_commands(line),
        Start::Line(_, Words::Ours) | Start::Git(_) => return Hooks::NoneMissed,
    };
    if commands.is_empty() {
        return Hooks::NoneMissed;
    }
    let Ok(repository) = Repository::around(dir) else {
        return Hooks::NoneMissed;
    };
    let Ok(theirs) = of_the_person(&repository) else {
        return Hooks::LeftOut;
    };
    if !commands.iter().any(|command| has_hooks(&theirs, command)) {
        return Hooks::NoneMissed;
    }
    // husky and the like name a folder of their own in the settings of the repository, and some people have one for all repositories
    let folder = |settings: &Settings| settings.last("core", None, "hookspath").is_some_and(|folder| folder != "/dev/null");
    if folder(&repository.settings) || folder(&theirs) {
        return Hooks::LeftOut;
    }
    match std::fs::read_dir(repository.place.common.join("hooks")) {
        // `git init` puts samples there, and git runs none of them
        Ok(mut files) => {
            let is_a_hook = |file: std::io::Result<std::fs::DirEntry>| file.map_or(true, |file| !file.file_name().to_string_lossy().ends_with(".sample"));
            if files.any(is_a_hook) { Hooks::LeftOut } else { Hooks::NoneMissed }
        }
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Hooks::NoneMissed,
        Err(_) => Hooks::LeftOut,
    }
}

/// Whether git can start a hook for the typed word `command`. With `alias.ci = commit -v` in the settings of the person, `git ci` is a commit.
fn has_hooks(theirs: &Settings, command: &str) -> bool {
    let mut word = command.to_string();
    // an alias can name another one, and a circle of them ends somewhere
    for _ in 0..ALIASES_MAX {
        if WITH_HOOKS.contains(&word.as_str()) {
            return true;
        }
        let Some(meaning) = theirs.last("alias", None, &word.to_lowercase()) else {
            return false;
        };
        // `!make release` is a line for a shell, and nobody knows what it does
        if meaning.starts_with('!') {
            return true;
        }
        word = meaning.split_whitespace().next().unwrap_or("").to_string();
    }
    true
}

/// The most aliases that lead from one to the next.
const ALIASES_MAX: usize = 10;

/// The first word that the person typed behind each `git` of a line. `/git fetch` puts words of ours in between.
fn typed_commands(line: &str) -> Vec<&str> {
    let ours: Vec<&str> = IN_A_TERMINAL.split_whitespace().skip(1).collect();
    let mut commands = Vec::new();
    for call in git_calls(line) {
        let typed = call.strip_prefix(ours.as_slice()).unwrap_or(call.as_slice());
        // git alone prints its help
        commands.push(typed.first().copied().unwrap_or("help"));
    }
    commands
}

#[cfg(all(test, unix))]
#[path = "git_start_test.rs"]
mod tests;
