//! The questions of the protocol that this node does not know yet, and the one that everybody may ask.

use azlin_chain::TimeQuestion;
use azlin_wire::head::Header as _;
use azlin_wire::ids::HeadNumber;
use azlin_wire::refuse::UnsupportedVerb;
use azlin_wire::values::{Count, HeadCount, List, Told};
use azlin_wire::verbs::{
    After as ListAfter, HasMap, HeadGet, HeadList, HeldThing, HowMuch, LockGet, LogGet, MapGet,
    Newest, NodeSays, ObjectClass, ObjectList, ObjectVerify, ObjectVerifyBody, Ping, PingAnswer,
    ReplicaStatus, WhichObjects,
};

use super::super::test_bed::*;
use super::*;

fn ping() -> Ping {
    Ping {
        nonce: TimeQuestion::from_bytes([4; TimeQuestion::LEN]),
    }
}

/// RED when a verb that is not built is answered with "done", or ends the connection.
#[tokio::test]
async fn a_verb_that_is_not_built_says_so() {
    let bed = Bed::new();
    let (guest, _) = bed.stranger();
    let (got, after) = bed
        .ask_after(&guest, ReplicaStatus { space: HERS }, b"", None)
        .await;
    assert_eq!(got.refused(), UnsupportedVerb {}.into());
    assert_eq!(after, After::Same);
}

/// RED when the answer to a stranger says which node this is, or which release it runs, or when it has the signed time: the
/// key of the metadata group would then work for everybody who asks.
#[tokio::test]
async fn everybody_may_ask_whether_a_node_is_there() {
    let bed = Bed::new();
    let (stranger, _) = bed.stranger();
    let got = bed.ask(&stranger, ping(), b"").await.done::<PingAnswer>();
    assert_eq!((got.says, got.time), (NodeSays::Alive, Told::NotThere));

    let alice = bed.alice().await;
    let got = bed.ask(&alice, ping(), b"").await.done::<PingAnswer>();
    assert_eq!(got.says, NodeSays::Alive);
    let Told::Known(time) = got.time else {
        panic!("{:?}", got.time);
    };
    // it is the answer to her question, and not one that the server had from yesterday
    assert_eq!(time.time.told().time.as_secs(), NOW);
}

/// A client says "no answer" of these questions, and never "it may have been done". So they must not change anything.
/// RED when one of them logs an entry: `object_verify`, for example, tells what the servers have and orders no work.
#[tokio::test]
async fn a_question_that_only_reads_changes_nothing() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let (name, _) = bed.store(&alice, HERS, &bytes).await;
    let before = bed.desk.entries();
    assert!(!before.is_empty());
    let names = List::new(vec![name.clone()]).unwrap();
    let names = ObjectVerifyBody { names }.encode().unwrap();
    let nothing = Vec::new;
    let questions: [(Question, Vec<u8>); 9] = [
        (ping().into(), nothing()),
        (MapGet { has: HasMap::Never }.into(), nothing()),
        (get(&name, 0, HowMuch::ToTheEnd).into(), nothing()),
        (
            ObjectList {
                space: HERS,
                class: ObjectClass::Pack,
                which: WhichObjects::There,
                after: ListAfter::Start,
                most: Count::new(10).unwrap(),
            }
            .into(),
            nothing(),
        ),
        (
            HeadGet {
                space: HERS,
                newest: Newest::Never,
            }
            .into(),
            nothing(),
        ),
        (
            HeadList {
                space: HERS,
                from: HeadNumber::FIRST,
                most: HeadCount::new(10).unwrap(),
            }
            .into(),
            nothing(),
        ),
        (
            LogGet {
                space: HERS,
                what: LogWanted::Ends,
            }
            .into(),
            nothing(),
        ),
        (
            LockGet {
                space: HERS,
                of: HeldThing::Object { name },
            }
            .into(),
            nothing(),
        ),
        (ObjectVerify { space: HERS }.into(), names),
    ];
    for (question, body) in questions {
        let shown = format!("{question:?}");
        assert!(question.verb().only_reads(), "{shown}");
        bed.ask(&alice, question, &body).await;
        assert_eq!(bed.desk.entries(), before, "{shown}");
    }
    assert!(bed.desk.around().orders.is_empty());
}
