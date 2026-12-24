//! What the pointer shows over a node that names no cursor ([`super::cursor_of_itself`]).

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec},
    dom::{Dom, EventFilter, HoverEventFilter, NodeData, NodeType},
    refany::RefAny,
};
use azul_css::props::style::StyleCursor;

use super::cursor_of_itself;

/// A box with this role, switched off or not, that hears a click or not.
fn a_box(role: AccessibilityRole, is_off: bool, hears_a_click: bool) -> NodeData {
    let mut info = AccessibilityInfo::named("Open", role);
    if is_off {
        info.states = AccessibilityStateVec::from_vec(vec![AccessibilityState::Unavailable]);
    }
    let mut dom = Dom::create_div().with_accessibility_info(info);
    if hears_a_click {
        extern "C" fn nothing() {}
        dom = dom.with_callback(EventFilter::Hover(HoverEventFilter::Click), RefAny::new(0_u8), nothing as usize);
    }
    dom.root
}

#[test]
fn what_is_pressed_shows_the_hand() {
    for role in [
        AccessibilityRole::PushButton,
        AccessibilityRole::Link,
        AccessibilityRole::CheckButton,
        AccessibilityRole::Switch,
        AccessibilityRole::RadioButton,
        AccessibilityRole::MenuItem,
        AccessibilityRole::PageTab,
    ] {
        assert_eq!(cursor_of_itself(&a_box(role, false, true)), Some(StyleCursor::Pointer), "{role:?}");
    }
}

#[test]
fn what_is_switched_off_shows_the_arrow_and_not_what_lies_behind_it() {
    assert_eq!(cursor_of_itself(&a_box(AccessibilityRole::PushButton, true, true)), Some(StyleCursor::Default));
}

#[test]
fn an_entry_of_a_list_shows_the_hand_when_it_hears_a_click() {
    assert_eq!(cursor_of_itself(&a_box(AccessibilityRole::ListItem, false, true)), Some(StyleCursor::Pointer));
    assert_eq!(cursor_of_itself(&a_box(AccessibilityRole::ListItem, false, false)), None);
}

#[test]
fn a_surface_that_hears_a_click_says_nothing() {
    assert_eq!(cursor_of_itself(&a_box(AccessibilityRole::Grouping, false, true)), None);
    assert_eq!(cursor_of_itself(&Dom::create_div().root), None);
}

#[test]
fn where_one_types_is_the_text_cursor() {
    assert_eq!(cursor_of_itself(&Dom::create_div().with_contenteditable(true).root), Some(StyleCursor::Text));
    assert_eq!(cursor_of_itself(&Dom::create_node(NodeType::TextArea).root), Some(StyleCursor::Text));
}
