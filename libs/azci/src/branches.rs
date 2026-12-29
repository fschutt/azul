//! The branches of a repository as azci itself has fetched them from its server. Only they say on which branch a commit is: the name that a run, an event
//! or a branch of the clone gives itself proves nothing, and neither does a tag.
//!
//! A machine with a clone keeps them in the clone, below `refs/azci/branches/`, where no box can write. A machine that got a job from another one has no
//! clone: it fetches the commits and the folders into a repository of its own in the store, without the files. A repository that was cloned from nowhere
//! has only its own branches, and those count.
//!
//! What the main branch had before somebody rewrote it is kept too, as far as this machine saw it: a line that it closed there stays closed.

use std::{
    collections::BTreeSet,
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{
    approval::Shut,
    azci_json::{self, File},
    git::{self, Reached, Repository, Trouble},
};

/// Where the fetched branches are, each in one part: `refs/azci/branches/release%2F1`.
static FOLDER: &str = "refs/azci/branches/";
/// The commits that the main branch had before it was rewritten, with the second in which azci saw it: `refs/azci/left/main.1766531000.<commit>`.
static LEFT: &str = "refs/azci/left/";
/// The longest name of a branch here: it is the name of a file.
const LONGEST_NAME: usize = 180;
/// The most branches that get secrets, and the most changes of azci.json that are read.
const MOST_BRANCHES: usize = 200;
const MOST_CHANGES: usize = 2000;
const ASK: Duration = Duration::from_secs(20);
const FETCH: Duration = Duration::from_secs(600);
const GRACE: Duration = Duration::from_secs(5);

/// Why the branches cannot be fetched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", content = "of", rename_all = "kebab-case")]
#[must_use]
pub enum Unseen {
    /// The server did not answer, or it lets this machine not in: what git said.
    NoWay(String),
    /// The server has no such branch.
    NoMain(String),
    /// More branches than are looked at.
    TooMany(usize),
    /// The repository has no address, and this machine has no clone of it.
    NoAddress,
}

impl fmt::Display for Unseen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unseen::NoWay(why) => write!(f, "the branches cannot be fetched: {why}"),
            Unseen::NoMain(name) => write!(f, "the server has no branch {name}"),
            Unseen::TooMany(count) => write!(f, "{count} branches are over the {MOST_BRANCHES} that get secrets"),
            Unseen::NoAddress => write!(f, "the repository has no address"),
        }
    }
}

/// On which branch the files of a run are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", content = "of", rename_all = "kebab-case")]
#[must_use]
pub enum Stands {
    /// The main branch of the approval has the commit.
    Main,
    /// A branch that azci.json names has it, and the line is approved.
    Named(String),
    /// None of these branches has it.
    Side(Vec<String>),
    Pull,
    /// The files are not those of a commit.
    Files,
    /// A job of a side branch or of a pull request started the run and gave it its inputs.
    StartedBelow,
    /// Nothing that was approved counts, so nobody knows which branches get secrets.
    Shut(Shut),
    NotKnown(Unseen),
}

impl Stands {
    /// Whether the secrets go to the run without a person who names them.
    pub fn gives_secrets(&self) -> bool {
        match self {
            Stands::Main | Stands::Named(_) => true,
            Stands::Side(_) | Stands::Pull | Stands::Files | Stands::StartedBelow | Stands::Shut(_) | Stands::NotKnown(_) => false,
        }
    }
}

impl fmt::Display for Stands {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stands::Main => write!(f, "the commit is on the main branch"),
            Stands::Named(name) => write!(f, "the commit is on {name}"),
            Stands::Side(names) => write!(f, "the commit is not on {}", names.join(" or ")),
            Stands::Pull => write!(f, "it is a pull request"),
            Stands::Files => write!(f, "the files are not those of a commit (--ref HEAD runs the commit itself)"),
            Stands::StartedBelow => write!(f, "a job that is not on the main branch started it"),
            Stands::Shut(why) => write!(f, "{why}"),
            Stands::NotKnown(why) => write!(f, "{why}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    /// What azci fetched, in the clone of the person.
    InClone,
    /// What azci fetched, in a repository of its own that has no files.
    Alone,
    /// The branches of the repository itself: it was cloned from nowhere.
    Own,
}

/// A repository with its branches.
#[derive(Debug)]
pub struct Branches {
    /// The folder that it was opened by.
    folder: PathBuf,
    repository: Repository,
    kept: Kept,
    /// Of a repository of azci beside a clone that lacks its history.
    address: Option<String>,
    /// Why the branches besides the main one were not fetched.
    others: Option<Unseen>,
    /// Where git leaves what it says.
    scratch: PathBuf,
}

/// What the server said of its branches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Listed {
    /// The branch that it calls the main one.
    head: Option<String>,
    /// The names, with the commit of each.
    branches: Vec<(String, String)>,
}

fn listed(text: &str) -> Listed {
    let mut out = Listed::default();
    for line in text.lines() {
        let Some((what, name)) = line.split_once('\t') else { continue };
        if name == "HEAD" {
            out.head = out.head.or_else(|| what.strip_prefix("ref: refs/heads/").map(str::to_string));
        } else if let Some(name) = name.strip_prefix("refs/heads/").filter(|name| crate::ci_watch::ref_name_is_fine(&format!("refs/heads/{name}"))) {
            out.branches.push((name.to_string(), what.to_string()));
        }
    }
    out
}

/// The name of a branch in one part.
fn in_one(name: &str) -> String {
    name.replace('%', "%25").replace('/', "%2F")
}

fn ref_of(kept: Kept, name: &str) -> String {
    match kept {
        Kept::Own => format!("refs/heads/{name}"),
        Kept::InClone | Kept::Alone => format!("{FOLDER}{}", in_one(name)),
    }
}

/// The name of a branch from the ref that [`ref_of`] made.
fn name_of(full: &str) -> Option<String> {
    full.strip_prefix(FOLDER).map(|name| name.replace("%2F", "/").replace("%25", "%")).or_else(|| full.strip_prefix("refs/heads/").map(str::to_string))
}

fn is_nothing(id: &str) -> bool {
    id.bytes().all(|b| b == b'0')
}

impl Branches {
    /// Those of the repository that the folder is in.
    pub fn of_clone(store: &Path, clone: &Path) -> Result<Branches, Trouble> {
        let repository = Repository::at(clone)?;
        let kept = if repository.remotes().contains(&"origin") { Kept::InClone } else { Kept::Own };
        Ok(Branches { folder: clone.to_path_buf(), repository, kept, address: None, others: None, scratch: store.join("branches").join("scratch") })
    }

    /// Those of `github.com/owner/name`, on a machine that has no clone of it. `commit` is one of its commits, by the record of this machine: the form of
    /// its id is the one of the repository.
    pub fn of_address(store: &Path, repository: &str, commit: &str) -> Result<Branches, String> {
        Branches::alone(store, repository, None, commit)
    }

    fn alone(store: &Path, repository: &str, address: Option<String>, commit: &str) -> Result<Branches, String> {
        let folder = crate::approval::own_folder(store, repository);
        if std::fs::symlink_metadata(folder.join("HEAD")).is_err() {
            crate::private::make_folder(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
            git::init(&folder, git::Made::Bare, git::Format::of(commit))?;
        }
        Ok(Branches { repository: Repository::at(&folder)?, folder, kept: Kept::Alone, address, others: None, scratch: store.join("branches").join("scratch") })
    }

    /// The same branches in a repository of azci's own, when this clone cannot say what happened since `commit`: it was made without its history, or
    /// without the folders of its commits. `more` is set where they are to be fetched.
    pub fn beside(&self, store: &Path, commit: &str, main: &str, more: Option<&[String]>) -> Result<Option<Branches>, Unseen> {
        let way = Unseen::NoWay;
        let knows = || self.tip(main)?.map_or(Ok(true), |tip| self.is_before(commit, &tip));
        let is_cut = self.kept == Kept::InClone && (self.repository.lacks_folders() || (self.repository.is_shallow() && !knows().map_err(way)?));
        if !is_cut {
            return Ok(None);
        }
        let address = self.repository.address("origin").map_err(|trouble| way(trouble.to_string()))?;
        let mut own = Branches::alone(store, &address, Some(address.clone()), commit).map_err(way)?;
        match more {
            Some(more) => drop(own.refresh(None, main, more)?),
            None if own.tip(main).map_err(way)?.is_none() => return Ok(None),
            None => {}
        }
        Ok(Some(own))
    }

    fn reached(&self, address: Option<&str>) -> Result<Reached<'_>, Unseen> {
        let way = |trouble: Trouble| Unseen::NoWay(trouble.to_string());
        match (self.kept, address) {
            (Kept::InClone, _) => self.repository.reach("origin").map_err(way),
            (Kept::Alone, given) => self.repository.reach_address(given.or(self.address.as_deref()).ok_or(Unseen::NoAddress)?).map_err(way),
            (Kept::Own, _) => Err(Unseen::NoAddress),
        }
    }

    /// The branch that the server calls the main one, asked now.
    pub fn main_there(&self) -> Result<String, String> {
        if self.kept == Kept::Own {
            let held = self.held()?;
            let usual = ["main", "master"].into_iter().find(|name| held.iter().any(|(there, _)| there == name));
            return usual.map_or_else(|| Ok(self.repository.line(&["symbolic-ref", "--short", "HEAD"])?), |name| Ok(name.to_string()));
        }
        let reached = self.reached(None).map_err(|why| why.to_string())?;
        self.list(&reached).map_err(|why| why.to_string())?.head.ok_or_else(|| "the server names no main branch".to_string())
    }

    fn run(&self, command: &mut std::process::Command, limit: Duration, what: &str, reached: &Reached) -> Result<String, Unseen> {
        let number = crate::clock::now_ms();
        crate::ci_watch::limited_text(command, &self.scratch, number, limit, GRACE, what).map_err(|why| Unseen::NoWay(crate::textfmt::one_line(&(why + &reached.note()), 300)))
    }

    fn list(&self, reached: &Reached) -> Result<Listed, Unseen> {
        self.run(reached.command().args(["ls-remote", "--symref", "--", &reached.address(), "HEAD", "refs/heads/*"]), ASK, "git ls-remote", reached).map(|text| listed(&text))
    }

    /// Fetches the main branch and those that `more` names, and answers which branch the server calls the main one. A branch that the server has no more
    /// is gone here too; the main one stays as it was, and is an error. What is wrong with the other ones is no error: it is the answer for a commit that
    /// is not on the main branch. `address`: for a repository without a clone.
    pub fn refresh(&mut self, address: Option<&str>, main: &str, more: &[String]) -> Result<String, Unseen> {
        if self.kept == Kept::Own {
            return Ok(main.to_string());
        }
        let folder = std::fs::canonicalize(&self.repository.common).unwrap_or_else(|_| self.repository.common.clone());
        // two runs that fetch the same branches take turns
        crate::private::make_folder(&self.scratch).map_err(|e| Unseen::NoWay(crate::fsio::io_error(&self.scratch, &e)))?;
        let lock = self.scratch.join(format!("{}.lock", crate::dircache::hex_of(folder.to_string_lossy().as_bytes())));
        let _turn = crate::fsio::lock_file_for(&lock, FETCH).map_err(Unseen::NoWay)?.ok_or_else(|| Unseen::NoWay("another azci fetches them".to_string()))?;
        let (head, others) = self.fetched(address, main, more)?;
        self.others = others;
        // where a system has no links the open one has the branches of before
        self.repository = Repository::at(&self.folder).map_err(|trouble| Unseen::NoWay(trouble.to_string()))?;
        Ok(head.unwrap_or_else(|| main.to_string()))
    }

    /// The main branch as this clone has it from the last fetch of the person, for an approval without a line to the server. What azci fetched itself
    /// goes before it.
    pub fn last_fetched(&mut self) -> Result<String, String> {
        let (name, commit) = self.main_here().ok_or("this clone has no main branch of its server")?;
        if self.tip(&name)?.is_none() {
            self.repository.set_ref(&ref_of(self.kept, &name), &commit)?;
            self.repository = Repository::at(&self.folder)?;
        }
        Ok(name)
    }

    /// The main branch and its commit, as the last fetch of the person left it; of a repository from nowhere its own one.
    fn main_here(&self) -> Option<(String, String)> {
        let there = match self.kept {
            Kept::InClone => "refs/remotes/origin/",
            Kept::Own => "refs/heads/",
            Kept::Alone => return None,
        };
        let id = |name: &str| self.repository.line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{there}{name}^{{commit}}")]).ok();
        let named = self.repository.line(&["symbolic-ref", "-q", &format!("{there}HEAD")]).ok().and_then(|full| full.strip_prefix(there).map(str::to_string));
        named.into_iter().chain(["main", "master"].map(str::to_string)).find_map(|name| Some((name.clone(), id(&name)?)))
    }

    /// Whether the main branch has an azci.json, by what this clone knows. Without an answer it has one: the hosts of the workflows stay closed then.
    pub fn main_has_file(&self) -> bool {
        self.main_here().is_some_and(|(_, commit)| self.id_at(&commit).map_or(true, |id| id.is_some()))
    }

    /// Whether the main branch had an azci.json at `to` or at some time since `from`.
    pub fn had_file(&self, from: &str, to: &str) -> Result<bool, String> {
        Ok(self.id_at(to)?.is_some() || !self.ids_of_changes(from, to)?.is_empty())
    }

    /// The commits that the main branch lost in this second or later, as far as this machine has seen it.
    pub fn left(&self, main: &str, since: u64) -> Result<Vec<String>, String> {
        let text = self.repository.line(&["for-each-ref", "--format=%(refname)", LEFT])?;
        let of = format!("{LEFT}{}.", in_one(main));
        let one = |full: &str| {
            let (at, id) = full.strip_prefix(&of)?.split_once('.')?;
            (at.parse::<u64>().ok()? >= since && crate::approval::is_id(id)).then(|| id.to_string())
        };
        Ok(text.lines().filter_map(one).collect())
    }

    /// Fetches those of the branches that are not here yet, and looks whether the commits came that the server named.
    fn get(&self, reached: &Reached, news: &[&(String, String)]) -> Result<(), Unseen> {
        if news.is_empty() {
            return Ok(());
        }
        let mut command = reached.keeping();
        command.args(git::FETCH).arg("--no-tags");
        if self.lacks_files() {
            command.arg("--filter=blob:none");
        }
        command.args(["--", &reached.address()]).args(news.iter().map(|(name, _)| format!("refs/heads/{name}")));
        self.run(&mut command, FETCH, "git fetch", reached)?;
        for (name, id) in news {
            // another commit can be there by now, and the next look has it
            let is_here = self.repository.line(&["rev-parse", "--verify", "-q", "--end-of-options", &format!("{id}^{{commit}}")]).is_ok_and(|found| found == *id);
            if !is_here {
                return Err(Unseen::NoWay(format!("{name} changed while it was fetched")));
            }
        }
        Ok(())
    }

    /// The main branch by itself, and then the others: whoever can push a branch cannot take the main one away by it.
    fn fetched(&self, address: Option<&str>, main: &str, more: &[String]) -> Result<(Option<String>, Option<Unseen>), Unseen> {
        let reached = self.reached(address)?;
        let Listed { head, branches } = self.list(&reached)?;
        let there = branches.iter().find(|(name, _)| name == main).ok_or_else(|| Unseen::NoMain(main.to_string()))?;
        let way = |trouble: Trouble| Unseen::NoWay(trouble.to_string());
        let held = self.held().map_err(way)?;
        if !held.contains(there) {
            self.get(&reached, &[there])?;
            if let Some((_, old)) = held.iter().find(|(name, _)| name == main) {
                if !self.is_before(old, &there.1).map_err(Unseen::NoWay)? {
                    self.repository.set_ref(&format!("{LEFT}{}.{}.{old}", in_one(main), crate::clock::now_s()), old).map_err(way)?;
                }
            }
            self.repository.set_ref(&ref_of(self.kept, main), &there.1).map_err(way)?;
        }
        let is_wanted = |name: &str| name != main && in_one(name).len() <= LONGEST_NAME && more.iter().any(|pattern| azci_json::is_branch(pattern, name));
        let wanted: Vec<&(String, String)> = branches.iter().filter(|(name, _)| is_wanted(name)).collect();
        for (name, _) in held.iter().filter(|(name, _)| name != main && !wanted.iter().any(|(there, _)| there == name)) {
            self.repository.drop_ref(&ref_of(self.kept, name)).map_err(way)?;
        }
        let bring = || {
            if wanted.len() > MOST_BRANCHES {
                return Err(Unseen::TooMany(wanted.len()));
            }
            let news: Vec<&(String, String)> = wanted.iter().copied().filter(|one| !held.contains(*one)).collect();
            self.get(&reached, &news)?;
            news.iter().try_for_each(|(name, id)| self.repository.set_ref(&ref_of(self.kept, name), id).map_err(way))
        };
        Ok((head, bring().err()))
    }

    /// The branches that are kept here, with the commit of each.
    fn held(&self) -> Result<BTreeSet<(String, String)>, Trouble> {
        let folder = if self.kept == Kept::Own { "refs/heads/" } else { FOLDER };
        let text = self.repository.line(&["for-each-ref", "--format=%(objectname) %(refname)", folder])?;
        Ok(text.lines().filter_map(|line| line.split_once(' ')).filter_map(|(id, full)| Some((name_of(full)?, id.to_string()))).collect())
    }

    fn lacks_files(&self) -> bool {
        self.kept == Kept::Alone || self.repository.is_partial()
    }

    /// The commit of a branch; `None` when it was never fetched.
    pub fn tip(&self, branch: &str) -> Result<Option<String>, String> {
        Ok(self.held()?.into_iter().find(|(name, _)| name == branch).map(|(_, id)| id))
    }

    /// Whether `commit` is `later` or one of those before it. A commit that is not here is none of them.
    pub fn is_before(&self, commit: &str, later: &str) -> Result<bool, String> {
        match self.repository.out(&["merge-base", "--is-ancestor", commit, later]) {
            Ok(_) => Ok(true),
            Err(Trouble::Ended { .. } | Trouble::EndedInPartialClone { .. }) => Ok(false),
            Err(other) => Err(other.into()),
        }
    }

    /// On which of the branches the commit is. `more` are the approved lines for other branches than the main one.
    pub fn stands(&self, commit: &str, main: &str, more: &[String]) -> Result<Stands, String> {
        let mut named = None;
        for (name, tip) in self.held()? {
            let counts = name == main || more.iter().any(|pattern| azci_json::is_branch(pattern, &name));
            if !counts || !self.is_before(commit, &tip)? {
                continue;
            }
            if name == main {
                return Ok(Stands::Main);
            }
            named = named.or(Some(name));
        }
        Ok(match (&self.others, named) {
            (Some(why), _) => Stands::NotKnown(why.clone()),
            (None, Some(name)) => Stands::Named(name),
            (None, None) => Stands::Side(std::iter::once(main.to_string()).chain(more.iter().cloned()).collect()),
        })
    }

    /// Fetches objects by their names where this repository was fetched without the files.
    fn need(&self, address: Option<&str>, ids: &BTreeSet<String>) -> Result<(), String> {
        if !self.lacks_files() {
            return Ok(());
        }
        let missing: Vec<&String> = ids.iter().filter(|id| self.repository.out(&["cat-file", "-e", id]).is_err()).collect();
        if missing.is_empty() {
            return Ok(());
        }
        let reached = self.reached(address).map_err(|why| why.to_string())?;
        for part in missing.chunks(500) {
            let mut command = reached.keeping();
            command.args(["-c", "fetch.negotiationAlgorithm=noop"]).args(git::FETCH).args(["--no-tags", "--no-write-fetch-head", "--filter=blob:none", "--", &reached.address()]).args(part);
            self.run(&mut command, FETCH, "git fetch", &reached).map_err(|why| why.to_string())?;
        }
        Ok(())
    }

    /// The ids of the azci.json before and after each change of it from one commit to a later one, the oldest first. A merge has one for each side.
    fn ids_of_changes(&self, from: &str, to: &str) -> Result<Vec<(String, String)>, String> {
        // with `--parents` every merge is there, also one that took one side as it was
        let words = ["log", "-m", "--full-history", "--parents", "--raw", "--no-abbrev", "--no-renames", "--topo-order", "--reverse", "--format="];
        let mut command = self.repository.command();
        command.args(words).arg(format!("{from}..{to}")).args(["--", &format!(":(top){}", azci_json::NAME)]);
        let text = String::from_utf8_lossy(&git::out(&mut command)?).into_owned();
        let mut out = Vec::new();
        for line in text.lines().filter_map(|line| line.strip_prefix(':')) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let [mode_before, mode, before, after, ..] = parts[..] else { return Err("git names a change of azci.json in a form that azci does not know".to_string()) };
            // a link or a folder of that name is no file that could be read
            let one = |mode: &str, id: &str| if is_nothing(id) || mode.starts_with("100") { id.to_string() } else { String::new() };
            out.push((one(mode_before, before), one(mode, after)));
        }
        if out.len() > MOST_CHANGES {
            return Err(format!("azci.json changed over {MOST_CHANGES} times since it was approved: azci config approve"));
        }
        Ok(out)
    }

    /// The azci.json before and after each change of it. `None`: one that cannot be read.
    pub fn changes(&self, from: &str, to: &str) -> Result<Vec<(Option<File>, Option<File>)>, String> {
        let ids = self.ids_of_changes(from, to)?;
        let read = |id: &str| if is_nothing(id) && !id.is_empty() { Ok(Some(File::default())) } else { self.read(id) };
        ids.iter().map(|(before, after)| Ok((read(before)?, read(after)?))).collect()
    }

    fn read(&self, id: &str) -> Result<Option<File>, String> {
        if id.is_empty() {
            return Ok(None);
        }
        let size = self.repository.line(&["cat-file", "-s", id])?;
        if size.parse::<u64>().map_or(true, |size| size > azci_json::LARGEST) {
            return Ok(None);
        }
        let text = self.repository.out(&["cat-file", "blob", id])?;
        Ok(std::str::from_utf8(&text).ok().and_then(|text| azci_json::read(text).ok()))
    }

    /// The azci.json of a commit: an empty one when the commit has none, `None` when it cannot be read.
    pub fn file_at(&self, commit: &str) -> Result<Option<File>, String> {
        match self.id_at(commit)? {
            Some(id) => self.read(&id),
            None => Ok(Some(File::default())),
        }
    }

    /// The text of the azci.json of a commit, for the approval of it.
    pub fn text_at(&self, commit: &str) -> Result<Option<String>, String> {
        azci_json::text_at(&self.folder, commit)
    }

    /// The last commit that changed azci.json, short, and who made it.
    pub fn changed_by(&self, commit: &str) -> Result<Option<(String, String)>, String> {
        let text = self.repository.line(&["log", "-1", "--format=%h%x09%an", commit, "--", &format!(":(top){}", azci_json::NAME)])?;
        Ok(text.split_once('\t').map(|(id, who)| (id.to_string(), crate::textfmt::one_line(who, 100))))
    }

    /// The text of any file of a commit, which is fetched first when this repository came without its files. `None`: the commit has none.
    pub fn text_of(&self, address: Option<&str>, commit: &str, path: &str) -> Result<Option<String>, String> {
        self.need(address, &self.id_of(commit, path)?.into_iter().filter(|id| !id.is_empty()).collect())?;
        azci_json::text_in_commit(&self.folder, commit)(path)
    }

    fn id_at(&self, commit: &str) -> Result<Option<String>, String> {
        self.id_of(commit, azci_json::NAME)
    }

    /// The id of a file of a commit: empty for a link or a folder of that name, `None` when there is none.
    fn id_of(&self, commit: &str, path: &str) -> Result<Option<String>, String> {
        let text = self.repository.line(&["ls-tree", "--full-tree", commit, "--", path])?;
        let Some((about, _)) = text.split_once('\t') else { return Ok(None) };
        let parts: Vec<&str> = about.split(' ').collect();
        Ok(Some(match parts[..] {
            [mode, "blob", id] if mode.starts_with("100") => id.to_string(),
            _ => String::new(),
        }))
    }

    /// Fetches the azci.json of a commit, for a repository without the files.
    pub fn ready_to_read(&self, address: Option<&str>, commit: &str) -> Result<(), String> {
        self.need(address, &self.id_at(commit)?.into_iter().filter(|id| !id.is_empty()).collect())
    }

    /// Fetches what [`crate::approval::count`] reads, for a repository without the files.
    pub fn ready_to_count(&self, address: Option<&str>, from: &str, main: &str) -> Result<(), String> {
        let Some(tip) = self.tip(main)? else { return Ok(()) };
        if !self.lacks_files() || !self.is_before(from, &tip)? {
            return Ok(());
        }
        let ids = self.ids_of_changes(from, &tip)?.into_iter().flat_map(|(before, after)| [before, after]).chain(self.id_at(&tip)?);
        self.need(address, &ids.filter(|id| !id.is_empty() && !is_nothing(id)).collect())
    }

    /// Whether the files of `folder`, all of them, are those of the commit. Every one is read. A submodule has no files there.
    pub fn has_files_of(&self, address: Option<&str>, folder: &Path, commit: &str) -> Result<bool, String> {
        self.compare(address, folder, commit, Others::Count)
    }

    /// Whether `folder` has every file of the commit as the commit has it; what else lies there is not asked. Every one is read: the index of the folder
    /// can say that a file is unchanged when it is another one (`git update-index --assume-unchanged`).
    pub fn keeps_files_of(&self, folder: &Path, commit: &str) -> Result<bool, String> {
        self.compare(None, folder, commit, Others::Overlook)
    }

    fn compare(&self, address: Option<&str>, folder: &Path, commit: &str, others: Others) -> Result<bool, String> {
        let links = self.repository.out(&["ls-tree", "-r", "-z", "--full-tree", commit])?;
        let links = links.split(|b| *b == 0).filter_map(|line| std::str::from_utf8(line).ok()?.strip_prefix("120000 blob ")?.split('\t').next().map(str::to_string)).collect();
        self.need(address, &links)?;
        has_the_files(&self.repository, &Scratch::new(&self.scratch)?, folder, commit, others, 0)
    }
}

/// How many submodules lie in one another.
const MOST_IN_EACH_OTHER: usize = 10;

/// Whether `folder` has the files of a commit of `repository`. git would start another git in each submodule, and the settings there would count for it. So
/// it is told to leave them alone, and each submodule that has files is compared in the same way, with the settings that azci writes.
fn has_the_files(repository: &Repository, scratch: &Scratch, folder: &Path, commit: &str, others: Others, depth: usize) -> Result<bool, String> {
    let index = scratch.0.join(format!("index-{depth}"));
    let git = |words: &[&str]| {
        let mut command = repository.command();
        command.env("GIT_WORK_TREE", folder).env("GIT_INDEX_FILE", &index).arg("-C").arg(folder).args(words);
        command
    };
    git::out(&mut git(&["read-tree", commit]))?;
    // drop: it ends with an error when a file is another one, and the next two say which
    let _ = git::out(&mut git(&["update-index", "-q", "--ignore-submodules", "--refresh"]));
    let changed = git::out(&mut git(&["diff-files", "--raw", "-z", "--no-renames", git::NOT_IN_SUBMODULES]))?;
    let mut parts = changed.split(|b| *b == 0);
    while let (Some(about), Some(path)) = (parts.next(), parts.next()) {
        let is_empty_submodule = about.starts_with(b":160000") && std::str::from_utf8(path).is_ok_and(|path| !path.is_empty() && std::fs::symlink_metadata(folder.join(path)).is_err());
        if !about.is_empty() && !is_empty_submodule {
            return Ok(false);
        }
    }
    if others == Others::Count && !git::out(&mut git(&["ls-files", "--others", "-z"]))?.is_empty() {
        return Ok(false);
    }
    for (path, commit) in submodules_of(&repository.out(&["ls-tree", "-r", "-z", "--full-tree", commit])?)? {
        let below = folder.join(&path);
        // one that was not fetched is an empty folder, or none
        if std::fs::read_dir(&below).map_or(true, |mut entries| entries.next().is_none()) {
            continue;
        }
        if depth >= MOST_IN_EACH_OTHER {
            return Err(format!("{}: more than {MOST_IN_EACH_OTHER} submodules lie in one another", below.display()));
        }
        // files without a repository of their own belong to no commit
        let is_own = |found: &Repository| found.top.as_ref().is_some_and(|top| std::fs::canonicalize(&below).is_ok_and(|below| std::fs::canonicalize(top).is_ok_and(|top| top == below)));
        match Repository::at(&below) {
            Ok(inner) if is_own(&inner) => {
                if !has_the_files(&inner, scratch, &below, &commit, others, depth + 1)? {
                    return Ok(false);
                }
            }
            Ok(_) | Err(Trouble::NoRepository(_)) => return Ok(false),
            Err(why) => return Err(why.into()),
        }
    }
    Ok(true)
}

/// The submodules in a list of `git ls-tree -r -z`, each with its commit.
fn submodules_of(listed: &[u8]) -> Result<Vec<(PathBuf, String)>, String> {
    let mut found = Vec::new();
    for line in listed.split(|b| *b == 0).filter(|line| line.starts_with(b"160000 commit ")) {
        let line = std::str::from_utf8(line).map_err(|_| "the name of a submodule is no text".to_string())?;
        let (about, path) = line.split_once('\t').ok_or("git printed a submodule without a name")?;
        let is_below = Path::new(path).components().all(|part| matches!(part, std::path::Component::Normal(_)));
        if !is_below {
            return Err(format!("a submodule has the name {path:?}"));
        }
        found.push((PathBuf::from(path), about.trim_start_matches("160000 commit ").to_string()));
    }
    Ok(found)
}

/// Whether a file that the commit does not have makes a folder another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Others {
    Count,
    Overlook,
}

/// A folder that goes with this value.
struct Scratch(PathBuf);

impl Scratch {
    fn new(below: &Path) -> Result<Scratch, String> {
        crate::private::make_folder(below).map_err(|e| crate::fsio::io_error(below, &e))?;
        let folder = below.join(format!("index-{}-{}", std::process::id(), crate::clock::now_ms()));
        std::fs::create_dir(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
        Ok(Scratch(folder))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // drop: what is left of it is an index that nobody reads
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(all(test, unix))]
#[path = "branches_test.rs"]
pub(crate) mod tests;
