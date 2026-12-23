//! Pointer-driven text selection and the timer that scrolls its drag box.
//! Shared by the platform shells and the headless E2E runner.

use azul_core::{
    dom::{DomNodeId, NodeId},
    events::SystemChange,
    geom::{LogicalPosition, LogicalRect},
    refany::RefAny,
    styled_dom::NodeHierarchyItemId,
    window::{CursorPosition, TouchPoint, TouchToolType},
};

use crate::{
    callbacks::ExternalSystemCallbacks,
    hit_test::FullHitTest,
    timer::{Timer, TimerCallbackInfo, TimerCallbackType},
    window::LayoutWindow,
};

/// Whether any active contact is a finger or an unknown touch source.
#[must_use]
pub fn finger_is_down(contacts: &[TouchPoint]) -> bool {
    contacts
        .iter()
        .any(|c| matches!(c.tool_type, TouchToolType::Finger | TouchToolType::Unknown))
}

/// Handle presses always arm selection; text presses arm it for non-finger input.
#[must_use]
pub const fn press_selection_anchor(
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

/// Whether `target` or an ancestor declares `-azul-app-region: drag`, so that a pointer drag on it moves the
/// window (a `no-drag` on a descendant stops it). The shells classify a drag start with it too.
#[must_use]
pub fn node_is_window_drag_region(lw: &LayoutWindow, target: DomNodeId) -> bool {
    use azul_css::props::style::transform::StyleAppRegion;

    let Some(lr) = lw.layout_results.get(&target.dom) else {
        return false;
    };
    let Some(mut node) = target.node.into_crate_internal() else {
        return false;
    };
    let hierarchy = lr.styled_dom.node_hierarchy.as_container();
    let states = lr.styled_dom.styled_nodes.as_container();
    // Bounded: a title bar is never 32 levels deep, and an unbounded walk on a malformed tree
    // would hang the event loop.
    for _ in 0..32 {
        let Some(sn) = states.get(node) else { break };
        match crate::solver3::getters::get_app_region(&lr.styled_dom, node, &sn.styled_node_state) {
            crate::solver3::getters::MultiValue::Exact(StyleAppRegion::Drag) => return true,
            crate::solver3::getters::MultiValue::Exact(StyleAppRegion::NoDrag) => return false,
            _ => {}
        }
        match hierarchy.get(node).and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id) {
            Some(parent) => node = parent,
            None => break,
        }
    }
    false
}

/// Resolve the anchor for a fresh press over `hit_test`.
///
/// Window drag regions and `user-select: none` do not arm selection. A handle
/// does, including for a finger; an ordinary finger drag scrolls instead.
#[must_use]
pub fn selection_anchor_at_press(
    lw: &LayoutWindow,
    hit_test: Option<&FullHitTest>,
    position: Option<LogicalPosition>,
    finger_down: bool,
) -> Option<LogicalPosition> {
    let press_targets: Vec<DomNodeId> = hit_test
        .map_or_default(|ht| {
            ht.hovered_nodes
                .iter()
                .flat_map(|(dom_id, hit)| {
                    hit.regular_hit_test_nodes.keys().map(move |nid| DomNodeId {
                        dom: *dom_id,
                        node: NodeHierarchyItemId::from_crate_internal(Some(*nid)),
                    })
                })
                .collect()
        });
    let press_on_text = press_targets.iter().any(|dnid| {
        if node_is_window_drag_region(lw, *dnid) {
            return false;
        }
        let Some(nid) = dnid.node.into_crate_internal() else {
            return false;
        };
        lw.layout_results.get(&dnid.dom).is_some_and(|lr| {
            if crate::solver3::getters::is_node_contenteditable_inherited(&lr.styled_dom, nid) {
                return true;
            }
            let states = lr.styled_dom.styled_nodes.as_container();
            let ndc = lr.styled_dom.node_data.as_container();
            let is_text = |n: NodeId| {
                ndc.get(n).is_some_and(|nd| {
                    matches!(nd.get_node_type(), azul_core::dom::NodeType::Text(_))
                })
            };
            let hierarchy = lr.styled_dom.node_hierarchy.as_container();
            let has_text = is_text(nid)
                || hierarchy
                    .get(nid)
                    .and_then(|h| h.first_child_id(nid))
                    .is_some_and(|c| {
                        let mut cur = Some(c);
                        let mut seen = 0;
                        while let Some(n) = cur {
                            if is_text(n) {
                                return true;
                            }
                            seen += 1;
                            if seen > 64 {
                                break;
                            }
                            cur = hierarchy.get(n).and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id);
                        }
                        false
                    });
            has_text
                && states.get(nid).is_some_and(|sn| {
                    crate::solver3::getters::is_text_selectable(
                        &lr.styled_dom,
                        nid,
                        &sn.styled_node_state,
                    )
                })
        })
    });
    let press_on_handle = position.is_some_and(|p| lw.selection_handle_at(p).is_some());
    press_selection_anchor(press_on_text, press_on_handle, finger_down, position)
}

/// Latches the press point of a text-selection drag when the left button goes down, and clears it
/// (and any selection handle that was held) when it comes up. A move leaves both as they are. The shells and
/// the headless runner run it before they interpret a pointer event.
pub fn latch_press_anchor(
    lw: &mut LayoutWindow,
    left_down: bool,
    position: Option<LogicalPosition>,
    finger_down: bool,
    hit_test: Option<&FullHitTest>,
) {
    if left_down && !lw.prev_left_down {
        lw.text_selection_drag_anchor = selection_anchor_at_press(lw, hit_test, position, finger_down);
    } else if !left_down {
        lw.text_selection_drag_anchor = None;
        lw.end_selection_handle_drag();
    }
    lw.prev_left_down = left_down;
}

/// Ends the selection gesture of a press whose callbacks stopped the press. The press placed no caret, so
/// the drag that follows it extends nothing, and the press point is dropped. The shells and the headless
/// runner call it after the callbacks of a pass ran; `pressed` says the pass held a press (a `MouseDown` or
/// a `TouchStart`). A press need not place a caret in its own pass (a simulated phone's press made no
/// `TextSelectionClick`): the drag of a table's column border then went on as a text selection from the
/// latched press point, and AzWriter's phone selected the document from its title down (SHOTS12).
pub fn end_vetoed_press(lw: &mut LayoutWindow, pass: &[SystemChange], prevent_default: bool, pressed: bool) {
    if prevent_default
        && (pressed
            || pass
                .iter()
                .any(|change| matches!(change, SystemChange::TextSelectionClick { .. })))
    {
        lw.text_selection_drag_anchor = None;
    }
}

/// Whether `events` hold a press: a `MouseDown` or a `TouchStart` ([`end_vetoed_press`]).
#[must_use]
pub fn holds_a_press(events: &[azul_core::events::SyntheticEvent]) -> bool {
    events.iter().any(|e| {
        matches!(
            e.event_type,
            azul_core::events::EventType::MouseDown | azul_core::events::EventType::TouchStart
        )
    })
}

/// Where the pointer of a drag is. Outside the window it still is: dragging past the edge is what
/// autoscroll is for.
#[must_use]
pub const fn drag_pointer(cursor: &CursorPosition) -> Option<LogicalPosition> {
    match cursor {
        CursorPosition::InWindow(position) | CursorPosition::OutOfWindow(position) => Some(*position),
        CursorPosition::Uninitialized => None,
    }
}

/// Registers the autoscroll timer when the window has none. The caller starts the timer it gets
/// where timers run on the OS; the headless runner ticks the window's own.
pub fn arm_timer(lw: &mut LayoutWindow) -> Option<Timer> {
    let id = azul_core::task::DRAG_AUTOSCROLL_TIMER_ID;
    if lw.timers.contains_key(&id) {
        return None;
    }
    let timer = create_timer();
    lw.add_timer(id, timer.clone());
    Some(timer)
}

/// Removes the autoscroll timer. `true` when the window had one, so the caller stops it on the OS.
pub fn disarm_timer(lw: &mut LayoutWindow) -> bool {
    let id = azul_core::task::DRAG_AUTOSCROLL_TIMER_ID;
    if !lw.timers.contains_key(&id) {
        return false;
    }
    lw.remove_timer(&id);
    true
}

/// A tick of the autoscroll timer extends the selection to the pointer, though it stands still
/// outside the box: the content moved under it. A node drag suppresses text selection, as it does
/// for `SystemChange::TextSelectionDrag`. So does a press that selects no text: the timer runs for every
/// drag (a slider, the border of a table's column), and the caret the window had was drawn out to the
/// pointer by it. `true` when the selection changed, so the caller repaints.
pub fn extend_selection_on_tick(
    lw: &mut LayoutWindow,
    cursor: &CursorPosition,
    left_down: bool,
) -> bool {
    let Some(pointer) = drag_pointer(cursor) else {
        return false;
    };
    if !left_down
        || lw.gesture_drag_manager.is_node_drag_active()
        || (lw.text_selection_drag_anchor.is_none() && !lw.selection_handle_drag_active())
    {
        return false;
    }
    // The anchor lives on the multi-cursor state, so the start argument is unused.
    lw.process_mouse_drag_for_selection(pointer, pointer).is_some()
}

/// Width of the edge band in logical pixels.
pub const AUTO_SCROLL_EDGE_THRESHOLD: f32 = 30.0;
/// Maximum autoscroll speed in logical pixels per second.
pub const AUTO_SCROLL_MAX_SPEED_PX_PER_SEC: f32 = 900.0;
/// Longest elapsed time used to scale one scroll tick.
pub const AUTO_SCROLL_MAX_TICK_SECS: f32 = 1.0 / 20.0;

#[derive(Debug, Clone, Default)]
struct AutoScrollTimerState {
    last_tick: Option<azul_core::task::Instant>,
    drag_started_at: Option<LogicalPosition>,
}

/// Whether the pointer crossed the selection-drag threshold from its press.
#[must_use]
pub fn has_left_press_point(anchor: LogicalPosition, pointer: LogicalPosition, threshold: f32) -> bool {
    let (dx, dy) = (pointer.x - anchor.x, pointer.y - anchor.y);
    if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
        return false;
    }
    let threshold = if threshold.is_finite() { threshold.max(0.0) } else { 0.0 };
    dx * dx + dy * dy >= threshold * threshold
}

/// The edge band is capped at one third of the control's extent.
#[must_use]
pub fn auto_scroll_edge_band(extent: f32) -> f32 {
    if !extent.is_finite() || extent <= 0.0 {
        return 0.0;
    }
    AUTO_SCROLL_EDGE_THRESHOLD.min(extent / 3.0)
}

/// Compute one tick's scroll delta from the pointer's distance past an edge.
#[must_use]
pub fn auto_scroll_delta(
    container: LogicalRect,
    mouse: LogicalPosition,
    tick_secs: f32,
) -> LogicalPosition {
    let tick = if tick_secs.is_finite() {
        tick_secs.clamp(0.0, AUTO_SCROLL_MAX_TICK_SECS)
    } else {
        0.0
    };
    let axis = |start: f32, extent: f32, pos: f32| -> f32 {
        let band = auto_scroll_edge_band(extent);
        if band <= 0.0 || !pos.is_finite() || !start.is_finite() {
            return 0.0;
        }
        let past = if pos < start + band {
            pos - (start + band)
        } else if pos > start + extent - band {
            pos - (start + extent - band)
        } else {
            return 0.0;
        };
        (past / band).clamp(-1.0, 1.0) * AUTO_SCROLL_MAX_SPEED_PX_PER_SEC * tick
    };
    LogicalPosition::new(
        axis(container.origin.x, container.size.width, mouse.x),
        axis(container.origin.y, container.size.height, mouse.y),
    )
}

/// The node whose scroll box a tick of the timer scrolls. The focused node holds a selection in a
/// field. Static text has no focus, and a drag past the edge of the window has no hovered node, so a
/// selection drag in flight is anchored on the block of its own session. A node or file drag
/// hovers its way to the box it scrolls.
#[must_use]
pub fn autoscroll_anchor(
    lw: &LayoutWindow,
    focused: Option<DomNodeId>,
    hovered: Option<DomNodeId>,
) -> Option<DomNodeId> {
    let session_block = lw
        .text_selection_drag_anchor
        .and(lw.text_edit_manager.get_editing_block())
        .map(|block| block.container_dom_node());
    focused.or(session_block).or(hovered)
}

/// Scroll the active drag's box while the pointer is near or past its edge.
extern "C" fn auto_scroll_timer_callback(
    mut data: RefAny,
    mut timer_info: TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    use azul_core::task::TerminateTimer;

    let frame_start = timer_info.frame_start.clone();
    let tick_secs = match data.downcast_mut::<AutoScrollTimerState>() {
        Some(mut state) => {
            let elapsed = state.last_tick.as_ref().map_or(0.0, |last| {
                #[allow(clippy::cast_precision_loss)]
                {
                    frame_start.duration_since(last).as_nanos() as f32 / 1_000_000_000.0
                }
            });
            state.last_tick = Some(frame_start);
            elapsed
        }
        None => timer_info.callback_info.get_layout_window().frame_step_s(),
    };
    let callback_info = &timer_info.callback_info;
    let full_window_state = callback_info.get_current_window_state();
    let dragging = full_window_state.mouse_state.left_down
        || callback_info.is_drag_active()
        || callback_info.get_hovered_file().is_some();
    if !dragging {
        return azul_core::callbacks::TimerCallbackReturn::terminate_unchanged();
    }
    let Some(mouse_position) = drag_pointer(&full_window_state.mouse_state.cursor_position) else {
        return azul_core::callbacks::TimerCallbackReturn::terminate_unchanged();
    };

    if full_window_state.mouse_state.left_down
        && !callback_info.is_drag_active()
        && callback_info.get_hovered_file().is_none()
    {
        let layout_window = callback_info.get_layout_window();
        if let Some(anchor) = layout_window.text_selection_drag_anchor {
            let threshold = layout_window.gesture_drag_manager.config.drag_distance_threshold;
            let started = match data.downcast_mut::<AutoScrollTimerState>() {
                Some(mut state) => {
                    if state.drag_started_at != Some(anchor)
                        && has_left_press_point(anchor, mouse_position, threshold)
                    {
                        state.drag_started_at = Some(anchor);
                    }
                    state.drag_started_at == Some(anchor)
                }
                None => has_left_press_point(anchor, mouse_position, threshold),
            };
            if !started {
                return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
            }
        }
    }

    let anchor_node = autoscroll_anchor(
        callback_info.get_layout_window(),
        callback_info.get_focused_node(),
        callback_info.get_deepest_hovered_node(),
    );
    let Some(focused_node) = anchor_node else {
        return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
    };
    let dom_id = focused_node.dom;
    let Some(scroll_parent) = callback_info
        .get_layout_window()
        .drag_autoscroll_box(focused_node)
        .and_then(|n| n.node.into_crate_internal())
    else {
        return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
    };
    let Some(scroll_info) = callback_info.get_scroll_node_info(dom_id, scroll_parent) else {
        return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
    };
    let ancestor_scroll = callback_info
        .get_layout_window()
        .scroll_manager
        .ancestor_scroll_offset(dom_id, scroll_parent);
    let container = LogicalRect {
        origin: LogicalPosition::new(
            scroll_info.container_rect.origin.x - ancestor_scroll.x,
            scroll_info.container_rect.origin.y - ancestor_scroll.y,
        ),
        size: scroll_info.container_rect.size,
    };
    let delta = auto_scroll_delta(container, mouse_position, tick_secs);
    if delta.x.abs() < 0.01 && delta.y.abs() < 0.01 {
        return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
    }
    let new_pos = LogicalPosition {
        x: (scroll_info.current_offset.x + delta.x)
            .max(0.0)
            .min(scroll_info.max_scroll_x),
        y: (scroll_info.current_offset.y + delta.y)
            .max(0.0)
            .min(scroll_info.max_scroll_y),
    };
    timer_info.scroll_to(
        dom_id,
        NodeHierarchyItemId::from_crate_internal(Some(scroll_parent)),
        new_pos,
    );
    azul_core::callbacks::TimerCallbackReturn {
        should_update: azul_core::callbacks::Update::DoNothing,
        should_terminate: TerminateTimer::Continue,
    }
}

/// A fresh 60 Hz autoscroll timer; callers keep registration idempotent.
#[must_use]
pub fn create_timer() -> Timer {
    use azul_core::task::{Duration, SystemTimeDiff};

    const DEFAULT_REFRESH_RATE_HZ: u32 = 60;
    let callback: TimerCallbackType = auto_scroll_timer_callback;
    let timer = Timer::create(
        RefAny::new(AutoScrollTimerState::default()),
        callback,
        ExternalSystemCallbacks::rust_internal().get_system_time_fn,
    );
    timer.with_interval(Duration::System(SystemTimeDiff {
        secs: 0,
        nanos: 1_000_000_000 / DEFAULT_REFRESH_RATE_HZ,
    }))
}

#[cfg(test)]
#[path = "drag_autoscroll_test.rs"]
mod drag_autoscroll_test;
