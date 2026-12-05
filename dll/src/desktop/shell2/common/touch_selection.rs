//! Determines which pointer/touch presses initiate a text-selection drag.
//!
//! Touch-screen finger presses scroll rather than starting drag selection (mobile finger
//! selection uses double tap, long press, or dragging a selection handle). Non-finger
//! pointers (mouse, stylus) and presses on selection handles still initiate selection drags.
//! The implementation is shared with the headless runner.

pub use azul_layout::drag_autoscroll::{finger_is_down, press_selection_anchor};

#[cfg(test)]
#[path = "touch_selection_test.rs"]
mod tests;
