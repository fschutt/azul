//! Files that come back, and files that are looked at. What comes back is decided by the registry and has its tests there
//! (`azlin_registry::dispatch::sync`), and how the pieces of an object are has its tests in `s3d/stored`.

use azlin_chain::{LogEnd, RestoreNotice, RestoreRows, RestoreSig, RestoreSigner};
use azlin_proto::contract4::native::Status;
use azlin_seams::{Hash48, RestoreEpoch, Stamp};
use azlin_sync_node::{Order, What, WhichLog};
use azlin_wire::ids::{Again, HeadHash, HeadNumber, Named};
use azlin_wire::values::{Setting, ShardCount, Switch};
use azlin_wire::verbs::{MayLose, Pieces, Restoring, Returned, Returns};

use super::super::log::tests::{sent, signed, text};
use super::super::test_bed::*;
use super::*;

/// RED when the order to bring something back goes to the group as another one, or when the device hears of another outcome.
#[tokio::test]
async fn what_was_deleted_comes_back_by_a_signed_order() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let bytes = b"the letters";
    let letters = Named {
        name: name_of(bytes),
        hash: azlin_content::pack::pack_name(bytes),
    };
    let order = Order::Back {
        names: vec![letters],
    };
    let record = sent(&signed(text(HERS, WhichLog::Orders, What::Order(order))));
    let outcomes = List::new(vec![Returned::There]).unwrap();
    bed.desk.will_say(SyncReply::Ordered(OrderDone {
        again: Again::Now,
        says: OrderSays::Returned(Returns { outcomes }),
    }));
    let ask = ObjectRestore { space: HERS };
    let got = bed.ask(&laptop, ask, &record.encode().unwrap()).await;
    assert_eq!(got.done::<ObjectRestoreAnswer>().again, Again::Now);
    let outcomes = Returns::decode(&got.body).unwrap().outcomes;
    assert_eq!(outcomes.as_slice(), [Returned::There]);
    let order = SyncCmd::Order(GivenOrder {
        account: ALICE,
        space: HERS,
        way: OrderWay::Back,
        record,
    });
    assert_eq!(bed.desk.sync_orders(), [order]);
}

/// The paper says "back to entry 3". It can come from a server that somebody has taken over. RED when the group is asked although no key of the map
/// has signed it.
#[tokio::test]
async fn a_restore_that_the_operator_did_not_sign_orders_nothing() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let entry = LogEnd::Entry {
        number: std::num::NonZeroU64::new(3).unwrap(),
        hash: Hash48::from_bytes([3; 48]),
    };
    let rows = RestoreRows::of_space(HERS, entry, RestoreEpoch::ZERO).unwrap();
    let number = RestoreEpoch::new(NOW);
    let mut record = rows.record(number, Stamp::from_secs(NOW)).unwrap();
    record.signatures = vec![RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::from_bytes([1; 48]),
        sig: vec![1; 64],
    }];
    let rows = rows.show(|_| true).unwrap();
    let paper = SignedRestore::try_from(RestoreNotice { record, rows }).unwrap();
    let ask = RestoreAsOf {
        space: HERS,
        what: Restoring::SetBack {
            now: HeadNumber::new(9).unwrap(),
            hash: HeadHash::from_bytes([9; 48]),
            from: HeadNumber::new(3).unwrap(),
            without_the_gone: Switch::Off,
        },
    };
    let got = bed.ask(&laptop, ask, &paper.encode().unwrap()).await;
    assert_eq!(got.status(), Status::BadRequest);
    assert!(bed.desk.sync_orders().is_empty());
}

async fn looks(bed: &Bed, guest: &super::super::session::Guest, names: &[&ObjectName]) -> Got {
    let names = names.iter().map(|name| (*name).clone()).collect();
    let names = List::new(names).unwrap();
    let body = ObjectVerifyBody { names }.encode().unwrap();
    bed.ask(guest, ObjectVerify { space: HERS }, &body).await
}

/// A device frees its own copy of a file when it hears that the file is whole. RED when one that lacks a piece is told as whole, when an unknown name
/// gets the outcome of its neighbour, or when a server that cannot look says "lost".
#[tokio::test]
async fn each_object_has_its_own_outcome_and_silence_is_not_a_loss() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let (one, _) = bed.store(&laptop, HERS, &pack(1_000)).await;
    let nowhere = name_of(b"nobody has sent this one");
    let mut names = [&one, &nowhere];
    names.sort();
    let whole = ObjectHealth::Whole {
        read: Setting::Unset,
        pieces: Pieces::Home {
            may_lose: MayLose::OneServer,
        },
    };
    let short = ObjectHealth::Short {
        missing: ShardCount::new(1).unwrap(),
        spare: ShardCount::new(1).unwrap(),
        read: Setting::Unset,
    };
    for health in [short, whole] {
        bed.desk.around().health = health;
        let got = looks(&bed, &laptop, &names).await;
        got.done::<ObjectVerifyAnswer>();
        let healths = Healths::decode(&got.body).unwrap().outcomes;
        let right = names.map(|name| {
            if *name == one {
                health
            } else {
                ObjectHealth::NotThere
            }
        });
        assert_eq!(healths.as_slice(), right);
    }

    bed.desk.around().fault = Some(Fault::NoRows);
    let got = looks(&bed, &laptop, &names).await;
    got.done::<ObjectVerifyAnswer>();
    let healths = Healths::decode(&got.body).unwrap().outcomes;
    assert_eq!(healths.as_slice(), [NO_ANSWER; 2]);
}
