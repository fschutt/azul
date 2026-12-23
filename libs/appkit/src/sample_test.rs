use super::*;

static GERMAN: &[(&str, &str)] = &[("Milk", "Milch"), ("Eggs", "Eier")];

#[test]
fn a_sample_is_said_in_german_and_a_text_without_a_pair_stays() {
    for language in ["de", "de-DE", "de-AT"] {
        assert_eq!(content(language, "Milk", GERMAN), "Milch", "{language}");
        assert_eq!(content(language, "Azul", GERMAN), "Azul", "{language}");
    }
    for language in ["", "en", "en-US", "fr", "den"] {
        assert_eq!(content(language, "Milk", GERMAN), "Milk", "{language}");
    }
    let mut text = String::from("Eggs");
    say("en", &mut text, GERMAN);
    assert_eq!(text, "Eggs");
    say("de", &mut text, GERMAN);
    assert_eq!(text, "Eier");
}
