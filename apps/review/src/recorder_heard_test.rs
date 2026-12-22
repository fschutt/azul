//! The words of a dictation as lines of a recording's transcript.

use super::*;
use crate::dictation::HeardWord;

fn word(text: &str, start_ms: u32, end_ms: u32) -> HeardWord {
    HeardWord { text: text.to_string(), start_ms, end_ms, probability: 0.9, biased: false }
}

fn said(started_unix_ms: u64, words: Vec<HeardWord>) -> Said {
    Said { text: " this loop ".to_string(), started_unix_ms, words }
}

#[test]
fn a_word_stands_at_the_moment_it_was_said() {
    // the recording is 10 s old, the call began 4 s ago
    let line = line_of(&said(96_000, vec![word("this", 500, 800), word("loop", 900, 1_400)]), "en-US", "native", Some(7), 10_000_000, 100_000).expect("a line");
    assert_eq!((line.t0_us, line.t1_us), (6_500_000, 7_400_000));
    assert_eq!(line.words.iter().map(|w| (w.w.as_str(), w.t0_us, w.t1_us)).collect::<Vec<_>>(), vec![("this", 6_500_000, 6_800_000), ("loop", 6_900_000, 7_400_000)]);
    assert_eq!((line.text.as_str(), line.lang.as_str(), line.conv), ("this loop", "en-US", Some(7)));
    assert!(line.problems().is_empty(), "{:?}", line.problems());
}

#[test]
fn words_with_no_times_or_wrong_ones_still_make_a_sound_line() {
    let without = line_of(&said(98_000, Vec::new()), "", "native", None, 10_000_000, 100_000).expect("a line");
    assert_eq!((without.t0_us, without.t1_us), (8_000_000, 10_000_000), "from the call to now");
    let mut odd = word("odd", 900, 100);
    odd.probability = f32::NAN;
    // before the recording began, backwards, and after now
    let line = line_of(&said(1_000, vec![word("a", 5, 9), odd, word("late", u32::MAX, u32::MAX)]), "de-DE", "native", None, 2_000_000, 100_000).expect("a line");
    assert!(line.problems().is_empty(), "{:?}", line.problems());
    assert_eq!(line.t0_us, 0);
    assert!(line.t1_us <= 2_000_000);
    assert_eq!(line_of(&Said::plain("  "), "", "", None, 5, 5), None);
    assert!(line_of(&Said::plain("x"), "", "", None, 5, 5).is_some_and(|l| l.problems().is_empty()));
}
