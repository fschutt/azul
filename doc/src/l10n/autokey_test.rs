use super::*;
use crate::l10n::{catalog::Catalog, pass::brand_words, resolve::resolve_page, tree::unmarked};

/// A catalog of English that holds each of `values` under its own key.
fn catalog_with(values: &[&str]) -> Catalog {
    let mut text = String::new();
    for value in values {
        text.push_str(&format!("{} = {}\n", key_of(value), value));
    }
    let catalog = Catalog::from_sources(
        "en",
        &[
            ("brands".to_string(), "-azul = Azul\n-azlin = Azlin\n".to_string()),
            ("pages-test".to_string(), text),
        ],
    );
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    catalog
}

/// The page keyed, resolved and held against the check of the build: the page, what was learned, what no marker covers.
fn run(html: &str, values: &[&str]) -> (String, Keyed, Vec<String>) {
    let catalog = catalog_with(values);
    let brands = brand_words(&catalog);
    let keyed = key_page(html, &catalog, &brands);
    let resolved = resolve_page(&keyed.html, &catalog);
    assert!(resolved.problems.is_empty(), "{:?}", resolved.problems);
    let left = unmarked(&resolved.html, &brands);
    (resolved.html, keyed, left)
}

#[test]
fn a_text_that_the_catalog_knows_gets_its_key_in_place() {
    let key = key_of("Read the guide first.");
    let (html, keyed, left) = run("<p class=\"lead\">\n  Read the guide first.\n</p>", &["Read the guide first."]);
    assert_eq!(html, format!("<p class=\"lead\" data-i18n=\"{key}\">\n  Read the guide first.\n</p>"));
    assert!(keyed.learned.is_empty() && keyed.refused.is_empty(), "{keyed:?}");
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_text_that_the_catalog_lacks_is_learned_and_stays_unmarked() {
    let (html, keyed, left) = run("<p>Read the guide first.</p>", &[]);
    assert_eq!(html, "<p>Read the guide first.</p>");
    assert_eq!(keyed.learned.get(&key_of("Read the guide first.")).map(String::as_str), Some("Read the guide first."));
    assert_eq!(left, ["Read the guide first."]);
}

#[test]
fn words_and_inline_elements_are_one_message_with_named_links() {
    let value = "Use <code>azul</code> and read <a n=\"a1\">the guide</a>.";
    let key = key_of(value);
    let page = "<p>Use <code>azul</code> and read <a href=\"/guide\" class=\"x\">the guide</a>.</p>";
    let (html, keyed, left) = run(page, &[value]);
    assert_eq!(
        html,
        format!("<p data-i18n=\"{key}\">Use <code>azul</code> and read <a data-n=\"a1\" href=\"/guide\" class=\"x\">the guide</a>.</p>")
    );
    assert!(left.is_empty(), "{left:?}");
    assert!(keyed.learned.is_empty(), "{keyed:?}");
    // the value that is learned from a page that lacks it is a value the catalog accepts
    let (_, learned, _) = run(page, &[]);
    assert_eq!(learned.learned.get(&key).map(String::as_str), Some(value));
    catalog_with(&[value]);
}

#[test]
fn a_text_next_to_an_element_is_a_span_of_its_own() {
    let key = key_of("Fast builds");
    let page = "<ul><li>Fast builds<ul><li>Incremental builds</li></ul></li></ul>";
    let (html, _, left) = run(page, &["Fast builds", "Incremental builds"]);
    assert!(html.contains(&format!("<li><span data-i18n=\"{key}\">Fast builds</span><ul><li data-i18n=\"{}\">", key_of("Incremental builds"))), "{html}");
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn an_attribute_with_words_is_a_key_too() {
    let key = key_of("A red button");
    let (html, _, left) = run("<img alt=\"A red button\" src=\"x.png\"><meta name=\"description\" content=\"A page\">", &["A red button", "A page"]);
    assert!(html.contains(&format!("<img alt=\"A red button\" src=\"x.png\" data-i18n-attr=\"alt:{key}\">")), "{html}");
    assert!(html.contains(&format!("data-i18n-attr=\"content:{}\"", key_of("A page"))), "{html}");
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn code_names_numbers_islands_and_keyed_text_are_left_alone() {
    let page = "<pre>let words = here;</pre><p>2026</p><p>AzDrive</p><p data-i18n-en>This stays English.</p>\
                <p translate=\"no\">So does this.</p><p lang=\"fr\">Bonjour tout le monde</p><p data-i18n=\"x-key\">Keyed by hand</p>\
                <script>var a = 'some words';</script><span class=\"command\">azci run</span>";
    let catalog = catalog_with(&[]);
    let keyed = key_page(page, &catalog, &brand_words(&catalog));
    assert_eq!(keyed.html, page);
    assert!(keyed.learned.is_empty() && keyed.refused.is_empty(), "{keyed:?}");
}

#[test]
fn the_names_of_the_product_are_terms_and_the_entities_are_read() {
    let value = "Welcome to { -azul } & { -azlin }";
    let key = key_of(value);
    let (html, _, left) = run("<p>Welcome to Azul &amp; Azlin</p>", &[value]);
    assert_eq!(html, format!("<p data-i18n=\"{key}\">Welcome to Azul &amp; Azlin</p>"));
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn braces_and_an_unknown_entity_are_told_not_swallowed() {
    let catalog = catalog_with(&[]);
    let keyed = key_page("<p>Write {name} here</p><p>Press &foo; now</p>", &catalog, &brand_words(&catalog));
    assert_eq!(keyed.refused, ["Press &foo; now"], "{keyed:?}");
    let source = keyed.learned.values().next().expect("the first text is learned");
    assert_eq!(source, "Write { \"{\" }name{ \"}\" } here");
    // and the value is one the catalog reads back as the text of the page
    let reread = catalog_with(&[source]);
    let message = reread.message(&key_of(source)).expect("the message");
    assert_eq!(crate::l10n::message::plain_text(&message.parts), "Write {name} here");
}

#[test]
fn an_element_with_a_class_cuts_the_sentence_and_is_counted() {
    let page = "<p>Press <span class=\"key\">Enter</span> to build everything.</p>";
    let catalog = catalog_with(&[]);
    let keyed = key_page(page, &catalog, &brand_words(&catalog));
    assert_eq!(keyed.fragments, 1);
    assert!(keyed.learned.values().any(|v| v == "Press") && keyed.learned.values().any(|v| v == "Enter"), "{keyed:?}");
}

#[test]
fn a_page_that_is_keyed_is_keyed_once() {
    let page = "<h1>Welcome</h1><p>Use <a href=\"/x\">the guide</a> for more.</p>";
    let values = ["Welcome", "Use <a n=\"a1\">the guide</a> for more."];
    let (first, _, left) = run(page, &values);
    assert!(left.is_empty(), "{left:?}");
    let (second, keyed, _) = run(&first, &values);
    assert_eq!(second, first);
    assert!(keyed.learned.is_empty());
}

#[test]
fn the_key_is_a_function_of_the_text_and_the_group_of_the_page_is_its_area() {
    assert_eq!(key_of("Read the guide first."), key_of("Read the guide first."));
    assert_ne!(key_of("Read the guide first."), key_of("Read the guide last."));
    assert!(crate::l10n::catalog::is_key(&key_of("anything")), "{}", key_of("anything"));
    assert_eq!(group_of("/ui"), "landing");
    assert_eq!(group_of("/ui/guide/install"), "guide");
    assert_eq!(group_of("/ui/api/0.2.0/widgets"), "api");
    assert_eq!(group_of("/apps/drive/docs"), "apps");
    assert_eq!(group_of("/"), "landing");
    assert_eq!(group_of("/notify"), "notify");
}

#[test]
fn the_counts_of_a_page_are_one_key_with_the_number_as_a_variable() {
    let (template, vars) = templated("10 fields");
    assert_eq!(template, "{ $n1 } fields");
    assert_eq!(vars, vec![("n1".to_string(), "10".to_string())]);
    assert_eq!(templated("2 fields").0, template);
    let (template, vars) = templated("766 types, page 1 of 3");
    assert_eq!(template, "{ $n1 } types, page { $n2 } of { $n3 }");
    assert_eq!(vars.len(), 3);
    // a number that is part of something stays in the text
    assert_eq!(templated("API v0.2.0").0, "API v0.2.0");
    assert_eq!(templated("Since 1.5 the page is shown").0, "Since 1.5 the page is shown");
    assert_eq!(templated("Date 2026-12-01").0, "Date 2026-12-01");
}

#[test]
fn a_counted_sentence_of_up_to_sixteen_words_is_one_key_and_a_longer_one_keeps_its_numbers() {
    let nine = "Showing 12 of the 40 types in this module of the API";
    assert_eq!(templated(nine).0, "Showing { $n1 } of the { $n2 } types in this module of the API");
    let long = "Showing 12 of the 40 types in this module of the API, with the fields and the methods of each one in a list";
    assert!(long.split_whitespace().count() > TEMPLATE_WORDS);
    assert_eq!(templated(long).0, long);
}

#[test]
fn a_no_break_space_is_a_letter_of_the_text_and_not_a_space_to_collapse() {
    assert_eq!(collapse("a \n  b\u{a0}c  d"), "a b\u{a0}c d");
    let value = "Free\u{a0}space is shown";
    let key = key_of(value);
    let (html, keyed, left) = run("<p>Free&nbsp;space is shown</p>", &[value]);
    assert_eq!(html, format!("<p data-i18n=\"{key}\">Free\u{a0}space is shown</p>"));
    assert!(keyed.learned.is_empty() && left.is_empty(), "{keyed:?} {left:?}");
}

#[test]
fn the_title_of_an_element_that_a_marker_covers_is_keyed_too() {
    let value = "Copy the link";
    let key = key_of(value);
    let page = "<button data-i18n=\"x-key\" title=\"Copy the link\">Copy</button>";
    let catalog = catalog_with(&[value]);
    let keyed = key_page(page, &catalog, &brand_words(&catalog));
    assert_eq!(keyed.html, format!("<button data-i18n=\"x-key\" title=\"{}\">Copy</button>", make_token(&key, &[], &[], None)));
    assert!(keyed.learned.is_empty(), "{keyed:?}");
    // the key that is not in the catalog is learned, so that `sync-pages` can write it
    let catalog = catalog_with(&[]);
    let keyed = key_page(page, &catalog, &brand_words(&catalog));
    assert_eq!(keyed.html, page);
    assert_eq!(keyed.learned.get(&key).map(String::as_str), Some(value));
}

#[test]
fn a_paragraph_with_a_drop_cap_that_no_generator_keyed_is_one_message_with_its_letter() {
    let value = "Thank you for reading. Open an issue on <a n=\"a1\">GitHub</a>.";
    let key = key_of(value);
    let page = "<p class=\"has-dropcap dc-T\" data-accent=\"blue\"><span class=\"dropcap\">T</span>hank you for reading. Open an issue on <a href=\"/issues\">GitHub</a>.</p>";
    let (html, keyed, left) = run(page, &[value]);
    assert_eq!(
        html,
        format!(
            "<p class=\"has-dropcap dc-T\" data-accent=\"blue\" data-i18n-dc=\"{key}\"><span class=\"dropcap\">T</span>hank you for reading. Open an issue on <a href=\"/issues\" data-n=\"a1\">GitHub</a>.</p>"
        )
    );
    assert!(keyed.learned.is_empty() && keyed.refused.is_empty(), "{keyed:?}");
    assert!(left.is_empty(), "{left:?}");
    // without the key in the catalog the whole paragraph is learned, with the letter, and the page refuses it
    let (html, keyed, left) = run(page, &[]);
    assert_eq!(html, page);
    assert_eq!(keyed.learned.get(&key).map(String::as_str), Some(value));
    assert!(!left.is_empty(), "an unkeyed paragraph with a drop cap is not left out of the check");
}

#[test]
fn a_key_whose_english_is_another_text_is_refused_and_not_used() {
    // the value of the file was edited by hand: the key of the page text finds another English
    let key = key_of("Read the guide first.");
    let catalog = Catalog::from_sources(
        "en",
        &[("pages-test".to_string(), format!("{key} = Read the guide last.\n"))],
    );
    assert!(catalog.problems.iter().any(|p| p.contains("is not the key of its value")), "{:?}", catalog.problems);
    let keyed = key_page("<p>Read the guide first.</p>", &catalog, &BTreeSet::new());
    assert_eq!(keyed.html, "<p>Read the guide first.</p>");
    assert!(keyed.refused.iter().any(|r| r.contains("is not the text of the page")), "{keyed:?}");
}
