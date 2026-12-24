//! Many devices at random: they make tasks, change them, drag them, move them to the other project, and exchange them over a drive whose
//! line is cut at every place. They crash, their disks fill up, their clocks are wrong. In some runs a folder is copied to a second computer or
//! comes back from a backup, in others a whole virtual machine or the bucket is set back. At the end everybody exchanges until nothing moves,
//! and then everything has to be right (`World::check`).
//!
//! `AZ_TASKS_RUNS` runs that many seeds, `AZ_TASKS_FIRST` is the first of them. A seed always gives the same run. The tests at the end plant a
//! fault each and want it found.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Mutex,
    },
};

use crate::{
    book::{Book, Edit, Event, Found, Made, Opened},
    exchange::{exchange, Ended},
    fakes_test::{locked, Bucket, Disk, Files, Link, Roll, Way},
    file::{self, Read},
    ids::{Dice, Key, ProjectId, Uid},
    moving::{carry, relocate, Moved},
    numbers::Given,
    project::{ColumnCell, ProjectCell, Stage},
    rank::{self, Place},
    sheet::{Cell, Change, Person},
    task::{Fate, Hold, Is, Kind, Priority, Task, TaskCell, TaskField, Words},
};

const PROJECTS: [ProjectId; 2] = [ProjectId(0xa), ProjectId(0xb)];
/// Where the run begins: milliseconds since 1970.
const START: u64 = 1_766_500_000_000;

/// A fault that is built into the world on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    None,
    /// The file of the numbers comes back from a backup, and nobody notices.
    BackupUnseen,
    /// A second computer goes on with the numbers of the first one.
    CopyUnseen,
    /// The drive writes over a file that is there.
    DriveOverwrites,
}

/// What can happen in a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Harm {
    /// Cuts, crashes, full disks, wrong clocks.
    Usual,
    /// And folders that are copied or come back from a backup.
    Copies,
    /// And whole machines that are set back.
    Machines,
    /// And the bucket.
    Buckets,
}

struct Device {
    who: usize,
    disk: Disk,
    books: [Mutex<Book>; 2],
    /// Whether somebody works on it. The others come later.
    is_used: Mutex<bool>,
    /// How far its clock is off.
    clock: Mutex<i64>,
    is_busy: Mutex<bool>,
    backup: Mutex<Option<Files>>,
    /// What was changed and is not on the disk yet.
    unsaved: Mutex<Vec<Mark>>,
}

/// A change that somebody made: the project, the task, the change.
type Mark = (usize, Uid, Change<TaskCell>);

struct World {
    plant: Plant,
    harm: Harm,
    dice: Mutex<Roll>,
    bucket: Mutex<Bucket>,
    old_bucket: Mutex<Option<Bucket>>,
    devices: Vec<Device>,
    now: AtomicU64,
    /// How many exchanges run inside one another.
    depth: AtomicUsize,
    is_calm: Mutex<bool>,
    was_copied: Mutex<bool>,
    was_set_back: Mutex<bool>,
    /// Every number that somebody has seen, and the task that he saw under it.
    shown: Mutex<BTreeSet<(usize, u64, Uid)>>,
    /// The numbers of `shown` that no disk and no drive knew after a folder came back from a backup: they lead to nothing, and must never
    /// lead to another task.
    lost: Mutex<BTreeSet<(usize, u64, Uid)>>,
    /// Every change that must be there at the end.
    must: Mutex<Vec<Mark>>,
    wrong: Mutex<Vec<String>>,
    log: Mutex<String>,
    steps: AtomicU64,
}

fn person(who: usize) -> Person {
    Person::Member(format!("person-{who}"))
}

fn open(at: usize, who: usize, disk: &Disk, dice: &mut Roll) -> Book {
    match Book::open(PROJECTS[at], person(who), disk, dice).unwrap() {
        Opened::Book(book, _damaged) => *book,
        Opened::Newer(version) => panic!("version {version}"),
    }
}

impl World {
    fn new(seed: u64, plant: Plant, harm: Harm) -> World {
        let mut dice = Roll(seed);
        let count = 3 + dice.below(5);
        // Places for the computers that come later.
        let devices = (0..count + 4).map(|n| {
            let disk = Disk::default();
            locked(&disk.0).next_inode = (n as u64 + 1) << 32;
            // Some people have two computers.
            let who = n * 2 / 3;
            let books = [0, 1].map(|at| Mutex::new(open(at, who, &disk, &mut dice)));
            let clock = if dice.percent(30) { dice.below(200_000_000) as i64 - 100_000_000 } else { dice.below(2_000) as i64 };
            let nothing = Mutex::new(Vec::new());
            let (is_used, is_busy) = (Mutex::new(n < count), Mutex::new(false));
            Device { who, disk, books, is_used, clock: Mutex::new(clock), is_busy, backup: Mutex::new(None), unsaved: nothing }
        });
        let devices: Vec<Device> = devices.collect();
        let bucket = Bucket { overwrites: plant == Plant::DriveOverwrites, ..Bucket::default() };
        let world = World {
            plant,
            harm,
            dice: Mutex::new(dice),
            bucket: Mutex::new(bucket),
            old_bucket: Mutex::new(None),
            devices,
            now: AtomicU64::new(START),
            depth: AtomicUsize::new(0),
            is_calm: Mutex::new(false),
            was_copied: Mutex::new(false),
            was_set_back: Mutex::new(false),
            shown: Mutex::new(BTreeSet::new()),
            lost: Mutex::new(BTreeSet::new()),
            must: Mutex::new(Vec::new()),
            wrong: Mutex::new(Vec::new()),
            log: Mutex::new(String::new()),
            steps: AtomicU64::new(0),
        };
        for (at, key) in ["WEB", "APP"].into_iter().enumerate() {
            let mut book = locked(&world.devices[0].books[at]);
            let id = Uid::draw(&mut *locked(&world.dice));
            let cells = [ColumnCell::Name("To do".into()), ColumnCell::Stage(Stage::Open), ColumnCell::Is(Is::There)];
            let mut cells: Vec<ProjectCell> = cells.into_iter().map(|set| ProjectCell::Column { id, set }).collect();
            cells.push(ProjectCell::Name(key.to_owned()));
            assert_eq!(book.begin(Key::read(key).unwrap(), cells, START), Edit::Done);
        }
        world
    }

    fn below(&self, n: usize) -> usize {
        locked(&self.dice).below(n)
    }

    fn percent(&self, chance: usize) -> bool {
        locked(&self.dice).percent(chance)
    }

    fn say(&self, text: String) {
        writeln!(locked(&self.log), "{:indent$}{text}", "", indent = self.depth.load(Ordering::Relaxed) * 2).unwrap();
    }

    fn complain(&self, text: String) {
        self.say(format!("WRONG: {text}"));
        locked(&self.wrong).push(text);
    }

    /// The time on the clock of a device.
    fn wall(&self, device: usize) -> u64 {
        let now = self.now.fetch_add(1 + self.below(400) as u64, Ordering::Relaxed);
        now.checked_add_signed(*locked(&self.devices[device].clock)).unwrap()
    }

    // ---- what a device does

    /// Writes down which numbers can be seen on a device now.
    fn look(&self, device: usize) {
        for at in 0..2 {
            let mut book = locked(&self.devices[device].books[at]);
            for task in book.tasks() {
                locked(&self.shown).extend(book.number(task.uid).map(|number| (at, number, task.uid)));
            }
            let may_change = *locked(&self.was_set_back) || *locked(&self.was_copied) || self.plant != Plant::None;
            for event in book.take_events() {
                let (task, from, to) = match event {
                    Event::Renumbered { task, from, to } => (task, from, to),
                    Event::Assigned { .. } | Event::Mentioned { .. } => continue,
                };
                // Two people can move a task to the other project at the same time: then it has two numbers there for a moment.
                if !may_change && book.task(task).unwrap().facts().from.is_none() {
                    self.complain(format!("on {device} the task {} went from {from} to {to}", task.tag()));
                }
            }
        }
    }

    fn save(&self, device: usize) {
        let here = &self.devices[device];
        let saved = [0, 1].map(|at| {
            let mut book = locked(&here.books[at]);
            book.save(&here.disk).is_ok() && book.is_saved()
        });
        if saved == [true, true] {
            locked(&self.must).append(&mut locked(&here.unsaved));
        }
        self.look(device);
    }

    /// Notes the newest change of a field: it must be there at the end.
    fn made(&self, device: usize, at: usize, book: &Book, uid: Uid, field: &TaskField) {
        let change = book.task(uid).and_then(|task| task.sheet.newest(field)).cloned().unwrap();
        locked(&self.devices[device].unsaved).push((at, uid, change));
    }

    fn set(&self, device: usize, at: usize, uid: Uid, cell: TaskCell) {
        let wall = self.wall(device);
        let mut book = locked(&self.devices[device].books[at]);
        let field = cell.field();
        let before = book.task(uid).and_then(|task| task.sheet.newest(&field)).map(|change| change.at);
        if book.set(uid, cell.clone(), wall) == Edit::Done {
            let after = book.task(uid).and_then(|task| task.sheet.newest(&field)).cloned().unwrap();
            if after.set != cell || Some(after.at) <= before {
                self.complain(format!("on {device} somebody saw {before:?} and changed it, and has {after:?}"));
            }
            self.made(device, at, &book, uid, &field);
        }
    }

    fn make(&self, device: usize, at: usize) {
        let wall = self.wall(device);
        let mut book = locked(&self.devices[device].books[at]);
        let last = book.tasks().filter_map(|task| task.facts().place).max();
        let place = Place::between(last.as_ref(), None, &mut *locked(&self.dice));
        let title = format!("task {}", self.steps.load(Ordering::Relaxed));
        let cells = vec![TaskCell::Title(title), TaskCell::Place(place)];
        let made = book.make(cells, wall, &self.devices[device].disk, &mut *locked(&self.dice));
        let Made::Task { uid, number } = made else { panic!("{made:?}") };
        self.say(format!("{device} makes {} in {at}: {number:?}", uid.tag()));
        self.made(device, at, &book, uid, &TaskField::Title);
    }

    /// The tasks that are shown on a device: not the deleted and the moved ones.
    fn here(&self, device: usize, at: usize) -> Vec<Uid> {
        let book = locked(&self.devices[device].books[at]);
        let here = book.tasks().filter(|task| task.facts().fate == Fate::Here).map(|task| task.uid);
        here.collect()
    }

    fn change(&self, device: usize, at: usize) {
        // Also the ones that were moved away: somebody has their old window open.
        let all: Vec<Uid> = locked(&self.devices[device].books[at]).tasks().map(|task| task.uid).collect();
        let Some(uid) = locked(&self.dice).of(&all).copied() else { return };
        let n = self.below(1_000);
        let cell = match self.below(9) {
            0 | 1 => TaskCell::Title(format!("title {n}")),
            2 => TaskCell::Text(format!("text {n}")),
            3 => TaskCell::Kind([Kind::Task, Kind::Bug, Kind::Story, Kind::Epic][n % 4]),
            4 => TaskCell::Priority([Priority::Highest, Priority::High, Priority::Low][n % 3]),
            5 => TaskCell::Assignee((n % 3 > 0).then(|| person(n % 5))),
            6 => TaskCell::Hold(if n % 2 == 0 { Hold::Blocked } else { Hold::Free }),
            7 => TaskCell::Label { name: format!("label {}", n % 4), is: if n % 8 < 5 { Is::There } else { Is::Gone } },
            _ => TaskCell::Column(Uid(n as u128 % 5)),
        };
        self.say(format!("{device} sets {cell:?} of {} in {at}", uid.tag()));
        self.set(device, at, uid, cell);
    }

    fn comment(&self, device: usize, at: usize) {
        let Some(uid) = locked(&self.dice).of(&self.here(device, at)).copied() else { return };
        let wall = self.wall(device);
        let old = {
            let book = locked(&self.devices[device].books[at]);
            let comments = book.task(uid).map(|task| task.facts().comments).unwrap_or_default();
            locked(&self.dice).of(&comments).cloned()
        };
        match (self.below(4), old) {
            (0, Some(old)) => {
                self.say(format!("{device} deletes a comment of {}", uid.tag()));
                self.set(device, at, uid, TaskCell::Comment { id: old.id, by: old.by, made: old.made, words: Words::Deleted });
            }
            (1, Some(old)) => {
                let words = Words::Said(format!("{} and more", old.text.chars().take(40).collect::<String>()));
                self.set(device, at, uid, TaskCell::Comment { id: old.id, by: old.by, made: old.made, words });
            }
            _ => {
                self.say(format!("{device} comments {}", uid.tag()));
                let mut book = locked(&self.devices[device].books[at]);
                assert_eq!(book.say(uid, format!("comment at {wall}"), wall, &mut *locked(&self.dice)), Edit::Done);
                let comments = book.task(uid).unwrap().facts().comments;
                let mine = comments.iter().filter(|comment| comment.by == *book.me()).max_by_key(|comment| comment.made).unwrap();
                self.made(device, at, &book, uid, &TaskField::Comment(mine.id));
            }
        }
    }

    fn drag(&self, device: usize, at: usize) {
        let mut order: Vec<(Uid, Place)> = {
            let book = locked(&self.devices[device].books[at]);
            let places = book.tasks().filter_map(|task| task.facts().place.map(|place| (task.uid, place)));
            places.collect()
        };
        order.sort_by(|(a, x), (b, y)| (x, a).cmp(&(y, b)));
        let moving: Vec<Uid> = (0..1 + self.below(3)).filter_map(|_| locked(&self.dice).of(&order).map(|(uid, _)| *uid)).collect();
        let moving: Vec<Uid> = BTreeSet::from_iter(moving).into_iter().collect();
        let before = locked(&self.dice).of(&order).map(|(uid, _)| *uid).filter(|uid| !moving.contains(uid));
        let places = rank::put(&order, &moving, before, &mut *locked(&self.dice));
        self.say(format!("{device} drags {} tasks in {at}", moving.len()));
        for (uid, place) in &places {
            self.set(device, at, *uid, TaskCell::Place(place.clone()));
        }
        // They stand where they were put.
        let mut after: BTreeMap<Uid, Place> = order.into_iter().collect();
        after.extend(places);
        let mut after: Vec<(Place, Uid)> = after.into_iter().map(|(uid, place)| (place, uid)).collect();
        after.sort();
        let stands = |uid: Uid| after.iter().position(|(_, other)| *other == uid);
        let run: Vec<Option<usize>> = moving.iter().copied().chain(before).map(stands).collect();
        let is_run = run.windows(2).all(|two| two[0].map(|n| n + 1) == two[1]);
        if !is_run || (before.is_none() && run.last().copied().flatten() != after.len().checked_sub(1)) {
            self.complain(format!("on {device} the tasks were put to {run:?} of {}", after.len()));
        }
    }

    fn delete(&self, device: usize, at: usize) {
        let Some(uid) = locked(&self.dice).of(&self.here(device, at)).copied() else { return };
        self.say(format!("{device} deletes {} in {at}", uid.tag()));
        self.set(device, at, uid, TaskCell::Fate(Fate::Deleted));
    }

    fn relocate(&self, device: usize, at: usize) {
        let Some(uid) = locked(&self.dice).of(&self.here(device, at)).copied() else { return };
        let wall = self.wall(device);
        let here = &self.devices[device];
        let (mut from, mut to) = (locked(&here.books[at]), locked(&here.books[1 - at]));
        let moved = relocate((&mut from, &mut to), uid, Vec::new(), wall, &here.disk, &mut *locked(&self.dice));
        self.say(format!("{device} moves {} from {at}: {moved:?}", uid.tag()));
        match moved {
            Moved::To(far) if far.project != PROJECTS[1 - at] => self.complain(format!("{far:?}")),
            Moved::To(_) | Moved::Unsaved(_) | Moved::NotThere | Moved::NoNumber(Given::NoneLeft | Given::NotSaved(_)) => {}
            Moved::NoNumber(Given::Number(number)) => self.complain(format!("{number} is a number")),
        }
    }

    // ---- the exchange

    /// What happens to a call to the drive, and what others do in the meantime.
    fn way(&self, device: usize) -> Way {
        if locked(&self.devices[device].disk.0).is_dying {
            return Way::CutBefore;
        }
        if *locked(&self.is_calm) {
            return Way::Fine;
        }
        if self.percent(10) {
            locked(&self.bucket).arrive();
        }
        // Whoever has the window open goes on working.
        if self.percent(6) {
            let at = self.below(2);
            self.change(device, at);
            self.save(device);
        }
        if self.percent(12) && self.depth.load(Ordering::Relaxed) < 3 {
            let other = self.below(self.devices.len());
            self.exchange(other);
        }
        match self.below(100) {
            0..=2 => Way::CutBefore,
            3..=4 => Way::CutAfter,
            5 => Way::Late,
            6 => {
                self.say(format!("{device} goes down"));
                locked(&self.devices[device].disk.0).is_dying = true;
                if self.percent(50) { Way::CutAfter } else { Way::CutBefore }
            }
            _ => Way::Fine,
        }
    }

    /// Answers how much was moved.
    fn exchange(&self, device: usize) -> usize {
        let here = &self.devices[device];
        if !*locked(&here.is_used) || std::mem::replace(&mut *locked(&here.is_busy), true) {
            return 0;
        }
        self.depth.fetch_add(1, Ordering::Relaxed);
        let mut moved = 0;
        for at in 0..2 {
            moved += self.exchange_one(device, at);
        }
        self.depth.fetch_sub(1, Ordering::Relaxed);
        if locked(&here.disk.0).is_dying {
            self.crash(device);
        } else {
            let wall = self.wall(device);
            {
                let (mut a, mut b) = (locked(&here.books[0]), locked(&here.books[1]));
                let carried = carry(&mut a, &mut b, wall);
                if carried > 0 {
                    self.say(format!("{device} carries {carried}"));
                }
                moved += carried;
            }
            self.save(device);
        }
        *locked(&here.is_busy) = false;
        moved
    }

    fn exchange_one(&self, device: usize, at: usize) -> usize {
        let here = &self.devices[device];
        let way = || self.way(device);
        let link = Link { bucket: &self.bucket, way: &way };
        let mut dice = Roll(locked(&self.dice).roll());
        let done = exchange(&here.books[at], &link, &here.disk, 1, &mut dice);
        self.say(format!("{device} exchanges {at}: {} in, {} out, {:?}", done.read, done.wrote, done.ended));
        let is_calm = *locked(&self.is_calm);
        if is_calm && (done.ended != Ended::Settled || done.unsaved.is_some()) {
            self.complain(format!("the exchange of {device} ended with {:?}, {:?}", done.ended, done.unsaved));
        }
        done.read + done.wrote
    }

    // ---- what happens to a device

    fn crash(&self, device: usize) {
        self.say(format!("{device} crashes"));
        let here = &self.devices[device];
        here.disk.power_cut(&mut locked(&self.dice));
        self.start(device);
        if *locked(&self.was_set_back) {
            // The drive may not have what the power cut took.
            self.forget_what_is_lost();
        }
    }

    /// The program starts from what is on the disk.
    fn start(&self, device: usize) {
        let here = &self.devices[device];
        *locked(&here.is_used) = true;
        locked(&here.unsaved).clear();
        locked(&here.disk.0).is_full = false;
        for at in 0..2 {
            *locked(&here.books[at]) = open(at, here.who, &here.disk, &mut locked(&self.dice));
        }
        self.look(device);
    }

    /// After a loss that nobody can prevent: only what is still on a disk or on the drive has to be there at the end.
    fn forget_what_is_lost(&self) {
        let shown = locked(&self.shown).clone();
        let mut known: BTreeSet<(usize, u64, Uid)> = BTreeSet::new();
        let mut there: BTreeSet<(usize, Uid, String)> = BTreeSet::new();
        let mut add = |at: usize, task: &Task| {
            there.extend(task.sheet.changes().iter().map(|change| (at, task.uid, format!("{change:?}"))));
        };
        for device in &self.devices {
            let copy = Disk(Mutex::new(Files { is_dying: false, is_full: false, ..locked(&device.disk.0).clone() }));
            for at in 0..2 {
                let book = open(at, device.who, &copy, &mut Roll(1));
                book.tasks().for_each(|task| add(at, task));
                // Without the tag: with it the task is found under any number.
                let leads = |number: u64, uid: Uid| match book.find(number, None) {
                    Found::Task(found) => found == uid,
                    Found::Several(tasks) | Found::NotThatOne(tasks) => tasks.contains(&uid),
                    Found::NotKnown => false,
                };
                known.extend(shown.iter().filter(|(p, number, uid)| *p == at && leads(*number, *uid)));
            }
        }
        for (at, there, slot) in slots(&locked(&self.bucket)) {
            slot.task.iter().for_each(|task| add(at, task));
            known.extend(shown.iter().filter(|(p, number, _)| (*p, *number) == (at, there)));
        }
        locked(&self.lost).extend(shown.difference(&known));
        locked(&self.must).retain(|(at, uid, change)| there.contains(&(*at, *uid, format!("{change:?}"))));
    }

    /// A computer comes along: it starts empty, or with the folder of another one.
    fn arrive(&self, device: usize) {
        let from = self.below(self.devices.len());
        if self.harm >= Harm::Copies && self.percent(60) && *locked(&self.devices[from].is_used) {
            self.say(format!("{device} is a copy of {from}"));
            *locked(&self.was_copied) = true;
            let files = Disk::copied(&locked(&self.devices[from].disk.0), self.plant != Plant::CopyUnseen, (device as u64 + 1) << 32);
            *locked(&self.devices[device].disk.0) = files;
        } else {
            self.say(format!("{device} is new"));
        }
        self.start(device);
    }

    fn harm(&self, device: usize) {
        let here = &self.devices[device];
        match (self.below(6), self.harm) {
            (0, _) => self.crash(device),
            (1, _) => {
                self.say(format!("the disk of {device} is full"));
                locked(&here.disk.0).is_full = true;
            }
            (2, _) => *locked(&here.clock) = self.below(400_000_000) as i64 - 200_000_000,
            (3 | 4, Harm::Usual) => {}
            (3, _) => {
                self.say(format!("{device} makes a backup"));
                *locked(&here.backup) = Some(locked(&here.disk.0).clone());
            }
            (4, _) => {
                let Some(backup) = locked(&here.backup).clone() else { return };
                let is_machine = self.harm >= Harm::Machines && self.percent(50);
                self.say(format!("{device} is set back{}", if is_machine { ", the whole machine" } else { "" }));
                if is_machine {
                    *locked(&self.was_set_back) = true;
                }
                *locked(&self.was_copied) = true;
                let inode = locked(&here.disk.0).next_inode;
                let is_noticed = !is_machine && self.plant != Plant::BackupUnseen;
                *locked(&here.disk.0) = Disk::copied(&backup, is_noticed, inode);
                self.start(device);
                self.forget_what_is_lost();
            }
            (_, Harm::Buckets) if self.percent(50) => {
                let old = locked(&self.old_bucket).take();
                if let Some(old) = old {
                    let mut bucket = locked(&self.bucket);
                    let (files, logs) = [(true, true), (true, false), (false, true)][self.below(3)];
                    self.say(format!("the bucket is set back: files {files}, log {logs}"));
                    *locked(&self.was_set_back) = true;
                    if files {
                        bucket.files = old.files;
                    }
                    if logs {
                        bucket.logs = old.logs;
                    }
                    drop(bucket);
                    self.forget_what_is_lost();
                }
            }
            (_, Harm::Buckets) => *locked(&self.old_bucket) = Some(locked(&self.bucket).clone()),
            _ => {}
        }
    }

    fn step(&self) {
        self.steps.fetch_add(1, Ordering::Relaxed);
        let device = self.below(self.devices.len());
        if !*locked(&self.devices[device].is_used) {
            if self.percent(10) {
                self.arrive(device);
            }
            return;
        }
        let at = self.below(2);
        match self.below(100) {
            0..=19 => self.make(device, at),
            20..=39 => self.change(device, at),
            40..=49 => self.comment(device, at),
            50..=57 => self.drag(device, at),
            58..=60 => self.delete(device, at),
            61..=65 => self.relocate(device, at),
            66..=91 => drop(self.exchange(device)),
            _ => self.harm(device),
        }
        self.save(device);
    }

    /// Nothing goes wrong any more, and everybody exchanges until nothing moves.
    fn come_to_rest(&self) {
        *locked(&self.is_calm) = true;
        self.say("--- calm".to_owned());
        while !locked(&self.bucket).late.is_empty() {
            locked(&self.bucket).arrive();
        }
        for device in &self.devices {
            locked(&device.disk.0).is_full = false;
        }
        for device in 0..self.devices.len() {
            self.save(device);
        }
        for _ in 0..40 {
            if (0..self.devices.len()).map(|device| self.exchange(device)).sum::<usize>() == 0 {
                return;
            }
        }
        self.complain("it does not come to rest".to_owned());
    }

    /// What has to be true at the end of every run.
    fn check(&self) {
        let bucket = locked(&self.bucket).clone();
        let mut numbers: [BTreeMap<u64, file::Slot>; 2] = Default::default();
        for (at, number, slot) in slots(&bucket) {
            numbers[at].insert(number, slot);
        }
        // Everybody has what the drive has, also after a new start.
        for (n, device) in self.devices.iter().enumerate() {
            for (at, there) in numbers.iter().enumerate() {
                if !*locked(&device.is_used) {
                    continue;
                }
                let book = locked(&device.books[at]);
                let again = open(at, device.who, &device.disk, &mut Roll(1));
                for (book, what) in [(&*book, "memory"), (&again, "folder")] {
                    if book.slots() != *there {
                        self.complain(format!("the {what} of {n} has something else than the drive in {at}"));
                    }
                    if book.waiting() != 0 {
                        self.complain(format!("the {what} of {n} has {} files that wait", book.waiting()));
                    }
                }
            }
        }
        let is_set_back = *locked(&self.was_set_back);
        for (at, there) in numbers.iter().enumerate() {
            let book = locked(&self.devices[0].books[at]);
            // Every task has one number.
            let mut homes: BTreeMap<Uid, u64> = BTreeMap::new();
            for (number, slot) in there {
                let other = slot.task.as_ref().and_then(|task| Some((task.uid, homes.insert(task.uid, *number)?)));
                if let Some((uid, other)) = other {
                    self.complain(format!("{} has the numbers {other} and {number}", uid.tag()));
                }
            }
            // Every number that somebody has seen leads to the task that he saw there, or to a page that names it.
            let shown: Vec<(u64, Uid)> = locked(&self.shown).iter().filter(|(p, ..)| *p == at).map(|(_, n, uid)| (*n, *uid)).collect();
            let mut tasks_of: BTreeMap<u64, BTreeSet<Uid>> = BTreeMap::new();
            let mut numbers_of: BTreeMap<Uid, BTreeSet<u64>> = BTreeMap::new();
            for (number, uid) in shown {
                tasks_of.entry(number).or_default().insert(uid);
                numbers_of.entry(uid).or_default().insert(number);
                let is_there = homes.contains_key(&uid);
                let is_lost = locked(&self.lost).contains(&(at, number, uid));
                let typed = book.find(number, None);
                let is_right = match &typed {
                    Found::Task(found) => *found == uid,
                    Found::Several(tasks) => is_set_back && tasks.contains(&uid),
                    Found::NotKnown => !is_there || is_lost,
                    Found::NotThatOne(_) => false,
                };
                // Of a task that is lost on every disk nobody can know that it had this number. The same after the whole bucket or a machine was
                // set back: the number is given again, and nobody knows that it was given before.
                if !is_right && !(is_set_back && (!is_there || is_lost)) {
                    self.complain(format!("in {at} somebody saw {} under {number}, and it leads to {typed:?}", uid.tag()));
                }
                let followed = book.find(number, Some(uid.tag()));
                let is_right = match &followed {
                    Found::Task(found) => *found == uid,
                    Found::NotKnown => !is_there || is_lost,
                    Found::NotThatOne(_) => (!is_there || is_lost) && is_set_back,
                    Found::Several(_) => false,
                };
                if !is_right {
                    self.complain(format!("in {at} the link of {} with {number} leads to {followed:?}", uid.tag()));
                }
            }
            if !is_set_back {
                for (number, tasks) in tasks_of.iter().filter(|(_, tasks)| tasks.len() > 1) {
                    self.complain(format!("in {at} {} tasks had the number {number}", tasks.len()));
                }
                let is_copied = *locked(&self.was_copied);
                for (uid, numbers) in numbers_of.iter().filter(|(_, numbers)| numbers.len() > 1 && !is_copied) {
                    if book.task(*uid).is_some_and(|task| task.facts().from.is_some()) {
                        continue;
                    }
                    self.complain(format!("in {at} the task {} had the numbers {numbers:?}", uid.tag()));
                }
            }
        }
        self.check_changes(&numbers);
        self.check_moves(&numbers);
    }

    /// Every change is there, or enough later ones of the same field are.
    fn check_changes(&self, numbers: &[BTreeMap<u64, file::Slot>; 2]) {
        let tasks = numbers.each_ref().map(|slots| slots.values().filter_map(|slot| slot.task.as_ref()).map(|task| (task.uid, task)));
        let tasks: [BTreeMap<Uid, &Task>; 2] = tasks.map(Iterator::collect);
        for (at, uid, change) in locked(&self.must).iter() {
            let Some(task) = tasks[*at].get(uid) else {
                self.complain(format!("the task {} of {at} is gone, with {change:?}", uid.tag()));
                continue;
            };
            let field = change.set.field();
            let later: Vec<_> = task.sheet.changes().iter().filter(|other| other.set.field() == field && other.at > change.at).collect();
            let is_followed = later.len() >= TaskCell::keep(&field) || later.iter().any(|other| other.set.is_last_word());
            if !task.sheet.changes().contains(change) && !is_followed {
                self.complain(format!("in {at} the task {} has lost {change:?}", uid.tag()));
            }
        }
    }

    /// A task that was moved is in one project, and the other one says where.
    fn check_moves(&self, numbers: &[BTreeMap<u64, file::Slot>; 2]) {
        for task in numbers[0].values().filter_map(|slot| slot.task.as_ref()) {
            let find = |slots: &BTreeMap<u64, file::Slot>| {
                let mut all = slots.iter().filter_map(|(number, slot)| slot.task.as_ref().map(|task| (*number, task.clone())));
                all.find(|(_, other)| other.uid == task.uid)
            };
            let (Some((_, a)), Some((_, b))) = (find(&numbers[0]), find(&numbers[1])) else { continue };
            let leads = |fate: &Fate, project: usize| matches!(fate, Fate::Moved(far) if far.project == PROJECTS[project]);
            let (a, b) = (a.facts(), b.facts());
            let is_moved = |fate: &Fate| matches!(fate, Fate::Moved(_));
            let is_right = match (is_moved(&a.fate), is_moved(&b.fate)) {
                (true, false) => leads(&a.fate, 1),
                (false, true) => leads(&b.fate, 0),
                (true, true) | (false, false) => false,
            };
            if !is_right {
                self.complain(format!("the task {} is {:?} and {:?}", task.uid.tag(), a.fate, b.fate));
            }
            if (&a.title, &a.text, &a.labels, &a.comments) != (&b.title, &b.text, &b.labels, &b.comments) {
                self.complain(format!("the two copies of {} differ", task.uid.tag()));
            }
        }
    }
}

/// The numbers of the two projects on the drive.
fn slots(bucket: &Bucket) -> Vec<(usize, u64, file::Slot)> {
    let mut slots = Vec::new();
    for (at, project) in PROJECTS.into_iter().enumerate() {
        for (name, (bytes, _)) in &bucket.files {
            let Some(number) = file::number_of(project, name) else { continue };
            match file::read_slot(project, number, bytes) {
                Read::Is(slot) => slots.push((at, number, slot)),
                other => panic!("{name}: {other:?}"),
            }
        }
    }
    slots
}

/// What was wrong in a run, how many steps it had, and the story of it.
type Bad = (u64, Vec<String>, String);

fn run(seed: u64, plant: Plant, harm: Harm) -> Result<(), Bad> {
    let world = World::new(seed, plant, harm);
    let steps = 30 + world.below(150);
    for _ in 0..steps {
        world.step();
    }
    world.come_to_rest();
    world.check();
    let wrong = locked(&world.wrong).clone();
    let log = locked(&world.log).clone();
    if wrong.is_empty() { Ok(()) } else { Err((steps as u64, wrong, log)) }
}

fn number(name: &str, usual: u64) -> u64 {
    std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(usual)
}

/// Every run that ends wrong is named with its seed, and the shortest one is told with every step of it.
fn all_end_well(harm: Harm) {
    let first = number("AZ_TASKS_FIRST", 1);
    let count = number("AZ_TASKS_RUNS", 40);
    println!("{harm:?}: the seeds {first} to {}", first + count - 1);
    let mut bad: Vec<(u64, u64, Vec<String>, String)> = (first..first + count)
        .filter_map(|seed| run(seed, Plant::None, harm).err().map(|(steps, wrong, log)| (steps, seed, wrong, log)))
        .collect();
    bad.sort();
    let named: Vec<String> = bad.iter().take(20).map(|(steps, seed, wrong, _)| format!("seed {seed}, {steps} steps: {}", wrong[0])).collect();
    let (wrong, log) = bad.first().map(|(_, _, wrong, log)| (wrong.join("\n"), log.as_str())).unwrap_or_default();
    assert!(bad.is_empty(), "{} of {count} end wrong\n{}\n\n{log}\n{wrong}", bad.len(), named.join("\n"));
}

#[test]
fn devices_that_are_cut_off_and_crash() {
    all_end_well(Harm::Usual);
}

#[test]
fn folders_that_are_copied_and_come_back_from_backups() {
    all_end_well(Harm::Copies);
}

#[test]
fn machines_that_are_set_back() {
    all_end_well(Harm::Machines);
}

#[test]
fn a_bucket_that_is_set_back() {
    all_end_well(Harm::Buckets);
}

/// The fault is found, and it is this one.
fn is_found(plant: Plant, harm: Harm, says: &str) {
    let found = (1..=200).find_map(|seed| run(seed, plant, harm).err().filter(|(_, wrong, _)| wrong.iter().any(|w| w.contains(says))));
    let (steps, wrong, _) = found.unwrap_or_else(|| panic!("{plant:?} was built in, and no run of 200 has seen it"));
    println!("{plant:?} was found in a run of {steps} steps: {}", wrong[0]);
}

#[test]
fn a_counter_that_goes_back_with_a_backup_is_found() {
    is_found(Plant::BackupUnseen, Harm::Copies, "tasks had the number");
}

#[test]
fn numbers_that_go_on_in_a_copy_are_found() {
    is_found(Plant::CopyUnseen, Harm::Copies, "tasks had the number");
}

#[test]
fn a_drive_that_overwrites_is_found() {
    is_found(Plant::DriveOverwrites, Harm::Usual, "");
}
