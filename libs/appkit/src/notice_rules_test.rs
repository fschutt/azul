//! How long a notice stands.

use super::*;

#[test]
fn a_short_notice_stands_the_least_time_and_a_long_one_longer_up_to_the_most() {
    assert_eq!(show_ms("Saved"), MIN_SHOW_MS, "a word is read at once, the least time stands");
    assert_eq!(show_ms(&"x".repeat(50)), 6_000, "three seconds and sixty ms for each of fifty characters");
    assert_eq!(show_ms(&"x".repeat(100)), 9_000);
    assert_eq!(show_ms(&"x".repeat(5_000)), MAX_SHOW_MS, "a very long text does not stand for ever");
}

#[test]
fn the_length_counts_characters_not_bytes() {
    let umlauts = "ä".repeat(50);
    assert_eq!(show_ms(&umlauts), show_ms(&"a".repeat(50)));
}

#[test]
fn an_empty_notice_is_nothing() {
    let mut watch = Watch::default();
    assert_eq!(watch.look("", 0), Verdict::Nothing);
    assert_eq!(watch.look("", 1_000_000), Verdict::Nothing);
}

#[test]
fn a_notice_stands_until_its_time_is_up_and_then_it_is_cleared() {
    let mut watch = Watch::default();
    let text = "Saved on this device.";
    let time = show_ms(text);
    assert_eq!(watch.look(text, 10_000), Verdict::Keep, "first seen: the clock starts");
    assert_eq!(watch.look(text, 10_000 + time - 1), Verdict::Keep, "a moment before its time");
    assert_eq!(watch.look(text, 10_000 + time), Verdict::Clear, "its time is up");
}

#[test]
fn a_new_text_starts_the_clock_again() {
    let mut watch = Watch::default();
    assert_eq!(watch.look("First", 0), Verdict::Keep);
    assert_eq!(watch.look("First", 4_000), Verdict::Keep);
    assert_eq!(watch.look("Second", 4_500), Verdict::Keep, "the notice was replaced: its clock starts at 4500");
    assert_eq!(watch.look("Second", 4_500 + MIN_SHOW_MS - 1), Verdict::Keep);
    assert_eq!(watch.look("Second", 4_500 + MIN_SHOW_MS), Verdict::Clear);
}

#[test]
fn the_same_words_said_again_after_a_clear_stand_for_the_whole_time_again() {
    let mut watch = Watch::default();
    assert_eq!(watch.look("Saved", 0), Verdict::Keep);
    assert_eq!(watch.look("Saved", MIN_SHOW_MS), Verdict::Clear);
    // the owner emptied the text; a notice of the same words comes later
    assert_eq!(watch.look("", MIN_SHOW_MS + 100), Verdict::Nothing);
    assert_eq!(watch.look("Saved", 60_000), Verdict::Keep);
    assert_eq!(watch.look("Saved", 60_000 + MIN_SHOW_MS - 1), Verdict::Keep);
}

#[test]
fn a_clock_that_runs_backwards_does_not_clear_a_notice() {
    let mut watch = Watch::default();
    assert_eq!(watch.look("Saved", 50_000), Verdict::Keep);
    assert_eq!(watch.look("Saved", 1_000), Verdict::Keep, "the subtraction saturates, no panic");
}
