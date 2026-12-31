//! How much of a team log is left after a restore of the whole storage.
//!
//! *Example:* Carol of another company is a guest in Anna's folder, and the storage was set back to a copy of Thursday. An entry of Carol says "my
//! company's log had 75 entries". Anna's device judges it only when it knows how many of them are left, and that stands in the row of Carol's
//! company in the record of the restore. The record that Anna's folder has shows only the rows about the folder and about her own company. So her
//! device asks for this one, and Carol's asks for the row of Anna's company.
//!
//! The row comes with its way to the root that the operator signed, so no server can make one up. It tells nobody anything new: the entries of the
//! member list name the places in these logs already. That holds only for the companies in the list, so nobody hears of another one.

use azlin_regbase::{AccountId, MemberId, SpaceId};
use azlin_seams::RestoreEpoch;
use azlin_spaces::Grantee;
use azlin_wire::verbs::{RestoredRow, Survived};

use super::read;
use crate::entries::EntriesLimit;
use crate::error::StoreError;
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::RegistryRead;
use crate::sync_rows::{SyncFact, SyncRowKey};

/// What somebody in a space hears about the team log of an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamInSpace {
    /// The end of the log in the copy, with its way to the signed root.
    Row(Box<RestoredRow>),
    /// The restore says nothing about this log, because the account was opened after the copy was made. It is the same when there is no restore of
    /// the storage with this number, so the caller looks for the record first.
    NoRow,
    /// The member list of the space does not name the account.
    NotNamed,
}

/// How much of the team log of `team` is left after the restore `number`, for somebody who may read the space of `account`.
///
/// `team` is the account that has the space, or one that has a guest in it or had one. A guest who is out counts too: his entries stay in the list, and
/// everybody who reads it later judges them.
///
/// # Errors
///
/// The rows cannot be read. That is never "there is none".
///
/// Caller: `restore_get` in a space.
pub fn team_in_space(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    team: &AccountId,
    number: RestoreEpoch,
) -> Result<TeamInSpace, StoreError> {
    if team != account && !had_a_guest(rows, account, space, team)? {
        return Ok(TeamInSpace::NotNamed);
    }
    let row = row_of_team(rows, team, number)?;
    Ok(row.map_or(TeamInSpace::NoRow, |row| TeamInSpace::Row(Box::new(row))))
}

/// The row about the team log of this account in the record of a restore. `None`: the account is younger than the copy, or there is no restore of the
/// storage with this number.
///
/// Whoever asks here has to know that he may have it: how far a team log goes is the business of its people.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: `restore_get`, for the own account of whoever asks.
pub fn row_of_team(
    rows: &(impl RegistryRead + ?Sized),
    team: &AccountId,
    number: RestoreEpoch,
) -> Result<Option<RestoredRow>, StoreError> {
    let row = rows.sync_row(team, &SyncRowKey::OfTeam(number))?;
    let record = match row.map(|row| row.fact) {
        None => return Ok(None),
        Some(SyncFact::OfTeam(row)) => read(&row)?,
        Some(_) => return Err(StoreError::Corrupt("another row in the place of a restore")),
    };
    let is_of_this_log = |shown: &&RestoredRow| match shown.row {
        Survived::TeamLog { account, .. } => account == *team,
        Survived::SpaceChain { .. } | Survived::SpaceLog { .. } | Survived::EmptyLog { .. } => {
            false
        }
    };
    let row = record.shown.as_slice().iter().find(is_of_this_log);
    let row = row.ok_or(StoreError::Corrupt(
        "a restore of a team log without its row",
    ))?;
    Ok(Some(row.clone()))
}

/// Whether somebody of `team` has a grant in the space, or had one. The row of a grant stays when it ends, and the rows of the guests lie sorted by
/// their accounts, so the first one from here on says it.
fn had_a_guest(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    team: &AccountId,
) -> Result<bool, StoreError> {
    let first = Grantee::External {
        account: *team,
        member: MemberId::from_bytes([0; 16]),
    };
    let from = SpaceRowKey::Of(*space, SpacePart::Grant(first));
    let page = rows.space_rows_page(account, &from, EntriesLimit::new(1)?)?;
    let Some(SpaceFact::Grant(of, grant)) = page.first().map(|row| &row.fact) else {
        return Ok(false);
    };
    Ok(match grant.grantee {
        Grantee::External { account, .. } => of == space && account == *team,
        Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => false,
    })
}

#[cfg(test)]
#[path = "teams_test.rs"]
mod tests;
