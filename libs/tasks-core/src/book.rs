//! A project as this device knows it.
//!
//! A task is known by its uid, and it lives at a number. Most of the time that is all there is to it: the numbers of two devices are never the
//! same. After a bucket or a virtual machine was set back to an older state they can be. Then the task that the drive has under the number
//! keeps it; the other one gets a new number, and the old number names both ([`Found::Several`]). Nobody is led to the wrong one without a
//! word.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    file::{self, Read, Slot},
    ground::{Care, Etag, Shelf, ShelfTrouble, When},
    ids::{Address, Dice, Key, ProjectId, Tag, Uid},
    mention,
    numbers::{Desk, Given},
    project::{ColumnCell, Project, ProjectCell, SprintCell, COLUMNS, NAME, SPRINTS},
    sheet::{Cell, Change, Merged, Person, Sheet},
    stamp::Clock,
    task::{Born, Comment, Facts, Is, Task, TaskCell, TaskField, Words, COMMENTS, FOREIGN, LABEL, LABELS, TEXT, TIES, TITLE},
};

/// A file on the drive that this program leaves alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// A newer version of AzTasks wrote it, with this version of the files.
    Newer(u32),
    /// Nobody can read it.
    Damaged(String),
}

/// What is known of a file on the drive.
#[derive(Debug, Clone, Default)]
struct Known {
    /// The version that this device has read or written last. `None`: it never saw one, or the file is gone.
    etag: Option<Etag>,
    /// This device has something that the file does not have.
    is_ahead: bool,
    /// Counts the changes on this device, to see whether something came in while the file was being written.
    turn: u64,
    /// The file cannot be read by this program, in this version of it.
    left: Option<(Etag, Left)>,
}

impl Known {
    fn ahead(&mut self) {
        self.is_ahead = true;
        self.turn += 1;
    }
}

/// A number.
#[derive(Debug, Clone, Default)]
struct Number {
    /// The task that lives here.
    holder: Option<Uid>,
    /// Other tasks that had the number.
    also: BTreeSet<Uid>,
    known: Known,
}

/// A file of the drive as it lies in the folder of this computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Kept<T> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<Etag>,
    is_ahead: bool,
    is: T,
}

/// A task that has no number, as it lies in the folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Loose {
    task: Task,
    /// The number that it had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    was: Option<u64>,
}

/// Something that the person has to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A task has another number now: two tasks had the same one. The old number leads to both.
    Renumbered {
        /// The task.
        task: Uid,
        /// The number that it had.
        from: u64,
        /// The number that it has.
        to: u64,
    },
    /// Somebody else gave a task to the person who works here.
    Assigned {
        /// The task.
        task: Uid,
        /// Who did it.
        by: Person,
    },
    /// Somebody else named the person who works here in a comment.
    Mentioned {
        /// The task.
        task: Uid,
        /// The comment.
        comment: Uid,
        /// Who wrote it.
        by: Person,
    },
}

/// What a number or a link leads to.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// This task. It may have another number now, or be in another project, or deleted: the task says so.
    Task(Uid),
    /// More than one task had this number. The first one has it now, if any has. One that this device has not received yet is named as well.
    Several(Vec<Uid>),
    /// The number is another task's than the one that the link was copied from, and that one is not known here.
    NotThatOne(Vec<Uid>),
    /// No task that this device knows.
    NotKnown,
}

/// How a change ended.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// It was made.
    Done,
    /// The field had this value already.
    Same,
    /// The text is longer than this many characters. Nothing was changed.
    TooLong(usize),
    /// The task has this many of them already. Nothing was changed.
    TooMany(usize),
    /// There is no such task, or no project yet.
    NotThere,
}

/// What came of making a task.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made {
    /// It is there.
    Task {
        /// Which one it is.
        uid: Uid,
        /// Its number, if there was one in hand. Else it gets one when the drive is reached.
        number: Given,
    },
    /// Nothing was made: this is wrong with one of its fields.
    Refused(Edit),
}

/// How a project was opened.
#[must_use]
#[derive(Debug)]
pub enum Opened {
    /// Here it is. Files of the folder that nobody can read are named; what was in them comes from the drive again, but for changes that had not
    /// been sent.
    Book(Box<Book>, Vec<String>),
    /// A newer version of AzTasks wrote the folder.
    Newer(u32),
}

/// A project as this device knows it.
#[derive(Debug, Clone)]
pub struct Book {
    id: ProjectId,
    me: Person,
    clock: Clock,
    project: Option<Project>,
    project_known: Known,
    tasks: BTreeMap<Uid, Task>,
    numbers: BTreeMap<u64, Number>,
    /// Where each task lives. More than one number only inside [`Book::take`].
    homes: BTreeMap<Uid, BTreeSet<u64>>,
    /// The tasks without a number, and the number that they had.
    loose: BTreeMap<Uid, Option<u64>>,
    unsaved: Unsaved,
    /// The file that is being written at this moment. Only when it is there it counts as saved.
    writing: Option<Writing>,
    /// Whoever writes the files of this project holds it: one at a time, and never while he waits for the book.
    saver: Arc<Mutex<()>>,
    events: Vec<Event>,
    /// The project is read for the first time: nobody is told what happened in it before.
    is_first: bool,
    /// Counts the changes, and says at which count each task was changed last: whoever shows the tasks looks only at those.
    mark: u64,
    marks: BTreeMap<Uid, u64>,
    project_mark: u64,
}

/// What the folder of this computer does not have yet.
#[derive(Debug, Clone, Default)]
struct Unsaved {
    project: bool,
    numbers: BTreeSet<u64>,
    loose: BTreeSet<Uid>,
}

/// A file of the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writing {
    Project,
    Number(u64),
    Loose(Uid),
}

impl Book {
    fn empty(id: ProjectId, me: Person, clock: Clock) -> Book {
        Book {
            id,
            me,
            clock,
            project: None,
            project_known: Known::default(),
            tasks: BTreeMap::new(),
            numbers: BTreeMap::new(),
            homes: BTreeMap::new(),
            loose: BTreeMap::new(),
            unsaved: Unsaved::default(),
            writing: None,
            saver: Arc::default(),
            events: Vec::new(),
            is_first: true,
            mark: 0,
            marks: BTreeMap::new(),
            project_mark: 0,
        }
    }

    fn next_mark(&mut self) -> u64 {
        self.mark += 1;
        self.mark
    }

    /// Something of a task is another now: what is in it, or its number.
    fn touch(&mut self, uid: Uid) {
        let mark = self.next_mark();
        self.marks.insert(uid, mark);
    }

    /// Counts the changes of the project and of all its tasks.
    #[must_use]
    pub fn mark(&self) -> u64 {
        self.mark
    }

    /// The count at which a task was changed last.
    #[must_use]
    pub fn mark_of(&self, uid: Uid) -> u64 {
        self.marks.get(&uid).copied().unwrap_or(0)
    }

    /// The count at which the project itself was changed last.
    #[must_use]
    pub fn project_mark(&self) -> u64 {
        self.project_mark
    }

    /// Opens a project from the folder of this computer. One that is not there yet is empty until the drive was read.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    pub fn open(id: ProjectId, me: Person, shelf: &dyn Shelf, dice: &mut dyn Dice) -> Result<Opened, ShelfTrouble> {
        let device = Desk::new(id, shelf).device(dice)?;
        let mut book = Book::empty(id, me, Clock::new(device));
        let mut damaged: Vec<String> = Vec::new();
        /// The content of a file; `continue`s or answers for all that is none.
        macro_rules! read {
            ($kind:ty, $name:expr) => {
                match shelf.load($name)?.map(|bytes| file::read::<$kind>($name, &bytes)) {
                    None => None,
                    Some(Read::Is(it)) => Some(it),
                    Some(Read::Newer(version)) => return Ok(Opened::Newer(version)),
                    Some(Read::Damaged(_)) => {
                        damaged.push($name.clone());
                        None
                    }
                }
            };
        }
        if let Some(kept) = read!(Kept<Project>, &book.project_file()) {
            book.saw(&kept.is.sheet);
            book.clock.saw(kept.is.born.at);
            book.project = Some(kept.is);
            book.is_first = false;
            book.project_mark = book.next_mark();
            book.project_known = Known { etag: kept.etag, is_ahead: kept.is_ahead, ..Known::default() };
        }
        let numbers = format!("{id}/n/");
        for name in shelf.names(&numbers)? {
            let number = name.strip_prefix(&numbers).and_then(|rest| rest.strip_suffix(".json"));
            let Some(number) = number.and_then(|digits| digits.parse::<u64>().ok()) else { continue };
            let Some(kept) = read!(Kept<Slot>, &name) else { continue };
            let holder = kept.is.task.as_ref().map(|task| task.uid);
            let known = Known { etag: kept.etag, is_ahead: kept.is_ahead, ..Known::default() };
            book.numbers.insert(number, Number { holder, also: kept.is.also, known });
            if let Some(task) = kept.is.task {
                let uid = task.uid;
                let is_double = book.homes.contains_key(&uid);
                book.homes.entry(uid).or_default().insert(number);
                // drop: whether it was new does not matter here, a double is sent again in any case
                let _: Merged = book.join(task);
                if is_double {
                    book.ahead(uid);
                }
            }
        }
        for name in shelf.names(&format!("{id}/loose/"))? {
            let Some(Loose { task, was }) = read!(Loose, &name) else { continue };
            let uid = task.uid;
            let is_new = book.join(task).got;
            if book.homes.contains_key(&uid) {
                if is_new {
                    book.ahead(uid);
                }
                book.unsaved.loose.insert(uid);
            } else {
                book.loose.insert(uid, was);
            }
        }
        book.one_home_each();
        Ok(Opened::Book(Box::new(book), damaged))
    }

    /// Begins a project. It is on the drive after the next exchange.
    pub fn begin(&mut self, key: Key, cells: Vec<ProjectCell>, now: u64) -> Edit {
        let born = Born { at: self.clock.tick(now), by: self.me.clone() };
        let mut project = Project { id: self.id, key, born, sheet: Sheet::default() };
        for cell in cells {
            match check_project(&project, &cell) {
                Edit::Done => project.sheet.add(change(&mut self.clock, &self.me, &project.sheet, cell, now)),
                wrong @ (Edit::Same | Edit::TooLong(_) | Edit::TooMany(_) | Edit::NotThere) => return wrong,
            }
        }
        self.project = Some(project);
        self.is_first = false;
        self.project_mark = self.next_mark();
        self.project_known.ahead();
        self.unsaved.project = true;
        Edit::Done
    }

    /// The project.
    #[must_use]
    pub fn id(&self) -> ProjectId {
        self.id
    }

    /// Whoever works here.
    #[must_use]
    pub fn me(&self) -> &Person {
        &self.me
    }

    /// The project itself. `None`: it has not arrived yet.
    #[must_use]
    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    /// The tasks, the deleted and the moved ones too.
    pub fn tasks(&self) -> impl Iterator<Item = &Task> {
        self.tasks.values()
    }

    /// A task.
    #[must_use]
    pub fn task(&self, uid: Uid) -> Option<&Task> {
        self.tasks.get(&uid)
    }

    /// The number of a task. One that lost its number to another task is still called by it until it has a new one.
    #[must_use]
    pub fn number(&self, uid: Uid) -> Option<u64> {
        let home = self.homes.get(&uid).and_then(|homes| homes.first().copied());
        home.or_else(|| self.loose.get(&uid).copied().flatten())
    }

    /// The id of a task, as people say it: `WEB-123`.
    #[must_use]
    pub fn address(&self, uid: Uid) -> Option<Address> {
        let key = self.project.as_ref()?.key.clone();
        self.number(uid).map(|number| Address { key, number })
    }

    /// What a number leads to. `tag`: the one of the link that it came with, if it came with one.
    pub fn find(&self, number: u64, tag: Option<Tag>) -> Found {
        let here = self.numbers.get(&number);
        let mut tasks: Vec<Uid> = here.into_iter().flat_map(|here| here.holder.iter().chain(&here.also)).copied().collect();
        if let Some(tag) = tag {
            let is_it = |uid: &&Uid| uid.tag() == tag;
            // A link says which task it means. That one is right wherever it lives now.
            return match tasks.iter().find(is_it).or_else(|| self.tasks.keys().find(is_it)) {
                Some(uid) => Found::Task(*uid),
                None if tasks.is_empty() => Found::NotKnown,
                None => Found::NotThatOne(tasks),
            };
        }
        match (tasks.pop(), tasks.is_empty()) {
            (None, _) => Found::NotKnown,
            (Some(uid), true) => Found::Task(uid),
            (Some(uid), false) => {
                tasks.push(uid);
                Found::Several(tasks)
            }
        }
    }

    /// The files on the drive that this program leaves alone, by their numbers.
    pub fn left(&self) -> impl Iterator<Item = (u64, &Left)> {
        self.numbers.iter().filter_map(|(number, here)| here.known.left.as_ref().map(|(_, left)| (*number, left)))
    }

    /// The file of the project itself, if this program leaves it alone.
    #[must_use]
    pub fn project_left(&self) -> Option<&Left> {
        self.project_known.left.as_ref().map(|(_, left)| left)
    }

    /// How many files of this device the drive does not have yet.
    #[must_use]
    pub fn waiting(&self) -> usize {
        let numbers = self.numbers.values().filter(|here| here.known.is_ahead && here.known.left.is_none()).count();
        numbers + self.loose.len() + usize::from(self.project_known.is_ahead)
    }

    /// What has to be told, once.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Every number with what lies under it, as the drive should have it.
    #[cfg(test)]
    pub(crate) fn slots(&self) -> BTreeMap<u64, Slot> {
        let slot = |here: &Number| Slot { task: here.holder.map(|uid| self.tasks[&uid].clone()), also: here.also.clone() };
        self.numbers.iter().map(|(number, here)| (*number, slot(here))).collect()
    }

    // ---- changes of this device

    /// Makes a task. It gets a number at once when one is in hand.
    pub fn make(&mut self, cells: Vec<TaskCell>, now: u64, shelf: &dyn Shelf, dice: &mut dyn Dice) -> Made {
        let uid = Uid::draw(dice);
        let born = Born { at: self.clock.tick(now), by: self.me.clone() };
        let task = Task { uid, born, sheet: Sheet::default() };
        if let Some(wrong) = cells.iter().map(|cell| check(&task, cell)).find(|check| *check != Edit::Done) {
            return Made::Refused(wrong);
        }
        self.tasks.insert(uid, task);
        self.touch(uid);
        self.loose.insert(uid, None);
        self.unsaved.loose.insert(uid);
        for cell in cells {
            self.put(uid, cell, now);
        }
        Made::Task { uid, number: self.give(uid, shelf, dice) }
    }

    /// Takes in a task that comes from another project, with the same uid. Without a number for it nothing happens.
    pub(crate) fn receive(&mut self, task: Task, shelf: &dyn Shelf, dice: &mut dyn Dice) -> Given {
        let uid = task.uid;
        let given = match self.homes.get(&uid).and_then(|homes| homes.first()) {
            // It comes back to the number that it had here.
            Some(home) => Given::Number(*home),
            None => self.draw(shelf, dice),
        };
        if let Given::Number(number) = given {
            // drop: `settle_at` marks the task as changed whatever the merge found
            let _: Merged = self.join(task);
            self.settle_at(uid, number);
        }
        given
    }

    /// Gives a number to a task that has none. One that got its number in the meantime keeps it.
    pub(crate) fn give(&mut self, uid: Uid, shelf: &dyn Shelf, dice: &mut dyn Dice) -> Given {
        if let Some(home) = self.homes.get(&uid).and_then(|homes| homes.first()) {
            return Given::Number(*home);
        }
        let given = self.draw(shelf, dice);
        if let Given::Number(number) = given {
            self.settle_at(uid, number);
        }
        given
    }

    /// The next number that no task is known to have.
    fn draw(&self, shelf: &dyn Shelf, dice: &mut dyn Dice) -> Given {
        Desk::new(self.id, shelf).give(dice, |number| self.numbers.contains_key(&number))
    }

    /// A task of this device lives at a number from now on.
    fn settle_at(&mut self, uid: Uid, number: u64) {
        let here = self.numbers.entry(number).or_default();
        here.holder = Some(uid);
        self.homes.entry(uid).or_default().insert(number);
        if let Some(was) = self.loose.remove(&uid) {
            self.unsaved.loose.insert(uid);
            if let Some(from) = was {
                self.events.push(Event::Renumbered { task: uid, from, to: number });
            }
        }
        self.touch(uid);
        self.ahead(uid);
    }

    /// Joins what the copy of a task in another project has. Its changes come before everything that is done here from now on.
    pub(crate) fn join_copy(&mut self, task: Task) -> Merged {
        let uid = task.uid;
        let merged = self.join(task);
        if merged.got {
            self.ahead(uid);
        }
        merged
    }

    /// Everything that is done here from now on comes after what is in `task`.
    pub(crate) fn know(&mut self, task: &Task) {
        self.saw(&task.sheet);
        self.clock.saw(task.born.at);
    }

    /// The tasks that have no number yet.
    pub(crate) fn without_number(&self) -> Vec<Uid> {
        self.loose.keys().copied().collect()
    }

    /// Changes a field of a task.
    pub fn set(&mut self, uid: Uid, cell: TaskCell, now: u64) -> Edit {
        let Some(task) = self.tasks.get(&uid) else { return Edit::NotThere };
        match check(task, &cell) {
            Edit::Done if task.sheet.newest(&cell.field()).is_some_and(|before| before.set == cell) => Edit::Same,
            Edit::Done => {
                self.put(uid, cell, now);
                Edit::Done
            }
            other @ (Edit::Same | Edit::TooLong(_) | Edit::TooMany(_) | Edit::NotThere) => other,
        }
    }

    /// Changes a field without asking whether that changes anything.
    pub(crate) fn put(&mut self, uid: Uid, cell: TaskCell, now: u64) {
        if let Some(task) = self.tasks.get_mut(&uid) {
            task.sheet.add(change(&mut self.clock, &self.me, &task.sheet, cell, now));
            self.touch(uid);
            self.ahead(uid);
        }
    }

    /// Writes a comment.
    pub fn say(&mut self, uid: Uid, text: String, now: u64, dice: &mut dyn Dice) -> Edit {
        let made = self.clock.tick(now);
        self.set(uid, TaskCell::Comment { id: Uid::draw(dice), by: self.me.clone(), made, words: Words::Said(text) }, now)
    }

    /// Changes a field of the project.
    pub fn set_project(&mut self, cell: ProjectCell, now: u64) -> Edit {
        let Some(project) = self.project.as_ref() else { return Edit::NotThere };
        match check_project(project, &cell) {
            Edit::Done if project.sheet.newest(&cell.field()).is_some_and(|before| before.set == cell) => Edit::Same,
            Edit::Done => {
                self.put_project(cell, now);
                Edit::Done
            }
            other @ (Edit::Same | Edit::TooLong(_) | Edit::TooMany(_) | Edit::NotThere) => other,
        }
    }

    fn put_project(&mut self, cell: ProjectCell, now: u64) {
        if let Some(project) = self.project.as_mut() {
            project.sheet.add(change(&mut self.clock, &self.me, &project.sheet, cell, now));
            self.project_mark = self.next_mark();
            self.project_known.ahead();
            self.unsaved.project = true;
        }
    }

    /// The file of a task has to be written, here and on the drive.
    fn ahead(&mut self, uid: Uid) {
        for number in self.homes.get(&uid).into_iter().flatten() {
            if let Some(here) = self.numbers.get_mut(number) {
                here.known.ahead();
                self.unsaved.numbers.insert(*number);
            }
        }
        if self.loose.contains_key(&uid) {
            self.unsaved.loose.insert(uid);
        }
    }

    // ---- what comes in

    fn saw<C: Cell>(&mut self, sheet: &Sheet<C>) {
        if let Some(last) = sheet.last() {
            self.clock.saw(last);
        }
    }

    /// Joins what another copy of a task has to this one.
    fn join(&mut self, task: Task) -> Merged {
        self.know(&task);
        let uid = task.uid;
        let merged = match self.tasks.get_mut(&uid) {
            Some(ours) => {
                // The beginning is the same in every copy; if two should differ, everybody takes the same one.
                if task.born < ours.born {
                    ours.born = task.born;
                }
                ours.sheet.merge(&task.sheet)
            }
            None => {
                self.tasks.insert(uid, task);
                Merged { got: true, lacks: false }
            }
        };
        if merged.got {
            self.touch(uid);
        }
        merged
    }

    /// Notes what the person who works here has to be told of a task that has just come in.
    fn tell(&mut self, uid: Uid, before: Option<&Facts>) {
        let (false, Some(task)) = (self.is_first, self.tasks.get(&uid)) else { return };
        let after = task.facts();
        let mut events: Vec<Event> = Vec::new();
        let is_mine = |facts: &Facts| facts.assignee.as_ref() == Some(&self.me);
        if is_mine(&after) && !before.is_some_and(is_mine) {
            let by = task.sheet.newest(&TaskField::Assignee).map(|change| change.by.clone());
            events.extend(by.filter(|by| *by != self.me).map(|by| Event::Assigned { task: uid, by }));
        }
        let is_known = |comment: &Comment| before.is_some_and(|before| before.comments.iter().any(|old| old.id == comment.id));
        let to_me = |comment: &&Comment| comment.by != self.me && !is_known(comment) && mention::names(&comment.text, &self.me);
        events.extend(after.comments.iter().filter(to_me).map(|comment| Event::Mentioned {
            task: uid,
            comment: comment.id,
            by: comment.by.clone(),
        }));
        self.events.append(&mut events);
    }

    /// Everything of the project has arrived once: from now on the person who works here is told what happens.
    pub(crate) fn has_all(&mut self) {
        self.is_first = false;
    }

    /// Takes in what the drive has under a number. The task that the drive has there keeps the number.
    pub(crate) fn take(&mut self, number: u64, slot: Slot, etag: Etag) {
        let theirs = slot.task.as_ref().map(|task| task.uid);
        let ours = self.numbers.get(&number).and_then(|here| here.holder);
        let mut called: BTreeMap<Uid, Option<u64>> = BTreeMap::new();
        for uid in ours.into_iter().chain(theirs) {
            called.insert(uid, self.number(uid));
        }
        let mut is_ahead = false;
        if let Some(task) = slot.task {
            let uid = task.uid;
            let before = self.tasks.get(&uid).map(Task::facts);
            let merged = self.join(task);
            if merged.got {
                self.tell(uid, before.as_ref());
            }
            is_ahead = merged.lacks;
            if merged.got && ours != Some(uid) {
                self.ahead(uid);
            }
        }
        let has_other_home = theirs.is_some_and(|uid| self.homes.contains_key(&uid));
        let here = self.numbers.entry(number).or_default();
        let holder = match (ours, theirs) {
            (_, None) => None,
            // It has moved out, and the drive does not know it yet.
            (None, Some(uid)) if has_other_home && here.also.contains(&uid) => None,
            (_, Some(uid)) => Some(uid),
        };
        here.also.extend(ours.into_iter().chain(theirs).chain(slot.also.iter().copied()));
        if let Some(uid) = holder {
            here.also.remove(&uid);
        }
        is_ahead |= holder != theirs || here.also != slot.also;
        here.holder = holder;
        here.known = Known { etag: Some(etag), is_ahead, turn: here.known.turn + 1, left: None };
        self.unsaved.numbers.insert(number);
        if ours != holder {
            if let Some(uid) = ours {
                self.leave(uid, number);
            }
            if let Some(uid) = holder {
                self.homes.entry(uid).or_default().insert(number);
                self.touch(uid);
                if self.loose.remove(&uid).is_some() {
                    self.unsaved.loose.insert(uid);
                }
            }
        }
        self.one_home_each();
        for (uid, before) in called {
            if let (Some(from), Some(to)) = (before, self.number(uid)) {
                if from != to {
                    self.events.push(Event::Renumbered { task: uid, from, to });
                }
            }
        }
    }

    /// A task does not live at a number any more.
    fn leave(&mut self, uid: Uid, number: u64) {
        self.touch(uid);
        if let Some(homes) = self.homes.get_mut(&uid) {
            homes.remove(&number);
            if homes.is_empty() {
                self.homes.remove(&uid);
                self.loose.insert(uid, Some(number));
                self.unsaved.loose.insert(uid);
            }
        }
    }

    /// A task that lives at two numbers keeps the smaller one: two devices found a new number for it at the same time.
    fn one_home_each(&mut self) {
        let doubles = self.homes.iter().filter(|(_, homes)| homes.len() > 1);
        let doubles: Vec<(Uid, u64)> = doubles.flat_map(|(uid, homes)| homes.iter().skip(1).map(|number| (*uid, *number))).collect();
        for (uid, number) in doubles {
            if let Some(here) = self.numbers.get_mut(&number) {
                here.holder = None;
                here.also.insert(uid);
                here.known.ahead();
                self.unsaved.numbers.insert(number);
            }
            self.leave(uid, number);
            // The one that stays has everything that lay at the other one.
            self.ahead(uid);
        }
    }

    /// The drive has a file that this program cannot read.
    pub(crate) fn leave_alone(&mut self, number: u64, etag: Etag, left: Left) {
        self.numbers.entry(number).or_default().known.left = Some((etag, left));
    }

    /// Takes in the project's own file.
    pub(crate) fn take_project(&mut self, theirs: Project, etag: Etag) {
        self.saw(&theirs.sheet);
        self.clock.saw(theirs.born.at);
        let merged = match self.project.as_mut() {
            Some(ours) => ours.sheet.merge(&theirs.sheet),
            None => {
                self.project = Some(theirs);
                Merged { got: true, lacks: false }
            }
        };
        if merged.got {
            self.project_mark = self.next_mark();
        }
        let is_ahead = merged.lacks;
        self.project_known = Known { etag: Some(etag), is_ahead, turn: self.project_known.turn + 1, left: None };
        self.unsaved.project = true;
    }

    // ---- what goes out

    /// Which of these files have to be read: all that are new, or have changed. What the drive had and has no more is put back.
    pub(crate) fn wanted(&mut self, listed: &BTreeMap<u64, Etag>) -> Vec<(u64, Etag)> {
        let known = self.numbers.iter().filter(|(_, here)| here.known.etag.is_some() || here.known.left.is_some());
        let missing: Vec<u64> = known.map(|(number, _)| *number).filter(|number| !listed.contains_key(number)).collect();
        for number in missing {
            self.gone(number);
        }
        let is_known = |number: &u64, etag: &Etag| {
            self.numbers.get(number).is_some_and(|here| match &here.known.left {
                Some((left, _)) => left == etag,
                None => here.known.etag.as_ref() == Some(etag),
            })
        };
        listed.iter().filter(|(number, etag)| !is_known(number, etag)).map(|(number, etag)| (*number, etag.clone())).collect()
    }

    /// The drive has no file under a number that this device has seen there: it is put back.
    pub(crate) fn gone(&mut self, number: u64) {
        if self.numbers.get(&number).is_some_and(|here| here.holder.is_none() && here.also.is_empty()) {
            // Nobody here ever read it, so there is nothing to put back.
            self.numbers.remove(&number);
        } else if let Some(here) = self.numbers.get_mut(&number) {
            here.known.etag = None;
            here.known.left = None;
            here.known.ahead();
            self.unsaved.numbers.insert(number);
        }
    }

    /// The highest number that a task is known to have.
    pub(crate) fn highest(&self) -> u64 {
        self.numbers.keys().next_back().copied().unwrap_or(0)
    }

    /// The next file for the drive after `done`: new numbers first, then the others, and at the end the numbers that nobody has any more, when
    /// the task is safe at its new one.
    pub(crate) fn outgoing(&self, done: &BTreeSet<u64>) -> Option<Outgoing> {
        let ready = self.numbers.iter().filter(|(number, here)| !done.contains(*number) && self.is_ready(here));
        let (number, _) = ready.min_by_key(|(number, here)| (here.holder.is_none(), here.known.etag.is_some(), **number))?;
        self.outgoing_of(*number)
    }

    fn is_ready(&self, here: &Number) -> bool {
        let is_safe = |uid: &Uid| {
            let home = self.homes.get(uid).and_then(|homes| homes.first()).and_then(|number| self.numbers.get(number));
            home.is_some_and(|home| !home.known.is_ahead) || !self.tasks.contains_key(uid)
        };
        here.known.is_ahead && here.known.left.is_none() && (here.holder.is_some() || here.also.iter().all(is_safe))
    }

    /// The file of a number for the drive, if there is something new in it.
    pub(crate) fn outgoing_of(&self, number: u64) -> Option<Outgoing> {
        let here = self.numbers.get(&number).filter(|here| self.is_ready(here))?;
        let slot = Slot { task: here.holder.and_then(|uid| self.tasks.get(&uid)).cloned(), also: here.also.clone() };
        Some(Outgoing {
            bytes: file::write_slot(self.id, number, &slot),
            number,
            when: here.known.etag.clone().map_or(When::New, When::Still),
            turn: here.known.turn,
        })
    }

    /// A file of a number is on the drive.
    pub(crate) fn sent(&mut self, number: u64, turn: u64, etag: Etag) {
        if let Some(here) = self.numbers.get_mut(&number) {
            here.known.etag = Some(etag);
            here.known.is_ahead = here.known.turn != turn;
            self.unsaved.numbers.insert(number);
        }
    }

    /// The project's own file for the drive, if there is something new in it.
    pub(crate) fn outgoing_project(&self) -> Option<(Vec<u8>, When, u64)> {
        let project = self.project.as_ref().filter(|_| self.project_known.is_ahead && self.project_known.left.is_none())?;
        let when = self.project_known.etag.clone().map_or(When::New, When::Still);
        Some((file::write_project(project), when, self.project_known.turn))
    }

    /// The project's own file is on the drive.
    pub(crate) fn sent_project(&mut self, turn: u64, etag: Etag) {
        self.project_known.etag = Some(etag);
        self.project_known.is_ahead = self.project_known.turn != turn;
        self.unsaved.project = true;
    }

    /// The version of the project's file that this device knows. `None`: none, or the file is gone.
    pub(crate) fn project_etag(&self) -> Option<&Etag> {
        match &self.project_known.left {
            Some((etag, _)) => Some(etag),
            None => self.project_known.etag.as_ref(),
        }
    }

    /// The drive has no file of the project: it is put back.
    pub(crate) fn project_gone(&mut self) {
        if self.project_known.etag.take().is_some() {
            self.project_known.ahead();
            self.unsaved.project = true;
        }
    }

    /// The project's file cannot be read by this program.
    pub(crate) fn leave_project_alone(&mut self, etag: Etag, left: Left) {
        self.project_known.left = Some((etag, left));
    }

    // ---- the folder of this computer

    fn project_file(&self) -> String {
        format!("{}/project.json", self.id)
    }

    fn number_file(&self, number: u64) -> String {
        format!("{}/n/{number}.json", self.id)
    }

    fn loose_file(&self, uid: Uid) -> String {
        loose_name(self.id, uid)
    }

    /// Whether the folder has everything.
    #[must_use]
    pub fn is_saved(&self) -> bool {
        self.writing.is_none() && !self.unsaved.project && self.unsaved.numbers.is_empty() && self.unsaved.loose.is_empty()
    }

    /// The lock of whoever writes the files of this project.
    pub(crate) fn saver(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.saver)
    }

    /// Writes what is new to the folder of this computer. What another process of this computer wrote there in the meantime is taken in.
    ///
    /// # Errors
    ///
    /// Something could not be written, or another thread is writing at this moment. It stays open, and the next call tries again.
    pub fn save(&mut self, shelf: &dyn Shelf) -> Result<(), ShelfTrouble> {
        if self.writing.is_some() {
            // It cannot be waited for: it needs the book to end.
            return Err(ShelfTrouble::Other("the project is being saved at this moment".to_owned()));
        }
        while let Some(errand) = self.errand() {
            match errand.run(shelf) {
                Ok(done) => self.done(done),
                Err(why) => {
                    self.undone();
                    return Err(why);
                }
            }
        }
        Ok(())
    }

    /// The next file that the folder has to get. It is written without the book, so that nobody waits for the disk.
    pub(crate) fn errand(&mut self) -> Option<Errand> {
        // Of a thread that ended badly.
        self.undone();
        let errand = self.next_errand()?;
        self.writing = Some(match &errand {
            Errand::Project { .. } => Writing::Project,
            Errand::Number { number, .. } => Writing::Number(*number),
            Errand::Loose { loose, .. } => Writing::Loose(loose.task.uid),
            Errand::Forget { uid, .. } => Writing::Loose(*uid),
        });
        Some(errand)
    }

    fn next_errand(&mut self) -> Option<Errand> {
        if std::mem::take(&mut self.unsaved.project) {
            if let Some(project) = self.project.clone() {
                let known = &self.project_known;
                let kept = Kept { etag: known.etag.clone(), is_ahead: known.is_ahead, is: project };
                return Some(Errand::Project { name: self.project_file(), kept });
            }
        }
        // Tasks without a number first: one that lost its number is only in the file that is about to get another task.
        let loose = |uid: &Uid| Some((*uid, *self.loose.get(uid)?, self.tasks.get(uid)?));
        if let Some((uid, was, task)) = self.unsaved.loose.iter().find_map(loose) {
            let errand = Errand::Loose { name: self.loose_file(uid), loose: Loose { task: task.clone(), was } };
            self.unsaved.loose.remove(&uid);
            return Some(errand);
        }
        // A number that nobody has any more comes after the one that its task has now.
        let is_vacant = |number: &u64| self.numbers.get(number).is_some_and(|here| here.holder.is_none());
        while let Some(number) = self.unsaved.numbers.iter().copied().min_by_key(|number| (is_vacant(number), *number)) {
            self.unsaved.numbers.remove(&number);
            let Some(here) = self.numbers.get(&number) else { continue };
            if here.holder.is_none() && here.also.is_empty() {
                // Only known as a file that this program leaves alone.
                continue;
            }
            let slot = Slot { task: here.holder.and_then(|uid| self.tasks.get(&uid)).cloned(), also: here.also.clone() };
            let kept = Kept { etag: here.known.etag.clone(), is_ahead: here.known.is_ahead, is: slot };
            return Some(Errand::Number { name: self.number_file(number), project: self.id, number, kept });
        }
        let uid = self.unsaved.loose.pop_first()?;
        Some(Errand::Forget { name: self.loose_file(uid), uid, task: self.tasks.get(&uid).cloned() })
    }

    /// Takes in what the folder had more than the book.
    pub(crate) fn done(&mut self, done: Done) {
        self.writing = None;
        match done {
            Done::Nothing => {}
            Done::Project(theirs) => {
                self.saw(&theirs.sheet);
                if let Some(ours) = self.project.as_mut() {
                    // drop: the project goes out again whatever the merge found
                    let _: Merged = ours.sheet.merge(&theirs.sheet);
                }
                self.project_known.ahead();
                self.project_mark = self.next_mark();
            }
            Done::Loose(loose) => self.beside(loose),
            Done::Number { number, more, also, other } => {
                if let Some(other) = other {
                    // It was laid beside its old file until its own one is written.
                    self.beside(Loose { task: other, was: Some(number) });
                }
                let has_more = more.is_some() || !also.is_empty();
                if let Some(task) = more {
                    // drop: only what the file had more is joined, and that is known already
                    let _: Merged = self.join(task);
                }
                if let Some(here) = self.numbers.get_mut(&number).filter(|_| has_more) {
                    here.also.extend(also.into_iter().filter(|uid| here.holder != Some(*uid)));
                    here.known.ahead();
                }
            }
        }
    }

    /// Takes in a task that lies in a file of its own in the folder. Its file goes when the one of its number has all of it. A task that has no
    /// number in this book, because another process of this computer made it, gets one from here, and its old number leads to it too.
    fn beside(&mut self, Loose { task, was }: Loose) {
        let uid = task.uid;
        if self.join(task).got {
            self.ahead(uid);
        }
        if !self.homes.contains_key(&uid) {
            self.loose.entry(uid).or_insert(was);
            if let Some((number, here)) = was.and_then(|was| Some((was, self.numbers.get_mut(&was)?))) {
                if here.also.insert(uid) {
                    here.known.ahead();
                    self.unsaved.numbers.insert(number);
                }
            }
        }
        self.unsaved.loose.insert(uid);
    }

    /// The file that was being written is not there: it stays open.
    pub(crate) fn undone(&mut self) {
        match self.writing.take() {
            Some(Writing::Project) => self.unsaved.project = true,
            Some(Writing::Number(number)) => {
                self.unsaved.numbers.insert(number);
            }
            Some(Writing::Loose(uid)) => {
                self.unsaved.loose.insert(uid);
            }
            None => {}
        }
    }
}

/// A file that the folder has to get, or to lose.
pub(crate) enum Errand {
    Project { name: String, kept: Kept<Project> },
    Loose { name: String, loose: Loose },
    Number { name: String, project: ProjectId, number: u64, kept: Kept<Slot> },
    /// `task`: what the file of its number has, or more.
    Forget { name: String, uid: Uid, task: Option<Task> },
}

/// What came of it: what the folder had more, from another process of this computer.
#[must_use]
pub(crate) enum Done {
    Nothing,
    Project(Project),
    Loose(Loose),
    Number { number: u64, more: Option<Task>, also: BTreeSet<Uid>, other: Option<Task> },
}

impl Errand {
    /// Writes the file. What it has more than the book stays in it.
    pub(crate) fn run(&self, shelf: &dyn Shelf) -> Result<Done, ShelfTrouble> {
        match self {
            Errand::Project { name, kept } => {
                let mut kept = kept.clone();
                let mut got = false;
                shelf.change(name, &mut |old| {
                    if let Some(old) = parse::<Kept<Project>>(name, old)? {
                        got = kept.is.sheet.merge(&old.is.sheet).got;
                        kept.is_ahead |= got;
                    }
                    Ok((file::write(name, &kept), care(kept.is_ahead)))
                })?;
                Ok(if got { Done::Project(kept.is) } else { Done::Nothing })
            }
            Errand::Loose { name, loose } => save_loose(shelf, name, loose.clone()).map(|()| Done::Nothing),
            Errand::Number { name, project, number, kept } => {
                let mut kept = kept.clone();
                let holder = kept.is.task.as_ref().map(|task| task.uid);
                let before = parse::<Kept<Slot>>(name, shelf.load(name)?)?.and_then(|kept| kept.is.task);
                // The file has another task. That one is laid beside it until its own file is written.
                let other = before.filter(|before| Some(before.uid) != holder);
                if let Some(task) = other.clone() {
                    let beside = loose_name(*project, task.uid);
                    save_loose(shelf, &beside, Loose { task, was: Some(*number) })?;
                }
                let (mut got, mut also) = (false, BTreeSet::new());
                shelf.change(name, &mut |old| {
                    if let Some(old) = parse::<Kept<Slot>>(name, old)? {
                        match (kept.is.task.as_mut(), old.is.task) {
                            (Some(ours), Some(old)) if ours.uid == old.uid => got = ours.sheet.merge(&old.sheet).got,
                            (Some(_) | None, Some(old)) if other.as_ref() != Some(&old) => {
                                // It came in the moment since the file was looked at. The next call lays it beside.
                                return Err(ShelfTrouble::Other("another window wrote it at the same moment".to_owned()));
                            }
                            (Some(_) | None, Some(_) | None) => {}
                        }
                        also = old.is.also.into_iter().filter(|uid| Some(*uid) != holder && !kept.is.also.contains(uid)).collect();
                        kept.is.also.extend(also.iter().copied());
                        kept.is_ahead |= got || !also.is_empty();
                    }
                    Ok((file::write(name, &kept), care(kept.is_ahead)))
                })?;
                Ok(Done::Number { number: *number, more: kept.is.task.filter(|_| got), also, other })
            }
            Errand::Forget { name, task, .. } => {
                let mut more = None;
                shelf.forget(name, &mut |bytes| match parse::<Loose>(name, Some(bytes.to_vec())) {
                    Ok(Some(loose)) => {
                        // Another process of this computer may have changed the task since.
                        let is_known = task.clone().is_some_and(|mut task| !task.sheet.merge(&loose.task.sheet).got);
                        more = Some(loose).filter(|_| !is_known);
                        is_known
                    }
                    Ok(None) => true,
                    // It is of a newer version, which takes it away itself.
                    Err(ShelfTrouble::Full | ShelfTrouble::NoRight | ShelfTrouble::Other(_)) => false,
                })?;
                Ok(more.map_or(Done::Nothing, Done::Loose))
            }
        }
    }
}

fn save_loose(shelf: &dyn Shelf, name: &str, mut loose: Loose) -> Result<(), ShelfTrouble> {
    shelf.change(name, &mut |old| {
        if let Some(old) = parse::<Loose>(name, old)? {
            // drop: the file is written whole in any case
            let _: Merged = loose.task.sheet.merge(&old.task.sheet);
        }
        Ok((file::write(name, &loose), Care::OnlyCopy))
    })
}

fn loose_name(project: ProjectId, uid: Uid) -> String {
    format!("{project}/loose/{uid}.json")
}

/// The next change of a field in `sheet`.
fn change<C: Cell>(clock: &mut Clock, me: &Person, sheet: &Sheet<C>, set: C, now: u64) -> Change<C> {
    let over = sheet.newest(&set.field()).map(|before| before.at);
    let at = clock.tick(now);
    Change { at, set, by: me.clone(), clock: (at.ms != now).then_some(now), over }
}

fn length(text: &str, most: usize) -> Edit {
    if text.chars().count() > most { Edit::TooLong(most) } else { Edit::Done }
}

/// Room for one more, or for a change of one that is there: that is possible also when there are too many already.
fn room(has_it: bool, count: usize, most: usize) -> Edit {
    if has_it || count < most { Edit::Done } else { Edit::TooMany(most) }
}

/// Whether a value is within the limits of a project.
fn check_project(project: &Project, cell: &ProjectCell) -> Edit {
    let length = match cell {
        ProjectCell::Name(name)
        | ProjectCell::Column { set: ColumnCell::Name(name), .. }
        | ProjectCell::Sprint { set: SprintCell::Name(name), .. } => length(name, NAME),
        ProjectCell::Text(text) | ProjectCell::Sprint { set: SprintCell::Goal(text), .. } => length(text, TEXT),
        ProjectCell::Unit(_)
        | ProjectCell::Fate(_)
        | ProjectCell::Column { set: ColumnCell::Stage(_) | ColumnCell::Place(_) | ColumnCell::Is(_), .. }
        | ProjectCell::Sprint { set: SprintCell::From(_) | SprintCell::To(_) | SprintCell::Stage(_), .. } => Edit::Done,
    };
    match (length, cell) {
        (Edit::Done, ProjectCell::Column { set: ColumnCell::Is(Is::Gone), .. }) => Edit::Done,
        (Edit::Done, ProjectCell::Column { id, .. }) => {
            let columns = project.facts().columns;
            room(columns.iter().any(|(column, _)| column == id), columns.len(), COLUMNS)
        }
        (Edit::Done, ProjectCell::Sprint { id, .. }) => {
            let sprints = project.facts().sprints;
            room(sprints.contains_key(id), sprints.len(), SPRINTS)
        }
        (Edit::Done, ProjectCell::Name(_) | ProjectCell::Text(_) | ProjectCell::Unit(_) | ProjectCell::Fate(_)) => Edit::Done,
        (wrong @ (Edit::Same | Edit::TooLong(_) | Edit::TooMany(_) | Edit::NotThere), _) => wrong,
    }
}

/// Whether a value is within the limits of a task.
fn check(task: &Task, cell: &TaskCell) -> Edit {
    match cell {
        TaskCell::Title(text) => length(text, TITLE),
        TaskCell::Text(text) => length(text, TEXT),
        TaskCell::Comment { id, words: Words::Said(text), .. } => match length(text, TEXT) {
            Edit::Done => {
                let comments = task.facts().comments;
                room(comments.iter().any(|comment| comment.id == *id), comments.len(), COMMENTS)
            }
            other @ (Edit::Same | Edit::TooLong(_) | Edit::TooMany(_) | Edit::NotThere) => other,
        },
        TaskCell::Label { name, is: Is::There } => match length(name, LABEL) {
            Edit::Done => {
                let labels = task.facts().labels;
                room(labels.contains(name), labels.len(), LABELS)
            }
            other @ (Edit::Same | Edit::TooLong(_) | Edit::TooMany(_) | Edit::NotThere) => other,
        },
        TaskCell::Tie { kind, to, is: Is::There, .. } => {
            let ties = task.facts().ties;
            room(ties.contains_key(&(*kind, *to)), ties.len(), TIES)
        }
        TaskCell::Foreign { name, .. } => {
            let foreign = task.facts().foreign;
            room(foreign.contains_key(name), foreign.len(), FOREIGN)
        }
        TaskCell::Comment { words: Words::Deleted, .. }
        | TaskCell::Label { is: Is::Gone, .. }
        | TaskCell::Tie { is: Is::Gone, .. }
        | TaskCell::Kind(_)
        | TaskCell::Column(_)
        | TaskCell::Assignee(_)
        | TaskCell::Reporter(_)
        | TaskCell::Priority(_)
        | TaskCell::Estimate(_)
        | TaskCell::Sprint(_)
        | TaskCell::Place(_)
        | TaskCell::Parent(_)
        | TaskCell::Due(_)
        | TaskCell::Hold(_)
        | TaskCell::Fate(_)
        | TaskCell::From(_) => Edit::Done,
    }
}

/// A file for the drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outgoing {
    pub(crate) number: u64,
    pub(crate) bytes: Vec<u8>,
    pub(crate) when: When,
    pub(crate) turn: u64,
}

/// How well a file of the drive has to be kept here.
fn care(is_ahead: bool) -> Care {
    if is_ahead { Care::OnlyCopy } else { Care::OnTheDrive }
}

/// A file of the folder, if it can be read. One that is damaged is written anew.
///
/// # Errors
///
/// A newer version of AzTasks wrote it: this one must not write over it.
fn parse<T: DeserializeOwned>(name: &str, bytes: Option<Vec<u8>>) -> Result<Option<T>, ShelfTrouble> {
    let Some(bytes) = bytes else { return Ok(None) };
    match file::read::<T>(name, &bytes) {
        Read::Is(it) => Ok(Some(it)),
        Read::Damaged(_) => Ok(None),
        Read::Newer(_) => Err(ShelfTrouble::Other("a newer version of AzTasks wrote it".to_owned())),
    }
}

#[cfg(test)]
#[path = "book_test.rs"]
mod tests;
