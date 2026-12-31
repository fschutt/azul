//! What an account holds after its objects have moved.
//!
//! *Example:* nobody pays for Anna's account. She deletes half of her files, and from that entry of the log on her row says that
//! the account holds the other half. The rule stands in [`azlin_registry::account::moved`]. The bytes are counted here, in the step in
//! which the tables of the objects change, whatever the reason was: an order of Anna, a restore, or the regular work.

use std::collections::BTreeMap;

use azlin_regbase::{AccountId, ObjectName};
use azlin_registry::account::{moved, FilesMoved};
use azlin_registry::sync_rows::{ObjectChange, ObjectSeen};
use azlin_registry::{Change, RegistryRead, StoreError};
use azlin_seams::ByteCount;

use super::SqlRegistry;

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
            if let Change::ChangeObject(change) = change {
                count(accounts.entry(change.at.account).or_default(), change);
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

fn count(files: &mut FilesMoved, change: &ObjectChange) {
    match change.at.name {
        ObjectName::Pack { .. } | ObjectName::Drop { .. } => {}
        // an entry, a head or a part of the index
        ObjectName::Repository { .. } => return,
    }
    let is_there = |seen| match seen {
        ObjectSeen::There => true,
        ObjectSeen::Hidden { .. } => false,
    };
    let length = change.was.length;
    let was_there = is_there(change.was.seen);
    let stays = change.after().is_some_and(|after| is_there(after.seen));
    match (was_there, stays) {
        (true, false) => files.gone = files.gone.saturating_add(length),
        (false, true) => files.came = files.came.saturating_add(length),
        (true, true) | (false, false) => {}
    }
}

#[cfg(test)]
#[path = "../registry_held_test.rs"]
mod tests;
