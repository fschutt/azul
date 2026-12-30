//! The questions of the protocol that this node does not know yet, and the one that everybody may ask.

use azlin_wire::refuse::UnsupportedVerb;
use azlin_wire::values::Count;
use azlin_wire::verbs::{
    After as ListAfter, HasMap, HeadGet, HowMuch, MapGet, Newest, NodeSays, ObjectClass,
    ObjectList, ObjectVerify, Ping, PingAnswer, PriceList, SessionRefresh,
};

use super::super::test_bed::*;
use super::*;

/// RED when a verb that is not built is answered with "done", or ends the connection.
#[tokio::test]
async fn a_verb_that_is_not_built_says_so() {
    let bed = Bed::new();
    let (guest, _) = bed.stranger();
    let questions: [(Question, &[u8]); 2] = [
        (PriceList {}.into(), b""),
        (SessionRefresh {}.into(), b"a request for a new credential"),
    ];
    for (question, body) in questions {
        let (got, after) = bed.ask_after(&guest, question, body, None).await;
        assert_eq!(got.refused(), UnsupportedVerb {}.into());
        assert_eq!(after, After::Same);
    }
}

/// RED when the answer to a stranger says which node this is, or which release it runs.
#[tokio::test]
async fn everybody_may_ask_whether_a_node_is_there() {
    let bed = Bed::new();
    let (stranger, alice) = (bed.stranger().0, bed.alice().await);
    for guest in [stranger, alice] {
        let got = bed.ask(&guest, Ping {}, b"").await;
        assert_eq!(got.done::<PingAnswer>().says, NodeSays::Alive);
    }
}

/// A client says "no answer" of these questions, and never "it may have been done". So they must not change anything.
/// RED when one of them logs an entry. `object_verify` is not built yet; when it is, it tells of the last look at the
/// disks and does not begin one.
#[tokio::test]
async fn a_question_that_only_reads_changes_nothing() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let (name, _) = bed.store(&alice, HERS, &bytes).await;
    let before = bed.desk.entries();
    assert!(!before.is_empty());
    let questions: [Question; 6] = [
        Ping {}.into(),
        MapGet { has: HasMap::Never }.into(),
        get(&name, 0, HowMuch::ToTheEnd).into(),
        ObjectList {
            space: HERS,
            class: ObjectClass::Pack,
            after: ListAfter::Start,
            most: Count::new(10).unwrap(),
        }
        .into(),
        HeadGet {
            space: HERS,
            newest: Newest::Never,
        }
        .into(),
        ObjectVerify { space: HERS }.into(),
    ];
    for question in questions {
        let shown = format!("{question:?}");
        bed.ask(&alice, question, b"").await;
        assert_eq!(bed.desk.entries(), before, "{shown}");
    }
}
