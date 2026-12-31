//! What is due in the files and logs because time went by.
//!
//! | what | when | what happens |
//! |---|---|---|
//! | an old head | the history of the space is over, and its lock | it goes |
//! | a deleted object | the same, and never before 14 days | its bytes go |
//! | an order that waited | 48 hours after it was given | it counts, or it ends without effect |
//! | records that lie in a pack | the history of the space is over | they leave the registry |
//! | an object that a restore has prepared | an hour after that | its row says what holds now |
//! | a restore that did not go on | an hour after its last step | it is given up |
//!
//! While the files of a storage come back out of a copy, a row about one that is not here yet waits a day. Otherwise a deleted file on which a court
//! has put a hold would count as gone, only because it comes back an hour later.
//!
//! Nothing goes because a time was written down once. Each time the hold, the locks and the history of the space are read again, as they are now.
//! Example: Anna deletes a folder in March, the space keeps deleted files for 30 days, and in April a manager sets that to a year. The folder can
//! still come back in December. The other way round a shorter time counts for what goes from then on.

use azlin_content::PackName;
use azlin_regbase::{AccountId, LeaderTime, ObjectName, RecordNumber, SpaceId};
use azlin_seams::Span;
use azlin_sync_node::WhichLog;
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::Held;

use super::author::{Lists, Writers};
use super::heads::{head_row, stays_until};
use super::objects::held;
use super::orders::{self, Counted};
use super::records::{forget, page};
use super::refused::NoSync;
use super::restore::{goes_on, take_back};
use super::step::{after, restored, Step, Stop, HIDDEN_LEAST, OTHER_ROW};
use crate::apply::{Applied, ApplyCtx};
use crate::dispatch::Entry;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::store::{Change, Overlay, PageLimit, RegistryRead};
use crate::sync_rows::{
    pack_object, Gone, HeadRow, HeadStays, KeptHeads, LogEndRow, ObjectMove, ObjectRow, ObjectSeen,
    PackedRow, PackedRows, Prepared, SetsBackRow, SpaceSync, SyncFact, SyncPart, SyncRow,
    SyncRowKey, WaitRow,
};

/// When something that cannot go now is looked at again.
const TOMORROW: Span = Span::days(1);

/// What the regular work did with files and logs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncSwept {
    /// Old heads that went.
    pub heads: u32,
    /// Deleted objects whose bytes went.
    pub objects: u32,
    /// Orders that count since their 48 hours were over.
    pub orders: u32,
    /// Orders that ended without effect: whoever had given them could not give them any more.
    pub without_effect: u32,
    /// Records that left the registry because a pack has them.
    pub records: u32,
    /// What stays for now: a hold lies on it, or the space keeps things longer by now.
    pub later: u32,
    /// Rows whose space cannot be found, and rows that contradict others. Each is looked at again a day later, and an operator has to see why.
    pub lost: u32,
}

/// Does what is due. Every row costs one of `limit`, and so does every record that leaves the registry.
///
/// # Errors
///
/// The store did not answer. Then no change counts.
pub fn sweep_sync(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    limit: PageLimit,
) -> Result<Applied<SyncSwept>, ApplyError> {
    let lists = Lists::new(view, entry);
    sweep_with(view, &entry.ctx, &lists, limit)
}

/// The same with another answer to the question what somebody may do now.
pub(super) fn sweep_with(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    writers: &dyn Writers,
    limit: PageLimit,
) -> Result<Applied<SyncSwept>, ApplyError> {
    let mut seen = Overlay::new(view);
    let mut swept = SyncSwept::default();
    let mut left = limit.get();
    for (account, key) in view.sync_due(ctx.now, limit)? {
        if left == 0 {
            break;
        }
        left = left.saturating_sub(1);
        // An earlier row of this round may have changed it.
        let Some(row) = seen.sync_row(&account, &key)? else {
            continue;
        };
        if row.fact.due().is_none_or(|due| due > ctx.now) {
            continue;
        }
        let SyncRowKey::Of(space, _) = key else {
            return Err(Invariant::new("a_row_without_a_space_is_due").into());
        };
        let so_far = swept;
        let fact = row.fact.clone();
        let done = one(
            &seen, ctx, writers, account, space, fact, &mut left, &mut swept,
        );
        match done {
            Ok(done) => seen.push(&done.changes),
            Err(why) if is_of_the_row(&why) => {
                // One damaged row must not keep the files of all others from being tidied up.
                swept = so_far;
                swept.lost = swept.lost.saturating_add(1);
                let fact = at(row.fact, after(ctx.now, TOMORROW));
                seen.push(&[Change::PutSyncRow(SyncRow { account, fact })]);
            }
            Err(why) => return Err(why),
        }
    }
    Ok(Applied {
        changes: seen.into_changes(),
        events: Vec::new(),
        effects: Vec::new(),
        reply: swept,
    })
}

/// Whether the fault lies in the rows about one space, and not in the store. In that case the next row can be right.
fn is_of_the_row(why: &ApplyError) -> bool {
    match why {
        ApplyError::Invariant(_)
        | ApplyError::Store(
            StoreError::Corrupt(_)
            | StoreError::TooLarge(_)
            | StoreError::BadPage
            | StoreError::NotNext
            | StoreError::NotItsSpace
            | StoreError::NotItsShare,
        ) => true,
        ApplyError::Store(StoreError::Unavailable | StoreError::NeedsUpdate) => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn one<V: RegistryRead>(
    view: &V,
    ctx: &ApplyCtx,
    writers: &dyn Writers,
    account: AccountId,
    space: SpaceId,
    fact: SyncFact,
    left: &mut usize,
    swept: &mut SyncSwept,
) -> Result<Applied<()>, ApplyError> {
    let mut step = match Step::begin(view, ctx, account, space) {
        Ok(step) => step,
        Err(Stop::Failed(why)) => return Err(why),
        Err(Stop::No(_)) => return Err(Invariant::new("a_row_of_a_space_that_is_not_there").into()),
    };
    let (before, so_far) = (fact.clone(), *swept);
    let done = match fact {
        SyncFact::Head(_, row) => head(&mut step, row, swept),
        SyncFact::Object(_, row) => match row.prepared {
            Some(prepared) => prepared_by_a_restore(&mut step, row, prepared, swept),
            None => object(&mut step, &row.object.name, swept),
        },
        SyncFact::Waits(_, row) => order(&mut step, writers, row, swept),
        SyncFact::Packed(_, row) => packed(&mut step, row, left, swept),
        // The server that asked for its steps is gone. What it had prepared comes up by itself, an hour after it was written.
        SyncFact::SetsBack(..) => {
            step.drop_row(SyncPart::SetsBack);
            Ok(())
        }
        SyncFact::Account(_)
        | SyncFact::Person(_)
        | SyncFact::Now(..)
        | SyncFact::LogEnd(..)
        | SyncFact::Record(..)
        | SyncFact::Same(..)
        | SyncFact::Hold(..)
        | SyncFact::Restore(..)
        | SyncFact::Ends(..)
        | SyncFact::Restores(_)
        | SyncFact::Signed(_)
        | SyncFact::OfTeam(_) => Err(OTHER_ROW.into()),
    };
    match step.unless_on_its_way(done) {
        Ok(()) => Ok(step.end(())?),
        Err(Stop::Failed(why)) => Err(why),
        Err(Stop::No(why)) if *why == NoSync::OnTheWay => {
            *swept = so_far;
            swept.later = swept.later.saturating_add(1);
            Ok(tomorrow(account, before, ctx.now))
        }
        Err(Stop::No(_)) => Err(Invariant::new("the_regular_work_was_refused").into()),
    }
}

/// The row stays as it is, and is looked at again a day later.
fn tomorrow(account: AccountId, fact: SyncFact, now: LeaderTime) -> Applied<()> {
    let fact = at(fact, after(now, TOMORROW));
    let mut applied = Applied::nothing(());
    applied
        .changes
        .push(Change::PutSyncRow(SyncRow { account, fact }));
    applied
}

/// The same row, due at another time.
fn at(fact: SyncFact, time: LeaderTime) -> SyncFact {
    match fact {
        SyncFact::Head(space, row) => {
            let stays = HeadStays::Until(time);
            SyncFact::Head(space, HeadRow { stays, ..row })
        }
        SyncFact::Object(space, row) => {
            let gone = match row.gone {
                Gone::Hidden { since, .. } => Gone::Hidden { since, until: time },
                gone @ (Gone::No
                | Gone::Erasing { .. }
                | Gone::Purged { .. }
                | Gone::Erased { .. }) => gone,
            };
            let prepared = row.prepared.map(|row| Prepared { look: time, ..row });
            SyncFact::Object(
                space,
                ObjectRow {
                    gone,
                    prepared,
                    ..row
                },
            )
        }
        SyncFact::Waits(space, row) => SyncFact::Waits(space, WaitRow { until: time, ..row }),
        SyncFact::Packed(space, row) => {
            let rows = PackedRows::Until(time);
            SyncFact::Packed(space, PackedRow { rows, ..row })
        }
        SyncFact::SetsBack(space, row) => SyncFact::SetsBack(space, SetsBackRow { time, ..row }),
        fact @ (SyncFact::Account(_)
        | SyncFact::Person(_)
        | SyncFact::Now(..)
        | SyncFact::LogEnd(..)
        | SyncFact::Record(..)
        | SyncFact::Same(..)
        | SyncFact::Hold(..)
        | SyncFact::Restore(..)
        | SyncFact::Ends(..)
        | SyncFact::Restores(_)
        | SyncFact::Signed(_)
        | SyncFact::OfTeam(_)) => fact,
    }
}

fn later<V: RegistryRead>(
    step: &mut Step<'_, V>,
    fact: SyncFact,
    time: LeaderTime,
    swept: &mut SyncSwept,
) {
    swept.later = swept.later.saturating_add(1);
    step.put(at(fact, time));
}

fn head<V: RegistryRead>(
    step: &mut Step<'_, V>,
    row: HeadRow,
    swept: &mut SyncSwept,
) -> Result<(), Stop> {
    const ALONE: StoreError = StoreError::Corrupt("an old head without a newer one");
    let space = step.space.space;
    let number = row.at.number;
    let next = number.next().ok_or(ALONE)?;
    let newer = next_head(step, next)?.ok_or(ALONE)?;
    let sync = step.sync()?;
    // It is old since the next one came. When that one went before it, because this one was locked, the one after that says a later time.
    let ends = stays_until(&row, newer.at.time, step.history());
    let kept = if sync.holds > 0 {
        Some(after(step.now, TOMORROW))
    } else {
        Some(ends).filter(|ends| *ends > step.now)
    };
    if let Some(time) = kept {
        later(step, SyncFact::Head(space, row), time, swept);
        return Ok(());
    }
    step.drop_row(SyncPart::Head(number));
    if let Some(heads) = sync.heads.filter(|heads| heads.oldest == number) {
        let oldest = newer.at.number;
        step.put_sync(SpaceSync {
            heads: Some(KeptHeads { oldest, ..heads }),
            ..sync
        });
    }
    swept.heads = swept.heads.saturating_add(1);
    Ok(())
}

/// The first head from a number on. Heads in between can be gone already.
fn next_head<V: RegistryRead>(
    step: &Step<'_, V>,
    from: HeadNumber,
) -> Result<Option<HeadRow>, StoreError> {
    if let Some(row) = head_row(step, from)? {
        return Ok(Some(row));
    }
    let space = step.space.space;
    let key = SyncRowKey::Of(space, SyncPart::Head(from));
    let account = &step.account.account;
    let rows = step.rows.sync_rows_page(account, &key, PageLimit::ONE)?;
    let row = rows.into_iter().next().map(|row| row.fact);
    Ok(match row {
        Some(SyncFact::Head(of, row)) if of == space => Some(row),
        Some(_) | None => None,
    })
}

/// A restore has written into the row what the object is afterwards. When the restore is done, the row says it itself from now on. When it did not go to
/// its end, the object is again what it was.
fn prepared_by_a_restore<V: RegistryRead>(
    step: &mut Step<'_, V>,
    row: ObjectRow,
    prepared: Prepared,
    swept: &mut SyncSwept,
) -> Result<(), Stop> {
    let (account, space) = (step.account.account, step.space.space);
    let now = restored(&step.rows, &account, &space, row)?;
    if now.prepared.is_none() {
        step.put_object(now);
    } else if goes_on(step, prepared.restore)? {
        let time = after(step.now, SetsBackRow::GIVEN_UP);
        later(step, SyncFact::Object(space, now), time, swept);
    } else {
        take_back(step, now)?;
    }
    Ok(())
}

fn object<V: RegistryRead>(
    step: &mut Step<'_, V>,
    name: &ObjectName,
    swept: &mut SyncSwept,
) -> Result<(), Stop> {
    let Some(thing) = step.thing(name)? else {
        // Its bytes are gone already, so only the row has to say it.
        if let Some(row) = step.object_row(name)? {
            let gone = Gone::Purged { at: step.now };
            step.put_object(ObjectRow { gone, ..row });
        }
        return Ok(());
    };
    let since = match (thing.fact.seen, thing.row.gone) {
        (ObjectSeen::Hidden { .. }, Gone::Hidden { since, .. }) => since,
        // It came back, or somebody ordered to erase it. The row of today says so and is not due.
        (ObjectSeen::There | ObjectSeen::Hidden { .. }, _) => {
            step.put_object(thing.row);
            return Ok(());
        }
    };
    let sync = step.sync()?;
    let ends = after(since, step.history().max(HIDDEN_LEAST));
    let kept = match held(step, &thing.row, &sync) {
        Some(Held::LegalHold) => Some(after(step.now, TOMORROW)),
        Some(Held::Until { time }) => Some(time.max(ends)),
        None => Some(ends).filter(|ends| *ends > step.now),
    };
    if let Some(time) = kept {
        let fact = SyncFact::Object(step.space.space, thing.row);
        later(step, fact, time, swept);
        return Ok(());
    }
    step.move_object(name, thing.fact, ObjectMove::Purge);
    let gone = Gone::Purged { at: step.now };
    step.put_object(ObjectRow { gone, ..thing.row });
    swept.objects = swept.objects.saturating_add(1);
    Ok(())
}

fn order<V: RegistryRead>(
    step: &mut Step<'_, V>,
    writers: &dyn Writers,
    row: WaitRow,
    swept: &mut SyncSwept,
) -> Result<(), Stop> {
    if let Some(until) = orders::waits_again(step, &row)? {
        let space = step.space.space;
        later(step, SyncFact::Waits(space, row), until, swept);
        return Ok(());
    }
    let count = match orders::counts_now(step, writers, row)? {
        Counted::Counts => &mut swept.orders,
        Counted::WithoutEffect => &mut swept.without_effect,
    };
    *count = count.saturating_add(1);
    Ok(())
}

/// Takes the records out of the registry that a pack has.
///
/// The pack is looked for first. If it is not there and nobody ordered to erase it, the records stay: they may be the only copy.
fn packed<V: RegistryRead>(
    step: &mut Step<'_, V>,
    row: PackedRow,
    left: &mut usize,
    swept: &mut SyncSwept,
) -> Result<(), Stop> {
    let space = step.space.space;
    let end = match step.row(SyncPart::LogEnd(row.log))? {
        Some(SyncFact::LogEnd(_, end)) => end,
        Some(_) => return Err(OTHER_ROW.into()),
        None => return Err(StoreError::Corrupt("packed records of a log without an end").into()),
    };
    let newest = end
        .packed
        .ok_or(StoreError::Corrupt("packed records that no log knows"))?;
    if !in_a_pack(step, &row)? {
        let time = after(step.now, TOMORROW);
        later(step, SyncFact::Packed(space, row), time, swept);
        return Ok(());
    }
    let account = step.account.account;
    let mut gone = end.gone;
    let room = PageLimit::new((*left).max(1))?;
    let rows = page(&step.rows, &account, space, row.log, row.first, room)?;
    let mut done = rows.len() < room.get();
    for record in rows {
        if record.place.number >= row.through.number {
            done = true;
        }
        if record.place.number > row.through.number {
            break;
        }
        let changes = forget(account, space, &record);
        step.change(&changes);
        gone = gone.max(Some(record.place.number));
        *left = left.saturating_sub(1);
        swept.records = swept.records.saturating_add(1);
    }
    step.put(SyncFact::LogEnd(space, LogEndRow { gone, ..end }));
    if !done {
        // The rest is still due, and comes with the next round.
        return Ok(());
    }
    let rows = PackedRows::Gone;
    step.put(SyncFact::Packed(space, PackedRow { rows, ..row }));
    // An older row finds the pack that has its records through the newer ones, so the oldest goes first. The newest stays: the next pack begins behind
    // it, or takes its place.
    while let Some(oldest) = orders::packed_from(step, row.log, RecordNumber::FIRST)? {
        if oldest.rows != PackedRows::Gone || oldest.first == newest.first {
            break;
        }
        step.drop_row(SyncPart::Packed(row.log, oldest.first));
    }
    Ok(())
}

/// The pack that has the records of this row now. A newer one that begins at the same place has taken over all of them.
///
/// Example: a pack has the records 1 to 100. A second one takes its place and has 1 to 200, and a third one has 201 to 300. The first 100 lie in the
/// second pack, and the third one says only that it is not theirs.
fn has_them_now<V: RegistryRead>(
    step: &Step<'_, V>,
    row: &PackedRow,
) -> Result<PackName, StoreError> {
    let mut pack = row.pack;
    let mut behind = row.through.number.next();
    while let Some(from) = behind {
        let Some(newer) = orders::packed_from(step, row.log, from)? else {
            break;
        };
        if newer.from != row.from {
            break;
        }
        pack = newer.pack;
        behind = newer.through.number.next();
    }
    Ok(pack)
}

/// Whether the records of this row can be read in a pack, or were erased with it.
fn in_a_pack<V: RegistryRead>(step: &Step<'_, V>, row: &PackedRow) -> Result<bool, StoreError> {
    let name = pack_object(&has_them_now(step, row)?);
    let of_this_log = |object: &ObjectRow| match row.log {
        WhichLog::Named { log } => object.log == Some(log),
        WhichLog::Orders => false,
    };
    Ok(match step.thing(&name)? {
        Some(thing) => {
            let erased = matches!(thing.row.gone, Gone::Erasing { .. });
            let there = thing.fact.seen == ObjectSeen::There && of_this_log(&thing.row);
            there || erased
        }
        None => step
            .object_row(&name)?
            .is_some_and(|object| matches!(object.gone, Gone::Erased { .. })),
    })
}
