//! The rows about the files and logs of an account in SQLite, and the objects that they are about.
//!
//! What a row says stands in `azlin_registry::sync_rows`. Each of them is one row of `reg_sync_row`: the account and the key, the time at
//! which the regular work has to look at it, and its bytes. The objects themselves stand in the tables of [`super::super::db`].

use azlin_regbase::{AccountId, LeaderTime};
use azlin_registry::canon::to_vec;
use azlin_registry::sync_rows::{
    ObjectAt, ObjectChange, ObjectFact, ObjectMove, ObjectSeen, SyncRow, SyncRowKey, OTHER_OBJECT,
};
use azlin_registry::{PageLimit, StoreError};
use azlin_seams::ByteCount;
use rusqlite::params;

use super::super::db::{moves, MetaError};
use super::{rows_of, SqlRegistry, Stored, PAST_EVERY_ID};
use crate::s3d::native::mark::Mark;
use crate::s3d::native::names::Place;

fn id_of(account: &AccountId, key: &SyncRowKey) -> Vec<u8> {
    [to_vec(account), to_vec(key)].concat()
}

impl Stored for SyncRow {
    const TABLE: &'static str = "reg_sync_row";
    const ONE: &'static str = "select id, row from reg_sync_row where id = ?1";
    const RANGE: &'static str =
        "select id, row from reg_sync_row where id > ?1 and id < ?2 order by id limit ?3";

    fn id(&self) -> Vec<u8> {
        id_of(&self.account, &self.key())
    }
}

/// The object in the words of the tables.
fn place(at: &ObjectAt) -> Place {
    Place::object(&at.account, &at.space, &at.name)
}

/// A time as the tables of the objects write it.
fn seconds(time: LeaderTime) -> Result<i64, StoreError> {
    i64::try_from(time.as_secs()).map_err(|_| StoreError::TooLarge("a time"))
}

fn time(seconds: i64) -> Result<LeaderTime, StoreError> {
    match u64::try_from(seconds) {
        Ok(seconds) => Ok(LeaderTime::from_secs(seconds)),
        Err(_) => Err(StoreError::Corrupt("the time of an object")),
    }
}

impl SqlRegistry<'_> {
    /// The answer of the tables of the objects.
    pub(super) fn told<T>(&self, answer: Result<T, MetaError>) -> Result<T, StoreError> {
        match answer {
            Ok(told) => Ok(told),
            Err(MetaError::Sql(error)) => self.ran(Err(error)),
            Err(MetaError::Encoding(_)) => Err(StoreError::Corrupt("the tables of the objects")),
            Err(MetaError::Unread(_)) => Err(StoreError::Unavailable),
        }
    }

    pub(super) fn put_sync_row(&self, row: &SyncRow) -> Result<(), StoreError> {
        let due = row.fact.due().map(|time| to_vec(&time));
        self.run(
            "insert or replace into reg_sync_row(id, due, row) values(?1, ?2, ?3)",
            params![row.id(), due, to_vec(row)],
        )
    }

    pub(super) fn drop_sync_row(
        &self,
        account: &AccountId,
        key: &SyncRowKey,
    ) -> Result<(), StoreError> {
        self.run(
            "delete from reg_sync_row where id = ?1",
            params![id_of(account, key)],
        )
    }

    pub(super) fn sync_row_of(
        &self,
        account: &AccountId,
        key: &SyncRowKey,
    ) -> Result<Option<SyncRow>, StoreError> {
        self.one(&id_of(account, key))
    }

    pub(super) fn sync_rows_from(
        &self,
        account: &AccountId,
        from: &SyncRowKey,
        limit: PageLimit,
    ) -> Result<Vec<SyncRow>, StoreError> {
        let to = [to_vec(account).as_slice(), &PAST_EVERY_ID].concat();
        self.listed(
            "select id, row from reg_sync_row where id >= ?1 and id < ?2 order by id limit ?3",
            params![id_of(account, from), to, rows_of(limit)],
            |row: &SyncRow| row.account == *account,
        )
    }

    pub(super) fn sync_rows_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, SyncRowKey)>, StoreError> {
        self.due(
            "select id from reg_sync_row where due <= ?1 order by due, id limit ?2",
            to_vec(&now),
            limit,
            SyncRow::TABLE,
        )
    }

    /// What the tables of the objects say about an object. A version that nobody can bring back any more is no object.
    pub(super) fn object_of(&self, at: &ObjectAt) -> Result<Option<ObjectFact>, StoreError> {
        let place = place(at);
        let newest = moves::newest(self.conn, place.bucket().as_str(), place.key());
        let Some(newest) = self.told(newest)? else {
            return Ok(None);
        };
        let Some(Mark::Pack { hash, .. }) = Mark::parse(&newest.etag) else {
            return Err(StoreError::Corrupt("an object that azlin/1 did not write"));
        };
        let length = u64::try_from(newest.size);
        Ok(Some(ObjectFact {
            hash,
            length: ByteCount::new(length.map_err(|_| StoreError::Corrupt("a length"))?),
            created: time(newest.created_at)?,
            seen: match newest.deleted_at {
                None => ObjectSeen::There,
                Some(since) => ObjectSeen::Hidden {
                    since: time(since)?,
                },
            },
        }))
    }

    pub(super) fn change_object(&self, change: &ObjectChange) -> Result<(), StoreError> {
        if self.object_of(&change.at)? != Some(change.was) {
            return Err(OTHER_OBJECT);
        }
        let place = place(&change.at);
        let (bucket, key) = (place.bucket().as_str(), place.key());
        let done = match change.to {
            ObjectMove::Hide { since } => moves::hide(self.conn, bucket, key, seconds(since)?),
            ObjectMove::Show { entry, time } => {
                moves::show(self.conn, entry.get(), bucket, key, seconds(time)?)
            }
            ObjectMove::Purge => moves::give_up(self.conn, bucket, key),
        };
        self.told(done)
    }
}

#[cfg(test)]
#[path = "sync_test.rs"]
mod tests;
