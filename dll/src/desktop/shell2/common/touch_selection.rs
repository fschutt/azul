//! Determines which pointer/touch presses initiate a text-selection drag.
//!
//! Touch-screen finger presses scroll rather than starting drag selection (mobile finger
//! selection uses double tap, long press, or dragging a selection handle). Non-finger
//! pointers (mouse, stylus) and presses on selection handles still initiate selection drags.

use azul_core::{
    geom::LogicalPosition,
    window::{TouchPoint, TouchToolType},
};

/// Returns true if any active contact is a finger or an `Unknown` touch source (as reported on iOS/X11).
#[must_use]
pub fn finger_is_down(contacts: &[TouchPoint]) -> bool {
    contacts
        .iter()
        .any(|c| matches!(c.tool_type, TouchToolType::Finger | TouchToolType::Unknown))
}

/// Returns the drag anchor position for a press, or `None` if it should not start selection.
///
/// Handle presses always start a drag; text presses start one only for mouse/stylus input.
#[must_use]
pub fn press_selection_anchor(
    press_on_text: bool,
    press_on_handle: bool,
    finger_down: bool,
    position: Option<LogicalPosition>,
) -> Option<LogicalPosition> {
    if press_on_handle || (press_on_text && !finger_down) {
        position
    } else {
        None
    }
}

#[cfg(test)]
#[path = "touch_selection_test.rs"]
mod tests;
