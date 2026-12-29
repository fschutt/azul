use azlin_orders::testing::HOSTILE;

use super::*;

#[test]
fn an_id_is_a_plain_word() {
    let id = |text: &str| Id::try_from(text.to_string());
    assert_eq!(id("aB3-_.").unwrap().as_str(), "aB3-_.");
    assert!(id(&"a".repeat(128)).is_ok());
    for bad in HOSTILE.iter().copied().filter(|bad| *bad != "-rf").chain(["a/b", "a b", "\u{e4}", &"a".repeat(129)]) {
        assert_eq!(id(bad), Err(NoId), "{bad:?}");
    }
    let way = r#"{"app-password":{"mailbox":"a","id":"1"}}"#;
    assert_eq!(serde_json::from_str::<Way>(way).unwrap(), Way::AppPassword { mailbox: id("a").unwrap(), id: id("1").unwrap() });
    for bad in [way.replace("\"1\"", "\"1/2\""), way.replace("\"id\"", "\"at\""), way.replace("app-password", "password")] {
        assert!(serde_json::from_str::<Way>(&bad).is_err(), "{bad}");
    }
}

/// The answer of a server that somebody else took over is cut in the app again.
#[test]
fn words_of_others_are_short_and_have_no_control_characters() {
    assert_eq!(Shown::from("two\nlines\u{1b}[2J").as_str(), "two lines [2J");
    let long = serde_json::to_string(&"\u{e4}".repeat(300)).unwrap();
    assert_eq!(serde_json::from_str::<Shown>(&long).unwrap().as_str(), "\u{e4}".repeat(254));
}
