//! What the git of the person is told before it starts in a repository that somebody else may have written.
//!
//! Reading a repository needs no git ([`crate::changes`]). A fetch or a switch to another branch does, because the person's keys and helpers belong to it, and
//! git obeys the settings of the repository. So these are looked at first. Each has to be one that is known to start no program ([`is_harmless`]), or the
//! same one that the person has set for all repositories (`git lfs install --local` writes such a copy). Otherwise git is not started, and the person reads
//! which setting it was.
//!
//! Hooks need no setting, a file in `.git/hooks` is enough. They are switched off, except for a folder with hooks that the person has set.

use std::{
    ffi::OsString,
    fmt,
    path::{Path, PathBuf},
};

use crate::{
    changes::{Limits, NotKnown},
    person::{NoSettings, Of, Person},
    place::NoPlace,
    repository::Repository,
    settings::{Setting, Settings},
};

/// A folder without hooks. git takes this name on Windows too.
static NO_HOOKS: &str = "/dev/null";

/// How a command for a terminal begins, after [`Before::around`] had no objection. The person reads the line, so it has only what the check of the settings
/// leaves open: the hooks, the watcher, and a repository under another name in the folder where the terminal is. A command that says which files changed (`git status`,
/// `git switch` without `--quiet`) starts git in each submodule too, so it needs `--ignore-submodules` or `--quiet`.
pub static IN_A_TERMINAL: &str = "git -c safe.bareRepository=explicit -c core.hooksPath=/dev/null -c core.fsmonitor=false";

/// What git gets before the words of the command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Before {
    /// `--git-dir=...`, `-c core.hooksPath=...`
    pub words: Vec<OsString>,
    pub variables: Vec<(&'static str, &'static str)>,
}

/// Whose words git gets behind [`Before`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Words<'a> {
    /// Words that stand in a program of ours: a command of git itself, which goes into no submodule.
    Ours,
    /// Words that the person types, and this is the first one: the command.
    Typed(&'a str),
}

/// Why git is not started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoStart {
    Place(NoPlace),
    /// The settings of the repository have this one: `filter.x.clean`.
    Names { setting: String, at: PathBuf },
    /// The settings of the person were not read.
    Person(NoSettings),
    /// The first typed word is an option, which can lead git to another repository, or a command that starts git in the submodules.
    Command(String),
    /// Another repository is in this one. Its settings are its own, and git obeys those too where a commit has it as a submodule.
    Inside(PathBuf),
    /// Whether another one is inside was not found out.
    InsideNotKnown(NotKnown),
}

impl fmt::Display for NoStart {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoStart::Place(why) => why.fmt(to),
            NoStart::Names { setting, at } => {
                write!(to, "the git settings of this folder have {setting:?}, which can start a program ({}). Whoever wrote the folder wrote them.", at.display())
            }
            NoStart::Person(why) => why.fmt(to),
            NoStart::Command(word) => write!(to, "{word:?} can lead git to settings that nobody has looked at. Begin with another command of git."),
            NoStart::Inside(at) => write!(to, "{} is another repository with git settings of its own, which can start a program", at.display()),
            NoStart::InsideNotKnown(why) => write!(to, "whether another repository is inside this one was not found out: {why}"),
        }
    }
}

impl std::error::Error for NoStart {}

/// Whether git starts no program for this setting of a repository, whatever its value is. One that is not known here is not harmless: the next version of git
/// may start one for it.
fn is_harmless(one: &Setting) -> bool {
    let name = one.name.as_str();
    match (one.section.as_str(), one.part.is_some()) {
        ("core", false) => matches!(
            name,
            // the last two are said again behind the settings
            "repositoryformatversion" | "filemode" | "bare" | "logallrefupdates" | "ignorecase" | "symlinks" | "precomposeunicode" | "autocrlf" | "eol" | "safecrlf" | "worktree" | "abbrev" | "compression"
                | "loosecompression" | "bigfilethreshold" | "untrackedcache" | "splitindex" | "sparsecheckout" | "sparsecheckoutcone" | "longpaths" | "quotepath" | "whitespace" | "commitgraph" | "multipackindex"
                | "fscache" | "preloadindex" | "sharedrepository" | "hidedotfiles" | "protecthfs" | "protectntfs" | "checkstat" | "trustctime" | "commentchar" | "hookspath" | "fsmonitor"
        ),
        // `uploadpack` and `receivepack` are programs, and `vcs` is a part of the name of one
        ("remote", true) => matches!(name, "url" | "pushurl" | "fetch" | "push" | "tagopt" | "prune" | "prunetags" | "mirror" | "skipdefaultupdate" | "skipfetchall" | "promisor" | "partialclonefilter" | "gh-resolved"),
        // editors keep notes of their own here
        ("branch", _) => name != "mergeoptions",
        ("submodule", true) => matches!(name, "url" | "active" | "branch" | "ignore" | "path") || (name == "update" && one.value.as_deref().is_some_and(|value| !value.starts_with('!'))),
        ("submodule", false) => matches!(name, "active" | "recurse" | "propagatebranches"),
        ("lfs", true) => matches!(name, "access" | "locksverify"),
        ("lfs", false) => name == "repositoryformatversion",
        ("user", false) => matches!(name, "name" | "email" | "useconfigonly" | "signingkey"),
        ("extensions", false) => matches!(name, "worktreeconfig" | "objectformat" | "compatobjectformat" | "partialclone" | "refstorage" | "relativeworktrees" | "preciousobjects" | "noop"),
        ("pull", false) => matches!(name, "rebase" | "ff"),
        ("push", false) => matches!(name, "default" | "autosetupremote" | "followtags"),
        ("fetch", false) => matches!(name, "prune" | "prunetags" | "parallel" | "recursesubmodules"),
        ("rebase", false) => matches!(name, "autostash" | "autosquash" | "updaterefs"),
        ("merge", false) => matches!(name, "ff" | "conflictstyle" | "renamelimit" | "renames"),
        ("diff", false) => matches!(name, "renames" | "renamelimit" | "algorithm" | "mnemonicprefix" | "submodule"),
        ("status", false) => matches!(name, "showuntrackedfiles" | "submodulesummary" | "branch" | "short"),
        ("index", false) => matches!(name, "version" | "threads" | "sparse"),
        ("advice" | "color" | "column" | "gc" | "maintenance" | "pack" | "init", _) => true,
        // the words of git itself come first, so an alias counts for none of them
        ("alias", _) => true,
        _ => false,
    }
}

/// `filter.x.clean`
fn name_of(one: &Setting) -> String {
    match &one.part {
        Some(part) => format!("{}.{part}.{}", one.section, one.name),
        None => format!("{}.{}", one.section, one.name),
    }
}

impl Before {
    /// For the repository around a folder ([`Repository::around`]).
    pub fn around(folder: &Path) -> Result<Before, NoStart> {
        Repository::around(folder).map_err(NoStart::Place)?.before_git()
    }

    /// For the repository without files that is exactly this folder ([`Repository::named`]).
    pub fn named(folder: &Path) -> Result<Before, NoStart> {
        Repository::named(folder).map_err(NoStart::Place)?.before_git()
    }
}

impl Repository {
    /// What git is told before the words of a command of ours, or why it is not started here.
    pub fn before_git(&self) -> Result<Before, NoStart> {
        self.before_git_of(&Person::here(), Words::Ours)
    }

    /// The same for a command that the person types, and `command` is its first word.
    pub fn before_typed(&self, command: &str) -> Result<Before, NoStart> {
        self.before_git_of(&Person::here(), Words::Typed(command))
    }

    /// The settings that the person has for all repositories, as git reads them for this one: a file can count for some folders only.
    pub fn settings_of_the_person(&self) -> Result<Settings, NoStart> {
        self.settings_of(&Person::here())
    }

    fn settings_of(&self, person: &Person<'_>) -> Result<Settings, NoStart> {
        person.settings(&Of { folder: &self.place.folder, branch: self.head.branch(), settings: &self.settings }).map_err(NoStart::Person)
    }

    fn before_git_of(&self, person: &Person<'_>, words: Words<'_>) -> Result<Before, NoStart> {
        let place = &self.place;
        let theirs = self.settings_of(person)?;
        let is_the_persons = |one: &Setting| theirs.all(&one.section, one.part.as_deref(), &one.name).last().is_some_and(|last| last.value == one.value);
        // `alias.st = !program` gives a typed word a meaning. A word need not be spelled like that: with `help.autocorrect` git takes the nearest alias.
        let is_typed = |one: &Setting| matches!(words, Words::Typed(_)) && one.section == "alias";
        if let Some(one) = self.settings.0.iter().find(|one| (!is_harmless(one) || is_typed(one)) && !is_the_persons(one)) {
            return Err(NoStart::Names { setting: name_of(one), at: place.common.join("config") });
        }
        if let Words::Typed(command) = words {
            if command.starts_with('-') || command.eq_ignore_ascii_case("submodule") {
                return Err(NoStart::Command(command.to_string()));
            }
            if let Some(at) = self.another_inside(&Limits::default()).map_err(NoStart::InsideNotKnown)? {
                return Err(NoStart::Inside(at));
            }
        }
        // git finds the same repository as we did, and looks for none
        let mut folder = OsString::from("--git-dir=");
        folder.push(&place.folder);
        let mut words = vec![folder];
        if let Some(top) = &place.top {
            let mut files = OsString::from("--work-tree=");
            files.push(top);
            words.push(files);
        }
        let hooks = theirs.last("core", None, "hookspath").unwrap_or(NO_HOOKS);
        // a submodule has settings of its own, and nobody has looked at those
        for setting in [format!("core.hooksPath={hooks}"), "core.fsmonitor=false".to_string(), "submodule.recurse=false".to_string(), "fetch.recurseSubmodules=false".to_string()] {
            words.extend(["-c".into(), setting.into()]);
        }
        // git fetches one object that is missing when it reads, unless it is told not to. `ext::sh -c ...` is an address too.
        let variables = vec![("GIT_NO_LAZY_FETCH", "1"), ("GIT_ALLOW_PROTOCOL", "https:ssh:git:file:http"), ("GIT_TERMINAL_PROMPT", "0")];
        Ok(Before { words, variables })
    }
}

#[cfg(test)]
#[path = "start_test.rs"]
mod tests;
