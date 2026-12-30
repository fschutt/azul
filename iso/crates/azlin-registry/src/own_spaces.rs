//! In which spaces somebody has a role now: his own ones, those of his groups, and those of other accounts in which he is a guest.
//!
//! Example: Anna loses her only laptop and comes back with the code that she had printed. She is in her account again, and no program of hers knows the
//! number of any space. This names them.
//!
//! ```text
//!  the spaces of his account ───┐
//!                               ├──► each one: may he do anything there? ──► the list
//!  the ones that let him in ────┘            (check::may)
//! ```
//!
//! Every space is asked about like the question of a phone that opens it. So whoever was taken out does not find it here, and an app finds the spaces
//! of its grants. An owner without a role in a space does not find it either: he is no reader there. Only the list in [`no_manager`] shows him the
//! spaces of the account that nobody takes care of.

use std::cmp::min;

use azlin_contract::native::Right;
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_spaces::SpaceRow;
use azlin_wire::limits::SPACES_MOST;
use azlin_wire::verbs::{OwnSpace, Rest, SpaceIs};

use crate::check::{may, About, Asker, May, Whether};
use crate::dispatch::team_log::TeamStates;
use crate::entries::EntriesLimit;
use crate::error::StoreError;
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::{PageLimit, RegistryRead};

pub mod no_manager;

/// A part of the list, or why he hears none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnSpaces {
    /// In the order of the numbers. When there is more, the next question names the last one.
    Part { spaces: Vec<OwnSpace>, rest: Rest },
    /// His credential does not count any more, or it is no credential of a person or an app. It is never [`May::Yes`].
    MayNot(May),
}

/// The spaces behind `after` in which somebody has a role at `now`.
///
/// # Errors
///
/// A row could not be read. That is never "he has none".
pub fn own_spaces(
    rows: &dyn RegistryRead,
    teams: &dyn TeamStates,
    asker: &Asker,
    after: Option<SpaceId>,
    now: LeaderTime,
) -> Result<OwnSpaces, StoreError> {
    let asks = |about| {
        let whether = Whether {
            asker: asker.clone(),
            right: Right::Own,
            about,
        };
        may(rows, teams, &whether, now)
    };
    let who = match (asker, asks(About::Account)?) {
        (Asker::Known(known), May::Yes(_)) => known.who,
        (Asker::Known(_), may_not) => return Ok(OwnSpaces::MayNot(may_not)),
        // the right is for somebody who said who he is
        (Asker::Stranger | Asker::OtherNode, _) => return Ok(OwnSpaces::MayNot(May::Smaller)),
    };

    let mut spaces = Vec::new();
    let mut last = after;
    loop {
        let own = next_space(rows, &who.account, last.as_ref())?;
        let page =
            rows.spaces_as_guest(&who.account, &who.member, last.as_ref(), PageLimit::ONE)?;
        let space = match (own, page.first().copied()) {
            (Some(own), Some(other)) => min(own, other),
            (Some(space), None) | (None, Some(space)) => space,
            (None, None) => {
                let rest = Rest::End;
                return Ok(OwnSpaces::Part { spaces, rest });
            }
        };
        if spaces.len() >= SPACES_MOST as usize {
            let rest = Rest::More;
            return Ok(OwnSpaces::Part { spaces, rest });
        }
        // A store that names one twice would never come to an end.
        if last.is_some_and(|last| space <= last) {
            return Err(StoreError::Corrupt(
                "the spaces of somebody did not advance",
            ));
        }
        last = Some(space);
        match asks(About::Space(space))? {
            May::Yes(yes) => {
                let owner = yes.owner.ok_or(StoreError::Corrupt("a space of nobody"))?;
                spaces.push(OwnSpace {
                    space,
                    account: owner,
                    state: state_of(&row_of(rows, &owner, space)?, now),
                });
            }
            May::Never | May::Smaller | May::Ended => {}
            // these three are about whoever asks, and not about the space
            may_not @ (May::Behind | May::Expired | May::Revoked(_)) => {
                return Ok(OwnSpaces::MayNot(may_not))
            }
        }
    }
}

/// The first space of an account behind this one, whoever may read it. A space has many rows, and this reads one of them.
///
/// # Errors
///
/// The rows could not be read.
pub fn next_space(
    rows: &dyn RegistryRead,
    account: &AccountId,
    after: Option<&SpaceId>,
) -> Result<Option<SpaceId>, StoreError> {
    let Some(from) = first_behind(after) else {
        return Ok(None);
    };
    let page = rows.space_rows_page(account, &from, EntriesLimit::new(1)?)?;
    Ok(page.first().and_then(|row| row.key().space()))
}

/// Where the first space behind this one can begin. `None`: there is no higher number.
fn first_behind(after: Option<&SpaceId>) -> Option<SpaceRowKey> {
    let first = match after {
        None => SpaceId::from_bytes([0; 16]),
        Some(after) => {
            let next = u128::from_be_bytes(*after.as_bytes()).checked_add(1)?;
            SpaceId::from_bytes(next.to_be_bytes())
        }
    };
    Some(SpaceRowKey::Of(first, SpacePart::Now))
}

fn row_of(
    rows: &dyn RegistryRead,
    owner: &AccountId,
    space: SpaceId,
) -> Result<SpaceRow, StoreError> {
    let key = SpaceRowKey::Of(space, SpacePart::Now);
    match rows.space_row(owner, &key)?.map(|row| row.fact) {
        Some(SpaceFact::Now(row)) => Ok(row),
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..),
        )
        | None => Err(StoreError::Corrupt("a space without its row")),
    }
}

fn state_of(space: &SpaceRow, now: LeaderTime) -> SpaceIs {
    match space.archived_at {
        Some(since) if since <= now => SpaceIs::Archived { since },
        Some(_) | None => SpaceIs::InUse,
    }
}

#[cfg(test)]
#[path = "own_spaces_test.rs"]
mod tests;
