//! The signed orders of a space: delete, bring back, lock, erase, hold, and the word that stops one of them.
//!
//! | order | who | when it counts |
//! |---|---|---|
//! | delete, bring back | whoever may write files | now |
//! | a lock that a manager can shorten, new or longer | a manager | now |
//! | the same lock shorter or gone; a lock that nobody can shorten | a manager, and a person was there | after 48 hours |
//! | erase | a manager, and a person was there | nobody can read the object from now on; its bytes go after 48 hours |
//! | a legal hold | an admin of the account | now |
//! | the end of a hold | an admin, and a person was there | after 48 hours |
//! | stop | a manager or an admin | now, as long as the other order still waits |
//!
//! Example for the 48 hours: somebody has the laptop of a manager and orders that all files are erased, or that a lock counts for ten years. The
//! other managers see the order in the log, and one of them stops it.
//!
//! The record and what it does are one step. An order that changes no object, because all of them are gone already, writes no record.

use azlin_contract::{BucketOp, ReadOnlyWhy};
use azlin_regbase::{LeaderTime, Named, RecordNumber, RecordPlace};
use azlin_seams::Span;
use azlin_sync_node::{HoldOn, LockKind, Order, SignedRecord, What, WhichLog};
use azlin_wire::values::List;
use azlin_wire::verbs::{Deleted, Deletions, Held, Ordered, Outcomes, Returned, Returns};

use super::author::{Author, Writers};
use super::objects::{held, hide, may_come, may_go, show, Deleting, Returning};
use super::records::{next, read, same, write, Room};
use super::refused::{BadRecord, NoSync, NotHis};
use super::step::{after, Step, Stop, Thing, HIDDEN_LEAST, OTHER_ROW};
use super::{Again, GivenOrder, OrderDone, OrderSays, OrderWay};
use crate::check::{takes, AccountSays};
use crate::erase_rows::{open_to, OpenTo};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::store::{PageLimit, RegistryRead};
use crate::sync_rows::{
    Gone, HoldEnds, HoldRow, Lock, ObjectMove, ObjectRow, ObjectSeen, PackedRow, PackedRows,
    SpaceSync, SyncFact, SyncPart, SyncRowKey, WaitRow, Waiting,
};

/// How long an order waits that would be hard to take back.
const WAITS: Span = Span::hours(48);
/// The longest lock: ten years.
const LOCK_MOST: Span = Span::days(3_650);
/// How long an order to erase waits again when a hold came in between.
const ONCE_MORE: Span = Span::days(1);

pub(super) fn take<V: RegistryRead>(
    step: &mut Step<'_, V>,
    writers: &dyn Writers,
    given: &GivenOrder,
) -> Result<OrderDone, Stop> {
    let record = opened(given)?;
    let What::Order(order) = &record.text().what else {
        return Err(NoSync::Record(BadRecord::OtherMessage).into());
    };
    let author = writers.author(&step.space, &record)?;
    may_order(&author, order)?;
    if let Some(stands) = same(step, WhichLog::Orders, &record)? {
        return Ok(OrderDone {
            again: Again::Already,
            says: says_now(step, order, stands.place.number)?,
        });
    }
    let next = next(step, WhichLog::Orders, &record)?;
    let Done { says, record } = carry_out(step, order, &author, next.place)?;
    match record {
        Writes::TheRecord => {
            write(step, next, Room::Unbounded)?;
        }
        Writes::Nothing => {}
    }
    Ok(OrderDone {
        again: Again::Now,
        says,
    })
}

/// The record, when it is an order for this space that comes with this message.
pub(super) fn opened(given: &GivenOrder) -> Result<SignedRecord, NoSync> {
    let record = read(given.space, WhichLog::Orders, &given.record)?;
    match &record.text().what {
        What::Order(order) if comes_with(given.way, order) => Ok(record),
        What::Order(_) | What::Message { .. } | What::TidyUp(_) => {
            Err(NoSync::Record(BadRecord::OtherMessage))
        }
    }
}

const fn comes_with(way: OrderWay, order: &Order) -> bool {
    match order {
        Order::Delete { .. } => matches!(way, OrderWay::Delete),
        Order::Back { .. } => matches!(way, OrderWay::Back),
        Order::Lock { .. } | Order::Erase { .. } => matches!(way, OrderWay::Lock),
        Order::Hold { .. } | Order::HoldEnd { .. } => matches!(way, OrderWay::Hold),
        Order::Stop { .. } => matches!(way, OrderWay::Lock | OrderWay::Hold),
    }
}

fn may_order(author: &Author, order: &Order) -> Result<(), NoSync> {
    let (may, needs_a_person) = match order {
        Order::Delete { .. } | Order::Back { .. } => (author.changes(), false),
        // whether a lock needs a person depends on the lock that is there now
        Order::Lock { .. } => (author.manages(), false),
        Order::Erase { .. } => (author.manages(), true),
        Order::Hold { .. } => (author.is_admin(), false),
        Order::HoldEnd { .. } => (author.is_admin(), true),
        Order::Stop { .. } => (author.manages() || author.is_admin(), false),
    };
    if !may {
        return Err(NoSync::NotHis(NotHis::Role));
    }
    if needs_a_person && !author.is_there() {
        return Err(NoSync::NotHis(NotHis::NoPerson));
    }
    Ok(())
}

/// Whether an order changed something. Only then its record is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Writes {
    TheRecord,
    Nothing,
}

struct Done {
    says: OrderSays,
    record: Writes,
}

fn carry_out<V: RegistryRead>(
    step: &mut Step<'_, V>,
    order: &Order,
    author: &Author,
    place: RecordPlace,
) -> Result<Done, Stop> {
    match order {
        Order::Delete { names } => delete(step, names),
        Order::Back { names } => bring_back(step, names),
        Order::Lock { names, kind, until } => {
            let lock = Lock {
                kind: *kind,
                until: *until,
            };
            set_lock(step, author, names, lock, place)
        }
        Order::Erase { names } => erase(step, names, place),
        Order::Hold { on, why: _ } => hold(step, on, place),
        Order::HoldEnd { hold } => end_hold(step, hold, place),
        Order::Stop { order } => stop(step, order),
    }
}

// ---- the answers ----

/// One outcome for each name. An order has at least one name and at most a thousand, and both are checked when the record is read.
fn all<T, const LEAST: u32, const MOST: u32>(
    outcomes: Vec<T>,
) -> Result<List<T, LEAST, MOST>, Stop> {
    const COUNT: Invariant = Invariant::new("an_order_with_another_number_of_outcomes");
    List::new(outcomes).ok_or_else(|| ApplyError::from(COUNT).into())
}

fn deleted(outcomes: Vec<Deleted>) -> Result<OrderSays, Stop> {
    let outcomes = all(outcomes)?;
    Ok(OrderSays::Deleted(Deletions { outcomes }))
}

fn returned(outcomes: Vec<Returned>) -> Result<OrderSays, Stop> {
    let outcomes = all(outcomes)?;
    Ok(OrderSays::Returned(Returns { outcomes }))
}

fn ordered(outcomes: Vec<Ordered>) -> Result<OrderSays, Stop> {
    let outcomes = all(outcomes)?;
    Ok(OrderSays::Ordered(Outcomes { outcomes }))
}

fn done(says: OrderSays, changed: bool) -> Done {
    Done {
        says,
        record: if changed {
            Writes::TheRecord
        } else {
            Writes::Nothing
        },
    }
}

/// How the objects of an order are now that stands in the log already.
fn says_now<V: RegistryRead>(
    step: &Step<'_, V>,
    order: &Order,
    number: RecordNumber,
) -> Result<OrderSays, Stop> {
    let waits = wait_row(step, number)?.map(|wait| wait.until);
    let one = |named: &Named| -> Result<Ordered, StoreError> {
        Ok(match (step.thing(&named.name)?, waits) {
            (Some(thing), _) if thing.fact.hash != named.hash => Ordered::Changed {
                hash: thing.fact.hash,
            },
            (Some(_), Some(until)) => Ordered::Waits { until },
            (Some(_), None) => Ordered::Now,
            (None, _) => match step.object_row(&named.name)?.map(|row| row.gone) {
                Some(Gone::Erased { .. }) => Ordered::Now,
                Some(
                    Gone::No | Gone::Hidden { .. } | Gone::Erasing { .. } | Gone::Purged { .. },
                )
                | None => Ordered::NotThere,
            },
        })
    };
    match order {
        Order::Delete { names } => {
            let sync = step.sync()?;
            let outcomes = names.iter().map(|named| -> Result<Deleted, StoreError> {
                Ok(match may_go(step, named, &sync)? {
                    Deleting::Stays(outcome) => outcome,
                    // Somebody brought it back since. It is as new as on its first day.
                    Deleting::Goes(thing) => Deleted::TooFresh {
                        until: after(thing.fact.created, HIDDEN_LEAST),
                    },
                })
            });
            deleted(outcomes.collect::<Result<_, StoreError>>()?)
        }
        Order::Back { names } => {
            let outcomes = names.iter().map(|named| -> Result<Returned, StoreError> {
                Ok(match may_come(step, named)? {
                    Returning::Stays(outcome) => outcome,
                    // Somebody deleted it again since.
                    Returning::Comes(_) => Returned::NotThere,
                })
            });
            returned(outcomes.collect::<Result<_, StoreError>>()?)
        }
        Order::Lock { names, .. }
        | Order::Erase { names }
        | Order::Hold {
            on: HoldOn::Objects { names },
            ..
        } => ordered(names.iter().map(one).collect::<Result<_, StoreError>>()?),
        Order::Hold {
            on: HoldOn::Space, ..
        }
        | Order::HoldEnd { .. }
        | Order::Stop { .. } => ordered(vec![match waits {
            Some(until) => Ordered::Waits { until },
            None => Ordered::Now,
        }]),
    }
}

// ---- delete and bring back ----

fn delete<V: RegistryRead>(step: &mut Step<'_, V>, names: &[Named]) -> Result<Done, Stop> {
    let sync = step.sync()?;
    let mut outcomes = Vec::with_capacity(names.len());
    let mut changed = false;
    for named in names {
        outcomes.push(match may_go(step, named, &sync)? {
            Deleting::Stays(outcome) => outcome,
            Deleting::Goes(thing) => {
                hide(step, thing);
                changed = true;
                Deleted::Gone
            }
        });
    }
    Ok(done(deleted(outcomes)?, changed))
}

fn bring_back<V: RegistryRead>(step: &mut Step<'_, V>, names: &[Named]) -> Result<Done, Stop> {
    let mut outcomes = Vec::with_capacity(names.len());
    let mut changed = false;
    for named in names {
        outcomes.push(match may_come(step, named)? {
            Returning::Stays(outcome) => outcome,
            Returning::Comes(thing) => {
                show(step, thing);
                changed = true;
                Returned::There
            }
        });
    }
    Ok(done(returned(outcomes)?, changed))
}

// ---- locks ----

/// What a lock does with one object.
enum Locking {
    Stays(Ordered),
    Now(Thing),
    Waits(Thing),
}

fn set_lock<V: RegistryRead>(
    step: &mut Step<'_, V>,
    author: &Author,
    names: &[Named],
    lock: Lock,
    place: RecordPlace,
) -> Result<Done, Stop> {
    let too_long = lock.until > after(step.now, LOCK_MOST);
    let over = lock.kind == LockKind::Compliance && lock.until <= step.now;
    if too_long || over {
        return Err(NoSync::Record(BadRecord::LockTime).into());
    }
    let what: Vec<Locking> = names
        .iter()
        .map(|named| locking(step, named, &lock))
        .collect::<Result<_, StoreError>>()?;
    let one_waits = what.iter().any(|one| matches!(one, Locking::Waits(_)));
    if one_waits && !author.is_there() {
        return Err(NoSync::NotHis(NotHis::NoPerson).into());
    }
    let until = after(step.now, WAITS);
    let mut outcomes = Vec::with_capacity(names.len());
    let mut waiting = Vec::new();
    let mut changed = false;
    for one in what {
        outcomes.push(match one {
            Locking::Stays(outcome) => outcome,
            Locking::Now(Thing { mut row, .. }) => {
                row.locks = row.locks.and(lock);
                step.put_object(row);
                changed = true;
                Ordered::Now
            }
            Locking::Waits(Thing { mut row, .. }) => {
                waiting.push(row.object.clone());
                if lock.kind == LockKind::Governance {
                    row.locks.shorter = Some(place.number);
                    step.put_object(row);
                }
                changed = true;
                Ordered::Waits { until }
            }
        });
    }
    if !waiting.is_empty() {
        let names = waiting;
        waits(step, place, until, Waiting::Lock { names, lock });
    }
    Ok(done(ordered(outcomes)?, changed))
}

fn locking<V: RegistryRead>(
    step: &Step<'_, V>,
    named: &Named,
    lock: &Lock,
) -> Result<Locking, StoreError> {
    let thing = match there(step, named)? {
        Ok(thing) => thing,
        Err(outcome) => return Ok(Locking::Stays(outcome)),
    };
    let locks = &thing.row.locks;
    Ok(match lock.kind {
        LockKind::Governance => {
            let now = locks.governance.filter(|until| *until > step.now);
            match now {
                Some(now) if lock.until < now => Locking::Waits(thing),
                Some(now) if lock.until == now && locks.shorter.is_none() => {
                    Locking::Stays(Ordered::Now)
                }
                // the lock that somebody wants to take away is not there
                None if lock.until <= step.now => Locking::Stays(Ordered::Now),
                Some(_) | None => Locking::Now(thing),
            }
        }
        LockKind::Compliance => match locks.strict_until(step.now) {
            Some(time) if lock.until < time => Locking::Stays(Ordered::Locked {
                held: Held::Until { time },
            }),
            Some(time) if lock.until == time => Locking::Stays(Ordered::Now),
            Some(_) | None => Locking::Waits(thing),
        },
    })
}

/// The object of an order when its bytes are there, or the outcome when they are not.
fn there<V: RegistryRead>(
    step: &Step<'_, V>,
    named: &Named,
) -> Result<Result<Thing, Ordered>, StoreError> {
    Ok(match step.thing(&named.name)? {
        None => Err(Ordered::NotThere),
        Some(thing) if thing.fact.hash != named.hash => Err(Ordered::Changed {
            hash: thing.fact.hash,
        }),
        // Also one that somebody deleted, or ordered to erase: the hold of an admin is there to keep just that.
        Some(thing) => Ok(thing),
    })
}

// ---- erase ----

/// Nobody can read these objects from now on, and after 48 hours their bytes go. That is also so when a file still needs one: a court orders
/// that a picture goes, and not that the storage finds out first who shows it.
fn erase<V: RegistryRead>(
    step: &mut Step<'_, V>,
    names: &[Named],
    place: RecordPlace,
) -> Result<Done, Stop> {
    takes(&step.account, step.now, BucketOp::Delete).map_err(NoSync::Account)?;
    let sync = step.sync()?;
    let until = after(step.now, WAITS);
    let mut outcomes = Vec::with_capacity(names.len());
    let mut waiting = Vec::new();
    for named in names {
        outcomes.push(match step.thing(&named.name)? {
            None => Ordered::NotThere,
            Some(thing) if thing.fact.hash != named.hash => Ordered::Changed {
                hash: thing.fact.hash,
            },
            Some(thing) => match erasing(step, &thing.row, &sync)? {
                Some(outcome) => outcome,
                None => {
                    waiting.push(named.clone());
                    out_of_sight(step, thing, place.number);
                    Ordered::Waits { until }
                }
            },
        });
    }
    let changed = !waiting.is_empty();
    if changed {
        waits(step, place, until, Waiting::Erase { names: waiting });
    }
    Ok(done(ordered(outcomes)?, changed))
}

/// What keeps an object from being erased. `None`: it can be.
fn erasing<V: RegistryRead>(
    step: &Step<'_, V>,
    row: &ObjectRow,
    sync: &SpaceSync,
) -> Result<Option<Ordered>, StoreError> {
    if let Gone::Erasing { by, .. } = row.gone {
        let wait = wait_row(step, by)?;
        let wait = wait.ok_or(StoreError::Corrupt("an object that waits for no order"))?;
        return Ok(Some(Ordered::Waits { until: wait.until }));
    }
    Ok(keeps(step, row, sync).map(|held| Ordered::Locked { held }))
}

/// A hold, or a lock that nobody can shorten. The lock that a manager can shorten does not stop him here: he and a person were there.
fn keeps<V: RegistryRead>(step: &Step<'_, V>, row: &ObjectRow, sync: &SpaceSync) -> Option<Held> {
    match held(step, row, sync) {
        Some(Held::LegalHold) => Some(Held::LegalHold),
        Some(Held::Until { .. }) | None => row
            .locks
            .strict_until(step.now)
            .map(|time| Held::Until { time }),
    }
}

fn out_of_sight<V: RegistryRead>(step: &mut Step<'_, V>, thing: Thing, by: RecordNumber) {
    let Thing { fact, row } = thing;
    let name = row.object.name.clone();
    let hidden = match (fact.seen, row.gone) {
        (ObjectSeen::There, _) => {
            step.move_object(&name, fact, ObjectMove::Hide { since: step.now });
            None
        }
        (ObjectSeen::Hidden { .. }, Gone::Hidden { since, until }) => Some((since, until)),
        (ObjectSeen::Hidden { since }, _) => Some((since, step.comes_back_until())),
    };
    let gone = Gone::Erasing { by, hidden };
    step.put_object(ObjectRow { gone, ..row });
}

// ---- holds ----

/// A new hold. An account that is being erased takes none: what is under an older hold stays until that one ends, and with a new one each time the
/// files of somebody who wants to be forgotten would stay for ever.
fn hold<V: RegistryRead>(
    step: &mut Step<'_, V>,
    on: &HoldOn,
    place: RecordPlace,
) -> Result<Done, Stop> {
    match open_to(&step.rows, step.account.account)? {
        // A court can want the files of an account that the operator has closed.
        OpenTo::All | OpenTo::WaysBack => {}
        OpenTo::KeptSpaces | OpenTo::Nobody => {
            let closing = AccountSays::ReadOnly(ReadOnlyWhy::Closing);
            return Err(NoSync::Account(closing).into());
        }
    }
    let (on, outcomes) = match on {
        HoldOn::Space => {
            let sync = step.sync()?;
            step.put_sync(SpaceSync {
                holds: sync.holds.saturating_add(1),
                ..sync
            });
            (HoldOn::Space, vec![Ordered::Now])
        }
        HoldOn::Objects { names } => {
            let mut outcomes = Vec::with_capacity(names.len());
            let mut on = Vec::new();
            for named in names {
                outcomes.push(match there(step, named)? {
                    Err(outcome) => outcome,
                    Ok(Thing { mut row, .. }) => {
                        row.holds = row.holds.saturating_add(1);
                        step.put_object(row);
                        on.push(named.clone());
                        Ordered::Now
                    }
                });
            }
            if on.is_empty() {
                return Ok(done(ordered(outcomes)?, false));
            }
            (HoldOn::Objects { names: on }, outcomes)
        }
    };
    let row = HoldRow {
        place,
        since: step.now,
        on,
        ends: HoldEnds::Open,
    };
    step.put(SyncFact::Hold(step.space.space, row));
    Ok(done(ordered(outcomes)?, true))
}

fn end_hold<V: RegistryRead>(
    step: &mut Step<'_, V>,
    hold: &RecordPlace,
    place: RecordPlace,
) -> Result<Done, Stop> {
    let row = hold_row(step, hold.number)?.filter(|row| row.place == *hold);
    let Some(row) = row else {
        return Ok(done(ordered(vec![Ordered::NotThere])?, false));
    };
    if let HoldEnds::Ordered { by } = row.ends {
        let wait = wait_row(step, by)?;
        let wait = wait.ok_or(StoreError::Corrupt("a hold that waits for no order"))?;
        let until = wait.until;
        return Ok(done(ordered(vec![Ordered::Waits { until }])?, false));
    }
    let until = after(step.now, WAITS);
    let ends = HoldEnds::Ordered { by: place.number };
    step.put(SyncFact::Hold(step.space.space, HoldRow { ends, ..row }));
    let what = Waiting::HoldEnd { hold: hold.number };
    waits(step, place, until, what);
    Ok(done(ordered(vec![Ordered::Waits { until }])?, true))
}

fn hold_row<V: RegistryRead>(
    step: &Step<'_, V>,
    number: RecordNumber,
) -> Result<Option<HoldRow>, StoreError> {
    match step.row(SyncPart::Hold(number))? {
        None => Ok(None),
        Some(SyncFact::Hold(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

// ---- orders that wait ----

fn waits<V: RegistryRead>(
    step: &mut Step<'_, V>,
    place: RecordPlace,
    until: LeaderTime,
    what: Waiting,
) {
    let row = WaitRow { place, until, what };
    step.put(SyncFact::Waits(step.space.space, row));
}

fn wait_row<V: RegistryRead>(
    step: &Step<'_, V>,
    number: RecordNumber,
) -> Result<Option<WaitRow>, StoreError> {
    match step.row(SyncPart::Waits(number))? {
        None => Ok(None),
        Some(SyncFact::Waits(_, row)) => Ok(Some(row)),
        Some(_) => Err(OTHER_ROW),
    }
}

/// Takes an order back that still waits. Everything is as if nobody had given it, only that both records stand in the log.
fn stop<V: RegistryRead>(step: &mut Step<'_, V>, order: &RecordPlace) -> Result<Done, Stop> {
    let wait = wait_row(step, order.number)?.filter(|wait| wait.place == *order);
    let Some(wait) = wait else {
        return Ok(done(ordered(vec![Ordered::NotThere])?, false));
    };
    let number = wait.place.number;
    match wait.what {
        Waiting::Lock { names, .. } => {
            for named in &names {
                let row = step.object_row(&named.name)?;
                if let Some(mut row) = row.filter(|row| row.locks.shorter == Some(number)) {
                    row.locks.shorter = None;
                    step.put_object(row);
                }
            }
        }
        Waiting::Erase { names } => {
            for named in &names {
                back_in_sight(step, named, number)?;
            }
        }
        Waiting::HoldEnd { hold } => {
            let row = hold_row(step, hold)?;
            let row = row.ok_or(StoreError::Corrupt("the end of a hold without the hold"))?;
            let ends = HoldEnds::Open;
            step.put(SyncFact::Hold(step.space.space, HoldRow { ends, ..row }));
        }
    }
    step.drop_row(SyncPart::Waits(number));
    Ok(done(ordered(vec![Ordered::Now])?, true))
}

/// Undoes [`out_of_sight`].
fn back_in_sight<V: RegistryRead>(
    step: &mut Step<'_, V>,
    named: &Named,
    number: RecordNumber,
) -> Result<(), Stop> {
    let Some(thing) = step.thing(&named.name)? else {
        return Ok(());
    };
    match thing.row.gone {
        Gone::Erasing { by, hidden } if by == number => match hidden {
            None => show(step, thing),
            Some((since, until)) => {
                let gone = Gone::Hidden { since, until };
                step.put_object(ObjectRow { gone, ..thing.row });
            }
        },
        Gone::No
        | Gone::Hidden { .. }
        | Gone::Erasing { .. }
        | Gone::Purged { .. }
        | Gone::Erased { .. } => {}
    }
    Ok(())
}

/// The time of an order has come, and nobody has stopped it.
pub(super) fn counts_now<V: RegistryRead>(
    step: &mut Step<'_, V>,
    wait: WaitRow,
) -> Result<(), Stop> {
    let number = wait.place.number;
    let left = match wait.what {
        Waiting::Lock { names, lock } => {
            for named in &names {
                lock_now(step, named, &lock, number)?;
            }
            Vec::new()
        }
        Waiting::Erase { names } => {
            let sync = step.sync()?;
            let mut left = Vec::new();
            for named in names {
                if let Erased::NotYet = erase_now(step, &named, number, &sync)? {
                    left.push(named);
                }
            }
            left
        }
        Waiting::HoldEnd { hold } => {
            hold_ends_now(step, hold)?;
            Vec::new()
        }
    };
    if left.is_empty() {
        step.drop_row(SyncPart::Waits(number));
    } else {
        let until = after(step.now, ONCE_MORE);
        waits(step, wait.place, until, Waiting::Erase { names: left });
    }
    Ok(())
}

fn lock_now<V: RegistryRead>(
    step: &mut Step<'_, V>,
    named: &Named,
    lock: &Lock,
    number: RecordNumber,
) -> Result<(), Stop> {
    let thing = step.thing(&named.name)?;
    let Some(mut row) = thing
        .map(|thing| thing.row)
        .filter(|row| row.object.hash == named.hash)
    else {
        return Ok(());
    };
    match lock.kind {
        LockKind::Compliance => row.locks = row.locks.and(*lock),
        // Somebody made it longer again since, so this order counts no more.
        LockKind::Governance if row.locks.shorter != Some(number) => return Ok(()),
        LockKind::Governance => {
            row.locks.governance = Some(lock.until).filter(|until| *until > step.now);
            row.locks.shorter = None;
        }
    }
    step.put_object(row);
    Ok(())
}

enum Erased {
    Done,
    /// A hold, or a lock that nobody can shorten, came since. It wins.
    NotYet,
}

fn erase_now<V: RegistryRead>(
    step: &mut Step<'_, V>,
    named: &Named,
    number: RecordNumber,
    sync: &SpaceSync,
) -> Result<Erased, Stop> {
    let Some(thing) = step.thing(&named.name)? else {
        return Ok(Erased::Done);
    };
    match thing.row.gone {
        Gone::Erasing { by, .. } if by == number => {}
        Gone::No
        | Gone::Hidden { .. }
        | Gone::Erasing { .. }
        | Gone::Purged { .. }
        | Gone::Erased { .. } => return Ok(Erased::Done),
    }
    if keeps(step, &thing.row, sync).is_some() {
        return Ok(Erased::NotYet);
    }
    let Thing { fact, row } = thing;
    step.move_object(&named.name, fact, ObjectMove::Purge);
    if let Some(log) = row.log {
        records_go_too(step, WhichLog::Named { log }, named)?;
    }
    let gone = Gone::Erased { at: step.now };
    step.put_object(ObjectRow { gone, ..row });
    Ok(Erased::Done)
}

/// The records of an erased pack leave the registry with the next regular work, and not weeks later.
fn records_go_too<V: RegistryRead>(
    step: &mut Step<'_, V>,
    log: WhichLog,
    pack: &Named,
) -> Result<(), StoreError> {
    let mut from = RecordNumber::FIRST;
    let mut rows = Vec::new();
    // The rows rise, and the newest one names the pack that has the records of all that it took the place of.
    while let Some(row) = packed_from(step, log, from)? {
        from = match row.through.number.next() {
            Some(behind) => behind,
            None => break,
        };
        rows.push(row);
    }
    let Some(erased) = rows.iter().rev().find(|row| row.pack == pack.hash).copied() else {
        return Ok(());
    };
    for row in rows {
        let began = erased.from == row.from && row.first <= erased.first;
        if began && row.rows != PackedRows::Gone {
            let rows = PackedRows::Until(step.now);
            let row = PackedRow { rows, ..row };
            step.put(SyncFact::Packed(step.space.space, row));
        }
    }
    Ok(())
}

/// The first stretch of packed records that begins at a number or behind it.
fn packed_from<V: RegistryRead>(
    step: &Step<'_, V>,
    log: WhichLog,
    from: RecordNumber,
) -> Result<Option<PackedRow>, StoreError> {
    let space = step.space.space;
    let key = SyncRowKey::Of(space, SyncPart::Packed(log, from));
    let one = PageLimit::ONE;
    let rows = step.rows.sync_rows_page(&step.account.account, &key, one)?;
    Ok(rows.into_iter().next().and_then(|row| match row.fact {
        SyncFact::Packed(of, row) if of == space && row.log == log => Some(row),
        SyncFact::Account(_)
        | SyncFact::Now(..)
        | SyncFact::Head(..)
        | SyncFact::Object(..)
        | SyncFact::LogEnd(..)
        | SyncFact::Record(..)
        | SyncFact::Same(..)
        | SyncFact::Packed(..)
        | SyncFact::Hold(..)
        | SyncFact::Waits(..)
        | SyncFact::Restore(..)
        | SyncFact::Ends(..)
        | SyncFact::Restores(_)
        | SyncFact::Signed(_)
        | SyncFact::OfTeam(_) => None,
    }))
}

fn hold_ends_now<V: RegistryRead>(
    step: &mut Step<'_, V>,
    number: RecordNumber,
) -> Result<(), Stop> {
    let row = hold_row(step, number)?;
    let row = row.ok_or(StoreError::Corrupt("the end of a hold without the hold"))?;
    match row.on {
        HoldOn::Space => {
            let sync = step.sync()?;
            step.put_sync(SpaceSync {
                holds: sync.holds.saturating_sub(1),
                ..sync
            });
        }
        HoldOn::Objects { names } => {
            for named in names {
                let row = step.object_row(&named.name)?;
                if let Some(mut row) = row.filter(|row| row.object == named) {
                    row.holds = row.holds.saturating_sub(1);
                    step.put_object(row);
                }
            }
        }
    }
    step.drop_row(SyncPart::Hold(number));
    Ok(())
}
