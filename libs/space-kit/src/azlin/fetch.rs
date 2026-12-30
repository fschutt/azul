//! Reads on in a log, from the last record that this device has to the end, also through the part that lies in packs.
//!
//! The next question names the last record that is here already. When the server shows other bytes under that number, or nothing, this device was shown
//! another log before, or it is shown one now ([`Reached::Others`]). What to do about that is decided in [`super::log`].
//!
//! **Restores.** The number of a record says after which restore of the storage it was written. Example: this device has read 100 records, and the next one that a
//! server shows has the place 91 and names restore 1. The signed record of restore 1 decides: with it, the log goes back to 90 ([`Followed::SetBack`]), and
//! without it nothing goes back ([`Reached::NoRecord`]).
//!
//! **Packs.** A device puts the older records of a long log into a pack and says so with a record of the log ([`TidyUp`]). The storage answers a question for
//! one of them with "they lie in packs up to 4,000". So the records from 4,001 on are read first, and the one that names the pack is among them. Its pack has a
//! record that names the pack before it, and so on. Each pack is compared with the running hash that its record names, and with the records that this device has.
//! The running hash leaves the signatures out, so these are checked too.

use std::{cell::RefCell, collections::BTreeMap};

use azlin_chain::Restores;
use azlin_regbase::{FirstHad, LogName, RecordNumber, RecordPlace, SignerId};
use azlin_seams::{RestoreEpoch, SpaceId};
use azlin_sync_node::{BeforeRecord, LogId, LoggedRecord, NotInThisLog, PackNotTaken, ReadLog, ReadUpTo, SetBack, TidyUp, WhichLog};
use azlin_wire::verbs::Rest;

use super::{
    judge::{under, Under},
    known::Knows,
    lines::{tidies, Came, Lines},
    way::{Asked, NoAnswer, Part, Shown, Way},
};

/// So often a device tidies up the log at the very moment in which this one reads it.
const MOVED_MOST: usize = 5;

/// How far the reading came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reached {
    /// The log was read as far as the server has it.
    ToTheEnd,
    /// The server does not show the last record that this device has, and no other one in its place. It can be one that is behind the others.
    Behind,
    /// From this number on the server shows other records than the ones that this device has, or records that a restore has taken away.
    Others { from: RecordNumber },
    /// The server shows this record and not the one before it. The places of a log have no gap, so it hides one.
    LeftOut { at: RecordNumber },
    /// The records up to this place lie in a pack that the storage does not have, and the ones behind them do not follow what this device has.
    NoPack { through: RecordPlace },
    /// The server says that the storage was set back by this restore, and this device has not read the signed record of it.
    NoRecord { restore: RestoreEpoch },
}

/// What the caller does after a part of the log was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Followed {
    Reached(Reached),
    /// A signed restore has taken away records that this device has. The caller goes back and reads on from there.
    SetBack(SetBack),
    /// As before, and the first record that this device has went with the restore too. The caller reads the log from its beginning.
    ReadAnew,
}

/// Whether a record that a server shows is here already.
enum Beside {
    Same,
    New,
    Other,
}

/// Where a log lies, and what this device has read about its space.
#[derive(Clone, Copy)]
pub(super) struct Of<'a> {
    pub(super) way: &'a dyn Way,
    pub(super) space: SpaceId,
    pub(super) log: LogName,
    pub(super) restores: &'a Restores,
    pub(super) knows: &'a dyn Knows,
}

impl Of<'_> {
    /// Reads on to the end. What was read before an error stays.
    pub(super) fn follow(&self, lines: &mut Lines, asked: &mut Asked) -> Result<Followed, NoAnswer> {
        let mut is_compared = false;
        let mut moved = 0;
        loop {
            let from = match lines.end() {
                None => RecordNumber::FIRST,
                Some(end) if is_compared => after(end.number)?,
                Some(end) => end.number,
            };
            match self.way.records(self.space, self.log, from, asked)? {
                Part::Records { records, rest } => {
                    match records.first() {
                        // The last record that is here has to be there too. After a restore it can be gone: the first record behind the restore says so.
                        None if lines.row(from).is_some() => return Ok(Followed::Reached(Reached::Behind)),
                        Some(first) if lines.row(from).is_some() && first.number != from && first.number.restore() <= lines.up_to().restore => {
                            return Ok(Followed::Reached(Reached::Others { from }));
                        }
                        Some(_) | None => {}
                    }
                    if let Took::Not(why) = self.take(lines, records.into_iter().map(Came::from))? {
                        return Ok(why);
                    }
                    is_compared = true;
                    match rest {
                        Rest::End => return Ok(Followed::Reached(Reached::ToTheEnd)),
                        Rest::More => {}
                    }
                }
                Part::InPacks { through } if lines.end().is_some_and(|end| end.number >= through) && !is_compared => is_compared = true,
                Part::InPacks { through } => {
                    moved += 1;
                    if moved > MOVED_MOST {
                        return Err(NoAnswer::Odd(String::from("the records of the log do not come to an end")));
                    }
                    let Behind::Records(tail) = self.behind(through, asked)? else {
                        continue;
                    };
                    let known = lines.end().map(|end| end.number);
                    let (begin, older) = match self.older(known, through, &tail)? {
                        Older::Records { after, records } => (after, records),
                        Older::NoRecord { restore } => return Ok(Followed::Reached(Reached::NoRecord { restore })),
                    };
                    match begin {
                        BeforeRecord::At { place } if known.is_none_or(|known| known < place.number) => return Ok(Followed::Reached(Reached::NoPack { through: place })),
                        BeforeRecord::At { .. } | BeforeRecord::First => {}
                    }
                    let all = older.into_iter().chain(tail.into_iter().map(Came::from));
                    return Ok(match self.take(lines, all)? {
                        Took::All => Followed::Reached(Reached::ToTheEnd),
                        Took::Not(why) => why,
                    });
                }
            }
        }
    }

    /// Takes the records that are not here yet, and compares the others. The first one that cannot follow ends it, and nothing behind it was taken.
    fn take(&self, lines: &mut Lines, records: impl IntoIterator<Item = Came>) -> Result<Took, NoAnswer> {
        for came in records {
            let number = came.number;
            let beside = match (lines.row(number), lines.end()) {
                (Some(row), _) if row.record.text_bytes() == came.record.text_bytes() => Beside::Same,
                (Some(_), _) => Beside::Other,
                (None, Some(end)) if number > end.number => Beside::New,
                (None, None) => Beside::New,
                // The records up to the beginning are not here, so there is nothing to compare.
                (None, Some(_)) => match lines.begin() {
                    BeforeRecord::At { place } if number <= place.number => Beside::Same,
                    BeforeRecord::At { .. } | BeforeRecord::First => Beside::Other,
                },
            };
            match beside {
                Beside::Same => {}
                Beside::Other => return Ok(Took::Not(Followed::Reached(Reached::Others { from: number }))),
                Beside::New => {
                    if let Err(why) = lines.take(came, self.restores) {
                        return Ok(Took::Not(not_taken(why, number)?));
                    }
                }
            }
        }
        Ok(Took::All)
    }

    /// All records behind this one.
    fn behind(&self, through: RecordNumber, asked: &mut Asked) -> Result<Behind, NoAnswer> {
        let mut tail: Vec<Shown> = Vec::new();
        let mut from = after(through)?;
        loop {
            match self.way.records(self.space, self.log, from, asked)? {
                Part::InPacks { .. } => return Ok(Behind::MovedOn),
                Part::Records { records, rest } => {
                    let last = records.last().map(|last| last.number);
                    tail.extend(records);
                    match (rest, last) {
                        (Rest::More, Some(last)) => from = after(last)?,
                        (Rest::More, None) | (Rest::End, _) => return Ok(Behind::Records(tail)),
                    }
                }
            }
        }
    }

    /// The records in the packs up to `through`, back to the first one that this device does not have.
    fn older(&self, known: Option<RecordNumber>, through: RecordNumber, tail: &[Shown]) -> Result<Older, NoAnswer> {
        let mut words: Vec<TidyUp> = tail.iter().filter_map(|shown| tidies(&shown.record)).copied().collect();
        let mut stretches: Vec<Vec<Came>> = Vec::new();
        let (mut through, mut wanted) = (through, None);
        let after = loop {
            let (place, stretch) = match self.stretch(through, wanted, &words)? {
                Stretch::Here { from, records } => (from, records),
                Stretch::Gone { place } => break BeforeRecord::At { place },
                Stretch::NoRecord { restore } => return Ok(Older::NoRecord { restore }),
                Stretch::NobodySays => {
                    let place = wanted.ok_or_else(|| NoAnswer::Odd(format!("the records up to {through} lie in packs, and no record says in which ones")))?;
                    break BeforeRecord::At { place };
                }
            };
            words.extend(stretch.iter().filter_map(|came| tidies(&came.record)).copied());
            stretches.push(stretch);
            match place {
                BeforeRecord::At { place } if known.is_none_or(|known| known < place.number) => (through, wanted) = (place.number, Some(place)),
                BeforeRecord::At { .. } | BeforeRecord::First => break place,
            }
        };
        stretches.reverse();
        Ok(Older::Records { after, records: stretches.into_iter().flatten().collect() })
    }

    /// The pack that ends with this record. More than one record can name such a pack, for example when a longer one took its place.
    fn stretch(&self, through: RecordNumber, wanted: Option<RecordPlace>, words: &[TidyUp]) -> Result<Stretch, NoAnswer> {
        let mut gone = Stretch::NobodySays;
        let is_named = |tidy: &&TidyUp| tidy.through.number == through && wanted.is_none_or(|place| place == tidy.through);
        for tidy in words.iter().rev().filter(is_named) {
            let opened = match self.way.pack(self.space, tidy.pack)? {
                Some(bytes) => self.open(tidy, &bytes),
                None => Opened::IsAnother,
            };
            match opened {
                Opened::Records(records) => return Ok(Stretch::Here { from: tidy.from, records }),
                Opened::NoRecord { restore } => return Ok(Stretch::NoRecord { restore }),
                Opened::IsAnother => gone = Stretch::Gone { place: tidy.through },
            }
        }
        Ok(gone)
    }

    /// Compares a pack with the record that names it.
    fn open(&self, tidy: &TidyUp, bytes: &[u8]) -> Opened {
        let begin = match tidy.from {
            BeforeRecord::First => ReadUpTo::BEGIN,
            BeforeRecord::At { place } => ReadUpTo::at(place),
        };
        let mut pack = ReadLog::after(LogId { space: self.space, log: WhichLog::Named { log: self.log } }, begin);
        let signed: RefCell<BTreeMap<RecordNumber, SignerId>> = RefCell::default();
        let is_signed = |logged: &LoggedRecord| match under(&logged.record, self.knows) {
            Under::Signed(signer) => {
                signed.borrow_mut().insert(logged.seq, signer);
                true
            }
            Under::NotKnown => true,
            Under::False => false,
        };
        let taken = pack.take_pack(tidy, bytes, &is_signed, self.restores);
        let signed = signed.into_inner();
        match taken {
            Ok(records) => {
                let came = |LoggedRecord { seq, at, record, .. }: LoggedRecord| Came {
                    number: seq,
                    taken: at,
                    signed: signed.get(&seq).copied(),
                    record,
                    first_had: FirstHad::NotKnown,
                };
                Opened::Records(records.into_iter().map(|packed| came(packed.logged)).collect())
            }
            Err(PackNotTaken::Record(NotInThisLog::RestoreNotRead { restore })) => Opened::NoRecord { restore },
            Err(PackNotTaken::Pack(_) | PackNotTaken::NotSigned(_) | PackNotTaken::Record(_)) => Opened::IsAnother,
        }
    }
}

/// The records behind the packs.
enum Behind {
    Records(Vec<Shown>),
    /// More of them went into a pack in the meantime.
    MovedOn,
}

/// What the packs have.
enum Older {
    Records {
        /// The place behind which these records begin.
        after: BeforeRecord,
        records: Vec<Came>,
    },
    /// A record in one of them names a restore whose signed record this device has not read.
    NoRecord { restore: RestoreEpoch },
}

enum Stretch {
    Here {
        from: BeforeRecord,
        records: Vec<Came>,
    },
    /// The log names the pack, and the storage does not have it, or has something else under its name.
    Gone { place: RecordPlace },
    /// See [`Older::NoRecord`].
    NoRecord { restore: RestoreEpoch },
    /// No record names a pack that ends here.
    NobodySays,
}

/// What came under the name of a pack.
enum Opened {
    Records(Vec<Came>),
    /// See [`Older::NoRecord`].
    NoRecord { restore: RestoreEpoch },
    /// Nothing came, or not the records that the log names, or one with a false signature.
    IsAnother,
}

/// Whether all records of an answer follow the ones that are here.
enum Took {
    All,
    Not(Followed),
}

fn after(number: RecordNumber) -> Result<RecordNumber, NoAnswer> {
    number.next().ok_or_else(|| NoAnswer::Odd(String::from("the log has its last possible number")))
}

/// What it means that the record with this number does not follow.
fn not_taken(why: NotInThisLog, number: RecordNumber) -> Result<Followed, NoAnswer> {
    let reached = match why {
        NotInThisLog::OtherLog => return Err(NoAnswer::Odd(why.to_string())),
        NotInThisLog::SetBack(back) => return Ok(Followed::SetBack(back)),
        NotInThisLog::ReadAnew => return Ok(Followed::ReadAnew),
        NotInThisLog::NotAfter { .. } | NotInThisLog::OtherHistory { .. } | NotInThisLog::RestoreOfFiles { .. } => Reached::Others { from: number },
        NotInThisLog::Missing { number } => Reached::LeftOut { at: number },
        NotInThisLog::RestoreNotRead { restore } => Reached::NoRecord { restore },
    };
    Ok(Followed::Reached(reached))
}
