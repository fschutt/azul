//! Locks and holds on their way to the group. What a lock does, who may set it and for how long is decided by the registry and has its tests there
//! (`azlin_registry::dispatch::sync`).

use azlin_proto::contract4::native::Status;
use azlin_regbase::SpaceId;
use azlin_sync_node::{HoldOn, Order as Said, What, WhichLog};
use azlin_wire::ids::Again;
use azlin_wire::values::{List, Told};
use azlin_wire::verbs::{HeldThing, Ordered};

use super::super::log::tests::{sent, signed, text};
use super::super::test_bed::*;
use super::*;

/// The record of an order for this space.
fn orders(space: SpaceId, order: Said) -> Record {
    sent(&signed(text(space, WhichLog::Orders, What::Order(order))))
}

/// "Lift nothing here, there is a lawsuit."
fn hold() -> Said {
    Said::Hold {
        on: HoldOn::Space,
        why: b"the lawsuit of Mueller".to_vec(),
    }
}

/// "Delete the letters now and for good."
fn erase() -> Said {
    let bytes = b"the letters";
    let letters = azlin_wire::ids::Named {
        name: name_of(bytes),
        hash: azlin_content::pack::pack_name(bytes),
    };
    Said::Erase {
        names: vec![letters],
    }
}

/// The group took the order, and this became of its one object.
fn done(outcome: Ordered) -> SyncReply {
    let outcomes = List::new(vec![outcome]).unwrap();
    SyncReply::Ordered(OrderDone {
        again: Again::Now,
        says: OrderSays::Ordered(Outcomes { outcomes }),
    })
}

/// RED when an order goes to the group as another one, or when the device does not hear that a lock is still waiting.
#[tokio::test]
async fn a_lock_and_a_hold_become_orders_of_their_message() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let until = azlin_regbase::LeaderTime::from_secs(NOW + 48 * HOUR);
    let waits = Ordered::Waits { until };

    let record = orders(HERS, erase());
    bed.desk.will_say(done(waits));
    let ask = LockSet { space: HERS };
    let got = bed.ask(&laptop, ask, &record.encode().unwrap()).await;
    assert_eq!(got.done::<LockSetAnswer>().again, Again::Now);
    let outcomes = Outcomes::decode(&got.body).unwrap().outcomes;
    assert_eq!(outcomes.as_slice(), [waits]);

    let of_the_hold = orders(HERS, hold());
    bed.desk.will_say(done(Ordered::Now));
    let ask = HoldSet { space: HERS };
    let got = bed.ask(&laptop, ask, &of_the_hold.encode().unwrap()).await;
    assert_eq!(got.done::<HoldSetAnswer>().again, Again::Now);

    let order = |way, record| {
        SyncCmd::Order(GivenOrder {
            account: ALICE,
            space: HERS,
            way,
            record,
        })
    };
    let right = [
        order(OrderWay::Lock, record),
        order(OrderWay::Hold, of_the_hold),
    ];
    assert_eq!(bed.desk.sync_orders(), right);
}

/// A program that may lock gets an order from somebody and sends it with its own message. RED when the end of a hold comes in as a lock, or an order
/// for one space counts in another one.
#[tokio::test]
async fn an_order_that_came_with_another_message_reaches_nobody() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let lock = LockSet { space: HERS };
    let of_a_hold = orders(HERS, hold()).encode().unwrap();
    let got = bed.ask(&laptop, lock, &of_a_hold).await;
    assert_eq!(got.status(), Status::BadRequest, "a hold as a lock");
    let ask = HoldSet { space: HERS };
    let of_a_lock = orders(HERS, erase()).encode().unwrap();
    let got = bed.ask(&laptop, ask, &of_a_lock).await;
    assert_eq!(got.status(), Status::BadRequest, "a lock as a hold");
    let ask = HoldSet { space: HERS };
    let of_his_space = orders(HIS, hold()).encode().unwrap();
    let got = bed.ask(&laptop, ask, &of_his_space).await;
    assert_eq!(got.status(), Status::BadRequest, "another space");
    let ask = HoldSet { space: HERS };
    let got = bed.ask(&laptop, ask, &record().encode().unwrap()).await;
    assert_eq!(got.status(), Status::BadRequest, "no order at all");
    assert!(bed.desk.sync_orders().is_empty());
}

/// A device deletes when it hears that there is no lock. RED when a server that cannot read its rows says so.
#[tokio::test]
async fn rows_that_cannot_be_read_are_not_the_word_that_there_is_no_lock() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let ask = || LockGet {
        space: HERS,
        of: HeldThing::Space,
    };
    // This server has no row of the space.
    let got = bed.ask(&laptop, ask(), b"").await;
    assert_eq!(got.done::<LockGetAnswer>().lock, Told::NotThere);
    bed.desk.around().fault = Some(Fault::NoRows);
    let got = bed.ask(&laptop, ask(), b"").await;
    assert_eq!(got.status(), Status::RetryAfter);
}
