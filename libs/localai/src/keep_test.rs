use std::cell::Cell;

use super::*;

/// Runs a piece of work that ends at `at`; what the model was.
fn run(place: &Kept<u32>, at: u64, made: &Cell<u32>, keep: bool) -> Option<u32> {
    let make = || {
        made.set(made.get() + 1);
        Some(made.get())
    };
    place.with(&|| at, |_| true, make, |model| model.copied(), |_| keep)
}

#[test]
fn the_second_piece_of_work_finds_the_model_of_the_first() {
    let (place, made) = (Kept::default(), Cell::new(0));
    assert_eq!(run(&place, 1_000, &made, true), Some(1));
    assert_eq!(run(&place.clone(), 2_000, &made, true), Some(1), "a clone is the same place");
    assert_eq!(made.get(), 1);
}

#[test]
fn the_model_goes_after_the_idle_time_counted_from_the_end_of_the_work() {
    let (place, made) = (Kept::default(), Cell::new(0));
    run(&place, 60_000, &made, true);
    assert!(!place.let_go_if_idle(179_999, 2));
    assert!(place.let_go_if_idle(180_000, 2));
    assert!(!place.let_go_if_idle(u64::MAX, 2), "nothing left to let go");
    assert_eq!(run(&place, 200_000, &made, true), Some(2), "loaded again when it is needed");
    place.let_go();
    assert_eq!(run(&place, 200_001, &made, true), Some(3));
}

#[test]
fn a_model_that_failed_or_no_longer_fits_is_not_used_again_and_none_is_none() {
    let (place, made) = (Kept::default(), Cell::new(0));
    run(&place, 1, &made, false);
    assert_eq!(run(&place, 2, &made, true), Some(2));
    let other = place.with(&|| 3, |_| false, || Some(9), |model| model.copied(), |_| true);
    assert_eq!(other, Some(9), "the files changed");
    let none: Option<u32> = place.with(&|| 4, |_| false, || None, |model| model.copied(), |_| true);
    assert_eq!(none, None);
    assert!(!place.let_go_if_idle(u64::MAX, 1));
}

#[test]
fn a_model_that_works_is_not_idle_and_one_whose_work_panicked_is_gone() {
    let place = Kept::default();
    place.with(&|| 1, |_| true, || Some(1), |_| assert!(!place.let_go_if_idle(u64::MAX, 1)), |_| true);
    let broken = place.clone();
    std::thread::spawn(move || broken.with(&|| 2, |_| true, || Some(5), |_| panic!("the runtime stopped"), |_| true)).join().unwrap_err();
    let made = Cell::new(40);
    assert_eq!(run(&place, 3, &made, true), Some(41));
}

#[test]
fn a_model_that_is_let_go_while_it_works_is_not_kept_afterwards() {
    let (place, made) = (Kept::default(), Cell::new(0));
    assert!(!place.is_busy());
    place.with(&|| 1, |_| true, || Some(1), |_| (assert!(place.is_busy()), place.let_go()).1, |_| true);
    assert_eq!(run(&place, 2, &made, true), Some(1), "made anew");
    assert_eq!(run(&place, 3, &made, true), Some(1), "and kept: the wish was for the model of before");
}
