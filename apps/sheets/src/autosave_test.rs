//! The clock of the writes nobody asked for.

use super::*;

/// The seconds at which a write was due while `change` says what the newest change is, second by second.
fn writes(clock: &mut Autosave, seconds: u32, change: impl Fn(u32) -> u64) -> Vec<u32> {
    (1..=seconds).filter(|second| clock.tick(change(*second))).collect()
}

#[test]
fn a_change_is_written_once_when_the_workbook_rests() {
    let mut clock = Autosave::default();
    assert!(writes(&mut clock, 60, |_| 0).is_empty(), "nothing was changed yet");
    assert_eq!(writes(&mut clock, 60, |_| 7), [4], "one change, one write, after three seconds of rest");
    assert!(writes(&mut clock, 600, |_| 7).is_empty(), "nothing changed since");
}

#[test]
fn a_person_who_goes_on_typing_is_written_too() {
    let mut clock = Autosave::default();
    let at = writes(&mut clock, 90, u64::from);
    assert_eq!(at, [31, 62], "every half minute at the latest");
}

#[test]
fn a_workbook_that_takes_long_to_write_is_written_less_often() {
    let mut clock = Autosave::default();
    clock.took(2_400.0);
    let at = writes(&mut clock, 39, |_| 1);
    assert!(at.is_empty(), "{at:?}");
    assert!(clock.tick(1));
    clock.took(-5.0);
    clock.took(f64::NAN);
}
