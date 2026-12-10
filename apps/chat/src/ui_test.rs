use super::*;

#[test]
fn a_record_is_never_written_with_the_time_of_the_one_before() {
    assert_eq!(next_stamp(100, 0), 100, "the clock when it moved on");
    assert_eq!(next_stamp(100, 100), 101, "a second record in the same tick of the clock is a tick later");
    assert_eq!(next_stamp(100, 250), 251, "a clock that went back (or a fixed one) does not date a record before the last");
    assert_eq!(next_stamp(7, u64::MAX), u64::MAX, "the end of the range does not wrap");
}
