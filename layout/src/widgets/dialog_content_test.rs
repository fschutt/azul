//! The room round a dialog's text is the panel's padding: a paragraph's own margin does not add to it.

use super::*;

fn declares_margin(dom: &Dom) -> bool {
    use azul_css::props::property::CssPropertyType;
    dom.root.style.iter_inline_properties().any(|(property, _)| {
        matches!(property.get_type(), CssPropertyType::MarginTop | CssPropertyType::MarginBottom)
    })
}

#[test]
fn a_paragraph_that_is_the_whole_content_loses_its_margin_above_and_below() {
    let held = content_without_edge_margins(Dom::create_p_with_text(AzString::from_const_str("Delete report.pdf?")));
    assert!(declares_margin(&held), "the paragraph's margins are set to zero");
    let other = content_without_edge_margins(Dom::create_div());
    assert!(!declares_margin(&other), "other content is taken as it is");
}
