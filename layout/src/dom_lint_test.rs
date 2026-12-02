//! What the shape lint finds on one node ([`shape_finding`]): a tab stop that declares nothing is named, a node the Tab key never stops on is not.

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole},
    dom::{Dom, TabIndex},
    id::NodeId,
    styled_dom::StyledDom,
};
use azul_css::css::Css;

use super::{shape_finding, ShapeFinding};

/// The finding on the first node of `dom`.
fn finding(mut dom: Dom) -> Option<ShapeFinding> {
    let styled = StyledDom::create(&mut dom, Css::empty());
    let nodes = styled.node_data.as_container();
    shape_finding(&styled, NodeId::new(0), &nodes[NodeId::new(0)])
}

fn named(role: AccessibilityRole) -> AccessibilityInfo {
    AccessibilityInfo {
        role,
        accessibility_name: Some(azul_css::AzString::from("a name")).into(),
        ..Default::default()
    }
}

#[test]
fn a_tab_stop_that_declares_nothing_is_named() {
    assert_eq!(
        finding(Dom::create_div().with_tab_index(TabIndex::Auto)),
        Some(ShapeFinding::UndeclaredFocusable)
    );
    assert_eq!(
        finding(Dom::create_div().with_tab_index(TabIndex::OverrideInParent(3))),
        Some(ShapeFinding::UndeclaredFocusable)
    );
}

#[test]
fn a_node_the_tab_key_never_stops_on_is_not_a_tab_stop() {
    // `NoKeyboardFocus` is HTML's tabindex="-1": focusable by a script or a click, never by Tab. The window node of a popup or a dialog is one
    // (the dialog widget sets it so that the dialog does not focus itself instead of its first control); the lint named every dialog.
    assert_eq!(finding(Dom::create_div().with_tab_index(TabIndex::NoKeyboardFocus)), None);
    // and a node with no tab index at all is none either
    assert_eq!(finding(Dom::create_div()), None);
}

#[test]
fn a_tab_stop_that_declares_a_role_and_a_name_is_fine() {
    let dom = Dom::create_div()
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_info(named(AccessibilityRole::PushButton));
    assert_eq!(finding(dom), None);
}

#[test]
fn a_tab_stop_that_leaves_its_role_unknown_is_named_but_a_node_the_tab_key_skips_is_not() {
    let unknown = || AccessibilityInfo {
        accessibility_name: Some(azul_css::AzString::from("a name")).into(),
        ..Default::default()
    };
    assert_eq!(
        finding(Dom::create_div().with_tab_index(TabIndex::Auto).with_accessibility_info(unknown())),
        Some(ShapeFinding::UnknownRole)
    );
    assert_eq!(
        finding(Dom::create_div().with_tab_index(TabIndex::NoKeyboardFocus).with_accessibility_info(unknown())),
        None
    );
}
