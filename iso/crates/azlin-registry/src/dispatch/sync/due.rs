//! What is due in the files and logs because time went by.
//!
//! | what | when | what happens |
//! |---|---|---|
//! | an old head | the history of the space is over, and its lock | it goes |
//! | a deleted object | the same, and never before 14 days | its bytes go |
//! | an order that waited | 48 hours after it was given | it counts |
//! | records that lie in a pack | the history of the space is over | they leave the registry |
//!
//! While the files of a storage come back out of a copy, a row about one that is not here yet waits a day. Otherwise a deleted file on which a court
//! has put a hold would count as gone, only because it comes back an hour later.
//!
//! Nothing goes because a time was written down once. Each time the hold, the locks and the history of the space are read again, as they are now.
//! Example: Anna deletes a folder in March, the space keeps deleted files for 30 days, and in April a manager sets that to a year. The folder can
//! still come back in December. The other way round a shorter time counts for what goes from then on.

use azlin_regbase::{AccountId, LeaderTime, ObjectName, RecordNumber, SpaceId};
use azlin_seams::Span;
use azlin_sync_node::WhichLog;
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::Held;

use super::heads::{head_row, stays_until};
use super::objects::held;
use super::orders;
use super::records::{bytes_of_logs, forget, page};
use super::refused::NoSync;
use super::step::{after, Step, Stop, HIDDEN_LEAST, OTHER_ROW};
use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::store::{Change, Overlay, PageLimit, RegistryRead};
use crate::sync_rows::{
    pack_object, AccountLogs, Gone, HeadRow, HeadStays, KeptHeads, LogEndRow, ObjectMove,
    ObjectRow, ObjectSeen, PackedRow, PackedRows, SpaceSync, SyncFact, SyncPart, SyncRow,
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
    /// Orders whose 48 hours were over.
    pub orders: u32,
    /// Records that left the registry because a pack has them.
    pub records: u32,
    /// What stays for now: a hold lies on it, or the space keeps things longer by now.
    pub later: u32,
    /// Rows whose space cannot be found. Each is looked at again a day later, and an operator has to see why.
    pub lost: u32,
}

/// Does what is due. Every row costs one of `limit`, and so does every record that leaves the registry.
///
/// # Errors
///
/// The store did not answer, or the rows contradict each other. Then no change counts.
pub fn sweep_sync(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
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
        let done = one(&seen, ctx, account, space, row.fact, &mut left, &mut swept)?;
        seen.push(&done.changes);
    }
    Ok(Applied {
        changes: seen.into_changes(),
        events: Vec::new(),
        effects: Vec::new(),
        reply: swept,
    })
}

fn one<V: RegistryRead>(
    view: &V,
    ctx: &ApplyCtx,
    account: AccountId,
    space: SpaceId,
    fact: SyncFact,
    left: &mut usize,
    swept: &mut SyncSwept,
) -> Result<Applied<()>, ApplyError> {
    let mut step = match Step::begin(view, ctx, account, space) {
        Ok(step) => step,
        Err(Stop::Failed(ApplyError::Store(why))) => return Err(why.into()),
        // One damaged account must not keep the files of the others from being tidied up.
        Err(Stop::No(_) | Stop::Failed(ApplyError::Invariant(_))) => {
            swept.lost = swept.lost.saturating_add(1);
            return Ok(tomorrow(account, fact, ctx.now));
        }
    };
    let (before, so_far) = (fact.clone(), *swept);
    let done = match fact {
        SyncFact::Head(_, row) => head(&mut step, row, swept),
        SyncFact::Object(_, row) => object(&mut step, &row.object.name, swept),
        SyncFact::Waits(_, row) => order(&mut step, row, swept),
        SyncFact::Packed(_, row) => packed(&mut step, row, left, swept),
        SyncFact::Account(_)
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
        Ok(()) => Ok(step.end(())),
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
            SyncFact::Object(space, ObjectRow { gone, ..row })
        }
        SyncFact::Waits(space, row) => SyncFact::Waits(space, WaitRow { until: time, ..row }),
        SyncFact::Packed(space, row) => {
            let rows = PackedRows::Until(time);
            SyncFact::Packed(space, PackedRow { rows, ..row })
        }
        fact @ (SyncFact::Account(_)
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
    row: WaitRow,
    swept: &mut SyncSwept,
) -> Result<(), Stop> {
    orders::counts_now(step, row)?;
    swept.orders = swept.orders.saturating_add(1);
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
    if !in_a_pack(step, &row, newest.first)? {
        let time = after(step.now, TOMORROW);
        later(step, SyncFact::Packed(space, row), time, swept);
        return Ok(());
    }
    let account = step.account.account;
    let mut bytes = bytes_of_logs(&step.rows, &account)?;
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
        bytes = bytes.saturating_sub(record.size());
        gone = gone.max(Some(record.place.number));
        *left = left.saturating_sub(1);
        swept.records = swept.records.saturating_add(1);
    }
    step.put(SyncFact::Account(AccountLogs { bytes }));
    step.put(SyncFact::LogEnd(space, LogEndRow { gone, ..end }));
    if !done {
        // The rest is still due, and comes with the next round.
        return Ok(());
    }
    if newest.first == row.first {
        // The next pack begins behind this one, or takes its place, so the row stays.
        let rows = PackedRows::Gone;
        step.put(SyncFact::Packed(space, PackedRow { rows, ..row }));
    } else {
        step.drop_row(SyncPart::Packed(row.log, row.first));
    }
    Ok(())
}

/// Whether the records of this row can be read in a pack, or were erased with it. A newer pack can have them all.
fn in_a_pack<V: RegistryRead>(
    step: &Step<'_, V>,
    row: &PackedRow,
    newest: RecordNumber,
) -> Result<bool, StoreError> {
    let newer = match step.row(SyncPart::Packed(row.log, newest))? {
        Some(SyncFact::Packed(_, newer)) => newer,
        Some(_) => return Err(OTHER_ROW),
        None => {
            return Err(StoreError::Corrupt(
                "the packed records of a log without a row",
            ))
        }
    };
    let pack = if newer.from == row.from {
        newer.pack
    } else {
        row.pack
    };
    let name = pack_object(&pack);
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
