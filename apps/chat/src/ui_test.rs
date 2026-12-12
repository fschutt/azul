use super::*;

#[test]
fn a_record_is_never_written_with_the_time_of_the_one_before() {
    assert_eq!(next_stamp(100, 0), 100, "the clock when it moved on");
    assert_eq!(next_stamp(100, 100), 101, "a second record in the same tick of the clock is a tick later");
    assert_eq!(next_stamp(100, 250), 251, "a clock that went back (or a fixed one) does not date a record before the last");
    assert_eq!(next_stamp(7, u64::MAX), u64::MAX, "the end of the range does not wrap");
}

#[test]
fn a_window_that_starts_without_a_key_is_locked_and_the_keyring_is_not_asked() {
    let app = ChatApp::new(RefAny::new(()), &AppArgs::default());
    assert!(app.locked(), "the start shows the Unlock view: the device's key is not read");
    assert!(!app.gate.is_open(), "nothing opened the gate in front of the keyring");
    assert!(app.gate.admit("get").is_err(), "a read of the keyring would be refused");
    assert_eq!((app.gate.admitted(), app.gate.refused()), (0, 1));
    let sample = ChatApp::new(RefAny::new(()), &AppArgs { sample: true, ..AppArgs::default() });
    assert!(!sample.locked(), "a sample run has no key to wait for");
}
