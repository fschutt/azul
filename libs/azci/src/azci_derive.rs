//! The network of a run without an azci.json: closed, but for the hosts that its workflow files, the scripts they start and the lock files name.
//!
//! It is the reading of `azci config generate` (`azci_generate.rs`), done at the start of the run and for this run only. No secret goes to a host that
//! was only read here, and a name that only looks like a well-known one is not opened. For a pull request the files of the branch that it goes to are
//! read, never the ones that it brings.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::{json, Value};

use crate::{azci_generate, ci_ref::RunRef, repo_steps, workflow};

/// The file in the folder of a run: its jobs take the hosts from there.
static FILE: &str = "hosts.json";
/// The files of another commit that are written down to be read, together and each.
const MOST_FILES: usize = 50_000;
const LARGEST_SCRIPT: u64 = 1 << 20;
const LARGEST_LOCK: u64 = 64 << 20;
const MOST_BYTES: u64 = 512 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Derived {
    pub hosts: BTreeSet<String>,
    /// What a person has to know about the reading.
    pub notes: Vec<String>,
}

impl Derived {
    fn of(found: Result<azci_generate::Found, String>) -> Derived {
        match found {
            Ok(found) => Derived { notes: found.unread.iter().chain(&found.fakes).map(|line| format!("not opened: {line}")).collect(), hosts: found.hosts.into_keys().collect() },
            Err(why) => Derived { hosts: BTreeSet::new(), notes: vec![format!("the workflows are not read, so no host is open: {why}")] },
        }
    }

    /// The rule as it is said once, at the start of a run. `in_force`: the engine of this machine has a way for it.
    pub fn told(&self, in_force: bool) -> Vec<String> {
        let mut out = vec![match self.hosts.len() {
            0 => "there is no azci.json, and the workflows name no host, so the jobs have no network. A job that needs a host fails: azci config generate writes azci.json".to_string(),
            1 => "there is no azci.json, so the network is narrow: 1 host is open, which the workflows and the lock files name. A job that needs another one fails: azci config generate writes azci.json".to_string(),
            some => format!("there is no azci.json, so the network is narrow: {some} hosts are open, which the workflows and the lock files name. A job that needs another one fails: azci config generate writes azci.json"),
        }];
        if !in_force {
            out.push("this rule is not in force for jobs in WASM yet: the engine of this machine gives them no network at all".to_string());
        }
        out.extend(self.notes.iter().cloned());
        out
    }
}

/// The hosts of a run of `files` (all workflow files when it names none). `pull` is set for a pull request, with the ref when it is known.
pub fn of_run(store: &Path, root: &Path, files: &[PathBuf], pull: Option<Option<&RunRef>>) -> Derived {
    let origin = crate::github::origin(root);
    let Some(at) = pull else {
        let all = if files.is_empty() { workflow::find(root) } else { files.to_vec() };
        return Derived::of(azci_generate::read_files(root, &all, origin.as_deref()));
    };
    let base = at.and_then(RunRef::base);
    let Some(commit) = base.and_then(|base| crate::azci_approve::base_commit(root, base)) else {
        return Derived { hosts: BTreeSet::new(), notes: vec!["the branch that the pull request goes to is not known here, so no host is open (--base BRANCH says it)".to_string()] };
    };
    Derived::of(Commit::write(store, root, &commit).and_then(|there| {
        let within = |file: &PathBuf| if file.is_absolute() { file.strip_prefix(root).ok().map(Path::to_path_buf) } else { Some(file.clone()) };
        let named: Vec<PathBuf> = files.iter().filter_map(within).map(|file| there.files().join(file)).filter(|file| file.is_file()).collect();
        // a workflow that only the pull request has opens nothing
        let all = if files.is_empty() { workflow::find(&there.files()) } else { named };
        azci_generate::read_files(&there.files(), &all, origin.as_deref())
    }))
}

/// The hosts of one command of the person, `azci run --native -- COMMAND`.
pub fn of_command(root: &Path, command: &str) -> Derived {
    Derived::of(azci_generate::read_command(root, command, crate::github::origin(root).as_deref()))
}

/// Writes the hosts down for the jobs of the run in `folder`.
pub fn keep(folder: &Path, hosts: &BTreeSet<String>) -> Result<(), String> {
    let file = folder.join(FILE);
    crate::private::write(&file, json!(hosts).to_string()).map_err(|e| crate::fsio::io_error(&file, &e))
}

/// Those of the run that started this job; `None`: it was started by itself, or on another machine.
pub fn kept(folder: &Path) -> Option<BTreeSet<String>> {
    let value: Value = serde_json::from_str(&crate::fsio::read_text_capped(&folder.join(FILE), 1 << 20).ok()?).ok()?;
    Some(value.as_array()?.iter().filter_map(Value::as_str).filter(|host| crate::azci_json::is_host(host)).map(str::to_string).collect())
}

/// The files of a commit that say what a run needs, in a folder of the store that goes with this value.
struct Commit(PathBuf);

impl Commit {
    fn files(&self) -> PathBuf {
        self.0.join("files")
    }

    fn write(store: &Path, root: &Path, commit: &str) -> Result<Commit, String> {
        let list = crate::own_lane::git(root, &["ls-tree", "-r", "-l", "-z", commit])?;
        let (mut names, mut bytes) = (String::new(), 0);
        for line in list.split(|b| *b == 0) {
            let line = String::from_utf8_lossy(line);
            let Some((about, path)) = line.split_once('\t') else { continue };
            let about: Vec<&str> = about.split_whitespace().collect();
            let [mode, "blob", _, size] = about[..] else { continue };
            let size = size.parse::<u64>().unwrap_or(u64::MAX);
            if says_something(mode, path, size) {
                bytes += size;
                names.push_str(path);
                names.push('\0');
            }
        }
        if bytes > MOST_BYTES || names.matches('\0').count() > MOST_FILES {
            return Err("the branch that the pull request goes to has too many scripts".to_string());
        }
        let place = store.join("ci-door");
        crate::private::make_folder(&place).map_err(|e| crate::fsio::io_error(&place, &e))?;
        let there = Commit(place.join(crate::door_secrets::word("base-")?));
        crate::private::make_folder(&there.files()).map_err(|e| crate::fsio::io_error(&there.0, &e))?;
        let git = |at: &Path, words: &[&str], input: &str| {
            let mut command = Command::new("git");
            repo_steps::without_settings(&mut command);
            command.env("GIT_INDEX_FILE", there.0.join("index")).arg("-C").arg(at).args(words);
            crate::github_git::fed(&mut command, input).map_err(|e| format!("git: {e}"))?.ok_or_else(|| format!("git {} of the branch that the pull request goes to", words.first().unwrap_or(&"")))
        };
        git(root, &["read-tree", commit], "")?;
        git(root, &["checkout-index", "-z", "--stdin", &format!("--prefix={}/", there.files().display())], &names)?;
        git(&there.files(), &["init", "-q"], "")?;
        Ok(there)
    }
}

impl Drop for Commit {
    fn drop(&mut self) {
        let _ = crate::own_lane::remove_tree(&self.0);
    }
}

/// Whether a file of a commit is one of those that the reading looks at: the workflows and actions, scripts, and what names a registry.
fn says_something(mode: &str, path: &str, size: u64) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    if !matches!(mode, "100644" | "100755") {
        return false;
    }
    if azci_generate::names_packages(name) {
        return size <= LARGEST_LOCK;
    }
    let ends = [".sh", ".bash", ".py", ".ps1", ".js", ".mjs", ".cjs", ".ts", ".yml", ".yaml", ".rb", ".pl", "package.json"];
    size <= LARGEST_SCRIPT && (mode == "100755" || ends.iter().any(|end| name.ends_with(end)))
}

#[cfg(test)]
#[path = "azci_derive_test.rs"]
mod tests;
