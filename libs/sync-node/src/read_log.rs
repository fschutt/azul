//! What a device knows of a log that it reads (planning/architecture.md section 5.13 "Append logs").
//!
//! An example. Anna writes "please pay", Carl writes "do not pay", and Bob asks "what now?". A hacked server
//! shows Bob's laptop Anna's message and not Carl's. Then Carl writes again. His record names the last place
//! that he had read, with the running hash over all three. The laptop has computed another hash there, and it
//! says so: somebody was shown another conversation.
//!
//! No single record stops the reading. An editor can sign a place with an invented hash, and if that counted as
//! proof against the server, he alone could stop everybody. So each record is taken, and beside it stands how
//! the place that its author names fits to what was read here ([`BeforeFits`]).

use std::collections::BTreeMap;

use azlin_regbase::{RecordNumber, RecordPlace};
use azlin_seams::{mutant, Hash48};

use crate::log::LogId;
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
    /// Where the reading began: the running hash that the device knew there.
    begin: BeforeRecord,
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
}

/// Why a record cannot be taken at this place.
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
}

impl ReadLog {
    /// Reads a log from its first record on.
    pub fn new(id: LogId) -> ReadLog {
        ReadLog::after(id, BeforeRecord::First)
    }

    /// Reads a log from a place on that the device knows: the end of a pack, or where it stopped before.
    pub fn after(id: LogId, begin: BeforeRecord) -> ReadLog {
        let places = match begin {
            BeforeRecord::First => BTreeMap::new(),
            BeforeRecord::At { place } => BTreeMap::from([(place.number, place.running)]),
        };
        ReadLog { id, places, begin }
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
    ) -> Result<ReadRecord, NotInThisLog> {
        if LogId::of(record) != self.id && !mutant!("sync_read_other_log_accepted") {
            return Err(NotInThisLog::OtherLog);
        }
        let last = self.end();
        if let Some(last) = last {
            if number <= last.number {
                return Err(NotInThisLog::NotAfter {
                    number,
                    last: last.number,
                });
            }
        }
        let before = self.fits(record.text().before);
        let running = record.running(&last.map_or(Hash48::ZERO, |last| last.running));
        self.places.insert(number, running);
        Ok(ReadRecord {
            place: RecordPlace { number, running },
            before,
        })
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
