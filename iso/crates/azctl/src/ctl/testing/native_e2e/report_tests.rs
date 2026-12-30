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

#[test]
fn the_middle_and_the_slowest_read_are_said_for_each_kind() {
    let mut times = Times::default();
    for ms in [30, 10, 5_600] {
        times.add(
            Up::AllButOne,
            ReadKind::First,
            true,
            Duration::from_millis(ms),
        );
    }
    assert_eq!(times.to_string(), "first read, one away 30/5600 ms (3)");
    times.add(Up::All, ReadKind::Later, true, Duration::from_millis(17));
    assert_eq!(
        times.to_string(),
        "all servers 17/17 ms (1); first read, one away 30/5600 ms (3)"
    );
}
