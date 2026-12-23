use super::{link_address, title_stands_over, web_address};

#[test]
fn an_address_without_a_scheme_gets_the_one_it_means() {
    assert_eq!(web_address(" example.org "), "https://example.org");
    assert_eq!(web_address("example.org/a?b=1"), "https://example.org/a?b=1");
    assert_eq!(web_address("me@example.org"), "mailto:me@example.org");
    assert_eq!(web_address("example.org:8080"), "https://example.org:8080");
}

/// A Markdown file links its neighbour as `plan.md`: opening the sheet and pressing Enter must not make a web page of it.
#[test]
fn a_link_nobody_changed_keeps_its_address() {
    assert_eq!(link_address("plan.md", "plan.md"), "plan.md");
    assert_eq!(link_address("example.org", "plan.md"), "https://example.org");
    assert_eq!(link_address("example.org", ""), "https://example.org");
    assert_eq!(link_address("", "plan.md"), "", "the address was taken out");
}

#[test]
fn an_address_with_a_scheme_and_words_stay_as_typed() {
    for typed in ["http://example.org", "mailto:me@example.org", "tel:+49.30.1", "geo:49.1,8.6", "", "notes", "#goals", "a b.c", "../a.md"] {
        assert_eq!(web_address(typed), typed, "{typed}");
    }
}

/// The title of a page is its first line (`markdown::derived_title`): the PDF and an old version do not print it twice.
#[test]
fn a_title_stands_over_a_text_only_when_the_text_does_not_begin_with_it() {
    let doc = |text: &str| crate::markdown::parse_note(text, 0).1;
    assert!(!title_stands_over(&doc("# Offsite agenda\n\n## Goals\n"), "Offsite agenda"));
    assert!(!title_stands_over(&doc("#work\n\nOffsite agenda\n"), "Offsite agenda"));
    assert!(title_stands_over(&doc("## Goals\n"), "Offsite agenda"));
    assert!(title_stands_over(&doc(""), "Untitled"));
}
