use super::*;

fn refused(app: Stands, text: &str) -> Refused {
    Refused { status: 503, text: text.to_string(), retry_after: Some(5), again: true, app }
}

#[test]
fn a_refusal_says_how_the_app_stood_and_a_word_that_is_not_known_is_never_a_good_one() {
    for stands in Stands::ALL {
        assert_eq!(refusal_of(&format!("refused 503 5 1 {}\nthe words", stands.word())), Some(refused(stands, "the words")));
    }
    for old in ["refused 503 5 1\nthe words", "refused 503 5 1 sleeping\nthe words"] {
        assert_eq!(refusal_of(old), Some(refused(Stands::NotKnown, "the words")), "{old}");
    }
    assert_eq!(refusal_of("go"), None);
}

#[test]
fn an_app_that_starts_somewhere_is_not_covered_by_a_server_that_has_none() {
    let starts = || refused(Stands::Starting, "the app is starting");
    for other in [Stands::Stopped, Stands::Failed, Stands::NotKnown] {
        assert_eq!(starts().or(refused(other, "not here")), starts(), "{other:?}");
        assert_eq!(refused(other, "not here").or(starts()), starts(), "{other:?}");
    }
    assert_eq!(starts().or(refused(Stands::Started, "busy")), refused(Stands::Started, "busy"), "it runs by now");
}
