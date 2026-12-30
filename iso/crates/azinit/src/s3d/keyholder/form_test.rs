//! Each value comes back from its bytes as it went in, and no second text reads as the same value.

use std::fmt::Debug;

use azlin_proto::keys::Seed;
use azlin_regbase::UserGroupId;
use azlin_registry::keys::Pinned;

use super::super::bed::{assertion, at, facts, Bed};
use super::*;

fn comes_back<T: OneForm + PartialEq + Debug>(value: &T) {
    let bytes = value.write().unwrap();
    assert_eq!(T::read(&bytes).as_ref(), Ok(value));
    let one_more = [&bytes[..], &[0]].concat();
    assert_ne!(T::read(&one_more).as_ref(), Ok(value), "two forms");
}

#[tokio::test]
async fn the_values_of_a_question_come_back_as_they_went_in() {
    let bed = Bed::founded().await;
    let rows = bed.key_rows();
    comes_back(&rows[0].public);
    comes_back(&rows[0].public.id());
    comes_back(&rows[0].epoch);
    comes_back(&rows);
    match bed.pins.now() {
        Pinned::Known(pins) => comes_back(&pins),
        Pinned::Missing => panic!("a group without numbers"),
    }
    for kind in KeyKind::VARIANTS {
        comes_back(kind);
    }
    comes_back(&at(5));
    comes_back(&VoterId::new(3));
    comes_back(&VoterSet::new(vec![VoterId::new(1), VoterId::new(3)]).unwrap());
    comes_back(&AnchorSet::empty());
    let links = Seed::generate().mesh_keys().verify_keys();
    comes_back(&Id::of(&links));
    comes_back(&links);
    comes_back(&facts(1, at(0)));
    comes_back(&assertion(at(0)));
    let key = BoxKey::generate();
    let same = BoxKey::read(&key.write().unwrap()).unwrap();
    assert_eq!(same.public_b64(), key.public_b64());
}

/// The database gives the groups of a person in any order.
#[test]
fn the_groups_of_a_paper_stand_in_their_order() {
    let [a, b] = [1, 2].map(|n| UserGroupId::from_bytes([n; 16]));
    let mut paper = assertion(at(0));
    paper.groups = vec![b, a, b];
    let read = AssertionClaims::read(&paper.write().unwrap()).unwrap();
    assert_eq!(read.groups, [a, b]);
}

#[test]
fn a_text_that_is_no_value_is_refused() {
    let read = |text: &str| serde_json::from_str::<InBytes<LeaderTime>>(text);
    let text = serde_json::to_string(&InBytes(at(5))).unwrap();
    assert_eq!(read(&text).unwrap(), InBytes(at(5)));
    for other in ["\"AAAA\"", "\"!\"", "5", "null"] {
        assert!(read(other).is_err(), "{other}");
    }
}
