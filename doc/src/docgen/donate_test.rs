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

#[test]
fn the_text_of_a_donate_button_is_at_least_a_rem_and_as_large_as_the_text_of_the_primary_buttons_at_every_width() {
    let rules = rules();
    let tile = [el("div", &["docs-card-grid"], ""), el("a", &["docs-card", "docs-card-donate"], ""), el("h4", &[], "")];
    let button = [el("a", &["btn", "btn-primary"], "")];
    for width in WIDTHS {
        let (donate, primary) = (size(&rules, &tile, width), size(&rules, &button, width));
        assert!(donate >= 16.0, "the text of a donate button is {donate}px at {width}px, less than 1rem");
        assert!(donate >= primary, "the text of a donate button is {donate}px at {width}px, the primary button has {primary}px");
    }
    // the phone preset, written out
    assert_eq!(size(&rules, &tile, PHONE), 19.0);
    assert_eq!(size(&rules, &button, PHONE), 19.0);
    // the tile of a download keeps its small caption: the rule is for the donate buttons only
    let download = [el("div", &["docs-card-grid"], ""), el("a", &["docs-card"], ""), el("h4", &[], "")];
    assert!(size(&rules, &download, 1280) < 16.0);
}

#[test]
fn the_rule_of_the_size_changes_the_text_and_nothing_of_the_layout() {
    let rule = rules_of(FLORA).into_iter().find(|r| r.selector == ".docs-card-donate h4").expect("the rule of the donate buttons");
    assert!(rule.media.is_empty(), "one size at every width: {:?}", rule.media);
    let declared: Vec<&str> = rule.body.split(';').filter_map(|d| d.split_once(':')).map(|(k, _)| k.trim()).collect();
    assert_eq!(declared, ["font-size", "letter-spacing", "margin"], "the rule touches the layout of the tile");
    // the tile and the grid are the ones of the other tiles
    let tile = rules_of(FLORA).into_iter().find(|r| r.selector == ".docs-card" && r.body.contains("padding")).unwrap();
    assert!(tile.body.contains("padding: 20px 22px"), "{}", tile.body);
    assert!(rules_of(FLORA).iter().any(|r| r.selector == ".docs-card-grid" && r.body.contains("minmax(260px, 1fr)")));
}

#[test]
fn the_donate_cards_stand_two_to_a_row_in_the_measure_and_one_on_a_phone() {
    let html = page();
    assert_eq!(html.matches("<div class=\"docs-card-grid docs-card-pairs\">").count(), 1, "{html}");
    let rule = rules_of(DOCS).into_iter().find(|r| r.selector == ".docs-card-grid.docs-card-pairs").expect("the rule of the pairs");
    assert!(rule.body.contains("grid-template-columns: repeat(auto-fill, minmax(max(260px, calc((100% - 20px) / 2)), 1fr));"), "{}", rule.body);
    // the columns at a width: as many as fit, each at least the larger of 260 px and half the row less the gap
    let columns = |row: f64| ((row + 20.0) / (260f64.max((row - 20.0) / 2.0) + 20.0) + 1e-9).floor().max(1.0);
    let measure = 31.0 * 20.0 * 1.04;
    assert_eq!(columns(measure), 2.0, "two in the measure");
    assert_eq!(columns(1152.0), 2.0, "two in a wide column");
    assert_eq!(columns(f64::from(PHONE) - 48.0), 1.0, "one on a phone");
    // the other grids keep their rule
    assert!(!rule.selector.contains(',') && !DOCS.contains(".docs-card-grid {"), "the pairs are a modifier of the donate grid only");
}
