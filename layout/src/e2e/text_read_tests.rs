//! A text target reads a no-break space as a space: a large ribbon label keeps the words of each of its two lines together with
//! no-break spaces ("Storage\u{a0}and backup"), and a scene clicks it by the words a person reads ("Storage and backup").

#[test]
fn a_no_break_space_reads_as_a_space() {
    assert_eq!(super::full::as_read("Storage\u{a0}and backup"), "Storage and backup");
    assert_eq!(super::full::as_read("12\u{202f}kg"), "12 kg");
    assert_eq!(super::full::as_read("plain words"), "plain words");
}
