//! git in a folder that a stranger can have written, for example one that came in an archive.
//!
//! The settings of a repository (`.git/config`) can name programs. `core.fsmonitor` is started by every `git status`, a filter
//! (`filter.lfs.clean`) for every changed file. git has no switch for "leave these out", so this asks for their names first and turns each one off.

use std::{fmt, path::Path, time::Duration};

use crate::{Cap, End, Env, NotStarted, Output, Program, Run, Time, SYSTEM};

/// Where the person's own settings are, when they are not in the usual place.
static THE_PERSONS_SETTINGS: &[&str] = &["GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM", "GIT_CONFIG_SYSTEM", "GIT_EXEC_PATH"];

/// Turned off for every question.
static OFF: [&str; 7] = [
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.pager=cat",
    "log.showSignature=false",
    "gc.auto=0",
    "maintenance.auto=false",
    "submodule.recurse=false",
];

/// The questions that git may be asked, and the words that each one needs so that it starts no other program. A `status` that looks into a submodule
/// starts a second git there, with the settings of that folder.
static QUESTIONS: [(&str, &[&str]); 7] = [
    ("branch", &[]),
    ("diff", &["--no-ext-diff", "--no-textconv", "--ignore-submodules=dirty"]),
    ("log", &["--no-ext-diff", "--no-textconv"]),
    ("ls-files", &[]),
    ("remote", &[]),
    ("rev-parse", &[]),
    ("status", &["--ignore-submodules=dirty"]),
];

/// Why git was not asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotAsked {
    NotStarted(NotStarted),
    /// git could not list the settings of the folder.
    Settings(End),
    /// The settings name a filter that cannot be turned off, because its name holds a `=`.
    Filter(String),
    /// The first word is none of the questions that are known to be harmless.
    Question(String),
}

impl fmt::Display for NotAsked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotAsked::NotStarted(why) => why.fmt(f),
            NotAsked::Settings(end) => write!(f, "git {end} when it was asked for the settings of the folder"),
            NotAsked::Filter(name) => write!(f, "the settings of the folder start a program for a filter with the name {name:?}"),
            NotAsked::Question(word) => write!(f, "git {word} is not asked in a folder of someone else"),
        }
    }
}

impl std::error::Error for NotAsked {}

/// `git WORDS` in `folder`, for example `["status", "--porcelain=v1"]`. No setting of that folder starts a program, git takes no lock, asks the person
/// for nothing and reaches no server. The filters of the person's own settings stay on, except one that has the same name as one of the folder.
///
/// Two programs run: the first one, for the names of the filters, before this returns, and the second one in the [`Run`]. Each has `limit`.
///
/// # Errors
///
/// The names of the filters are not known, or `words` is not one of the known questions.
pub fn in_a_folder_of_anyone(git: &Program, folder: &Path, words: &[&str], limit: Duration) -> Result<Run, NotAsked> {
    let first = words.first().copied().unwrap_or_default();
    let Some((_, more)) = QUESTIONS.iter().find(|(word, _)| *word == first) else { return Err(NotAsked::Question(first.to_string())) };
    let settings = ["config", "--list", "--name-only", "--show-scope", "-z"].map(String::from);
    let ran = plain(git, folder, settings, limit).run().map_err(NotAsked::NotStarted)?;
    if !ran.went_well() || ran.out.whole().is_err() {
        return Err(NotAsked::Settings(ran.end));
    }
    let mut all = Vec::new();
    for name in filters(&ran.out.text()) {
        if name.contains('=') {
            return Err(NotAsked::Filter(name));
        }
        // an empty command is no command for git
        for off in ["clean=", "smudge=", "process=", "required=false"] {
            all.extend([String::from("-c"), format!("filter.{name}.{off}")]);
        }
    }
    all.push(first.to_string());
    all.extend(more.iter().chain(&words[1..]).map(ToString::to_string));
    Ok(plain(git, folder, all, limit))
}

fn plain(git: &Program, folder: &Path, words: impl IntoIterator<Item = String>, limit: Duration) -> Run {
    let fixed = ["--no-pager", "--no-replace-objects"].into_iter().chain(OFF.iter().flat_map(|off| ["-c", *off])).map(String::from);
    Run::new(git.clone(), fixed.chain(words), Env::ours(&[SYSTEM, THE_PERSONS_SETTINGS]), Time::AtMost(limit))
        .folder(folder)
        .variable("GIT_TERMINAL_PROMPT", "0")
        .variable("GIT_OPTIONAL_LOCKS", "0")
        .variable("GIT_NO_LAZY_FETCH", "1")
        .variable("GIT_ALLOW_PROTOCOL", "none")
        .plain_words()
        .err(Output::Kept(Cap::last(4096)))
}

/// The names of the filters that the folder itself sets. `listing` has the origin of a setting (`global`, `local`, `worktree` ...) and its name in
/// turns, each with a zero byte after it. A name keeps its capital letters and can hold dots: `filter.My.Filter.clean`.
fn filters(listing: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut fields = listing.split('\0');
    while let (Some(scope), Some(name)) = (fields.next(), fields.next()) {
        // those of the person and of the machine are the person's own choice
        if matches!(scope, "system" | "global") {
            continue;
        }
        let Some((filter, _)) = name.strip_prefix("filter.").and_then(|rest| rest.rsplit_once('.')) else { continue };
        if !found.iter().any(|known| known == filter) {
            found.push(filter.to_string());
        }
    }
    found
}

#[cfg(test)]
#[path = "git_test.rs"]
mod tests;
