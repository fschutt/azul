//! Where the pointer is while a gesture runs: what the drags of the sidebar family share (the Preview's border and grip, the rail's
//! swipe).
//!
//! A drag does not stay on the node that began it: the pointer leaves the border, the finger outruns the pane. So the PRESS is a
//! hover event of the widget's root (`MouseDown`, `TouchStart`), and the moves and the release are WINDOW-level events
//! (`WindowEventFilter::MouseOver`, `TouchMove`, `MouseUp`, `TouchEnd`, `TouchCancel`): they reach the handler wherever the pointer
//! is, and a touch, which is delivered to the node under the finger only, reaches it too. The position of the pointer is read from
//! the window, not from a node: [`window_point`].

use azul_core::{dom::DomNodeId, geom::LogicalRect};

use crate::callbacks::CallbackInfo;

/// The pointer's place in the window: the first finger while one is down (the events of a finger do not move the mouse's cursor
/// everywhere: a scripted touch, a second touch screen), else the mouse's cursor. `None` where the window has none, or the
/// numbers are not finite.
#[must_use]
pub(crate) fn window_point(info: &CallbackInfo) -> Option<(f32, f32)> {
    let finger = info
        .get_current_window_state()
        .touch_state
        .touch_points
        .as_ref()
        .first()
        .map(|point| (point.position.x, point.position.y));
    finger
        .or_else(|| info.get_cursor_relative_to_viewport().into_option().map(|p| (p.x, p.y)))
        .filter(|(x, y)| x.is_finite() && y.is_finite())
}

/// Where `node` is drawn in the window right now: its laid-out box moved by the scroll offsets over it, so that it is in the same
/// coordinates as [`window_point`] even inside a scrolled page (the box in content coordinates is not where the node is drawn).
#[must_use]
pub(crate) fn on_screen_rect(info: &CallbackInfo, node: DomNodeId) -> Option<LogicalRect> {
    info.get_layout_window().get_node_laid_out_bounds_on_screen(node)
}

/// The node with `class` from `start` (a node of the widget: where an event hit, or the root remembered) up, if there is one: an
/// event hits the deepest node under the pointer and the handlers sit on the root.
#[must_use]
pub(crate) fn ancestor_with_class(info: &CallbackInfo, start: DomNodeId, class: &str) -> Option<DomNodeId> {
    let mut current = Some(start);
    for _ in 0..16 {
        let node = current?;
        if super::roving::has_class(info, node, class) {
            return Some(node);
        }
        current = info.get_parent(node);
    }
    None
}
