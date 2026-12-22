use super::*;

const ALL: [&str; 3] = ["de_DE", "en_US", "en_GB"];

#[test]
fn the_language_of_the_window_is_asked_first() {
    assert_eq!(order(&ALL, None, "de-DE"), ["de_DE", "en_US"]);
    assert_eq!(order(&ALL, None, "de"), ["de_DE", "en_US"]);
    assert_eq!(order(&ALL, None, "en-US"), ["en_US", "de_DE"]);
    assert_eq!(order(&ALL, None, "en-GB"), ["en_GB", "de_DE"]);
    assert_eq!(order(&ALL, None, "en-AU"), ["en_US", "de_DE"], "one English, the first");
    assert_eq!(order(&ALL, None, "fr"), ["de_DE", "en_US"]);
    assert!(order(&[], None, "de").is_empty());
}

#[test]
fn a_chosen_language_is_the_only_one() {
    assert_eq!(order(&ALL, Some("en_GB"), "de"), ["en_GB"]);
    // removed since it was chosen, or a text nobody knows
    assert_eq!(order(&["de_DE"], Some("en_GB"), "de"), ["de_DE"]);
    assert_eq!(order(&ALL, Some(""), "de"), ["de_DE", "en_US"]);
}

#[test]
fn the_word_at_the_caret_waits_for_a_pause() {
    let short = Duration::from_millis(100);
    assert_eq!(due(true, true, false, short), Due::Typing);
    assert_eq!(due(false, true, false, short), Due::Wait);
    assert_eq!(due(false, true, false, PAUSE), Due::All);
    assert_eq!(due(false, false, false, PAUSE), Due::End);
    // a long text goes on
    assert_eq!(due(false, true, true, short), Due::Typing);
    assert_eq!(due(false, false, true, short), Due::All);
}

#[test]
fn a_size_is_short() {
    for (bytes, said) in [(187_271, "188 ai-unit-kb"), (4_429_861, "4.4 ai-unit-mb"), (12_600_000, "13 ai-unit-mb"), (999, "1 ai-unit-kb"), (0, "0 ai-unit-kb")] {
        let (number, unit) = size(bytes);
        assert_eq!(format!("{number} {unit}"), said);
    }
}
