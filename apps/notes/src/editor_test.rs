use super::web_address;

#[test]
fn an_address_without_a_scheme_gets_the_one_it_means() {
    assert_eq!(web_address(" example.org "), "https://example.org");
    assert_eq!(web_address("example.org/a?b=1"), "https://example.org/a?b=1");
    assert_eq!(web_address("me@example.org"), "mailto:me@example.org");
}

#[test]
fn an_address_with_a_scheme_and_words_stay_as_typed() {
    for typed in ["http://example.org", "mailto:me@example.org", "tel:+49.30.1", "", "notes", "#goals", "a b.c", "../a.md"] {
        assert_eq!(web_address(typed), typed, "{typed}");
    }
}
