//! Several orders in one entry.

use std::cell::Cell;

use super::support::{anybody, credential_key, entry, gets_a_key, nonce, refresh, Failing};
use crate::digest::registry_digest;
use crate::dispatch::{apply, apply_batch, Answer, By, Command, Stopped};
use crate::error::{Invariant, StoreError};
use crate::rows::KeyState;
use crate::session::RefreshOutcome;
use crate::store::{RegistryRead, RegistryStore};
use crate::testkit::Fixture;

/// Three refreshes of one device: a good one, one for a key that is not in use, and one that comes from a
/// copy of the key, because it does not know the credential that the first one gave out.
fn three(fx: &mut Fixture) -> Vec<Command> {
    let old = credential_key(fx, 1, KeyState::Previous);
    let now = credential_key(fx, 2, KeyState::Active);
    let key = gets_a_key(fx);
    vec![
        refresh(fx, &key, None, 1, now),
        refresh(fx, &key, Some(1), 2, old),
        refresh(fx, &key, Some(9), 3, now),
    ]
}

fn is_granted(answer: &Answer) -> bool {
    matches!(answer, Answer::Refresh(RefreshOutcome::Granted(_)))
}

#[test]
fn each_order_sees_what_the_one_before_it_wrote() {
    let mut fx = Fixture::personal();
    let orders = three(&mut fx);
    let entry = entry(&fx, 10);
    let (whether, yes) = anybody();
    let by = By::Asked {
        whether: &whether,
        yes: &yes,
    };

    let mut together = fx.reg.clone();
    let answers = apply_batch(&mut together, &entry, by, &orders).expect("the store answers");
    assert!(is_granted(&answers[0].answer));
    // the second is refused, and the third counts all the same
    assert_eq!(
        answers[1].answer,
        Answer::Stopped(Stopped::AnotherKeyIsActive)
    );
    assert!(is_granted(&answers[2].answer));
    let row = together.device(&fx.device).expect("the store answers");
    let row = row.expect("the device is there");
    assert_eq!(row.last_given.map(|last| last.gave), Some(nonce(3)));
    // only somebody who has seen the first one can tell that the third one is not its owner
    assert_eq!(row.twice_on, Some(fx.today));

    // one after the other, each in an entry of its own, ends with the same registry
    let mut single = fx.reg.clone();
    for order in &orders {
        let applied = apply(&single, &entry, order).expect("the store answers");
        single.commit(&applied.changes).expect("the store takes it");
    }
    assert_eq!(registry_digest(&together), registry_digest(&single));
}

#[test]
fn a_disk_that_fails_ends_the_whole_batch() {
    let mut fx = Fixture::personal();
    let orders = three(&mut fx);
    let entry = entry(&fx, 10);
    let (whether, yes) = anybody();
    let by = By::Asked {
        whether: &whether,
        yes: &yes,
    };
    let failing = |commits, reads| Failing {
        reg: fx.reg.clone(),
        why: StoreError::Unavailable,
        commits,
        reads: Cell::new(reads),
    };
    // the second order is refused and writes no row, so its commit is one too
    let commits = (0..orders.len()).map(|good| failing(Some(good), None));
    let reads = (0..5).map(|good| failing(None, Some(good)));
    for mut store in commits.chain(reads) {
        // no answers at all: nobody hears "granted" for something that is not stored
        assert_eq!(
            apply_batch(&mut store, &entry, by, &orders),
            Err(StoreError::Unavailable)
        );
    }
}

/// Every server finds the same list, so every server refuses the same order. Were it a failure of
/// the store, all of them would try the whole entry again without an end.
#[test]
fn an_order_that_the_store_cannot_take_stops_nobody_else() {
    let mut fx = Fixture::personal();
    let orders = three(&mut fx);
    let entry = entry(&fx, 10);
    let (whether, yes) = anybody();
    let by = By::Asked {
        whether: &whether,
        yes: &yes,
    };
    let refused = |word| Answer::Stopped(Stopped::Contradiction(Invariant::new(word).into()));
    for (why, word) in [
        (StoreError::NotNext, "entry_not_next"),
        (StoreError::NotItsSpace, "space_of_another_account"),
        (StoreError::NotItsShare, "share_of_another_account"),
        (
            StoreError::TooLarge("the devices of a member"),
            "change_too_large",
        ),
    ] {
        let mut store = Failing {
            reg: fx.reg.clone(),
            why,
            commits: Some(1),
            reads: Cell::new(None),
        };
        let answers = apply_batch(&mut store, &entry, by, &orders).expect("the disk is whole");
        assert_eq!(answers.len(), orders.len());
        assert!(is_granted(&answers[0].answer));
        assert_eq!(answers[2].answer, refused(word));
        // nobody hears of a change that is not there
        assert!(answers[2].events.is_empty() && answers[2].effects.is_empty());
    }

    // the same for a list that is too long to read
    let mut store = Failing {
        reg: fx.reg.clone(),
        why: StoreError::TooLarge("the devices of a member"),
        commits: None,
        reads: Cell::new(Some(0)),
    };
    let answers = apply_batch(&mut store, &entry, by, &orders).expect("the disk is whole");
    assert_eq!(answers[0].answer, refused("change_too_large"));
    assert!(is_granted(&answers[2].answer));
}
