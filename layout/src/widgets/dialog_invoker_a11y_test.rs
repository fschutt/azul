//! What a screen reader is told about the wrapper of a dialog's invoker: the wrapper takes the click, so it has the name of its invoker.

use azul_core::a11y::{AccessibilityInfo, AccessibilityRole};

use super::*;

fn wrapper_of(invoker: Dom) -> Dom {
    let dom = Dialog::create(Dom::create_div()).with_invoker(invoker).with_modal(false).dom();
    dom.children.as_ref()[0].clone()
}

#[test]
fn the_wrapper_of_a_named_invoker_is_named_like_it() {
    let invoker = Dom::create_div().with_accessibility_info(AccessibilityInfo::named("Sync status", AccessibilityRole::PushButton));
    let wrapper = wrapper_of(invoker);
    let info = wrapper.root.get_accessibility_info().expect("the wrapper declares its accessibility info");
    assert_eq!(info.role, AccessibilityRole::Grouping);
    assert_eq!(info.accessibility_name.as_ref().map(crate::engine_words::in_english).as_deref(), Some("Sync status"));
    let inner = wrapper.children.as_ref()[0].root.get_accessibility_info().expect("the invoker keeps its own info");
    assert_eq!(inner.role, AccessibilityRole::PushButton);
}

#[test]
fn the_wrapper_of_a_text_invoker_declares_nothing() {
    let wrapper = wrapper_of(Dom::create_p_with_text("Open"));
    assert!(wrapper.root.get_accessibility_info().is_none(), "the text names the wrapper");
}
