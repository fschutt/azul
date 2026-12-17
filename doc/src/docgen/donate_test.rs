// Tests of donate.rs. This file is the body of the module `donate_test`.

use super::*;
use crate::docgen::heading_scale_test::{el, rules_of, value, Rule, DOCS, FLORA, PHONE, WIDTHS};

fn page() -> String {
    generate_donation_page(include_str!("../../../.github/FUNDING.yml")).unwrap()
}

fn rules() -> Vec<Rule> {
    let mut all = rules_of(FLORA);
    all.extend(rules_of(DOCS));
    all
}

/// The size in px of the text of a button of the page at a width, from the cascade of the two sheets of a docs page.
fn size(rules: &[Rule], tail: &[crate::docgen::heading_scale_test::El], width: u32) -> f64 {
    let mut chain = vec![
        el("html", &[], ""),
        el("body", &["docs"], ""),
        el("main", &[], "main-content"),
        el("section", &["docs-body"], ""),
        el("div", &["container"], ""),
        el("div", &["docs-content"], ""),
    ];
    chain.extend(tail.iter().cloned());
    let v = value(rules, &chain, "font-size", width).unwrap_or_else(|| panic!("no size at {width}"));
    v.strip_suffix("px").unwrap_or_else(|| panic!("{v} is not in px")).parse().unwrap()
}

#[test]
fn every_donate_button_is_a_card_with_the_class_of_the_size() {
    let html = page();
    let buttons = html.matches("<a class=\"docs-card docs-card-donate\" href=\"").count();
    // GitHub Sponsors, Liberapay, PayPal and Wise
    assert_eq!(buttons, 4, "{html}");
    assert_eq!(html.matches("<a class=\"docs-card").count(), buttons, "a card without the class");
    for name in ["GitHub Sponsors", "Liberapay", "PayPal", "Wise"] {
        assert!(html.contains(&format!("<h4>{name}</h4>")), "{name}");
    }
}

