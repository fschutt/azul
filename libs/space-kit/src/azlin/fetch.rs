//! Reads on in a log, from the last record that this device has to the end, also through the part that lies in packs.
//!
//! The next question names the last record that is here already. When the server shows other bytes under that number, or nothing, this device was shown
//! another log before, or it is shown one now ([`Followed::Others`]). What to do about that is decided in [`super::log`].
//!
//! **Packs.** A device puts the older records of a long log into a pack and says so with a record of the log ([`TidyUp`]). The storage answers a question for
//! one of them with "they lie in packs up to 4,000". So the records from 4,001 on are read first, and the one that names the pack is among them. Its pack has a
//! record that names the pack before it, and so on. Each pack is compared with the running hash that its record names, and with the records that this device has.

use azlin_regbase::{LogName, RecordNumber, RecordPlace};
use azlin_seams::SpaceId;
use azlin_sync_node::{read_pack, BeforeRecord, TidyUp};
use azlin_wire::verbs::Rest;

use super::{
    lines::{tidies, Lines},
    way::{NoAnswer, Part, Shown, Way},
};

/// So often a device tidies up the log at the very moment in which this one reads it.
const MOVED_MOST: usize = 5;

/// How the reading ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Followed {
    /// The log was read as far as the server has it.
    ToTheEnd,
    /// The server does not show the last record that this device has, and no other one in its place. It can be one that is behind the others.
    Behind,
    /// From this number on the server shows other records than the ones that this device has.
    Others { from: RecordNumber },
    /// The records up to this one lie in a pack that the storage does not have, and the ones behind them do not follow what this device has.
    NoPack { through: RecordNumber },
}

/// Whether a record that a server shows is here already.
enum Beside {
    Same,
    New,
    Other,
}

/// Where a log lies.
#[derive(Clone, Copy)]
pub(super) struct Of<'a> {
    pub(super) way: &'a dyn Way,
    pub(super) space: SpaceId,
    pub(super) log: LogName,
}

impl Of<'_> {
    /// Reads on to the end. What was read before an error stays.
    pub(super) fn follow(&self, lines: &mut Lines) -> Result<Followed, NoAnswer> {
        let mut is_compared = false;
        let mut moved = 0;
        loop {
            let from = match lines.end() {
                None => RecordNumber::FIRST,
                Some(end) if is_compared => after(end.number)?,
                Some(end) => end.number,
            };
            match self.way.records(self.space, self.log, from)? {
                Part::Records { records, rest } => {
                    let known = lines.row(from).map(|row| row.place.number);
                    if records.is_empty() && known.is_some() {
                        return Ok(Followed::Behind);
                    }
                    if known.is_some() && records.first().map(|first| first.number) != known {
                        return Ok(Followed::Others { from });
                    }
                    if let Some(from) = take(lines, records)? {
                        return Ok(Followed::Others { from });
                    }
                    is_compared = true;
                    match rest {
                        Rest::End => return Ok(Followed::ToTheEnd),
                        Rest::More => {}
                    }
                }
                Part::InPacks { through } if lines.end().is_some_and(|end| end.number >= through) && !is_compared => is_compared = true,
                Part::InPacks { through } => {
                    moved += 1;
                    if moved > MOVED_MOST {
                        return Err(NoAnswer::Odd(String::from("the records of the log do not come to an end")));
                    }
                    let Behind::Records(tail) = self.behind(through)? else {
                        continue;
                    };
                    let known = lines.end().map(|end| end.number);
                    let older = self.older(known, through, &tail)?;
                    match older.after {
                        BeforeRecord::At { place } if known.is_none_or(|known| known < place.number) => {
                            if !lines.rows().is_empty() {
                                return Ok(Followed::NoPack { through: place.number });
                            }
                            // A new device: it begins behind what is gone, and says so.
                            *lines = Lines::new(self.space, self.log, older.after);
                        }
                        BeforeRecord::At { .. } | BeforeRecord::First => {}
                    }
                    for records in [older.records, tail] {
                        if let Some(from) = take(lines, records)? {
                            return Ok(Followed::Others { from });
                        }
                    }
                    return Ok(Followed::ToTheEnd);
                }
            }
        }
    }

    /// All records behind this one.
    fn behind(&self, through: RecordNumber) -> Result<Behind, NoAnswer> {
        let mut tail: Vec<Shown> = Vec::new();
        let mut from = after(through)?;
        loop {
            match self.way.records(self.space, self.log, from)? {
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
        let mut stretches: Vec<Vec<Shown>> = Vec::new();
        let (mut through, mut wanted) = (through, None);
        let after = loop {
            let (place, stretch) = match self.stretch(through, wanted, &words)? {
                Stretch::Here { from, records } => (from, records),
                Stretch::Gone { place } => break BeforeRecord::At { place },
                Stretch::NobodySays => {
                    let place = wanted.ok_or_else(|| NoAnswer::Odd(format!("the records up to {through} lie in packs, and no record says in which ones")))?;
                    break BeforeRecord::At { place };
                }
            };
            words.extend(stretch.iter().filter_map(|shown| tidies(&shown.record)).copied());
            stretches.push(stretch);
            match place {
                BeforeRecord::At { place } if known.is_none_or(|known| known < place.number) => (through, wanted) = (place.number, Some(place)),
                BeforeRecord::At { .. } | BeforeRecord::First => break place,
            }
        };
        stretches.reverse();
        Ok(Older { after, records: stretches.into_iter().flatten().collect() })
    }

    /// The pack that ends with this record. More than one record can name such a pack, for example when a longer one took its place.
    fn stretch(&self, through: RecordNumber, wanted: Option<RecordPlace>, words: &[TidyUp]) -> Result<Stretch, NoAnswer> {
        let mut gone = Stretch::NobodySays;
        let is_named = |tidy: &&TidyUp| tidy.through.number == through && wanted.is_none_or(|place| place == tidy.through);
        for tidy in words.iter().rev().filter(is_named) {
            let records = self.way.pack(self.space, tidy.pack)?.and_then(|bytes| read_pack(tidy.from, &bytes).ok());
            let records = records.filter(|records| tidy.check(records.iter().map(|row| row.record.text_bytes())).is_ok());
            match records {
                Some(records) => {
                    let shown = |row: azlin_sync_node::LoggedRecord| Shown { number: row.seq, time: row.at, record: row.record };
                    return Ok(Stretch::Here { from: tidy.from, records: records.into_iter().map(shown).collect() });
                }
                None => gone = Stretch::Gone { place: tidy.through },
            }
        }
        Ok(gone)
    }
}

/// The records behind the packs.
enum Behind {
    Records(Vec<Shown>),
    /// More of them went into a pack in the meantime.
    MovedOn,
}

/// What the packs have.
struct Older {
    /// The place behind which these records begin.
    after: BeforeRecord,
    records: Vec<Shown>,
}

enum Stretch {
    Here {
        from: BeforeRecord,
        records: Vec<Shown>,
    },
    /// The log names the pack, and the storage does not have it, or has something else under its name.
    Gone { place: RecordPlace },
    /// No record names a pack that ends here.
    NobodySays,
}

fn after(number: RecordNumber) -> Result<RecordNumber, NoAnswer> {
    number.next().ok_or_else(|| NoAnswer::Odd(String::from("the log has its last possible number")))
}

/// Takes the records that are not here yet, and compares the others. The number of the first one that is another one here is the answer, and nothing behind it
/// was taken.
fn take(lines: &mut Lines, records: Vec<Shown>) -> Result<Option<RecordNumber>, NoAnswer> {
    for Shown { number, time, record } in records {
        let beside = match (lines.row(number), lines.end()) {
            (Some(row), _) if row.record.text_bytes() == record.text_bytes() => Beside::Same,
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
            Beside::Other => return Ok(Some(number)),
            Beside::New => lines.take(number, time, record, None).map_err(|why| NoAnswer::Odd(why.to_string()))?,
        }
    }
    Ok(None)
}
