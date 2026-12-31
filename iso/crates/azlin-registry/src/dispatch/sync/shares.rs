//! What one person may use of the things that all people of an account share: the room in the logs, how fast new heads come, and the number of spaces.
//!
//! Without this one editor could write messages until the logs are full, and for weeks nobody else could write any. Or his program could write a
//! head every second for a year, and each of them has to be kept until the history of the space is over.
//!
//! **The logs.** All logs of an account have [`LOGS_OF_ALL`] together, 2 GiB. Somebody adds a record only while he holds no more than is free
//! afterwards:
//!
//! - Anna is alone in her account. She can use 1 GiB, and as much stays free.
//! - Bob comes after that and still finds 1 GiB. He can use a half of it, and so on. So whoever holds little nearly always finds room.
//! - People who write at the same time end with equal shares. When they come one after the other they do not: 1 GiB, 512 MiB, 256 MiB. Bytes in a log
//!   do not come back by themselves, only when a pack takes the place of old records.
//!
//! The word that a pack has the old records is always taken, also from somebody who holds more than his share. It is what makes the room, and it makes it
//! at once.
//!
//! **The heads.** Everybody can write [`HEADS_AT_ONCE`] heads at once, and one more every 30 seconds. Whoever is faster hears how long he has to
//! wait. No head is ever left out: somebody who has overwritten everything could hide the good state that way.
//!
//! **The spaces.** Each one leaves some rows in the registry for good, also when it is archived. One person makes [`SPACES_OF_ONE`] at most, and all
//! people of an account [`SPACES_OF_ALL`], so one of them alone cannot take them away from the others.
//!
//! All three are counted for a person and not for a device or a space, so a second laptop brings no second share.

use std::collections::BTreeMap;

use azlin_chain::Home;
use azlin_regbase::{AccountId, MemberId};
use azlin_seams::{ByteCount, Span};
use azlin_sync_node::{RecordAuthor, RecordText, LOG_CAP};
use azlin_wire::head::Header;
use azlin_wire::verbs::Record;

use super::records::Room;
use super::refused::{BadRecord, NoSync};
use super::step::{after, Step, Stop, OTHER_ROW};
use crate::error::StoreError;
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{AccountUses, Person, PersonRow, RecordRow, SyncFact, SyncRow, SyncRowKey};

/// The bytes that all logs of an account can have here. What lies only in packs does not count.
pub const LOGS_OF_ALL: ByteCount = LOG_CAP;

/// How many heads a person can write at once.
pub const HEADS_AT_ONCE: u32 = 10_000;

/// After them he can write one more each time that so much time has passed.
pub const HEAD_EVERY: Span = Span::secs(30);

/// How many spaces a person can make in an account.
pub const SPACES_OF_ONE: u32 = 10_000;

/// How many spaces all people of an account can make together.
pub const SPACES_OF_ALL: u32 = 100_000;

/// There are as many spaces as there can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpacesFull {
    #[error("this person has made {SPACES_OF_ONE} spaces")]
    OfOne,
    #[error("the people of this account have made {SPACES_OF_ALL} spaces")]
    OfAll,
}

/// Whose record it is. A log has none of the group itself.
pub(super) fn author_of(space_of: AccountId, author: &RecordAuthor) -> Result<Person, NoSync> {
    match author {
        RecordAuthor::Device(by) => Ok(Person::Member {
            account: match by.home {
                Home::Here => space_of,
                Home::Elsewhere { account, .. } => account,
            },
            member: by.member,
        }),
        RecordAuthor::Visitor { link, .. } => Ok(Person::Visitors { link: *link }),
        RecordAuthor::Group => Err(NoSync::Record(BadRecord::ByTheGroup)),
    }
}

/// The same for a record that stands in the registry.
fn wrote(space_of: AccountId, row: &RecordRow) -> Result<Person, StoreError> {
    const DAMAGED: StoreError = StoreError::Corrupt("a record that cannot be read");
    let record = Record::decode(&row.record).map_err(|_| DAMAGED)?;
    let text = RecordText::read(record.text.as_bytes()).map_err(|_| DAMAGED)?;
    author_of(space_of, &text.author).map_err(|_| DAMAGED)
}

fn row_of<V: RegistryRead>(step: &Step<'_, V>, person: Person) -> Result<PersonRow, StoreError> {
    used_by(&step.rows, &step.account.account, person)
}

/// What one person uses in an account.
fn used_by(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    person: Person,
) -> Result<PersonRow, StoreError> {
    let row = rows.sync_row(account, &SyncRowKey::Person(person))?;
    match row.map(|row| row.fact) {
        None => Ok(PersonRow::new(person)),
        Some(SyncFact::Person(row)) => Ok(row),
        Some(_) => Err(OTHER_ROW),
    }
}

/// What all people of an account use together.
pub(super) fn used_by_all(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<AccountUses, StoreError> {
    let row: Option<SyncRow> = rows.sync_row(account, &SyncRowKey::Account)?;
    match row.map(|row| row.fact) {
        None => Ok(AccountUses::NOTHING),
        Some(SyncFact::Account(uses)) => Ok(uses),
        Some(_) => Err(OTHER_ROW),
    }
}

/// Counts one more space for somebody of the account who makes it: the rows that say so.
///
/// # Errors
///
/// The outer one: a row cannot be read. The inner one: this person, or the account, has made as many as it can.
///
/// Caller: the step that takes the first entry of a space ([`crate::dispatch::spaces`]).
pub(in crate::dispatch) fn one_more_space(
    rows: &(impl RegistryRead + ?Sized),
    account: AccountId,
    member: MemberId,
) -> Result<Result<[Change; 2], SpacesFull>, StoreError> {
    let own = used_by(rows, &account, Person::Member { account, member })?;
    let all = used_by_all(rows, &account)?;
    if own.spaces >= SPACES_OF_ONE {
        return Ok(Err(SpacesFull::OfOne));
    }
    if all.spaces >= SPACES_OF_ALL {
        return Ok(Err(SpacesFull::OfAll));
    }
    let put = |fact| Change::PutSyncRow(SyncRow { account, fact });
    Ok(Ok([
        put(SyncFact::Account(AccountUses {
            spaces: all.spaces.saturating_add(1),
            ..all
        })),
        put(SyncFact::Person(PersonRow {
            spaces: own.spaces.saturating_add(1),
            ..own
        })),
    ]))
}

/// Counts one more record for its author, or refuses it when he has no room for it.
pub(super) fn logs_grow<V: RegistryRead>(
    step: &mut Step<'_, V>,
    person: Person,
    size: ByteCount,
    room: Room,
) -> Result<(), Stop> {
    let all = used_by_all(&step.rows, &step.account.account)?;
    let used = all.bytes;
    let row = row_of(step, person)?;
    let logs = row.logs.saturating_add(size);
    let bytes = used.saturating_add(size);
    match room {
        Room::OfTheAccount if logs > LOGS_OF_ALL.saturating_sub(bytes) => {
            return Err(no_room(used, row.logs).into())
        }
        Room::OfTheAccount | Room::Unbounded => {}
    }
    step.put(SyncFact::Account(AccountUses { bytes, ..all }));
    step.put(SyncFact::Person(PersonRow { logs, ..row }));
    Ok(())
}

fn no_room(used: ByteCount, own: ByteCount) -> NoSync {
    if own.is_zero() {
        return NoSync::LogsFull {
            used,
            most: LOGS_OF_ALL,
        };
    }
    let of_others = used.saturating_sub(own);
    let left_by_them = LOGS_OF_ALL.saturating_sub(of_others);
    NoSync::LogsOfOne {
        used: own,
        most: ByteCount::new(left_by_them.get() / 2),
    }
}

/// Records that leave the registry, with their bytes, for everybody who wrote one of them.
#[derive(Default)]
pub(super) struct Freed(BTreeMap<Person, ByteCount>);

impl Freed {
    pub fn add(&mut self, space_of: AccountId, row: &RecordRow) -> Result<(), StoreError> {
        let bytes = self
            .0
            .entry(wrote(space_of, row)?)
            .or_insert(ByteCount::ZERO);
        *bytes = bytes.saturating_add(row.size());
        Ok(())
    }
}

/// Gives the bytes back to those who had written these records.
pub(super) fn logs_shrink<V: RegistryRead>(
    step: &mut Step<'_, V>,
    freed: Freed,
) -> Result<(), StoreError> {
    let all = used_by_all(&step.rows, &step.account.account)?;
    let mut bytes = all.bytes;
    for (person, freed) in freed.0 {
        bytes = bytes.saturating_sub(freed);
        let row = row_of(step, person)?;
        let logs = row.logs.saturating_sub(freed);
        step.put(SyncFact::Person(PersonRow { logs, ..row }));
    }
    step.put(SyncFact::Account(AccountUses { bytes, ..all }));
    Ok(())
}

/// Counts one more head for a person, or says how long he has to wait.
pub(super) fn one_more_head<V: RegistryRead>(
    step: &mut Step<'_, V>,
    person: Person,
) -> Result<(), Stop> {
    let row = row_of(step, person)?;
    let begins = row.heads.max(step.now);
    let heads = after(begins, HEAD_EVERY);
    let ahead = heads.as_secs().saturating_sub(step.now.as_secs());
    let most = HEAD_EVERY
        .as_secs()
        .saturating_mul(u64::from(HEADS_AT_ONCE));
    let too_far = ahead.saturating_sub(most);
    if too_far > 0 {
        let wait = Span::secs(too_far);
        return Err(NoSync::TooManyHeads { wait }.into());
    }
    step.put(SyncFact::Person(PersonRow { heads, ..row }));
    Ok(())
}
