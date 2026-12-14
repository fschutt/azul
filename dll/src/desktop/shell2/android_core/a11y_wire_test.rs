use azul_core::{
    dom::{AccessibilityRole, DomId, NodeId},
    geom::LogicalRect,
};
use azul_layout::managers::a11y_snapshot::{A11yChecked, A11yElement};

use super::*;

/// An enabled box that takes a click: `checked` says how it is checked.
fn a_box(checked: Option<A11yChecked>, state_word: Option<&str>) -> A11yElement {
    A11yElement {
        dom_id: DomId::ROOT_ID,
        node_id: NodeId::new(1),
        parent: None,
        children: Vec::new(),
        label: "Select all rows".to_string(),
        description: None,
        value: None,
        role: AccessibilityRole::CheckButton,
        bounds: LogicalRect::default(),
        actions: Vec::new(),
        focusable: true,
        focused: false,
        editable: false,
        protected: false,
        checked,
        selected: false,
        state_word: state_word.map(str::to_string),
        disabled: false,
    }
}

#[test]
fn a_ticked_box_is_checkable_and_checked() {
    let flags = node_flags(&a_box(Some(A11yChecked::Checked), None), true, false);
    assert_eq!(flags & FLAG_CHECKABLE, FLAG_CHECKABLE);
    assert_eq!(flags & FLAG_CHECKED, FLAG_CHECKED);
    assert_eq!(flags & FLAG_CHECKED_MIXED, 0);
}

#[test]
fn an_unticked_box_is_checkable_and_not_checked() {
    let flags = node_flags(&a_box(Some(A11yChecked::Unchecked), None), true, false);
    assert_eq!(flags & FLAG_CHECKABLE, FLAG_CHECKABLE);
    assert_eq!(flags & (FLAG_CHECKED | FLAG_CHECKED_MIXED), 0);
}

#[test]
fn a_mixed_box_is_checkable_mixed_and_not_checked() {
    let flags = node_flags(&a_box(Some(A11yChecked::Mixed), Some("Partially checked")), true, false);
    assert_eq!(flags & FLAG_CHECKABLE, FLAG_CHECKABLE, "it can be ticked");
    assert_eq!(flags & FLAG_CHECKED_MIXED, FLAG_CHECKED_MIXED, "it says it is mixed");
    assert_eq!(flags & FLAG_CHECKED, 0, "and it is not told as ticked, which it was not before either");
}

#[test]
fn a_node_that_is_no_box_is_not_checkable() {
    let flags = node_flags(&a_box(None, None), false, true);
    assert_eq!(flags & (FLAG_CHECKABLE | FLAG_CHECKED | FLAG_CHECKED_MIXED), 0);
    assert_eq!(flags & FLAG_SCROLLABLE, FLAG_SCROLLABLE);
    assert_eq!(flags & FLAG_CLICKABLE, 0);
}

#[test]
fn the_other_flags_are_what_they_were() {
    let mut element = a_box(None, None);
    element.focused = true;
    element.editable = true;
    let flags = node_flags(&element, true, false);
    assert_eq!(flags, FLAG_FOCUSABLE | FLAG_FOCUSED | FLAG_ENABLED | FLAG_EDITABLE | FLAG_CLICKABLE);
    element.disabled = true;
    assert_eq!(node_flags(&element, false, false) & FLAG_ENABLED, 0);
}

#[test]
fn a_selected_node_has_the_selected_flag_and_a_box_that_is_not_selected_has_none() {
    let mut element = a_box(Some(A11yChecked::Unchecked), None);
    assert_eq!(node_flags(&element, true, false) & FLAG_SELECTED, 0);
    element.selected = true;
    assert_eq!(node_flags(&element, true, false) & FLAG_SELECTED, FLAG_SELECTED);
    assert_eq!(FLAG_SELECTED & FLAG_CHECKED_MIXED, 0, "the two flags are two bits");
}

#[test]
fn the_flag_bits_are_the_ones_the_java_bridge_reads() {
    let java = include_str!("../../../../../scripts/android/AzulAccessibilityBridge.java");
    for (name, bit) in [
        ("FLAG_FOCUSABLE", FLAG_FOCUSABLE),
        ("FLAG_FOCUSED", FLAG_FOCUSED),
        ("FLAG_ENABLED", FLAG_ENABLED),
        ("FLAG_CHECKABLE", FLAG_CHECKABLE),
        ("FLAG_CHECKED", FLAG_CHECKED),
        ("FLAG_EDITABLE", FLAG_EDITABLE),
        ("FLAG_CLICKABLE", FLAG_CLICKABLE),
        ("FLAG_SCROLLABLE", FLAG_SCROLLABLE),
        ("FLAG_SELECTED", FLAG_SELECTED),
        ("FLAG_CHECKED_MIXED", FLAG_CHECKED_MIXED),
        ("FLAG_PASSWORD", FLAG_PASSWORD),
    ] {
        let shift = bit.trailing_zeros();
        let declared = java
            .lines()
            .find(|line| line.contains(&format!("int {name} ")) || line.contains(&format!("int {name}=")))
            .unwrap_or_else(|| panic!("the Java bridge declares {name}"));
        let compact: String = declared.chars().filter(|c| !c.is_whitespace()).collect();
        let expected = if shift == 0 { format!("int{name}=1;") } else { format!("int{name}=1<<{shift};") };
        assert!(compact.contains(&expected), "{name}: Java has `{declared}`, the engine has bit {shift}");
    }
}

#[test]
fn the_word_of_a_state_is_the_empty_string_for_a_box_that_has_none() {
    assert_eq!(state_description(&a_box(Some(A11yChecked::Checked), None)), "");
    assert_eq!(state_description(&a_box(Some(A11yChecked::Mixed), Some("Partially checked"))), "Partially checked");
}

#[test]
fn a_protected_element_has_the_password_flag_and_no_other_has_it() {
    let mut element = a_box(None, None);
    assert_eq!(node_flags(&element, false, false) & FLAG_PASSWORD, 0);
    element.protected = true;
    assert_eq!(node_flags(&element, false, false) & FLAG_PASSWORD, FLAG_PASSWORD);
    assert_eq!(FLAG_PASSWORD & FLAG_CHECKED_MIXED, 0, "the two flags are two bits");
}

#[test]
fn the_phrase_of_the_states_is_the_description_of_the_node() {
    assert_eq!(state_description(&a_box(None, Some("Collapsed, Sorted ascending"))), "Collapsed, Sorted ascending");
}

