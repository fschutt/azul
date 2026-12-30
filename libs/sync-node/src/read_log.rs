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
//! next record has the place 91, and its number names the restore ([`RecordNumber`]). The laptop reads the signed record of
//! this restore, goes back to 90 ([`ReadLog::set_back`]) and says "10 messages after 14:02 were lost with the restore of
//! Friday". Without a signed record nothing goes back.
//!
//! **Which messages are still there.** The signed record of a restore names the restore before its copy. An example:
//! restore 1 of Friday goes back to 90, and Bob reads the new 91. On Saturday somebody finds a better copy, which was made
//! before restore 1 and ends with 95. After this restore 2 the next number has the place 96. Restore 1 does not lie on the
//! way from restore 2 back to the begin, so Bob's 91 is gone. His last message that can still be there is 90, and from
//! there he reads the old 91 to 95 and then 96.
//!
//! **After an alarm.** A server that lied once can have moved the numbers here, so that the true log of another server
//! does not fit any more. The device never goes on with a [`ReadLog`] that an alarm has hit. It asks another server and
//! reads the log anew with [`ReadLog::new`], beside the old one, and shows the person where the two differ. So nobody is
//! stuck with what one server said.

use std::collections::BTreeMap;

use azlin_cbor::Value;
use azlin_chain::{ChainId, Restores, RowName, VerifiedRestore};
use azlin_regbase::written::{fields, group};
use azlin_regbase::{NotRead, RecordNumber, RecordPlace, Written};
use azlin_seams::{mutant, Hash48, RestoreEpoch};

use crate::log::{LogId, LoggedRecord};
use crate::pack::NoRecordPack;
use crate::record::{BeforeRecord, SignedRecord, TidyUp};

/// How far a device has read a log. It keeps this value and goes on from it when the program is started again.
///
/// It is more than the last place. An example: the log was set back from 100 to 90, and the program ends before the next
/// record comes. If the device knew only "90", a server could show it the lost 91 again.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: the client, which keeps it; `ReadLog::up_to`, `ReadLog::after`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReadUpTo {
    /// The last place that was read.
    pub place: BeforeRecord,
    /// The newest restore that the log came through, as far as the device knows it.
    pub restore: RestoreEpoch,
    /// The first place that was written after this restore. A record with this place or a later one, and with an earlier
    /// restore in its number, was lost.
    pub since: u32,
}

impl ReadUpTo {
    /// Nothing was read yet.
    pub const BEGIN: ReadUpTo = ReadUpTo {
        place: BeforeRecord::First,
        restore: RestoreEpoch::ZERO,
        since: 1,
    };

    /// Everything up to this place, of which the device knows nothing more: for example the end of a pack.
    #[must_use]
    pub const fn at(place: RecordPlace) -> ReadUpTo {
        ReadUpTo {
            place: BeforeRecord::At { place },
            restore: place.number.restore(),
            since: place.number.place(),
        }
    }
}

/// The form in which a device keeps it. Nobody signs it or sends it.
impl Written for ReadUpTo {
    fn to_value(&self) -> Value {
        group([
            self.place.to_value(),
            self.restore.to_value(),
            Value::Uint(u64::from(self.since)),
        ])
    }

    fn from_value(value: &Value) -> Result<ReadUpTo, NotRead> {
        let [place, restore, since] = fields(value)?;
        let since = since.as_uint().ok_or(NotRead::OtherKind)?;
        Ok(ReadUpTo {
            place: Written::from_value(place)?,
            restore: Written::from_value(restore)?,
            since: u32::try_from(since).map_err(|_| NotRead::OverLimit)?,
        })
    }
}

/// The places of one log that a device has read, in their order.
///
/// After an alarm the device begins a new one with the answers of another server, and keeps this one only to compare the
/// two.
///
/// Implements planning/architecture.md section 5.13 (append logs).
///
/// Caller: the client that reads a conversation, comments or the log of orders.
#[derive(Clone, Debug)]
pub struct ReadLog {
    id: LogId,
    /// By their place in the log. In one history no two records have the same one.
    places: BTreeMap<u32, RecordPlace>,
    /// Where each text stood first, by its hash.
    texts: BTreeMap<Hash48, RecordNumber>,
    /// Where the reading began.
    begin: BeforeRecord,
    /// The newest restore of the whole storage that is accounted for here.
    restore: RestoreEpoch,
    /// The first place that was written after it.
    since: u32,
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

/// A record that came out of a pack, and what [`ReadLog::take`] says about it.
///
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: `ReadLog::take_pack`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackedRecord {
    /// The record.
    pub logged: LoggedRecord,
    /// Its place among the others.
    pub read: ReadRecord,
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
    /// He names a place that this device was not shown: one that does not come before his own record.
    NotShownHere,
    /// The place lies before the one at which this device began to read.
    NotReadYet,
    /// The place went with a restore. Example: Bob's old phone says "read up to 100", and the copy ended with 90. His new
    /// phone has never seen the lost ten. It knows by the number that they were written before the restore, and that
    /// the restore did not bring them back.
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
    /// Its place does not come after the last one. The server shows two records with one number, or one of
    /// them twice.
    #[error("record {number} does not come after the record {last}")]
    NotAfter {
        /// The number that the server gives it.
        number: RecordNumber,
        /// The number of the last record that was read.
        last: RecordNumber,
    },
    /// There is a record before it that the server does not show. The places of a log have no gap, so this is an alarm.
    #[error("the server shows the record {number}, and not the one before it")]
    Missing {
        /// The number that the server gives it.
        number: RecordNumber,
    },
    /// It was written before a restore that this log has come through, and that restore did not bring it back. Or the server
    /// says now that the copy ended somewhere else than it said before. Both are an alarm.
    #[error("the record {number} is none of the history that the log has since its last restore")]
    OtherHistory {
        /// The number that the server gives it.
        number: RecordNumber,
    },
    /// The device asks for the signed record of this restore, with the row of this space, and takes the record again. When the
    /// server does not have it, that is an alarm: it invents a restore to hide the records that it leaves out.
    #[error("the signed record of the restore {restore} was not read here")]
    RestoreNotRead {
        /// The restore. The number names it, or the signed record of a later one does.
        restore: RestoreEpoch,
    },
    /// The number names a restore that set back the files of one space. No log goes back by it, so the server lies.
    #[error("the restore {restore} set back the files of a space, and no log")]
    RestoreOfFiles {
        /// The restore.
        restore: RestoreEpoch,
    },
    /// The storage came back from a copy, and what was read here last is not in it. The device calls
    /// [`ReadLog::set_back`], says what was lost, and reads on from [`ReadLog::ask_from`].
    #[error("the log was set back by a restore, to an earlier record than the last one read here")]
    SetBack(SetBack),
    /// The copy ended before the place at which this device began to read. It reads the log from its first record on.
    #[error("the log was set back by a restore, to before the place where the reading began")]
    ReadAnew,
}

/// How far a restore sets this log back. Only [`ReadLog::take`] and [`ReadLog::ends_at`] make one, after the signed record of
/// the restore was looked at.
///
/// Implements planning/architecture.md section 5.13 (the only way back is a restore).
///
/// Caller: `ReadLog::set_back`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetBack {
    to: BeforeRecord,
    restore: RestoreEpoch,
    since: u32,
}

impl SetBack {
    /// The last place that was read here and is still there.
    pub fn to(&self) -> BeforeRecord {
        self.to
    }

    /// The restore that did it.
    pub fn restore(&self) -> RestoreEpoch {
        self.restore
    }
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
    /// The places of the records, in their order.
    pub places: Vec<RecordPlace>,
}

/// Why a log is not set back.
///
/// Implements planning/architecture.md section 5.13 (the only way back is a restore).
///
/// Caller: `ReadLog::ends_at`, `ReadLog::set_back`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotSetBack {
    /// There was no restore of the whole storage since the last one that is accounted for here, or the newest one did not
    /// bring back this end. A server that shows fewer records than before hides some.
    #[error("no signed restore says that the log ends there")]
    NoRestore,
    /// The log has records from after a restore that is not accounted for here. The device reads on, and
    /// [`ReadLog::take`] says how far the log goes back.
    #[error("there are records from after the restore, which say how far the log goes back")]
    ReadOn,
    /// Another record stood at this place here, or none.
    #[error("the place to which the log goes back is none of those that were read here")]
    NotRead,
    /// What [`ReadLog::take`] says of a restore too: its signed record was not read, or the reading began behind the end.
    #[error("{0}")]
    Record(#[from] NotInThisLog),
}

/// Why the records of a pack are not taken. Nothing was taken.
///
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: `ReadLog::take_pack`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PackNotTaken {
    /// It is not the pack that the word about it names, or it cannot be read.
    #[error("{0}")]
    Pack(#[from] NoRecordPack),
    /// Nobody has signed this record who may stand in it as the author.
    #[error("the record {0} in the pack is not signed by its author")]
    NotSigned(RecordNumber),
    /// One of its records does not follow what was read here.
    #[error("{0}")]
    Record(#[from] NotInThisLog),
}

impl ReadLog {
    /// Reads a log from its first record on.
    pub fn new(id: LogId) -> ReadLog {
        ReadLog::after(id, ReadUpTo::BEGIN)
    }

    /// Reads on from where the device stopped ([`ReadLog::up_to`]), or from the end of a pack ([`ReadUpTo::at`]).
    pub fn after(id: LogId, from: ReadUpTo) -> ReadLog {
        let places = match from.place {
            BeforeRecord::First => BTreeMap::new(),
            BeforeRecord::At { place } => BTreeMap::from([(place.number.place(), place)]),
        };
        ReadLog {
            id,
            places,
            texts: BTreeMap::new(),
            begin: from.place,
            restore: from.restore,
            since: from.since,
        }
    }

    /// For a device that keeps the records too: it takes them again from its own disk, and then says how far it had come.
    /// The records do not say that the log was set back after the last of them.
    ///
    /// # Errors
    ///
    /// [`NotSetBack::NotRead`], when the records end at another place than `kept`, or after a later restore. Then
    /// everything is as before.
    pub fn resume(&mut self, kept: ReadUpTo) -> Result<(), NotSetBack> {
        if self.before() != kept.place || self.restore > kept.restore {
            return Err(NotSetBack::NotRead);
        }
        self.restore = kept.restore;
        self.since = kept.since;
        Ok(())
    }

    /// Takes the next record. The server says the number, and the running hash is computed here. Whether the author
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
        self.comes_next(number, restores)?;
        // First of all: the author of this very record may name a place that went with the restore.
        if number.restore() > self.restore {
            self.restore = number.restore();
            self.since = number.place();
        }
        let before = self.fits(record.text().before);
        let text = record.hash_for_a_person();
        let stands = self.stands(&text, record.text().before);
        let running = record.running(&self.end().map_or(Hash48::ZERO, |last| last.running));
        let place = RecordPlace { number, running };
        self.places.insert(number.place(), place);
        self.texts.entry(text).or_insert(number);
        Ok(ReadRecord {
            place,
            before,
            stands,
        })
    }

    /// Takes the records of a pack that do not stand here yet. `tidy` is the record that names the pack. `is_signed` says
    /// of each one whether its author signed it, as [`SignedRecord::check_device`] and its neighbours do.
    ///
    /// The records that were read here before are compared with the ones in the pack. What lies before the begin of the
    /// reading is passed over; whoever wants to see it begins a new [`ReadLog`] there.
    ///
    /// # Errors
    ///
    /// [`PackNotTaken`]. After [`NotInThisLog::SetBack`] the device sets the log back and takes the same pack again.
    pub fn take_pack(
        &mut self,
        tidy: &TidyUp,
        pack: &[u8],
        is_signed: &dyn Fn(&LoggedRecord) -> bool,
        restores: &Restores,
    ) -> Result<Vec<PackedRecord>, PackNotTaken> {
        let begin = match self.begin {
            BeforeRecord::First => 0,
            BeforeRecord::At { place } => place.number.place(),
        };
        let mut on = self.clone();
        let mut taken = Vec::new();
        for logged in tidy.open(self.id, pack)? {
            let place = logged.place();
            let at = place.number.place();
            if at < begin || on.places.get(&at) == Some(&place) {
                continue;
            }
            if !is_signed(&logged) && !mutant!("sync_pack_unsigned_record_taken") {
                return Err(PackNotTaken::NotSigned(place.number));
            }
            let read = on.take(place.number, &logged.record, restores)?;
            taken.push(PackedRecord { logged, read });
        }
        *self = on;
        Ok(taken)
    }

    /// Whether a record with this number comes next.
    fn comes_next(&self, number: RecordNumber, restores: &Restores) -> Result<(), NotInThisLog> {
        if number.restore() > self.restore {
            let to = self.last_that_survived(number, restores)?;
            if to != self.before() {
                return Err(NotInThisLog::SetBack(SetBack {
                    to,
                    restore: number.restore(),
                    since: number.place(),
                }));
            }
        } else if !self.is_of_this_history(number, restores)?
            && !mutant!("sync_read_lost_record_comes_back")
        {
            return Err(NotInThisLog::OtherHistory { number });
        }
        let last = self.end().map(|last| last.number);
        match (last, number.place()) {
            (None, 1) => Ok(()),
            (Some(last), place) if last.place().checked_add(1) == Some(place) => Ok(()),
            (Some(last), place) if place <= last.place() => {
                Err(NotInThisLog::NotAfter { number, last })
            }
            (Some(_) | None, _) if mutant!("sync_read_gap_accepted") => Ok(()),
            (Some(_) | None, _) => Err(NotInThisLog::Missing { number }),
        }
    }

    /// The last place read here that lies before `number` and in the history of the restore that `number` names. The
    /// restore is a later one than those that are accounted for.
    fn last_that_survived(
        &self,
        number: RecordNumber,
        restores: &Restores,
    ) -> Result<BeforeRecord, NotInThisLog> {
        let (list, restore) = (self.list(), number.restore());
        if mutant!("sync_read_jump_without_a_restore") {
            return Ok(self.before());
        }
        if restores.is_about_another(&list, restore) {
            return Err(NotInThisLog::RestoreOfFiles { restore });
        }
        if !restores.is_about(&list, restore) {
            return Err(NotInThisLog::RestoreNotRead { restore });
        }
        for place in self.places.range(..number.place()).rev().map(|(_, it)| *it) {
            if restores
                .goes_on_from(&list, restore, place.number.restore())
                .map_err(|restore| NotInThisLog::RestoreNotRead { restore })?
            {
                return Ok(BeforeRecord::At { place });
            }
        }
        match self.begin {
            BeforeRecord::First => Ok(BeforeRecord::First),
            BeforeRecord::At { .. } => Err(NotInThisLog::ReadAnew),
        }
    }

    /// Whether a record with this number belongs to the history of the last restore that is accounted for: it was written
    /// after it, or the copy had it already.
    fn is_of_this_history(
        &self,
        number: RecordNumber,
        restores: &Restores,
    ) -> Result<bool, NotInThisLog> {
        if number.restore() == self.restore {
            return Ok(number.place() >= self.since);
        }
        let last = self.end().map(|last| last.number.restore());
        if number.place() >= self.since || Some(number.restore()) < last {
            return Ok(false);
        }
        restores
            .goes_on_from(&self.list(), self.restore, number.restore())
            .map_err(|restore| NotInThisLog::RestoreNotRead { restore })
    }

    /// The row of a restore record that says from which history the copy of this space was. The logs have no rows of their
    /// own. They are set back together with the member list of the space.
    fn list(&self) -> RowName {
        RowName::Chain(ChainId::space(self.id.space))
    }

    /// How far the log goes back when it ends with `end` now. The signed table with the ends of the logs says so, when nobody
    /// has written since the last restore.
    ///
    /// Example: the copy ended with 90, and this device has read 100. It goes back to 90. Or it was a better copy, which
    /// ended with 95, and the device has read 90 and then a 91 that was written after an earlier restore. It goes back to
    /// 90 as well, and then reads five more.
    ///
    /// # Errors
    ///
    /// [`NotSetBack`].
    pub fn ends_at(&self, end: BeforeRecord, restores: &Restores) -> Result<SetBack, NotSetBack> {
        let newest = restores.of_the_storage().next_back();
        let restore = newest.map_or(RestoreEpoch::ZERO, VerifiedRestore::epoch);
        if restore <= self.restore && !mutant!("sync_set_back_without_a_restore") {
            return Err(NotSetBack::NoRestore);
        }
        let last = match end {
            BeforeRecord::First => 0,
            BeforeRecord::At { place } => {
                let number = place.number;
                if number.restore() > self.restore {
                    return Err(NotSetBack::ReadOn);
                }
                let is_there = restores
                    .goes_on_from(&self.list(), restore, number.restore())
                    .map_err(|restore| NotInThisLog::RestoreNotRead { restore })?;
                if !is_there {
                    return Err(NotSetBack::NoRestore);
                }
                let here = self.places.get(&number.place());
                if here.is_some_and(|here| here.number == number && *here != place) {
                    return Err(NotSetBack::NotRead);
                }
                number.place()
            }
        };
        // The record that would come next.
        let since = last.saturating_add(1);
        let next = RecordNumber::at(restore, since).ok_or(NotSetBack::NoRestore)?;
        Ok(SetBack {
            to: self.last_that_survived(next, restores)?,
            restore,
            since,
        })
    }

    /// Sets the log back to the last record that survived, and says what was lost. Then the device reads on from
    /// [`ReadLog::ask_from`].
    ///
    /// # Errors
    ///
    /// [`NotSetBack`], when `back` was made for another log or before the last call. Then everything is as before.
    pub fn set_back(&mut self, back: SetBack) -> Result<Lost, NotSetBack> {
        let SetBack { to, restore, since } = back;
        if restore <= self.restore && !mutant!("sync_set_back_without_a_restore") {
            return Err(NotSetBack::NoRestore);
        }
        if !self.stands_here(to) {
            return Err(NotSetBack::NotRead);
        }
        let last = match to {
            BeforeRecord::First => 0,
            BeforeRecord::At { place } => place.number.place(),
        };
        let gone = match last.checked_add(1) {
            Some(first) => self.places.split_off(&first),
            None => BTreeMap::new(),
        };
        // Whoever sends one of the lost messages again writes a new one.
        if !mutant!("sync_set_back_remembers_the_texts") {
            self.texts.retain(|_, number| number.place() <= last);
        }
        self.restore = restore;
        self.since = since;
        Ok(Lost {
            restore,
            places: gone.into_values().collect(),
        })
    }

    /// Whether this place was read here, or the log was read from its first record on.
    fn stands_here(&self, to: BeforeRecord) -> bool {
        match to {
            BeforeRecord::First => self.begin == BeforeRecord::First,
            BeforeRecord::At { place } => self.places.get(&place.number.place()) == Some(&place),
        }
    }

    /// How far the log was read. The device keeps this value, and [`ReadLog::after`] goes on from it.
    pub fn up_to(&self) -> ReadUpTo {
        ReadUpTo {
            place: self.before(),
            restore: self.restore,
            since: self.since,
        }
    }

    /// The last place that was read. The next record of this device names it.
    pub fn end(&self) -> Option<RecordPlace> {
        self.places.last_key_value().map(|(_, place)| *place)
    }

    /// The number from which the device asks the server on. The numbers of a log rise, so the answer begins with the next
    /// record, whatever restores there were. `None` when the log has used every place.
    pub fn ask_from(&self) -> Option<RecordNumber> {
        match self.end() {
            Some(last) => last.number.next(),
            None => Some(RecordNumber::FIRST),
        }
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
                place.number.place() >= begin.number.place()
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
        let (at, here) = (place.number.place(), self.places.get(&place.number.place()));
        if let Some(here) = here.filter(|here| here.number == place.number) {
            return if here.running == place.running || mutant!("sync_read_other_records_unnoticed")
            {
                BeforeFits::Same
            } else {
                BeforeFits::OtherRecords
            };
        }
        // Another record has this place now, or the restore ended the history in which it was written before there.
        let is_gone = here.is_some() || at >= self.since;
        if place.number.restore() < self.restore
            && is_gone
            && !mutant!("sync_read_lost_mark_is_a_lie")
        {
            return BeforeFits::LostWithRestore;
        }
        match self.begin {
            BeforeRecord::At { place: begin } if at < begin.number.place() => {
                BeforeFits::NotReadYet
            }
            BeforeRecord::At { .. } | BeforeRecord::First => BeforeFits::NotShownHere,
        }
    }
}
