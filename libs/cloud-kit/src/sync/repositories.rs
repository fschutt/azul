//! A folder of the drive that git would take for a repository. git looks at what a folder holds and not at its name: `design/` with `HEAD`, `objects/`
//! and `refs/` is one, and its file `config` can name programs, which git starts in a terminal or for a file manager. Everybody who writes to a shared drive
//! could put such a folder on the computers of the others.
//!
//! So a pass brings only the data of a repository, and what can start a program stays on the drive ([`carried`] has the list). It writes a `config` of its
//! own, and `HEAD` last: without it git does not take the folder for a repository. On the computer where the repository was made everything goes up as before.
//! The folder of a checkout with the name `.git` is not synced at all ([`super::names`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::Read,
};

use azlin_foreign_folder::{
    carried::{author, carried, is_carried_folder, Author, Carried, Content, Layout, NoLayout, Step, CONFIG_BYTES},
    repositories_by_content,
};
use azul_storage::beneath::{BeneathError, Root};

use super::{
    folders::{self, FolderAction},
    local::{BaseEntry, BaseFolder},
    merge::Action,
    names,
    problems::Code,
    remote::{RemoteFile, RemoteIndex},
    Download, Replace, SyncReport,
};
use crate::error::CloudResult;

/// What the report says of each repository that came without them.
static SETTINGS_STAY: &str = "settings and hooks of this repository stay on the drive, because they can start programs";

/// The folders of a pass that git takes for a repository.
pub(crate) struct Repositories {
    found: BTreeSet<String>,
}

impl Repositories {
    /// `here` is every name on this disk: a drive can bring `HEAD` into a folder that has `objects` and `refs` already.
    pub(crate) fn of(here: &BTreeSet<String>, there: &RemoteIndex) -> Repositories {
        let names = here.iter().chain(there.files.keys()).chain(there.folders.keys());
        let found = repositories_by_content(names.map(String::as_str));
        Repositories { found: found.into_iter().map(str::to_string).collect() }
    }

    /// The one of them that `key` is in.
    pub(crate) fn around(&self, key: &str) -> Option<&String> {
        above(key).find_map(|folder| self.found.get(folder))
    }

    /// Why the file `key` with this content is not written here.
    pub(crate) fn refused(&self, key: &str, content: Content<'_>) -> Option<String> {
        let folder = self.around(key)?;
        match carried(way_in(folder, key), content) {
            Carried::Brought(_) => None,
            Carried::OwnConfig => Some(SETTINGS_STAY.to_string()),
            Carried::Held(_) => Some(String::from("it is no file of this name as git writes one; it stays on the drive")),
        }
    }
}

/// How a repository lies on this computer.
#[derive(Clone, Debug)]
enum Place {
    /// It was made here, with settings and hooks of the person. They go up.
    Own,
    /// A pass brought its data, and our `config` lies beside it.
    Brought,
    /// git does not take the folder for a repository here yet. The data comes, with this `config`.
    Coming(Layout),
    /// Its data stays on the drive.
    Held(Why),
}

/// Why the data of a repository stays on the drive.
#[derive(Clone, Debug)]
enum Why {
    /// git would read this file, which lies here already.
    LiesHere(String),
    /// The drive has its `HEAD` or `config` as a link, or `HEAD` in another spelling.
    OtherFile(&'static str),
    Layout(NoLayout),
    Unreadable(String),
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "this git repository stays on the drive: ")?;
        match self {
            Why::LiesHere(way) => write!(f, "{way:?} lies in the folder here already, and git would read it"),
            Why::OtherFile(name) => write!(f, "it has no file {name}, or a link in its place"),
            Why::Layout(why) => write!(f, "{why}"),
            Why::Unreadable(why) => write!(f, "its config cannot be read ({why})"),
        }
    }
}

/// Reads a file of the drive.
type Fetch<'a> = dyn Fn(&str, &RemoteFile) -> CloudResult<Vec<u8>> + 'a;

/// The repositories of a pass with the way each of them lies here.
pub(crate) struct Places<'a> {
    pub(crate) all: Repositories,
    /// Those that git takes for one with what is on this disk alone.
    whole_here: Repositories,
    tree: &'a Root,
    here: BTreeSet<String>,
    there: &'a RemoteIndex,
    fetch: &'a Fetch<'a>,
    known: BTreeMap<String, Place>,
    /// Those that the person deleted here as a whole.
    deleted: BTreeSet<String>,
}

impl<'a> Places<'a> {
    pub(crate) fn new(tree: &'a Root, here: BTreeSet<String>, there: &'a RemoteIndex, fetch: &'a Fetch<'a>) -> Places<'a> {
        let all = Repositories::of(&here, there);
        let whole_here = Repositories::of(&here, &RemoteIndex::empty());
        Places { all, whole_here, tree, here, there, fetch, known: BTreeMap::new(), deleted: BTreeSet::new() }
    }

    /// How `folder` lies here. The first question for one that is to come reads its `config` from the drive.
    fn place(&mut self, folder: &str) -> Place {
        if let Some(place) = self.known.get(folder) {
            return place.clone();
        }
        let place = self.look(folder).unwrap_or_else(Place::Held);
        self.known.insert(folder.to_string(), place.clone());
        place
    }

    fn look(&self, folder: &str) -> Result<Place, Why> {
        let written_by = self.author_here(folder)?;
        if self.whole_here.found.contains(folder) {
            return Ok(match written_by {
                Some(Author::Sync) => Place::Brought,
                Some(Author::Person) | None => Place::Own,
            });
        }
        // What lies here already came as an ordinary file and passed no list. git reads no name that begins with a point.
        let is_fine = |way: &str| {
            let is_ours = way == "config" && written_by == Some(Author::Sync);
            let is_data = matches!(carried(way, Content::Unread), Carried::Brought(Step::Objects | Step::Refs));
            is_ours || is_data || is_carried_folder(way) || way.starts_with('.')
        };
        let mut lying = self.here.iter().filter(|key| is_in(folder, key)).map(|key| way_in(folder, key));
        if let Some(way) = lying.find(|way| !is_fine(way)) {
            return Err(Why::LiesHere(way.to_string()));
        }
        if self.there.files.get(&inside(folder, "HEAD")).is_none_or(|head| head.link.is_some()) {
            return Err(Why::OtherFile("HEAD"));
        }
        let key = inside(folder, "config");
        let layout = match self.there.files.get(&key) {
            // git takes one without it for a repository with the oldest format
            None => Ok(Layout::default()),
            Some(config) if config.link.is_some() => return Err(Why::OtherFile("config")),
            Some(config) if config.size > CONFIG_BYTES as u64 => Err(NoLayout::TooLarge),
            Some(config) => Layout::read(&(self.fetch)(&key, config).map_err(|error| Why::Unreadable(error.to_string()))?),
        };
        layout.map(Place::Coming).map_err(Why::Layout)
    }

    /// Who wrote the `config` that lies in `folder` here; `None`: there is none.
    fn author_here(&self, folder: &str) -> Result<Option<Author>, Why> {
        let unreadable = |error: BeneathError| Why::Unreadable(error.to_string());
        let found = names::walk_record(self.tree, &inside(folder, "config")).and_then(|(dir, name)| dir.open_read(&name));
        let file = match found {
            Ok((file, _)) => file,
            Err(error) if error.is_not_found() => return Ok(None),
            Err(error) => return Err(unreadable(error)),
        };
        let mut start = Vec::new();
        file.take(CONFIG_BYTES as u64).read_to_end(&mut start).map_err(|error| unreadable(error.into()))?;
        Ok(Some(author(&start)))
    }

    /// Takes out of the plan what stays where it is: settings and hooks in both directions, except on the computer where the repository was made, and
    /// the data of a repository that cannot come.
    pub(crate) fn hold_files(&mut self, actions: &mut Vec<Action>, base: &BTreeMap<String, BaseEntry>, keeps_folders: bool, report: &mut SyncReport) {
        if self.all.found.is_empty() {
            return;
        }
        if keeps_folders {
            self.deleted = self.deleted_here(actions);
        }
        let mut without = BTreeSet::new();
        for action in std::mem::take(actions) {
            let Some(folder) = self.all.around(action.key()).cloned() else {
                actions.push(action);
                continue;
            };
            let stays = match carried(way_in(&folder, action.key()), Content::Unread) {
                Carried::Brought(_) => self.data(&folder, action, report),
                Carried::OwnConfig | Carried::Held(_) => {
                    let action = self.settings(&folder, action, base);
                    if action.is_none() {
                        without.insert(folder);
                    }
                    action
                }
            };
            actions.extend(stays);
        }
        self.tell_without(without, report);
    }

    /// The folders that are gone from this disk, with a `HEAD` that a pass knew here.
    fn deleted_here(&self, actions: &[Action]) -> BTreeSet<String> {
        let heads: BTreeSet<&str> = actions.iter().filter(|action| matches!(action, Action::DeleteRemote { .. })).map(Action::key).collect();
        let is_gone = |folder: &&String| {
            !folder.is_empty() && heads.contains(inside(folder, "HEAD").as_str()) && !self.here.contains(*folder) && !self.here.iter().any(|key| is_in(folder, key))
        };
        self.all.found.iter().filter(is_gone).cloned().collect()
    }

    /// What becomes of an action for a file with data.
    fn data(&mut self, folder: &str, action: Action, report: &mut SyncReport) -> Option<Action> {
        match &action {
            Action::Agree { .. } | Action::Upload { .. } | Action::DeleteLocal { .. } | Action::DeleteRemote { .. } | Action::Forget { .. } => Some(action),
            // a copy beside it would be a branch that nobody made
            Action::Conflict { key, .. } | Action::MergeJson { key } => {
                say(report, Code::RepositoryHeld, key, "it was changed here and on the drive; both stay as they are");
                None
            }
            Action::Download { key } | Action::CloudOnly { key } => {
                if self.there.files.get(key).is_some_and(|file| file.link.is_some()) {
                    say(report, Code::RepositoryHeld, key, "it is a link; it stays on the drive");
                    return None;
                }
                match self.place(folder) {
                    Place::Own | Place::Brought | Place::Coming(_) => Some(action),
                    Place::Held(why) => {
                        say(report, Code::RepositoryHeld, folder, why.to_string());
                        None
                    }
                }
            }
        }
    }

    /// What becomes of an action for a file that is not on the list.
    fn settings(&mut self, folder: &str, action: Action, base: &BTreeMap<String, BaseEntry>) -> Option<Action> {
        let head = inside(folder, "HEAD");
        let is_deleted_here = self.deleted.contains(folder);
        let is_on_the_drive = self.there.files.contains_key(&head);
        match action {
            Action::Agree { .. } | Action::Forget { .. } => Some(action),
            // The person deleted the whole folder, and this file of it was never here.
            Action::Download { key } if is_deleted_here => Some(Action::DeleteRemote { key }),
            Action::Download { .. } | Action::CloudOnly { .. } | Action::Conflict { .. } | Action::MergeJson { .. } => None,
            Action::DeleteLocal { .. } | Action::DeleteRemote { .. } => match self.place_of_deleted(folder) {
                Some(Place::Brought | Place::Coming(_)) if is_on_the_drive => None,
                Some(_) | None => Some(action),
            },
            Action::Upload { key } => match self.place(folder) {
                Place::Own | Place::Held(_) => Some(Action::Upload { key }),
                Place::Brought | Place::Coming(_) if key != inside(folder, "config") || is_on_the_drive => None,
                // Ours goes with the data that somebody deleted on the drive.
                Place::Brought | Place::Coming(_) if base.contains_key(&head) => Some(Action::DeleteLocal { key }),
                // The person made a copy of the folder, and the drive has no `config` for it.
                Place::Brought | Place::Coming(_) => Some(Action::Upload { key }),
            },
        }
    }

    /// The place of a folder, unless the person deleted it: then there is none to look at.
    fn place_of_deleted(&mut self, folder: &str) -> Option<Place> {
        (!self.deleted.contains(folder)).then(|| self.place(folder))
    }

    fn tell_without(&self, folders: BTreeSet<String>, report: &mut SyncReport) {
        for folder in folders {
            // one that does not come at all has its own line
            if !matches!(self.known.get(&folder), Some(Place::Held(_))) && !self.deleted.contains(&folder) {
                say(report, Code::RepositorySettings, &folder, SETTINGS_STAY);
            }
        }
    }

    /// The folders that this computer knew, and those that go with a repository that the person deleted here.
    pub(crate) fn known_folders(&self, base: &BTreeMap<String, BaseFolder>) -> BTreeMap<String, BaseFolder> {
        let gone = self.there.folders.iter().filter(|(key, _)| self.all.around(key).is_some_and(|folder| self.deleted.contains(folder)));
        let gone = gone.map(|(key, folder)| (key.clone(), BaseFolder { id: folder.id.clone(), ino: 0, dev: 0, left_out: false }));
        gone.chain(base.iter().map(|(key, folder)| (key.clone(), folder.clone()))).collect()
    }

    /// [`Places::hold_files`] for folders: an empty `refs` is enough beside a `HEAD` and `objects`.
    pub(crate) fn hold_folders(&mut self, actions: &mut Vec<FolderAction>, report: &mut SyncReport) {
        let mut without = BTreeSet::new();
        actions.retain(|action| {
            let Some(folder) = self.all.around(action.key()).cloned() else { return true };
            let has_data = is_carried_folder(way_in(&folder, action.key()));
            match action {
                FolderAction::Make { .. } if !has_data => {
                    without.insert(folder);
                    false
                }
                FolderAction::Make { .. } => match self.place(&folder) {
                    Place::Own | Place::Brought | Place::Coming(_) => true,
                    Place::Held(why) => {
                        say(report, Code::RepositoryHeld, &folder, why.to_string());
                        false
                    }
                },
                FolderAction::Send { .. } => has_data || matches!(self.place(&folder), Place::Own | Place::Held(_)),
                FolderAction::Agree { .. } | FolderAction::RemoveHere { .. } | FolderAction::RemoveThere { .. } | FolderAction::Forget { .. } => true,
            }
        });
        self.tell_without(without, report);
    }

    /// When a file is written: what is in no repository has no order.
    pub(crate) fn step(&self, key: &str) -> Step {
        match self.all.around(key).map(|folder| carried(way_in(folder, key), Content::Unread)) {
            Some(Carried::Brought(step)) => step,
            Some(Carried::OwnConfig | Carried::Held(_)) | None => Step::Objects,
        }
    }

    /// Takes out of a turn the files whose turn has not come: a branch before its objects, and `HEAD` before everything else. The next pass takes them.
    pub(crate) fn wait(&mut self, step: Step, turn: &mut Vec<Download>, policy: &names::Policy, base: &BTreeMap<String, BaseEntry>, report: &mut SyncReport) {
        if step == Step::Objects {
            return;
        }
        let folders: BTreeSet<String> = turn.iter().filter_map(|file| self.all.around(&file.key).cloned()).collect();
        let mut late = BTreeSet::new();
        for folder in folders {
            if let Err(why) = self.begin(step, &folder, policy, base) {
                say(report, Code::RepositoryHeld, &folder, why);
                late.insert(folder);
            }
        }
        turn.retain(|file| !self.all.around(&file.key).is_some_and(|folder| late.contains(folder)));
    }

    /// Whether the files of `step` can be written now. Before `HEAD` the folder gets its `config`.
    fn begin(&mut self, step: Step, folder: &str, policy: &names::Policy, base: &BTreeMap<String, BaseEntry>) -> Result<(), String> {
        let is_missing = |(key, file): (&String, &RemoteFile)| {
            let comes_before = matches!(carried(way_in(folder, key), Content::Unread), Carried::Brought(other) if other < step);
            comes_before && !base.get(key).is_some_and(|known| known.hash == file.hash && !known.cloud_only)
        };
        let missing = self.there.files.iter().filter(|(key, _)| is_in(folder, key)).filter(|one| is_missing(*one)).count();
        if missing > 0 {
            return Err(format!("{missing} files of this git repository are not here yet; its branches come after them"));
        }
        match (step, self.place(folder)) {
            (Step::Head, Place::Coming(layout)) => self.settle(folder, layout, policy),
            (Step::Objects | Step::Refs, Place::Coming(_)) | (_, Place::Own | Place::Brought) => Ok(()),
            (_, Place::Held(why)) => Err(why.to_string()),
        }
    }

    /// Writes our `config`, and makes `objects` and `refs`: git needs both, and a drive names no folder that is empty.
    fn settle(&mut self, folder: &str, layout: Layout, policy: &names::Policy) -> Result<(), String> {
        let place = |way: &str| names::make_parent_of(self.tree, policy, &inside(folder, way)).map_err(|error| error.to_string());
        place("objects/pack/x")?;
        place("refs/heads/x")?;
        if self.author_here(folder).map_err(|why| why.to_string())? != Some(Author::Sync) {
            let (dir, name) = place("config")?;
            super::replace_checked(&dir, &name, None, &mut layout.text().as_bytes(), false, 0).map_err(|error| match error {
                Replace::Changed => String::from("a config turned up in this git repository here; it stays as it is"),
                Replace::Failed(error) => error.to_string(),
            })?;
        }
        self.known.insert(folder.to_string(), Place::Brought);
        Ok(())
    }

    /// Asks for one file that somebody opens from the cloud, without a pass.
    ///
    /// # Errors
    ///
    /// When the file stays on the drive, or comes after others.
    pub(crate) fn open_one(&mut self, key: &str, policy: &names::Policy, base: &BTreeMap<String, BaseEntry>) -> Result<(), String> {
        let Some(folder) = self.all.around(key).cloned() else { return Ok(()) };
        if let Some(why) = self.all.refused(key, Content::Unread) {
            return Err(why);
        }
        if self.there.files.get(key).is_some_and(|file| file.link.is_some()) {
            return Err(String::from("it is a link in a git repository; it stays on the drive"));
        }
        self.begin(self.step(key), &folder, policy, base)
    }
}

/// Says it once for each file or folder.
fn say(report: &mut SyncReport, code: Code, key: &str, why: impl Into<String>) {
    if !report.problems.iter().any(|problem| problem.code == code && problem.key == key) {
        report.tell(code, key, why);
    }
}

/// The key of a file of `folder`, which can be the synced folder itself (`""`).
pub(crate) fn inside(folder: &str, way: &str) -> String {
    if folder.is_empty() {
        way.to_string()
    } else {
        format!("{folder}/{way}")
    }
}

fn is_in(folder: &str, key: &str) -> bool {
    folder.is_empty() || key.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// `key` as the repository in `folder` names it.
fn way_in<'k>(folder: &str, key: &'k str) -> &'k str {
    if folder.is_empty() {
        key
    } else {
        key.strip_prefix(folder).and_then(|rest| rest.strip_prefix('/')).unwrap_or("")
    }
}

/// The folders that `key` is in, the synced folder (`""`) first.
fn above(key: &str) -> impl Iterator<Item = &str> {
    std::iter::once(0).chain(key.match_indices('/').map(|(at, _)| at)).map(move |end| &key[..end])
}

/// What lies on this disk in the folders above `keys`, for a file that comes here without a pass, so without a scan: one that is opened from the cloud or
/// comes back from the trash.
///
/// # Errors
///
/// When a folder is there and cannot be read: then nobody knows whether it is a repository.
pub(crate) fn names_around<'a>(tree: &Root, keys: impl Iterator<Item = &'a str>) -> CloudResult<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for folder in keys.flat_map(above).collect::<BTreeSet<&str>>() {
        let dir = match tree.dir_existing(folder) {
            Ok(dir) => dir,
            // Nothing is written through a link or into another disk
            Err(BeneathError::ThroughLink(_) | BeneathError::CrossesMount(_)) => continue,
            Err(error) if error.is_not_found() => continue,
            Err(error) => return Err(error.into()),
        };
        // drop: a name that is no text is none of those git looks for
        let found = dir.names()?.into_iter().filter_map(|name| name.into_string().ok());
        names.extend(found.map(|name| if folder.is_empty() { name } else { format!("{folder}/{name}") }));
    }
    Ok(names)
}

/// [`names_around`] for one file, and what lies in the folders of a repository whose files git reads before the others.
pub(crate) fn names_for(tree: &Root, key: &str) -> CloudResult<BTreeSet<String>> {
    let more: Vec<String> = above(key).map(|folder| inside(folder, "objects/info/x")).collect();
    names_around(tree, std::iter::once(key).chain(more.iter().map(String::as_str)))
}

/// Whether git reads a file of this name as the `HEAD` of a repository.
pub(crate) fn is_head(name: &str) -> bool {
    let head = format!("r/{name}");
    !repositories_by_content([head.as_str(), "r/objects", "r/refs"]).is_empty()
}

/// Whether folders that the drive renamed would become such a folder here, or come into one: `team/refs_` gets the name `team/refs`, beside `team/HEAD`
/// and `team/objects`, or `notes` gets the name `team/hooks`. One that is moved as a whole is none of them: it was here before.
pub(crate) fn appear(here: &BTreeSet<String>, moves: &[(String, String)]) -> bool {
    let before: BTreeSet<String> = repositories_by_content(here.iter().map(String::as_str)).into_iter().map(|folder| folders::moved(folder, moves)).collect();
    let after: BTreeSet<String> = here.iter().map(|key| folders::moved(key, moves)).collect();
    let after = repositories_by_content(after.iter().map(String::as_str));
    let comes_into_one = |(_, to): &(String, String)| above(to).any(|folder| after.contains(folder));
    after.iter().any(|folder| !before.contains(*folder)) || moves.iter().any(comes_into_one)
}

#[cfg(test)]
#[path = "repositories_test.rs"]
mod tests;
