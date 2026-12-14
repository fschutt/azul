//! The flags and the state word of an Android accessibility node (`AccessibilityNodeInfo`), made from an element of the snapshot.
//!
//! Host-testable: the Android shell packs them into the node string that `AzulAccessibilityBridge.java` reads (the flag bits are the
//! same there). A box has a checkable flag and a checked flag. Before Android 16 (API 36) there is no third state, so a mixed box is
//! checkable, not checked, and carries the word of its state (`stateDescription`, from API 30; the bridge puts it after the name below
//! that).

use azul_layout::managers::a11y_snapshot::A11yElement;

// Node flags (Rust -> Java)

pub const FLAG_FOCUSABLE: i32 = 1 << 0;
pub const FLAG_FOCUSED: i32 = 1 << 1;
pub const FLAG_ENABLED: i32 = 1 << 2;
pub const FLAG_CHECKABLE: i32 = 1 << 3;
pub const FLAG_CHECKED: i32 = 1 << 4;
pub const FLAG_EDITABLE: i32 = 1 << 5;
pub const FLAG_CLICKABLE: i32 = 1 << 6;
pub const FLAG_SCROLLABLE: i32 = 1 << 7;
pub const FLAG_SELECTED: i32 = 1 << 8;
/// Some of what a box covers is checked (set with [`FLAG_CHECKABLE`], never with [`FLAG_CHECKED`]).
pub const FLAG_CHECKED_MIXED: i32 = 1 << 9;
/// The element holds protected content, a password: `TalkBack` says so and does not read what is typed into it.
pub const FLAG_PASSWORD: i32 = 1 << 10;

/// The flags of `element`; `clickable` and `scrollable` say what its actions are (the node's action mask decides them).
#[must_use]
pub fn node_flags(element: &A11yElement, clickable: bool, scrollable: bool) -> i32 {
    let mut flags = 0;
    if element.focusable {
        flags |= FLAG_FOCUSABLE;
    }
    if element.focused {
        flags |= FLAG_FOCUSED;
    }
    if !element.disabled {
        flags |= FLAG_ENABLED;
    }
    if element.checked.is_some() {
        flags |= FLAG_CHECKABLE;
    }
    if element.is_checked() {
        flags |= FLAG_CHECKED;
    }
    if element.is_mixed() {
        flags |= FLAG_CHECKED_MIXED;
    }
    if element.editable {
        flags |= FLAG_EDITABLE;
    }
    if element.protected {
        flags |= FLAG_PASSWORD;
    }
    if element.selected {
        flags |= FLAG_SELECTED;
    }
    if clickable {
        flags |= FLAG_CLICKABLE;
    }
    if scrollable {
        flags |= FLAG_SCROLLABLE;
    }
    flags
}

/// The phrase the node says of its states beside the flags, or the empty string: what a mixed box, an expanded row, a read only field,
/// a sorted column is told by (`A11yElement::state_word`).
#[must_use]
pub fn state_description(element: &A11yElement) -> &str {
    element.state_word.as_deref().unwrap_or_default()
}

#[cfg(test)]
#[path = "a11y_wire_test.rs"]
mod a11y_wire_test;
