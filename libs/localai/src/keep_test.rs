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

#[test]
fn the_look_at_the_clock_after_a_panic_does_not_wait_for_itself() {
    let place = Kept::default();
    let broken = place.clone();
    std::thread::spawn(move || broken.with(&|| 2, |_| true, || Some(5), |_| panic!("the runtime stopped"), |_| true)).join().unwrap_err();
    let (told, tell) = std::sync::mpsc::channel();
    let looks = place.clone();
    std::thread::spawn(move || told.send(looks.let_go_if_idle(3, 1)));
    assert_eq!(tell.recv_timeout(std::time::Duration::from_secs(10)), Ok(true));
    assert!(!place.is_busy());
    assert_eq!(run(&place, 4, &Cell::new(40), true), Some(41), "the model of the panic is not used again");
}

#[test]
fn nothing_is_kept_while_the_app_is_not_on_the_screen() {
    let (place, made) = (Kept::default(), Cell::new(0));
    run(&place, 1, &made, true);
    place.away(true);
    assert_eq!(run(&place, 2, &made, true), Some(2), "it went with the screen");
    assert_eq!(run(&place, 3, &made, true), Some(3), "a pass in the background keeps none either");
    place.away(false);
    assert_eq!(run(&place, 4, &made, true), Some(4));
    assert_eq!(run(&place, 5, &made, true), Some(4), "on the screen it stays again");
}

#[test]
fn a_wish_that_comes_while_the_model_is_put_back_counts() {
    let (place, made) = (Kept::default(), Cell::new(0));
    // `now` is asked after the question whether the model stays, and before the end of the lock
    let late = || {
        place.let_go();
        1
    };
    place.with(&late, |_| true, || Some(7), |_| (), |_| true);
    assert_eq!(run(&place, 2, &made, true), Some(1), "made anew");
}
