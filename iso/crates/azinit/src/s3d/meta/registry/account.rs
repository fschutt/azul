//! An account of azlin/1 as this server's copy of the registry has it: its row, and the bytes that count against its plan.
//!
//! *Example:* Anna opens an account and stores her first photo. The first entry of her log makes the row, and the photo is
//! asked about twice: the server that she talks to looks before her photo comes, and the leader looks again in the state in
//! which he logs the entry. Both look here. The table `buckets` of the control database has no row for her account.

use azlin_proto::outcome::Read;
use azlin_regbase::{AccountId, LeaderTime, MetaGroupId};
use azlin_registry::check::{may, May, Whether};
use azlin_registry::RegistryRead;

use super::super::db::{retained_over, MetaDb, MetaError};
use super::super::sm::StateMachine;
use super::look::{in_one_state, look};
use super::SqlRegistry;
use crate::s3d::native::account::Account;
use crate::s3d::native::names::Bucket;
use crate::s3d::native::room::Used;

/// The account at the time `now`. `None`: this server has read of none with this number.
///
/// # Errors
/// The rows were not read. That is never "there is no such account".
pub async fn account(
    sm: &StateMachine,
    id: AccountId,
    now: LeaderTime,
) -> Result<Option<Account>, MetaError> {
    sm.read(move |db| in_the_state(db, &id, now)).await
}

/// Whether somebody may do something, and the account that has what he asks about. Both come from one state.
///
/// The account is the one that the registry names, and not the one of whoever asks: Bob reads a file of Anna's account, and
/// when hers is closed he reads nothing there, although his own is as good as ever. `None`: he may not, it is about no
/// account, or this server has not read of the account.
///
/// # Errors
/// The rows were not read. That is neither a yes nor a no.
pub async fn enters(
    sm: &StateMachine,
    whether: Whether,
    now: LeaderTime,
) -> Result<(May, Option<Account>), MetaError> {
    let read = sm.read(move |db| {
        let may = in_one_state(db, |rows| may(rows, db.checker.teams(), &whether, now))?;
        let owner = match &may {
            May::Yes(yes) => yes.owner,
            May::Never
            | May::Smaller
            | May::Ended
            | May::Behind
            | May::Expired
            | May::Revoked(_) => None,
        };
        let account = match owner {
            Some(owner) => in_the_state(db, &owner, now)?,
            None => None,
        };
        Ok((may, account))
    });
    read.await
}

/// The metadata group that has the account. `None`: this server has read of none with this number.
///
/// # Errors
/// The rows were not read.
pub async fn group_of(sm: &StateMachine, id: AccountId) -> Result<Option<MetaGroupId>, MetaError> {
    look(sm, move |rows| {
        Ok(rows.account(&id)?.map(|row| row.meta_group))
    })
    .await
}

/// [`account`] on a connection that somebody has begun to read with. The leader asks this for each entry that adds bytes.
///
/// # Errors
/// The rows were not read.
pub fn in_the_state(
    db: &MetaDb,
    id: &AccountId,
    now: LeaderTime,
) -> Result<Option<Account>, MetaError> {
    let rows = SqlRegistry::new(&db.conn);
    let Some(row) = rows.account(id).map_err(|error| rows.why(error))? else {
        return Ok(None);
    };
    let stored = rows.stored(id).map_err(|error| rows.why(error))?;
    let bucket = Bucket::of(id);
    let own = counted(db.held(bucket.as_str()), "what an account has")?;
    let retained = counted(db.retained(bucket.as_str()), "what an account has deleted")?;
    let plan = i64::try_from(row.quota.get()).unwrap_or(i64::MAX);
    let used = Used {
        own,
        beside: retained_over(plan, retained),
    };
    Ok(Some(Account::of(&row, stored, used, now)))
}

fn counted(read: Read<u64>, what: &str) -> Result<u64, MetaError> {
    read.required(what)
        .map_err(|why| MetaError::Unread(why.to_string()))
}

#[cfg(test)]
#[path = "../registry_account_test.rs"]
mod tests;
