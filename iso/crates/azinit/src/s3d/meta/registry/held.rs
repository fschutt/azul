//! What an account holds after its objects have moved.
//!
//! *Example:* nobody pays for Anna's account. She deletes half of her files, and from that entry of the log on her row says that
//! the account holds the other half. The rule stands in [`azlin_registry::account::moved`]. The bytes are counted here, in the step in
//! which the tables of the objects change, whatever the reason was: an order of Anna, a restore, or the regular work.

use std::collections::BTreeMap;

use azlin_regbase::{AccountId, ObjectName};
use azlin_registry::account::{moved, FilesMoved};
use azlin_registry::sync_rows::{ObjectAt, ObjectChange, ObjectSeen, OTHER_OBJECT};
use azlin_registry::{Change, RegistryRead, StoreError};
use azlin_seams::ByteCount;

use super::super::db::moves;
use super::SqlRegistry;
use crate::s3d::native::mark::{Holds, Mark};
use crate::s3d::native::names::Place;

/// An account whose objects go or come back in this commit.
pub(super) struct Moving {
    account: AccountId,
    files: FilesMoved,
    /// What it had stored before.
    before: ByteCount,
}

impl SqlRegistry<'_> {
    /// The accounts whose objects these changes move. It is asked before the first of them is written.
    pub(super) fn moving(&self, changes: &[Change]) -> Result<Vec<Moving>, StoreError> {
        let mut accounts: BTreeMap<AccountId, FilesMoved> = BTreeMap::new();
        for change in changes {
            let Change::ChangeObject(change) = change else {
                continue;
            };
            let files = accounts.entry(change.at.account).or_default();
            let length = change.was.length;
            match way_of(change) {
                Way::Goes if self.is_a_file(&change.at)? => {
                    files.gone = files.gone.saturating_add(length);
                }
                Way::Comes if self.is_a_file(&change.at)? => {
                    files.came = files.came.saturating_add(length);
                }
                Way::Goes | Way::Comes | Way::Stays => {}
            }
        }
        let accounts = accounts.into_iter().map(|(account, files)| {
            Ok(Moving {
                account,
                files,
                before: self.stored_by(&account)?,
            })
        });
        accounts.collect()
    }

    /// Whether the object is a file, and so came in under the plan. The other ones came in with the little more that an account has for its
    /// entries: the parts of the index and the packs with old messages. What they are is read from the same mark by which their room was given.
    fn is_a_file(&self, at: &ObjectAt) -> Result<bool, StoreError> {
        match at.name {
            ObjectName::Pack { .. } | ObjectName::Drop { .. } => {}
            ObjectName::Repository { .. } => return Ok(false),
        }
        let place = Place::object(&at.account, &at.space, &at.name);
        let newest = moves::newest(self.conn, place.bucket().as_str(), place.key());
        // The change of an object that is not there is refused when it is written.
        let Some(newest) = self.told(newest)? else {
            return Err(OTHER_OBJECT);
        };
        match Mark::parse(&newest.etag) {
            Some(mark) => Ok(match mark.holds {
                Holds::Files => true,
                Holds::Records => false,
            }),
            None => Err(StoreError::Corrupt("an object that azlin/1 did not write")),
        }
    }

    /// Writes down what each of them holds, after all changes are written.
    pub(super) fn holds_now(&self, moving: &[Moving]) -> Result<(), StoreError> {
        for Moving {
            account,
            files,
            before,
        } in moving
        {
            // an account that was erased has no row and holds nothing
            let Some(row) = self.account(account)? else {
                continue;
            };
            let after = moved(row.clone(), *files, *before, self.stored_by(account)?);
            if after != row {
                self.put_account(&after)?;
            }
        }
        Ok(())
    }
}

/// What a change does to somebody who reads the object.
enum Way {
    Goes,
    Comes,
    /// He reads it afterwards as he did before, or he still cannot.
    Stays,
}

fn way_of(change: &ObjectChange) -> Way {
    let is_there = |seen| match seen {
        ObjectSeen::There => true,
        ObjectSeen::Hidden { .. } => false,
    };
    let after = change.after().is_some_and(|after| is_there(after.seen));
    match (is_there(change.was.seen), after) {
        (true, false) => Way::Goes,
        (false, true) => Way::Comes,
        (true, true) | (false, false) => Way::Stays,
    }
}

#[cfg(test)]
#[path = "../registry_held_test.rs"]
mod tests;
