//! The targets of `azci cache pull`: `ci:push`, `ci:pr`, `ci` or a workflow file name what a machine needs from the shared cache.
//!
//! The target is read as `azci check` reads it: the workflow files it starts, the jobs of each file, the programs and actions of their
//! steps. From that come
//!
//! * the ecosystems of the entries the jobs make and read (`cargo` and `rustc` make `rust`, `go` makes `go`),
//! * the crates of the `Cargo.lock` files of the checkout, which pick the entries of `rust`; the entries of every other named
//!   ecosystem are taken whole,
//! * the tools of the tool store whose programs the jobs run (a program that the tool list marks ok or patched),
//! * the restore lines of the step cache of the jobs, as `azci check` shows them.
//!
//! The pull of the entries goes through [`crate::cache_pull`]: the same list, the same judgement of each entry, the same pace.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    cache::RUST,
    cache_pull::{pairs_of_lock, Wanted},
    catalogue::{Catalogue, State},
    check::{self, Need, Verdict},
    ci_files,
    ci_ref::RunRef,
    ci_run,
    event::Event,
    step_plan::{self, Cache},
};

/// Programs and actions that say which ecosystem the entries of a job belong to.
static ECOSYSTEMS: [(&str, &str); 7] = [
    ("cargo", RUST),
    ("rustc", RUST),
    ("dtolnay/rust-toolchain", RUST),
    ("actions-rs/toolchain", RUST),
    ("actions-rs/cargo", RUST),
    ("go", "go"),
    ("actions/setup-go", "go"),
];

/// Folders that a search for lock files leaves out.
static SKIPPED_FOLDERS: [&str; 3] = ["target", ".git", "node_modules"];
/// The deepest folder (counted from the checkout) that holds a lock file that is read.
const DEEPEST_LOCK: usize = 4;
/// The most lock files that are read.
const MOST_LOCKS: usize = 64;

/// The ecosystem that a program or an action stands for.
pub fn ecosystem_of(what: &str) -> Option<&'static str> {
    ECOSYSTEMS.iter().find(|(name, _)| *name == what).map(|(_, ecosystem)| *ecosystem)
}

/// Whether the word names an event (`ci`, `ci:push`, `ci:pr`, ...) and not a file.
pub fn is_event_word(word: &str) -> bool {
    word == "ci" || word.starts_with("ci:")
}

/// The files, the event and the ref that a target comes to.
#[derive(Debug, Default)]
pub struct Chosen {
    pub files: Vec<PathBuf>,
    pub event: Option<Event>,
    pub at: Option<RunRef>,
    /// One line for each file that the event does not start.
    pub notes: Vec<String>,
}

/// The workflow files of a target. An event word reads the checkout `root` (the folder with `.github/workflows` above the current folder
/// when none is given), a file name is the file.
pub fn choose(word: &str, root: Option<&Path>) -> Result<Chosen, String> {
    if !is_event_word(word) {
        return Ok(Chosen { files: vec![PathBuf::from(word)], ..Chosen::default() });
    }
    let word = if word == "ci" { ci_files::DEFAULT_WORD } else { word };
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => check::repo_root().ok_or("no .github/workflows here; name a workflow file")?,
    };
    let name = ci_files::event_of(word)?;
    let at = ci_run::ref_of(&ci_run::Arguments::default(), &root, Some(&name), &ci_run::variable)?.0;
    let selection = ci_files::select(&root, &name, at.as_ref())?;
    if selection.files.is_empty() {
        return Err(format!("{word} starts no workflow file here:\n  {}", selection.notes.join("\n  ")));
    }
    Ok(Chosen { files: selection.files, event: Event::from_args(Some(&name), &[])?, at, notes: selection.notes })
}

/// What the jobs of a target need.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// The workflow files that were read, as shown.
    pub files: Vec<String>,
    /// The ecosystems the programs and actions of the jobs stand for.
    pub ecosystems: BTreeSet<String>,
    /// The `Cargo.lock` files that were read, as shown, when a job builds `rust`.
    pub locks: Vec<String>,
    /// The (crate, version) pairs of those files.
    pub pairs: BTreeSet<(String, String)>,
    /// The names of the tools whose programs the jobs run.
    pub tools: BTreeSet<String>,
    /// The restore lines of the step cache.
    pub steps: Vec<String>,
    pub notes: Vec<String>,
}

impl Needs {
    /// The entries of the shared cache that this need names.
    pub fn wanted(&self) -> Wanted {
        Wanted::Targets { pairs: self.pairs.clone(), whole: self.ecosystems.iter().filter(|e| e.as_str() != RUST).cloned().collect() }
    }

    /// The lines that say what was read and what it comes to.
    pub fn lines(&self, word: &str) -> Vec<String> {
        let list = |set: &BTreeSet<String>| if set.is_empty() { "none".to_string() } else { set.iter().cloned().collect::<Vec<_>>().join(", ") };
        let mut lines = vec![format!(
            "pull: {word} reads {} workflow {}; the jobs make entries of the ecosystems {}; {} Cargo.lock {} name {} crates; {} tools of the tool store",
            self.files.len(),
            if self.files.len() == 1 { "file" } else { "files" },
            list(&self.ecosystems),
            self.locks.len(),
            if self.locks.len() == 1 { "file" } else { "files" },
            self.pairs.len(),
            self.tools.len()
        )];
        lines.extend(self.notes.iter().map(|note| format!("pull: {note}")));
        lines
    }
}

/// The `Cargo.lock` files below the checkout, in the order of their names: up to [`DEEPEST_LOCK`] folders deep, links and the folders of
/// [`SKIPPED_FOLDERS`] left out, at most [`MOST_LOCKS`].
pub fn lock_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_path_buf(), 0usize)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(listing) = fs::read_dir(&folder) else { continue };
        let mut names: Vec<_> = listing.filter_map(Result::ok).collect();
        names.sort_by_key(|e| e.file_name());
        for entry in names {
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_file() && name == "Cargo.lock" {
                found.push(entry.path());
            } else if kind.is_dir() && depth < DEEPEST_LOCK && !SKIPPED_FOLDERS.contains(&name.as_str()) {
                folders.push((entry.path(), depth + 1));
            }
        }
    }
    found.sort();
    found.truncate(MOST_LOCKS);
    found
}

/// Reads the workflow files of a target the way `azci check` does and collects what the jobs need.
pub fn walk(chosen: &Chosen, catalogue: &Catalogue, cache: &mut dyn Cache) -> Result<Needs, String> {
    let mut needs = Needs { notes: chosen.notes.clone(), ..Needs::default() };
    let mut checkout: Option<PathBuf> = None;
    for file in &chosen.files {
        let (workflow, root) = check::read_for(file, chosen.event.as_ref(), chosen.at.as_ref(), false)?;
        let report = check::check(&workflow, catalogue, root.as_deref());
        needs.files.push(file.display().to_string());
        for finding in report.findings.iter().filter(|f| matches!(f.kind, Need::Program | Need::Action)) {
            if let Some(ecosystem) = ecosystem_of(&finding.what) {
                needs.ecosystems.insert(ecosystem.to_string());
            }
            if finding.kind == Need::Program && finding.verdict <= Verdict::Patched {
                if let Some(entry) = catalogue.tool_of(&finding.what).filter(|entry| matches!(entry.state, State::Built)) {
                    needs.tools.insert(entry.name.clone());
                }
            }
        }
        if let Some(root) = root.as_deref() {
            let run = step_plan::Run::for_event(root, chosen.event.as_ref().map(|e| e.name.as_str()), chosen.at.as_ref().map(RunRef::full), Vec::new());
            needs.steps.extend(step_plan::lines_for(&workflow, root, cache, &run));
        }
        checkout = checkout.or(root);
    }
    if needs.ecosystems.contains(RUST) {
        match checkout {
            Some(root) => read_locks(&root, &mut needs),
            None => needs.notes.push("the checkout of the workflow files is not known, so no Cargo.lock is read".to_string()),
        }
    }
    Ok(needs)
}

/// Adds the packages of every `Cargo.lock` below `root` to the need.
fn read_locks(root: &Path, needs: &mut Needs) {
    for lock in lock_files(root) {
        let shown = lock.strip_prefix(root).unwrap_or(&lock).display().to_string();
        match fs::read_to_string(&lock).map_err(|e| e.to_string()).and_then(|text| pairs_of_lock(&text)) {
            Ok(pairs) => {
                needs.pairs.extend(pairs);
                needs.locks.push(shown);
            }
            Err(why) => needs.notes.push(format!("{shown}: {why}")),
        }
    }
    if needs.locks.is_empty() {
        needs.notes.push("the jobs build rust and the checkout holds no Cargo.lock, so no crate is named".to_string());
    }
}

/// What became of the tools of a target.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Tools {
    /// The jobs run no program of the tool store.
    NoneNamed,
    /// A dry pull: these would come.
    WouldCome(Vec<String>),
    /// They are on this machine; `ready` counts the folders that were made ready.
    Here { names: Vec<String>, ready: usize },
    /// They are not on this machine, and why.
    NotBrought { names: Vec<String>, why: String },
}

impl Tools {
    /// The line that says it, for the terminal.
    pub fn line(&self) -> Option<String> {
        match self {
            Tools::NoneNamed => None,
            Tools::WouldCome(names) => Some(format!("pull (dry): the tool store would give {} tools: {}", names.len(), names.join(", "))),
            Tools::Here { names, ready } => Some(format!("pull: {ready} tools of the tool store are on this machine: {}", names.join(", "))),
            Tools::NotBrought { names, why } => Some(format!("pull: the tools {} were not brought: {why}", names.join(", "))),
        }
    }

    /// The exit code of the pull: a target whose tools are missing is not ready.
    pub fn code(&self) -> u8 {
        match self {
            Tools::NoneNamed | Tools::WouldCome(_) | Tools::Here { .. } => 0,
            Tools::NotBrought { .. } => 1,
        }
    }
}

/// Brings the tools of a target through `bring`, which returns how many it made ready. A dry pull only names them.
pub fn bring_tools(needs: &Needs, dry: bool, bring: &dyn Fn(&[String]) -> Result<usize, String>) -> Tools {
    let names: Vec<String> = needs.tools.iter().cloned().collect();
    if names.is_empty() {
        return Tools::NoneNamed;
    }
    if dry {
        return Tools::WouldCome(names);
    }
    match bring(&names) {
        Ok(ready) => Tools::Here { names, ready },
        Err(why) => Tools::NotBrought { names, why },
    }
}

#[cfg(test)]
#[path = "cache_pull_target_test.rs"]
mod tests;
