//! `azci config`: what the azci.json of a repository opens, and what its owner has approved of it (`approval.rs`).
//!
//! Whoever adds a repository to a machine approves the azci.json that its main branch has at that moment. After that a commit on the main branch that
//! opens less, or the same, counts at once. One that opens more counts after one yes; until then the lines of before go on. The file of another branch or
//! of a pull request never opens anything.
//!
//! What counts is worked out once for a run, by the process that starts it, from the commits that azci has fetched itself ([`for_run`]). Its jobs get the
//! result and read none of it again.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use azul_crypto::{hash::sha256_parts, vectors::encode_hex as hex};
use serde_json::{json, Map, Value};

use crate::{
    approval::{self, Approval, HasFile, Holds, Hosts, Loaded, Shut, Withheld},
    azci_json::{self, told, Ask, Groups, JobRules, Rules, Who},
    branches::{Branches, Stands, Unseen},
    ci_ref::RunRef,
    git::{Repository, Trouble},
    job::Store,
    person::{Answer, Ask as AskPerson, Question},
    standing::KeptFor,
};

#[cfg(feature = "mesh")]
use crate::mesh::net::approved as records;

/// Without the keys of the network nothing can be signed, and nothing counts.
#[cfg(not(feature = "mesh"))]
mod records {
    use super::{Approval, Holds, Shut};

    pub fn find(_: &str) -> Result<Option<Approval>, Shut> {
        Err(Shut::NoKeys)
    }

    pub fn holds(_: &str) -> Result<Holds, String> {
        Ok(Holds::Here)
    }
}

const LARGEST: u64 = 4 << 20;
const USAGE: &str = "usage: azci config [show [--secrets] | generate [--check | --yes] | approve [OWNER/NAME@TAG] | forget | check | schema]";

static MISSING: &str = "azci.json is missing: run azci config generate";

/// Finds what was approved for a repository.
pub type Find<'a> = &'a dyn Fn(&str) -> Result<Option<Approval>, Shut>;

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

/// What a person switched for one repository on this machine, beside what was approved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    file: PathBuf,
    repository: String,
    /// The results beside the commits.
    pub commit_status: Option<Switch>,
}

/// What a repository is called here. The answer comes from git on this machine; nothing that a job says is asked.
pub fn name_of(root: &Path) -> Result<String, String> {
    if matches!(crate::ci_ref::git_folder(root), crate::ci_ref::GitFolder::NotFollowed) {
        return Err(format!("{}: its .git is on another computer or cannot be read", root.display()));
    }
    if let Some(origin) = crate::github::origin_as_written(root) {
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

impl Switches {
    /// Reads them for the repository of the checkout `root`. A file that cannot be read is an error.
    pub fn of(store: &Path, root: &Path) -> Result<Switches, String> {
        let repository = name_of(root)?;
        let file = store.join("switched").join(format!("{}.json", hex(&sha256_parts(&[repository.as_bytes()])[..16])));
        if std::fs::symlink_metadata(&file).is_err() {
            return Ok(Switches { file, repository, commit_status: None });
        }
        let bad = || format!("{}: that is no list of switches", file.display());
        crate::private::check_file(&file)?;
        let value: Value = serde_json::from_str(&crate::fsio::read_text_capped(&file, LARGEST)?).map_err(|_| bad())?;
        if value["repository"] != json!(repository) {
            return Err(bad());
        }
        let commit_status = match &value["commit_status"] {
            Value::Null => None,
            word => Some(word.as_str().and_then(Switch::parse).ok_or_else(bad)?),
        };
        Ok(Switches { file, repository, commit_status })
    }

    /// Changes the file. What another azci wrote into it meanwhile stays.
    fn change(&self, edit: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
        let folder = self.file.parent().ok_or("the switches have no folder")?;
        crate::private::make_folder(folder).map_err(|e| crate::fsio::io_error(folder, &e))?;
        crate::fsio::locked(&folder.join("lock"), || {
            let mut kept = if std::fs::symlink_metadata(&self.file).is_err() {
                Map::from_iter([("repository".to_string(), json!(self.repository))])
            } else {
                match serde_json::from_str(&crate::fsio::read_text_capped(&self.file, LARGEST)?) {
                    Ok(Value::Object(kept)) => kept,
                    Ok(_) | Err(_) => return Err(format!("{}: that is no list of switches", self.file.display())),
                }
            };
            edit(&mut kept);
            let text = serde_json::to_string_pretty(&kept).map_err(|e| e.to_string())?;
            crate::fsio::write_private(&self.file, format!("{text}\n"))
        })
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

/// The commit of the branch that a pull request goes to, as this clone has it.
pub fn base_commit(root: &Path, base: &str) -> Option<String> {
    let repository = Repository::at(root).ok()?;
    [format!("refs/remotes/origin/{base}"), format!("refs/heads/{base}")].iter().find_map(|name| repository.line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{name}^{{commit}}")]).ok())
}

/// Whether the branches are fetched before they are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fetch {
    Now,
    /// What was fetched last says it: for a look, which nobody waits for.
    No,
}

/// The rules for a look at the checkout `root`. `pull` is set for a pull request, with the ref when it is known.
pub fn load(store: &Path, root: &Path, pull: Option<Option<&RunRef>>) -> Result<Loaded, String> {
    load_of(store, root, root, pull, &recorded)
}

/// [`load`] for a checkout whose repository is the one that git finds in the folder `clone`, with the approvals that `find` gives ([`recorded`]).
pub fn load_of(store: &Path, root: &Path, clone: &Path, pull: Option<Option<&RunRef>>, find: Find) -> Result<Loaded, String> {
    look(store, root, clone, pull, Fetch::No, find).map(|(loaded, _)| loaded)
}

/// What was approved for a repository, as it counts on this machine.
pub fn recorded(repository: &str) -> Result<Option<Approval>, Shut> {
    records::find(repository)
}

/// What the files of a run are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Files {
    /// Those of this commit, which azci has put there itself.
    Of(String),
    /// A folder of the person, which git calls unchanged since this commit. Every file is read before a secret goes there.
    InFolder(String),
    /// Something else: a change that no commit has, or files that somebody can still write to.
    Other,
}

/// The rules for a run, with the branches as the server has them now, and on which of them its files are.
pub fn for_run(store: &Path, root: &Path, pull: Option<Option<&RunRef>>, files: &Files) -> Result<(Loaded, Stands), String> {
    for_run_with(store, root, pull, files, &records::find)
}

fn for_run_with(store: &Path, root: &Path, pull: Option<Option<&RunRef>>, files: &Files, find: Find) -> Result<(Loaded, Stands), String> {
    let (loaded, seen) = look(store, root, root, pull, Fetch::Now, find)?;
    let stands = seen.stands(root, pull.is_some(), files, &loaded)?;
    Ok((loaded, stands))
}

/// What a look at a repository found.
struct Seen {
    main: Option<String>,
    branches: Option<Branches>,
    /// `None`: it was not tried.
    fetched: Option<Result<(), Unseen>>,
}

impl Seen {
    /// `root`: the folder of the files.
    fn stands(&self, root: &Path, pull: bool, files: &Files, loaded: &Loaded) -> Result<Stands, String> {
        if pull {
            return Ok(Stands::Pull);
        }
        let main = match (&self.main, &loaded.shut) {
            (Some(main), None) => main,
            (_, Some(shut)) => return Ok(Stands::Shut(shut.clone())),
            (None, None) => return Ok(Stands::Shut(Shut::NoRecord)),
        };
        let (Files::Of(commit) | Files::InFolder(commit), Some(branches)) = (files, &self.branches) else { return Ok(Stands::Files) };
        if let Some(Err(why)) = &self.fetched {
            return Ok(Stands::NotKnown(why.clone()));
        }
        let stands = branches.stands(commit, main, &loaded.rules.branches())?;
        let is_whole = !stands.gives_secrets() || !matches!(files, Files::InFolder(_)) || branches.keeps_files_of(root, commit)?;
        Ok(if is_whole { stands } else { Stands::Files })
    }
}

/// The branches that a record names besides the main one, whatever counts of it now.
fn named_in(approval: &Approval) -> Vec<String> {
    approval.asks.iter().filter_map(|ask| if let Ask::Branch(name) = ask { Some(name.clone()) } else { None }).collect()
}

fn look(store: &Path, root: &Path, clone: &Path, pull: Option<Option<&RunRef>>, fetch: Fetch, find: Find) -> Result<(Loaded, Seen), String> {
    let switches = Switches::of(store, clone)?;
    let repository = switches.repository.clone();
    let mut notes = Vec::new();
    if let Some(old) = [".azci/hooks", ".azci/docker-images.toml"].iter().find(|old| root.join(old).exists()) {
        notes.push(format!("{old} is not read: the settings of azci are in azci.json"));
    }
    let found = find(&repository);
    let mut branches = match Branches::of_clone(store, clone) {
        Ok(branches) => Some(branches),
        Err(Trouble::NoRepository(_)) => None,
        Err(why) => return Err(why.into()),
    };
    let mut fetched = None;
    if let (Ok(Some(approval)), Some(held)) = (&found, branches.as_mut()) {
        let more = named_in(approval);
        let mut bring = || -> Result<(), Unseen> {
            if fetch == Fetch::Now {
                let head = held.refresh(None, &approval.main, &more)?;
                if head != approval.main {
                    notes.push(format!("the main branch of {repository} is {head} now, and {} counts until that is approved (azci config approve)", approval.main));
                }
            }
            if let Some(own) = held.beside(store, &approval.commit, &approval.main, (fetch == Fetch::Now).then_some(more.as_slice()))? {
                *held = own;
            }
            if fetch == Fetch::Now { held.ready_to_count(None, &approval.commit, &approval.main).map_err(Unseen::NoWay) } else { Ok(()) }
        };
        let done = bring();
        if let Err(why) = &done {
            notes.push(format!("{repository}: {why}"));
        }
        fetched = (fetch == Fetch::Now).then_some(done);
    }
    let file = match pull {
        None => {
            let file = azci_json::of(root)?;
            file.iter().try_for_each(|file| file.check_jobs(&azci_json::text_in(root)))?;
            file
        }
        Some(at) => match at.and_then(RunRef::base).and_then(|base| Some((base, base_commit(root, base)?))) {
            Some((base, commit)) => {
                let file = azci_json::text_at(root, &commit)?.map(|text| azci_json::read(&text)).transpose()?;
                // the jobs of the branch that the change goes to: the change can have others
                file.iter().try_for_each(|file| file.check_jobs(&azci_json::text_in_commit(root, &commit)))?;
                if file.is_some() {
                    notes.push(format!("the azci.json of {base} counts for a pull request into it"));
                }
                file
            }
            None => {
                if azci_json::of(root)?.is_some() {
                    notes.push("azci.json is closed: name the branch that the pull request goes to (--base BRANCH)".to_string());
                }
                None
            }
        },
    };
    let counted = approval::count(found.as_ref().map(Option::as_ref).map_err(Clone::clone), branches.as_ref(), file.as_ref());
    let approval = found.ok().flatten();
    let rules = Rules::of(file.as_ref(), counted.met, &counted.once);
    let groups = file.as_ref().map(|file| file.groups.clone()).unwrap_or_default();
    if !rules.waiting.is_empty() {
        // every host by its name: the group of a file that nobody has approved says nothing
        let text = |lines: BTreeSet<Ask>| told(&lines, &Groups::new()).lines.join("; ");
        let (on_main, elsewhere): (BTreeSet<Ask>, BTreeSet<Ask>) = rules.waiting.iter().cloned().partition(|ask| counted.new_on_main.contains(ask));
        match (&counted.shut, &approval) {
            (Some(Shut::NoRecord), _) => notes.push("azci.json waits for approval (azci config approve)".to_string()),
            (Some(shut), _) => notes.push(format!("azci.json is closed: {shut}")),
            (None, Some(approval)) => {
                if !on_main.is_empty() {
                    notes.push(format!("new, waits for approval: {} (azci config approve)", text(on_main)));
                }
                if !elsewhere.is_empty() {
                    notes.push(format!("counts once the azci.json of {} has it: {}", approval.main, text(elsewhere)));
                }
            }
            (None, None) => {}
        }
    }
    let commit_status = CommitStatus::of(switches.commit_status, &rules);
    let has = |is_there: bool| if is_there { HasFile::Yes } else { HasFile::No };
    let was_approved = approval.as_ref().filter(|approval| approval.file.is_some());
    // whoever pushes a branch without the file gets no other hosts for it
    let known = has(was_approved.is_some() || counted.on_main == HasFile::Yes || (file.is_none() && approval.is_none() && branches.as_ref().is_some_and(Branches::main_has_file)));
    if file.is_none() && known == HasFile::Yes && matches!(counted.shut, None | Some(Shut::NoRecord)) {
        let main = was_approved.map_or("the main branch", |approval| approval.main.as_str());
        notes.push(format!("every host is closed: {main} has an azci.json, and these files lack it"));
    }
    let loaded = Loaded { file: has(file.is_some()), rules, repository, known, shut: counted.shut, hosts: Hosts::NotRead, withheld: Vec::new(), notes, kept_for: KeptFor::Unsaid, commit_status, groups };
    Ok((loaded, Seen { main: approval.map(|approval| approval.main), branches, fetched }))
}

/// The secrets of a run. `named`: those that the command line names. `by_person`: a person typed it, who may give this run what no branch gives.
/// `from`: those that azci.json takes out of a store. The rules know no other secret afterwards.
pub fn give(loaded: &mut Loaded, stands: &Stands, named: &[String], by_person: bool, from: &[String]) -> BTreeSet<String> {
    let mut given: BTreeSet<String> = BTreeSet::new();
    let is_free = |name: &String| stands.gives_secrets() || (by_person && named.contains(name));
    let mut asked: BTreeSet<&String> = named.iter().chain(from).collect();
    let site = loaded.rules.deploy().map(|to| to.secret.clone());
    asked.extend(&site);
    for name in asked {
        if is_free(name) {
            given.insert(name.clone());
        } else {
            loaded.withheld.push(Withheld { secret: name.clone(), stands: stands.clone() });
        }
    }
    loaded.rules.with_secrets_only(&given);
    // an environment is opened for the commits that the approval speaks of, and for no pull request
    if !stands.gives_secrets() {
        loaded.rules.asks.retain(|ask| !matches!(ask, Ask::Environment(_)));
    }
    given
}

/// What a machine that sends a job says of the repository. The machine that takes it believes none of it: it works out all of it itself, and this can only
/// take something away.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sent {
    pub repository: String,
    pub commit: String,
    /// The sha384 of the azci.json of the job; without one there is none.
    pub file: Option<String>,
    /// Whether the main branch has one there: a job without it opens nothing then.
    pub known: HasFile,
    /// What counts there for this job. The hosts of the other jobs stay where they are.
    pub asks: BTreeSet<Ask>,
    /// The secrets that a person gave to this run by their names.
    pub by_person: BTreeSet<String>,
}

impl Sent {
    /// What goes with one job: the lines of the run without the hosts of the other jobs.
    pub fn of_job(&self, rules: &Rules, who: &Who) -> Sent {
        Sent { asks: rules.of_job(who).asks.clone(), ..self.clone() }
    }

    /// Its commit becomes a word of a command line.
    pub fn check(&self) -> Result<(), String> {
        let is_id = matches!(self.commit.len(), 40 | 64) && self.commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if is_id || self.commit.is_empty() { Ok(()) } else { Err("the workflow job names a commit that is none".to_string()) }
    }
}

/// Why a machine does not take a job for its azci.json or its secrets.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NotTaken {
    Shut(Shut),
    Withheld(Vec<Withheld>),
    /// A file or git gave an error.
    Broken(String),
}

impl std::fmt::Display for NotTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotTaken::Shut(shut) => write!(f, "{shut}"),
            NotTaken::Withheld(list) => write!(f, "{}", list.iter().map(Withheld::to_string).collect::<Vec<_>>().join("; ")),
            NotTaken::Broken(why) => write!(f, "{why}"),
        }
    }
}

impl From<NotTaken> for String {
    fn from(why: NotTaken) -> String {
        why.to_string()
    }
}

impl From<String> for NotTaken {
    fn from(why: String) -> NotTaken {
        NotTaken::Broken(why)
    }
}

/// The rules of the job `who` that another machine sent, worked out from its files in `root`, before a step runs. `who` is what this machine runs, and not
/// what the other one says of it. `secrets` are the names of those that came with it. A job that would get less than it needs is not taken: the machine that
/// sent it runs it elsewhere.
pub fn for_sent(store: &Path, root: &Path, sent: &Sent, who: &Who, secrets: &[String]) -> Result<Loaded<JobRules>, NotTaken> {
    for_sent_with(store, root, sent, who, secrets, &recorded)
}

/// [`for_sent`] with the approvals that `find` gives.
pub fn for_sent_with(store: &Path, root: &Path, sent: &Sent, who: &Who, secrets: &[String], find: Find) -> Result<Loaded<JobRules>, NotTaken> {
    for_sent_run(store, root, sent, secrets, find).map(|loaded| loaded.of_job(who))
}

fn for_sent_run(store: &Path, root: &Path, sent: &Sent, secrets: &[String], find: Find) -> Result<Loaded, NotTaken> {
    let text = azci_json::text_of(root)?;
    let here = text.as_deref().map(azci_json::digest_of);
    if here != sent.file {
        return Err(NotTaken::Shut(Shut::OtherFile { said: sent.file.clone(), here }));
    }
    let file = text.as_deref().map(azci_json::read).transpose()?;
    file.iter().try_for_each(|file| file.check_jobs(&azci_json::text_in(root)))?;
    let has = |is_there: bool| if is_there { HasFile::Yes } else { HasFile::No };
    let mut loaded = Loaded { file: has(file.is_some()), repository: sent.repository.clone(), ..Loaded::default() };
    let found = find(&sent.repository);
    loaded.known = has(sent.known == HasFile::Yes || matches!(&found, Ok(Some(approval)) if approval.file.is_some()));
    if sent.asks.is_empty() && secrets.is_empty() {
        // nothing to open and nothing to give: what the file closes is all there is to know
        loaded.shut = found.err();
        loaded.rules = Rules::of(file.as_ref(), azci_json::Met::default(), &azci_json::Once::default());
        return Ok(loaded);
    }
    let mut seen = Seen { main: None, branches: None, fetched: None };
    let address = (!Path::new(&sent.repository).is_absolute()).then(|| format!("https://{}", sent.repository));
    if let Ok(Some(approval)) = &found {
        let mut branches = Branches::of_address(store, &sent.repository, &approval.commit)?;
        let there = branches.refresh(address.as_deref(), &approval.main, &named_in(approval)).map(|_| ());
        branches.ready_to_count(address.as_deref(), &approval.commit, &approval.main)?;
        (seen.main, seen.fetched) = (Some(approval.main.clone()), Some(there));
        seen.branches = Some(branches);
    }
    let counted = approval::count(found.as_ref().map(Option::as_ref).map_err(Clone::clone), seen.branches.as_ref(), file.as_ref());
    if let Some(shut) = counted.shut {
        return Err(NotTaken::Shut(shut));
    }
    loaded.known = has(loaded.known == HasFile::Yes || counted.on_main == HasFile::Yes);
    let both = azci_json::Met { counts: azci_json::meet(&counted.met.counts, &sent.asks).counts, waiting: BTreeSet::new() };
    loaded.rules = Rules::of(file.as_ref(), both, &counted.once);
    if !secrets.is_empty() {
        let is_named = |name: &String| sent.by_person.contains(name);
        // every file is read for it, so only when a secret hangs on it
        let (files, were_read) = match (&seen.branches, secrets.iter().all(is_named), &seen.fetched) {
            (Some(branches), false, Some(Ok(()))) if matches!(branches.stands(&sent.commit, seen.main.as_deref().unwrap_or(""), &loaded.rules.branches())?, Stands::Main | Stands::Named(_)) => {
                if branches.has_files_of(address.as_deref(), root, &sent.commit)? { (Files::Of(sent.commit.clone()), true) } else { (Files::Other, false) }
            }
            _ => (Files::Of(sent.commit.clone()), false),
        };
        let stands = seen.stands(root, false, &files, &loaded)?;
        // what the main branch keeps is written by files that were looked at here
        if were_read && stands == Stands::Main {
            loaded.kept_for = KeptFor::Main;
        }
        let named: Vec<String> = sent.by_person.iter().filter(|name| secrets.contains(name)).cloned().collect();
        give(&mut loaded, &stands, &named, true, secrets);
        loaded.withheld.retain(|one| secrets.contains(&one.secret));
        if !loaded.withheld.is_empty() {
            return Err(NotTaken::Withheld(loaded.withheld));
        }
    }
    Ok(loaded)
}

/// Why the jobs of a repository may not run on the machine itself (`own_lane.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NotNative {
    /// The owner approved an azci.json without the line `native`.
    NoLine,
    /// It is approved and does not count for this commit: the commit lacks it, or the main branch took it out.
    Gone,
    /// Nothing is approved, or nothing of it counts.
    Shut(Shut),
}

impl std::fmt::Display for NotNative {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotNative::NoLine => write!(f, "the approved azci.json lacks the line \"native\""),
            NotNative::Gone => write!(f, "the azci.json of this commit, or the one of the main branch now, lacks the approved line \"native\""),
            NotNative::Shut(Shut::NoRecord) => write!(f, "nobody has approved it"),
            NotNative::Shut(shut) => write!(f, "{shut}"),
        }
    }
}

/// Whether the owner has approved the line `native` for `owner/name` on github.com. It is the one gate of the native lane, and `azci config forget` shuts it.
/// A run asks more: the line counts for the commit that it runs ([`Rules::limits`]).
pub fn native_lane(repository: &str, find: Find) -> Result<(), NotNative> {
    let approval = find(&format!("github.com/{}", repository.to_ascii_lowercase())).map_err(NotNative::Shut)?.ok_or(NotNative::Shut(Shut::NoRecord))?;
    if approval.asks.iter().any(|ask| matches!(ask, Ask::Native(_))) { Ok(()) } else { Err(NotNative::NoLine) }
}

/// What a yes would approve: the azci.json that the main branch has now, held against what counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub repository: String,
    pub holds: Holds,
    /// The main branch as the server names it now.
    pub main: String,
    /// The one that counts, when it is another one.
    pub main_was: Option<String>,
    /// The commit that changed the file last, and who made it.
    pub changed: Option<(String, String)>,
    /// Why the server was not asked: it is the main branch as this clone fetched it last.
    pub not_asked: Option<String>,
    /// The lines that are not approved.
    pub new: BTreeSet<Ask>,
    /// Those that count already.
    pub counts: BTreeSet<Ask>,
    /// The secrets that an approved file closed, and that this one says nothing about.
    pub freed: BTreeSet<String>,
    pub was: Option<Approval>,
    /// The groups of the file. What is approved are the hosts, for each job by itself.
    groups: Groups,
    next: Approval,
}

/// Whether a repository waits for a yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Waits {
    /// Nobody has added it.
    New,
    /// Its main branch opens more than was approved.
    More,
    No,
}

impl Proposal {
    /// For a repository that nobody has added yet. `text`: the azci.json of its main branch at `commit`.
    pub fn first(repository: &str, holds: Holds, main: &str, commit: &str, text: Option<&str>) -> Result<Proposal, String> {
        let next = Approval::of(repository, main, commit, text)?;
        let groups = text.map(azci_json::read).transpose()?.unwrap_or_default().groups;
        Ok(Proposal { repository: repository.to_string(), holds, main: main.to_string(), main_was: None, changed: None, not_asked: None, new: next.asks.clone(), counts: BTreeSet::new(), freed: BTreeSet::new(), was: None, groups, next })
    }

    /// The commit of the main branch that is approved.
    pub fn commit(&self) -> &str {
        &self.next.commit
    }

    /// Whether the jobs may run on the machine itself, once this is approved.
    pub fn is_native(&self) -> bool {
        self.next.asks.iter().any(|ask| matches!(ask, Ask::Native(_)))
    }

    pub fn has_file(&self) -> HasFile {
        if self.next.file.is_some() { HasFile::Yes } else { HasFile::No }
    }

    pub fn waits(&self) -> Waits {
        if self.was.is_none() {
            Waits::New
        } else if self.new.is_empty() && self.freed.is_empty() && self.main_was.is_none() {
            Waits::No
        } else {
            Waits::More
        }
    }

    /// What the person says yes to. The dialog shows all that the yes adds, page after page, and leaves out only what counts already.
    pub fn question(&self) -> Question {
        let told = told(&self.new, &self.groups);
        let main = format!("main branch {}", self.main);
        let freed = self.freed.iter().map(|name| format!("no longer hold back the secret {name}"));
        // what a name stands for is said before it is used
        let groups = told.groups.into_iter().map(|group| format!("the group {group}"));
        let what: Vec<String> = [main].into_iter().chain(self.about_the_file()).chain(freed).chain(groups).chain(told.lines).collect();
        Question::new(self.sheet(), &format!("approve {} for {}: {}", self.repository, self.for_whom(), what.join("; "))).or("approve it in AzWorkspace, or make the azci.json shorter")
    }

    fn for_whom(&self) -> &'static str {
        match self.holds {
            Holds::Here => "this machine",
            Holds::Network => "every machine of the network",
        }
    }

    /// Where the file comes from, and what a repository without one gets.
    fn about_the_file(&self) -> Vec<String> {
        let mut out = Vec::new();
        match (&self.next.file, &self.changed) {
            (None, _) => out.push("no azci.json: the jobs reach the hosts that the workflows name, and the secrets go to the commits of the main branch".to_string()),
            (Some(_), Some((commit, who))) => out.push(format!("azci.json of {commit} by {who}")),
            (Some(_), None) => {}
        }
        if let Some(was) = &self.main_was {
            out.push(format!("the main branch was {was}"));
        }
        if let Some(why) = &self.not_asked {
            out.push(format!("as this clone fetched it last: {why}"));
        }
        out
    }

    /// What it opens, in short: the hosts, the secrets and where they go, the branches, the size of a job.
    pub fn sheet(&self) -> String {
        let mut out = vec![format!("{}, main branch {}, for {}", self.repository, self.main, self.for_whom())];
        out.extend(self.about_the_file());
        let mut part = |title: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                out.push(title.to_string());
                out.extend(lines.into_iter().map(|line| format!("  {line}")));
            }
        };
        let freed = self.freed.iter().map(|name| format!("no longer hold back the secret {name}"));
        let (new, counts) = (told(&self.new, &self.groups), told(&self.counts, &self.groups));
        // what a name stands for is said before it is used
        part("groups:", new.groups.into_iter().chain(counts.groups).collect::<BTreeSet<_>>().into_iter().collect());
        part("new:", freed.chain(new.lines).collect());
        part("approved:", counts.lines);
        out.join("\n")
    }
}

/// Looks at the main branch of the repository of `clone`, as its server has it now.
pub fn propose(store: &Path, clone: &Path) -> Result<Proposal, String> {
    let holds = records::holds(&name_of(clone)?)?;
    propose_with(store, clone, holds, &records::find)
}

fn propose_with(store: &Path, clone: &Path, holds: Holds, find: Find) -> Result<Proposal, String> {
    let repository = name_of(clone)?;
    let was = find(&repository).map_err(|shut| shut.to_string())?;
    let mut branches = Branches::of_clone(store, clone)?;
    let (main, not_asked) = match branches.main_there() {
        Ok(main) => {
            branches.refresh(None, &main, &was.as_ref().map(named_in).unwrap_or_default()).map_err(|why| why.to_string())?;
            (main, None)
        }
        Err(why) => (branches.last_fetched().map_err(|_| why.clone())?, Some(why)),
    };
    let main_was = was.as_ref().map(|was| was.main.clone()).filter(|was| *was != main);
    if let Some(was) = was.as_ref().filter(|_| main_was.is_none()) {
        let more = named_in(was);
        if let Some(own) = branches.beside(store, &was.commit, &main, not_asked.is_none().then_some(more.as_slice())).map_err(|why| why.to_string())? {
            branches = own;
        }
        branches.ready_to_count(None, &was.commit, &main)?;
    }
    let tip = branches.tip(&main)?.ok_or_else(|| format!("{repository} has no commit on {main}"))?;
    branches.ready_to_read(None, &tip)?;
    let text = branches.text_at(&tip)?;
    let first = Proposal::first(&repository, holds, &main, &tip, text.as_deref())?;
    let file = text.as_deref().map(azci_json::read).transpose()?.unwrap_or_default();
    file.check_jobs(&|path| branches.text_of(None, &tip, path))?;
    let counted = match &was {
        Some(was) if main_was.is_none() => approval::count(Ok(Some(was)), Some(&branches), Some(&file)),
        // the lines of another branch open nothing on this one, and what they closed is shown when this one leaves it out
        Some(was) => approval::Counted { once: was.once.clone(), ..approval::count(Ok(None), None, Some(&file)) },
        None => approval::count(Ok(None), None, Some(&file)),
    };
    let freed = counted.once.secrets.difference(&first.next.once.secrets).chain(counted.once.keys.difference(&first.next.once.keys)).cloned().collect();
    let changed = match first.has_file() {
        HasFile::Yes => branches.changed_by(&tip)?,
        HasFile::No => None,
    };
    Ok(Proposal { main_was, changed, not_asked, new: counted.met.waiting, counts: counted.met.counts, freed, was, ..first })
}

/// The same for a repository that another machine cloned: `main`, `commit` and `text`, its azci.json, are what that machine read there. It says what is opened
/// and approves nothing: the machine that runs the jobs holds its own clone against the approval.
pub fn propose_there(repository: &str, main: &str, commit: &str, text: Option<&str>) -> Result<Proposal, String> {
    if !approval::is_id(commit) || !crate::ci_watch::ref_name_is_fine(&format!("refs/heads/{main}")) {
        return Err(format!("{repository}: that machine names no commit of a branch"));
    }
    let was = records::find(repository).map_err(|shut| shut.to_string())?;
    let first = Proposal::first(repository, records::holds(repository)?, main, commit, text)?;
    let Some(was) = was else { return Ok(first) };
    let main_was = Some(was.main.clone()).filter(|was| was != main);
    let (counts, new) = first.next.asks.iter().cloned().partition(|ask| main_was.is_none() && was.asks.contains(ask));
    let freed = was.once.secrets.difference(&first.next.once.secrets).chain(was.once.keys.difference(&first.next.once.keys)).cloned().collect();
    Ok(Proposal { main_was, new, counts, freed, was: Some(was), ..first })
}

/// Signs what was shown, and nothing else: when another approval was given meanwhile, none. Whoever calls this has the yes of a person.
#[cfg(feature = "mesh")]
pub fn accept(store: &Store, home: &crate::mesh::net::util::Home, proposal: &Proposal) -> Result<records::Kept, String> {
    records::keep(store, home, &proposal.repository, proposal.was.as_ref(), Some(&proposal.next))
}

#[cfg(feature = "mesh")]
fn accept_here(store: &Store, proposal: &Proposal) -> Result<(), String> {
    let home = crate::mesh::net::util::Home::open()?;
    match accept(store, &home, proposal)? {
        records::Kept::Here => {}
        records::Kept::Network { silent } if silent.is_empty() => {}
        records::Kept::Network { silent } => crate::say(&format!("not reached: {}", silent.join(", "))),
    }
    crate::say(&format!("approved: {}", proposal.repository));
    Ok(())
}

#[cfg(not(feature = "mesh"))]
fn accept_here(_: &Store, _: &Proposal) -> Result<(), String> {
    Err(Shut::NoKeys.to_string())
}

/// Shows a question and gives the answer; `None`: nobody is there to ask.
pub type Confirm<'a> = &'a mut dyn FnMut(&str) -> Option<bool>;

/// The one question before a repository is approved, with what it opens. There is no other way on a command line: no word on it, no variable and no pipe
/// says yes, and no program of this user can answer it (`person.rs`).
fn answered(proposal: &Proposal, agent: bool, ask: AskPerson) -> Answer {
    // the ones that say what they are open no dialog in front of a person
    if agent {
        return Answer::Nobody("an agent started this".to_string());
    }
    ask(&proposal.question())
}

/// How it stands about a repository that was added to this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Added {
    /// Its azci.json counts, and nothing of it waits.
    Approved,
    /// The person said no.
    Refused,
    /// Nobody was asked, or the approval is given on another machine: until then nothing of it counts, and why.
    Waits(String),
}

/// Whoever adds the repository of `clone` to this machine approves with it what its main branch opens.
pub fn add(store: &Store, clone: &Path, ask: AskPerson) -> Added {
    let proposal = match propose(&store.root, clone) {
        Ok(proposal) => proposal,
        Err(why) => return Added::Waits(why),
    };
    if proposal.waits() == Waits::No {
        return Added::Approved;
    }
    match answered(&proposal, crate::agent::strict_caller().is_agent(), ask) {
        Answer::Yes => accept_here(store, &proposal).map_or_else(Added::Waits, |()| Added::Approved),
        Answer::No => Added::Refused,
        Answer::Nobody(why) => Added::Waits(format!("{why}: a person approves it (azci config approve)\n{}", proposal.sheet())),
        Answer::TooLong(why) => Added::Waits(format!("{why}\n{}", proposal.sheet())),
    }
}

/// How `azci config` shows the secrets that stay closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShowClosed {
    /// How many there are.
    Count,
    /// `--secrets`: each by its name.
    Names,
}

/// The secrets that go to no host. One that a new line opens is shown by that line.
fn closed(rules: &Rules) -> Vec<String> {
    let is_new = |name: &str| rules.waiting.iter().any(|ask| matches!(ask, Ask::MayGo { secret, .. } | Ask::InJob(secret) if secret == name));
    rules.stand_ins.iter().filter(|(name, hosts)| hosts.is_empty() && !is_new(name)).map(|(name, _)| name.clone()).collect()
}

/// The sheet of `azci config`: what the file of the folder opens here, and what waits for a yes.
fn sheet(loaded: &Loaded, show: ShowClosed) -> String {
    let mut out = vec![format!("azci.json of {}", loaded.repository)];
    let mut part = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            out.push(title.to_string());
            out.extend(lines.into_iter().map(|line| format!("  {line}")));
        }
    };
    let (new, counts) = (told(&loaded.rules.waiting, &loaded.groups), told(&loaded.rules.asks, &loaded.groups));
    part("groups:", new.groups.into_iter().chain(counts.groups).collect::<BTreeSet<_>>().into_iter().collect());
    part("new:", new.lines);
    part("approved:", counts.lines);
    let closed = closed(&loaded.rules);
    match (show, closed.len()) {
        (_, 0) if out.len() == 1 => out.push("every host is closed".to_string()),
        (_, 0) => {}
        (ShowClosed::Names, _) => {
            out.push("closed secrets, a job gets a stand-in for each:".to_string());
            out.extend(closed.iter().map(|name| format!("  {name}")));
        }
        (ShowClosed::Count, 1) => out.push("1 secret stays closed, a job gets a stand-in for it (azci config show --secrets)".to_string()),
        (ShowClosed::Count, many) => out.push(format!("{many} secrets stay closed, a job gets a stand-in for each (azci config show --secrets)")),
    }
    out.join("\n")
}

/// The answer to the offer to write an azci.json.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Offered {
    Generate,
    Later,
    /// An agent or a script: it gets a line and no question.
    Nobody,
}

fn offered(is_person: bool, ask: Confirm) -> Offered {
    if !is_person {
        return Offered::Nobody;
    }
    match ask("azci.json is missing, generate it? [y/N]") {
        Some(true) => Offered::Generate,
        Some(false) => Offered::Later,
        None => Offered::Nobody,
    }
}

/// `azci config` and `azci config show`
fn show(store: &Store, root: &Path, closed: ShowClosed) -> Result<u8, String> {
    let loaded = load(&store.root, root, None)?;
    if loaded.file == HasFile::Yes {
        crate::say(&sheet(&loaded, closed));
    }
    loaded.notes.iter().for_each(|line| crate::say(line));
    match loaded.commit_status {
        CommitStatus::Switched(switch) => crate::say(&switched_line(switch)),
        CommitStatus::NotAsked | CommitStatus::Waits | CommitStatus::InFile => {}
    }
    if loaded.file == HasFile::Yes || loaded.known == HasFile::Yes {
        return Ok(0);
    }
    let at_terminal = std::io::IsTerminal::is_terminal(&std::io::stdin()) && std::io::IsTerminal::is_terminal(&std::io::stdout());
    let is_person = at_terminal && !crate::agent::strict_caller().is_agent();
    match offered(is_person, &mut crate::secrets::ask_y_or_n) {
        Offered::Generate => crate::azci_generate::command(root, &[], &mut crate::secrets::ask_on_the_terminal),
        Offered::Later => Ok(0),
        Offered::Nobody => {
            crate::say(MISSING);
            Ok(0)
        }
    }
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
    if let ["approve", action] = words[..] {
        if let Some((name, version)) = action.split_once('@') {
            let named = crate::action_fetch::Named::parse(name, version)?;
            return crate::action_tags::approve(&crate::action_js::shelf_root(&store.root), &named, &crate::action_fetch::GitHub::public(), crate::agent::strict_caller().is_agent(), &mut crate::person::asks);
        }
    }
    if !matches!(words[..], [] | ["show"] | ["--secrets"] | ["show", "--secrets"] | ["check"] | ["forget"] | ["approve"]) {
        return Err(USAGE.to_string());
    }
    let root = crate::runner::checkout_root()?;
    match words[..] {
        ["forget"] => forget_here(store, &root),
        ["approve"] => {
            let proposal = propose(&store.root, &root)?;
            match proposal.waits() {
                Waits::No => crate::say(&format!("every line is approved: {}", proposal.repository)),
                Waits::New | Waits::More => match answered(&proposal, crate::agent::strict_caller().is_agent(), &mut crate::person::asks) {
                    Answer::Yes => accept_here(store, &proposal)?,
                    Answer::No => return Err("the approval stays as it was".to_string()),
                    Answer::Nobody(why) => return Err(format!("{why}: a person approves this at a terminal (azci config approve)\n{}", proposal.sheet())),
                    Answer::TooLong(why) => return Err(format!("{why}\n{}", proposal.sheet())),
                },
            }
            Ok(0)
        }
        ["check"] => {
            let loaded = load(&store.root, &root, None)?;
            told(&loaded.rules.waiting, &Groups::new()).lines.iter().for_each(|line| crate::say(&format!("waits for approval: {line}")));
            match loaded.file {
                HasFile::No => crate::say(MISSING),
                HasFile::Yes if loaded.rules.waiting.is_empty() => crate::say("azci.json: 0 lines wait for approval"),
                HasFile::Yes => {}
            }
            Ok(u8::from(!loaded.rules.waiting.is_empty()))
        }
        _ => show(store, &root, if words.contains(&"--secrets") { ShowClosed::Names } else { ShowClosed::Count }),
    }
}

fn switched_line(switch: Switch) -> String {
    format!("the results beside the commits are {} (switched in AzWorkspace)", switch.word())
}

#[cfg(feature = "mesh")]
fn forget_here(store: &Store, root: &Path) -> Result<u8, String> {
    forget(store, root, crate::agent::strict_caller().is_agent(), &recorded, &crate::mesh::net::util::Home::open, &mut crate::secrets::ask_on_the_terminal)
}

#[cfg(not(feature = "mesh"))]
fn forget_here(_: &Store, _: &Path) -> Result<u8, String> {
    Err(Shut::NoKeys.to_string())
}

/// Takes the approval of the repository away, and what was switched for it here. Its native jobs end with it.
#[cfg(feature = "mesh")]
fn forget(store: &Store, root: &Path, agent: bool, find: Find, home: &dyn Fn() -> Result<crate::mesh::net::util::Home, String>, confirm: Confirm) -> Result<u8, String> {
    let switches = Switches::of(&store.root, root)?;
    let repository = &switches.repository;
    let found = find(repository);
    let list: Vec<String> = match &found {
        Ok(approval) => approval.iter().flat_map(|approval| std::iter::once(format!("the main branch {}", approval.main)).chain(told(&approval.asks, &Groups::new()).lines)).chain(switches.commit_status.map(switched_line)).collect(),
        // a record that cannot be read any more holds nothing that could be shown
        Err(shut) => vec![format!("every approval of this machine: {shut}")],
    };
    if list.is_empty() {
        crate::say(&format!("{repository} waits for its first approval"));
        return Ok(0);
    }
    if agent {
        return Err("a person takes the approval back at a terminal (azci config forget)".to_string());
    }
    let lines: Vec<String> = list.iter().map(|line| format!("  {line}")).collect();
    match confirm(&format!("approved for {repository}:\n{}\nForget all of it? Type yes:", lines.join("\n"))) {
        Some(true) => {}
        Some(false) => return Err("the approval stays as it was".to_string()),
        None => return Err("a person takes the approval back at a terminal (azci config forget)".to_string()),
    }
    let home = home()?;
    match found {
        Ok(Some(was)) => match records::keep(store, &home, repository, Some(&was), None)? {
            records::Kept::Here => {}
            records::Kept::Network { silent } if silent.is_empty() => {}
            records::Kept::Network { silent } => crate::say(&format!("not reached: {}", silent.join(", "))),
        },
        Ok(None) => {}
        Err(_) => records::start_anew(&home, repository)?,
    }
    if let Err(e) = std::fs::remove_file(&switches.file) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(crate::fsio::io_error(&switches.file, &e));
        }
    }
    crate::say(&format!("forgotten: {repository}"));
    Ok(0)
}

#[cfg(all(test, unix))]
#[path = "azci_approve_test.rs"]
mod tests;
