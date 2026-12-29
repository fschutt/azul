//! Which rows `azctl node strangers` touches. What it does to a database is in `signed_tests.rs`.

use super::*;

fn row(why: NotOurs) -> Stranger {
    Stranger {
        id: 7,
        name: "n7".to_string(),
        version: 1,
        why,
    }
}

const ALL: [NotOurs; 5] = [
    NotOurs::Signature,
    NotOurs::Name,
    NotOurs::Address,
    NotOurs::Removed,
    NotOurs::Older,
];

#[test]
fn only_a_row_that_somebody_else_wrote_is_deleted() {
    let removed = |knows: bool| ALL.map(|why| takes(Step::Remove, &row(why), knows));
    assert_eq!(removed(false), [true, true, true, true, false]);
    // the row of a server of ours that somebody spoiled is put back from a backup
    assert_eq!(removed(true), [false, false, false, true, false]);
}

#[test]
fn only_a_row_with_our_signature_is_taken_back() {
    for knows in [true, false] {
        let taken = ALL.map(|why| takes(Step::TakeBack, &row(why), knows));
        assert_eq!(taken, [false, false, false, true, true]);
        assert_eq!(
            ALL.map(|why| takes(Step::List, &row(why), knows)),
            [false; 5]
        );
    }
}
