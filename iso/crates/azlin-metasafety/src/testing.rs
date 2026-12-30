//! What the tests of this crate share: a disk that can fail, a state that remembers each entry, and the signer of a skip.

use std::cell::RefCell;
use std::rc::Rc;

use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{key_trust, MapKey, MapTrust};
use azlin_regbase::{DayStart, LeaderTime, LogIndex, MetaGroupId, SmallText, VoterId};

use crate::applyloop::{Applier, Died};
use crate::crashloop::{LastApply, Marker, MarkerFault, MarkerStore};
use crate::entry::EntryHash;
use crate::guard::{Guard, GuardError, PassOver};
use crate::skip::{SignedSkip, SkipFault, SkipPlace, SkipRecord, SkipStore, Waiting};

/// Some time in 2026.
pub(crate) const NOW: LeaderTime = LeaderTime::from_secs(1_798_700_000);

pub(crate) fn release(name: &str) -> SmallText {
    SmallText::new(name).expect("a release")
}

pub(crate) fn place() -> SkipPlace {
    SkipPlace {
        cluster: fixture::issuer().cluster,
        group: MetaGroupId::FIRST,
    }
}

pub(crate) fn trust_in(keys: &[MapKey]) -> MapTrust {
    let rows: Vec<_> = keys.iter().map(|key| fixture::vouched(key, 0)).collect();
    key_trust(Some(&fixture::issuer()), &[], &rows)
}

pub(crate) fn trust() -> MapTrust {
    trust_in(&[fixture::map_key(1)])
}

pub(crate) fn record(index: u64, entry: &[u8]) -> SkipRecord {
    SkipRecord {
        place: place(),
        index: LogIndex::new(index),
        entry: EntryHash::of(entry),
        day: DayStart::of(NOW),
    }
}

pub(crate) fn signed_by(key: &MapKey, record: &SkipRecord) -> SignedSkip {
    let record = record.to_bytes();
    SignedSkip {
        signature: key.sign_skip(&record).expect("a signature"),
        key: key.public().map_key_id(),
        record,
    }
}

pub(crate) fn signed(record: &SkipRecord) -> SignedSkip {
    signed_by(&fixture::map_key(1), record)
}

/// What the disk does with the next calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mood {
    Works,
    /// Reads fail.
    Unreadable,
    /// Writes fail and say so.
    Full,
    /// Writes say that they worked and are lost.
    Lies,
}

#[derive(Debug)]
struct Files {
    mood: Mood,
    note: LastApply,
    skips: Vec<Waiting>,
    writes: usize,
}

/// The disk of one server. A clone is the same disk, so it outlives the program that wrote on it.
#[derive(Debug, Clone)]
pub(crate) struct Disk(Rc<RefCell<Files>>);

impl Disk {
    pub(crate) fn new() -> Disk {
        Disk(Rc::new(RefCell::new(Files {
            mood: Mood::Works,
            note: LastApply::Finished,
            skips: Vec::new(),
            writes: 0,
        })))
    }

    pub(crate) fn set(&self, mood: Mood) {
        self.0.borrow_mut().mood = mood;
    }

    pub(crate) fn note(&self) -> LastApply {
        self.0.borrow().note.clone()
    }

    pub(crate) fn skips(&self) -> Vec<Waiting> {
        self.0.borrow().skips.clone()
    }

    pub(crate) fn put_skips(&self, skips: Vec<Waiting>) {
        self.0.borrow_mut().skips = skips;
    }

    /// The writes of notes so far.
    pub(crate) fn writes(&self) -> usize {
        self.0.borrow().writes
    }

    fn write(&self, change: impl FnOnce(&mut Files)) -> Result<(), String> {
        let mut files = self.0.borrow_mut();
        match files.mood {
            Mood::Works | Mood::Unreadable => change(&mut files),
            Mood::Lies => {}
            Mood::Full => return Err("the disk is full".to_owned()),
        }
        Ok(())
    }

    fn read<T>(&self, get: impl FnOnce(&Files) -> T) -> Result<T, String> {
        let files = self.0.borrow();
        match files.mood {
            Mood::Unreadable => Err("the disk does not answer".to_owned()),
            Mood::Works | Mood::Full | Mood::Lies => Ok(get(&files)),
        }
    }
}

impl MarkerStore for Disk {
    fn load(&mut self) -> Result<LastApply, MarkerFault> {
        self.read(|files| files.note.clone()).map_err(MarkerFault)
    }

    fn store(&mut self, marker: &Marker) -> Result<(), MarkerFault> {
        let through_bytes = Marker::from_bytes(&marker.to_bytes()).expect("a note reads back");
        self.write(|files| {
            files.writes += 1;
            files.note = LastApply::Begun(through_bytes);
        })
        .map_err(MarkerFault)
    }

    fn clear(&mut self) -> Result<(), MarkerFault> {
        self.write(|files| files.note = LastApply::Finished)
            .map_err(MarkerFault)
    }
}

impl SkipStore for Disk {
    fn load(&mut self) -> Result<Vec<Waiting>, SkipFault> {
        self.read(|files| files.skips.clone()).map_err(SkipFault)
    }

    fn store(&mut self, waiting: &[Waiting]) -> Result<(), SkipFault> {
        self.write(|files| files.skips = waiting.to_vec())
            .map_err(SkipFault)
    }
}

/// What a server did with one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Row {
    Applied(LogIndex, Vec<u8>),
    PassedOver(LogIndex, EntryHash),
}

/// A state that holds one row for each entry behind it. Two servers agree when their rows are equal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ledger {
    pub(crate) rows: Vec<Row>,
}

impl Applier for Ledger {
    fn applied(&self) -> LogIndex {
        LogIndex::new(self.rows.len() as u64)
    }

    fn apply(&mut self, index: LogIndex, entry: &[u8]) -> Result<(), Died> {
        assert_eq!(self.applied().next(), Some(index), "one after the other");
        self.rows.push(Row::Applied(index, entry.to_vec()));
        Ok(())
    }

    fn pass_over(&mut self, skip: &PassOver) {
        assert_eq!(self.applied().next(), Some(skip.index()));
        self.rows.push(Row::PassedOver(skip.index(), skip.entry()));
    }
}

/// The log with the entries 1 to `last`.
pub(crate) fn log_of(last: u64) -> Vec<Vec<u8>> {
    (1..=last)
        .map(|n| format!("entry {n}").into_bytes())
        .collect()
}

/// A start of the program on this disk.
pub(crate) fn start(
    disk: &Disk,
    applied: LogIndex,
    name: &str,
) -> Result<Guard<Disk, Disk>, GuardError> {
    Guard::start(
        disk.clone(),
        disk.clone(),
        place(),
        &trust(),
        applied,
        release(name),
    )
}

pub(crate) fn server(n: u64) -> VoterId {
    VoterId::new(n)
}

/// Numbers that look random and are the same in each run (xorshift64).
pub(crate) struct Dice(u64);

impl Dice {
    pub(crate) fn new(seed: u64) -> Dice {
        Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    /// A number below `end`.
    pub(crate) fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % end
    }
}
