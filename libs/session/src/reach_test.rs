use azlin_regbase::Place;
use azlin_seams::RestoreEpoch;

use super::*;
use crate::testkit_test::place;

fn after_a_restore(seq: u64) -> Place {
    Place {
        restores: RestoreEpoch::new(1),
        ..place(seq)
    }
}

/// Bob was taken out with entry 57, and Anna's laptop has read it. A server without a connection to the
/// others ends at 55. It would still let Bob in, and the laptop does not ask it.
#[test]
fn a_server_that_was_cut_off_is_not_asked() {
    assert_eq!(reach(&Said::This(place(55)), &place(57)), Reach::Behind);
    assert_eq!(reach(&Said::This(place(57)), &place(57)), Reach::FarEnough);
    assert_eq!(reach(&Said::This(place(58)), &place(57)), Reach::FarEnough);
}

/// A server that does not say how far it has read does not get around the question.
#[test]
fn a_server_that_says_nothing_about_it_is_taken_for_one_that_is_behind() {
    assert_eq!(reach(&Said::Nothing, &place(0)), Reach::Behind);
}

#[test]
fn another_entry_under_the_same_number_is_an_alarm() {
    let other = Place {
        hash: place(58).hash,
        ..place(57)
    };
    assert_eq!(reach(&Said::This(other), &place(57)), Reach::OtherHistory);
}

/// The log was set back to entry 40 and goes on from there. The laptop knows entry 57 of before.
#[test]
fn after_a_restore_the_number_of_the_restore_counts_and_not_the_one_of_the_entry() {
    let server = Said::This(after_a_restore(41));
    assert_eq!(reach(&server, &place(57)), Reach::FarEnough);
    assert_eq!(
        reach(&Said::This(place(57)), &after_a_restore(41)),
        Reach::Behind
    );
}

#[test]
fn of_two_places_the_later_one_counts() {
    assert_eq!(further(place(3), place(9)), place(9));
    assert_eq!(further(place(9), place(3)), place(9));
    assert_eq!(further(place(9), after_a_restore(1)), after_a_restore(1));
    assert_eq!(further(after_a_restore(1), place(9)), after_a_restore(1));
}
