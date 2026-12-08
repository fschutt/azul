/// The text of the rule of `css` that starts with `selector` (up to its closing brace).
fn rule_of<'a>(css: &'a str, selector: &str) -> &'a str {
    let start = css
        .find(selector)
        .unwrap_or_else(|| panic!("the stylesheet has no rule {selector}"));
    let end = css[start..].find('}').expect("the rule ends");
    &css[start..start + end]
}

#[test]
fn the_language_bar_wraps_so_no_language_is_out_of_sight() {
    // The bar holds the twenty shipped languages and the two formats of the definition: more
    // than a card is wide. A bar that scrolls sideways hides the last of them without a hint
    // (Python, D, Crystal, Swift, XML and JSON were cut off at the right edge of the card).
    let css = include_str!("../../../templates/docs-widgets.css");
    let rule = rule_of(css, ".wg-tabs {");
    assert!(rule.contains("flex-wrap: wrap"), "the bar wraps onto a second row: {rule}");
    assert!(!rule.contains("overflow-x"), "the bar does not scroll sideways: {rule}");
}
