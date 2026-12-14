//! The drag of the primary pointer through the runner, as a window does it.
//!
//! A press, a move past the drag threshold and a release become a `DragStart`, `Drag` and `DragEnd` only when the gesture manager has the
//! samples of the pointer. A shell feeds it from its pointer handlers, and the dll feeds it for a scripted press, move or release in the
//! arms of `ModifyWindowState` and `QueueWindowStateSequence` (`record_scripted_pointer_sample`). The runner did not, so no scenario ever
//! saw a drag begin. This file is that feed and the activation that follows a `DragStart`: the node under the press point is the source,
//! a draggable ancestor of it takes the drag (a node drag, with its drop targets) and any other press starts a window drag. A `DragEnd`
//! ends the drag again, and so do the Escape key and the loss of the window's focus. The reference is `dll/src/desktop/shell2/common/event.rs` (`record_input_sample`, `drag_source_node`, the
//! "Auto-activate node drag" block and the `SystemChange` arms `ActivateNodeDrag` .. `DeactivateDrag`).
//!
//! Two differences from a shell, both on purpose: the samples carry the runner's clock (`Runner::now`, frozen when a scenario freezes
//! it) and not the wall clock, and a window that has no position of the screen reports the window-local point as the screen point.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId, OptionDomNodeId},
    events::{EventType, ProcessEventResult, SyntheticEvent},
    geom::LogicalPosition,
    styled_dom::NodeHierarchyItem,
    window::{OptionVirtualKeyCode, VirtualKeyCode, WindowPosition},
};
use azul_css::dynamic_selector::PseudoStateType;
use azul_layout::window::LayoutWindow;

use super::Runner;

/// The button bits of a gesture sample (the shells' `BUTTON_STATE_*`, which live in the dll).
const BUTTON_LEFT: u8 = 0x01;
const BUTTON_RIGHT: u8 = 0x02;
const BUTTON_MIDDLE: u8 = 0x04;

/// What a `DragStart` activates.
enum DragActivation {
    /// A draggable node: its drag has drop targets.
    Node { dom_id: DomId, node_id: NodeId },
    /// No draggable node under the press: the shells start a window drag (it does nothing unless `-azul-app-region: drag` asks).
    Window,
}

impl Runner {
    /// Feeds the gesture manager for a scripted change of the primary pointer, as the dll's `record_scripted_pointer_sample` does:
    /// `was_down` says whether a button was already down before this change.
    #[allow(clippy::cast_precision_loss)]
    pub(super) fn record_scripted_pointer_sample(&mut self, was_down: bool) {
        let (position, buttons, is_down) = {
            let ms = &self.window_state.mouse_state;
            let Some(position) = ms.cursor_position.get_position() else {
                return;
            };
            let mut buttons = 0;
            if ms.left_down {
                buttons |= BUTTON_LEFT;
            }
            if ms.right_down {
                buttons |= BUTTON_RIGHT;
            }
            if ms.middle_down {
                buttons |= BUTTON_MIDDLE;
            }
            (position, buttons, ms.left_down || ms.right_down || ms.middle_down)
        };
        let (is_button_down, is_button_up) = (is_down && !was_down, was_down && !is_down);
        let window_position = self.window_state.position;
        // The screen point: the window's position plus the point in it, or the point itself where the window has no place on a screen.
        let screen_position = match window_position {
            WindowPosition::Initialized(pos) => LogicalPosition::new(pos.x as f32 + position.x, pos.y as f32 + position.y),
            WindowPosition::Uninitialized | WindowPosition::RelativeToParentWindow(_) => position,
        };
        let now = self.now();
        let manager = &mut self.layout_window.gesture_drag_manager;
        if is_button_down {
            manager.start_input_session(position, now.clone(), buttons, window_position, screen_position);
        } else if is_button_up {
            manager.end_current_session();
        } else {
            manager.record_input_sample(position, now.clone(), buttons, screen_position);
        }
        manager.clear_old_sessions(now);
    }

    /// Where the current drag gesture was pressed (window-local): the first sample of its session.
    fn drag_press_position(&self) -> Option<LogicalPosition> {
        Some(
            self.layout_window
                .gesture_drag_manager
                .get_current_session()?
                .first_sample()?
                .position,
        )
    }

    /// The front-most node under the press point of the current drag gesture, `None` when no gesture is on.
    fn drag_press_node(&self) -> Option<DomNodeId> {
        let start = self.drag_press_position()?;
        let hit = self.full_hit_test_at(start);
        azul_layout::managers::hover::deepest_node_across_doms(&hit)
    }

    /// What the node of the press (else the deepest one under the pointer now) activates: the first draggable node from it up the
    /// ancestors, else a window drag.
    fn drag_activation(&self, press_target: Option<DomNodeId>) -> DragActivation {
        use azul_layout::managers::hover::InputPointId;

        let lw = &self.layout_window;
        let Some(hit_test) = lw.hover_manager.get_current(&InputPointId::Mouse) else {
            return DragActivation::Window;
        };
        for (dom_id, hit_test_data) in &hit_test.hovered_nodes {
            let Some(layout_result) = lw.layout_results.get(dom_id) else {
                continue;
            };
            let node_data_container = layout_result.styled_dom.node_data.as_container();
            let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
            let deepest_node = hit_test_data.regular_hit_test_nodes.iter().max_by_key(|(node_id, _)| {
                let mut depth = 0usize;
                let mut current = Some(**node_id);
                while let Some(nid) = current {
                    depth += 1;
                    current = node_hierarchy.get(nid).and_then(NodeHierarchyItem::parent_id);
                }
                depth
            });
            // The press node wins; the deepest node under the pointer NOW is only the fallback for a drag whose press position could not
            // be hit-tested.
            let start_node = press_target
                .filter(|t| t.dom == *dom_id)
                .and_then(|t| t.node.into_crate_internal())
                .or_else(|| deepest_node.map(|(n, _)| *n));
            let mut current = start_node;
            while let Some(node_id) = current {
                if let Some(node_data) = node_data_container.get(node_id) {
                    let is_draggable = node_data
                        .attributes()
                        .as_ref()
                        .iter()
                        .any(|attr| matches!(attr, azul_core::dom::AttributeType::Draggable(true)));
                    if is_draggable {
                        return DragActivation::Node { dom_id: *dom_id, node_id };
                    }
                }
                current = node_hierarchy.get(node_id).and_then(NodeHierarchyItem::parent_id);
            }
        }
        DragActivation::Window
    }

    /// The part of an event pass that a drag owns, after the callbacks ran: a `DragStart` activates the drag, a `DragEnter` or
    /// `DragLeave` moves the `:drag-over` state, a drag in flight moves what follows the pointer and a `DragEnd` ends it.
    pub(super) fn apply_drag_events(&mut self, events: &[SyntheticEvent]) -> ProcessEventResult {
        let mut result = ProcessEventResult::DoNothing;

        if let Some(start) = events.iter().find(|e| e.event_type == EventType::DragStart) {
            // Classified against the press point, not the pointer now: coalesced motion can go far before it passes the threshold.
            let press_target = self.drag_press_node().or(Some(start.target));
            let window_position = self.window_state.position;
            match self.drag_activation(press_target) {
                DragActivation::Node { dom_id, node_id } => {
                    let manager = &mut self.layout_window.gesture_drag_manager;
                    manager.activate_node_drag(dom_id, node_id, azul_core::drag::DragData::new(), None);
                    result = result.max(self.raise_dragging_state());
                }
                DragActivation::Window => {
                    self.layout_window
                        .gesture_drag_manager
                        .activate_window_drag(window_position, None);
                }
            }
            // The source is kept for the whole gesture: DragStart, Drag and DragEnd go to it wherever the pointer is.
            if let Some(source) = self.drag_press_node() {
                self.layout_window.gesture_drag_manager.set_drag_source_node(source);
            }
        }

        for event in events {
            match event.event_type {
                EventType::DragEnter => {
                    result = result.max(self.set_drag_over(event.target, true));
                    self.note_drop_target(event.target);
                }
                EventType::DragLeave => {
                    result = result.max(self.set_drag_over(event.target, false));
                }
                _ => {}
            }
        }

        // What follows the pointer (the drag image, the dragged node) moves with it.
        if self.layout_window.gesture_drag_manager.is_node_drag_active() {
            result = result.max(self.layout_window.update_drag_visual());
        }

        // A `DragEnd` ends the drag, and so do the Escape key and the loss of the window's focus (the dll's cancel of an active drag).
        let escape = matches!(
            self.window_state.keyboard_state.current_virtual_keycode,
            OptionVirtualKeyCode::Some(VirtualKeyCode::Escape)
        );
        let cancelled = self.layout_window.gesture_drag_manager.is_dragging()
            && events.iter().any(|e| match e.event_type {
                EventType::WindowFocusOut => true,
                EventType::KeyDown => escape,
                _ => false,
            });
        if cancelled || events.iter().any(|e| e.event_type == EventType::DragEnd) {
            result = result.max(self.end_drag());
        }
        result
    }

    /// `:dragging` on the dragged node (the dll's `SystemChange::InitDragVisualState`).
    fn raise_dragging_state(&mut self) -> ProcessEventResult {
        let Some((dom_id, node_id)) = self
            .layout_window
            .gesture_drag_manager
            .get_drag_context()
            .and_then(|ctx| ctx.as_node_drag())
            .map(|d| (d.dom_id, d.node_id))
        else {
            return ProcessEventResult::ShouldReRenderCurrentWindow;
        };
        set_state(&mut self.layout_window, dom_id, node_id, DragState::Dragging, true);
        if recascade_for_a_drag_state(&mut self.layout_window, dom_id, PseudoStateType::Dragging) {
            self.layout_window.regenerate_display_list_for_dom(dom_id);
        }
        ProcessEventResult::ShouldReRenderCurrentWindow
    }

    /// `:drag-over` on a drop target (the dll's `SystemChange::SetDragOverState`).
    fn set_drag_over(&mut self, target: DomNodeId, active: bool) -> ProcessEventResult {
        let Some(node_id) = target.node.into_crate_internal() else {
            return ProcessEventResult::DoNothing;
        };
        if !set_state(&mut self.layout_window, target.dom, node_id, DragState::DragOver, active) {
            return ProcessEventResult::DoNothing;
        }
        if recascade_for_a_drag_state(&mut self.layout_window, target.dom, PseudoStateType::DragOver) {
            self.layout_window.regenerate_display_list_for_dom(target.dom);
        }
        ProcessEventResult::ShouldReRenderCurrentWindow
    }

    /// The drop target of a node drag moves to `target` (the dll's `SystemChange::UpdateDropTarget`).
    fn note_drop_target(&mut self, target: DomNodeId) {
        if let Some(node_drag) = self
            .layout_window
            .gesture_drag_manager
            .get_drag_context_mut()
            .and_then(|ctx| ctx.as_node_drag_mut())
        {
            node_drag.previous_drop_target = node_drag.current_drop_target;
            node_drag.current_drop_target = OptionDomNodeId::Some(target);
        }
    }

    /// Ends the drag: `:dragging` and `:drag-over` go, what followed the pointer is painted where layout put it, and the gesture
    /// manager lets the drag go (the dll's `SystemChange::DeactivateDrag`).
    fn end_drag(&mut self) -> ProcessEventResult {
        let (dragged, over) = match self
            .layout_window
            .gesture_drag_manager
            .get_drag_context()
            .and_then(|ctx| ctx.as_node_drag())
        {
            Some(d) => (
                Some((d.dom_id, d.node_id)),
                match d.current_drop_target {
                    OptionDomNodeId::Some(t) => t.node.into_crate_internal().map(|n| (t.dom, n)),
                    OptionDomNodeId::None => None,
                },
            ),
            None => (None, None),
        };
        if let Some((dom_id, node_id)) = dragged {
            set_state(&mut self.layout_window, dom_id, node_id, DragState::Dragging, false);
        }
        if let Some((dom_id, node_id)) = over {
            set_state(&mut self.layout_window, dom_id, node_id, DragState::DragOver, false);
        }
        if let Some((dom_id, _)) = dragged {
            if recascade_for_a_drag_state(&mut self.layout_window, dom_id, PseudoStateType::Dragging) {
                self.layout_window.regenerate_display_list_for_dom(dom_id);
            }
        }
        if let Some((dom_id, _)) = over {
            if recascade_for_a_drag_state(&mut self.layout_window, dom_id, PseudoStateType::DragOver) {
                self.layout_window.regenerate_display_list_for_dom(dom_id);
            }
        }
        self.layout_window.end_drag_visual();
        let manager = &mut self.layout_window.gesture_drag_manager;
        if manager.is_dragging() {
            manager.end_drag();
        }
        ProcessEventResult::ShouldReRenderCurrentWindow
    }
}

/// The two pseudo-states a drag writes.
#[derive(Clone, Copy)]
enum DragState {
    Dragging,
    DragOver,
}

/// Writes a drag state of a node; whether the node was there.
fn set_state(lw: &mut LayoutWindow, dom_id: DomId, node_id: NodeId, which: DragState, on: bool) -> bool {
    let Some(layout_result) = lw.layout_results.get_mut(&dom_id) else {
        return false;
    };
    let mut styled_nodes = layout_result.styled_dom.styled_nodes.as_container_mut();
    let Some(styled_node) = styled_nodes.get_mut(node_id) else {
        return false;
    };
    match which {
        DragState::Dragging => styled_node.styled_node_state.dragging = on,
        DragState::DragOver => styled_node.styled_node_state.drag_over = on,
    }
    true
}

/// Cascades the sheet again when a drag state changes and a rule has it left of its subject (`left_state_mask`); whether it ran
/// (the dll's `recascade_for_a_drag_state`).
fn recascade_for_a_drag_state(lw: &mut LayoutWindow, dom_id: DomId, state: PseudoStateType) -> bool {
    let Some(layout_result) = lw.layout_results.get_mut(&dom_id) else {
        return false;
    };
    let cache = layout_result.styled_dom.get_css_property_cache();
    // One bit per state, as `azul_core::style::state_bit` numbers them.
    if cache.left_state_mask & (1_u32 << (state as u32)) == 0 {
        return false;
    }
    let css = cache.retained_author_css.clone();
    layout_result.styled_dom.restyle(css);
    true
}
