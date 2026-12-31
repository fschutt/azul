//! What the messages that only read say about the files and logs of a space.
//!
//! Whoever calls one of these has asked first whether somebody may read here at all. Everything comes out of one state of the registry. A row that
//! cannot be read is an error, and never "there is none": a program that hears "no lock" deletes.

use azlin_chain::{LogRecordEnd, SignedEnds};
use azlin_regbase::{
    AccountId, LeaderTime, LogName, ObjectName, RecordNumber, RecordPlace, SpaceId,
};
use azlin_seams::Epoch;
use azlin_spaces::{LockDays, LockRule};
use azlin_sync_node::{HoldOn, RecordAuthor, SignedRecord, WhichLog};
use azlin_wire::head::Header;
use azlin_wire::ids::HeadNumber;
use azlin_wire::limits::{HEADS_MOST, RECORDS_BODY_MOST, RECORDS_MOST};
use azlin_wire::values::{Days, HeadBytes, List, ObjectLength, Setting};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{HeadNow, HeldThing, Listed, LockNow, LoggedRecord, Needed, Records, Rest};

pub use super::restore::document as restore_document;

use super::objects::needed_by;
use super::records::page;
use super::step::{object_row, space_row, sync_of, thing, with, OTHER_ROW};
use crate::apply::settles_to;
use crate::error::StoreError;
use crate::store::{Change, PageLimit, RegistryRead, PAGE_MAX};
use crate::sync_rows::{
    each_sync_row, pack_object, ByHead, EndsRow, GoOn, Gone, HeadRow, HeadWriter, HoldRow,
    LogEndRow, ObjectAt, ObjectFact, ObjectSeen, RecordRow, SyncFact, SyncPart, SyncRow,
    SyncRowKey, Waiting,
};

const DAMAGED: StoreError = StoreError::Corrupt("a record or a head that cannot be read");

// ---- heads ----

/// The head of a space with its value, for `head_get`.
///
/// # Errors
///
/// The rows cannot be read.
pub fn head_now(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<(HeadNow, Vec<u8>), StoreError> {
    let sync = sync_of(rows, account, space)?;
    let restores = sync.restores;
    let Some(kept) = sync.heads else {
        return Ok((HeadNow::Never { restores }, Vec::new()));
    };
    let row = head(rows, account, space, kept.newest.number)?;
    let row = row.ok_or(StoreError::Corrupt("the newest head without its row"))?;
    let now = HeadNow::At {
        number: row.at.number,
        hash: row.at.hash,
        restores,
    };
    Ok((now, row.value))
}

fn head(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    number: HeadNumber,
) -> Result<Option<HeadRow>, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::Head(number));
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::Head(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// Some of the older heads, for `head_list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadsPage {
    pub kept: wire::KeptHeads,
    pub heads: wire::Heads,
    pub rest: Rest,
}

/// The heads from a number on. When that one is gone already, the page begins with the oldest that is there.
///
/// # Errors
///
/// The rows cannot be read.
pub fn heads_page(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    from: HeadNumber,
    most: u32,
) -> Result<HeadsPage, StoreError> {
    let Some(kept) = sync_of(rows, account, space)?.heads else {
        return Ok(HeadsPage {
            kept: wire::KeptHeads::Never,
            heads: wire::Heads {
                heads: list(Vec::new())?,
            },
            rest: Rest::End,
        });
    };
    let most = most.clamp(1, HEADS_MOST);
    let mut heads = Vec::new();
    let mut rest = Rest::End;
    let from = SyncRowKey::Of(*space, SyncPart::Head(from.max(kept.oldest)));
    each_sync_row(rows, account, from, |row| -> Result<GoOn, StoreError> {
        let SyncFact::Head(of, row) = row.fact else {
            return Ok(GoOn::Enough);
        };
        if of != *space {
            return Ok(GoOn::Enough);
        }
        if heads.len() >= most as usize {
            rest = Rest::More;
            return Ok(GoOn::Enough);
        }
        heads.push(past(row)?);
        Ok(GoOn::Yes)
    })?;
    Ok(HeadsPage {
        kept: wire::KeptHeads::From {
            oldest: kept.oldest,
            newest: kept.newest.number,
        },
        heads: wire::Heads {
            heads: list(heads)?,
        },
        rest,
    })
}

fn past(row: HeadRow) -> Result<wire::PastHead, StoreError> {
    Ok(wire::PastHead {
        number: row.at.number,
        time: row.at.time,
        writer: match row.writer {
            HeadWriter::Device(device) => wire::Writer::Device { device },
            HeadWriter::Operator => wire::Writer::Operator,
        },
        restores: row.restores,
        locked: setting(row.locked.map(|lock| lock.until)),
        restored: setting(row.restored),
        value: HeadBytes::new(row.value).ok_or(DAMAGED)?,
    })
}

fn setting<T>(value: Option<T>) -> Setting<T> {
    value.map_or(Setting::Unset, Setting::Is)
}

fn list<T, const LEAST: u32, const MOST: u32>(
    rows: Vec<T>,
) -> Result<List<T, LEAST, MOST>, StoreError> {
    List::new(rows).ok_or(StoreError::Corrupt("a page with too many rows"))
}

// ---- objects ----

/// One object of `object_list`: until when it can come back, and what needs it.
///
/// # Errors
///
/// Its row cannot be read, or it is longer than an object can be.
pub fn listed(
    rows: &(impl RegistryRead + ?Sized),
    at: &ObjectAt,
    fact: &ObjectFact,
) -> Result<Listed, StoreError> {
    let row = with(object_row(rows, at)?, &at.name, fact);
    let hidden_until = match (fact.seen, row.gone) {
        (ObjectSeen::Hidden { .. }, Gone::Hidden { until, .. }) => Setting::Is(until),
        (ObjectSeen::There | ObjectSeen::Hidden { .. }, _) => Setting::Unset,
    };
    let needed = match (needed_by(&row), row.by_head) {
        (Some(by), _) => Needed::Needed { by },
        (None, ByHead::Never) => Needed::Unnamed {
            since: fact.created,
        },
        (None, ByHead::Needs { .. } | ByHead::Freed { .. }) => Needed::Free,
    };
    Ok(Listed {
        name: at.name.clone(),
        length: ObjectLength::new(fact.length.get())
            .ok_or(StoreError::Corrupt("an object with a length that none has"))?,
        hash: fact.hash,
        time: fact.created,
        hidden_until,
        needed,
    })
}

/// Whether somebody ordered to erase this object, so that its bytes must not go to anybody. `object_list` leaves it out, too.
///
/// # Errors
///
/// The row cannot be read. Whoever asks gives the object to nobody then.
pub fn is_erased(rows: &(impl RegistryRead + ?Sized), at: &ObjectAt) -> Result<bool, StoreError> {
    Ok(match object_row(rows, at)?.map(|row| row.gone) {
        Some(Gone::Erasing { .. } | Gone::Erased { .. }) => true,
        Some(Gone::No | Gone::Hidden { .. } | Gone::Purged { .. }) | None => false,
    })
}

// ---- locks and holds ----

/// What keeps somebody from deleting, for `lock_get`. `None`: the account has no such space.
///
/// Everybody who reads in the space can ask this, a guest too. So it says that a hold lies there and since when, and never why, nor who wanted it.
///
/// # Errors
///
/// A row cannot be read.
pub fn lock_now(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    of: &HeldThing,
    now: LeaderTime,
) -> Result<Option<LockNow>, StoreError> {
    let Some(row) = space_row(rows, account, space)? else {
        return Ok(None);
    };
    // While the servers do not agree on the time, a lock counts as long as it could still count.
    let now = settles_to(rows, now)?;
    let (until, name) = match of {
        HeldThing::Space => (None, None),
        HeldThing::Object { name } => {
            let at = ObjectAt {
                account: *account,
                space: *space,
                name: name.clone(),
            };
            let until = thing(rows, &at)?.and_then(|thing| thing.row.locks.until(now));
            (until, Some(name))
        }
    };
    let mut hold: Option<LeaderTime> = None;
    let from = SyncRowKey::Of(*space, SyncPart::Hold(RecordNumber::FIRST));
    each_sync_row(rows, account, from, |row| -> Result<GoOn, StoreError> {
        let SyncFact::Hold(of, row) = row.fact else {
            return Ok(GoOn::Enough);
        };
        if of != *space {
            return Ok(GoOn::Enough);
        }
        if lies_on(&row, name) {
            hold = Some(hold.map_or(row.since, |since| since.min(row.since)));
        }
        Ok(GoOn::Yes)
    })?;
    Ok(Some(LockNow {
        rule: rule(row.new_objects)?,
        until: setting(until),
        hold: setting(hold),
    }))
}

fn lies_on(hold: &HoldRow, name: Option<&ObjectName>) -> bool {
    match (&hold.on, name) {
        (HoldOn::Space, _) => true,
        (HoldOn::Objects { .. }, None) => false,
        (HoldOn::Objects { names }, Some(name)) => names.iter().any(|held| held.name == *name),
    }
}

fn rule(rule: LockRule) -> Result<wire::LockRule, StoreError> {
    let days = |days: LockDays| {
        Days::new(u64::from(days.get())).ok_or(StoreError::Corrupt("the days of a lock"))
    };
    Ok(match rule {
        LockRule::None => wire::LockRule::None,
        LockRule::Governance { days: of } => wire::LockRule::Governance { days: days(of)? },
        LockRule::Compliance { days: of } => wire::LockRule::Compliance { days: days(of)? },
    })
}

// ---- logs ----

/// What a log has from a number on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogRead {
    Records {
        records: Records,
        rest: Rest,
    },
    /// The records up to this one lie in packs now.
    InPacks {
        through: RecordNumber,
    },
}

/// The records of a log from a number on, for `log_get`. A log that nobody has written to has none.
///
/// # Errors
///
/// A row cannot be read.
pub fn log_page(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    log: WhichLog,
    from: RecordNumber,
    most: u32,
) -> Result<LogRead, StoreError> {
    let end = log_end(rows, account, space, log)?;
    let Some(end) = end else {
        return Ok(LogRead::Records {
            records: Records {
                records: list(Vec::new())?,
            },
            rest: Rest::End,
        });
    };
    if let Some(packed) = &end.packed {
        let in_a_pack = from <= packed.through.number;
        if in_a_pack && !only_here(rows, account, space, &end, packed.first, from)? {
            return Ok(LogRead::InPacks {
                through: packed.through.number,
            });
        }
    }
    let most = most.clamp(1, RECORDS_MOST) as usize;
    // one more than the page, to know whether the log goes on
    let limit = PageLimit::new(most.saturating_add(1))?;
    let mut records = Vec::new();
    let mut bytes = 0u64;
    let mut rest = Rest::End;
    for row in page(rows, account, *space, log, from, limit)? {
        let size = (row.record.len() as u64).saturating_add(ROW_MOST);
        let full = records.len() >= most || bytes.saturating_add(size) > RECORDS_BODY_MOST;
        if full && !records.is_empty() {
            rest = Rest::More;
            break;
        }
        bytes = bytes.saturating_add(size);
        let without_effect = match log {
            WhichLog::Orders => without_effect(rows, account, space, row.place.number)?,
            WhichLog::Named { .. } => Setting::Unset,
        };
        records.push(logged(row, without_effect)?);
    }
    Ok(LogRead::Records {
        records: Records {
            records: list(records)?,
        },
        rest,
    })
}

/// What a record in an answer has beside its own bytes: its number, its time, and a few bytes around them.
const ROW_MOST: u64 = 64;

fn logged(row: RecordRow, without_effect: Setting<LeaderTime>) -> Result<LoggedRecord, StoreError> {
    Ok(LoggedRecord {
        number: row.place.number,
        time: row.time,
        record: wire::Record::decode(&row.record).map_err(|_| DAMAGED)?,
        without_effect,
    })
}

/// When it was found that whoever gave this order could not give it any more. See the head of the file `orders`.
fn without_effect(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    number: RecordNumber,
) -> Result<Setting<LeaderTime>, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::Waits(number));
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        None => Ok(Setting::Unset),
        Some(SyncFact::Waits(_, row)) => Ok(match row.what {
            Waiting::WithoutEffect => Setting::Is(row.until),
            Waiting::Lock { .. } | Waiting::Erase { .. } | Waiting::HoldEnd { .. } => {
                Setting::Unset
            }
        }),
        Some(_) => Err(OTHER_ROW),
    }
}

fn log_end(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    log: WhichLog,
) -> Result<Option<LogEndRow>, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::LogEnd(log));
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::LogEnd(_, end)) => Ok(Some(end)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// The last record that lies in a pack. The server asks this before it opens a pack that takes the place of an older one, see
/// [`super::PackRead::of`].
///
/// # Errors
///
/// The row cannot be read.
pub fn packed_through(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    log: LogName,
) -> Result<Option<RecordNumber>, StoreError> {
    let end = log_end(rows, account, space, WhichLog::Named { log })?;
    Ok(end
        .and_then(|end| end.packed)
        .map(|packed| packed.through.number))
}

/// Whether the registry still has records that nobody can read in their pack now, because the pack is not there. Then they come from here.
///
/// A pack that somebody ordered to erase is not such a one: its records are read by nobody any more, in the pack or here.
fn only_here(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    end: &LogEndRow,
    packed: RecordNumber,
    from: RecordNumber,
) -> Result<bool, StoreError> {
    if end.gone.is_some_and(|gone| from <= gone) {
        return Ok(false);
    }
    let key = SyncRowKey::Of(*space, SyncPart::Packed(end.log, packed));
    let pack = match rows.sync_row(account, &key)?.map(|row| row.fact) {
        Some(SyncFact::Packed(_, row)) => row.pack,
        Some(_) => return Err(OTHER_ROW),
        None => {
            return Err(StoreError::Corrupt(
                "the packed records of a log without a row",
            ))
        }
    };
    let at = ObjectAt {
        account: *account,
        space: *space,
        name: pack_object(&pack),
    };
    if is_erased(rows, &at)? {
        return Ok(false);
    }
    let there = rows
        .object(&at)?
        .is_some_and(|fact| fact.hash == pack && fact.seen == ObjectSeen::There);
    Ok(!there)
}

// ---- how far the logs go ----

/// How far each log with a name goes now, in the order of the names. The metadata group signs the table, and a device that makes a new key puts it
/// beside its entry.
///
/// # Errors
///
/// A row cannot be read.
pub fn ends(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<Vec<LogRecordEnd>, StoreError> {
    let mut ends = Vec::new();
    let first = WhichLog::Named {
        log: LogName::from_bytes([0; 16]),
    };
    let from = SyncRowKey::Of(*space, SyncPart::LogEnd(first));
    each_sync_row(rows, account, from, |row| -> Result<GoOn, StoreError> {
        let SyncFact::LogEnd(of, row) = row.fact else {
            return Ok(GoOn::Enough);
        };
        match row.log {
            WhichLog::Named { log } if of == *space => {
                ends.push(LogRecordEnd { log, end: row.end });
                Ok(GoOn::Yes)
            }
            WhichLog::Named { .. } | WhichLog::Orders => Ok(GoOn::Enough),
        }
    })?;
    Ok(ends)
}

/// The table that a device put beside the entry of this key, as it came. `None`: no log had a record then, or it is the first key.
///
/// # Errors
///
/// The row cannot be read.
pub fn kept_ends(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    key_epoch: Epoch,
) -> Result<Option<Vec<u8>>, StoreError> {
    let row = tables_of(rows, account, space, key_epoch)?;
    Ok(row.and_then(|row| row.ends))
}

/// The table that says how far whoever made this key had read the team logs of the guests' accounts, as it came. `None`: the space had no guest then.
///
/// # Errors
///
/// The row cannot be read.
///
/// Caller: `log_get`.
pub fn kept_guests(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    key_epoch: Epoch,
) -> Result<Option<Vec<u8>>, StoreError> {
    let row = tables_of(rows, account, space, key_epoch)?;
    Ok(row.and_then(|row| row.guests))
}

fn tables_of(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    key_epoch: Epoch,
) -> Result<Option<EndsRow>, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::Ends(key_epoch));
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::Ends(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// Keeps the tables that came beside the entry of a new key. `None`: there is none, and so there is no row.
///
/// Caller: the order that takes the entry, in the same step.
#[must_use]
pub fn keep_tables(account: AccountId, space: SpaceId, row: EndsRow) -> Option<Change> {
    if row.ends.is_none() && row.guests.is_none() {
        return None;
    }
    let fact = SyncFact::Ends(space, row);
    Some(Change::PutSyncRow(SyncRow { account, fact }))
}

/// The logs that the table of a new key does not have as they are: one is missing, has another hash, or has a record behind the end by somebody
/// who loses his right with this key.
///
/// Example: Carol is taken out. The table says that the conversation "sales" ends with record 40, and Carol has written record 41 in the second
/// before. With this table her record would count for nobody, and for no reason that anybody could see. So the device asks for the table again.
///
/// A right table is a few seconds old, so only a few records stand behind its ends. This looks at no more than [`BEHIND_MOST`] of them, in all logs
/// together, and takes a table that is older for a wrong one: whoever signs an old one again must not hold up the group.
///
/// # Errors
///
/// A row cannot be read.
///
/// Caller: the order that takes the entry of a new key.
pub fn not_in_the_table(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    table: &SignedEnds,
    loses: &dyn Fn(&RecordAuthor) -> bool,
) -> Result<Vec<LogName>, StoreError> {
    let mut wrong = Vec::new();
    let mut left = BEHIND_MOST;
    for now in ends(rows, account, space)? {
        let log = WhichLog::Named { log: now.log };
        let named = table.end(&now.log);
        let holds = match named {
            Some(end) if end == now.end => true,
            Some(end) if end.number < now.end.number => {
                place_is(rows, account, space, log, end)?
                    && behind(
                        rows,
                        account,
                        space,
                        log,
                        Some(end.number),
                        loses,
                        &mut left,
                    )?
                    .is_fine()
            }
            Some(_) => false,
            // Nobody named it. It can be so new that it was not there when the table was signed. One with a pack is older than that.
            None => {
                let end = log_end(rows, account, space, log)?;
                let is_new = end.is_none_or(|end| end.packed.is_none());
                is_new && behind(rows, account, space, log, None, loses, &mut left)?.is_fine()
            }
        };
        if !holds {
            wrong.push(now.log);
        }
    }
    Ok(wrong)
}

fn place_is(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    log: WhichLog,
    place: RecordPlace,
) -> Result<bool, StoreError> {
    let key = SyncRowKey::Of(*space, SyncPart::Record(log, place.number));
    match rows.sync_row(account, &key)?.map(|row| row.fact) {
        // Its record is only in a pack by now. The table is older than that, so the device asks for a new one.
        None => Ok(false),
        Some(SyncFact::Record(_, row)) => Ok(row.place == place),
        Some(_) => Err(OTHER_ROW),
    }
}

/// How many records behind the ends of one table the group looks at: one page of rows, without the last row, which only says that there are more.
pub const BEHIND_MOST: usize = PAGE_MAX - 1;

/// Who wrote behind an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Behind {
    /// Nobody, or only people who keep their right.
    OthersOnly,
    /// Somebody who loses his right.
    OneWhoLoses,
    /// There are too many records to look at.
    TooMany,
}

impl Behind {
    const fn is_fine(self) -> bool {
        match self {
            Behind::OthersOnly => true,
            Behind::OneWhoLoses | Behind::TooMany => false,
        }
    }
}

/// Looks at the records behind this one. `left` is how many the group still looks at for this table.
fn behind(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    log: WhichLog,
    end: Option<RecordNumber>,
    loses: &dyn Fn(&RecordAuthor) -> bool,
    left: &mut usize,
) -> Result<Behind, StoreError> {
    let from = match end {
        None => Some(RecordNumber::FIRST),
        Some(number) => number.next(),
    };
    let Some(from) = from else {
        return Ok(Behind::OthersOnly);
    };
    // One more than it looks at, to see whether there are more.
    let limit = PageLimit::new(left.saturating_add(1))?;
    for row in page(rows, account, *space, log, from, limit)? {
        if *left == 0 {
            return Ok(Behind::TooMany);
        }
        *left -= 1;
        if loses(&author(&row)?) {
            return Ok(Behind::OneWhoLoses);
        }
    }
    Ok(Behind::OthersOnly)
}

fn author(row: &RecordRow) -> Result<RecordAuthor, StoreError> {
    let record = wire::Record::decode(&row.record).map_err(|_| DAMAGED)?;
    let record = SignedRecord::read(
        record.text.as_bytes(),
        record.signatures.as_bytes().to_vec(),
        record.passkeys.into_vec(),
    )
    .map_err(|_| DAMAGED)?;
    Ok(record.text().author.clone())
}
