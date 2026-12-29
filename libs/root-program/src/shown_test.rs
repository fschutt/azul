use super::*;

/// The answer of a server that somebody else took over is cut in the app again.
#[test]
fn words_of_others_are_short_and_have_no_control_characters() {
    assert_eq!(Shown::from("two\nlines\u{1b}[2J").as_str(), "two lines [2J");
    let long = serde_json::to_string(&"\u{e4}".repeat(300)).unwrap();
    assert_eq!(serde_json::from_str::<Shown>(&long).unwrap().as_str(), "\u{e4}".repeat(254));
}
