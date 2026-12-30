//! The rows about spaces, about links and file requests, and the ones beside the team log, in SQLite.
//!
//! What such a row says stands in `azlin_registry::{space_rows, share_rows, team_rows}`. All three have the same form
//! here: the account and the key in one id, and the bytes of the row. The rows of one account lie behind each other in
//! the order of their keys.
//!
//! The number of a space, and the address of a link or a file request, is drawn by a device, and somebody else can learn
//! it. So each of them belongs to the first account that wrote a row of it, and a table of its own remembers which one.
//! A row for it from another account is refused.

use std::ops::Bound;

use azlin_regbase::{AccountId, SpaceId};
use azlin_registry::as_guest;
use azlin_registry::canon::{to_vec, Canon};
use azlin_registry::entries::EntriesLimit;
use azlin_registry::erase_rows::Owner;
use azlin_registry::share_rows::{LinkPart, RequestPart, ShareRowKey, ShareRowOf, SharedId};
use azlin_registry::space_rows::{SpaceRowKey, SpaceRowOf};
use azlin_registry::team_rows::{TeamRowKey, TeamRowOf};
use azlin_registry::StoreError;
use azlin_seams::ByteCount;
use rusqlite::{params, OptionalExtension};

use super::super::db::owner_used_tx;
use super::{read_back, SqlRegistry, Stored, PAST_EVERY_ID};
use crate::s3d::native::names::Bucket;

/// One kind of these rows.
pub(super) trait Part: Stored {
    type Key: Canon;

    /// The rows of an account from one id on, that one included.
    const FROM: &'static str;
    const PUT: &'static str;
    const DROP: &'static str;

    fn account(&self) -> AccountId;
}

fn id_of<K: Canon>(account: &AccountId, key: &K) -> Vec<u8> {
    [to_vec(account), to_vec(key)].concat()
}

macro_rules! part {
    ($row:ident, $key:ident, $table:literal) => {
        impl Stored for $row {
            const TABLE: &'static str = $table;
            const ONE: &'static str = concat!("select id, row from ", $table, " where id = ?1");
            const RANGE: &'static str = concat!(
                "select id, row from ",
                $table,
                " where id > ?1 and id < ?2 order by id limit ?3"
            );

            fn id(&self) -> Vec<u8> {
                id_of(&self.account, &self.key())
            }
        }

        impl Part for $row {
            type Key = $key;

            const FROM: &'static str = concat!(
                "select id, row from ",
                $table,
                " where id >= ?1 and id < ?2 order by id limit ?3"
            );
            const PUT: &'static str = concat!(
                "insert or replace into ",
                $table,
                "(id, row) values(?1, ?2)"
            );
            const DROP: &'static str = concat!("delete from ", $table, " where id = ?1");

            fn account(&self) -> AccountId {
                self.account
            }
        }
    };
}

part!(SpaceRowOf, SpaceRowKey, "reg_space_row");
part!(ShareRowOf, ShareRowKey, "reg_share_row");
part!(TeamRowOf, TeamRowKey, "reg_team_row");

/// The bytes of a link, a readable name or a request in the table that says whose it is: those of the key of its first
/// row.
fn share_id(id: &SharedId) -> Vec<u8> {
    to_vec(&match id {
        SharedId::Link(link) => ShareRowKey::Link(*link, LinkPart::Now),
        SharedId::Name(name) => ShareRowKey::Name(name.clone()),
        SharedId::Request(request) => ShareRowKey::Request(*request, RequestPart::Now),
    })
}

/// A table that says whose something is.
#[derive(Clone, Copy)]
struct Owners {
    table: &'static str,
    ask: &'static str,
    add: &'static str,
    end: &'static str,
}

const SPACES: Owners = Owners {
    table: "reg_space_owner",
    ask: "select account from reg_space_owner where id = ?1",
    add: "insert into reg_space_owner(id, account) values(?1, ?2)",
    end: "update reg_space_owner set account = ?2 where id = ?1",
};

const SHARES: Owners = Owners {
    table: "reg_share_owner",
    ask: "select account from reg_share_owner where id = ?1",
    add: "insert into reg_share_owner(id, account) values(?1, ?2)",
    end: "update reg_share_owner set account = ?2 where id = ?1",
};

impl SqlRegistry<'_> {
    fn owner(&self, owners: Owners, id: &[u8]) -> Result<Option<Owner>, StoreError> {
        let answer = self
            .conn
            .prepare_cached(owners.ask)
            .and_then(|mut ask| ask.query_row(params![id], |r| r.get(0)).optional());
        let found: Option<Vec<u8>> = self.ran(answer)?;
        found
            .map(|bytes| read_back(&bytes, owners.table))
            .transpose()
    }

    /// Whether `account` may write a row about `id`. When nobody has the id yet and the row is one with which something
    /// begins, the account has it from now on.
    fn has(
        &self,
        account: &AccountId,
        owners: Owners,
        id: &[u8],
        begins: bool,
    ) -> Result<bool, StoreError> {
        match self.owner(owners, id)? {
            Some(owner) => Ok(owner.is(account)),
            None if begins => {
                let owner = to_vec(&Owner::Account(*account));
                self.run(owners.add, params![id, owner])?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub(super) fn put_space_row(&self, row: &SpaceRowOf) -> Result<(), StoreError> {
        let key = row.key();
        if let Some(space) = key.space() {
            let begins = key.begins().is_some();
            if !self.has(&row.account, SPACES, &to_vec(&space), begins)? {
                return Err(StoreError::NotItsSpace);
            }
        }
        self.put_guest(as_guest::said_by(row))?;
        self.put_part(row)
    }

    pub(super) fn put_share_row(&self, row: &ShareRowOf) -> Result<(), StoreError> {
        let key = row.key();
        if !self.has(&row.account, SHARES, &share_id(&key.id()), key.begins())? {
            return Err(StoreError::NotItsShare);
        }
        self.put_part(row)
    }

    pub(super) fn put_part<P: Part>(&self, row: &P) -> Result<(), StoreError> {
        self.run(P::PUT, params![row.id(), to_vec(row)])
    }

    /// The space belongs to nobody from now on, and its number is never given out again.
    pub(super) fn nobody_has_space(&self, space: &SpaceId) -> Result<(), StoreError> {
        let nobody = to_vec(&Owner::Nobody);
        self.run(SPACES.end, params![to_vec(space), nobody])
    }

    /// The same for a link, a readable name or a request.
    pub(super) fn nobody_has_share(&self, id: &SharedId) -> Result<(), StoreError> {
        let nobody = to_vec(&Owner::Nobody);
        self.run(SHARES.end, params![share_id(id), nobody])
    }

    /// Takes a row away. Whose the space, the link or the request is stays written down.
    pub(super) fn drop_part<P: Part>(
        &self,
        account: &AccountId,
        key: &P::Key,
    ) -> Result<(), StoreError> {
        self.run(P::DROP, params![id_of(account, key)])
    }

    pub(super) fn part<P: Part>(
        &self,
        account: &AccountId,
        key: &P::Key,
    ) -> Result<Option<P>, StoreError> {
        self.one(&id_of(account, key))
    }

    /// The rows of an account from there on, in the order of their keys.
    pub(super) fn parts_from<P: Part>(
        &self,
        account: &AccountId,
        from: Bound<&P::Key>,
        limit: EntriesLimit,
    ) -> Result<Vec<P>, StoreError> {
        let (ask, from) = match from {
            Bound::Included(key) => (P::FROM, id_of(account, key)),
            Bound::Excluded(key) => (P::RANGE, id_of(account, key)),
            Bound::Unbounded => (P::RANGE, to_vec(account)),
        };
        let to = [to_vec(account).as_slice(), &PAST_EVERY_ID].concat();
        let most = i64::try_from(limit.get()).unwrap_or(i64::MAX);
        self.listed(ask, params![from, to, most], |row: &P| {
            row.account() == *account
        })
    }

    pub(super) fn owner_of_space(&self, space: &SpaceId) -> Result<Option<Owner>, StoreError> {
        self.owner(SPACES, &to_vec(space))
    }

    pub(super) fn owner_of_share(&self, id: &SharedId) -> Result<Option<Owner>, StoreError> {
        self.owner(SHARES, &share_id(id))
    }

    /// The bytes that count against the plan of an account: those of its objects, without what stands on the account of
    /// a share.
    pub(super) fn stored_by(&self, account: &AccountId) -> Result<ByteCount, StoreError> {
        let used = owner_used_tx(self.conn, Bucket::of(account).as_str());
        self.told(used).map(ByteCount::new)
    }
}

#[cfg(test)]
#[path = "../registry_parts_test.rs"]
mod tests;
