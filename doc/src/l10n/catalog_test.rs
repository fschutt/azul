use super::*;

fn files(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, t)| (a.to_string(), t.to_string())).collect()
}

#[test]
fn keys_are_lower_case_words_joined_by_dashes() {
    for good in ["a", "shell-skip-link", "tools-ci-summary", "app-azdrive-s2-text-1"] {
        assert!(is_key(good), "{good}");
    }
    for bad in ["", "Shell", "a_b", "a--b", "a-", "-a", "1a", "a b"] {
        assert!(!is_key(bad), "{bad}");
    }
}

#[test]
fn an_entry_is_found_by_its_line() {
    let text = "# note\nfirst = One\nsecond =\n    Two\n    lines\nthird = Three\n";
    assert_eq!(find_entry(text, "first"), Some("first = One\n"));
    assert_eq!(find_entry(text, "second"), Some("second =\n    Two\n    lines\n"));
    assert_eq!(find_entry(text, "third"), Some("third = Three\n"));
    assert_eq!(find_entry(text, "thir"), None);
    assert_eq!(find_entry(text, "irst"), None);
}

#[test]
fn a_catalog_reads_messages_terms_and_areas() {
    let catalog = Catalog::from_sources(
        "en",
        &files(&[
            ("brands", "-azul = Azul\n"),
            ("shell", "## shell\nshell-hello = Hello { -azul }\nshell-count = { $n } things\n"),
        ]),
    );
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    assert_eq!(catalog.terms.get("azul").map(String::as_str), Some("Azul"));
    assert_eq!(catalog.messages.len(), 2);
    let hello = catalog.message("shell-hello").unwrap();
    assert_eq!(hello.area, "shell");
    assert_eq!(hello.parts, vec![Part::Text("Hello Azul".to_string())]);
    assert!(hello.terms.contains("azul"));
    assert_eq!(catalog.areas().into_iter().collect::<Vec<_>>(), vec!["shell".to_string()]);
}

#[test]
fn what_is_wrong_in_a_file_is_listed_and_the_rest_is_read() {
    let catalog = Catalog::from_sources(
        "de",
        &files(&[
            ("a", "ok-one = Fine\nBadKey = x\nwith-attr = x\n    .title = y\nok-two = Say \"hi\"\nok-three = Fine too\n"),
            ("b", "ok-one = Again\n-azul = Azul\n-azul = Azul again\nbroken = {\n"),
        ]),
    );
    let all = catalog.problems.join("\n");
    assert!(all.contains("BadKey"), "{all}");
    assert!(all.contains("with-attr has attributes"), "{all}");
    assert!(all.contains("straight double quote"), "{all}");
    assert!(all.contains("ok-one is also defined in a.ftl"), "{all}");
    assert!(all.contains("-azul is defined twice"), "{all}");
    assert!(all.contains("de/b.ftl"), "{all}");
    assert!(catalog.message("ok-one").is_some());
    assert!(catalog.message("ok-three").is_some());
}

#[test]
fn a_line_that_does_not_read_key_space_equals_space_is_refused() {
    let catalog = Catalog::from_sources("en", &files(&[("a", "tight= Text\n")]));
    assert!(catalog.problems.iter().any(|p| p.contains("one space on each side")), "{:?}", catalog.problems);
}

#[test]
fn the_english_files_of_the_checkout_are_good() {
    let catalog = Catalog::english();
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
}

#[test]
fn the_lookup_of_one_english_key_agrees_with_the_catalog() {
    let catalog = Catalog::english();
    for (key, message) in catalog.messages.iter().take(40) {
        assert_eq!(lookup_english(key).as_ref(), Some(message), "{key}");
    }
    assert_eq!(lookup_english("no-such-key-anywhere"), None);
}
