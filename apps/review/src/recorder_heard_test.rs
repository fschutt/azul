//! The words of a dictation as lines of a recording's transcript.

use super::*;
use crate::dictation::HeardWord;

fn word(text: &str, start_ms: u32, end_ms: u32) -> HeardWord {
    HeardWord { text: text.to_string(), start_ms, end_ms, probability: 0.9, biased: false }
}

/// The recording is `us` old when the wall clock shows 100 s.
fn now(us: u64) -> Now {
    Now { us, unix_ms: 100_000 }
}

fn said(started_unix_ms: u64, words: Vec<HeardWord>) -> Said {
    Said { text: " this loop ".to_string(), started_unix_ms, words }
}

#[test]
fn a_word_stands_at_the_moment_it_was_said() {
    // the recording is 10 s old, the call began 4 s ago
    let line = line_of(&said(96_000, vec![word("this", 500, 800), word("loop", 900, 1_400)]), "en-US", "native", Some(7), &[(0, 10_000_000)], now(10_000_000)).expect("a line");
    assert_eq!((line.t0_us, line.t1_us), (6_500_000, 7_400_000));
    assert_eq!(line.words.iter().map(|w| (w.w.as_str(), w.t0_us, w.t1_us)).collect::<Vec<_>>(), vec![("this", 6_500_000, 6_800_000), ("loop", 6_900_000, 7_400_000)]);
    assert_eq!((line.text.as_str(), line.lang.as_str(), line.conv), ("this loop", "en-US", Some(7)));
    assert!(line.problems().is_empty(), "{:?}", line.problems());
}

#[test]
fn words_with_no_times_or_wrong_ones_still_make_a_sound_line() {
    let without = line_of(&said(98_000, Vec::new()), "", "native", None, &[(0, 10_000_000)], now(10_000_000)).expect("a line");
    assert_eq!((without.t0_us, without.t1_us), (8_000_000, 10_000_000), "from the call to now");
    let mut odd = word("odd", 900, 100);
    odd.probability = f32::NAN;
    // backwards, and after now
    let line = line_of(&said(99_000, vec![word("a", 5, 9), odd, word("late", u32::MAX, u32::MAX)]), "de-DE", "native", None, &[(0, 2_000_000)], now(2_000_000)).expect("a line");
    assert!(line.problems().is_empty(), "{:?}", line.problems());
    assert_eq!((line.t0_us, line.t1_us, line.words.len()), (1_005_000, 2_000_000, 3));
    assert_eq!(line_of(&Said { text: "  ".to_string(), ..said(99_000, Vec::new()) }, "", "", None, &[(0, 2_000_000)], now(2_000_000)), None);
    assert_eq!(line_of(&Said::plain("x"), "", "", None, &[(0, 2_000_000)], now(2_000_000)), None, "nobody says when it was said");
}

/// The text comes after the words: it is the moment of a word that counts, not the moment of its text.
#[test]
fn what_was_said_in_a_pause_or_before_the_recording_is_not_in_it() {
    // recorded from 0 to 4 s and from 8 s on; now is 10 s, which the wall calls 100 s: the pause was from 94 s to 98 s
    let runs = [(0, 4_000_000), (8_000_000, 10_000_000)];
    let line = |said: &Said| line_of(said, "en-US", "native", None, &runs, now(10_000_000));
    assert_eq!(line(&said(95_000, vec![word("private", 100, 900), word("too", 1_000, 1_400)])), None, "the text comes after the pause");
    assert_eq!(line(&said(95_000, Vec::new())), None, "with no times: it began in the pause");
    assert_eq!(line(&said(93_000, Vec::new())), None, "with no times: a part of it may be from the pause");
    assert_eq!(line(&said(85_000, vec![word("before", 0, 500)])), None, "said before the recording began");
    assert!(line(&said(98_500, Vec::new())).is_some());
    // said before the pause, across its beginning, in it, and after it
    let across = line(&said(93_000, vec![word("kept", 0, 400), word("cut", 800, 1_200), word("private", 2_000, 2_400), word("again", 5_500, 5_900)])).expect("a line");
    assert_eq!(across.text, "kept again");
    assert_eq!(across.words.iter().map(|w| (w.t0_us, w.t1_us)).collect::<Vec<_>>(), vec![(3_000_000, 3_400_000), (8_500_000, 8_900_000)]);
    assert!(across.problems().is_empty(), "{:?}", across.problems());
    assert_eq!(line_of(&said(98_500, vec![word("x", 0, 5)]), "", "", None, &[], now(10_000_000)), None, "nothing was recorded");
}
