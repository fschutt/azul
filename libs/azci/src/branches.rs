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
    git_checkout::{Compared, Others},
    git_made,
    git_read::{At, Change, Content, Head, Held, History, Last, Leads, Named, NotRead, Order},
    git_wire::Id,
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
    /// Nothing that was approved counts, so nobody knows which branches get secrets.
    Shut(Shut),
    NotKnown(Unseen),
}

impl Stands {
    /// Whether the secrets go to the run without a person who names them.
    pub fn gives_secrets(&self) -> bool {
        match self {
            Stands::Main | Stands::Named(_) => true,
            Stands::Side(_) | Stands::Pull | Stands::Files | Stands::Shut(_) | Stands::NotKnown(_) => false,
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

/// The azci.json at a place of a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settings {
    /// The commit has none.
    None,
    There(Id),
    /// Something of that name that is no file: a link, a folder.
    NoFile,
}

impl Settings {
    fn of(at: At) -> Settings {
        match at {
            At::Absent => Settings::None,
            At::File(id) | At::Program(id) => Settings::There(id),
            At::Link(_) | At::Folder(_) | At::Module(_) | At::Other(_) => Settings::NoFile,
        }
    }

    fn id(self) -> Option<Id> {
        match self {
            Settings::There(id) => Some(id),
            Settings::None | Settings::NoFile => None,
        }
    }
}

/// The name of an object in what this machine wrote down or a server said.
fn id_in(text: &str) -> Result<Id, String> {
    Id::read(text).map_err(|why| why.to_string())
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
            git_made::init(&folder, git_made::Made::Bare, git::Format::of(commit))?;
        }
        Ok(Branches { repository: Repository::at(&folder)?, folder, kept: Kept::Alone, address, others: None, scratch: store.join("branches").join("scratch") })
    }

    /// The same branches in a repository of azci's own, when this clone cannot say what happened since `commit`: it was made without its history, or
    /// without the folders of its commits. `more` is set where they are to be fetched.
    pub fn beside(&self, store: &Path, commit: &str, main: &str, more: Option<&[String]>) -> Result<Option<Branches>, Unseen> {
        let way = Unseen::NoWay;
        let knows = || self.tip(main)?.map_or(Ok(true), |tip| self.knows_since(commit, &tip));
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
            if let Some(name) = usual {
                return Ok(name.to_string());
            }
            return match self.repository.reader()?.head()? {
                Head::Branch { name, .. } | Head::Unborn(name) => Ok(name.strip_prefix("refs/heads/").unwrap_or(&name).to_string()),
                Head::Commit(_) => Err("the repository is on no branch".to_string()),
            };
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
        let reader = self.repository.reader().ok()?;
        let id = |name: &str| match (reader.leads(&format!("{there}{name}")), reader.commit(&format!("{there}{name}"))) {
            (Ok(Leads::To(_) | Leads::At(_)), Ok(Named::Commit(id))) => Some(id.to_string()),
            _ => None,
        };
        let named = match reader.leads(&format!("{there}HEAD")) {
            Ok(Leads::To(full)) => full.strip_prefix(there).map(str::to_string),
            Ok(Leads::At(_) | Leads::Absent) | Err(_) => None,
        };
        named.into_iter().chain(["main", "master"].map(str::to_string)).find_map(|name| Some((name.clone(), id(&name)?)))
    }

    /// Whether the main branch has an azci.json, by what this clone knows. Without an answer it has one: the hosts of the workflows stay closed then.
    pub fn main_has_file(&self) -> bool {
        self.main_here().is_some_and(|(_, commit)| self.settings_at(&commit).map_or(true, |at| at != Settings::None))
    }

    /// Whether the main branch had an azci.json at `to` or at some time since `from`.
    pub fn had_file(&self, from: &str, to: &str) -> Result<bool, String> {
        Ok(self.settings_at(to)? != Settings::None || !self.settings_changes(from, to)?.is_empty())
    }

    /// The commits that the main branch lost in this second or later, as far as this machine has seen it.
    pub fn left(&self, main: &str, since: u64) -> Result<Vec<String>, String> {
        let refs = self.repository.reader()?.refs(LEFT)?;
        let of = format!("{LEFT}{}.", in_one(main));
        let one = |full: &str| {
            let (at, id) = full.strip_prefix(&of)?.split_once('.')?;
            (at.parse::<u64>().ok()? >= since && crate::approval::is_id(id)).then(|| id.to_string())
        };
        Ok(refs.iter().filter_map(|(full, _)| one(full)).collect())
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
            let way = |why: String| Unseen::NoWay(why);
            let found = self.repository.reader().map_err(|why| way(why.into()))?.held(id_in(id).map_err(way)?).map_err(|why| way(why.into()))?;
            if !matches!(found, Held::Here { kind: crate::git_read::Kind::Commit, .. }) {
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
        Ok(self.repository.reader()?.refs(folder)?.into_iter().filter_map(|(full, id)| Some((name_of(&full)?, id.to_string()))).collect())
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
        let (Ok(commit), Ok(later)) = (Id::read(commit), Id::read(later)) else { return Ok(false) };
        match self.repository.reader()?.order(commit, later)? {
            Order::Before => Ok(true),
            // a clone that was made without its history does not know it, and then the commit counts as one that is not on the branch
            Order::NotBefore | Order::NotKnown(_) => Ok(false),
        }
    }

    /// Whether this clone has each commit from `commit` to `later`. One with `--depth` can have both and lack the beginning of a branch that was merged between.
    fn knows_since(&self, commit: &str, later: &str) -> Result<bool, String> {
        Ok(self.is_before(commit, later)? && matches!(self.repository.reader()?.since(id_in(commit)?, id_in(later)?)?, History::All(_)))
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
    fn need(&self, address: Option<&str>, ids: &BTreeSet<Id>) -> Result<(), String> {
        if !self.lacks_files() {
            return Ok(());
        }
        let reader = self.repository.reader()?;
        let mut missing: Vec<String> = Vec::new();
        for id in ids {
            if reader.held(*id)? == Held::Missing {
                missing.push(id.to_string());
            }
        }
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

    /// The azci.json before and after each change of it from one commit to a later one, the oldest first. A merge has one for each side, also one that took
    /// one side as it was.
    fn settings_changes(&self, from: &str, to: &str) -> Result<Vec<(Settings, Settings)>, String> {
        let changes = match self.repository.reader()?.changes(id_in(from)?, id_in(to)?, azci_json::NAME)? {
            History::All(changes) => changes,
            History::NotKnown(why) => return Err(why.to_string()),
        };
        if changes.len() > MOST_CHANGES {
            return Err(format!("azci.json changed over {MOST_CHANGES} times since it was approved: azci config approve"));
        }
        Ok(changes.into_iter().map(|Change { before, after }| (Settings::of(before), Settings::of(after))).collect())
    }

    /// The azci.json before and after each change of it. `None`: one that cannot be read.
    pub fn changes(&self, from: &str, to: &str) -> Result<Vec<(Option<File>, Option<File>)>, String> {
        self.settings_changes(from, to)?.into_iter().map(|(before, after)| Ok((self.read(before)?, self.read(after)?))).collect()
    }

    fn read(&self, at: Settings) -> Result<Option<File>, String> {
        let id = match at {
            Settings::None => return Ok(Some(File::default())),
            Settings::NoFile => return Ok(None),
            Settings::There(id) => id,
        };
        match self.repository.reader()?.content(id, azci_json::LARGEST)? {
            Content::Here(text) => Ok(std::str::from_utf8(&text).ok().and_then(|text| azci_json::read(text).ok())),
            Content::TooLarge(_) => Ok(None),
            Content::Missing => Err(NotRead::Missing(id).into()),
        }
    }

    /// The azci.json of a commit: an empty one when the commit has none, `None` when it cannot be read.
    pub fn file_at(&self, commit: &str) -> Result<Option<File>, String> {
        self.read(self.settings_at(commit)?)
    }

    /// The text of the azci.json of a commit, for the approval of it.
    pub fn text_at(&self, commit: &str) -> Result<Option<String>, String> {
        azci_json::text_at(&self.folder, commit)
    }

    /// The last commit that changed azci.json, short, and who made it.
    pub fn changed_by(&self, commit: &str) -> Result<Option<(String, String)>, String> {
        let reader = self.repository.reader()?;
        Ok(match reader.last_change(id_in(commit)?, azci_json::NAME)? {
            Last::By(id) => Some((reader.short(id), crate::textfmt::one_line(&reader.author(id)?, 100))),
            Last::Never | Last::NotKnown(_) => None,
        })
    }

    fn settings_at(&self, commit: &str) -> Result<Settings, String> {
        Ok(Settings::of(self.repository.reader()?.at(id_in(commit)?, azci_json::NAME)?))
    }

    /// Fetches the azci.json of a commit, for a repository without the files.
    pub fn ready_to_read(&self, address: Option<&str>, commit: &str) -> Result<(), String> {
        self.need(address, &self.settings_at(commit)?.id().into_iter().collect())
    }

    /// Fetches what [`crate::approval::count`] reads, for a repository without the files.
    pub fn ready_to_count(&self, address: Option<&str>, from: &str, main: &str) -> Result<(), String> {
        let Some(tip) = self.tip(main)? else { return Ok(()) };
        if !self.lacks_files() || !self.is_before(from, &tip)? {
            return Ok(());
        }
        let all = self.settings_changes(from, &tip)?.into_iter().flat_map(|(before, after)| [before, after]).chain([self.settings_at(&tip)?]);
        self.need(address, &all.filter_map(Settings::id).collect())
    }

    /// Whether the files of `folder`, all of them, are those of the commit. Every one is read. A submodule has no files there.
    pub fn has_files_of(&self, folder: &Path, commit: &str) -> Result<bool, String> {
        self.compare(folder, commit, Others::Count)
    }

    /// Whether `folder` has every file of the commit as the commit has it; what else lies there is not asked. Every one is read: the index of the folder
    /// can say that a file is unchanged when it is another one (`git update-index --assume-unchanged`).
    pub fn keeps_files_of(&self, folder: &Path, commit: &str) -> Result<bool, String> {
        self.compare(folder, commit, Others::Overlook)
    }

    fn compare(&self, folder: &Path, commit: &str, others: Others) -> Result<bool, String> {
        Ok(match self.repository.compared(folder, id_in(commit)?, others)? {
            Compared::Same => true,
            Compared::Other(_) => false,
        })
    }
}

#[cfg(all(test, unix))]
#[path = "branches_test.rs"]
pub(crate) mod tests;
