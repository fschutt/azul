//! What follows from a change of a member list: the rows that say how the space is now, the keys that somebody gets no more, and what the devices
//! hear. The same follows when an order that waited begins to count.

use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_spaces::{
    Grantee, Judged, SpaceDelta, SpaceEffects, SpaceNotice, SpaceState, StopServing,
};

use super::lists;
use crate::apply::ApplyCtx;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::space_rows::{
    each_space_row, Droppable, Further, KeyFor, SpaceFact, SpacePart, SpaceRowKey, SpaceRowOf, Took,
};
use crate::store::{Change, RegistryRead};

/// The next time at which an order of this list that waits begins to count.
pub(super) fn next_due(list: &SpaceState) -> Option<LeaderTime> {
    list.waiting().map(|waiting| waiting.counts_from).min()
}

/// The rows of the space as they are now. The one that says what the space is comes first, because the store takes no other row of a new space
/// before it.
pub(super) fn follows(
    view: &impl RegistryRead,
    now: &SpaceState,
    effects: &SpaceEffects,
) -> Result<Vec<Change>, ApplyError> {
    let (account, space) = (now.account(), now.id());
    let put = |fact| Change::PutSpaceRow(SpaceRowOf { account, fact });
    let row = now
        .row()
        .ok_or_else(|| Invariant::new("space_without_a_row"))?;
    let mut changes = vec![put(SpaceFact::Now(row))];
    for row in &effects.rows {
        match row {
            SpaceDelta::Grant(grant) => {
                changes.push(put(SpaceFact::Grant(space, grant.clone())));
            }
            // Whoever works the list out again has to know how the wait ended.
            SpaceDelta::WaitingOver { place, how } => {
                let took = lists::took(view, &account, &space, place.seq)?;
                let judged = Judged {
                    wait: Some(*how),
                    ..took.judged
                };
                changes.push(put(SpaceFact::Took(space, Took { judged, ..took })));
            }
            // It is the first of these rows already.
            SpaceDelta::Space(_)
            // The state of the list has them, and nobody asks for them without it.
            | SpaceDelta::Request(_)
            | SpaceDelta::LogEnd(_)
            | SpaceDelta::Waiting(_) => {}
        }
    }
    for stop in &effects.stop_serving {
        changes.extend(keys_that_go(view, &account, &space, stop)?);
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

/// What the devices hear.
pub(super) fn events(
    ctx: &ApplyCtx,
    account: AccountId,
    space: SpaceId,
    effects: &SpaceEffects,
) -> Vec<DerivedEvent> {
    let event = |kind, subject, audience| DerivedEvent {
        kind,
        account,
        subject,
        audience,
        index: ctx.index,
    };
    // Whoever may not read the space is left out by the server that he listens to.
    let readers = Audience::AllDevicesOfAccount;
    let notices = effects.notices.iter().map(|notice| match *notice {
        SpaceNotice::LogAppended { space, op: _ } => {
            event(EventKind::LogAppended, EventSubject::Space(space), readers)
        }
        SpaceNotice::KeyEpoch { space, epoch } => event(
            EventKind::KeyEpoch,
            EventSubject::SpaceKey { space, epoch },
            readers,
        ),
    });
    // Whoever is out is no reader any more, and his devices have to hear that they are to forget the space.
    let out = effects
        .stop_serving
        .iter()
        .filter_map(|stop| match stop.to {
            Grantee::Member(member) => Some(event(
                EventKind::Revoked,
                EventSubject::Space(space),
                Audience::MemberDevices(member),
            )),
            Grantee::External { .. } | Grantee::Group(_) | Grantee::Capability(_) => None,
        });
    notices.chain(out).collect()
}
