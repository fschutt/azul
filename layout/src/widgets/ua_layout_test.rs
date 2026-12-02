//! The helper's rule on a plain DOM: no widget, no window, the cascade as the engine runs it.

use azul_core::{
    dom::{Dom, IdOrClass::Class, IdOrClassVec, NodeId},
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    props::{
        layout::{LayoutFlexGrow, LayoutHeight, LayoutWidth},
        property::CssProperty,
    },
    AzString,
};

use super::*;

/// A widget-like root: a size and no growth in its own inline style, a width on hover.
fn widget() -> Dom {
    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(vec![Class(AzString::from_const_str("w"))]))
        .with_css_props(CssPropertyWithConditionsVec::from_vec(vec![
            CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(200))),
            CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(30))),
            CssPropertyWithConditions::simple(CssProperty::const_flex_grow(
                LayoutFlexGrow::const_new(0),
            )),
            CssPropertyWithConditions::on_hover(CssProperty::const_width(LayoutWidth::const_px(210))),
        ]))
}

/// The root's resolved width, height and flex-grow once it is styled (the second node of the page:
/// the body is the first).
fn resolved(
    dom: Dom,
    sheet: &str,
) -> (Option<LayoutWidth>, Option<LayoutHeight>, Option<LayoutFlexGrow>) {
    let mut page = Dom::create_body().with_child(dom);
    let (css, _) = azul_css::parser2::new_from_str(sheet);
    let styled = StyledDom::create(&mut page, css);
    let cache = styled.get_css_property_cache();
    let id = NodeId::new(1);
    let node = &styled.node_data.as_container()[id];
    let state = StyledNodeState::new();
    (
        cache.get_width(node, &id, &state).and_then(|v| v.get_property()).cloned(),
        cache.get_height(node, &id, &state).and_then(|v| v.get_property()).cloned(),
        cache.get_flex_grow(node, &id, &state).and_then(|v| v.get_property()).cloned(),
    )
}

#[test]
fn an_inline_default_beats_the_apps_with_css_which_is_what_the_helper_is_for() {
    let (width, height, grow) = resolved(widget().with_css("width: 50px; flex-grow: 1;"), "");
    assert_eq!(width, Some(LayoutWidth::const_px(200)));
    assert_eq!(height, Some(LayoutHeight::const_px(30)));
    assert_eq!(grow, Some(LayoutFlexGrow::const_new(0)));
}

#[test]
fn below_the_apps_css_the_apps_with_css_wins_and_what_it_leaves_stays() {
    let dom = defaults_below_the_apps_css(widget()).with_css("width: 50px; flex-grow: 1;");
    let (width, height, grow) = resolved(dom, "");
    assert_eq!(width, Some(LayoutWidth::const_px(50)));
    assert_eq!(grow, Some(LayoutFlexGrow::const_new(1)));
    assert_eq!(height, Some(LayoutHeight::const_px(30)), "the app did not say: the default");
}

#[test]
fn the_defaults_are_the_same_when_the_app_says_nothing() {
    let (width, height, grow) = resolved(defaults_below_the_apps_css(widget()), "");
    assert_eq!(width, Some(LayoutWidth::const_px(200)));
    assert_eq!(height, Some(LayoutHeight::const_px(30)));
    assert_eq!(grow, Some(LayoutFlexGrow::const_new(0)));
}

#[test]
fn an_app_stylesheet_beats_the_default_too() {
    let (width, height, _) = resolved(defaults_below_the_apps_css(widget()), ".w { width: 80px; }");
    assert_eq!(width, Some(LayoutWidth::const_px(80)));
    assert_eq!(height, Some(LayoutHeight::const_px(30)));
}

#[test]
fn a_state_declaration_and_the_children_stay_as_they_were() {
    let dom = defaults_below_the_apps_css(widget());
    let rules = dom.root.style.rules.as_ref();
    let at = |stateful: bool| {
        rules
            .iter()
            .filter(|r| !r.conditions.as_ref().is_empty() == stateful)
            .map(|r| r.priority)
            .collect::<Vec<u8>>()
    };
    assert_eq!(at(false), vec![rule_priority::PRESENTATIONAL; 3], "the three unconditional ones moved");
    assert_eq!(at(true), vec![rule_priority::INLINE], "the hover width stays inline");
}
