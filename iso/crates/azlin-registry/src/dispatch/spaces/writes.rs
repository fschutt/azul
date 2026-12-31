//! What follows from a change of a member list: the rows that say how the space is now, and the keys that somebody gets no more. The same follows when
//! an order that waited begins to count.

use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_spaces::{Judged, SpaceDelta, SpaceEffects, SpaceState, StopServing};

use super::lists;
use super::refused::Refused;
use super::take::{broken, failed, Stop};
use crate::dispatch::requests::{self, NumberTaken};
use crate::error::StoreError;
use crate::space_rows::{
    each_space_row, Droppable, Further, KeyFor, SpaceFact, SpacePart, SpaceRowKey, SpaceRowOf, Took,
};
use crate::store::{Change, RegistryRead};

/// The next time at which an order of this list that waits begins to count.
pub(super) fn next_due(list: &SpaceState) -> Option<LeaderTime> {
    list.waiting().map(|waiting| waiting.counts_from).min()
}

/// The end of the first wait in this list that is still open at `until`, a time on which the servers agreed ([`crate::apply::settles_to`]).
///
/// The mark of the list does not say it ([`crate::entries::LogMark`]). Example: the rows of this list contradict each other, so the regular work looks
/// at it again an hour later, and that hour stands in the mark. The wait ends when it ends all the same, for each device that reads the list.
pub(super) fn next_end(list: &SpaceState, until: LeaderTime) -> Option<LeaderTime> {
    let ends = list.waiting().map(|waiting| waiting.counts_from);
    ends.filter(|end| *end > until).min()
}

/// The rows of the space as they are now. The one that says what the space is comes first, because the store takes no other row of a new space
/// before it.
///
/// It refuses only one thing, a file request with the number of another one ([`Refused::NumberTaken`]).
pub(super) fn follows(
    view: &impl RegistryRead,
    now: &SpaceState,
    effects: &SpaceEffects,
) -> Result<Vec<Change>, Stop> {
    let (account, space) = (now.account(), now.id());
    let put = |fact| Change::PutSpaceRow(SpaceRowOf { account, fact });
    let row = now.row().ok_or_else(|| broken("space_without_a_row"))?;
    let mut changes = vec![put(SpaceFact::Now(row))];
    for row in &effects.rows {
        match row {
            SpaceDelta::Grant(grant) => {
                changes.push(put(SpaceFact::Grant(space, grant.clone())));
            }
            // Whoever works the list out again has to know how the wait ended.
            SpaceDelta::WaitingOver { place, how } => {
                let took = lists::took(view, &account, &space, place.seq).map_err(failed)?;
                let judged = Judged {
                    wait: Some(*how),
                    ..took.judged
                };
                changes.push(put(SpaceFact::Took(space, Took { judged, ..took })));
            }
            // Whoever sends files is asked by this row. It knows how many came in already, and through which link.
            SpaceDelta::Request(row) => {
                let row = requests::written(view, account, space, row.clone()).map_err(failed)?;
                changes.push(row.map_err(|NumberTaken| Refused::NumberTaken)?);
            }
            // It is the first of these rows already.
            SpaceDelta::Space(_)
            // The state of the list has them, and nobody asks for them without it.
            | SpaceDelta::LogEnd(_)
            | SpaceDelta::Waiting(_) => {}
        }
    }
    for stop in &effects.stop_serving {
        changes.extend(keys_that_go(view, &account, &space, stop).map_err(failed)?);
    }
    Ok(changes)
}

/// The keys that somebody gets no more.
fn keys_that_go(
    view: &impl RegistryRead,
    account: &AccountId,
    space: &SpaceId,
    stop: &StopServing,
) -> Result<Vec<Change>, StoreError> {
    let to = KeyFor::Somebody(stop.to);
    let mut changes = Vec::new();
    let from = SpaceRowKey::Of(*space, SpacePart::first_key(to));
    each_space_row(view, account, from, |row| {
        let SpaceRowKey::Of(of, SpacePart::Key { to: whose, place }) = row.key() else {
            return Ok(Further::Enough);
        };
        if of != *space || whose != to || place.epoch > stop.through {
            return Ok::<Further, StoreError>(Further::Enough);
        }
        changes.push(Change::DropSpaceRow {
            account: *account,
            space: *space,
            which: Droppable::Key { to: stop.to, place },
        });
        Ok(Further::Yes)
    })?;
    Ok(changes)
}

#[cfg(test)]
#[path = "writes_test.rs"]
mod tests;
