//! What a device knows of a log that it reads (planning/architecture.md section 5.13 "Append logs").
//!
//! An example. Anna writes "please pay", Carl writes "do not pay", and Bob asks "what now?". A hacked server
//! shows Bob's laptop Anna's message and not Carl's. Then Carl writes again. His record names the last place
//! that he had read, with the running hash over all three. The laptop has computed another hash there, and it
//! says so: somebody was shown another conversation.
//!
//! **What stops the reading** is only what the server alone decides ([`NotInThisLog`]): a number that does not come
//! next, a record of another log. What an author wrote never does. An editor can sign a place with an invented hash,
//! and if that counted as proof against the server, he alone could stop everybody. So each record is taken, and beside it
//! stands how the place that its author names fits to what was read here ([`BeforeFits`]), and whether the same text
//! stood there before ([`Stands`]).
//!
//! **After a restore.** The laptop has read 100 messages, and the server came back with a copy that ends with 90. The
//! next record has the number 90 plus 2^32 ([`ABOVE_A_COPY`]). The laptop knows the signed record of the restore, so it
//! goes back to 90 ([`ReadLog::set_back`]) and says "10 messages after 14:02 were lost with the restore of Friday".
//! Without such a record nothing goes back.

use std::collections::BTreeMap;

use azlin_chain::{Restores, VerifiedRestore};
use azlin_regbase::{RecordNumber, RecordPlace};
use azlin_seams::{mutant, Hash48, RestoreEpoch};

use crate::log::{restores_between, LogId, ABOVE_A_COPY};
use crate::record::{BeforeRecord, SignedRecord};

/// The places of one log that a device has read, in their order.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: the client that reads a conversation, comments or the log of orders.
#[derive(Clone, Debug)]
pub struct ReadLog {
    id: LogId,
    places: BTreeMap<RecordNumber, Hash48>,
    /// Where each text stood first, by its hash.
    texts: BTreeMap<Hash48, RecordNumber>,
    /// Where the reading began: the running hash that the device knew there.
    begin: BeforeRecord,
    /// The places that went with a restore, by their running hash.
    lost: BTreeMap<Hash48, RecordNumber>,
    /// The newest restore of the whole storage that is accounted for here. Each one sets a log back at most once.
    restore: RestoreEpoch,
    next: NextNumber,
}

/// How the numbers go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NextNumber {
    /// With one more than the last one.
    OneMore,
    /// The log was just set back. A record with one more than the last one is one of the lost ones.
    AboveTheCopy,
}

/// A record that was read, with its place.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `ReadLog::take`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadRecord {
    /// The place, computed here and not told by the server.
    pub place: RecordPlace,
    /// How what its author had read fits to what was read here.
    pub before: BeforeFits,
    /// Whether the same text stood there before.
    pub stands: Stands,
}

/// Whether a record is new, or an old one that is shown a second time.
///
/// The text of a record names the place that its author had read, and its bytes are sealed anew each time. So two records
/// with one text are never two messages. An honest server stores a text once, also when it is sent twice.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `ReadRecord`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// It stands here for the first time, and it counts.
    First,
    /// It stood there before, at this number, and counts only there. Example: the server shows Anna's "yes, please pay" of
    /// last week again today, with a new number. The app folds it away and says that this server shows an old
    /// message a second time.
    Again {
        /// Where it stood first.
        first: RecordNumber,
    },
    /// The device began to read behind the place that the author names, so the same text can stand between the two. The app
    /// shows the record as "not checked yet" until the ones from that place on were read.
    NotCheckedYet,
}

/// How the place that a record names fits to what this device has read.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `ReadRecord`; the window shows a line beside a record that does not fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeforeFits {
    /// Its author had read the same records up to there.
    Same,
    /// Its author saw an empty log, and there were records already. He wrote at the same moment as somebody
    /// else, or the server did not show him what was there.
    HeSawNothing,
    /// He was shown other records than this device, or he invents a hash.
    OtherRecords,
    /// He names a place that this device was not shown: one between two numbers that it knows, or one that is
    /// not before his own record.
    NotShownHere,
    /// The place lies before the one at which this device began to read.
    NotReadYet,
    /// The place went with a restore. Example: Bob's phone says "read up to 100", and the copy ended with 90.
    LostWithRestore,
}

/// Why a record cannot be taken at this place. Nothing was taken.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: `ReadLog::take`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotInThisLog {
    /// It was signed for another log or another space.
    #[error("the record belongs to another log")]
    OtherLog,
    /// Its number does not come after the last one. The server shows two records with one number, or one of
    /// them twice.
    #[error("record {number} does not come after the record {last}")]
    NotAfter {
        /// The number that the server gives it.
        number: RecordNumber,
        /// The number of the last record that was read.
        last: RecordNumber,
    },
    /// There is a record before it that the server does not show. The numbers of a log have no gap, so this is an alarm.
    #[error("the server shows the record {number}, and not the one before it")]
    Missing {
        /// The number that the server gives it.
        number: RecordNumber,
    },
    /// The log was just set back, and the number goes on as if it was not. It is one of the lost records, or the server gives
    /// their numbers a second time.
    #[error(
        "the log was set back, and the number {number} is one of those that were given before"
    )]
    NotAboveTheCopy {
        /// The number that the server gives it.
        number: RecordNumber,
    },
    /// The number says that the whole storage was set back, more often than this device knows. It reads the signed records of
    /// the restores and takes the record again. A server that has no such restore to show leaves records out.
    #[error(
        "the record {number} was written after a restore whose signed record was not read here"
    )]
    RestoreNotRead {
        /// The number that the server gives it.
        number: RecordNumber,
    },
    /// The storage came back from a copy in which the log ended with `to`. The device calls [`ReadLog::set_back`], says what
    /// was lost, and takes the record again.
    #[error(
        "the log was set back by a restore, to an earlier record than the last one that was read"
    )]
    SetBack {
        /// The last record of the copy.
        to: BeforeRecord,
    },
    /// The copy ended before the place at which this device began to read. It reads the log from its first record on.
    #[error("the log was set back by a restore, to before the place where the reading began")]
    ReadAnew,
}

/// What was lost when a log was set back.
///
/// Implements planning/architecture.md section 2.17 (what a device holds beyond the survivors).
///
/// Caller: `ReadLog::set_back`; the window says it, and the device of an author offers to send his own messages again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost {
    /// The restore that took the records.
    pub restore: RestoreEpoch,
    /// The places of the records, in their order. Empty when the copy had everything that was read here.
    pub places: Vec<RecordPlace>,
}

/// Why a log is not set back.
///
/// Implements planning/architecture.md section 5.13 (the only way back is a restore).
///
/// Caller: `ReadLog::set_back`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotSetBack {
    /// There was no restore of the whole storage since the last one that is accounted for here. A server that shows fewer
    /// records than before hides some.
    #[error("no signed restore says that the storage was set back since")]
    NoRestore,
    /// The place is none of those that were read here.
    #[error("the log was not read here up to the place to which it is to be set back")]
    NotRead,
}

impl ReadLog {
    /// Reads a log from its first record on. `restores` are the ones that the device has read. What the server shows now
    /// lies behind all of them.
    pub fn new(id: LogId, restores: &Restores) -> ReadLog {
        ReadLog::after(id, BeforeRecord::First, newest(restores))
    }

    /// Reads a log from a place on that the device knows: the end of a pack, or where it stopped before. `restore` is what
    /// [`ReadLog::restore`] said when it stopped.
    pub fn after(id: LogId, begin: BeforeRecord, restore: RestoreEpoch) -> ReadLog {
        let places = match begin {
            BeforeRecord::First => BTreeMap::new(),
            BeforeRecord::At { place } => BTreeMap::from([(place.number, place.running)]),
        };
        ReadLog {
            id,
            places,
            texts: BTreeMap::new(),
            begin,
            lost: BTreeMap::new(),
            restore,
            next: NextNumber::OneMore,
        }
    }

    /// Takes the next record. The server says the number, and the place is computed here. Whether the author
    /// may write, and whether he signed, is to be asked before.
    ///
    /// # Errors
    ///
    /// [`NotInThisLog`]. Then nothing was taken.
    pub fn take(
        &mut self,
        number: RecordNumber,
        record: &SignedRecord,
        restores: &Restores,
    ) -> Result<ReadRecord, NotInThisLog> {
        if LogId::of(record) != self.id && !mutant!("sync_read_other_log_accepted") {
            return Err(NotInThisLog::OtherLog);
        }
        let last = self.end();
        let times = match restores_between(last.map(|last| last.number), number) {
            Some(0) if self.next == NextNumber::AboveTheCopy => {
                return Err(NotInThisLog::NotAboveTheCopy { number });
            }
            Some(times) => times,
            None if mutant!("sync_read_gap_accepted") => 0,
            None => return Err(self.does_not_come_next(number, last, restores)),
        };
        if times > 0 && !all_read(number, restores) {
            return Err(NotInThisLog::RestoreNotRead { number });
        }
        let before = self.fits(record.text().before);
        let text = record.hash_for_a_person();
        let stands = self.stands(&text, record.text().before);
        let running = record.running(&last.map_or(Hash48::ZERO, |last| last.running));
        self.places.insert(number, running);
        self.texts.entry(text).or_insert(number);
        if times > 0 {
            self.restore = newest(restores);
        }
        self.next = NextNumber::OneMore;
        Ok(ReadRecord {
            place: RecordPlace { number, running },
            before,
            stands,
        })
    }

    /// Why a record with this number does not come next.
    fn does_not_come_next(
        &self,
        number: RecordNumber,
        last: Option<RecordPlace>,
        restores: &Restores,
    ) -> NotInThisLog {
        if !all_read(number, restores) {
            return NotInThisLog::RestoreNotRead { number };
        }
        if newest(restores) > self.restore {
            // The number says where the copy ended: 2^32 below, or twice as much when nobody wrote between two restores.
            // Not more often than there are restores.
            let mut end = number.get();
            while let Some(below) = end.checked_sub(ABOVE_A_COPY) {
                end = below;
                if let Some(to) = self.place_before(end) {
                    return NotInThisLog::SetBack { to };
                }
            }
            if matches!(self.begin, BeforeRecord::At { place } if end < place.number.get())
                && number.get() >= ABOVE_A_COPY
            {
                return NotInThisLog::ReadAnew;
            }
        }
        match last {
            Some(last) if number <= last.number => NotInThisLog::NotAfter {
                number,
                last: last.number,
            },
            Some(_) | None => NotInThisLog::Missing { number },
        }
    }

    /// The place with this number, when it was read here; 0 is the begin of the log.
    fn place_before(&self, number: u64) -> Option<BeforeRecord> {
        let Some(number) = RecordNumber::new(number) else {
            return (self.begin == BeforeRecord::First).then_some(BeforeRecord::First);
        };
        let running = *self.places.get(&number)?;
        Some(BeforeRecord::At {
            place: RecordPlace { number, running },
        })
    }

    /// Sets the log back to the last record that the copy had, and says what was lost. The next record has to have a
    /// number far above it. The client calls this after [`NotInThisLog::SetBack`], or when the signed ends of the logs
    /// name an earlier end than the last one that it knows.
    ///
    /// # Errors
    ///
    /// [`NotSetBack`]. Then everything is as before.
    pub fn set_back(&mut self, to: BeforeRecord, restores: &Restores) -> Result<Lost, NotSetBack> {
        let restore = newest(restores);
        if restore <= self.restore && !mutant!("sync_set_back_without_a_restore") {
            return Err(NotSetBack::NoRestore);
        }
        let number = match to {
            BeforeRecord::First => 0,
            BeforeRecord::At { place } => place.number.get(),
        };
        if self.place_before(number) != Some(to) {
            return Err(NotSetBack::NotRead);
        }
        let (stay, gone): (BTreeMap<_, _>, BTreeMap<_, _>) = core::mem::take(&mut self.places)
            .into_iter()
            .partition(|(place, _)| place.get() <= number);
        self.places = stay;
        // Whoever sends one of the lost messages again writes a new one.
        if !mutant!("sync_set_back_remembers_the_texts") {
            self.texts.retain(|_, place| place.get() <= number);
        }
        self.lost
            .extend(gone.iter().map(|(place, running)| (*running, *place)));
        self.restore = restore;
        self.next = NextNumber::AboveTheCopy;
        Ok(Lost {
            restore,
            places: gone
                .into_iter()
                .map(|(number, running)| RecordPlace { number, running })
                .collect(),
        })
    }

    /// The newest restore of the whole storage that is accounted for here. The device keeps it beside [`ReadLog::end`].
    pub fn restore(&self) -> RestoreEpoch {
        self.restore
    }

    /// The last place that was read. The next record of this device names it.
    pub fn end(&self) -> Option<RecordPlace> {
        self.places
            .last_key_value()
            .map(|(number, running)| RecordPlace {
                number: *number,
                running: *running,
            })
    }

    /// What the next record of this device says about the ones before it.
    pub fn before(&self) -> BeforeRecord {
        match self.end() {
            Some(place) => BeforeRecord::At { place },
            None => BeforeRecord::First,
        }
    }

    /// Whether a text stood here before. Its author had read the place `before`, so an earlier record with the same text
    /// lies behind that one.
    fn stands(&self, text: &Hash48, before: BeforeRecord) -> Stands {
        if let Some(first) = self.texts.get(text) {
            if !mutant!("sync_read_old_message_as_new") {
                return Stands::Again { first: *first };
            }
        }
        let read_from_there_on = match (self.begin, before) {
            (BeforeRecord::First, _) => true,
            (BeforeRecord::At { .. }, BeforeRecord::First) => false,
            (BeforeRecord::At { place: begin }, BeforeRecord::At { place }) => {
                place.number >= begin.number
            }
        };
        if read_from_there_on || mutant!("sync_read_unread_part_not_said") {
            Stands::First
        } else {
            Stands::NotCheckedYet
        }
    }

    /// How a place that somebody has signed fits to what was read here. A mark "read up to here" and the end of
    /// a log in the signed table ask the same.
    pub fn fits(&self, before: BeforeRecord) -> BeforeFits {
        let BeforeRecord::At { place } = before else {
            return if self.places.is_empty() {
                BeforeFits::Same
            } else {
                BeforeFits::HeSawNothing
            };
        };
        match self.places.get(&place.number) {
            Some(here) if *here == place.running => BeforeFits::Same,
            Some(_) | None if self.lost.get(&place.running) == Some(&place.number) => {
                BeforeFits::LostWithRestore
            }
            Some(_) if mutant!("sync_read_other_records_unnoticed") => BeforeFits::Same,
            Some(_) => BeforeFits::OtherRecords,
            None => match self.begin {
                BeforeRecord::At { place: begin } if place.number < begin.number => {
                    BeforeFits::NotReadYet
                }
                BeforeRecord::At { .. } | BeforeRecord::First => BeforeFits::NotShownHere,
            },
        }
    }
}

/// The number of the newest restore of the whole storage that was read; 0 when there is none. One that set back the files
/// of a space says nothing about its logs.
fn newest(restores: &Restores) -> RestoreEpoch {
    restores
        .of_the_storage()
        .next_back()
        .map_or(RestoreEpoch::ZERO, VerifiedRestore::epoch)
}

/// Whether as many restores of the whole storage were read as the number of a record says that there were.
fn all_read(number: RecordNumber, restores: &Restores) -> bool {
    let named = number.get() / ABOVE_A_COPY;
    // `usize` fits `u64` on every supported target (the assertion in the root of this crate).
    named <= restores.of_the_storage().count() as u64 || mutant!("sync_read_jump_without_a_restore")
}
