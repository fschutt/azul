//! When a missed limit of time says nothing about the storage.

use super::*;

#[test]
fn the_load_is_high_above_twice_the_cores() {
    let load = |text| Load::read(text, 4);
    let high = |text| load(text).map(|load| load.is_high());
    assert_eq!(high("8.01 3.10 2.00 9/812 4711\n"), Some(true));
    assert_eq!(high("8.00 9.10 9.00 9/812 4711\n"), Some(false));
    assert_eq!(load(""), None);
    assert_eq!(load("much 1 2"), None);
}
