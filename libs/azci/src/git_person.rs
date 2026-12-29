//! The git settings of the person and of the machine, for one repository: `~/.gitconfig`, the files that it names, and `GIT_CONFIG_GLOBAL` in the environment.
//! azci reads the files itself and obeys none of them: `git.rs` takes the few values out that it needs, a proxy for example.
//!
//! A file can count for some repositories only. Example:
//!
//! ```text
//! [includeIf "gitdir:~/work/"]
//!     path = work.config
//! ```
//!
//! For a repository below `~/work/` what stands in `~/work.config` counts, and for no other one.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use gix::{bstr::ByteSlice, glob::wildmatch::Mode};

use crate::{
    git::{small, Trouble, LARGEST_SETTINGS},
    git_config::Settings,
};

/// How many files name one another: git goes as far.
const MOST_IN_EACH_OTHER: usize = 10;
/// The most files that are read for one repository.
const MOST_FILES: usize = 200;
/// The most settings that the environment gives.
const MOST_IN_THE_ENVIRONMENT: usize = 10_000;

/// Whose settings are read.
pub struct Person<'a> {
    pub home: Option<PathBuf>,
    /// A variable of the environment.
    pub variable: &'a dyn Fn(&str) -> Option<OsString>,
    /// Where an installed git keeps the settings of the machine. Those that are not there are passed over.
    pub machine: Vec<PathBuf>,
}

/// The variables of this process.
fn variable(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

impl Person<'_> {
    /// Who runs azci.
    pub fn here() -> Person<'static> {
        let below = |name: &str, rest: &str| std::env::var_os(name).map(|at| PathBuf::from(at).join(rest));
        let machine: Vec<PathBuf> = if cfg!(windows) {
            [below("ProgramData", "Git/config"), below("ProgramFiles", "Git/etc/gitconfig"), below("LOCALAPPDATA", "Programs/Git/etc/gitconfig")].into_iter().flatten().collect()
        } else if cfg!(target_os = "macos") {
            // the git of Apple keeps them beside its programs, and the one of Homebrew in its own folder
            [
                "/Library/Developer/CommandLineTools/usr/share/git-core/gitconfig",
                "/Applications/Xcode.app/Contents/Developer/usr/share/git-core/gitconfig",
                "/usr/local/etc/gitconfig",
                "/opt/homebrew/etc/gitconfig",
                "/etc/gitconfig",
            ]
            .map(PathBuf::from)
            .into()
        } else {
            vec![PathBuf::from("/etc/gitconfig")]
        };
        // git on Windows takes HOME too, when it is set
        let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from).or_else(std::env::home_dir);
        Person { home, variable: &variable, machine }
    }

    fn says(&self, name: &str) -> Option<OsString> {
        (self.variable)(name).filter(|value| !value.is_empty())
    }

    /// A way as the settings write it: `~/` is the home of the person.
    fn way(&self, text: &str) -> Option<PathBuf> {
        match text.strip_prefix("~/") {
            Some(rest) => self.home.as_ref().map(|home| home.join(rest)),
            None if text == "~" => self.home.clone(),
            None => Some(PathBuf::from(text)),
        }
    }

    /// The files in the order in which they count.
    fn files(&self) -> Vec<PathBuf> {
        let is_on = |name: &str| self.says(name).is_some_and(|value| !["0", "false", "no", "off"].iter().any(|off| value.eq_ignore_ascii_case(off)));
        let mut files = match self.says("GIT_CONFIG_SYSTEM") {
            _ if is_on("GIT_CONFIG_NOSYSTEM") => Vec::new(),
            Some(one) => vec![PathBuf::from(one)],
            None => self.machine.clone(),
        };
        match (self.variable)("GIT_CONFIG_GLOBAL") {
            // an empty one means: no file
            Some(one) if one.is_empty() => {}
            Some(one) => files.push(PathBuf::from(one)),
            None => {
                let folder = self.says("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| self.home.as_ref().map(|home| home.join(".config")));
                files.extend(folder.map(|folder| folder.join("git/config")));
                files.extend(self.home.as_ref().map(|home| home.join(".gitconfig")));
            }
        }
        files
    }

    /// The settings that count for the repository `of`.
    pub fn settings(&self, of: &Repository<'_>) -> Result<Settings, Trouble> {
        let mut reading = Reading { person: self, of, found: Settings::default(), files: 0 };
        for file in self.files() {
            reading.file(&file, 0)?;
        }
        let count = self.says("GIT_CONFIG_COUNT").and_then(|text| text.to_str()?.parse::<usize>().ok()).unwrap_or(0);
        for number in 0..count.min(MOST_IN_THE_ENVIRONMENT) {
            let of = |what: &str| (self.variable)(&format!("GIT_CONFIG_{what}_{number}")).map(|text| text.to_string_lossy().into_owned());
            if let (Some(name), Some(value)) = (of("KEY"), of("VALUE")) {
                reading.found.0.extend(Settings::listed(&format!("{name}\n{value}")).0);
            }
        }
        Ok(reading.found)
    }
}

/// What the conditions of the settings are asked about.
pub struct Repository<'a> {
    /// Its folder: `.git`, and for a worktree the one with its commit and its index.
    pub folder: &'a Path,
    /// `main` for a checkout that is on it.
    pub branch: Option<&'a str>,
    /// Its own settings, for the addresses of its remotes.
    pub settings: &'a Settings,
}

struct Reading<'a, 'b> {
    person: &'a Person<'a>,
    of: &'a Repository<'b>,
    found: Settings,
    files: usize,
}

impl Reading<'_, '_> {
    fn file(&mut self, file: &Path, depth: usize) -> Result<(), Trouble> {
        let bad = |why: &str| Trouble::Broken { at: file.to_path_buf(), why: why.to_string() };
        self.files += 1;
        if depth > MOST_IN_EACH_OTHER || self.files > MOST_FILES {
            return Err(bad("the git settings name too many files, or one names itself"));
        }
        let text = match small(file, LARGEST_SETTINGS) {
            Ok(Some(text)) => text,
            Ok(None) => return Ok(()),
            // git passes over one that this user may not read
            Err(_) if std::fs::File::open(file).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) => return Ok(()),
            Err(why) => return Err(why),
        };
        let settings = Settings::read(&text).map_err(|fault| Trouble::Settings { at: file.to_path_buf(), fault })?;
        for one in settings.0 {
            let counts = match (one.section.as_str(), one.part.as_deref()) {
                ("include", None) => one.name == "path",
                ("includeif", Some(condition)) => one.name == "path" && self.holds(condition, file),
                _ => false,
            };
            let named = if counts { one.value.as_deref().and_then(|value| self.person.way(value)) } else { None };
            self.found.0.push(one);
            if let Some(named) = named {
                // a way that is no whole one begins beside the file that names it
                self.file(&file.parent().unwrap_or(Path::new("")).join(named), depth + 1)?;
            }
        }
        Ok(())
    }

    /// Whether a condition holds for the repository. One that is not known does not.
    fn holds(&self, condition: &str, file: &Path) -> bool {
        if let Some(pattern) = condition.strip_prefix("gitdir:") {
            return self.is_in(pattern, file, Mode::empty());
        }
        if let Some(pattern) = condition.strip_prefix("gitdir/i:") {
            return self.is_in(pattern, file, Mode::IGNORE_CASE);
        }
        if let Some(pattern) = condition.strip_prefix("onbranch:") {
            return self.of.branch.is_some_and(|branch| fits(&if pattern.ends_with('/') { format!("{pattern}**") } else { pattern.to_string() }, branch, Mode::empty()));
        }
        condition.strip_prefix("hasconfig:remote.*.url:").is_some_and(|pattern| {
            let urls = [self.of.settings, &self.found].into_iter().flat_map(|settings| settings.0.iter().filter(|one| one.section == "remote" && one.part.is_some() && one.name == "url"));
            urls.filter_map(|one| one.value.as_deref()).any(|url| fits(pattern, url, Mode::empty()))
        })
    }

    /// Whether the folder of the repository fits: `~/work/`, `/srv/*/.git`, `work/`, `./below/the/file/`.
    fn is_in(&self, pattern: &str, file: &Path, mode: Mode) -> bool {
        let slashes = |path: &Path| path.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
        let folder = slashes(self.of.folder);
        let real = |path: &Path| std::fs::canonicalize(path).map_or_else(|_| path.to_path_buf(), crate::git::plain);
        // what comes from the disk is compared as it is, and only the rest is a pattern
        let (start, rest) = if let Some(rest) = pattern.strip_prefix("~/") {
            let Some(home) = &self.person.home else { return false };
            (slashes(&real(home)), rest)
        } else if let Some(rest) = pattern.strip_prefix("./") {
            (slashes(&real(file.parent().unwrap_or(Path::new("")))), rest)
        } else {
            let is_whole = pattern.starts_with('/') || Path::new(pattern).is_absolute();
            let pattern = if is_whole { pattern.to_string() } else { format!("**/{pattern}") };
            return fits(&with_all_below(&pattern), &folder, mode);
        };
        let start = format!("{}/", start.trim_end_matches('/'));
        let (Some(head), Some(tail)) = (folder.get(..start.len()), folder.get(start.len()..)) else { return false };
        let is_below = if mode.contains(Mode::IGNORE_CASE) { head.eq_ignore_ascii_case(&start) } else { head == start };
        is_below && fits(&with_all_below(rest), tail, mode)
    }
}

/// `work/` means everything below it.
fn with_all_below(pattern: &str) -> String {
    if pattern.is_empty() || pattern.ends_with('/') { format!("{pattern}**") } else { pattern.to_string() }
}

fn fits(pattern: &str, text: &str, mode: Mode) -> bool {
    gix::glob::wildmatch(pattern.as_bytes().as_bstr(), text.as_bytes().as_bstr(), mode | Mode::NO_MATCH_SLASH_LITERAL)
}

#[cfg(test)]
#[path = "git_person_test.rs"]
mod tests;
