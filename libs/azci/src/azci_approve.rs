//! `azci config`: what the azci.json of a repository asks for, and what the owner of this machine has approved of it.
//!
//! An approval is for a line word for word and for one repository, and it stays: a line that comes back is not asked again, a line that changed
//! is a new question. For a pull request the file of the branch it goes to counts, never the one that it brings.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use azul_crypto::{hash::sha256_parts, vectors::encode_hex as hex};
use serde_json::{json, Map, Value};

use crate::{
    azci_json::{self, Ask, File, Rules},
    ci_ref::RunRef,
    git::{Repository, Trouble},
    job::Store,
};

const LARGEST: u64 = 4 << 20;
const USAGE: &str = "usage: azci config [show | approve [CODE] | forget | check | generate [--check | --yes] | schema]";

/// What a person switched in AzWorkspace for one repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
}

impl Switch {
    pub const fn word(self) -> &'static str {
        match self {
            Switch::On => "on",
            Switch::Off => "off",
        }
    }

    fn parse(word: &str) -> Option<Switch> {
        [Switch::On, Switch::Off].into_iter().find(|switch| switch.word() == word)
    }

    pub const fn is_on(self) -> bool {
        match self {
            Switch::On => true,
            Switch::Off => false,
        }
    }

    pub const fn other(self) -> Switch {
        match self {
            Switch::On => Switch::Off,
            Switch::Off => Switch::On,
        }
    }
}

/// Whether the results of the runs are written beside the commits, on the server of the repository. Nobody asked for it: they are not, whatever token
/// or sign-in there is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub enum CommitStatus {
    #[default]
    NotAsked,
    /// azci.json asks for it, and the owner of this machine has not approved the line.
    Waits,
    /// azci.json asks for it, and the line is approved.
    InFile,
    /// What a person switched here goes before the file.
    Switched(Switch),
}

impl CommitStatus {
    fn of(switched: Option<Switch>, rules: &Rules) -> CommitStatus {
        match switched {
            Some(switch) => CommitStatus::Switched(switch),
            None if rules.tells_commits() => CommitStatus::InFile,
            None if rules.waiting.contains(&Ask::CommitStatus) => CommitStatus::Waits,
            None => CommitStatus::NotAsked,
        }
    }

    pub const fn is_on(self) -> bool {
        match self {
            CommitStatus::NotAsked | CommitStatus::Waits => false,
            CommitStatus::InFile => true,
            CommitStatus::Switched(switch) => switch.is_on(),
        }
    }
}

/// What was approved for one repository, on this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Approvals {
    file: PathBuf,
    /// `github.com/owner/name`, or the folder of a repository that was cloned from nowhere.
    pub repository: String,
    pub lines: BTreeSet<String>,
    /// The results beside the commits, when a person switched them.
    pub commit_status: Option<Switch>,
}

/// What a repository is called here. The answer comes from git on this machine; nothing that a job says is asked.
fn name_of(root: &Path) -> Result<String, String> {
    if matches!(crate::ci_ref::git_folder(root), crate::ci_ref::GitFolder::NotFollowed) {
        return Err(format!("{}: its .git is on another computer or cannot be read", root.display()));
    }
    if let Some(origin) = crate::github::origin(root) {
        return Ok(origin);
    }
    // the worktrees of one repository share this folder
    let folder = match Repository::at(root) {
        Ok(repository) => repository.common,
        Err(Trouble::NoRepository(_)) => root.to_path_buf(),
        Err(why) => return Err(why.into()),
    };
    folder.canonicalize().map(|path| path.display().to_string()).map_err(|e| crate::fsio::io_error(&folder, &e))
}

impl Approvals {
    /// Reads them for the repository of the checkout `root`. A file that cannot be read is an error: nothing is taken for approved or for new.
    pub fn of(store: &Path, root: &Path) -> Result<Approvals, String> {
        let repository = name_of(root)?;
        let file = store.join("approved").join(format!("{}.json", hex(&sha256_parts(&[repository.as_bytes()])[..16])));
        if std::fs::symlink_metadata(&file).is_err() {
            return Ok(Approvals { file, repository, ..Approvals::default() });
        }
        let bad = || format!("{}: that is no list of approvals", file.display());
        crate::private::check_file(&file)?;
        let value: Value = serde_json::from_str(&crate::fsio::read_text_capped(&file, LARGEST)?).map_err(|_| bad())?;
        if value["repository"] != json!(repository) {
            return Err(bad());
        }
        let lines = value["lines"].as_array().ok_or_else(bad)?.iter().map(|one| one["line"].as_str().map(str::to_string).ok_or_else(bad)).collect::<Result<_, _>>()?;
        let commit_status = match &value["commit_status"] {
            Value::Null => None,
            word => Some(word.as_str().and_then(Switch::parse).ok_or_else(bad)?),
        };
        Ok(Approvals { file, repository, lines, commit_status })
    }

    /// Changes the file. What another azci wrote into it meanwhile stays.
    fn change(&self, edit: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
        let folder = self.file.parent().ok_or("the approvals have no folder")?;
        crate::private::make_folder(folder).map_err(|e| crate::fsio::io_error(folder, &e))?;
        crate::fsio::locked(&folder.join("lock"), || {
            let mut kept = if std::fs::symlink_metadata(&self.file).is_err() {
                Map::from_iter([("repository".to_string(), json!(self.repository)), ("lines".to_string(), json!([]))])
            } else {
                match serde_json::from_str(&crate::fsio::read_text_capped(&self.file, LARGEST)?) {
                    Ok(Value::Object(kept)) if kept.get("lines").is_some_and(Value::is_array) => kept,
                    Ok(_) | Err(_) => return Err(format!("{}: that is no list of approvals", self.file.display())),
                }
            };
            edit(&mut kept);
            let text = serde_json::to_string_pretty(&kept).map_err(|e| e.to_string())?;
            crate::fsio::write_private(&self.file, format!("{text}\n"))
        })
    }

    /// Keeps more lines.
    pub fn add(&mut self, new: &[String]) -> Result<(), String> {
        let at = crate::clock::iso_time(crate::clock::now_ms());
        let more: Vec<Value> = new.iter().filter(|line| !self.lines.contains(*line)).map(|line| json!({"line": line, "at": at})).collect();
        self.change(|kept| {
            if let Some(Value::Array(lines)) = kept.get_mut("lines") {
                lines.extend(more);
            }
        })?;
        self.lines.extend(new.iter().cloned());
        Ok(())
    }

    /// Keeps what a person switched about the results beside the commits.
    pub fn switch_commit_status(&mut self, to: Switch) -> Result<(), String> {
        self.change(|kept| {
            kept.insert("commit_status".to_string(), json!(to.word()));
        })?;
        self.commit_status = Some(to);
        Ok(())
    }
}

/// The short name of exactly these lines of this repository: who approves types it, so a file that changed in between is not approved with it.
fn code_of(repository: &str, lines: &[String]) -> String {
    let mut parts: Vec<&[u8]> = vec![repository.as_bytes()];
    for line in lines {
        parts.extend([&b"\n"[..], line.as_bytes()]);
    }
    hex(&sha256_parts(&parts)[..16])
}

/// What counts for a run.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    pub file: Option<File>,
    pub rules: Rules,
    pub repository: String,
    /// Something was approved for the repository, now or before.
    pub known: bool,
    pub commit_status: CommitStatus,
    /// What a report says about the file, one line each.
    pub notes: Vec<String>,
}

/// The commit of the branch that a pull request goes to, as this clone has it.
pub fn base_commit(root: &Path, base: &str) -> Option<String> {
    let repository = Repository::at(root).ok()?;
    [format!("refs/remotes/origin/{base}"), format!("refs/heads/{base}")].iter().find_map(|name| repository.line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{name}^{{commit}}")]).ok())
}

/// The rules for a run in the checkout `root`. `pull` is set for the run of a pull request, with the ref when it is known.
pub fn load(store: &Path, root: &Path, pull: Option<Option<&RunRef>>) -> Result<Loaded, String> {
    load_of(store, root, root, pull)
}

/// [`load`] for a checkout whose repository is the one that git finds in the folder `clone`.
pub fn load_of(store: &Path, root: &Path, clone: &Path, pull: Option<Option<&RunRef>>) -> Result<Loaded, String> {
    let approvals = Approvals::of(store, clone)?;
    let mut notes = Vec::new();
    if let Some(old) = [".azci/hooks", ".azci/docker-images.toml"].iter().find(|old| root.join(old).exists()) {
        notes.push(format!("{old} is not read: the settings of azci are in azci.json"));
    }
    let file = match pull {
        None => azci_json::of(root)?,
        Some(at) => match at.and_then(RunRef::base).and_then(|base| Some((base, base_commit(root, base)?))) {
            Some((base, commit)) => {
                let file = azci_json::at_commit(root, &commit)?;
                if file.is_some() {
                    notes.push(format!("the azci.json of {base} counts for a pull request into it"));
                }
                file
            }
            None => {
                if azci_json::of(root)?.is_some() {
                    notes.push("azci.json opens nothing: the branch that the pull request goes to is not known here (--base BRANCH says it)".to_string());
                }
                None
            }
        },
    };
    let rules = Rules::of(file.as_ref(), &approvals.lines);
    if !rules.waiting.is_empty() {
        let lines: Vec<String> = rules.waiting.iter().map(Ask::to_string).collect();
        notes.push(format!("not approved, so it does nothing: {} (azci config approve)", lines.join("; ")));
    }
    let commit_status = CommitStatus::of(approvals.commit_status, &rules);
    Ok(Loaded { file, rules, known: !approvals.lines.is_empty(), commit_status, repository: approvals.repository, notes })
}

/// The sheet: what is new, what was approved.
fn sheet(loaded: &Loaded) -> String {
    let mut out = vec![format!("azci.json of {}", loaded.repository)];
    let mut part = |title: &str, asks: &mut dyn Iterator<Item = String>| {
        let lines: Vec<String> = asks.map(|line| format!("  {line}")).collect();
        if !lines.is_empty() {
            out.push(title.to_string());
            out.extend(lines);
        }
    };
    part("new:", &mut loaded.rules.waiting.iter().map(Ask::to_string));
    part("approved:", &mut loaded.rules.asks.iter().map(Ask::to_string));
    let placed = loaded.rules.stand_ins.iter().filter(|(_, hosts)| hosts.is_empty()).map(|(name, _)| format!("the secret {name} goes nowhere"));
    part("closed:", &mut placed.into_iter());
    if out.len() == 1 {
        out.push("it asks for nothing".to_string());
    }
    out.join("\n")
}

/// `azci config ...`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if words == ["schema"] {
        crate::say(azci_json::SCHEMA.trim_end());
        return Ok(0);
    }
    if let ["generate", rest @ ..] = &words[..] {
        return crate::azci_generate::command(&crate::runner::checkout_root()?, rest, &mut crate::secrets::ask_on_the_terminal);
    }
    if !matches!(words[..], [] | ["show"] | ["check"] | ["forget"] | ["approve"] | ["approve", _]) {
        return Err(USAGE.to_string());
    }
    let root = crate::runner::checkout_root()?;
    if words == ["forget"] {
        return forget(&store.root, &root, &mut crate::secrets::ask_on_the_terminal);
    }
    let loaded = load(&store.root, &root, None)?;
    let new: Vec<String> = loaded.rules.waiting.iter().map(Ask::to_string).collect();
    let code = code_of(&loaded.repository, &new);
    match words[..] {
        [] | ["show"] => {
            crate::say(&if loaded.file.is_some() { sheet(&loaded) } else { format!("{} has no azci.json", loaded.repository) });
            match loaded.commit_status {
                CommitStatus::Switched(switch) => crate::say(&switched_line(switch)),
                CommitStatus::NotAsked | CommitStatus::Waits | CommitStatus::InFile => {}
            }
            if !new.is_empty() {
                crate::say(&format!("azci config approve {code}"));
            }
            Ok(0)
        }
        ["check"] => {
            new.iter().for_each(|line| crate::say(&format!("not approved: {line}")));
            crate::say(if loaded.file.is_some() { "azci.json is right" } else { "there is no azci.json" });
            Ok(u8::from(!new.is_empty()))
        }
        _ => {
            let agent = crate::agent::strict_caller().is_agent();
            approve(&store.root, &root, &loaded, words.get(1).copied(), agent, &mut crate::secrets::ask_on_the_terminal)
        }
    }
}

fn switched_line(switch: Switch) -> String {
    format!("the results beside the commits are {} (switched in AzWorkspace)", switch.word())
}

/// Forgets every approval of the repository, and what was switched for it: its secrets go into a job again as they did before it had an azci.json.
fn forget(store: &Path, root: &Path, confirm: &mut dyn FnMut(&str) -> Option<bool>) -> Result<u8, String> {
    let approvals = Approvals::of(store, root)?;
    let switched = approvals.commit_status.map(switched_line);
    let list: Vec<String> = approvals.lines.iter().chain(&switched).map(|line| format!("  {line}")).collect();
    if list.is_empty() {
        crate::say("nothing is approved");
        return Ok(0);
    }
    match confirm(&format!("approved for {}:\n{}\nForget all of it? Type yes:", approvals.repository, list.join("\n"))) {
        Some(true) => std::fs::remove_file(&approvals.file).map_err(|e| crate::fsio::io_error(&approvals.file, &e))?,
        Some(false) => return Err("nothing was changed".to_string()),
        None => return Err("nothing was changed: a person says yes at a terminal".to_string()),
    }
    crate::say(&format!("forgotten: {}", list.len()));
    Ok(0)
}

/// Approves the new lines: with their code, or after a yes at the terminal. An agent never does it alone.
fn approve(store: &Path, root: &Path, loaded: &Loaded, typed: Option<&str>, agent: bool, confirm: &mut dyn FnMut(&str) -> Option<bool>) -> Result<u8, String> {
    let new: Vec<String> = loaded.rules.waiting.iter().map(Ask::to_string).collect();
    if new.is_empty() {
        crate::say("there is nothing new to approve");
        return Ok(0);
    }
    let code = code_of(&loaded.repository, &new);
    if let Some(typed) = typed.filter(|typed| *typed != code) {
        return Err(format!("{typed} is not the code of these lines, it is {code}:\n{}", sheet(loaded)));
    }
    if typed.is_none() || agent {
        let question = format!("{}\nApprove what is new for this machine? Type yes:", sheet(loaded));
        match confirm(&question) {
            Some(true) => {}
            Some(false) => return Err("nothing was approved".to_string()),
            None => return Err(format!("nothing was approved: a person says yes at a terminal, or types azci config approve {code}\n{}", sheet(loaded))),
        }
    }
    let mut approvals = Approvals::of(store, root)?;
    approvals.add(&new)?;
    new.iter().for_each(|line| crate::say(&format!("approved: {line}")));
    Ok(0)
}

#[cfg(test)]
#[path = "azci_approve_test.rs"]
mod tests;
