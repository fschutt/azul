//! A new head of a space: the one value that says which files the space has now.
//!
//! The device seals its change into an entry of the log of the space, sends the objects, and asks at last for the head to name this entry. The
//! registry reads of the head only which entry that is. What the files are called and who changed them stays sealed.
//!
//! ```text
//!  head 7 (needs pack a, b)      head 8 = the entry of Bob, "needs: c, freed: a"
//!     is 7 still the newest?     no  -> "another head", with its value: Bob's device puts his change on top of it
//!     is c there?                no  -> "not found: c"
//!     c counts as needed since 8, a as freed by 8
//!     7 stays until the history of the space is over, and with it whoever wants the files of yesterday finds a
//! ```

use azlin_regbase::{Again, LeaderTime, Named, ObjectName};
use azlin_seams::{Epoch, RestoreEpoch, Span};
use azlin_space_log::{EntryRef, LogPoint};
use azlin_spaces::LockRule;
use azlin_sync_node::{HeadValue, LockKind};
use azlin_wire::body::Body;
use azlin_wire::ids::{HeadHash, HeadNumber};
use azlin_wire::verbs as wire;

use super::author::Writers;
use super::objects::first_needed;
use super::refused::{HeadIs, NoSync};
use super::restore::being_set_back;
use super::shares::one_more_head;
use super::step::{after, thing, Step, Stop, Thing, OTHER_ROW};
use super::{HeadDone, HeadSet};
use crate::dispatch::spaces::heads as moves;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::restore::coming::ComesBack;
use crate::space_rows::Moved;
use crate::store::RegistryRead;
use crate::sync_rows::{
    ByHead, Gone, HeadPlace, HeadRow, HeadStays, HeadWriter, KeptHeads, Lock, ObjectSeen, Person,
    SpaceSync, SyncFact, SyncPart,
};

pub(super) fn set<V: RegistryRead>(
    step: &mut Step<'_, V>,
    writers: &dyn Writers,
    set: &HeadSet,
) -> Result<HeadDone, Stop> {
    let value = set.new.entry.as_bytes();
    let entry = entry_of(&set.new)?;
    let hash = hash_of(value);
    let sync = step.sync()?;
    if !is_newest(&set.ask.expected, &sync) {
        let again = came_before(step, &set.ask.expected, &hash)?;
        return match again {
            Some(at) => Ok(HeadDone {
                again: Again::Already,
                at,
            }),
            None => Err(NoSync::OtherHead(head_is(step, &sync)?).into()),
        };
    }
    being_set_back(step)?;
    // After the head: whoever has an old head reads the newer one in any case, and learns of the key with it.
    let newest = step.space.key_epoch;
    if set.ask.key_epoch != newest {
        return Err(NoSync::OtherKey { newest }.into());
    }
    are_there(step, set.new.needs.as_slice())?;
    let author = writers.mover(&step.space, &set.by)?;
    let person = Person::Member {
        account: set.by.account,
        member: set.by.member,
    };
    one_more_head(step, person)?;

    let locked = locked_by_the_rule(step.space.new_objects, step.now);
    let place = put_head(
        step,
        sync,
        NextHead {
            writer: HeadWriter::Device(set.by.device),
            made: Made::OnTheNewest,
            restores: sync.restores,
            locked,
            key_epoch: newest,
            value: value.to_vec(),
        },
    )?;
    for named in set.new.needs.as_slice() {
        needs(step, named, place.number)?;
    }
    for named in set.new.freed.as_slice() {
        frees(step, named, place)?;
    }
    let moved = Moved {
        entry: entry.point,
        author,
    };
    let (account, space) = (step.account.account, step.space.space);
    let changes = moves::moved(&step.rows, account, space, moved)?;
    step.change(&changes);
    Ok(HeadDone {
        again: Again::Now,
        at: place,
    })
}

pub(crate) fn hash_of(value: &[u8]) -> HeadHash {
    HeadValue::new(value.to_vec()).hash()
}

/// The entry that the new head names. Its own object is among those that the head needs: otherwise somebody could delete the newest state of the
/// files as an object that nobody needs.
///
/// The number of the entry is not compared with the one before. Whoever may write could put a head there that names an entry with a very high number
/// and that no device follows. The next honest head has a lower number then, and it has to get past.
fn entry_of(new: &wire::NewHead) -> Result<EntryRef, NoSync> {
    new.check().map_err(|_| NoSync::BadHead)?;
    let entry = EntryRef::from_head_value(new.entry.as_bytes()).map_err(|_| NoSync::BadHead)?;
    let object = entry.object();
    let its_own = |named: &Named| match &named.name {
        ObjectName::Repository { name } => name.as_str() == object,
        ObjectName::Pack { .. } | ObjectName::Drop { .. } => false,
    };
    if new.needs.as_slice().iter().any(its_own) {
        Ok(entry)
    } else {
        Err(NoSync::BadHead)
    }
}

fn is_newest(expected: &wire::Expected, sync: &SpaceSync) -> bool {
    match (expected, &sync.heads) {
        (wire::Expected::Never, None) => true,
        (wire::Expected::Head { number, hash }, Some(kept)) => {
            kept.newest.number == *number && kept.newest.hash == *hash
        }
        (wire::Expected::Never, Some(_)) | (wire::Expected::Head { .. }, None) => false,
    }
}

/// Whether this same head took the place behind the expected one already. Its answer got lost, and other heads may have come since.
fn came_before<V: RegistryRead>(
    step: &Step<'_, V>,
    expected: &wire::Expected,
    hash: &HeadHash,
) -> Result<Option<HeadPlace>, StoreError> {
    let behind = match expected {
        wire::Expected::Never => Some(HeadNumber::FIRST),
        wire::Expected::Head { number, .. } => number.next(),
    };
    let Some(behind) = behind else {
        return Ok(None);
    };
    let row = head_row(step, behind)?;
    Ok(row.map(|row| row.at).filter(|at| at.hash == *hash))
}

pub(super) fn head_row<V: RegistryRead>(
    step: &Step<'_, V>,
    number: HeadNumber,
) -> Result<Option<HeadRow>, StoreError> {
    match step.row(SyncPart::Head(number))? {
        None => Ok(None),
        Some(SyncFact::Head(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// The head as it is now, with its value.
pub(super) fn head_is<V: RegistryRead>(
    step: &Step<'_, V>,
    sync: &SpaceSync,
) -> Result<HeadIs, StoreError> {
    let restores = sync.restores;
    let Some(kept) = &sync.heads else {
        return Ok(HeadIs {
            restores,
            at: None,
            value: Vec::new(),
        });
    };
    let row = head_row(step, kept.newest.number)?;
    let row = row.ok_or(StoreError::Corrupt("the newest head without its row"))?;
    Ok(HeadIs {
        restores,
        at: Some((row.at.number, row.at.hash)),
        value: row.value,
    })
}

/// Refuses a head that needs something which is not there, with the names. A deleted object is not there: the device brings it back first.
///
/// While the files of a storage come back out of a copy, an object that a head needed at the time of the copy is on its way, and the device waits
/// for it. Of any other name the storage has never heard, and the device has the object itself: it was made after the copy, and it sends it again.
fn are_there<V: RegistryRead>(step: &Step<'_, V>, needs: &[Named]) -> Result<(), Stop> {
    let mut missing = Vec::new();
    for named in needs {
        let found = thing(&step.rows, &step.at(&named.name))?;
        if found.is_some_and(|thing| is_there(&thing, named)) {
            continue;
        }
        if on_its_way(step, named)? {
            return Err(NoSync::OnTheWay.into());
        }
        missing.push(named.name.clone());
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(NoSync::MissingObjects(missing).into())
    }
}

fn on_its_way<V: RegistryRead>(step: &Step<'_, V>, named: &Named) -> Result<bool, StoreError> {
    if step.comes_back()? == ComesBack::Whole || step.rows.object(&step.at(&named.name))?.is_some()
    {
        return Ok(false);
    }
    let row = step.object_row(&named.name)?;
    Ok(row.is_some_and(|row| row.object == *named && row.gone == Gone::No))
}

pub(super) fn is_there(thing: &Thing, named: &Named) -> bool {
    thing.fact.hash == named.hash && thing.fact.seen == ObjectSeen::There
}

/// Where the value of a new head comes from.
pub(super) enum Made {
    /// A device has built it on the newest head.
    OnTheNewest,
    /// It is the value of a former head, which a restore brings back. `before` is what that head says of itself: its entry comes back together with the
    /// log up to there, and the entries behind it are no part of the log any more.
    Of {
        head: HeadNumber,
        before: Option<LogPoint>,
    },
}

/// What a new head says beside its place.
pub(super) struct NextHead {
    pub writer: HeadWriter,
    pub made: Made,
    pub restores: RestoreEpoch,
    pub locked: Option<Lock>,
    pub key_epoch: Epoch,
    pub value: Vec<u8>,
}

/// Writes the head behind the newest one, and says until when that one stays.
pub(super) fn put_head<V: RegistryRead>(
    step: &mut Step<'_, V>,
    sync: SpaceSync,
    next: NextHead,
) -> Result<HeadPlace, Stop> {
    const NO_NUMBER: Invariant = Invariant::new("the_heads_of_a_space_have_no_number_left");
    let number = match &sync.heads {
        None => HeadNumber::FIRST,
        Some(kept) => kept
            .newest
            .number
            .next()
            .ok_or(ApplyError::from(NO_NUMBER))?,
    };
    let place = HeadPlace {
        number,
        hash: hash_of(&next.value),
        time: step.now,
    };
    let mut replaced = None;
    if let Some(kept) = &sync.heads {
        let old = head_row(step, kept.newest.number)?;
        let old = old.ok_or(StoreError::Corrupt("the newest head without its row"))?;
        let entry = EntryRef::from_head_value(&old.value);
        let entry = entry.map_err(|_| StoreError::Corrupt("a head that names no entry"))?;
        replaced = Some(entry.point);
        let stays = stays_until(&old, step.now, step.history());
        let space = step.space.space;
        step.put(SyncFact::Head(
            space,
            HeadRow {
                stays: HeadStays::Until(stays),
                ..old
            },
        ));
    }
    let (restored, before) = match next.made {
        Made::OnTheNewest => (None, replaced),
        Made::Of { head, before } => (Some(head), before),
    };
    let row = HeadRow {
        at: place,
        writer: next.writer,
        key_epoch: next.key_epoch,
        restores: next.restores,
        restored,
        before,
        locked: next.locked,
        stays: HeadStays::Newest,
        value: next.value,
    };
    let space = step.space.space;
    step.put(SyncFact::Head(space, row));
    step.put_sync(SpaceSync {
        heads: Some(KeptHeads {
            oldest: sync.heads.map_or(number, |kept| kept.oldest),
            newest: place,
        }),
        restores: next.restores,
        ..sync
    });
    Ok(place)
}

/// Until when an old head stays: as long as the space keeps its history, and never shorter than its lock.
pub(crate) fn stays_until(row: &HeadRow, since: LeaderTime, history: Span) -> LeaderTime {
    let kept = after(since, history);
    row.locked.map_or(kept, |lock| lock.until.max(kept))
}

/// The lock that the rule of the space gives to what is new.
pub(crate) fn locked_by_the_rule(rule: LockRule, now: LeaderTime) -> Option<Lock> {
    let (kind, days) = match rule {
        LockRule::None => return None,
        LockRule::Governance { days } => (LockKind::Governance, days),
        LockRule::Compliance { days } => (LockKind::Compliance, days),
    };
    Some(Lock {
        kind,
        until: after(now, Span::days(u32::from(days.get()))),
    })
}

/// The newest state of the files needs this object from now on.
///
/// An object that was freed once and is named again counts as needed since the first time. So a restore into the time between brings back a little
/// more than it has to, and never too little.
fn needs<V: RegistryRead>(
    step: &mut Step<'_, V>,
    named: &Named,
    by: HeadNumber,
) -> Result<(), Stop> {
    let thing = step.thing(&named.name)?;
    let mut row = thing
        .ok_or(StoreError::Corrupt("an object that was there a moment ago"))?
        .row;
    first_needed(step, &mut row);
    row.by_head = match row.by_head {
        ByHead::Never => ByHead::Needs { since: by },
        ByHead::Needs { since } | ByHead::Freed { since, .. } => ByHead::Needs { since },
    };
    step.put_object(row);
    Ok(())
}

/// The newest state needs this object no longer. A name that no head needed says less than it seems, and it changes nothing: the lists of a
/// device that was away for long can have such names.
pub(super) fn frees<V: RegistryRead>(
    step: &mut Step<'_, V>,
    named: &Named,
    by: HeadPlace,
) -> Result<(), Stop> {
    let Some(mut row) = step.object_row(&named.name)? else {
        return Ok(());
    };
    match row.by_head {
        ByHead::Needs { since } if row.object.hash == named.hash => {
            row.by_head = ByHead::Freed {
                since,
                by: by.number,
                time: by.time,
            };
            step.put_object(row);
            Ok(())
        }
        ByHead::Needs { .. } | ByHead::Never | ByHead::Freed { .. } => Ok(()),
    }
}
