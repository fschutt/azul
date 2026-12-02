//! The most pins the map keeps: the oldest go first.

use super::*;

fn pins(n: usize) -> Vec<(f64, f64)> {
    (0..n).map(|i| (i as f64 / 100.0, 0.0)).collect()
}

#[test]
fn a_list_within_the_cap_is_kept_whole() {
    let mut list = pins(MAX_PINS);
    assert_eq!(cap_pins(&mut list), 0);
    assert_eq!(list.len(), MAX_PINS);
    let mut none = Vec::new();
    assert_eq!(cap_pins(&mut none), 0);
}

#[test]
fn the_oldest_pins_go_when_there_are_more_than_the_cap() {
    let mut list = pins(MAX_PINS + 3);
    assert_eq!(cap_pins(&mut list), 3);
    assert_eq!(list.len(), MAX_PINS);
    // the first three (the oldest) are gone; the newest is still last
    assert_eq!(list.first(), Some(&(0.03, 0.0)));
    assert_eq!(list.last(), Some(&((MAX_PINS + 2) as f64 / 100.0, 0.0)));
}

#[test]
fn a_file_of_a_million_pins_is_cut_to_the_cap_at_once() {
    let mut list = pins(1_000_000);
    assert_eq!(cap_pins(&mut list), 1_000_000 - MAX_PINS);
    assert_eq!(list.len(), MAX_PINS);
}
