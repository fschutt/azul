//! The deletion of an account in SQLite: its own rows, and the statements that take the rows of the account out.
//!
//! What goes, when and in which order is said by `azlin_registry::erase`. These are the only statements that delete a member, a device, a
//! group, a row of a space or of a link, or an entry of a signed list. The commit refuses them for an account whose deletion is not under
//! way ([`azlin_registry::erase_rows::check_taken`]).

use std::ops::Bound;

use azlin_regbase::{AccountId, ObjectName, SpaceId};
use azlin_registry::as_guest;
use azlin_registry::canon::to_vec;
use azlin_registry::entries::{EntryKey, LogOf};
use azlin_registry::erase_rows::{erasing, EraseRow, EraseRowKey, TakeOut, Taken};
use azlin_registry::share_rows::ShareRowOf;
use azlin_registry::space_rows::SpaceRowOf;
use azlin_registry::sync_rows::{ObjectAt, ObjectFact};
use azlin_registry::{PageLimit, StoreError};
use azlin_wire::verbs::ObjectClass;
use rusqlite::params;

use super::super::db::moves::GIVEN_UP;
use super::{entry_id, rows_of, SqlRegistry, Stored};
use crate::s3d::feed::rows::forget;
use crate::s3d::native::names::Shelf;

/// In the order of the names: packs, the parts of the repository, files that came in. A pack with the records of a conversation is among the
/// packs.
const CLASSES: [ObjectClass; 3] = [
    ObjectClass::Pack,
    ObjectClass::Repository,
    ObjectClass::Drop,
];

impl SqlRegistry<'_> {
    pub(super) fn erase_rows_from(
        &self,
        from: Bound<&EraseRowKey>,
        limit: PageLimit,
    ) -> Result<Vec<EraseRow>, StoreError> {
        const FROM: &str = "select id, row from reg_erase_row where id >= ?1 order by id limit ?2";
        const BEHIND: &str = "select id, row from reg_erase_row where id > ?1 order by id limit ?2";
        let (ask, from) = match from {
            Bound::Included(key) => (FROM, to_vec(key)),
            Bound::Excluded(key) => (BEHIND, to_vec(key)),
            // no bytes at all sort before every id
            Bound::Unbounded => (BEHIND, Vec::new()),
        };
        self.listed(ask, params![from, rows_of(limit)], |_: &EraseRow| true)
    }

    pub(super) fn is_being_erased(&self, account: &AccountId) -> Result<bool, StoreError> {
        Ok(erasing(self, *account)?.is_some())
    }

    pub(super) fn put_erase_row(&self, row: &EraseRow) -> Result<(), StoreError> {
        self.run(
            "insert or replace into reg_erase_row(id, row) values(?1, ?2)",
            params![row.id(), to_vec(row)],
        )
    }

    pub(super) fn drop_erase_row(&self, key: &EraseRowKey) -> Result<(), StoreError> {
        self.run(
            "delete from reg_erase_row where id = ?1",
            params![to_vec(key)],
        )
    }

    pub(super) fn take_out(&self, out: &TakeOut) -> Result<(), StoreError> {
        let account = out.account();
        match out.what() {
            Taken::Account => {
                self.run(
                    "delete from reg_account where id = ?1",
                    params![to_vec(&account)],
                )?;
                // what its devices were to hear: numbers of spaces, devices and file requests
                self.ran(forget(self.conn, &account))
            }
            Taken::AccountLog => self.run(
                "delete from reg_account_log where account = ?1",
                params![to_vec(&account)],
            ),
            Taken::Member(member) => self.run(
                "delete from reg_member where id = ?1",
                params![to_vec(&(account, *member))],
            ),
            Taken::Device(device) => self.run(
                "delete from reg_device where id = ?1 and account = ?2",
                params![to_vec(device), to_vec(&account)],
            ),
            Taken::Group(group) => self.run(
                "delete from reg_group where id = ?1",
                params![to_vec(&(account, *group))],
            ),
            Taken::SpaceRow(key) => {
                self.drop_part::<SpaceRowOf>(&account, key)?;
                self.put_guest(as_guest::taken(key))?;
                match key.begins() {
                    Some(space) => self.nobody_has_space(&space),
                    None => Ok(()),
                }
            }
            Taken::ShareRow(key) => {
                self.drop_part::<ShareRowOf>(&account, key)?;
                if key.begins() {
                    return self.nobody_has_share(&key.id());
                }
                Ok(())
            }
            Taken::Entries { space, through } => {
                let log = LogOf::Space(*space);
                let last = EntryKey { log, seq: *through };
                self.run(
                    "delete from reg_log_entry where id >= ?1 and id <= ?2",
                    params![
                        entry_id(&account, &EntryKey::first_of(log)),
                        entry_id(&account, &last)
                    ],
                )
            }
            Taken::Mark(space) => self.run(
                "delete from reg_log_mark where id = ?1",
                params![to_vec(&(account, LogOf::Space(*space)))],
            ),
        }
    }

    /// The objects of a space behind `after`, in the order of their names. One that nobody can bring back any more is not among them.
    pub(super) fn objects_behind(
        &self,
        account: &AccountId,
        space: &SpaceId,
        after: Option<&ObjectName>,
        limit: PageLimit,
    ) -> Result<Vec<(ObjectName, ObjectFact)>, StoreError> {
        let mut found = Vec::new();
        for class in CLASSES {
            let shelf = Shelf::of(account, space, class);
            let from = match after {
                None => shelf.prefix().to_owned(),
                Some(name) if class_of(name) < class_of_shelf(class) => shelf.prefix().to_owned(),
                Some(name) if class_of(name) == class_of_shelf(class) => shelf.key(name),
                Some(_) => continue,
            };
            let left = limit.get().saturating_sub(found.len());
            let Ok(most) = PageLimit::new(left) else {
                break;
            };
            for key in self.keys_behind(&shelf, &from, most)? {
                // a key that this program did not make: somebody has to look at it before the rows go
                let name = shelf
                    .name(&key)
                    .ok_or(StoreError::Corrupt("the name of an object"))?;
                let at = ObjectAt {
                    account: *account,
                    space: *space,
                    name,
                };
                let fact = self
                    .object_of(&at)?
                    .ok_or(StoreError::Corrupt("an object without a version"))?;
                found.push((at.name, fact));
            }
        }
        Ok(found)
    }

    fn keys_behind(
        &self,
        shelf: &Shelf,
        from: &str,
        limit: PageLimit,
    ) -> Result<Vec<String>, StoreError> {
        // The prefix ends with a slash, and a zero is the sign behind the slash. So this is the first text behind all keys of the shelf.
        let to = format!("{}0", shelf.prefix().trim_end_matches('/'));
        let answer = self
            .conn
            .prepare_cached(
                "select distinct key from objects where bucket = ?1 and key > ?2 and key < ?3 \
                 and (deleted_at is null or deleted_at > ?4) order by key limit ?5",
            )
            .and_then(|mut ask| {
                let page = params![shelf.bucket().as_str(), from, to, GIVEN_UP, rows_of(limit)];
                let keys = ask.query_map(page, |r| r.get(0))?;
                keys.collect()
            });
        self.ran(answer)
    }
}

/// The place of the kind of a name in [`CLASSES`].
const fn class_of(name: &ObjectName) -> u8 {
    match name {
        ObjectName::Pack { .. } => 0,
        ObjectName::Repository { .. } => 1,
        ObjectName::Drop { .. } => 2,
    }
}

const fn class_of_shelf(class: ObjectClass) -> u8 {
    match class {
        ObjectClass::Pack | ObjectClass::Records => 0,
        ObjectClass::Repository => 1,
        ObjectClass::Drop => 2,
    }
}

#[cfg(test)]
#[path = "erase_test.rs"]
mod tests;
