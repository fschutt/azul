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
//! **An order to erase counts at the end only when whoever gave it could still give it then.** On Friday Bob orders that all files are erased, and on
//! Saturday somebody takes him out. On Sunday all files are there as before, also when nobody has seen the order. The log of orders says beside it that
//! it had no effect ([`Waiting::WithoutEffect`]). The same is true when Bob only reads by then, and when the laptop was thrown out that gave the order.
//!
//! The storage can come back from a copy while an order waits. Then the 48 hours begin again, because nobody could stop it meanwhile, and the word that
//! stopped it may be lost.
//!
//! The record and what it does are one step. An order that changes no object, because all of them are gone already, writes no record. With a passkey
//! beside it the record is written in any case. Otherwise a program on Anna's laptop could keep her refused order to erase, send it again when the
//! lock is over, and it would count without her.

use azlin_contract::{BucketOp, ReadOnlyWhy};
use azlin_regbase::{LeaderTime, Named, ObjectName, RecordNumber, RecordPlace};
use azlin_seams::Span;
use azlin_sync_node::{HoldOn, LockKind, Order, SignedRecord, What, WhichLog};
use azlin_wire::head::Header;
use azlin_wire::values::List;
use azlin_wire::verbs::{Deleted, Deletions, Held, Ordered, Outcomes, Record, Returned, Returns};

use super::author::{Author, Writers};
use super::objects::{held, hide, may_come, may_go, show, Deleting, Returning};
use super::records::{next, read, record_row, same, write, Room};
use super::refused::{BadRecord, NoSync, NotHis};
use super::step::{after, Step, Stop, Thing, HIDDEN_LEAST, OTHER_ROW};
use super::{Again, GivenOrder, OrderDone, OrderSays, OrderWay};
use crate::check::{takes, AccountSays};
use crate::dispatch::requests;
use crate::erase_rows::{open_to, OpenTo};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::restore::newest_of_storage;
use crate::store::{PageLimit, RegistryRead};
use crate::sync_rows::{
    each_sync_row, GoOn, Gone, HoldEnds, HoldRow, Lock, ObjectMove, ObjectRow, ObjectSeen,
    PackedRow, PackedRows, SpaceSync, SyncFact, SyncPart, SyncRowKey, WaitRow, Waiting,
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
    let somebody_was_there = !record.passkeys().is_empty();
    let Done { says, record } = carry_out(step, order, &author, next.place)?;
    match record {
        Writes::Nothing if !somebody_was_there => {}
        Writes::TheRecord | Writes::Nothing => {
            write(step, next, Room::Unbounded)?;
        }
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

/// Whether an order changed something. If not, its record is written only when a person was there.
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
    let wait = wait_row(step, number)?;
    let sync = step.sync()?;
    let one = |named: &Named| -> Result<Ordered, StoreError> {
        let waits = wait.as_ref().and_then(|wait| wait.waits_for(named));
        Ok(match (step.thing(&named.name)?, waits) {
            (Some(thing), _) if thing.fact.hash != named.hash => Ordered::Changed {
                hash: thing.fact.hash,
            },
            (Some(_), Some(until)) => Ordered::Waits { until },
            (Some(thing), None) => how_it_is(step, order, &thing, &sync),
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
                    Returning::StaysShown(_) => Returned::There,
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
        Order::HoldEnd { hold } => {
            let there = hold_row(step, hold.number)?.is_some_and(|row| row.place == *hold);
            let until = wait.and_then(|wait| wait.waits_until());
            ordered(vec![match until {
                _ if !there => Ordered::Now,
                Some(until) => Ordered::Waits { until },
                None => Ordered::WithoutEffect,
            }])
        }
        Order::Hold {
            on: HoldOn::Space, ..
        }
        | Order::Stop { .. } => ordered(vec![Ordered::Now]),
    }
}

/// What an order did to an object that is there and for which it does not wait.
fn how_it_is<V: RegistryRead>(
    step: &Step<'_, V>,
    order: &Order,
    thing: &Thing,
    sync: &SpaceSync,
) -> Ordered {
    match order {
        // If the order had counted, the bytes would be gone.
        Order::Erase { .. } => match keeps(step, &thing.row, sync) {
            Some(held) => Ordered::Locked { held },
            None => Ordered::WithoutEffect,
        },
        Order::Lock {
            kind: LockKind::Compliance,
            until,
            ..
        } => match thing.row.locks.compliance {
            Some(time) if time > *until => Ordered::Locked {
                held: Held::Until { time },
            },
            Some(time) if time == *until => Ordered::Now,
            Some(_) | None => Ordered::WithoutEffect,
        },
        // A later order may have made the lock longer or shorter again. This one did its work all the same.
        Order::Lock {
            kind: LockKind::Governance,
            ..
        }
        | Order::Delete { .. }
        | Order::Back { .. }
        | Order::Hold { .. }
        | Order::HoldEnd { .. }
        | Order::Stop { .. } => Ordered::Now,
    }
}

// ---- delete and bring back ----

fn delete<V: RegistryRead>(step: &mut Step<'_, V>, names: &[Named]) -> Result<Done, Stop> {
    let sync = step.sync()?;
    let mut outcomes = Vec::with_capacity(names.len());
    let mut gone = Vec::new();
    for named in names {
        outcomes.push(match may_go(step, named, &sync)? {
            Deleting::Stays(outcome) => outcome,
            Deleting::Goes(thing) => {
                hide(step, thing);
                gone.push(&named.name);
                Deleted::Gone
            }
        });
    }
    out_of_the_inbox(step, &gone)?;
    Ok(done(deleted(outcomes)?, !gone.is_empty()))
}

/// Writes down that files which came in through a file request were taken out of it. Otherwise the list of the files that wait there shows them for
/// ever, and a sender who asks again gets the same file in a second time.
///
/// All files of an order go in one call, because the count of a request is one row. Whoever brings such a file back later finds it among the objects
/// of the space and not in the list.
fn out_of_the_inbox<V: RegistryRead>(
    step: &mut Step<'_, V>,
    gone: &[&ObjectName],
) -> Result<(), StoreError> {
    let files: Vec<_> = gone
        .iter()
        .filter_map(|name| match name {
            ObjectName::Drop { request, drop } => Some((*request, *drop)),
            ObjectName::Pack { .. } | ObjectName::Repository { .. } => None,
        })
        .collect();
    let out = requests::taken_out(&step.rows, step.account.account, &files, step.now)?;
    step.change(&out);
    Ok(())
}

fn bring_back<V: RegistryRead>(step: &mut Step<'_, V>, names: &[Named]) -> Result<Done, Stop> {
    let mut outcomes = Vec::with_capacity(names.len());
    let mut changed = false;
    for named in names {
        outcomes.push(match may_come(step, named)? {
            Returning::Stays(outcome) => outcome,
            // Everybody can read it already, because a restore has shown it. If that one does not go to its end, the object stays all the same.
            Returning::StaysShown(row) => {
                step.put_object(row);
                changed = true;
                Returned::There
            }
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
        waits(step, place, until, Waiting::Lock { names, lock })?;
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
            let now = locks.governance.filter(|until| *until > step.settled);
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
        LockKind::Compliance => match locks.strict_until(step.settled) {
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
            Some(thing) => match keeps(step, &thing.row, &sync) {
                Some(held) => Ordered::Locked { held },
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
        waits(step, place, until, Waiting::Erase { names: waiting })?;
    }
    Ok(done(ordered(outcomes)?, changed))
}

/// A hold, or a lock that nobody can shorten. The lock that a manager can shorten does not stop him here: he and a person were there.
fn keeps<V: RegistryRead>(step: &Step<'_, V>, row: &ObjectRow, sync: &SpaceSync) -> Option<Held> {
    match held(step, row, sync) {
        Some(Held::LegalHold) => Some(Held::LegalHold),
        Some(Held::Until { .. }) | None => row
            .locks
            .strict_until(step.settled)
            .map(|time| Held::Until { time }),
    }
}

/// An object that waits for an older order already stays with that one. When somebody stops the older one, this order takes its place.
fn out_of_sight<V: RegistryRead>(step: &mut Step<'_, V>, thing: Thing, by: RecordNumber) {
    let Thing { fact, row } = thing;
    if let Gone::Erasing { .. } = row.gone {
        return;
    }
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
    let until = after(step.now, WAITS);
    match row.ends {
        HoldEnds::Open => {
            let ends = HoldEnds::Ordered { by: place.number };
            step.put(SyncFact::Hold(step.space.space, HoldRow { ends, ..row }));
        }
        // Another admin has ordered it before. When somebody stops that order, this one still waits.
        HoldEnds::Ordered { .. } => {}
    }
    let what = Waiting::HoldEnd { hold: hold.number };
    waits(step, place, until, what)?;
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

/// Lets an order wait. While the servers do not agree on the time none begins to: the time can stand still for a day and then go on, and the order would
/// count a day early.
fn waits<V: RegistryRead>(
    step: &mut Step<'_, V>,
    place: RecordPlace,
    until: LeaderTime,
    what: Waiting,
) -> Result<(), NoSync> {
    step.ctx.waits_begin()?;
    step.put(SyncFact::Waits(
        step.space.space,
        WaitRow { place, until, what },
    ));
    Ok(())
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
    let nowhere = |outcome| Ok(done(ordered(vec![outcome])?, false));
    let wait = wait_row(step, order.number)?.filter(|wait| wait.place == *order);
    let Some(wait) = wait else {
        return nowhere(Ordered::NotThere);
    };
    let number = wait.place.number;
    match wait.what.clone() {
        Waiting::WithoutEffect => return nowhere(Ordered::WithoutEffect),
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
            let others = others_that_wait(step, number)?;
            for named in &names {
                back_in_sight(step, named, number, &others)?;
            }
        }
        Waiting::HoldEnd { hold } => {
            let row = hold_row(step, hold)?;
            let mine = HoldEnds::Ordered { by: number };
            // If it is gone, another order has ended it.
            if let Some(row) = row.filter(|row| row.ends == mine) {
                let others = others_that_wait(step, number)?;
                let other = others.iter().find(|other| other.what == wait.what);
                let ends = other.map_or(HoldEnds::Open, |other| HoldEnds::Ordered {
                    by: other.place.number,
                });
                step.put(SyncFact::Hold(step.space.space, HoldRow { ends, ..row }));
            }
        }
    }
    step.drop_row(SyncPart::Waits(number));
    Ok(done(ordered(vec![Ordered::Now])?, true))
}

/// The other orders of the space that still wait.
fn others_that_wait<V: RegistryRead>(
    step: &Step<'_, V>,
    number: RecordNumber,
) -> Result<Vec<WaitRow>, StoreError> {
    let space = step.space.space;
    let from = SyncRowKey::Of(space, SyncPart::Waits(RecordNumber::FIRST));
    let mut others = Vec::new();
    each_sync_row(&step.rows, &step.account.account, from, |row| {
        match row.fact {
            SyncFact::Waits(of, row) if of == space => {
                if row.place.number != number && row.waits_until().is_some() {
                    others.push(row);
                }
            }
            // here begin the other rows of the space
            _ => return Ok(GoOn::Enough),
        }
        Ok::<GoOn, StoreError>(GoOn::Yes)
    })?;
    Ok(others)
}

/// Undoes [`out_of_sight`]. When one of the `others` names the object too, it waits for that one from now on.
///
/// Example: Anna orders to erase A, and Bob orders to erase A and B. Carl stops the order of Anna. A still goes with that of Bob, which nobody has
/// stopped.
fn back_in_sight<V: RegistryRead>(
    step: &mut Step<'_, V>,
    named: &Named,
    number: RecordNumber,
    others: &[WaitRow],
) -> Result<(), Stop> {
    let Some(thing) = step.thing(&named.name)? else {
        return Ok(());
    };
    match thing.row.gone {
        Gone::Erasing { by, hidden } if by == number => {
            let erases = |other: &&WaitRow| match &other.what {
                Waiting::Erase { names } => names.contains(named),
                Waiting::Lock { .. } | Waiting::HoldEnd { .. } | Waiting::WithoutEffect => false,
            };
            let other = others.iter().find(erases).map(|other| other.place.number);
            let gone = match (other, hidden) {
                (Some(by), _) => Gone::Erasing { by, hidden },
                (None, Some((since, until))) => Gone::Hidden { since, until },
                (None, None) => {
                    show(step, thing);
                    return Ok(());
                }
            };
            step.put_object(ObjectRow { gone, ..thing.row });
        }
        Gone::No
        | Gone::Hidden { .. }
        | Gone::Erasing { .. }
        | Gone::Purged { .. }
        | Gone::Erased { .. } => {}
    }
    Ok(())
}

/// What became of an order whose time has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Counted {
    Counts,
    /// Whoever gave it could not give it any more.
    WithoutEffect,
}

/// Whether the author of an order could give it now.
fn could_still_give_it<V: RegistryRead>(
    step: &Step<'_, V>,
    writers: &dyn Writers,
    number: RecordNumber,
) -> Result<bool, Stop> {
    const GONE: StoreError = StoreError::Corrupt("an order that waits, without its record");
    let row = record_row(step, WhichLog::Orders, number)?.ok_or(GONE)?;
    let record = Record::decode(&row.record).map_err(|_| GONE)?;
    let record = read(step.space.space, WhichLog::Orders, &record).map_err(|_| GONE)?;
    let What::Order(order) = &record.text().what else {
        return Err(GONE.into());
    };
    let author = writers.still(&step.space, &record)?;
    Ok(author.is_some_and(|author| may_order(&author, order).is_ok()))
}

/// Until when an order waits again, because the storage came back from a copy after it was given.
///
/// Example: on Thursday a thief orders that all files are erased. The copy is of Thursday, and on Friday somebody stops the order. Then the storage
/// burns, and on Monday it comes back as it was on Thursday: the order is there, and the word that stopped it is lost. Its 48 hours are over, and
/// without this it would count before anybody can say it again.
pub(super) fn waits_again<V: RegistryRead>(
    step: &Step<'_, V>,
    wait: &WaitRow,
) -> Result<Option<LeaderTime>, StoreError> {
    let back = newest_of_storage(&step.rows)?;
    // The number of a restore is the time at which the operator made it, in seconds.
    let back = LeaderTime::from_secs(back.get());
    let long_enough = wait.until >= after(back, WAITS);
    // From now on, and not from then: it can take days until the servers run again.
    Ok((!long_enough).then(|| after(step.now, WAITS)))
}

/// The time of an order has come, and nobody has stopped it.
pub(super) fn counts_now<V: RegistryRead>(
    step: &mut Step<'_, V>,
    writers: &dyn Writers,
    wait: WaitRow,
) -> Result<Counted, Stop> {
    let number = wait.place.number;
    let left = match wait.what {
        // it waits no longer, so no time comes for it
        Waiting::WithoutEffect => return Ok(Counted::WithoutEffect),
        Waiting::Erase { names } if !could_still_give_it(step, writers, number)? => {
            let others = others_that_wait(step, number)?;
            for named in &names {
                back_in_sight(step, named, number, &others)?;
            }
            let row = WaitRow {
                place: wait.place,
                until: step.now,
                what: Waiting::WithoutEffect,
            };
            step.put(SyncFact::Waits(step.space.space, row));
            return Ok(Counted::WithoutEffect);
        }
        Waiting::Lock { names, lock } => {
            for named in &names {
                lock_now(step, named, &lock, number)?;
            }
            Vec::new()
        }
        // Somebody used the recovery code of the account since, for example. The files stay until that is cleared up.
        Waiting::Erase { names } if takes(&step.account, step.now, BucketOp::Delete).is_err() => {
            names
        }
        Waiting::Erase { names } => {
            let sync = step.sync()?;
            let mut left = Vec::new();
            let mut gone = Vec::new();
            for named in &names {
                match erase_now(step, named, &sync)? {
                    Erased::Now => gone.push(&named.name),
                    Erased::Before => {}
                    Erased::NotYet => left.push(named.clone()),
                }
            }
            // Not before: when somebody stops the order, the file waits for its reader again.
            out_of_the_inbox(step, &gone)?;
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
        let row = WaitRow {
            place: wait.place,
            until: after(step.now, ONCE_MORE),
            what: Waiting::Erase { names: left },
        };
        step.put(SyncFact::Waits(step.space.space, row));
    }
    Ok(Counted::Counts)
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
    Now,
    /// It went before, or somebody has sent other bytes with this name since.
    Before,
    /// A hold, or a lock that nobody can shorten, came since. It wins, and the order asks again a day later.
    NotYet,
}

fn erase_now<V: RegistryRead>(
    step: &mut Step<'_, V>,
    named: &Named,
    sync: &SpaceSync,
) -> Result<Erased, Stop> {
    let thing = step.thing(&named.name)?;
    let Some(thing) = thing.filter(|thing| thing.fact.hash == named.hash) else {
        return Ok(Erased::Before);
    };
    match thing.row.gone {
        // It can wait for another order that names it too. This one was not stopped, and its time has come.
        Gone::Erasing { .. } => {}
        Gone::No | Gone::Hidden { .. } | Gone::Purged { .. } | Gone::Erased { .. } => {
            return Ok(Erased::Before)
        }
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
    Ok(Erased::Now)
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
pub(super) fn packed_from<V: RegistryRead>(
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
        | SyncFact::Person(_)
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
        | SyncFact::SetsBack(..)
        | SyncFact::Restores(_)
        | SyncFact::Signed(_)
        | SyncFact::OfTeam(_) => None,
    }))
}

fn hold_ends_now<V: RegistryRead>(
    step: &mut Step<'_, V>,
    number: RecordNumber,
) -> Result<(), Stop> {
    // Two admins can have ordered it, and then the first of the two orders has ended it.
    let Some(row) = hold_row(step, number)? else {
        return Ok(());
    };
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
