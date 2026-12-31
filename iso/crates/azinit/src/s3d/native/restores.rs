//! `restore_get`: the signed record of a restore of the whole storage, for anybody.
//!
//! *Example:* the storage was set back to a copy in March. Every new entry carries the number of that restore, and a device believes a number
//! only with the record that the operator signed. Bob opens an account in April and has no space yet, so he cannot ask with `object_get`. He asks
//! here, before he writes his first entry.
//!
//! That there was a restore is no secret: its number stands in every signed head. How far the log of a team went is one. So the record shows
//! that row to whoever may read this log, and to nobody else.

use azlin_regbase::{AccountId, LeaderTime};
use azlin_registry::check::may;
use azlin_registry::dispatch::team_log::TeamStates;
use azlin_registry::restore::newest_of_storage;
use azlin_registry::sync_rows::{SignedRow, SyncFact, SyncRowKey, CLUSTER};
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::RestoreEpoch;
use azlin_wire::head::Header as _;
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::{
    RestoreFound, RestoreGet, RestoreGetAnswer, RestoreOf, RestoredRow, SignedRestore, Survived,
    WhoseRow,
};

use super::allowed::{About, Allowed, Asked, Asker, May, Right, Whether};
use super::answer::Refused;
use super::reply::Reply;
use super::store::Store;

impl Asked for RestoreGet {
    fn about(&self) -> About {
        match self.of {
            WhoseRow::Own => About::Account,
            WhoseRow::InSpace { space, .. } => About::Space(space),
        }
    }
}

/// Reads as far as the leader has read, and then looks. A server that is behind would say "there is none", and the first entry of a new account would
/// carry the number 0 and be refused.
pub(super) async fn restore_get<S: Store>(
    allowed: Allowed<S, super::allowed::may::Anybody>,
    ask: RestoreGet,
) -> Result<Reply<S>, Refused> {
    allowed.catch_up().await?;
    match allowed.restore(ask.number).await? {
        Some(record) => {
            let found = RestoreFound::Here;
            let answer = RestoreGetAnswer { found };
            Reply::document(answer, "the record of a restore", &record)
        }
        None => Reply::header(RestoreGetAnswer {
            found: RestoreFound::NotThere,
        }),
    }
}

/// The record of a restore of the whole storage, as `asker` may see it. `Unset` is the newest one. `None`: there is none with this number, or it is
/// that of the restore of one space, and its record would name the space.
///
/// # Errors
/// The rows cannot be read. That is never "there was none".
pub(super) fn record_for(
    rows: &dyn RegistryRead,
    teams: &dyn TeamStates,
    asker: &Asker,
    number: Setting<RestoreEpoch>,
    now: LeaderTime,
) -> Result<Option<SignedRestore>, StoreError> {
    let record = match number {
        Setting::Is(number) => for_all(rows, number)?,
        Setting::Unset => {
            let newest = newest_of_storage(rows)?;
            if newest == RestoreEpoch::ZERO {
                return Ok(None);
            }
            let record = for_all(rows, newest)?;
            Some(record.ok_or(StoreError::Corrupt("a restore without its record"))?)
        }
    };
    let Some(record) = record else {
        return Ok(None);
    };
    match record.of {
        RestoreOf::Storage => {}
        RestoreOf::Space { .. } => return Ok(None),
    }
    let row = match whose_log(rows, teams, asker, now)? {
        Some(account) => of_the_team(rows, &account, record.number)?,
        None => None,
    };
    let shown = List::new(row.into_iter().collect());
    Ok(Some(SignedRestore {
        shown: shown.ok_or(StoreError::Corrupt("a restore with too many rows"))?,
        ..record
    }))
}

/// The record with every signature that it has by now.
fn for_all(
    rows: &dyn RegistryRead,
    number: RestoreEpoch,
) -> Result<Option<SignedRestore>, StoreError> {
    let row = rows.sync_row(&CLUSTER, &SyncRowKey::Signed(number))?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::Signed(row)) => read(&row).map(Some),
        Some(_) => Err(OTHER_ROW),
    }
}

/// The row about the team log of this account. `None`: the account is younger than the copy.
fn of_the_team(
    rows: &dyn RegistryRead,
    account: &AccountId,
    number: RestoreEpoch,
) -> Result<Option<RestoredRow>, StoreError> {
    let row = rows.sync_row(account, &SyncRowKey::OfTeam(number))?;
    let record = match row.map(|row| row.fact) {
        None => return Ok(None),
        Some(SyncFact::OfTeam(row)) => read(&row)?,
        Some(_) => return Err(OTHER_ROW),
    };
    let is_of_this_log = |row: &&RestoredRow| match row.row {
        Survived::TeamLog { account: of, .. } => of == *account,
        Survived::SpaceChain { .. } | Survived::SpaceLog { .. } | Survived::EmptyLog { .. } => {
            false
        }
    };
    Ok(record.shown.as_slice().iter().find(is_of_this_log).cloned())
}

/// The account whose team log `asker` may read now. A member reads it, and so does somebody who comes back into his account and has no device yet. A guest
/// from another account, an app, somebody with a link and somebody whose credential is over do not.
fn whose_log(
    rows: &dyn RegistryRead,
    teams: &dyn TeamStates,
    asker: &Asker,
    now: LeaderTime,
) -> Result<Option<AccountId>, StoreError> {
    let known = match asker {
        Asker::Known(known) => known,
        Asker::Stranger | Asker::OtherNode => return Ok(None),
    };
    for right in [Right::Member, Right::Recovering] {
        let whether = Whether {
            asker: asker.clone(),
            right,
            about: About::Account,
        };
        if let May::Yes(_) = may(rows, teams, &whether, now)? {
            return Ok(Some(known.who.account));
        }
    }
    Ok(None)
}

const OTHER_ROW: StoreError = StoreError::Corrupt("another row in the place of a restore");

fn read(row: &SignedRow) -> Result<SignedRestore, StoreError> {
    SignedRestore::decode(&row.document).map_err(|_| StoreError::Corrupt("the record of a restore"))
}

#[cfg(test)]
#[path = "restores_test.rs"]
mod tests;
