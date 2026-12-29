//! The plan of the kills: repeatable, and every combination is in it.

use std::collections::BTreeSet;

use super::*;

/// What tells two kinds of kill apart, without the drawn numbers.
fn kind(kill: &Kill) -> (u8, bool, Back) {
    let when = match kill.when {
        When::InTheMiddle { .. } => 0,
        When::BeforeTheCommit => 1,
        When::BeforeTheAnswer => 2,
    };
    (when, kill.whom == Whom::ItsNode, kill.back)
}

#[test]
fn eighteen_kills_have_every_part_of_an_upload_with_every_node_and_every_way_back() {
    let kills = plan(7, 18);
    let kinds: BTreeSet<_> = kills.iter().map(kind).collect();
    assert_eq!(kinds.len(), 3 * 2 * 2, "{kinds:?}");
    // over a whole run both of the other nodes have their turn
    let whom: BTreeSet<_> = plan(7, 50).iter().map(|kill| kill.whom).collect();
    assert_eq!(whom.len(), 3, "{whom:?}");
}

#[test]
fn the_same_number_gives_the_same_plan_and_another_one_does_not() {
    assert_eq!(plan(7, 50), plan(7, 50));
    assert_ne!(plan(7, 50), plan(8, 50));
    // a longer run begins with the same kills, so the 12th of 50 can be repeated with 12
    assert_eq!(plan(7, 50)[..12], plan(7, 12)[..]);
}

#[test]
fn a_kill_in_the_middle_is_never_at_an_edge() {
    for kill in plan(1, 600) {
        if let When::InTheMiddle { percent } = kill.when {
            assert!((5..=95).contains(&percent), "{kill:?}");
        }
        assert!(
            kill.bytes < ByteSize::kib(4 * 1024 - 256),
            "{kill:?}: one pack cannot hold it"
        );
    }
}
