//! A text target reads a no-break space as a space: a large ribbon label keeps the words of each of its two lines together with
//! no-break spaces ("Storage\u{a0}and backup"), and a scene clicks it by the words a person reads ("Storage and backup").

#[test]
fn a_no_break_space_reads_as_a_space() {
    assert_eq!(super::full::as_read("Storage\u{a0}and backup"), "Storage and backup");
    assert_eq!(super::full::as_read("12\u{202f}kg"), "12 kg");
    assert_eq!(super::full::as_read("plain words"), "plain words");
}

/// The click's place and the node it scrolls into view are found by one rule: an equal text first, then one that contains it, a
/// no-break space read as a space. The click's place used a raw `contains` of its own and missed "Storage\u{a0}and backup" (SHOTS11).
#[test]
fn a_text_target_is_an_equal_text_first_then_one_that_contains_it() {
    let shown = vec![
        None,
        Some("Storage and backup settings".to_string()),
        Some("Storage\u{a0}and backup".to_string()),
        Some("Copy".to_string()),
    ];
    assert_eq!(super::full::text_position(&shown, "Storage and backup", false), Some(2));
    assert_eq!(super::full::text_position(&shown, "backup set", false), Some(1));
    assert_eq!(super::full::text_position(&shown, "backup set", true), None);
    assert_eq!(super::full::text_position(&shown, " Copy ", true), Some(3));
    assert_eq!(super::full::text_position(&shown, "Paste", false), None);
}
