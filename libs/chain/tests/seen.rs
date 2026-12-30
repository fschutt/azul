//! A head that a device has seen, held against the entries that come later.

mod common;

use azlin_chain::{SeenHead, StampedBeforeHead, LEADER_CHANGE};
use azlin_regbase::{Place, Written};

use common::*;

const LAST_NIGHT: u64 = 100_000;

/// The head of last night: the list ends with entry `n`, after the restore `restores`.
fn last_night(n: u64, restores: u64) -> SeenHead {
    SeenHead {
        place: Place {
            seq: seq(n),
            hash: hash_of_fill(9),
            restores: epoch(restores),
        },
        signed: at(LAST_NIGHT),
    }
}

/// The laptop is taken out with entry 41, and the head of last night ends at entry 40.
#[test]
fn an_entry_that_a_head_does_not_cover_is_not_older_than_the_head() {
    let head = last_night(40, 0);
    let says = |stamp| head.check(seq(41), epoch(0), at(stamp));
    let a_month_ago = 5_000;
    assert_eq!(
        says(a_month_ago),
        Err(StampedBeforeHead {
            stamp: at(a_month_ago),
            head: at(LAST_NIGHT),
        })
    );
    assert_eq!(says(LAST_NIGHT + 1), Ok(()));
    // The clock of a new leader is a little behind.
    let a_minute = LEADER_CHANGE.as_secs();
    assert_eq!(says(LAST_NIGHT - a_minute), Ok(()));
    assert!(says(LAST_NIGHT - a_minute - 1).is_err());
    // Entries that the head covers are older than it.
    assert_eq!(head.check(seq(40), epoch(0), at(a_month_ago)), Ok(()));
}

/// The servers go back to a copy that ends at entry 30. The entry that comes next has a number that was used before.
#[test]
fn after_a_restore_a_small_number_can_be_a_new_entry() {
    let head = last_night(40, 0);
    assert!(head.check(seq(31), epoch(1), at(5_000)).is_err());
    assert_eq!(head.check(seq(31), epoch(1), at(LAST_NIGHT + 60)), Ok(()));
    assert_eq!(head.check(seq(30), epoch(0), at(5_000)), Ok(()));
    // A head from after the restore covers what the copy has.
    let after = last_night(30, 1);
    assert_eq!(after.check(seq(30), epoch(0), at(5_000)), Ok(()));
    assert!(after.check(seq(31), epoch(1), at(5_000)).is_err());
}

#[test]
fn a_device_keeps_the_head_that_goes_further() {
    let known = last_night(40, 0);
    let signed = |head: SeenHead, secs| SeenHead {
        signed: at(secs),
        ..head
    };
    assert_eq!(SeenHead::newer(None, known), known);
    let later = signed(known, LAST_NIGHT + 60);
    assert_eq!(SeenHead::newer(Some(known), later), later);
    assert_eq!(SeenHead::newer(Some(later), known), later);
    // A server that knows less has signed a head a moment ago.
    let shorter = signed(last_night(39, 0), LAST_NIGHT + 60);
    assert_eq!(SeenHead::newer(Some(known), shorter), known);
    let longer = signed(last_night(41, 0), LAST_NIGHT - 1);
    assert_eq!(SeenHead::newer(Some(known), longer), longer);
    let restored = signed(last_night(30, 1), LAST_NIGHT + 60);
    assert_eq!(SeenHead::newer(Some(known), restored), restored);
}

#[test]
fn what_was_seen_is_read_back_from_the_disk() {
    let head = last_night(40, 2);
    assert_eq!(SeenHead::from_value(&head.to_value()), Ok(head));
}
