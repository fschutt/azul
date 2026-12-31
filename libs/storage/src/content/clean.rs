//! Takes the packs away that no file needs any more, and puts half-empty ones together.
//!
//! What is done in which order is decided by [`Cleaning`]. This reads, stores, writes entries and deletes as it says. It is called by the maintenance round
//! of a drive ([`crate::meta::leaving`]), which knows the versions that are kept, and by the round of a space.
//!
//! An entry of a cleaning goes only on top of the state that was looked at. When another device has written something meanwhile, perhaps a file that needs
//! one of the packs, the cleaning ends, and the next one begins with the new state.
//!
//! Example: 90 days after a film of 4 GB was deleted its last version is no longer kept. The next round writes an entry that takes its packs out. On an
//! Azlin storage they are deleted right after that, in a bucket of one's own after 14 more days.

use std::{collections::BTreeSet, sync::Arc};

use azlin_content::{
    dedup::Trusted,
    index::{EntryAt, NotRead, Objects, PackChange, PackInfo},
    pack::SealedPack,
    prune::{Answer, Cleaning, Deleted, Judge, LiveChunks, NoCleaning, Place, Published, Report, Rules, Stamps, Step, StoreAnswer},
    PackId, PackName,
};
use azlin_keys::{SpaceId, UnixTime};

use super::{
    inner, is_full,
    places::{self, Landed, Note, OnTop, State},
    up::notes_of,
    Dice, Judges, Opened, PackShelf, KEYS,
};
use crate::DriveError;

/// What a cleaning is told.
pub(crate) struct Round<'a> {
    pub(crate) shelf: &'a dyn PackShelf,
    /// What the kept versions need, as of the entry whose index is cleaned.
    pub(crate) live: LiveChunks,
    /// The time now, by the clock of the storage.
    pub(crate) now: UnixTime,
    /// When packs were taken out. It is asked only where nobody judges an order to delete ([`Judges::Nobody`]).
    pub(crate) stamps: &'a dyn Stamps,
    /// Packs that a link or a conversation needs. An Azlin storage knows this itself.
    pub(crate) held: BTreeSet<PackId>,
    /// Places of chunks that this device has seen itself.
    pub(crate) trusted: &'a Trusted,
    /// The chunk lists that lie in the drive.
    pub(crate) lists: Vec<[u8; 32]>,
}

/// The drive in which a cleaning works.
pub(crate) trait Ground {
    /// Writes an entry in which no file changes.
    ///
    /// # Errors
    ///
    /// The drive's.
    fn write(&mut self, top: &mut dyn OnTop) -> Result<Landed, DriveError>;

    /// Asked before each order to delete.
    ///
    /// # Errors
    ///
    /// It is not known. Nothing is deleted then.
    fn may_delete(&mut self) -> Result<Go, DriveError>;
}

/// Whether the cleaning goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Go {
    On,
    /// For example because somebody has switched the deletion off.
    Stop,
}

/// What came of a cleaning.
#[derive(Debug)]
pub(crate) enum Cleaned {
    Done(Report),
    /// It was stopped before an order to delete. The packs wait for the next one.
    Stopped,
    /// It did not begin.
    NotBegun(NoCleaning),
}

/// Cleans the packs of a drive.
///
/// # Errors
///
/// The first error of the storage or of the drive. What was done until then is whole: no file misses a chunk.
pub(crate) fn clean(opened: Arc<Opened>, round: Round<'_>, ground: &mut dyn Ground) -> Result<Cleaned, DriveError> {
    let Round {
        shelf,
        live,
        now,
        stamps,
        held,
        trusted,
        lists,
    } = round;
    let space = opened.keys.space();
    let used: BTreeSet<[u8; 32]> = live.lists().copied().collect();
    let mut work = Work {
        shelf,
        space,
        state: opened.state.clone(),
        next: live.head().next(),
        keys_note: shelf.note(opened.note.as_deref())?,
        error: None,
    };
    let place = Place {
        judge: match shelf.judge() {
            Judges::Storage => Judge::Storage,
            Judges::Nobody => Judge::Nobody(stamps),
        },
        now,
        held,
        trusted,
        listed: shelf.listed(space)?,
        takes: shelf.takes()?,
    };
    let mut cleaning = match Cleaning::start(opened.index.clone(), live, Rules::default(), opened.keys.seal_keys()?, place) {
        Ok(cleaning) => cleaning,
        Err(why) => return Ok(Cleaned::NotBegun(why)),
    };
    loop {
        let given = match cleaning.step() {
            Step::Publish { at, objects, change, .. } => {
                let published = work.publish(ground, at, objects, change);
                cleaning.give(Answer::Publish(published), &mut Dice)
            }
            Step::Read(pack) => {
                let read = work.read(pack);
                cleaning.give(Answer::Read(read), &mut Dice)
            }
            Step::Store(pack) => match work.store(pack) {
                Stored::Safe(proof) => cleaning.give(Answer::Store(StoreAnswer::Safe(&*proof)), &mut Dice),
                Stored::NoRoom => cleaning.give(Answer::Store(StoreAnswer::NoRoom), &mut Dice),
                Stored::Not => cleaning.give(Answer::Store(StoreAnswer::NotStored), &mut Dice),
            },
            Step::Delete(names) => {
                match ground.may_delete()? {
                    Go::On => {}
                    Go::Stop => return Ok(Cleaned::Stopped),
                }
                let deleted = work.delete(names);
                cleaning.give(Answer::Delete(deleted), &mut Dice)
            }
            Step::Done(report) => {
                let report = report.clone();
                if let Some(why) = work.error.take() {
                    return Err(why);
                }
                work.remove_lists(ground, lists.into_iter().filter(|list| !used.contains(list)))?;
                return Ok(Cleaned::Done(report));
            }
        };
        given.map_err(|why| inner("the cleaning", why))?;
    }
}

struct Work<'a> {
    shelf: &'a dyn PackShelf,
    space: SpaceId,
    /// The name of the state on which the next entry goes, and the number of that entry.
    state: String,
    next: Option<EntryAt>,
    /// The note with the keys, when it has to be written again: the new packs are sealed with a key that is not in it yet.
    keys_note: Option<Vec<u8>>,
    /// The first error. The cleaning goes on as far as it can without that step, and then the error is its answer.
    error: Option<DriveError>,
}

enum Stored {
    Safe(Box<dyn azlin_content::index::Safe + Send>),
    NoRoom,
    Not,
}

impl Work<'_> {
    fn failed(&mut self, why: DriveError) {
        self.error.get_or_insert(why);
    }

    fn publish(&mut self, ground: &mut dyn Ground, at: EntryAt, objects: &Objects, change: &PackChange) -> Published {
        let mut notes = notes_of(objects);
        if let Some(keys) = &self.keys_note {
            notes.push(Note {
                path: places::in_chunks(KEYS),
                bytes: Some(keys.clone()),
            });
        }
        let mut entry = Entry {
            on: &self.state,
            at,
            notes,
            goes_with: Some((self.shelf, change)),
        };
        match ground.write(&mut entry) {
            Ok(Landed::Done { state, .. }) => {
                self.state = state;
                self.next = at.next();
                self.keys_note = None;
                Published::Yes
            }
            Ok(Landed::NotYet) => Published::No,
            Err(why) if is_full(&why) => Published::NoRoom,
            Err(why) => {
                self.failed(why);
                Published::No
            }
        }
    }

    fn read(&mut self, pack: &PackInfo) -> Result<Vec<u8>, NotRead> {
        match self.shelf.read(self.space, pack.id(), 0..u64::from(pack.len.get())) {
            Ok(bytes) => Ok(bytes),
            Err(DriveError::NotFound { .. }) => Err(NotRead::NotThere),
            Err(_) => Err(NotRead::NotKnown),
        }
    }

    fn store(&mut self, pack: &SealedPack) -> Stored {
        match self.shelf.store(self.space, pack) {
            Ok(proof) => Stored::Safe(proof),
            Err(why) if is_full(&why) => Stored::NoRoom,
            Err(why) => {
                self.failed(why);
                Stored::Not
            }
        }
    }

    fn delete(&mut self, names: &[PackName]) -> Deleted {
        match self.shelf.delete(self.space, names) {
            Some(became) => Deleted::Each(became),
            None => Deleted::NotKnown,
        }
    }

    /// Removes the chunk lists of versions that are no longer kept.
    fn remove_lists(&mut self, ground: &mut dyn Ground, lists: impl Iterator<Item = [u8; 32]>) -> Result<(), DriveError> {
        let notes: Vec<Note> = lists
            .map(|list| Note {
                path: places::of_list(&list),
                bytes: None,
            })
            .collect();
        let Some(at) = self.next.filter(|_| !notes.is_empty()) else {
            return Ok(());
        };
        let mut entry = Entry {
            on: &self.state,
            at,
            notes,
            goes_with: None,
        };
        // When another device was faster, the next cleaning removes them.
        ground.write(&mut entry).map(|_| ())
    }
}

/// An entry that goes only on top of one state.
struct Entry<'a> {
    on: &'a str,
    at: EntryAt,
    notes: Vec<Note>,
    goes_with: Option<(&'a dyn PackShelf, &'a PackChange)>,
}

impl OnTop for Entry<'_> {
    fn knows(&self) -> Option<&str> {
        Some(self.on)
    }

    fn on_top_of(&mut self, there: State, at: EntryAt) -> Result<places::Step, DriveError> {
        // The number changes with every entry, also with one that only brings a file.
        if there.state != self.on || at != self.at {
            return Ok(places::Step::Later);
        }
        if let Some((shelf, change)) = self.goes_with {
            shelf.goes_with_the_entry(change)?;
        }
        Ok(places::Step::Write(self.notes.clone()))
    }
}

#[cfg(test)]
#[path = "clean_test.rs"]
mod tests;
