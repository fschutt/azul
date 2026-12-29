//! Whether a newer entry goes on from the one that this device took last.
//!
//! Every entry names the one before it by its hash, so the history of an entry can be read backwards and nobody can put anything into it. A
//! device walks back from the new entry until it meets its own. Each entry on the way is checked like the first one. A checkpoint lists
//! up to [`crate::body::MOST_LISTED`] entries, so a device that was away for a month reads the checkpoints and only the entries after the
//! last.
//!
//! [`Walk`] asks for one entry after the other and does no work of its own in between, so a program can fetch them in its own way.
//! [`goes_on`] does the same for a program that has them at hand.

use std::collections::BTreeMap;

use azlin_known::Read;
use azlin_seams::{Epoch, Hash48, RestoreEpoch};

use crate::body::{Author, Kind, Position};
use crate::check::{check_named, still_counts, Checked, Claim, NotTaken, Refusal, Unknown};
use crate::codec;
use crate::names::{EntryNumber, EntryRef, LogPoint};
use crate::space::Space;

/// The most entries that one walk opens. With checkpoints that is a history of many millions of entries.
pub const MOST_OPENED: usize = 16_384;

/// What a device writes down about the last entry that it took. It lies on the device, so nobody else can change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub(crate) entry: EntryRef,
    pub(crate) author: Author,
    pub(crate) position: Position,
    pub(crate) key_epoch: Epoch,
    pub(crate) restore_epoch: RestoreEpoch,
}

impl Checked {
    /// What the device writes down when it has taken this entry.
    #[must_use]
    pub const fn remember(&self) -> Remembered {
        let body = self.body();
        Remembered {
            entry: *self.entry(),
            author: body.author,
            position: body.position,
            key_epoch: body.key_epoch,
            restore_epoch: body.restore_epoch,
        }
    }
}

impl Remembered {
    /// Which entry it was and where it lies.
    #[must_use]
    pub const fn entry(&self) -> &EntryRef {
        &self.entry
    }

    /// The note as bytes, for a file of the device.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::write_remembered(self)
    }

    /// Reads [`Remembered::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`Unknown::Note`]. A device whose note is damaged knows that it took something and not what. It is not a device that is here for the
    /// first time.
    pub fn from_bytes(bytes: &[u8]) -> Result<Remembered, Unknown> {
        codec::read_remembered(bytes)
    }
}

/// Whether an entry goes on from another one.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoesOn {
    /// The last entry of this device is in its history, or is the entry itself.
    Yes,
    /// It is not. On a storage that takes one entry after the other this is another history than the one that this device knows. In a
    /// shared folder it can be two entries that were made at the same time.
    No,
    /// An entry on the way is wrong, so this history is not taken.
    Refused(Refusal),
    /// The last entry that this device took does not count any more. Its author had lost the right to write, and a server gave it out all
    /// the same before the new key of the space was there. What the device has stays where it is, and it begins again from the entry of the
    /// storage.
    OursFell(Refusal),
    /// An entry on the way could not be judged. The history may go on or not.
    NotKnown(Unknown),
}

/// What a walk needs next.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// This entry, fetched and opened: [`Walk::give`].
    Open(EntryRef),
    /// Nothing. This is the answer.
    Done(GoesOn),
}

/// Fetches entries of a log and opens their seal.
pub trait Entries {
    /// The opened bytes of an entry. Nothing about them is believed.
    fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>>;
}

/// Whether `to` goes on from the last entry that this device took.
pub fn goes_on(space: Space<'_>, from: &Remembered, to: &Checked, entries: &dyn Entries) -> GoesOn {
    let mut walk = Walk::new(space, from, to);
    loop {
        match walk.step() {
            Step::Done(answer) => return answer,
            Step::Open(entry) => {
                let opened = entries.opened(&entry);
                walk.give(opened.as_ref().map(Vec::as_slice));
            }
        }
    }
}

/// What a later entry says about one before it.
#[derive(Clone, Copy)]
struct Link {
    number: EntryNumber,
    position: Position,
    key_epoch: Epoch,
    restore_epoch: RestoreEpoch,
    named: Named,
}

/// How a later entry names an earlier one.
#[derive(Clone, Copy)]
enum Named {
    /// As the entry before it.
    Before { with_a_gap: bool },
    /// In the list of a checkpoint. What lies in between was checked by the one who made the checkpoint.
    InAList,
}

/// What an earlier entry says about itself.
#[derive(Clone, Copy)]
struct Facts {
    number: EntryNumber,
    position: Position,
    key_epoch: Epoch,
    restore_epoch: RestoreEpoch,
}

impl Link {
    /// What may never go down along a log has not gone down, and the numbers leave a gap exactly where the storage was restored.
    fn fits(&self, earlier: &Facts) -> Result<(), Refusal> {
        if !self.position.reaches(&earlier.position) {
            return Err(Refusal::PositionFell {
                number: self.number,
                named: self.position,
                before: earlier.position,
            });
        }
        if self.key_epoch < earlier.key_epoch {
            return Err(Refusal::KeyEpochFell {
                number: self.number,
                used: self.key_epoch,
                before: earlier.key_epoch,
            });
        }
        if self.restore_epoch < earlier.restore_epoch {
            return Err(Refusal::RestoreEpochFell {
                number: self.number,
                before: earlier.restore_epoch,
            });
        }
        let restored = self.restore_epoch > earlier.restore_epoch;
        match self.named {
            Named::Before { with_a_gap } if with_a_gap != restored => Err(Refusal::Numbers {
                before: earlier.number.get(),
                number: self.number,
            }),
            Named::Before { .. } | Named::InAList => Ok(()),
        }
    }
}

/// An entry that the walk has to open, and what the later ones say about it.
struct Wanted {
    entry: EntryRef,
    links: Vec<Link>,
}

/// The way back from an entry to the last one that this device took.
pub struct Walk<'a> {
    space: Space<'a>,
    from: Remembered,
    /// Every entry that was read, the newest first.
    way: Vec<Checked>,
    /// What is still to be read. The one with the highest number comes first, so an entry that two later ones name is read once.
    open: BTreeMap<LogPoint, Wanted>,
    /// The one that was asked for last.
    asked: Option<Wanted>,
    met: bool,
    answer: Option<GoesOn>,
}

impl<'a> Walk<'a> {
    /// The way from `to` back to `from`.
    #[must_use]
    pub fn new(space: Space<'a>, from: &Remembered, to: &Checked) -> Walk<'a> {
        let mut walk = Walk {
            space,
            from: *from,
            way: Vec::new(),
            open: BTreeMap::new(),
            asked: None,
            met: false,
            answer: None,
        };
        let ours = Claim {
            point: from.entry.point,
            author: &from.author,
            position: from.position,
        };
        match still_counts(&space, &ours) {
            Ok(()) => {
                if let Err(why) = walk.enter(to.clone()) {
                    walk.answer = Some(GoesOn::Refused(why));
                }
            }
            Err(NotTaken::Refused(why)) => walk.answer = Some(GoesOn::OursFell(why)),
            Err(NotTaken::NotKnown(why)) => walk.answer = Some(GoesOn::NotKnown(why)),
        }
        walk
    }

    /// What it needs next. Until [`Walk::give`] is called the answer stays the same.
    pub fn step(&mut self) -> Step {
        if let Some(answer) = self.answer {
            return Step::Done(answer);
        }
        if let Some(asked) = &self.asked {
            return Step::Open(asked.entry);
        }
        while let Some((_, wanted)) = self.open.pop_last() {
            if wanted.entry.point == self.from.entry.point {
                if let Err(why) = self.meet(&wanted.links) {
                    return self.end(GoesOn::Refused(why));
                }
                continue;
            }
            // The numbers fall on the way back, so ours cannot lie behind this one.
            if wanted.entry.number() <= self.from.entry.number() {
                continue;
            }
            if self.way.len() > MOST_OPENED {
                return self.end(GoesOn::NotKnown(Unknown::TooFar));
            }
            let entry = wanted.entry;
            self.asked = Some(wanted);
            return Step::Open(entry);
        }
        self.end(if self.met { GoesOn::Yes } else { GoesOn::No })
    }

    /// The entry that [`Walk::step`] asked for, fetched and opened. Without a question before it nothing happens.
    pub fn give(&mut self, opened: Read<&[u8]>) {
        let Some(wanted) = self.asked.take() else {
            return;
        };
        self.answer = match self.take(&wanted, opened) {
            Ok(()) => None,
            Err(NotTaken::Refused(why)) => Some(GoesOn::Refused(why)),
            Err(NotTaken::NotKnown(why)) => Some(GoesOn::NotKnown(why)),
        };
    }

    /// The entries that were read, the newest first. The first one is the entry from which the walk began.
    #[must_use]
    pub fn way(&self) -> &[Checked] {
        &self.way
    }

    /// Whether an entry was met on the way, read or in the list of a checkpoint. A device asks this for an entry of its own whose answer
    /// got lost: when it is here, it has arrived.
    #[must_use]
    pub fn has(&self, point: &LogPoint) -> bool {
        self.way
            .iter()
            .any(|entry| entry.entry().point == *point || entry.lists(point))
    }

    fn end(&mut self, answer: GoesOn) -> Step {
        self.answer = Some(answer);
        Step::Done(answer)
    }

    fn take(&mut self, wanted: &Wanted, opened: Read<&[u8]>) -> Result<(), NotTaken> {
        let entry = check_named(opened, &self.space, &wanted.entry)?;
        let body = entry.body();
        let facts = Facts {
            number: body.number,
            position: body.position,
            key_epoch: body.key_epoch,
            restore_epoch: body.restore_epoch,
        };
        for link in &wanted.links {
            link.fits(&facts)?;
        }
        self.enter(entry)?;
        Ok(())
    }

    /// Notes what a checked entry names.
    fn enter(&mut self, entry: Checked) -> Result<(), Refusal> {
        let body = entry.body();
        let link = |named| Link {
            number: body.number,
            position: body.position,
            key_epoch: body.key_epoch,
            restore_epoch: body.restore_epoch,
            named,
        };
        if entry.entry().point == self.from.entry.point {
            self.met = true;
        } else if entry.lists(&self.from.entry.point) {
            self.meet(&[link(Named::InAList)])?;
        } else if let Kind::Checkpoint { start, .. } = &body.kind {
            self.want(*start, link(Named::InAList));
        } else {
            let with_a_gap = body.leaves_a_gap();
            for before in body.before.entries() {
                self.want(*before, link(Named::Before { with_a_gap }));
            }
        }
        self.way.push(entry);
        Ok(())
    }

    fn want(&mut self, entry: EntryRef, link: Link) {
        self.open
            .entry(entry.point)
            .or_insert_with(|| Wanted {
                entry,
                links: Vec::new(),
            })
            .links
            .push(link);
    }

    /// The last entry of this device was met.
    fn meet(&mut self, links: &[Link]) -> Result<(), Refusal> {
        let ours = Facts {
            number: self.from.entry.number(),
            position: self.from.position,
            key_epoch: self.from.key_epoch,
            restore_epoch: self.from.restore_epoch,
        };
        self.met = true;
        links.iter().try_for_each(|link| link.fits(&ours))
    }
}

/// The hashes that the next checkpoint lists: every entry on the way that is newer than `start`, oldest first.
///
/// The way comes from a [`Walk`] from the last checkpoint to the newest entry.
#[must_use]
pub fn to_list(way: &[Checked], start: &LogPoint) -> Vec<Hash48> {
    let newer = way.iter().filter(|entry| entry.entry().point != *start);
    let mut listed: Vec<(EntryNumber, Hash48)> = newer
        .map(|entry| (entry.entry().number(), entry.entry().hash()))
        .collect();
    listed.sort_unstable();
    listed.into_iter().map(|(_, hash)| hash).collect()
}
