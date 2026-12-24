//! The projects of all the groups of a person, and the way from an id or a link to its task.
//!
//! Who somebody is, which groups he is in and how their drives are opened is not decided here: that is [`Groups`].

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};

use crate::{
    book::{Book, Found, Opened},
    exchange::{self, Exchanged},
    file::{self, Read, PROJECTS},
    ground::{Care, Ground, Shelf, ShelfTrouble, Trouble},
    ids::{Address, Dice, Key, Link, ProjectId, Tag, Uid},
    moving,
    project::{ColumnCell, ProjectCell, Stage},
    rank::Place,
    sheet::Person,
    task::Fate,
};

/// The list of the projects that this computer knows.
const INDEX: &str = "projects.json";
/// What stands on the cover of that list.
const INDEX_IS: &str = "projects";

/// A group, by the id that the program that manages the groups gave it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GroupId(pub String);

/// A group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Which one.
    pub id: GroupId,
    /// What it is called.
    pub name: String,
}

/// Whether somebody is in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// He is.
    In,
    /// He was invited.
    Invited,
    /// He was in it: his name still stands at what he did.
    Left,
}

/// Somebody of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mate {
    /// His id, given out once.
    pub id: String,
    /// His name.
    pub name: String,
    /// Whether he is in it now.
    pub standing: Standing,
}

/// Who works at this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Here {
    /// Nobody who is in a team.
    Nobody,
    /// This person.
    Is {
        /// His id.
        id: String,
        /// His name.
        name: String,
    },
}

/// Why the drive of a group was not opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOpen {
    /// The group is gone, or this person is not in it any more.
    NoGroup,
    /// The group has no drive yet.
    NoDrive,
    /// The drive was not reached.
    NotReached(String),
    /// The key of the drive was not to be had from the system.
    NoKey(String),
    /// The drive has an older state than this computer has seen: somebody has set it back.
    OlderState,
    /// Something else.
    Other(String),
}

impl fmt::Display for NotOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotOpen::NoGroup => f.write_str("this account is not in the group"),
            NotOpen::NoDrive => f.write_str("the group has no drive"),
            NotOpen::NotReached(why) => write!(f, "the drive of the group was not reached: {why}"),
            NotOpen::NoKey(why) => write!(f, "the key of the drive was not to be had: {why}"),
            NotOpen::OlderState => f.write_str("the drive of the group has an older state than this computer has seen"),
            NotOpen::Other(why) => write!(f, "the drive of the group: {why}"),
        }
    }
}

impl std::error::Error for NotOpen {}

/// Work that is done with the drive of a group.
pub type Work<'a> = dyn FnMut(&dyn Ground) + 'a;

/// The groups of the person who works here.
pub trait Groups: Send + Sync {
    /// Who works here. Asks no key and no drive.
    fn here(&self) -> Here;

    /// The groups of this person. Asks no key and no drive.
    fn groups(&self) -> Vec<Group>;

    /// The people of a group, also those who left it. Asks no key and no drive.
    fn mates(&self, group: &GroupId) -> Vec<Mate>;

    /// Opens the drive of a group and does the work with it. It can take long, and ask for a key.
    ///
    /// # Errors
    ///
    /// The drive was not opened, and nothing of the work was done.
    fn with_drive(&self, group: &GroupId, work: &mut Work<'_>) -> Result<(), NotOpen>;
}

/// A project that this computer has.
#[derive(Debug, Clone)]
pub struct Held {
    /// The group whose drive it lies on.
    pub group: GroupId,
    /// The project.
    pub book: Arc<Mutex<Book>>,
}

/// The projects that this computer has.
pub type Holding = BTreeMap<ProjectId, Held>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Index {
    /// The group of each project.
    projects: BTreeMap<ProjectId, GroupId>,
}

/// A project that could not be opened from the folder of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// A newer version of AzTasks wrote it.
    Newer(ProjectId, u32),
    /// A newer version of AzTasks wrote the list of the projects.
    NewerList(u32),
    /// The folder.
    Shelf(ShelfTrouble),
}

/// The book, also after a thread that had it ended badly: every change of it is whole.
#[must_use]
pub fn lock(book: &Mutex<Book>) -> MutexGuard<'_, Book> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

fn index(shelf: &dyn Shelf) -> Result<Index, Unread> {
    match shelf.load(INDEX).map_err(Unread::Shelf)?.map(|bytes| file::read::<Index>(INDEX_IS, &bytes)) {
        Some(Read::Is(index)) => Ok(index),
        Some(Read::Newer(version)) => Err(Unread::NewerList(version)),
        // It is made anew from what the drives have.
        Some(Read::Damaged(_)) | None => Ok(Index::default()),
    }
}

/// Notes the group of a project.
fn note(project: ProjectId, group: &GroupId, shelf: &dyn Shelf) -> Result<(), ShelfTrouble> {
    shelf.change(INDEX, &mut |old| {
        let mut index = match old.map(|bytes| file::read::<Index>(INDEX_IS, &bytes)) {
            Some(Read::Is(index)) => index,
            Some(Read::Newer(version)) => return Err(ShelfTrouble::Other(format!("a newer version wrote {INDEX}: {version}"))),
            Some(Read::Damaged(_)) | None => Index::default(),
        };
        index.projects.insert(project, group.clone());
        Ok((file::write(INDEX_IS, &index), Care::OnlyCopy))
    })
}

/// Opens every project that this computer has. What could not be opened is told, and stays as it is.
pub fn open_all(me: &Person, shelf: &dyn Shelf, dice: &mut dyn Dice) -> (Holding, Vec<Unread>) {
    let mut holding = Holding::new();
    let mut unread = Vec::new();
    let index = match index(shelf) {
        Ok(index) => index,
        Err(why) => return (holding, vec![why]),
    };
    for (project, group) in index.projects {
        match open(project, &group, me, shelf, dice) {
            Ok(held) => {
                holding.insert(project, held);
            }
            Err(why) => unread.push(why),
        }
    }
    (holding, unread)
}

fn open(project: ProjectId, group: &GroupId, me: &Person, shelf: &dyn Shelf, dice: &mut dyn Dice) -> Result<Held, Unread> {
    match Book::open(project, me.clone(), shelf, dice).map_err(Unread::Shelf)? {
        // The files that nobody can read come from the drive again.
        Opened::Book(book, _damaged) => Ok(Held { group: group.clone(), book: Arc::new(Mutex::new(*book)) }),
        Opened::Newer(version) => Err(Unread::Newer(project, version)),
    }
}

/// What a new project begins with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct New {
    /// The group whose drive it lies on.
    pub group: GroupId,
    /// What the ids of its tasks begin with.
    pub key: Key,
    /// What it is called.
    pub name: String,
    /// The columns of the board, from left to right.
    pub columns: Vec<(String, Stage)>,
}

/// Why a project was not made.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotMade {
    /// Something in it is too long, or there are too many columns.
    Refused(crate::book::Edit),
    /// The folder of this computer.
    Unread(Unread),
    /// The folder could not keep it.
    Unsaved(ShelfTrouble),
}

/// Makes a project. It is in the folder of this computer then, and on the drive after the next exchange.
///
/// # Errors
///
/// Nothing was made.
pub fn create(new: &New, me: &Person, now: u64, shelf: &dyn Shelf, dice: &mut dyn Dice) -> Result<(ProjectId, Held), NotMade> {
    let id = ProjectId::draw(dice);
    let mut cells = vec![ProjectCell::Name(new.name.clone())];
    let places = Place::spread(None, None, new.columns.len(), dice);
    for ((name, stage), place) in new.columns.iter().zip(places) {
        let column = Uid::draw(dice);
        let set = [ColumnCell::Name(name.clone()), ColumnCell::Stage(*stage), ColumnCell::Place(place)];
        cells.extend(set.into_iter().map(|set| ProjectCell::Column { id: column, set }));
    }
    let held = open(id, &new.group, me, shelf, dice).map_err(NotMade::Unread)?;
    match lock(&held.book).begin(new.key.clone(), cells, now) {
        crate::book::Edit::Done => {}
        wrong @ (crate::book::Edit::Same
        | crate::book::Edit::TooLong(_)
        | crate::book::Edit::TooMany(_)
        | crate::book::Edit::NotThere) => return Err(NotMade::Refused(wrong)),
    }
    exchange::save(&held.book, shelf).map_err(NotMade::Unsaved)?;
    // Only a project that the list names is opened at the next start.
    note(id, &new.group, shelf).map_err(NotMade::Unsaved)?;
    Ok((id, held))
}

/// What the exchange with the drive of one group did.
#[derive(Debug, Default)]
pub struct Round {
    /// The projects that this computer did not have before.
    pub new: Holding,
    /// What came of each project.
    pub exchanged: BTreeMap<ProjectId, Exchanged>,
    /// Projects that could not be opened here.
    pub unread: Vec<Unread>,
    /// The list of the projects could not be read, or this computer could not note a new one.
    pub trouble: Option<Trouble>,
}

/// Brings all the projects of a group and its drive to the same state, and finds the ones that others made.
#[allow(clippy::too_many_arguments)] // one call for one round: everything that it needs comes in here
pub fn round(
    group: &GroupId,
    known: &Holding,
    ground: &dyn Ground,
    shelf: &dyn Shelf,
    me: &Person,
    at_once: usize,
    now: u64,
    dice: &mut dyn Dice,
) -> Round {
    let mut round = Round::default();
    let mut all: Holding = known.iter().filter(|(_, held)| held.group == *group).map(|(id, held)| (*id, held.clone())).collect();
    match ground.list(PROJECTS) {
        Ok(files) => {
            let there: BTreeSet<ProjectId> = files.iter().filter_map(|(name, _)| file::project_of(name)).collect();
            for id in there.into_iter().filter(|id| !known.contains_key(id)) {
                match open(id, group, me, shelf, dice) {
                    Ok(held) => {
                        if let Err(why) = note(id, group, shelf) {
                            round.trouble = Some(Trouble::Shelf(why));
                        }
                        round.new.insert(id, held.clone());
                        all.insert(id, held);
                    }
                    Err(why) => round.unread.push(why),
                }
            }
        }
        Err(why) => {
            round.trouble = Some(why);
            return round;
        }
    }
    for (id, held) in &all {
        round.exchanged.insert(*id, exchange::exchange(&held.book, ground, shelf, at_once, dice));
    }
    // A task that was moved has a copy in both projects.
    let books: Vec<&Held> = all.values().collect();
    for (at, a) in books.iter().enumerate() {
        for b in books.iter().skip(at + 1) {
            // Always the smaller id first, so that two threads never wait for each other.
            moving::carry(&mut lock(&a.book), &mut lock(&b.book), now);
        }
    }
    round
}

/// What an id or a link leads to.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leads {
    /// To this task.
    Task(ProjectId, Uid),
    /// More than one task has this id: two projects have the same letters, or a number was given twice.
    Several(Vec<(ProjectId, Uid)>),
    /// The number is another task's than the one that the link was copied from.
    NotThatOne(Vec<(ProjectId, Uid)>),
    /// To a task of a project that this computer does not have.
    NoProject(ProjectId),
    /// No task has this id.
    NotKnown,
}

/// Reads what somebody typed or pressed: an id or a link. `None`: it is neither.
#[must_use]
pub fn lead(text: &str, holding: &Holding) -> Option<Leads> {
    if let Ok(link) = Link::read(text) {
        return Some(follow(&link, holding));
    }
    Address::read(text).ok().map(|address| find(&address, holding))
}

/// What a link leads to.
pub fn follow(link: &Link, holding: &Holding) -> Leads {
    let id = link.to.project;
    match holding.get(&id) {
        None => Leads::NoProject(id),
        Some(held) => at_home(found(id, held, link.to.address.number, link.tag), holding),
    }
}

/// What an id leads to, in all the projects.
pub fn find(address: &Address, holding: &Holding) -> Leads {
    let mut all: Vec<(ProjectId, Uid)> = Vec::new();
    for (id, held) in holding {
        let is_it = lock(&held.book).project().is_some_and(|project| project.key == address.key);
        if !is_it {
            continue;
        }
        match found(*id, held, address.number, None) {
            Leads::Task(project, uid) => all.push((project, uid)),
            Leads::Several(some) | Leads::NotThatOne(some) => all.extend(some),
            Leads::NoProject(_) | Leads::NotKnown => {}
        }
    }
    at_home(several(all), holding)
}

fn several(mut all: Vec<(ProjectId, Uid)>) -> Leads {
    match (all.pop(), all.is_empty()) {
        (None, _) => Leads::NotKnown,
        (Some((project, uid)), true) => Leads::Task(project, uid),
        (Some(last), false) => {
            all.push(last);
            Leads::Several(all)
        }
    }
}

fn found(id: ProjectId, held: &Held, number: u64, tag: Option<Tag>) -> Leads {
    let all = |uids: Vec<Uid>| uids.into_iter().map(|uid| (id, uid)).collect();
    match lock(&held.book).find(number, tag) {
        Found::Task(uid) => Leads::Task(id, uid),
        Found::Several(uids) => Leads::Several(all(uids)),
        Found::NotThatOne(uids) => Leads::NotThatOne(all(uids)),
        Found::NotKnown => Leads::NotKnown,
    }
}

/// The same, with every task where it is now: one that was moved is in another project.
fn at_home(leads: Leads, holding: &Holding) -> Leads {
    let home = |at| home(at, holding);
    let homes = |all: Vec<(ProjectId, Uid)>| {
        let mut homes: Vec<(ProjectId, Uid)> = Vec::new();
        for at in all.into_iter().map(home) {
            if !homes.contains(&at) {
                homes.push(at);
            }
        }
        homes
    };
    match leads {
        Leads::Task(project, uid) => {
            let (project, uid) = home((project, uid));
            Leads::Task(project, uid)
        }
        Leads::Several(all) => several(homes(all)),
        Leads::NotThatOne(all) => Leads::NotThatOne(homes(all)),
        leads @ (Leads::NoProject(_) | Leads::NotKnown) => leads,
    }
}

/// Where a task is now.
fn home((mut project, uid): (ProjectId, Uid), holding: &Holding) -> (ProjectId, Uid) {
    // Two copies that name each other are two people who moved it at the same time, before the next exchange.
    let mut seen: BTreeSet<ProjectId> = BTreeSet::new();
    while seen.insert(project) {
        let Some(held) = holding.get(&project) else { break };
        let fate = lock(&held.book).task(uid).map(|task| task.facts().fate);
        match fate {
            Some(Fate::Moved(far)) if holding.get(&far.project).is_some_and(|held| lock(&held.book).task(uid).is_some()) => {
                project = far.project;
            }
            Some(Fate::Moved(_) | Fate::Here | Fate::Deleted) | None => break,
        }
    }
    (project, uid)
}

#[cfg(test)]
#[path = "team_test.rs"]
mod tests;
