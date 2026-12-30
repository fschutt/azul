//! The records of one log as this device has read them, and what each of them says.
//!
//! No place of the log is passed over without a word. A message that nobody here can read stays in its place, with the reason ([`Says`]). A place whose
//! author had seen other records before it says so too ([`Line::before`]).

use std::collections::BTreeMap;

use azlin_chain::Restores;
use azlin_known::Read;
use azlin_regbase::{FirstHad, LogName, Place, RecordNumber, RecordPlace, SignerId};
use azlin_seams::{DeviceId, Epoch, MemberId, RestoreEpoch, SpaceId, Stamp};
use azlin_sync_node::{
    BeforeFits, BeforeRecord, DeviceAuthor, LogId, Lost, NotInThisLog, NotSetBack, ReadLog, ReadUpTo, RecordAuthor, SetBack, SignedRecord, Stands as Stood, TidyUp, What, WhichLog,
};

use super::{
    judge::{judge, Judged, Wait, Why},
    known::Knows,
    text::{MessageId, NoWords, SealedFor, Stands, Words},
    way::Shown,
};

/// What a place of a log says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Says {
    /// A message that counts.
    Text {
        id: MessageId,
        /// When it was written, by the clock of its device, in seconds since 1970.
        at: u64,
        text: String,
    },
    /// The message of this earlier number once more. Its device sent it twice, because the answer of the storage got lost. Or a server shows an old record a
    /// second time, and then [`Trouble::ShownAgain`](super::Trouble::ShownAgain) says so.
    Twice { first: RecordNumber },
    /// It counts only right behind what its author had read, and somebody else was first.
    TooLate,
    /// A device has put older messages into a pack. It says nothing to a person.
    TidyUp,
    /// The key of the words is missing on this device. That is never "no text".
    KeyIsMissing { epoch: Epoch, why: NoKey },
    /// The key is there, and what its author has signed cannot be read.
    CannotBeRead(NoWords),
    /// It counts for nobody.
    DoesNotCount(Why),
    /// Nobody can say yet whether it counts.
    NotYet(Wait),
}

/// Why the key of a message is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoKey {
    /// It is on its way: another device of the space hands it on as soon as it is awake.
    OnItsWay,
    /// The space shows nobody what was written before he came in, or the member list has no such key.
    NeverHere,
}

/// Who wrote a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum By {
    Device { member: MemberId, device: DeviceId },
    /// Somebody who opened a link.
    Visitor,
    /// The servers.
    Servers,
}

/// A place of a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub place: RecordPlace,
    /// When the storage took it. A server says it, and nobody has signed it.
    pub taken: Stamp,
    pub by: By,
    pub says: Says,
    /// Whether its author had read the same records before it as this device. [`BeforeFits::NotReadYet`]: he had read older ones that the storage has lost, so
    /// nobody can compare them here.
    pub before: BeforeFits,
}

/// A record on its way into the lines: from a server, out of a pack, or from the disk.
pub(crate) struct Came {
    pub(crate) number: RecordNumber,
    pub(crate) taken: Stamp,
    pub(crate) record: SignedRecord,
    /// The key whose signature under the record this device has checked already.
    pub(crate) signed: Option<SignerId>,
    pub(crate) first_had: FirstHad,
}

impl From<Shown> for Came {
    fn from(Shown { number, time, record }: Shown) -> Came {
        Came { number, taken: time, record, signed: None, first_had: FirstHad::NotKnown }
    }
}

/// A record of the log. The signatures are gone once they are checked: they are longer than most messages.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) place: RecordPlace,
    pub(crate) taken: Stamp,
    pub(crate) record: SignedRecord,
    before: BeforeFits,
    pub(crate) stood: Stood,
    /// The key whose signature was checked.
    pub(crate) signed: Option<SignerId>,
    /// Since when this device has the record. By this it is found out one day that the author has invented a place in the lists.
    pub(crate) first_had: FirstHad,
    /// What was found out about it, as long as the member list does not go on.
    known: Option<Words>,
}

impl Row {
    pub(crate) fn author(&self) -> Option<&DeviceAuthor> {
        match &self.record.text().author {
            RecordAuthor::Device(author) => Some(author),
            RecordAuthor::Group | RecordAuthor::Visitor { .. } => None,
        }
    }

    /// The words of a message that its author wants to have in the log wherever that is, when they were opened.
    pub(crate) fn words_for_anywhere(&self) -> Option<&Words> {
        self.known.as_ref().filter(|words| words.stands == Stands::Anywhere)
    }

    /// The key was looked up by its name in the text of the record, and it signed this text. Neither changes, so the signatures are not needed again.
    fn drop_signatures(&mut self) {
        let short = SignedRecord::read(self.record.text_bytes(), Vec::new(), self.record.passkeys().to_vec());
        if let Ok(short) = short {
            self.record = short;
        }
    }
}

/// What a record says about older ones that lie in a pack.
pub(crate) fn tidies(record: &SignedRecord) -> Option<&TidyUp> {
    match &record.text().what {
        What::TidyUp(tidy) => Some(tidy),
        What::Message { .. } | What::Order(_) => None,
    }
}

/// A log as this device has read it.
#[derive(Clone)]
pub(crate) struct Lines {
    space: SpaceId,
    log: LogName,
    /// The place behind which the reading began.
    from: ReadUpTo,
    read: ReadLog,
    rows: Vec<Row>,
    /// The end of the member list by which [`Row::known`] was found out.
    judged_by: Option<Place>,
}

/// How far a log was read at one moment ([`Lines::go_back_to`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Had {
    rows: usize,
    up_to: ReadUpTo,
}

const fn id_of(space: SpaceId, log: LogName) -> LogId {
    LogId { space, log: WhichLog::Named { log } }
}

impl Lines {
    /// A log of which nothing was read. `from`: the place behind which the reading begins.
    pub(crate) fn new(space: SpaceId, log: LogName, from: ReadUpTo) -> Lines {
        Lines {
            space,
            log,
            from,
            read: ReadLog::after(id_of(space, log), from),
            rows: Vec::new(),
            judged_by: None,
        }
    }

    /// The same log, to be read from its first record on. What this device knows of a restore stays, so no server can show a record again that went with it.
    pub(crate) fn anew(&self) -> Lines {
        Lines::new(self.space, self.log, ReadUpTo { place: BeforeRecord::First, ..self.read.up_to() })
    }

    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The place behind which the reading began.
    pub(crate) const fn begin(&self) -> BeforeRecord {
        self.from.place
    }

    /// How far the log was read, and the restore that it came through.
    pub(crate) fn up_to(&self) -> ReadUpTo {
        self.read.up_to()
    }

    /// How many records from the first one on are the same in both.
    pub(crate) fn same_as(&self, other: &Lines) -> usize {
        let pairs = self.rows.iter().zip(&other.rows);
        if self.begin() == other.begin() {
            pairs.take_while(|(one, other)| one.place == other.place).count()
        } else {
            0
        }
    }

    /// The last place that was read.
    pub(crate) fn end(&self) -> Option<RecordPlace> {
        self.read.end()
    }

    /// What the next record of this device says about those before it.
    pub(crate) fn before(&self) -> BeforeRecord {
        self.read.before()
    }

    /// Takes the next record of the log.
    ///
    /// # Errors
    ///
    /// It does not come next: see [`NotInThisLog`]. Then nothing was taken.
    pub(crate) fn take(&mut self, came: Came, restores: &Restores) -> Result<(), NotInThisLog> {
        let Came { number, taken, record, signed, first_had } = came;
        let read = self.read.take(number, &record, restores)?;
        self.rows.push(Row {
            place: read.place,
            taken,
            record,
            before: read.before,
            stood: read.stands,
            signed,
            first_had,
            known: None,
        });
        Ok(())
    }

    pub(crate) fn had(&self) -> Had {
        Had { rows: self.rows.len(), up_to: self.read.up_to() }
    }

    /// Forgets what was read since `had`: the server that has shown it cannot be believed, and another one is asked. What was here before stays.
    pub(crate) fn go_back_to(&mut self, had: Had, restores: &Restores) {
        if self.had() == had {
            return;
        }
        let mut read = ReadLog::after(id_of(self.space, self.log), self.from);
        for row in self.rows.iter().take(had.rows) {
            // It was taken once, so it is taken again.
            if read.take(row.place.number, &row.record, restores).is_err() {
                return;
            }
        }
        // drop: an error says that there was no restore behind the last record, and then there is nothing to say again
        drop(read.resume(had.up_to));
        self.rows.truncate(had.rows);
        self.read = read;
    }

    /// The disk says that the log came through this restore, and no record behind it says that.
    pub(crate) fn comes_after(&mut self, restore: RestoreEpoch, since: u32) {
        let up_to = self.read.up_to();
        if restore > up_to.restore {
            // drop: the place is the one of these lines and the restore is a later one, so it is taken
            drop(self.read.resume(ReadUpTo { place: up_to.place, restore, since }));
        }
    }

    /// How far the log goes back when it ends with `end` now, by the signed table with the ends of the logs.
    ///
    /// # Errors
    ///
    /// See [`NotSetBack`].
    pub(crate) fn ends_at(&self, end: BeforeRecord, restores: &Restores) -> Result<SetBack, NotSetBack> {
        self.read.ends_at(end, restores)
    }

    /// Goes back to the last record that a signed restore has left. The answer names the ones that are gone.
    ///
    /// # Errors
    ///
    /// `back` was made for another log. Then everything is as before.
    pub(crate) fn set_back(&mut self, back: SetBack) -> Result<Lost, NotSetBack> {
        let lost = self.read.set_back(back)?;
        if let Some(first) = lost.places.first() {
            self.rows.retain(|row| row.place.number < first.number);
        }
        Ok(lost)
    }

    /// Notes since when this device has the records that are new.
    pub(crate) fn have_come(&mut self, now: FirstHad) {
        let new = self.rows.iter_mut().filter(|row| row.first_had == FirstHad::NotKnown);
        new.for_each(|row| row.first_had = now);
    }

    /// The place with this number.
    pub(crate) fn place(&self, number: RecordNumber) -> Option<RecordPlace> {
        self.index(number).and_then(|index| self.rows.get(index)).map(|row| row.place)
    }

    pub(crate) fn row(&self, number: RecordNumber) -> Option<&Row> {
        self.index(number).and_then(|index| self.rows.get(index))
    }

    fn index(&self, number: RecordNumber) -> Option<usize> {
        self.rows.binary_search_by_key(&number, |row| row.place.number).ok()
    }

    /// What every place says, in their order. The log was read to its end before.
    ///
    /// All of them are looked at each time, because a later place can depend on an earlier one: a message that was sent twice is shown at its first place.
    /// The words of a message that counts are opened once, and its signatures are dropped once they are checked.
    pub(crate) fn say(&mut self, knows: &dyn Knows) -> Vec<Line> {
        let list = knows.list_ends();
        if self.judged_by != list {
            for row in &mut self.rows {
                row.known = None;
            }
            self.judged_by = list;
        }
        let (space, log, read) = (self.space, self.log, &self.read);
        let mut first: BTreeMap<(DeviceId, MessageId), RecordNumber> = BTreeMap::new();
        let mut last = self.from.place;
        let mut lines = Vec::with_capacity(self.rows.len());
        for row in &mut self.rows {
            let number = row.place.number;
            let before = row.record.text().before;
            let was_signed = row.signed;
            let stood = row.stood;
            let says = match (stood, open(row, (space, log), read, knows)) {
                (Stood::Again { first }, _) => Says::Twice { first },
                // The older records are gone for good, so nobody can wait until they were compared. [`Line::before`] says it.
                (Stood::First | Stood::NotCheckedYet, Err(says)) => says,
                (Stood::First | Stood::NotCheckedYet, Ok((device, words))) => match (words.stands, first.get(&(device, words.id))) {
                    (Stands::RightBehind, _) if before != last => Says::TooLate,
                    (Stands::Anywhere | Stands::RightBehind, Some(first)) => Says::Twice { first: *first },
                    (Stands::Anywhere | Stands::RightBehind, None) => {
                        first.insert((device, words.id), number);
                        Says::Text { id: words.id, at: words.at, text: words.text.clone() }
                    }
                },
            };
            if row.signed != was_signed {
                row.drop_signatures();
            }
            last = BeforeRecord::At { place: row.place };
            let by = match &row.record.text().author {
                RecordAuthor::Device(author) => By::Device { member: author.member, device: author.device },
                RecordAuthor::Visitor { .. } => By::Visitor,
                RecordAuthor::Group => By::Servers,
            };
            lines.push(Line { place: row.place, taken: row.taken, by, says, before: row.before });
        }
        lines
    }
}

/// The device and the words of a record that counts, or what its place says instead.
fn open<'a>(row: &'a mut Row, (space, log): (SpaceId, LogName), read: &ReadLog, knows: &dyn Knows) -> Result<(DeviceId, &'a Words), Says> {
    let author = match judge(row, &log, read, knows) {
        Judged::Counts(author) => author,
        Judged::Not(why) => return Err(Says::DoesNotCount(why)),
        Judged::NotYet(wait) => return Err(Says::NotYet(wait)),
    };
    let text = row.record.text();
    let sealed = match &text.what {
        What::Message { sealed } => sealed,
        // An order stands only in the log of orders, and no record with one can be made for another log.
        What::TidyUp(_) | What::Order(_) => return Err(Says::TidyUp),
    };
    let words = match row.known.take() {
        Some(words) => words,
        None => {
            let epoch = author.key_epoch;
            let key = match knows.key(epoch) {
                Read::Known(key) => key,
                Read::NotThere => return Err(Says::KeyIsMissing { epoch, why: NoKey::NeverHere }),
                Read::NotKnown(_) => return Err(Says::KeyIsMissing { epoch, why: NoKey::OnItsWay }),
            };
            let place = SealedFor { space, log, member: author.member, device: author.device };
            Words::open(sealed, &key, &place).map_err(Says::CannotBeRead)?
        }
    };
    Ok((author.device, row.known.insert(words)))
}

/// The newest number that another device than `own` has read, by its own signature. A message of `own` up to there has arrived: until then nobody but the
/// storage has said that it is there, and a server can hold a message back.
pub(crate) fn heard(lines: &[Line], rows: &[Row], own: &DeviceId) -> Option<RecordNumber> {
    let mut read = None;
    for (line, row) in lines.iter().zip(rows) {
        let is_signed_by_another = match line.says {
            Says::Text { .. } | Says::Twice { .. } | Says::TooLate | Says::TidyUp | Says::KeyIsMissing { .. } | Says::CannotBeRead(_) => row.author().is_some_and(|by| by.device != *own),
            Says::DoesNotCount(_) | Says::NotYet(_) => false,
        };
        match row.record.text().before {
            BeforeRecord::At { place } if is_signed_by_another && line.before == BeforeFits::Same => read = read.max(Some(place.number)),
            BeforeRecord::At { .. } | BeforeRecord::First => {}
        }
    }
    read
}

#[cfg(test)]
#[path = "lines_test.rs"]
mod tests;
