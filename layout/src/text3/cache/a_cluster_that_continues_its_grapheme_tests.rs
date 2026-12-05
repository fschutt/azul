//! A cluster that does not begin a grapheme is no caret stop: the cursor moves over a joined emoji, a flag
//! and a Hangul syllable as over one character. The text of the cluster alone cannot tell; the text before
//! it can.

use super::ClusterFlags;

/// Whether the character at byte `at` of `text`, as a cluster of its own, continues the grapheme before it.
fn continues(text: &str, at: usize) -> bool {
    let len = text[at..].chars().next().map_or(0, char::len_utf8);
    let piece = &text[at..at + len];
    ClusterFlags::classify(piece)
        .with_grapheme_context(text, at, piece)
        .has(ClusterFlags::GRAPHEME_CONTINUATION)
}

#[test]
fn the_emoji_after_a_joiner_continues_the_grapheme_and_the_one_before_it_does_not() {
    // "a", man, joiner, woman, joiner, girl, "b": the three emoji are one grapheme.
    let family = "a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}b";
    assert!(!continues(family, 1), "the first emoji begins the grapheme");
    assert!(continues(family, 5), "the joiner extends it");
    assert!(continues(family, 8), "the woman after the joiner continues it");
    assert!(continues(family, 15), "the girl after the second joiner continues it");
    assert!(!continues(family, 19), "the letter after it begins a grapheme");
}

#[test]
fn the_second_regional_indicator_of_a_flag_continues_it_and_the_third_begins_the_next() {
    let flags = "x\u{1F1E9}\u{1F1EA}\u{1F1EB}\u{1F1F7}";
    assert!(!continues(flags, 1));
    assert!(continues(flags, 5));
    assert!(!continues(flags, 9));
    assert!(continues(flags, 13));
}

#[test]
fn the_vowel_of_a_hangul_syllable_continues_it() {
    let syllable = "\u{1100}\u{1161}";
    assert!(continues(syllable, 3));
}

#[test]
fn plain_letters_and_a_text_start_continue_no_grapheme() {
    assert!(!continues("ab", 1));
    assert!(!continues("\u{00E9}\u{00E9}", 2));
    assert!(!continues("\u{1F469}", 0), "the first character of a text begins a grapheme");
}

#[test]
fn a_cluster_outside_the_text_is_no_continuation_and_the_check_does_not_panic() {
    let piece = "\u{1F469}";
    let flags = ClusterFlags::classify(piece);
    assert!(!flags.with_grapheme_context("ab", 9, piece).has(ClusterFlags::GRAPHEME_CONTINUATION));
    assert!(!flags.with_grapheme_context("ab", u32::MAX as usize, piece).has(ClusterFlags::GRAPHEME_CONTINUATION));
}
