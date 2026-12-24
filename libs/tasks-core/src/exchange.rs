//! The exchange with the drive: everything new comes in, everything of this device goes out.
//!
//! It runs beside the window. The book is only locked for moments, never while the drive is asked, so the person can go on working. The exchange
//! can end anywhere, and answers can be lost: the next one finds what is missing. Joining the same thing twice changes nothing.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, MutexGuard, PoisonError,
    },
};

use crate::{
    book::{Book, Left},
    file::{self, Read},
    ground::{Etag, Ground, Put, Right, Shelf, ShelfTrouble, Trouble},
    ids::Dice,
    numbers::{Desk, Given},
};

/// How often everything is gone through before the exchange ends without being through: other people write at the same time.
const ROUNDS: usize = 8;
/// How often one file is tried when somebody else was first.
const TRIES: usize = 16;

/// How an exchange ended.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// This device and the drive have the same.
    Settled,
    /// Everything was reached, but others wrote at the same time: some files go out with the next exchange.
    Unsettled,
    /// It stopped here. What came in until then is kept.
    Stopped(Trouble),
}

/// What an exchange did.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchanged {
    /// How many files came in.
    pub read: usize,
    /// How many files went out.
    pub wrote: usize,
    /// How it ended.
    pub ended: Ended,
    /// What the folder of this computer could not keep. The next [`Book::save`] tries it again.
    pub unsaved: Option<ShelfTrouble>,
}

/// The book, also after a thread that had it ended badly: every change of it is whole.
fn lock(book: &Mutex<Book>) -> MutexGuard<'_, Book> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes everything new to the folder of this computer. The book is not locked while a file is written.
///
/// # Errors
///
/// Something could not be written. It stays open, and the next call tries again.
pub fn save(book: &Mutex<Book>, shelf: &dyn Shelf) -> Result<(), ShelfTrouble> {
    // One thread at a time: else a file could go before the one that takes its place is there.
    let saver = lock(book).saver();
    let _one = saver.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let Some(errand) = lock(book).errand() else { return Ok(()) };
        match errand.run(shelf) {
            Ok(done) => lock(book).done(done),
            Err(why) => {
                lock(book).undone();
                return Err(why);
            }
        }
    }
}

/// Brings a project and the drive to the same state. `at_once`: how many files are read at the same time.
pub fn exchange(book: &Mutex<Book>, ground: &dyn Ground, shelf: &dyn Shelf, at_once: usize, dice: &mut dyn Dice) -> Exchanged {
    let mut run = Run { book, ground, shelf, at_once: at_once.max(1), read: 0, wrote: 0, unsaved: None };
    let ended = match run.all(dice) {
        Ok(ended) => ended,
        Err(why) => Ended::Stopped(why),
    };
    run.save();
    Exchanged { read: run.read, wrote: run.wrote, ended, unsaved: run.unsaved }
}

struct Run<'a> {
    book: &'a Mutex<Book>,
    ground: &'a dyn Ground,
    shelf: &'a dyn Shelf,
    at_once: usize,
    read: usize,
    wrote: usize,
    unsaved: Option<ShelfTrouble>,
}

impl Run<'_> {
    fn save(&mut self) {
        self.unsaved = save(self.book, self.shelf).err();
    }

    fn all(&mut self, dice: &mut dyn Dice) -> Result<Ended, Trouble> {
        self.project()?;
        for _ in 0..ROUNDS {
            self.pull()?;
            lock(self.book).has_all();
            self.save();
            if self.ground.right() == Right::Read {
                // Whoever only reads has nothing to send.
                return Ok(Ended::Settled);
            }
            let numbered = self.number(dice);
            // Tasks that have their numbers go out also when there are no new numbers to be had.
            let is_through = self.push()?;
            self.save();
            numbered?;
            if is_through && lock(self.book).without_number().is_empty() {
                return Ok(Ended::Settled);
            }
        }
        Ok(Ended::Unsettled)
    }

    /// The project's own file, both ways.
    fn project(&mut self) -> Result<(), Trouble> {
        let id = lock(self.book).id();
        let name = file::project_name(id);
        for _ in 0..TRIES {
            match self.ground.read(&name)? {
                None => lock(self.book).project_gone(),
                Some((bytes, etag)) => {
                    let mut book = lock(self.book);
                    if book.project_etag() != Some(&etag) {
                        self.read += 1;
                        match file::read_project(id, &bytes) {
                            Read::Is(project) => book.take_project(project, etag),
                            Read::Newer(version) => book.leave_project_alone(etag, Left::Newer(version)),
                            Read::Damaged(why) => book.leave_project_alone(etag, Left::Damaged(why)),
                        }
                    }
                }
            }
            let outgoing = lock(self.book).outgoing_project().filter(|_| self.ground.right() == Right::Write);
            let Some((bytes, when, turn)) = outgoing else { return Ok(()) };
            match self.ground.write(&name, &bytes, &when)? {
                Put::Done(etag) => {
                    self.wrote += 1;
                    lock(self.book).sent_project(turn, etag);
                    return Ok(());
                }
                Put::Theirs => {}
            }
        }
        Ok(())
    }

    /// Reads every file that is new or has changed.
    fn pull(&mut self) -> Result<(), Trouble> {
        let id = lock(self.book).id();
        let listed = self.ground.list(&file::tasks_of(id))?;
        let listed: BTreeMap<u64, Etag> =
            listed.into_iter().filter_map(|(name, etag)| file::number_of(id, &name).map(|number| (number, etag))).collect();
        let wanted: Vec<u64> = lock(self.book).wanted(&listed).into_iter().map(|(number, _)| number).collect();
        if self.at_once == 1 || wanted.len() < 2 {
            for number in wanted {
                self.fetch(number)?;
                self.read += 1;
            }
            return Ok(());
        }
        let next = AtomicUsize::new(0);
        let trouble: Mutex<Option<Trouble>> = Mutex::new(None);
        let this: &Run<'_> = self;
        std::thread::scope(|scope| {
            for _ in 0..this.at_once.min(wanted.len()) {
                scope.spawn(|| loop {
                    let Some(number) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) else { return };
                    if let Err(why) = this.fetch(*number) {
                        // Nobody begins another file after this.
                        next.store(wanted.len(), Ordering::Relaxed);
                        trouble.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(why);
                        return;
                    }
                });
            }
        });
        self.read += wanted.len();
        match trouble.into_inner().unwrap_or_else(PoisonError::into_inner) {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    /// Reads the file of a number.
    fn fetch(&self, number: u64) -> Result<(), Trouble> {
        let id = lock(self.book).id();
        let Some((bytes, etag)) = self.ground.read(&file::slot_name(id, number))? else {
            lock(self.book).gone(number);
            return Ok(());
        };
        let read = file::read_slot(id, number, &bytes);
        let mut book = lock(self.book);
        match read {
            Read::Is(slot) => book.take(number, slot, etag),
            Read::Newer(version) => book.leave_alone(number, etag, Left::Newer(version)),
            Read::Damaged(why) => book.leave_alone(number, etag, Left::Damaged(why)),
        }
        Ok(())
    }

    /// Asks for numbers, and gives them to the tasks that have none.
    fn number(&mut self, dice: &mut dyn Dice) -> Result<(), Trouble> {
        let id = lock(self.book).id();
        let desk = Desk::new(id, self.shelf);
        loop {
            let highest = lock(self.book).highest();
            desk.settle(highest, self.ground, dice)?;
            let waiting = lock(self.book).without_number();
            let before = waiting.len();
            for uid in waiting {
                // Each number is crossed out on the disk: whoever works in the window gets the book in between.
                let given = lock(self.book).give(uid, self.shelf, dice);
                match given {
                    Given::Number(_) => {}
                    Given::NoneLeft => break,
                    Given::NotSaved(why) => return Err(Trouble::Shelf(why)),
                }
            }
            let after = lock(self.book).without_number().len();
            if after == 0 {
                return Ok(());
            }
            if after == before {
                // The log gave nothing: others were first every time. The next round tries again.
                return Ok(());
            }
        }
    }

    /// Writes every file that this device has something new for. Answers whether all of them went out.
    fn push(&mut self) -> Result<bool, Trouble> {
        let id = lock(self.book).id();
        let mut done: BTreeSet<u64> = BTreeSet::new();
        let mut is_through = true;
        loop {
            let Some(first) = lock(self.book).outgoing(&done) else { return Ok(is_through) };
            let number = first.number;
            let mut outgoing = Some(first);
            for _ in 0..TRIES {
                let Some(out) = outgoing.take() else { break };
                match self.ground.write(&file::slot_name(id, number), &out.bytes, &out.when)? {
                    Put::Done(etag) => {
                        self.wrote += 1;
                        lock(self.book).sent(number, out.turn, etag);
                    }
                    Put::Theirs => {
                        self.read += 1;
                        self.fetch(number)?;
                        outgoing = lock(self.book).outgoing_of(number);
                    }
                }
            }
            is_through &= outgoing.is_none();
            done.insert(number);
        }
    }
}
