//! `restore_get`: the signed record of a restore of the whole storage, for anybody.
//!
//! *Example:* the storage was set back to a copy in March. Every new entry carries the number of that restore, and a device believes a number
//! only with the record that the operator signed. Bob opens an account in April and has no space yet, so he cannot ask with `object_get`. He asks
//! here, before he writes his first entry.
//!
//! That there was a restore is no secret: its number stands in every signed head. How far the log of a team went is one. So the record shows
//! that row to whoever may read this log, and to nobody else.
//!
//! In a space there is one more reason to have it. Carol of another company is a guest in Anna's folder, and the entries of its member list name places
//! in the logs of both companies. Whether such an entry is from before the restore Anna's device finds out with the row of Carol's company. So whoever
//! reads in the space gets the row of every account that its list names.

use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_registry::check::may;
use azlin_registry::dispatch::team_log::TeamStates;
use azlin_registry::restore::newest_of_storage;
use azlin_registry::restore::teams::{row_of_team, team_in_space, TeamInSpace};
use azlin_registry::sync_rows::{SignedRow, SyncFact, SyncRowKey, CLUSTER};
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::RestoreEpoch;
use azlin_wire::head::Header as _;
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::{
    RestoreFound, RestoreGet, RestoreGetAnswer, RestoreOf, RestoredRow, SignedRestore, WhoseRow,
};

use super::allowed::{may as rights, About, Allowed, Asked, Asker, May, Right, Whether};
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
    allowed: Allowed<S, rights::Anybody>,
    ask: RestoreGet,
) -> Result<Reply<S>, Refused> {
    allowed.catch_up().await?;
    match allowed.restore(ask.number).await? {
        Some(record) => here(&record),
        None => not_there(),
    }
}

/// The same with the row of an account that the member list of a space names.
pub(super) async fn restore_get_in_space<S: Store>(
    allowed: Allowed<S, rights::Read>,
    ask: RestoreGet,
) -> Result<Reply<S>, Refused> {
    let WhoseRow::InSpace { account, .. } = ask.of else {
        log::error!(target: "azlin::native", "azlin/1: a question without a space came to the handler for one with a space");
        return Err(Refused::NotReadable);
    };
    allowed.lets_read()?;
    allowed.catch_up().await?;
    match allowed.restore_in_space(account, ask.number).await? {
        InSpace::Record(record) => here(&record),
        InSpace::NoRestore => not_there(),
        InSpace::NotNamed => Err(Refused::OutOfScope),
    }
}

fn here<S: Store>(record: &SignedRestore) -> Result<Reply<S>, Refused> {
    let found = RestoreFound::Here;
    let answer = RestoreGetAnswer { found };
    Reply::document(answer, "the record of a restore", record)
}

fn not_there<S: Store>() -> Result<Reply<S>, Refused> {
    Reply::header(RestoreGetAnswer {
        found: RestoreFound::NotThere,
    })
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
    let Some(record) = of_the_storage(rows, number)? else {
        return Ok(None);
    };
    let row = match whose_log(rows, teams, asker, now)? {
        Some(account) => row_of_team(rows, &account, record.number)?,
        None => None,
    };
    with_the_row(record, row).map(Some)
}

/// What a space says about a restore of the whole storage and one account.
#[derive(Debug)]
pub(super) enum InSpace {
    /// With the row of the account. Without one: the account is younger than the copy.
    Record(Box<SignedRestore>),
    /// There was no restore of the whole storage with this number.
    NoRestore,
    /// The member list of the space does not name the account.
    NotNamed,
}

/// The record of a restore for somebody who reads the space of `owner`, with the row about the team log of `account`.
///
/// # Errors
/// The rows cannot be read. That is never "there was none".
pub(super) fn record_in_space(
    rows: &dyn RegistryRead,
    owner: &AccountId,
    space: &SpaceId,
    account: &AccountId,
    number: Setting<RestoreEpoch>,
) -> Result<InSpace, StoreError> {
    let Some(record) = of_the_storage(rows, number)? else {
        return Ok(InSpace::NoRestore);
    };
    let row = match team_in_space(rows, owner, space, account, record.number)? {
        TeamInSpace::Row(row) => Some(*row),
        TeamInSpace::NoRow => None,
        TeamInSpace::NotNamed => return Ok(InSpace::NotNamed),
    };
    with_the_row(record, row).map(|record| InSpace::Record(Box::new(record)))
}

/// The record of the restore with this number, or of the newest one, when it was one of the whole storage.
fn of_the_storage(
    rows: &dyn RegistryRead,
    number: Setting<RestoreEpoch>,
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
    Ok(record.filter(|record| match record.of {
        RestoreOf::Storage => true,
        // it names the space
        RestoreOf::Space { .. } => false,
    }))
}

fn with_the_row(
    record: SignedRestore,
    row: Option<RestoredRow>,
) -> Result<SignedRestore, StoreError> {
    let shown = List::new(row.into_iter().collect());
    Ok(SignedRestore {
        shown: shown.ok_or(StoreError::Corrupt("a restore with too many rows"))?,
        ..record
    })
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
