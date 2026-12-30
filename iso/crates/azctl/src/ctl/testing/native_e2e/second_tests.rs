//! Which two servers die in which step.

use std::collections::BTreeSet;

use super::*;

#[test]
fn six_steps_have_every_pair_in_both_orders() {
    let names = ["n1", "n2", "n3"].map(str::to_string);
    let pairs = (0..6).map(|step| pair(&names, step).unwrap());
    let pairs: BTreeSet<_> = pairs.collect();
    assert_eq!(pairs.len(), 6);
    assert!(pairs.iter().all(|(first, second)| first != second));
    assert!(pair(&names[..2], 0).is_err());
}

/// Every step has to meet the case, by what the disks say.
#[test]
fn a_step_counts_only_when_too_few_pieces_of_all_that_is_new_are_left() {
    use azlin_proto::units::Secs;
    let left = |thing, pieces| Left {
        thing,
        seen: Seen::Committed {
            before: Secs::new(9),
            pieces,
            chunks: vec!["ab".to_string()],
        },
    };
    let pack = |number| Thing::Pack {
        number,
        id: "ab".to_string(),
    };
    let entry = Thing::Entry {
        number: 3,
        object: "log/3".to_string(),
    };
    let new = |of_pack| {
        let new = [left(pack(2), of_pack), left(entry.clone(), 3)];
        let old = [left(pack(1), 4), left(Thing::Head, 2)];
        new.into_iter().chain(old).collect::<Vec<Left>>()
    };
    assert_eq!(reached(&new(3), 2, 3), Ok(()));
    // a piece of the pack went home before the second kill
    assert!(reached(&new(4), 2, 3).is_err());
    // the disks were not asked for the head
    assert!(reached(&new(3)[..3], 2, 3).is_err());
}
