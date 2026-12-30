//! Deleting an object and bringing it back, and what still needs one.
//!
//! ```text
//!  there -> hidden (object_delete, until the history of the space is over) -> its bytes are gone
//!    ^        |
//!    +--------+  object_restore
//! ```
//!
//! An object goes only when all of this is true:
//!
//! - no lock and no hold lies on it, on the object itself or on its space,
//! - the newest state of the files does not need it, no link opens it, and no log has its old records in it,
//! - somebody named it before, or it is there for two weeks. Example: a laptop sends a pack and loses the network before it sends the state that
//!   needs the pack. Another device sees an object that nobody needs, and must not take it away.

use azlin_regbase::{AccountId, Named, ObjectName, SpaceId};
use azlin_wire::verbs::{Deleted, Held, NeededBy, Returned};

use super::heads::locked_by_the_rule;
use super::step::{after, object_row, Step, Stop, Thing, HIDDEN_LEAST};
use crate::error::StoreError;
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{
    ByHead, Gone, ObjectAt, ObjectMove, ObjectRow, ObjectSeen, Prepared, SpaceSync, SyncFact,
    SyncRow, Then,
};

/// What an order to delete does with one object.
pub(super) enum Deleting {
    /// This is the answer already, and the object stays as it is.
    Stays(Deleted),
    /// The object goes.
    Goes(Thing),
}

pub(super) fn may_go<V: RegistryRead>(
    step: &Step<'_, V>,
    named: &Named,
    sync: &SpaceSync,
) -> Result<Deleting, StoreError> {
    let stays = |why| Ok(Deleting::Stays(why));
    let Some(thing) = step.thing(&named.name)? else {
        return stays(Deleted::NotThere);
    };
    let same = thing.fact.hash == named.hash;
    match thing.fact.seen {
        ObjectSeen::Hidden { .. } if same => return stays(Deleted::Gone),
        ObjectSeen::Hidden { .. } => return stays(Deleted::NotThere),
        ObjectSeen::There if !same => {
            return stays(Deleted::Changed {
                hash: thing.fact.hash,
            })
        }
        ObjectSeen::There => {}
    }
    if let Some(held) = held(step, &thing.row, sync) {
        return stays(Deleted::Locked { held });
    }
    if let Some(by) = needed_by(&thing.row) {
        return stays(Deleted::StillNeeded { by });
    }
    let nobody_ever = thing.row.by_head == ByHead::Never;
    let old_enough = after(thing.fact.created, HIDDEN_LEAST);
    // A file that a stranger sent through a file request is complete when it is there.
    let of_a_state = !matches!(named.name, ObjectName::Drop { .. });
    if nobody_ever && of_a_state && old_enough > step.settled {
        return stays(Deleted::TooFresh { until: old_enough });
    }
    Ok(Deleting::Goes(thing))
}

/// Hides an object. Its bytes stay until its time is over.
pub(super) fn hide<V: RegistryRead>(step: &mut Step<'_, V>, thing: Thing) {
    let Thing { fact, row } = thing;
    let name = row.object.name.clone();
    step.move_object(&name, fact, ObjectMove::Hide { since: step.now });
    step.put_object(ObjectRow {
        gone: Gone::Hidden {
            since: step.now,
            until: step.comes_back_until(),
        },
        ..row
    });
}

/// What keeps an object. The hold comes first: it has no end that somebody could wait for.
pub(super) fn held<V: RegistryRead>(
    step: &Step<'_, V>,
    row: &ObjectRow,
    sync: &SpaceSync,
) -> Option<Held> {
    if sync.holds > 0 || row.holds > 0 {
        return Some(Held::LegalHold);
    }
    row.locks
        .until(step.settled)
        .map(|time| Held::Until { time })
}

/// What needs an object now. The state that a restore is just bringing back counts too: otherwise somebody deletes a file between two of its steps.
#[must_use]
pub fn needed_by(row: &ObjectRow) -> Option<NeededBy> {
    if row
        .prepared
        .is_some_and(|restore| restore.then == Then::Needed)
    {
        return Some(NeededBy::Head);
    }
    match row.by_head {
        ByHead::Needs { .. } => Some(NeededBy::Head),
        ByHead::Never | ByHead::Freed { .. } if row.links > 0 => Some(NeededBy::Link),
        ByHead::Never | ByHead::Freed { .. } => row.log.map(|_| NeededBy::Record),
    }
}

/// What an order to bring back does with one object.
pub(super) enum Returning {
    Stays(Returned),
    /// A restore that is not at its end has shown it. This is the row without the word that it is deleted again if the restore stops.
    StaysShown(ObjectRow),
    Comes(Thing),
}

pub(super) fn may_come<V: RegistryRead>(
    step: &Step<'_, V>,
    named: &Named,
) -> Result<Returning, StoreError> {
    let Some(thing) = step.thing(&named.name)? else {
        // Its bytes are gone. The row still says whether somebody ordered that.
        let row = step.object_row(&named.name)?;
        let row = row.filter(|row| row.object == *named);
        return Ok(Returning::Stays(match row.map(|row| row.gone) {
            Some(Gone::Erased { .. }) => Returned::Erased,
            None
            | Some(Gone::No | Gone::Hidden { .. } | Gone::Erasing { .. } | Gone::Purged { .. }) => {
                Returned::NotThere
            }
        }));
    };
    if thing.fact.hash != named.hash {
        return Ok(Returning::Stays(Returned::NotThere));
    }
    Ok(match (thing.fact.seen, thing.row.gone) {
        (ObjectSeen::There, _) => match thing.row.prepared {
            Some(prepared) if prepared.hidden.is_some() => {
                let prepared = Some(Prepared {
                    hidden: None,
                    ..prepared
                });
                Returning::StaysShown(ObjectRow {
                    prepared,
                    ..thing.row
                })
            }
            Some(_) | None => Returning::Stays(Returned::There),
        },
        (ObjectSeen::Hidden { .. }, Gone::Erasing { .. }) => Returning::Stays(Returned::Erased),
        // Its time may be over already. As long as the regular work has not come to it, it is there.
        (
            ObjectSeen::Hidden { .. },
            Gone::No | Gone::Hidden { .. } | Gone::Purged { .. } | Gone::Erased { .. },
        ) => Returning::Comes(thing),
    })
}

/// Everybody who may can read the object again.
pub(super) fn show<V: RegistryRead>(step: &mut Step<'_, V>, thing: Thing) {
    let Thing { fact, row } = thing;
    let name = row.object.name.clone();
    let to = ObjectMove::Show {
        entry: step.ctx.index,
        time: step.now,
    };
    step.move_object(&name, fact, to);
    step.put_object(ObjectRow {
        gone: Gone::No,
        ..row
    });
}

/// The rule of the space locks what is new. An object is new when it is needed for the first time.
pub(super) fn first_needed<V: RegistryRead>(step: &Step<'_, V>, row: &mut ObjectRow) {
    if row.by_head != ByHead::Never || row.log.is_some() {
        return;
    }
    if let Some(lock) = locked_by_the_rule(step.space.new_objects, step.now) {
        row.locks = row.locks.and(lock);
    }
}

// ---- links ----

/// Whether one more link opens an object, or one less.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkCount {
    More,
    Less,
}

/// The change of an object when a link begins or ends to open it. Nobody deletes an object that a link opens.
///
/// `None`: there is no object with this name and this hash, so a new link cannot open it. For a link that ends that is no fault.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: the orders about links, in the step that makes, changes or ends the link.
pub fn opened_by_a_link(
    rows: &(impl RegistryRead + ?Sized),
    account: AccountId,
    space: SpaceId,
    named: &Named,
    count: LinkCount,
) -> Result<Option<Change>, StoreError> {
    let at = ObjectAt {
        account,
        space,
        name: named.name.clone(),
    };
    let there = rows
        .object(&at)?
        .is_some_and(|fact| fact.hash == named.hash && fact.seen == ObjectSeen::There);
    let known = object_row(rows, &at)?.filter(|row| row.object == *named);
    let mut row = match (count, known) {
        (LinkCount::More, _) if !there => return Ok(None),
        (LinkCount::More, known) => known.unwrap_or_else(|| ObjectRow::new(named.clone())),
        (LinkCount::Less, None) => return Ok(None),
        (LinkCount::Less, Some(row)) => row,
    };
    row.links = match count {
        LinkCount::More => row.links.saturating_add(1),
        LinkCount::Less => row.links.saturating_sub(1),
    };
    let fact = SyncFact::Object(space, row);
    Ok(Some(Change::PutSyncRow(SyncRow { account, fact })))
}
