//! The logs of a space: the place of a new record, and the pack that takes the place of old ones.
//!
//! A record gets the next number of its log, and a running hash over everything before it. Its author names the last place that he had read, and
//! the registry looks whether the log has it. So a record that was written in one log, or before a copy of the storage was brought back, stands in
//! no other.
//!
//! A log grows with every message, and all logs of an account together have room for [`LOG_CAP`]. A device makes room:
//!
//! ```text
//!  records 1 to 5,000 are in the registry
//!    a laptop puts them into a pack, sends it, and says "pack p has 1 to 5,000"
//!    the server opens the pack and sums the records up; the registry sums its own ones up
//!      the same sum     -> 1 to 5,000 are read out of the pack from now on, and leave the registry after some weeks
//!      another one      -> refused: a message is missing in the pack, was changed, or got another signature
//! ```

use azlin_content::pack::{pack_id, pack_name};
use azlin_content::PackName;
use azlin_regbase::{AccountId, Again, Named, RecordNumber, RecordPlace, SpaceId};
use azlin_seams::{ByteCount, Hash48};
use azlin_sync_node::{read_pack, BeforeRecord, SignedRecord, TidyUp, What, WhichLog, LOG_CAP};
use azlin_wire::head::Header;
use azlin_wire::limits::LOG_ENDS_MOST;
use azlin_wire::values::{List, RecordBytes, Signatures};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::LogEntryKind;

use super::author::{Author, Writers};
use super::heads::is_there;
use super::objects::first_needed;
use super::refused::{BadRecord, NoSync, NotHis};
use super::step::{Step, Stop, OTHER_ROW};
use super::{Appended, LogAppend};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::sync_rows::{
    pack_object, AccountLogs, LogEndRow, PackedEnd, PackedRow, PackedRows, RecordRow, SameHash,
    SameRow, SpaceSync, Sum, SyncFact, SyncPart, SyncRow, SyncRowKey,
};

/// How far the numbers of a log go on above the last one of a copy, for each time that the storage was brought back from one.
///
/// Example: the copy is of Thursday and ends with message 100. On Friday morning ten more were written and lost, and some devices have read them.
/// The first message after the restore has the number 4,294,967,396, so nobody takes it for the lost message 101.
const ABOVE_A_COPY: u64 = 1 << 32;

/// What the server found in a pack that is said to have the records of a log. The registry compares it with its own records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackRead {
    pub hash: PackName,
    /// The sum over all records in it.
    pub sum: Sum,
    /// The sum over those that the older pack had too. For the first pack of a log it is [`Sum::START`].
    pub of_the_older: Sum,
}

impl PackRead {
    /// Sums up what is in a pack. `older` is the last record of the pack that this one takes the place of.
    ///
    /// `None`: the pack does not have the records that `tidy` says, so the registry does not have to be asked.
    #[must_use]
    pub fn of(tidy: &TidyUp, pack: &[u8], older: Option<RecordNumber>) -> Option<PackRead> {
        let records = read_pack(tidy.from, pack).ok()?;
        tidy.check(records.iter().map(|logged| logged.record.text_bytes()))
            .ok()?;
        let mut sum = Sum::START;
        let mut of_the_older = Sum::START;
        for logged in &records {
            sum = sum.and(logged.seq, logged.at, &bytes_of(&logged.record)?);
            if older == Some(logged.seq) {
                of_the_older = sum;
            }
        }
        Some(PackRead {
            hash: pack_name(pack),
            sum,
            of_the_older,
        })
    }
}

/// The bytes of a record as they stand in the registry and go to the devices. Text, signatures and passkeys are all in them.
#[must_use]
pub fn bytes_of(record: &SignedRecord) -> Option<Vec<u8>> {
    let record = wire::Record {
        text: RecordBytes::new(record.text_bytes().to_vec())?,
        signatures: Signatures::new(record.signatures().to_vec())?,
        passkeys: List::new(record.passkeys().to_vec())?,
    };
    record.encode().ok()
}

/// A record out of a message, when it belongs to this log.
pub(super) fn read(
    space: SpaceId,
    log: WhichLog,
    record: &wire::Record,
) -> Result<SignedRecord, NoSync> {
    let record = SignedRecord::read(
        record.text.as_bytes(),
        record.signatures.as_bytes().to_vec(),
        record.passkeys.as_slice().to_vec(),
    )
    .map_err(|_| NoSync::Record(BadRecord::Text))?;
    let text = record.text();
    if text.space != space || text.log != log {
        return Err(NoSync::Record(BadRecord::OtherLog));
    }
    Ok(record)
}

pub(super) fn append<V: RegistryRead>(
    step: &mut Step<'_, V>,
    writers: &dyn Writers,
    append: &LogAppend,
) -> Result<Appended, Stop> {
    let log = WhichLog::Named {
        log: append.ask.log,
    };
    let record = read(step.space.space, log, &append.record)?;
    let tidy = match (append.ask.kind, &record.text().what) {
        (LogEntryKind::Message, What::Message { .. }) => None,
        (LogEntryKind::TidyUp, What::TidyUp(tidy)) => Some(*tidy),
        (LogEntryKind::Message, What::TidyUp(_) | What::Order(_))
        | (LogEntryKind::TidyUp, What::Message { .. } | What::Order(_)) => {
            return Err(NoSync::Record(BadRecord::OtherMessage).into())
        }
    };
    let author = writers.author(&step.space, &record)?;
    if let Some(stands) = same(step, log, &record)? {
        return Ok(stands);
    }
    let sealed_with_the_key = match (&author, tidy) {
        (Author::Person { .. } | Author::App { .. }, _) if author.changes() => true,
        // His comment is sealed with the key of the link.
        (Author::Visitor, None) => false,
        (Author::Person { .. } | Author::App { .. } | Author::Visitor, _) => {
            return Err(NoSync::NotHis(NotHis::Role).into())
        }
    };
    let newest = step.space.key_epoch;
    if sealed_with_the_key && record.text().key_epoch != newest {
        return Err(NoSync::OtherKey { newest }.into());
    }
    let next = next(step, log, &record)?;
    if let Some(tidy) = tidy {
        let read = append.pack.ok_or(NoSync::Record(BadRecord::Pack))?;
        tidy_up(step, log, &tidy, &read)?;
    }
    write(
        step,
        next,
        match tidy {
            None => Room::OfTheAccount,
            Some(_) => Room::Unbounded,
        },
    )
}

/// Whether there has to be room for a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Room {
    /// A message. All of them together have [`LOG_CAP`].
    OfTheAccount,
    /// An order, or the word that old records lie in a pack. Nobody may stop these by filling the logs with messages: an account that is full has to
    /// delete, and a manager has to stop what waits.
    Unbounded,
}

/// Where a record comes to stand.
pub(super) struct Next {
    log: WhichLog,
    pub place: RecordPlace,
    text: SameHash,
    bytes: Vec<u8>,
}

/// Whether this record stands in the log already. The same text with another signature is the same record.
pub(super) fn same<V: RegistryRead>(
    step: &Step<'_, V>,
    log: WhichLog,
    record: &SignedRecord,
) -> Result<Option<Appended>, StoreError> {
    let text = SameHash::of(record.text_bytes());
    let number = match step.row(SyncPart::Same(log, text))? {
        None => return Ok(None),
        Some(SyncFact::Same(_, row)) => row.number,
        Some(_) => return Err(OTHER_ROW),
    };
    let row = record_row(step, log, number)?;
    let row = row.ok_or(StoreError::Corrupt("the number of a record without it"))?;
    Ok(Some(Appended {
        again: Again::Already,
        place: row.place,
        time: row.time,
    }))
}

fn record_row<V: RegistryRead>(
    step: &Step<'_, V>,
    log: WhichLog,
    number: RecordNumber,
) -> Result<Option<RecordRow>, StoreError> {
    match step.row(SyncPart::Record(log, number))? {
        None => Ok(None),
        Some(SyncFact::Record(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

fn end_of<V: RegistryRead>(
    step: &Step<'_, V>,
    log: WhichLog,
) -> Result<Option<LogEndRow>, StoreError> {
    match step.row(SyncPart::LogEnd(log))? {
        None => Ok(None),
        Some(SyncFact::LogEnd(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// The place behind the newest record, after a look whether the log has the place that the author had read.
pub(super) fn next<V: RegistryRead>(
    step: &Step<'_, V>,
    log: WhichLog,
    record: &SignedRecord,
) -> Result<Next, Stop> {
    let end = end_of(step, log)?;
    if !stands(step, end.as_ref(), log, &record.text().before)? {
        return Err(NoSync::Record(BadRecord::NoSuchPlace).into());
    }
    let running = end.map_or(Hash48::ZERO, |end| end.end.running);
    let bytes = bytes_of(record).ok_or(NoSync::Record(BadRecord::Text))?;
    Ok(Next {
        log,
        place: RecordPlace {
            number: number_behind(end.as_ref(), step.sync()?.copies)?,
            running: record.running(&running),
        },
        text: SameHash::of(record.text_bytes()),
        bytes,
    })
}

/// The number of the next record: one more than the last one. The first one after a restore of the whole storage goes far above it, see
/// [`ABOVE_A_COPY`].
fn number_behind(end: Option<&LogEndRow>, copies: u32) -> Result<RecordNumber, ApplyError> {
    const NONE_LEFT: Invariant = Invariant::new("a_log_has_no_number_left");
    let (last, seen) = end.map_or((0, 0), |end| (end.end.number.get(), end.copies));
    let more = match u64::from(copies.saturating_sub(seen)) {
        0 => Some(1),
        times => times.checked_mul(ABOVE_A_COPY),
    };
    more.and_then(|more| last.checked_add(more))
        .and_then(RecordNumber::new)
        .ok_or_else(|| NONE_LEFT.into())
}

/// Whether the log has this place, and whether the author can have written behind it.
///
/// The records of a pack leave the registry one day, and with them the word that a text stands in the log already. So nobody can write behind a
/// record that is gone: his text could be an old one, sent a second time, and it would stand there twice. A device that was away for so long reads
/// the log and signs its message again.
fn stands<V: RegistryRead>(
    step: &Step<'_, V>,
    end: Option<&LogEndRow>,
    log: WhichLog,
    before: &BeforeRecord,
) -> Result<bool, StoreError> {
    let gone = end.and_then(|end| end.gone);
    let place = match before {
        BeforeRecord::First => return Ok(gone.is_none()),
        BeforeRecord::At { place } => place,
    };
    let Some(end) = end else {
        return Ok(false);
    };
    if place.number == end.end.number {
        return Ok(place.running == end.end.running);
    }
    match gone {
        Some(gone) if place.number < gone => Ok(false),
        // The last one that is gone. Everything behind it is still here, so a second text would be found.
        Some(gone) if place.number == gone => Ok(match &end.packed {
            Some(packed) if packed.through.number == gone => {
                place.running == packed.through.running
            }
            Some(_) | None => true,
        }),
        Some(_) | None => {
            let row = record_row(step, log, place.number)?;
            Ok(row.is_some_and(|row| row.place.running == place.running))
        }
    }
}

/// Writes a record at the end of its log.
pub(super) fn write<V: RegistryRead>(
    step: &mut Step<'_, V>,
    next: Next,
    room: Room,
) -> Result<Appended, Stop> {
    let Next {
        log,
        place,
        text,
        bytes,
    } = next;
    let space = step.space.space;
    let row = RecordRow {
        log,
        place,
        time: step.now,
        record: bytes,
    };
    let used = bytes_of_logs(&step.rows, &step.account.account)?;
    let bytes = used.saturating_add(row.size());
    match room {
        Room::OfTheAccount if bytes > LOG_CAP => {
            let most = LOG_CAP;
            return Err(NoSync::LogsFull { used, most }.into());
        }
        Room::OfTheAccount | Room::Unbounded => {}
    }
    let end = end_of(step, log)?;
    if end.is_none() && log != WhichLog::Orders {
        let sync = step.sync()?;
        if sync.logs >= LOG_ENDS_MOST {
            return Err(NoSync::TooManyLogs.into());
        }
        step.put_sync(SpaceSync {
            logs: sync.logs.saturating_add(1),
            ..sync
        });
    }
    if log != WhichLog::Orders {
        step.put(SyncFact::Account(AccountLogs { bytes }));
    }
    step.put(SyncFact::Record(space, row));
    step.put(SyncFact::Same(
        space,
        SameRow {
            log,
            text,
            number: place.number,
        },
    ));
    step.put(SyncFact::LogEnd(
        space,
        LogEndRow {
            log,
            end: place,
            time: step.now,
            copies: step.sync()?.copies,
            packed: end.and_then(|end| end.packed),
            gone: end.and_then(|end| end.gone),
        },
    ));
    step.tells(DerivedEvent {
        kind: EventKind::LogAppended,
        account: step.account.account,
        subject: EventSubject::Space(space),
        audience: Audience::AllDevicesOfAccount,
        index: step.ctx.index,
    });
    Ok(Appended {
        again: Again::Now,
        place,
        time: step.now,
    })
}

/// The bytes of all logs of an account.
pub(super) fn bytes_of_logs(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<ByteCount, StoreError> {
    match rows
        .sync_row(account, &SyncRowKey::Account)?
        .map(|row| row.fact)
    {
        None => Ok(ByteCount::ZERO),
        Some(SyncFact::Account(logs)) => Ok(logs.bytes),
        Some(_) => Err(OTHER_ROW),
    }
}

// ---- records that lie in a pack ----

/// Takes the word that a pack has the records up to a place, after both sums were compared.
///
/// All of it is one step with the record itself. So the word never stands in the log without a compared pack, and no record goes because of a word
/// that was refused.
fn tidy_up<V: RegistryRead>(
    step: &mut Step<'_, V>,
    log: WhichLog,
    tidy: &TidyUp,
    read: &PackRead,
) -> Result<(), Stop> {
    const BAD: NoSync = NoSync::Record(BadRecord::Pack);
    let WhichLog::Named { log: name } = log else {
        return Err(NoSync::Record(BadRecord::OtherLog).into());
    };
    let end = end_of(step, log)?.ok_or(BAD)?;
    let older = match &end.packed {
        None => None,
        Some(packed) => Some(packed_row(step, log, packed.first)?),
    };
    // The new pack begins behind the newest one, or it takes its place and has its records too.
    let begins = match (&older, tidy.instead_of) {
        (None, None) => (tidy.from == BeforeRecord::First).then_some(Summed::NOTHING),
        (Some(older), None) => {
            let place = older.through;
            (tidy.from == BeforeRecord::At { place }).then_some(Summed::NOTHING)
        }
        (Some(older), Some(pack)) => {
            let goes_on = pack == pack_id(&older.pack)
                && tidy.from == older.from
                && read.of_the_older == older.sum;
            goes_on.then_some(Summed {
                sum: older.sum,
                count: older.count,
            })
        }
        (None, Some(_)) => None,
    };
    let begins = begins.ok_or(BAD)?;
    let last = older.map(|older| older.through.number);
    let more = last.is_none_or(|last| tidy.through.number > last);
    if !more || tidy.through.number > end.end.number {
        return Err(BAD.into());
    }
    let first = match last {
        None => RecordNumber::FIRST,
        Some(last) => last.next().ok_or(BAD)?,
    };
    let summed = sum_of(step, log, first, tidy.through, begins)?;
    let ours = summed.ok_or(BAD)?;
    if ours.sum != read.sum || ours.count != tidy.count || pack_id(&read.hash) != tidy.pack {
        return Err(BAD.into());
    }

    let named = Named {
        name: pack_object(&read.hash),
        hash: read.hash,
    };
    let thing = step.thing(&named.name)?;
    let mut thing = thing
        .filter(|thing| is_there(thing, &named))
        .ok_or_else(|| NoSync::MissingObjects(vec![named.name.clone()]))?;
    first_needed(step, &mut thing.row);
    thing.row.log = Some(name);
    step.put_object(thing.row);
    if let Some(older) = older.filter(|_| tidy.instead_of.is_some()) {
        if let Some(mut row) = step.object_row(&pack_object(&older.pack))? {
            row.log = None;
            step.put_object(row);
        }
    }
    let space = step.space.space;
    step.put(SyncFact::Packed(
        space,
        PackedRow {
            log,
            first,
            from: tidy.from,
            through: tidy.through,
            pack: read.hash,
            count: ours.count,
            sum: ours.sum,
            rows: PackedRows::Until(step.comes_back_until()),
        },
    ));
    step.put(SyncFact::LogEnd(
        space,
        LogEndRow {
            packed: Some(PackedEnd {
                first,
                through: tidy.through,
            }),
            ..end
        },
    ));
    Ok(())
}

/// Records that were summed up.
#[derive(Clone, Copy, Debug)]
struct Summed {
    sum: Sum,
    count: u64,
}

impl Summed {
    const NOTHING: Summed = Summed {
        sum: Sum::START,
        count: 0,
    };
}

fn packed_row<V: RegistryRead>(
    step: &Step<'_, V>,
    log: WhichLog,
    first: RecordNumber,
) -> Result<PackedRow, StoreError> {
    match step.row(SyncPart::Packed(log, first))? {
        Some(SyncFact::Packed(_, row)) => Ok(row),
        Some(_) => Err(OTHER_ROW),
        None => Err(StoreError::Corrupt(
            "the packed records of a log without a row",
        )),
    }
}

/// Goes on with a sum over the registry's own records from `first` to `through`. `None`: the last one is not `through`.
fn sum_of<V: RegistryRead>(
    step: &Step<'_, V>,
    log: WhichLog,
    first: RecordNumber,
    through: RecordPlace,
    before: Summed,
) -> Result<Option<Summed>, StoreError> {
    let Summed { mut sum, mut count } = before;
    let mut from = first;
    let (account, space) = (step.account.account, step.space.space);
    loop {
        let rows = page(&step.rows, &account, space, log, from, PageLimit::MAX)?;
        let Some(last) = rows.last().map(|row| row.place.number) else {
            return Ok(None);
        };
        for row in rows {
            sum = sum.and(row.place.number, row.time, &row.record);
            count = count.saturating_add(1);
            if row.place.number >= through.number {
                return Ok((row.place == through).then_some(Summed { sum, count }));
            }
        }
        match last.next() {
            Some(behind) => from = behind,
            None => return Ok(None),
        }
    }
}

/// The records of one log from a number on, as many as one page has.
pub(super) fn page(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: SpaceId,
    log: WhichLog,
    from: RecordNumber,
    limit: PageLimit,
) -> Result<Vec<RecordRow>, StoreError> {
    let key = SyncRowKey::Of(space, SyncPart::Record(log, from));
    let rows = rows.sync_rows_page(account, &key, limit)?;
    let of_this_log = |row: SyncRow| {
        let SyncFact::Record(of, row) = row.fact else {
            return None;
        };
        (of == space && row.log == log).then_some(row)
    };
    Ok(rows.into_iter().map_while(of_this_log).collect())
}

/// The changes that take one record out of the registry.
pub(super) fn forget(account: AccountId, space: SpaceId, row: &RecordRow) -> Vec<Change> {
    let of = |part| Change::DropSyncRow {
        account,
        key: SyncRowKey::Of(space, part),
    };
    let mut changes = vec![of(SyncPart::Record(row.log, row.place.number))];
    // This program wrote the row, so it can read it. If it cannot, the record goes in any case.
    if let Ok(record) = wire::Record::decode(&row.record) {
        let text = SameHash::of(record.text.as_bytes());
        changes.push(of(SyncPart::Same(row.log, text)));
    }
    changes
}
