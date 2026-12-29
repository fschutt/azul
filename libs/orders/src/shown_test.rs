use super::*;

/// The answer of a server that somebody else took over is cut in the app again.
#[test]
fn words_of_others_are_short() {
    let long = serde_json::to_string(&"\u{e4}".repeat(300)).unwrap();
    let read = serde_json::from_str::<Shown>(&long).unwrap();
    assert_eq!(read.as_str(), "\u{e4}".repeat(254));
    // the app compares what it read with what it was shown before
    assert_eq!(Shown::from(String::from(read.clone())), read);
}

#[test]
fn what_nobody_sees_is_a_space() {
    assert_eq!(Shown::from("two\nlines\u{1b}[2J").as_str(), "two lines [2J");
    let letters = [
        '\t', '\r', '\u{85}', '\u{ad}', '\u{61c}', '\u{200b}', '\u{200d}', '\u{200e}', '\u{2028}', '\u{2029}', '\u{202e}', '\u{2066}', '\u{feff}', '\u{e0041}',
    ];
    for letter in letters {
        let json = serde_json::to_string(&format!("SAFE{letter}TO ERASE")).unwrap();
        assert_eq!(serde_json::from_str::<Shown>(&json).unwrap().as_str(), "SAFE TO ERASE", "{letter:?}");
    }
    let good = "Daten \u{e4}\u{f6}\u{fc} \u{65e5}\u{672c}\u{8a9e} \u{1f4be} $(b)";
    assert_eq!(Shown::from(good).as_str(), good);
}

#[test]
fn each_range_begins_before_it_ends() {
    assert!(NOTHING_TO_SEE.iter().all(|(first, last)| first <= last));
}
