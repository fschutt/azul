//! The room round a dialog's text is the panel's padding: a paragraph's own margin does not add to it.

use super::*;

#[test]
fn the_first_and_the_last_paragraph_of_the_content_lose_their_outer_margin() {
    let css = azul_css::css::Css::parse_scoped(DIALOG_CONTENT_EDGES_CSS);
    assert_eq!(css.rules.as_ref().len(), 2, "one rule for the first paragraph, one for the last: {css:?}");
}
