//! How far somebody had read when he signed: [`Place`] in a team log or in the member list of a
//! space, [`RecordPlace`] in the log of a conversation.
//!
//! A number alone is not enough. A hacked server can show Anna a team log in which entry 57 takes Bob
//! out, and Carl one in which entry 57 changes a name. Both would sign "I had read up to 57", and
//! neither would notice. With the hash of the entry beside the number the two texts differ.

use core::cmp::Ordering::{Equal, Greater, Less};

use azlin_cbor::Value;
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

use crate::{
    ids::RecordNumber,
    time::LeaderTime,
    written::{fields, group, hash_of_something, NotRead, OwnNumber, Written},
};

/// An entry of a team log or of a member list, and which history it belongs to. It stands in every
/// signed thing that says how far its author had read.
///
/// The order of two places is for sorted maps only. What two places say about each other is the
/// answer of [`Place::beside`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    /// The number of the entry.
    pub seq: ChainSeq,
    /// The hash of the entry.
    pub hash: Hash48,
    /// The number of the newest restore of the metadata that the author knew. After a restore the
    /// numbers of the entries that it took away are given a second time, for other entries.
    pub restores: RestoreEpoch,
}

impl Written for Place {
    fn to_value(&self) -> Value {
        group([
            OwnNumber(self.seq).to_value(),
            self.hash.to_value(),
            self.restores.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [seq, hash, restores] = fields(value)?;
        Ok(Place {
            seq: OwnNumber::from_value(seq)?.0,
            hash: hash_of_something(hash)?,
            restores: Written::from_value(restores)?,
        })
    }
}

/// What a device has read of one list. `azlin-chain` answers for a list that it has checked.
pub trait ReadList {
    /// The number of the newest restore whose signed record this device has read.
    fn restores(&self) -> RestoreEpoch;

    /// The entry with this number, in the list as it is now.
    fn entry(&self, seq: ChainSeq) -> EntryRead;

    /// How much of the list as it stood after the restore number `restores` is still there, after all
    /// later restores that this device knows. With two later ones it is the shorter of both.
    fn kept_since(&self, restores: RestoreEpoch) -> Kept;
}

/// What a device knows of one entry of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryRead {
    /// It has read the entry, and this is its hash.
    Hash(Hash48),
    /// The entry is after the last one that it has read, or before the checkpoint with which it began.
    NotReadYet,
    /// The list could not be read, for example because its file is damaged.
    NotKnown,
}

/// What the signed records of the restores say about a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Every entry up to this one is still there, this one too.
    UpTo(ChainSeq),
    /// No entry is left.
    Nothing,
    /// The records do not say it, or this device could not read them.
    NotKnown,
}

/// How a place that somebody signed fits what this device has read. Each answer asks for something
/// else, so there is no value that stands for "some fault".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fits {
    /// The author had read the same list. Go on.
    Same,
    /// The list has another entry there. The thing that names this place is bad, and its author is
    /// the one to name. It stops nobody else and accuses no server: everybody can sign an invented
    /// hash.
    OtherHash,
    /// This device is not there yet. Read on, or read the older entries, and ask again.
    NotReadYet,
    /// A restore took the entry away, and its signed record says so. No alarm.
    LostWithRestore,
    /// The list or the record of a restore could not be read. This decides nothing.
    NotKnown,
}

/// How one place lies to another one of the same list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beside {
    /// The same entry of the same history.
    Same,
    /// The same number after the same restores, and another entry. When a metadata group has signed
    /// both, the list has two histories. When only a person has signed one, that person is wrong.
    OtherHash,
    /// An earlier entry of the same history.
    Before,
    /// A later entry of the same history.
    After,
    /// A place from before a restore that the other one knows. Its number and its hash say nothing.
    EarlierRestore,
    /// A place from after a restore that the other one does not know. Its number and its hash say
    /// nothing.
    LaterRestore,
}

/// The end of a list, as a head says it that this device has checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndOfList {
    /// The last entry.
    pub last: Place,
    /// The time that is signed in the head.
    pub signed_at: LeaderTime,
}

/// Since when a device has a thing that somebody signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstHad {
    /// The signed time of the metadata group, counted on from the moment at which this device asked for it. Never the clock on the
    /// wall: somebody whose clock runs ahead would call an honest author a liar.
    At(LeaderTime),
    /// This device had no signed time then.
    NotKnown,
}

/// Whether a device goes on waiting for the entry that somebody has named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// It reads on, and asks again with the next head.
    GoesOn,
    /// There was no such entry when the author signed. This is the same as [`Fits::OtherHash`]: the thing is bad, its author is the
    /// one to name, and it stops nobody else.
    OtherHash,
}

impl Place {
    /// Whether to wait any longer for this place, which was [`Fits::NotReadYet`].
    ///
    /// Whoever signs can only have read what was there before. So a head that was signed after this device had the thing has the
    /// place in it, or the place was invented.
    ///
    /// Example: Eve writes a message and names entry 9,000 of a team log that has 40. The message is sealed, so no server sees it.
    /// Anna's phone has the message since 14:02. The head of 14:09 says that entry 41 is the last one, and the phone goes on without
    /// Eve's message. Without this rule everybody would read on for ever.
    ///
    /// Caller: whoever reads an entry of files or a message with a place in it, each time a newer head has come.
    pub fn waiting(&self, first_had: FirstHad, newest: &EndOfList) -> Waiting {
        let FirstHad::At(first_had) = first_had else {
            return Waiting::GoesOn;
        };
        if newest.signed_at <= first_had {
            return Waiting::GoesOn;
        }
        match self.beside(&newest.last) {
            Beside::After | Beside::LaterRestore | Beside::OtherHash => Waiting::OtherHash,
            // It is there, or a restore took it away. Reading on shows which.
            Beside::Same | Beside::Before | Beside::EarlierRestore => Waiting::GoesOn,
        }
    }

    /// How this place lies to the place `known`, for example the one that this device remembers. The
    /// number of the restore is compared first.
    ///
    /// Caller: azlin-chain (the remembered head, the heads of two devices beside each other).
    pub fn beside(&self, known: &Place) -> Beside {
        match (
            self.restores.cmp(&known.restores),
            self.seq.cmp(&known.seq),
            self.hash == known.hash,
        ) {
            (Less, _, _) => Beside::EarlierRestore,
            (Greater, _, _) => Beside::LaterRestore,
            (Equal, Less, _) => Beside::Before,
            (Equal, Greater, _) => Beside::After,
            (Equal, Equal, true) => Beside::Same,
            (Equal, Equal, false) => Beside::OtherHash,
        }
    }

    /// How this place fits what the device has read of the list.
    ///
    /// A place from before a restore is compared like every other one when the restore kept the
    /// entry. Example: Anna signed at entry 40, a restore set the list back to entry 45, and entry 40
    /// is still the same one.
    ///
    /// Caller: everybody who reads a signed thing with a place in it: an entry of a space, a
    /// credential, a record of a log.
    pub fn fits(&self, read: &impl ReadList) -> Fits {
        match self.restores.cmp(&read.restores()) {
            // The author knew a restore that this device has not read about.
            Greater => return Fits::NotReadYet,
            Equal => {}
            Less => match read.kept_since(self.restores) {
                Kept::UpTo(last) if self.seq <= last => {}
                Kept::UpTo(_) | Kept::Nothing => return Fits::LostWithRestore,
                Kept::NotKnown => return Fits::NotKnown,
            },
        }
        match read.entry(self.seq) {
            EntryRead::Hash(hash) if hash == self.hash => Fits::Same,
            EntryRead::Hash(_) => Fits::OtherHash,
            EntryRead::NotReadYet => Fits::NotReadYet,
            EntryRead::NotKnown => Fits::NotKnown,
        }
    }
}

/// A record in the log of a conversation, with everything before it.
///
/// Whoever writes a message says with it which one was the last that he had read. The hash runs over
/// all records before, so a record that a server leaves out, repeats or swaps is noticed by
/// everybody who reads a later one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordPlace {
    /// The number of the record.
    pub number: RecordNumber,
    /// The hash over the running hash of the record before and the text of this one.
    pub running: Hash48,
}

impl Written for RecordPlace {
    fn to_value(&self) -> Value {
        group([self.number.to_value(), self.running.to_value()])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [number, running] = fields(value)?;
        Ok(RecordPlace {
            number: Written::from_value(number)?,
            running: hash_of_something(running)?,
        })
    }
}
