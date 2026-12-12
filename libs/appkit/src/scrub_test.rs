//! The strip's geometry: which slot a point is over, which stop a slot leads to, where the bubble stands, which letters are written.

use super::*;

const ALL: [bool; 6] = [true, true, true, true, true, true];

#[test]
fn a_point_is_over_the_slot_it_lies_in_and_the_ends_are_clamped() {
    // 4 slots of 100 dp
    assert_eq!(slot_at(0.0, 400.0, 4), Some(0));
    assert_eq!(slot_at(99.9, 400.0, 4), Some(0));
    assert_eq!(slot_at(100.0, 400.0, 4), Some(1));
    assert_eq!(slot_at(399.0, 400.0, 4), Some(3));
    assert_eq!(slot_at(400.0, 400.0, 4), Some(3), "the bottom edge is the last slot, not one past it");
    assert_eq!(slot_at(-30.0, 400.0, 4), Some(0), "above the strip: the first");
    assert_eq!(slot_at(900.0, 400.0, 4), Some(3), "below it: the last");
}

#[test]
fn no_slots_no_height_or_a_point_that_is_no_number_is_over_nothing() {
    assert_eq!(slot_at(10.0, 400.0, 0), None);
    assert_eq!(slot_at(10.0, 0.0, 4), None);
    assert_eq!(slot_at(10.0, -5.0, 4), None);
    assert_eq!(slot_at(10.0, f32::NAN, 4), None);
    assert_eq!(slot_at(f32::NAN, 400.0, 4), None);
}

#[test]
fn a_slot_that_leads_nowhere_goes_to_the_next_stop_that_does_then_to_the_nearest_before() {
    let enabled = [true, false, false, true, false, false];
    assert_eq!(nearest_enabled(&enabled, 0), Some(0), "a stop leads to itself");
    assert_eq!(nearest_enabled(&enabled, 1), Some(3), "forward, as a jump to a letter with no contact goes to the next letter");
    assert_eq!(nearest_enabled(&enabled, 2), Some(3));
    assert_eq!(nearest_enabled(&enabled, 3), Some(3));
    assert_eq!(nearest_enabled(&enabled, 4), Some(3), "past the last stop that leads anywhere: back to it");
    assert_eq!(nearest_enabled(&enabled, 5), Some(3));
    assert_eq!(nearest_enabled(&enabled, 99), Some(3), "a slot that is not there is the last");
}

#[test]
fn a_strip_whose_stops_lead_nowhere_is_a_strip_nobody_jumps_by() {
    assert_eq!(nearest_enabled(&[false, false, false], 1), None);
    assert_eq!(nearest_enabled(&[], 0), None);
}

#[test]
fn a_key_steps_to_the_next_stop_that_leads_somewhere_and_stops_at_the_ends() {
    let enabled = [false, true, false, true, true, false];
    assert_eq!(step(&enabled, None, 1), Some(1), "from nowhere down: the first");
    assert_eq!(step(&enabled, None, -1), Some(4), "from nowhere up: the last");
    assert_eq!(step(&enabled, Some(1), 1), Some(3));
    assert_eq!(step(&enabled, Some(3), 1), Some(4));
    assert_eq!(step(&enabled, Some(4), 1), None, "past the last: nowhere");
    assert_eq!(step(&enabled, Some(4), -1), Some(3));
    assert_eq!(step(&enabled, Some(3), -1), Some(1));
    assert_eq!(step(&enabled, Some(1), -1), None, "above the first: nowhere");
    assert_eq!(step(&enabled, Some(3), 0), Some(3), "no step: where it is");
    assert_eq!(step(&enabled, Some(2), 0), None, "...unless that leads nowhere");
    assert_eq!(step(&[], None, 1), None);
    assert_eq!(step(&ALL, Some(99), -1), Some(5), "a stop that is not there steps from the end");
}

#[test]
fn the_bubble_stands_at_its_slot_and_stays_inside_the_strip() {
    // 10 slots of 40 dp in a 400 dp strip, a bubble of 56
    assert_eq!(bubble_top(5, 10, 400.0, 56.0), 5.0 * 40.0 + 20.0 - 28.0, "centred on the slot");
    assert_eq!(bubble_top(0, 10, 400.0, 56.0), 0.0, "the first slot's would be above the strip");
    assert_eq!(bubble_top(9, 10, 400.0, 56.0), 400.0 - 56.0, "the last slot's would be below it");
    assert_eq!(bubble_top(3, 10, 40.0, 56.0), 0.0, "a strip not as tall as the bubble");
    assert_eq!(bubble_top(3, 0, 400.0, 56.0), 0.0);
    assert_eq!(bubble_top(77, 10, 400.0, 56.0), 400.0 - 56.0, "a slot that is not there is the last");
}

#[test]
fn every_letter_is_written_where_each_slot_has_room_and_fewer_where_not() {
    assert_eq!(written_every(26, 420.0, MIN_SLOT), 1, "420 dp give 26 letters 16 dp each");
    assert_eq!(written_every(26, 26.0 * MIN_SLOT, MIN_SLOT), 1, "exactly the room");
    assert_eq!(written_every(26, 200.0, MIN_SLOT), 2, "14 letters fit in 200 dp: every other");
    assert_eq!(written_every(26, 100.0, MIN_SLOT), 4, "7 fit: every fourth");
    assert_eq!(written_every(26, 5.0, MIN_SLOT), 26, "nothing fits: one letter");
    assert_eq!(written_every(0, 100.0, MIN_SLOT), 1);
    assert_eq!(written_every(26, 0.0, MIN_SLOT), 1);
    assert_eq!(written_every(26, 100.0, 0.0), 1);
}

#[test]
fn the_first_the_last_and_every_nth_letter_are_written() {
    let written: Vec<usize> = (0..26).filter(|&i| is_written(i, 26, 4)).collect();
    assert_eq!(written, vec![0, 4, 8, 12, 16, 20, 24, 25]);
    assert!((0..26).all(|i| is_written(i, 26, 1)), "every letter where there is room");
    assert!(is_written(7, 26, 0), "a step of 0 is every letter");
}

#[test]
fn a_strip_nobody_touched_has_nothing_down_and_assumes_a_height() {
    let scrub = Scrub::default();
    assert!(!scrub.down);
    assert_eq!(scrub.at, None);
    assert_eq!(scrub.height, 0.0);
}

#[test]
fn a_laid_out_height_is_kept_and_a_strip_with_no_room_is_not_a_height() {
    let mut scrub = Scrub::default();
    assert!(measured(&mut scrub, 250));
    assert_eq!(scrub.height, 250.0);
    assert!(!measured(&mut scrub, 250), "the same height is nothing new");
    assert!(!measured(&mut scrub, 0), "no room yet");
    assert_eq!(scrub.height, 250.0);
    assert!(measured(&mut scrub, 300));
    assert_eq!(scrub.height, 300.0);
}

// a touch target is 48 dp at the least, and a pointer needs less
const _: () = assert!(TOUCH_WIDTH >= 48.0);
const _: () = assert!(POINTER_WIDTH < TOUCH_WIDTH);
