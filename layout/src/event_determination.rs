//! Unified Event Determination
//!
//! This module provides the single source of truth for what
//! events occurred in a frame. It combines window state changes
//! with events from all managers (scroll, text input, etc.).

use std::collections::BTreeSet;

use azul_core::{
    dom::{DomId, DomNodeId},
    events::{
        deduplicate_synthetic_events, EventData, EventProvider, EventSource, EventType,
        KeyModifiers, KeyboardEventData, MouseButton, MouseEventData, ScrollDeltaMode,
        ScrollEventData, SyntheticEvent, WindowEventData,
    },
    geom::{LogicalPosition, LogicalRect},
    id::NodeId,
    styled_dom::NodeHierarchyItemId,
    task::{Instant, SystemTick},
    window::{CursorPosition, VirtualKeyCode, WindowPosition},
};

use crate::window_state::FullWindowState;

/// Unified event determination from all sources.
///
/// This is the **single source of truth** for what events occurred in a frame.
///
/// It combines:
///
/// 1. Window state changes (resize, move, theme, etc.)
/// 2. Manager-reported events (scroll, text input, focus, hover)
/// 3. Deduplicates by node + event type
///
/// ## Architecture
///
/// ```text
/// Platform Input
///     ↓
/// Update Window State + Managers (record_sample, record_input, etc.)
///     ↓
/// determine_events_from_managers() ← Query all managers (immutable)
///     ↓
/// Vec<SyntheticEvent> (deduplicated)
///     ↓
/// dispatch_events() ← Route to callbacks
///     ↓
/// Invoke callbacks
/// ```
///
/// ## Arguments
///
/// All arguments are **immutable** references - no state is modified here.
/// State changes happen earlier via `record_sample()`, `record_input()`, etc.
///
/// - `current_state` - Current window state (after platform updates)
/// - `previous_state` - Window state from previous frame
/// - `managers` - All managers that can provide events
/// - `timestamp` - Current time for event timestamps
///
/// ## Returns
///
/// - Vector of `SyntheticEvents`, deduplicated and ready for dispatch.
// Instant is a ref-counted FFI clock handle threaded through the event loop by value.
#[allow(clippy::needless_pass_by_value)]
pub fn determine_events_from_managers(
    current_state: &FullWindowState,
    previous_state: &FullWindowState,
    managers: &[&dyn EventProvider],
    timestamp: Instant,
) -> Vec<SyntheticEvent> {
    let mut events = Vec::new();

    // 1. Detect window state changes (simple diffing)
    events.extend(detect_window_state_events(
        current_state,
        previous_state,
        timestamp.clone(),
    ));

    // 2. Query all managers for their pending events
    for manager in managers {
        events.extend(manager.get_pending_events(timestamp.clone()));
    }

    // 3. Deduplicate by (node, event_type)
    deduplicate_synthetic_events(events)
}

/// Detect window-level events by comparing states.
///
/// This is a simple sub-function that only handles window-level changes:
///
/// - Window resized
/// - Window moved
/// - Theme changed
/// - Mouse entered/left window
/// - Window focus changed
///
/// Node-level events (hover, focus, scroll, text) come from managers.
#[allow(clippy::cast_precision_loss)] // bounded graphics/coord/counter/fixed-point cast
fn detect_window_state_events(
    current: &FullWindowState,
    previous: &FullWindowState,
    timestamp: Instant,
) -> Vec<SyntheticEvent> {
    let mut events = Vec::new();

    // Window resized
    if current.size != previous.size {
        events.push(SyntheticEvent::new(
            EventType::WindowResize,
            EventSource::User,
            DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            },
            timestamp.clone(),
            EventData::Window(WindowEventData {
                size: Some(LogicalRect {
                    origin: LogicalPosition { x: 0.0, y: 0.0 },
                    size: current.size.dimensions,
                }),
                position: None,
            }),
        ));
    }

    // Window moved
    if current.position != previous.position {
        let position = match current.position {
            WindowPosition::Initialized(phys_pos)
            | WindowPosition::RelativeToParentWindow(phys_pos) => Some(LogicalPosition {
                x: phys_pos.x as f32,
                y: phys_pos.y as f32,
            }),
            WindowPosition::Uninitialized => None,
        };

        if let Some(pos) = position {
            events.push(SyntheticEvent::new(
                EventType::WindowMove,
                EventSource::User,
                DomNodeId {
                    dom: DomId { inner: 0 },
                    node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
                },
                timestamp.clone(),
                EventData::Window(WindowEventData {
                    size: None,
                    position: Some(pos),
                }),
            ));
        }
    }

    // Theme changed
    if current.mode != previous.mode {
        events.push(SyntheticEvent::new(
            EventType::ThemeChange,
            EventSource::User,
            DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            },
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Mouse entered window
    let prev_mouse_in_window = matches!(
        previous.mouse_state.cursor_position,
        CursorPosition::InWindow(_)
    );
    let curr_mouse_in_window = matches!(
        current.mouse_state.cursor_position,
        CursorPosition::InWindow(_)
    );

    if curr_mouse_in_window && !prev_mouse_in_window {
        events.push(SyntheticEvent::new(
            EventType::MouseEnter,
            EventSource::User,
            DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            },
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Mouse left window
    if !curr_mouse_in_window && prev_mouse_in_window {
        events.push(SyntheticEvent::new(
            EventType::MouseLeave,
            EventSource::User,
            DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            },
            timestamp,
            EventData::None,
        ));
    }

    events
}

/// Get all hovered node IDs from the hover manager for a given frame.
///
/// `frame_index` 0 = current frame, 1 = previous frame, etc.
/// Returns a `BTreeSet` of all `NodeIds` that are hovered (the full hover chain).
fn get_all_hovered_nodes(
    hover_manager: &crate::managers::hover::HoverManager,
    frame_index: usize,
) -> BTreeSet<(DomId, NodeId)> {
    use crate::managers::hover::InputPointId;
    // MWA-C-hover: walk EVERY hit DOM, not just DomId 0 — the old
    // root-DOM-only read meant MouseEnter/MouseLeave never fired for nodes
    // inside VirtualView / iframe child DOMs.
    hover_manager
        .get_frame(&InputPointId::Mouse, frame_index)
        .map_or_default(|ht| {
            ht.hovered_nodes
                .iter()
                .flat_map(|(dom_id, hit)| {
                    hit.regular_hit_test_nodes
                        .keys()
                        .map(move |node_id| (*dom_id, *node_id))
                })
                .collect()
        })
}

/// Comprehensive event determination including mouse, keyboard, and gesture events.
///
/// This is the primary event determination function.
/// It generates `SyntheticEvents` for all event types including:
///
/// - Mouse button events (down/up for left/right/middle)
/// - Mouse movement (`MouseOver`)
/// - Keyboard events (VirtualKeyDown/Up)
/// - Window state changes (resize, move, theme, focus)
/// - Gesture events (`DragStart`, Drag, `DragEnd`, `DoubleClick`, `LongPress`, Swipe, Pinch,
///   Rotate, Pen)
/// - File drop events (`HoveredFile`, `DroppedFile`)
///
/// ## Arguments
///
/// * `current_state` - Current window state
/// * `previous_state` - Previous window state
/// * `hover_manager` - For hover/mouse enter/leave detection
/// * `focus_manager` - For focus event detection
/// * `file_drop_manager` - For file drop detection
/// * `gesture_manager` - Optional gesture detection
/// * `managers` - Additional managers (scroll, text, etc.) that implement `EventProvider`
/// * `timestamp` - Current time
///
/// ## Returns
///
/// - Deduplicated vector of `SyntheticEvents` ready for dispatch
#[allow(clippy::cast_precision_loss)]
// bounded graphics/coord/counter/fixed-point cast
// Instant is a ref-counted FFI clock handle threaded through the event loop by value.
#[allow(clippy::needless_pass_by_value)]
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// `EventProvider` for the window's pending STRUCTURAL edit (C11): emits one
/// `EventType::DocumentEdit` targeted at the changeset's node, once per
/// changeset id. Constructed per pass by
/// `LayoutWindow::document_edit_event_provider`; the dispatcher marks the
/// notification delivered after determination, so subsequent passes stay
/// silent while the same edit is pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentEditEventProvider {
    /// (changeset target node, changeset id), if an edit is pending.
    pub pending: Option<(DomNodeId, u64)>,
    /// True once this changeset's notification has been delivered.
    pub already_notified: bool,
}

impl EventProvider for DocumentEditEventProvider {
    fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
        match self.pending {
            Some((target, id)) if !self.already_notified => vec![SyntheticEvent::new(
                EventType::DocumentEdit,
                EventSource::User,
                target,
                timestamp,
                EventData::DocumentEdit(azul_core::events::DocumentEditEventData {
                    changeset_id: id,
                }),
            )],
            _ => Vec::new(),
        }
    }
}

/// Whether the system's style changed since the last pass: raised when the window adopts a style
/// that differs from the one it had (`LayoutWindow::set_system_style`), delivered ONCE as
/// `EventType::SystemStyleChange` on the root, cleared by the dispatcher after determination.
///
/// Not a window-state field: the style is the system's, and the diff of two window states cannot see
/// it (the light / dark mode alone is `ThemeChange`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SystemStyleNotice {
    pending: bool,
}

impl SystemStyleNotice {
    /// The style changed: the next pass says so.
    pub const fn raise(&mut self) {
        self.pending = true;
    }

    /// The pass has collected the event.
    pub const fn clear_pending_event(&mut self) {
        self.pending = false;
    }

    /// An event is waiting for the next pass.
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        self.pending
    }
}

impl EventProvider for SystemStyleNotice {
    fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
        if !self.pending {
            return Vec::new();
        }
        vec![SyntheticEvent::new(
            EventType::SystemStyleChange,
            EventSource::User,
            DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            },
            timestamp,
            EventData::None,
        )]
    }
}

/// The button, click, context-menu and movement events of ONE pointer seat,
/// derived from its state delta.
///
/// Shared between the primary seat (`FullWindowState::mouse_state`) and every
/// additional one in `pointer_seats` (9b-ii), so a second cursor gets exactly
/// the semantics the first has - the same press-target rule for Click, the
/// same `ContextMenu` on right release - rather than a reduced copy that drifts.
/// `target` is the node under THIS seat's cursor; `input_id` is the hover
/// history that produced it and is what the click rule reads.
#[allow(clippy::too_many_arguments)]
fn pointer_seat_events(
    seat_id: u64,
    current: &azul_core::window::MouseState,
    previous: &azul_core::window::MouseState,
    target: DomNodeId,
    hover_manager: &crate::managers::hover::HoverManager,
    input_id: &crate::managers::hover::InputPointId,
    modifiers: KeyModifiers,
    timestamp: &Instant,
    gesture_manager: Option<&crate::managers::gesture::GestureAndDragManager>,
    events: &mut Vec<SyntheticEvent>,
) {
    let cursor_pos = current
        .cursor_position
        .get_position()
        .unwrap_or(LogicalPosition { x: 0.0, y: 0.0 });
    let buttons: u8 = u8::from(current.left_down)
        | (if current.right_down { 2 } else { 0 })
        | (if current.middle_down { 4 } else { 0 });
    let make_mouse_data = |button: MouseButton| -> EventData {
        EventData::Mouse(MouseEventData {
            position: cursor_pos,
            button,
            buttons,
            modifiers,
            source: current.pointer_source,
            device_id: current.pointer_device_id,
            seat_id,
        })
    };

    // ------------------------------------------------------------------
    // Buttons (with proper EventData::Mouse and per-button types)
    // ------------------------------------------------------------------
    for (curr_down, prev_down, button) in [
        (current.left_down, previous.left_down, MouseButton::Left),
        (current.right_down, previous.right_down, MouseButton::Right),
        (
            current.middle_down,
            previous.middle_down,
            MouseButton::Middle,
        ),
        // The thumb pair. `MouseButton::Other(n)` and the shell routing for it
        // have both existed; what was missing was any state to diff, so a
        // press could never become an event.
        (
            current.back_down(),
            previous.back_down(),
            MouseButton::Other(azul_core::events::MOUSE_BUTTON_BACK),
        ),
        (
            current.forward_down(),
            previous.forward_down(),
            MouseButton::Other(azul_core::events::MOUSE_BUTTON_FORWARD),
        ),
    ] {
        if curr_down && !prev_down {
            events.push(SyntheticEvent::new(
                EventType::MouseDown,
                EventSource::User,
                target,
                timestamp.clone(),
                make_mouse_data(button),
            ));
        }
        if !curr_down && prev_down {
            events.push(SyntheticEvent::new(
                EventType::MouseUp,
                EventSource::User,
                target,
                timestamp.clone(),
                make_mouse_data(button),
            ));
            // A right-button release is also a context-menu request. Emitting
            // it here rather than in each shell means the three spellings of
            // "open the context menu" - this, the Menu/Apps key and Shift+F10,
            // and the accessibility `ShowContextMenu` action - converge on one
            // event type instead of three per-platform paths.
            //
            // `event_type_to_filters` routes `ContextMenu` to the
            // `RightMouseDown` filter, so this reaches the handler an app
            // already registered for right-click without needing a filter
            // variant of its own.
            if button == MouseButton::Right {
                events.push(SyntheticEvent::new(
                    EventType::ContextMenu,
                    EventSource::User,
                    target,
                    timestamp.clone(),
                    make_mouse_data(button),
                ));
            }
        }
    }

    // ------------------------------------------------------------------
    // Click synthesis: a left release on the node the press landed on.
    // ------------------------------------------------------------------
    // This used to compare the PREVIOUS hover node against the current one, as
    // a stand-in for "same node as the press" - the comment said so, and the
    // tests were already named after the real rule. The proxy only holds when
    // the hover manager happened to push a hit test for the press as well as
    // the move, which a backend is under no obligation to do: the headless
    // backend pushes one only on MouseMove, so `previous_hover` stayed `None`
    // across the press and the release, the comparison never matched, and
    // NO Click was ever emitted. Every widget keyed on `HoverEventFilter::Click`
    // - the ribbon tab headers among them - was therefore dead there.
    //
    // `press_target` is the real thing and already existed:
    // `apply_press_target_capture` records it on MouseDown and removes it on
    // MouseUp, both AFTER this function runs, so during the release pass the
    // press is still on file. Per seat, so a second cursor's release cannot
    // complete a click the first cursor started.
    if !current.left_down && previous.left_down {
        let pressed_on = hover_manager.press_target_for(seat_id, MouseButton::Left);
        let released_on = hover_manager.hover_node_full_for(input_id);
        if pressed_on.is_some() && pressed_on == released_on {
            events.push(SyntheticEvent::new(
                EventType::Click,
                EventSource::User,
                target,
                timestamp.clone(),
                make_mouse_data(MouseButton::Left),
            ));
        }
    }

    // ------------------------------------------------------------------
    // Movement
    // ------------------------------------------------------------------
    let current_in_window = matches!(current.cursor_position, CursorPosition::InWindow(_));
    if current_in_window {
        let current_pos = current.cursor_position.get_position();
        let previous_pos = previous.cursor_position.get_position();

        // MouseMove fires on ANY mouse movement, targeted at the hovered
        // node. This emitter is UNCHANGED in behaviour and RENAMED: it used to
        // push `MouseOver`, which is `mousemove` semantics under the
        // `mouseover` name. W3C `mouseover` fires on ENTRY and is emitted from
        // the hover-chain diff, next to its non-bubbling twin `MouseEnter`.
        if current_pos != previous_pos {
            events.push(SyntheticEvent::new(
                EventType::MouseMove,
                EventSource::User,
                target,
                timestamp.clone(),
                make_mouse_data(MouseButton::Left), // movement doesn't care about button
            ));
        }
    }
    // GESTURES OF A SECOND SEAT (9b-ii-b-i): drag, double-click and long
    // press from that seat's OWN sessions. The primary's come from the
    // window-level block, which also owns node / window / text drags; a
    // seat's drag is the plain event family on the node it pressed, with the
    // edges computed from its samples (no latch to keep in sync).
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        if let Some(manager) = gesture_manager {
            let press_source = hover_manager
                .press_target_for(seat_id, MouseButton::Left)
                .unwrap_or(target);
            let release_edge = !current.left_down && previous.left_down;
            let moved =
                current.cursor_position.get_position() != previous.cursor_position.get_position();
            if manager.seat_drag_started_now(seat_id) {
                events.push(SyntheticEvent::new(
                    EventType::DragStart,
                    EventSource::User,
                    press_source,
                    timestamp.clone(),
                    make_mouse_data(MouseButton::Left),
                ));
            } else if current.left_down && moved && manager.seat_drag_active(seat_id) {
                events.push(SyntheticEvent::new(
                    EventType::Drag,
                    EventSource::User,
                    press_source,
                    timestamp.clone(),
                    make_mouse_data(MouseButton::Left),
                ));
            }
            if release_edge && manager.seat_drag_just_ended(seat_id) {
                events.push(SyntheticEvent::new(
                    EventType::DragEnd,
                    EventSource::User,
                    press_source,
                    timestamp.clone(),
                    make_mouse_data(MouseButton::Left),
                ));
            }
            if release_edge && manager.detect_double_click_for(seat_id) {
                events.push(SyntheticEvent::new(
                    EventType::DoubleClick,
                    EventSource::User,
                    target,
                    timestamp.clone(),
                    make_mouse_data(MouseButton::Left),
                ));
            }
            if let Some(long_press) = manager.detect_long_press_for(seat_id) {
                if !long_press.callback_invoked {
                    events.push(SyntheticEvent::new(
                        EventType::LongPress,
                        EventSource::User,
                        target,
                        timestamp.clone(),
                        make_mouse_data(MouseButton::Left),
                    ));
                }
            }
        }
    }
}

/// The key-event diff of ONE non-primary keyboard seat (9b-ii-a-i):
/// `ModifiersChanged`, `KeyDown` (+ the context-menu key), `KeyUp`, every
/// one carrying the seat in its `KeyboardEventData`.
fn keyboard_seat_events(
    seat_id: u64,
    current: &azul_core::window::KeyboardState,
    previous: &azul_core::window::KeyboardState,
    focus_target: DomNodeId,
    root_node: DomNodeId,
    timestamp: &Instant,
    events: &mut Vec<SyntheticEvent>,
) {
    let modifiers = KeyModifiers {
        shift: current.shift_down(),
        ctrl: current.ctrl_down(),
        alt: current.alt_down(),
        meta: current.super_down(),
    };
    let current_key = current.current_virtual_keycode.into_option();
    let previous_key = previous.current_virtual_keycode.into_option();
    if current.modifiers != previous.modifiers || current.locks != previous.locks {
        events.push(SyntheticEvent::new(
            EventType::ModifiersChanged,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::Keyboard(KeyboardEventData {
                modifiers: current.modifiers,
                seat_id,
                ..Default::default()
            }),
        ));
    }
    if current_key.is_some() && current_key != previous_key {
        events.push(SyntheticEvent::new(
            EventType::KeyDown,
            EventSource::User,
            focus_target,
            timestamp.clone(),
            EventData::Keyboard(KeyboardEventData {
                key_code: current_key.map_or(0, |k| k as u32),
                modifiers,
                repeat: current.is_repeat,
                seat_id,
                ..Default::default()
            }),
        ));
        let is_menu_key = current_key == Some(VirtualKeyCode::Apps);
        let is_shift_f10 = current_key == Some(VirtualKeyCode::F10) && modifiers.shift;
        if is_menu_key || is_shift_f10 {
            events.push(SyntheticEvent::new(
                EventType::ContextMenu,
                EventSource::User,
                focus_target,
                timestamp.clone(),
                EventData::None,
            ));
        }
    }
    if previous_key.is_some() && current_key.is_none() {
        events.push(SyntheticEvent::new(
            EventType::KeyUp,
            EventSource::User,
            focus_target,
            timestamp.clone(),
            EventData::Keyboard(KeyboardEventData {
                key_code: previous_key.map_or(0, |k| k as u32),
                modifiers,
                seat_id,
                ..Default::default()
            }),
        ));
    }
}

pub fn determine_all_events(
    current_state: &FullWindowState,
    previous_state: &FullWindowState,
    hover_manager: &crate::managers::hover::HoverManager,
    focus_manager: &crate::managers::focus_cursor::FocusManager,
    file_drop_manager: &crate::managers::file_drop::FileDropManager,
    gesture_manager: Option<&crate::managers::gesture::GestureAndDragManager>,
    managers: &[&dyn EventProvider],
    wheel_delta: Option<LogicalPosition>,
    wheel_seat: u64,
    timestamp: Instant,
) -> Vec<SyntheticEvent> {
    let mut events = Vec::new();

    // Get root node for window-level events
    let root_node = DomNodeId {
        dom: DomId { inner: 0 },
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
    };

    // Helper: get cursor position
    let cursor_pos = current_state
        .mouse_state
        .cursor_position
        .get_position()
        .unwrap_or(LogicalPosition { x: 0.0, y: 0.0 });

    // Helper: build key modifiers from keyboard state
    let modifiers = KeyModifiers {
        shift: current_state.keyboard_state.shift_down(),
        ctrl: current_state.keyboard_state.ctrl_down(),
        alt: current_state.keyboard_state.alt_down(),
        meta: current_state.keyboard_state.super_down(),
    };

    // Helper: compute mouse buttons bitmask
    let buttons: u8 = u8::from(current_state.mouse_state.left_down)
        | (if current_state.mouse_state.right_down {
            2
        } else {
            0
        })
        | (if current_state.mouse_state.middle_down {
            4
        } else {
            0
        });

    // Helper: get deepest hovered node as the event target for mouse events.
    // Multi-DOM aware: targets VirtualView / iframe child DOMs (higher DomId,
    // composited on top) when the cursor is over them, not just the root DOM.
    // For single-DOM apps only DomId 0 is ever hit, so this is unchanged.
    let mouse_target = hover_manager.current_hover_node_full().unwrap_or(root_node);

    // Helper: build MouseEventData for a specific button
    let make_mouse_data = |button: MouseButton| -> EventData {
        EventData::Mouse(MouseEventData {
            position: cursor_pos,
            button,
            buttons,
            modifiers,
            // Provenance from the PRIMARY seat's state (9b-ii): `device_id`
            // used to be left at the default 0 on every real event, so the
            // field that was appended to answer "which mouse" answered
            // nothing.
            source: current_state.mouse_state.pointer_source,
            device_id: current_state.mouse_state.pointer_device_id,
            seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
        })
    };

    // ========================================================================
    // Pointer seats: buttons, click, context menu, movement
    // ========================================================================
    //
    // `current_mouse_down` / `previous_mouse_down` describe the PRIMARY seat
    // and feed the drag/gesture derivation further down, which is primary-only
    // (see the seat loop below for why).
    let current_mouse_down = current_state.mouse_state.mouse_down();
    let previous_mouse_down = previous_state.mouse_state.mouse_down();
    // Read by the hover-chain diff (MouseEnter / MouseLeave) further down,
    // which is primary-only like the gestures.
    let current_in_window = matches!(
        current_state.mouse_state.cursor_position,
        CursorPosition::InWindow(_)
    );
    let previous_in_window = matches!(
        previous_state.mouse_state.cursor_position,
        CursorPosition::InWindow(_)
    );

    pointer_seat_events(
        azul_core::window::PRIMARY_POINTER_SEAT,
        &current_state.mouse_state,
        &previous_state.mouse_state,
        mouse_target,
        hover_manager,
        &crate::managers::hover::InputPointId::Mouse,
        modifiers,
        &timestamp,
        gesture_manager,
        &mut events,
    );

    // ADDITIONAL SEATS (9b-ii). Each is diffed against ITS OWN previous entry
    // and targeted through its own hover history, so a second cursor's press
    // lands on the node under the second cursor. A seat that has just
    // appeared diffs against a default state, so its first press is a
    // MouseDown and not a silently absorbed baseline; a seat that vanished
    // diffs the other way round, releasing whatever it still held.
    //
    // Drag, double-click, long-press, pen and the wheel stay PRIMARY-ONLY:
    // `GestureAndDragManager` tracks one pointer and is fed by the shells from
    // the primary cursor, so running its detection against a second seat's
    // positions would report the first cursor's gesture on the second one's
    // node. That is 9b-ii-b, and is logged rather than approximated here.
    {
        let default_seat = azul_core::window::MouseState::default();
        for seat in current_state.pointer_seats.as_ref() {
            let input_id = crate::managers::hover::InputPointId::for_seat(seat.seat_id);
            let target = hover_manager
                .hover_node_full_for(&input_id)
                .unwrap_or(root_node);
            let previous = previous_state
                .pointer_seat(seat.seat_id)
                .unwrap_or(&default_seat);
            pointer_seat_events(
                seat.seat_id,
                &seat.state,
                previous,
                target,
                hover_manager,
                &input_id,
                modifiers,
                &timestamp,
                gesture_manager,
                &mut events,
            );
        }
        for gone in previous_state.pointer_seats.as_ref() {
            if current_state.pointer_seat(gone.seat_id).is_some() {
                continue;
            }
            let input_id = crate::managers::hover::InputPointId::for_seat(gone.seat_id);
            let target = hover_manager
                .hover_node_full_for(&input_id)
                .unwrap_or(root_node);
            pointer_seat_events(
                gone.seat_id,
                &default_seat,
                &gone.state,
                target,
                hover_manager,
                &input_id,
                modifiers,
                &timestamp,
                gesture_manager,
                &mut events,
            );
        }
    }

    // ========================================================================
    // Touch Events  (TouchStart / TouchMove / TouchEnd)
    // ========================================================================
    //
    // `FullWindowState::touch_state` is what EVERY platform backend writes on a
    // touch — X11 `XI_TouchBegin/Update/End`, `wl_touch`, `WM_TOUCH`, UIKit,
    // Android `MotionEvent` — and NOTHING read it. `EventType::TouchStart` and
    // friends existed, `HoverEventFilter::TouchStart` was bound to real
    // handlers by the slider, split-pane and map widgets, and not one of them
    // could fire on any platform: the touch half of the event surface was
    // WRITE-ONLY. It is also why the headless E2E touch ops answered `ok` while
    // determining nothing at all.
    //
    // Targeting: a finger is a pointer of its own, so the target is the node
    // under THAT point (`HoverManager` keyed by `InputPointId::Touch(id)`) when
    // the host published a hit test for it, falling back to the mouse target —
    // the same fallback the pen path uses.
    //
    // `TouchCancel` is deliberately NOT derived here: `TouchState` carries no
    // cancel channel (a cancelled point and a lifted point are the same state
    // delta), so guessing one would put a fabricated event on the same footing
    // as a real one. The debug op refuses by name instead.
    //
    // KNOWN LIMIT: `deduplicate_synthetic_events` coalesces by (target,
    // event_type), so two fingers landing on the SAME node produce one
    // `TouchStart`, not two. That is pre-existing engine policy (it collapses
    // two simultaneous MouseDowns the same way) and is left alone here; a
    // multi-touch test must give each finger its own target, or read the
    // per-finger state off `GestureAndDragManager`, which does track sessions
    // individually.
    {
        use azul_core::events::TouchEventData;

        use crate::managers::hover::InputPointId;

        let previous_points = previous_state.touch_state.touch_points.as_ref();
        let current_points = current_state.touch_state.touch_points.as_ref();

        if !previous_points.is_empty() || !current_points.is_empty() {
            // A contact is (seat, id) (9b-ii-a-i-c): two seats' finger 0 are
            // two contacts, and the hover key is namespaced the same way.
            let target_of = |p: &azul_core::window::TouchPoint| {
                hover_manager
                    .hover_node_full_for(&InputPointId::Touch(azul_core::window::touch_point_key(
                        p.seat_id, p.id,
                    )))
                    .unwrap_or(mouse_target)
            };
            let same = |a: &azul_core::window::TouchPoint, b: &azul_core::window::TouchPoint| {
                a.seat_id == b.seat_id && a.id == b.id
            };
            let touch_data = |p: &azul_core::window::TouchPoint| {
                EventData::Touch(TouchEventData {
                    id: p.id,
                    position: p.position,
                    force: p.force,
                    seat_id: p.seat_id,
                })
            };

            for point in current_points {
                match previous_points.iter().find(|q| same(q, point)) {
                    None => events.push(SyntheticEvent::new(
                        EventType::TouchStart,
                        EventSource::User,
                        target_of(point),
                        timestamp.clone(),
                        touch_data(point),
                    )),
                    Some(before) if before.position != point.position => {
                        events.push(SyntheticEvent::new(
                            EventType::TouchMove,
                            EventSource::User,
                            target_of(point),
                            timestamp.clone(),
                            touch_data(point),
                        ));
                    }
                    Some(_) => {}
                }
            }
            for point in previous_points {
                if !current_points.iter().any(|p| same(p, point)) {
                    events.push(SyntheticEvent::new(
                        EventType::TouchEnd,
                        EventSource::User,
                        target_of(point),
                        timestamp.clone(),
                        touch_data(point),
                    ));
                }
            }
        }
    }

    // ========================================================================
    // Wheel / trackpad scroll  →  Scroll event on the hovered node
    // ========================================================================
    // The platform recorded a wheel delta this pass. The scroll-physics path
    // handles scroll *containers*; here we additionally fire a W3C-style Scroll
    // event at the hovered node so widgets that treat the wheel specially (the
    // map zooms) get a `HoverEventFilter::Scroll` callback. The delta itself is
    // read back by the callback via `CallbackInfo::get_scroll_delta`.
    if let Some(delta) = wheel_delta {
        if delta.x != 0.0 || delta.y != 0.0 {
            // The node under the seat that TURNED the wheel (9b-ii-b): a
            // second cursor's scroll must not zoom the map under the first.
            let wheel_target = if wheel_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                mouse_target
            } else {
                hover_manager
                    .hover_node_full_for(&crate::managers::hover::InputPointId::for_seat(
                        wheel_seat,
                    ))
                    .unwrap_or(root_node)
            };
            events.push(SyntheticEvent::new(
                EventType::Scroll,
                EventSource::User,
                wheel_target,
                timestamp.clone(),
                EventData::Scroll(ScrollEventData {
                    delta,
                    delta_mode: ScrollDeltaMode::Pixel,
                    seat_id: wheel_seat,
                }),
            ));
        }
    }

    // ========================================================================
    // Per-Node MouseEnter/MouseLeave (W3C compliant)
    // ========================================================================
    // Compare FULL hover chains between current and previous frames.
    // Nodes that gained hover get MouseEnter, nodes that lost hover get MouseLeave.
    //
    // ONCE per hit test: the two frames are a delta, and they stay the two
    // newest frames until the pointer's next hit test. A pass that runs
    // without one (a key, a window event, the re-run after a callback
    // rebuilt the DOM) found the same two frames and sent the same enter /
    // leave / over / out again (`HoverManager::hover_change_pending`).
    if hover_manager.hover_change_pending(&crate::managers::hover::InputPointId::Mouse) {
        let current_hovered = get_all_hovered_nodes(hover_manager, 0);
        let previous_hovered = get_all_hovered_nodes(hover_manager, 1);

        // Nodes that lost hover -> MouseLeave, and its bubbling twin
        // MouseOut.
        //
        // W3C keeps these separate on purpose: `mouseleave` fires only on the
        // node the pointer actually left, while `mouseout` also reaches that
        // node's ancestors. `HoverEventFilter::MouseOut` has existed (with a
        // matching arm in `matches_hover_filter` and a planning arm naming
        // it) with nothing ever constructing `EventType::MouseOut`, so an app
        // that subscribed to it waited forever. Emitting both from the same
        // place keeps them from drifting apart; propagation does the rest,
        // since the dispatcher already walks Target then Bubble.
        for (dom_id, node_id) in previous_hovered.difference(&current_hovered) {
            let target = DomNodeId {
                dom: *dom_id,
                node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
            };
            events.push(SyntheticEvent::new(
                EventType::MouseLeave,
                EventSource::User,
                target,
                timestamp.clone(),
                EventData::None,
            ));
        }
        // MouseOut / MouseOver go to the TOPMOST node only, once, when it
        // changes (UI Events s4.3.3: "mouseover ... when a pointing device is
        // moved onto the boundaries of an element", dispatched to the hit
        // target, and they bubble). One per node of the chain that changed,
        // each bubbling, told an ancestor the same entry once per node below
        // it: entering a label inside a VirtualView was six MouseOvers at the
        // map around the view, and a page whose nodes were rebuilt under a
        // still pointer sent them again.
        let previous_top = hover_manager.previous_hover_node_full();
        let current_top = hover_manager.current_hover_node_full();
        if previous_top != current_top {
            if let Some(out) = previous_top {
                events.push(SyntheticEvent::new(
                    EventType::MouseOut,
                    EventSource::User,
                    out,
                    timestamp.clone(),
                    EventData::None,
                ));
            }
        }

        // Nodes that gained hover -> MouseEnter, and its bubbling twin
        // MouseOver.
        //
        // The mirror of the loss branch above. W3C defines these as two
        // PAIRS - enter/leave do not bubble, over/out do - and the gain side
        // was missing its bubbling half entirely, because `MouseOver` was
        // being spent on movement instead. An app that subscribed to
        // `MouseOver` on an ancestor to catch the pointer entering any of its
        // children got a firehose of movement events instead of one entry.
        for (dom_id, node_id) in current_hovered.difference(&previous_hovered) {
            let target = DomNodeId {
                dom: *dom_id,
                node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
            };
            events.push(SyntheticEvent::new(
                EventType::MouseEnter,
                EventSource::User,
                target,
                timestamp.clone(),
                EventData::None,
            ));
        }
        if previous_top != current_top {
            if let Some(over) = current_top {
                events.push(SyntheticEvent::new(
                    EventType::MouseOver,
                    EventSource::User,
                    over,
                    timestamp.clone(),
                    EventData::None,
                ));
            }
        }
    }

    // Window-level mouse enter/leave (cursor enters/exits OS window)
    if current_in_window && !previous_in_window {
        events.push(SyntheticEvent::new(
            EventType::MouseEnter,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }
    if !current_in_window && previous_in_window {
        events.push(SyntheticEvent::new(
            EventType::MouseLeave,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Keyboard Events
    // W3C: Keyboard events target the focused element, falling back to root

    let focus_target = focus_manager
        .get_focused_node()
        .copied()
        .unwrap_or(root_node);

    let current_key = current_state
        .keyboard_state
        .current_virtual_keycode
        .into_option();
    let previous_key = previous_state
        .keyboard_state
        .current_virtual_keycode
        .into_option();

    // ModifiersChanged: the resolved modifier + lock state, whenever either
    // moves. Diffed against the previous frame rather than derived from the
    // key events, because the key events cannot answer it: a modifier
    // released while another window had focus produces no KeyUp here, and a
    // lock is a toggle that no key event describes at all.
    if current_state.keyboard_state.modifiers != previous_state.keyboard_state.modifiers
        || current_state.keyboard_state.locks != previous_state.keyboard_state.locks
    {
        events.push(SyntheticEvent::new(
            EventType::ModifiersChanged,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::Keyboard(KeyboardEventData {
                key_code: 0,
                char_code: None,
                modifiers: current_state.keyboard_state.modifiers,
                repeat: false,
                ..Default::default()
            }),
        ));
    }

    // KeyDown: Fires when a new key is pressed
    // Case 1: New key pressed (current != previous)
    // Case 2: Same key pressed again after release (current.is_some() && previous.is_none())
    let keyboard_data = EventData::Keyboard(KeyboardEventData {
        key_code: current_key.map_or(0, |k| k as u32),
        char_code: None, // Character is available from the keyboard state
        modifiers,
        // Whether the platform said this press is an AUTO-REPEAT. Hardcoded
        // `false` until now, so a text field and a jump button could not tell
        // a held key from a fresh press however carefully the backend had
        // determined it — the fact reached `KeyboardState` and stopped one
        // assignment short of the event an app actually reads.
        repeat: current_state.keyboard_state.is_repeat,
        ..Default::default()
    });

    if current_key.is_some() && (current_key != previous_key || previous_key.is_none()) {
        events.push(SyntheticEvent::new(
            EventType::KeyDown,
            EventSource::User,
            focus_target,
            timestamp.clone(),
            keyboard_data,
        ));

        // The keyboard spellings of "open the context menu": the dedicated
        // Menu/Apps key, and Shift+F10 for keyboards without one. Both target
        // the FOCUSED node, not the hovered one — that is the whole point of
        // the keyboard path, and it is what a screen-reader or keyboard-only
        // user relies on to reach a context menu at all.
        let is_menu_key = current_key == Some(VirtualKeyCode::Apps);
        let is_shift_f10 = current_key == Some(VirtualKeyCode::F10) && modifiers.shift;
        if is_menu_key || is_shift_f10 {
            events.push(SyntheticEvent::new(
                EventType::ContextMenu,
                EventSource::User,
                focus_target,
                timestamp.clone(),
                EventData::None,
            ));
        }
    }
    let key_up_data = EventData::Keyboard(KeyboardEventData {
        key_code: previous_key.map_or(0, |k| k as u32),
        char_code: None,
        modifiers,
        // A RELEASE is never a repeat, whatever the state says — the backends
        // clear the flag on key-up, and this does not depend on their doing so.
        repeat: false,
        ..Default::default()
    });

    if previous_key.is_some() && current_key.is_none() {
        events.push(SyntheticEvent::new(
            EventType::KeyUp,
            EventSource::User,
            focus_target,
            timestamp.clone(),
            key_up_data,
        ));
    }

    // KEYBOARDS OF THE OTHER SEATS (9b-ii-a-i): the same modifiers / key
    // down / key up diff over each seat's own keyboard, stamped with the
    // seat, at THAT SEAT'S focused node (9b-ii-a-i-d) - the root when it
    // focuses nothing. A seat that vanished with a key down releases it.
    {
        let empty = azul_core::window::KeyboardState::default();
        let mut seen: Vec<u64> = Vec::new();
        for seat in current_state.keyboard_seats.as_ref() {
            seen.push(seat.seat_id);
            let previous = previous_state.keyboard_seat(seat.seat_id).unwrap_or(&empty);
            keyboard_seat_events(
                seat.seat_id,
                &seat.state,
                previous,
                focus_manager
                    .focused_node_for(seat.seat_id)
                    .unwrap_or(root_node),
                root_node,
                &timestamp,
                &mut events,
            );
        }
        for gone in previous_state.keyboard_seats.as_ref() {
            if seen.contains(&gone.seat_id) {
                continue;
            }
            keyboard_seat_events(
                gone.seat_id,
                &empty,
                &gone.state,
                focus_manager
                    .focused_node_for(gone.seat_id)
                    .unwrap_or(root_node),
                root_node,
                &timestamp,
                &mut events,
            );
        }
    }

    // Window State Events

    // Window resize
    if current_state.size.dimensions != previous_state.size.dimensions {
        events.push(SyntheticEvent::new(
            EventType::WindowResize,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::Window(WindowEventData {
                size: Some(LogicalRect {
                    origin: LogicalPosition { x: 0.0, y: 0.0 },
                    size: current_state.size.dimensions,
                }),
                position: None,
            }),
        ));
    }

    // Window moved
    if current_state.position != previous_state.position {
        if let WindowPosition::Initialized(phys_pos) = current_state.position {
            events.push(SyntheticEvent::new(
                EventType::WindowMove,
                EventSource::User,
                root_node,
                timestamp.clone(),
                EventData::Window(WindowEventData {
                    size: None,
                    position: Some(LogicalPosition {
                        x: phys_pos.x as f32,
                        y: phys_pos.y as f32,
                    }),
                }),
            ));
        }
    }

    // Window frame transition (minimize / maximize / restore / fullscreen).
    //
    // The backends have kept `flags.frame` in sync for a long time, and both
    // the Win32 and macOS handlers carried a comment claiming the app's
    // Maximize/Restore callbacks fired as a result. They did not: nothing
    // derived an event from this field, so no callback could ever observe a
    // frame transition.
    if current_state.flags.frame != previous_state.flags.frame {
        events.push(SyntheticEvent::new(
            EventType::WindowFrameChanged,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Window close requested
    if current_state.flags.close_requested && !previous_state.flags.close_requested {
        events.push(SyntheticEvent::new(
            EventType::WindowClose,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Window focus changed
    if current_state.window_focused && !previous_state.window_focused {
        events.push(SyntheticEvent::new(
            EventType::WindowFocusIn,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }
    if !current_state.window_focused && previous_state.window_focused {
        events.push(SyntheticEvent::new(
            EventType::WindowFocusOut,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Pointer lock changed hands (9d-ii-c). Both directions, like the
    // browser's `pointerlockchange`; the app reads `is_cursor_locked` for
    // which. This is how a lock ENDED BY THE PLATFORM reaches the app: every
    // backend drops its grab on focus loss and writes the flag false, and
    // nothing re-takes it on return (USER RULING 2026-09-03) - a game that
    // wants it back requests it again from `WindowFocusReceived`.
    if current_state.mouse_state.is_cursor_locked != previous_state.mouse_state.is_cursor_locked {
        events.push(SyntheticEvent::new(
            EventType::PointerLockChange,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Theme changed
    if current_state.mode != previous_state.mode {
        events.push(SyntheticEvent::new(
            EventType::ThemeChange,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // DPI changed (moved to a different-DPI monitor, or system DPI setting changed)
    if current_state.size.dpi != previous_state.size.dpi {
        events.push(SyntheticEvent::new(
            EventType::WindowDpiChanged,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Monitor changed (window moved to a different monitor)
    if current_state.monitor_id != previous_state.monitor_id
        && current_state.monitor_id != azul_css::corety::OptionU32::None
        && previous_state.monitor_id != azul_css::corety::OptionU32::None
    {
        events.push(SyntheticEvent::new(
            EventType::WindowMonitorChanged,
            EventSource::User,
            root_node,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // File Drop Events
    //
    // FileHover fires while a file is hovered over the window; FileHoverCancel
    // fires once when that hover ends without a drop. Both depend on platform
    // backends calling `file_drop_manager.set_hovered_file(Some/None)` from
    // their drag-enter / drag-leave handlers (macOS `draggingEntered` /
    // `draggingExited`, Windows OLE `IDropTarget::DragEnter` / `DragLeave`).

    // MWA-B7: target the node UNDER the drag position (mouse_target already
    // falls back to the root when nothing is hovered). Targeting the root
    // unconditionally made per-node drop targets impossible — a DroppedFile
    // callback registered on any non-root node could never fire.
    // Each drag move and each drop is ONE event: a re-run of the pass after a
    // callback rebuilt the DOM finds them delivered (`mark_events_delivered`).
    if file_drop_manager.get_hovered_file().is_some() {
        if file_drop_manager.hover_is_undelivered() {
            events.push(SyntheticEvent::new(
                EventType::FileHover,
                EventSource::User,
                mouse_target,
                timestamp.clone(),
                EventData::None,
            ));
        }
    } else if file_drop_manager.hover_was_cancelled() {
        events.push(SyntheticEvent::new(
            EventType::FileHoverCancel,
            EventSource::User,
            mouse_target,
            timestamp.clone(),
            EventData::None,
        ));
    }

    if file_drop_manager.drop_is_undelivered() && file_drop_manager.get_dropped_file().is_some() {
        events.push(SyntheticEvent::new(
            EventType::FileDrop,
            EventSource::User,
            mouse_target,
            timestamp.clone(),
            EventData::None,
        ));
    }

    // Pen / Stylus Events (W3C PointerEvent, pointerType "pen")
    // Diff the gesture manager's pen state; `pen_event_pending` gates one diff per
    // update (the event loop clears it after this pass, like the sensor manager).
    // Targets the hovered node (pen-as-pointer); full pen data via CallbackInfo.
    if let Some(manager) = gesture_manager {
        if manager.pen_event_pending {
            let pen_data = make_mouse_data(MouseButton::Left);
            match (manager.get_previous_pen_state(), manager.get_pen_state()) {
                (None, Some(_)) => events.push(SyntheticEvent::new(
                    EventType::PenEnter,
                    EventSource::User,
                    mouse_target,
                    timestamp.clone(),
                    pen_data,
                )),
                (Some(_), None) => events.push(SyntheticEvent::new(
                    EventType::PenLeave,
                    EventSource::User,
                    mouse_target,
                    timestamp.clone(),
                    pen_data,
                )),
                (Some(p), Some(c)) => {
                    if !p.in_contact && c.in_contact {
                        events.push(SyntheticEvent::new(
                            EventType::PenDown,
                            EventSource::User,
                            mouse_target,
                            timestamp.clone(),
                            pen_data.clone(),
                        ));
                    } else if p.in_contact && !c.in_contact {
                        events.push(SyntheticEvent::new(
                            EventType::PenUp,
                            EventSource::User,
                            mouse_target,
                            timestamp.clone(),
                            pen_data.clone(),
                        ));
                    }
                    if p.position != c.position {
                        events.push(SyntheticEvent::new(
                            EventType::PenMove,
                            EventSource::User,
                            mouse_target,
                            timestamp.clone(),
                            pen_data.clone(),
                        ));
                        // PenHover is the same motion with the tip OFF the
                        // surface — the state a drawing app uses to preview a
                        // brush before committing ink. It rides the position
                        // diff rather than getting its own trigger because
                        // "hovering" is not an event the hardware sends: every
                        // backend reports proximity as a level (Wayland
                        // proximity_in/out, Win32 POINTER_FLAG_INRANGE without
                        // INCONTACT, Android ACTION_HOVER_MOVE), so the motion
                        // is the only edge there is.
                        //
                        // PenMove still fires as well: an app that only wants
                        // "the pen moved" should not have to subscribe twice,
                        // and one that cares about contact reads
                        // `is_pen_in_contact()`.
                        if !c.in_contact {
                            events.push(SyntheticEvent::new(
                                EventType::PenHover,
                                EventSource::User,
                                mouse_target,
                                timestamp.clone(),
                                pen_data,
                            ));
                        }
                    }
                }
                (None, None) => {}
            }
        }
    }

    // Pen BARREL gestures — squeeze and double-tap.
    //
    // Outside the pen-state diff above, because they do not arrive as pen
    // samples: the pencil reports them over its own channel and UIKit
    // surfaces them through UIPencilInteraction, so there is no motion or
    // pressure change to diff. They also fire while the pen is HOVERING, not
    // only while it is in contact, which is the point of a barrel control.
    // A SECOND SEAT'S PEN (9b-ii-b-i-b): the same enter / leave / down / up /
    // move / hover diff over that seat's own slot, on the node under that
    // seat's cursor, stamped with the seat.
    if let Some(manager) = gesture_manager {
        for (seat_id, pen) in manager.seat_pen_diffs() {
            if !pen.event_pending {
                continue;
            }
            let input_id = crate::managers::hover::InputPointId::for_seat(seat_id);
            let seat_target = hover_manager
                .hover_node_full_for(&input_id)
                .unwrap_or(root_node);
            let seat_state = current_state.pointer_seat(seat_id);
            let latest = pen.state.or(pen.previous);
            let pen_data = EventData::Mouse(MouseEventData {
                position: latest.map_or(LogicalPosition { x: 0.0, y: 0.0 }, |p| p.position),
                button: MouseButton::Left,
                buttons: seat_state.map_or(0, |s| u8::from(s.left_down)),
                modifiers,
                source: azul_core::events::PointerSource::Pen,
                device_id: latest.map_or(0, |p| p.device_id),
                seat_id,
            });
            let mut push = |ty: EventType| {
                events.push(SyntheticEvent::new(
                    ty,
                    EventSource::User,
                    seat_target,
                    timestamp.clone(),
                    pen_data.clone(),
                ));
            };
            match (pen.previous, pen.state) {
                (None, Some(_)) => push(EventType::PenEnter),
                (Some(_), None) => push(EventType::PenLeave),
                (Some(p), Some(c)) => {
                    if !p.in_contact && c.in_contact {
                        push(EventType::PenDown);
                    } else if p.in_contact && !c.in_contact {
                        push(EventType::PenUp);
                    }
                    if p.position != c.position {
                        push(EventType::PenMove);
                        if !c.in_contact {
                            push(EventType::PenHover);
                        }
                    }
                }
                (None, None) => {}
            }
        }
    }

    if let Some(manager) = gesture_manager {
        let (squeeze, double_tap) = manager.peek_pen_barrel_gestures();
        if squeeze {
            events.push(SyntheticEvent::new(
                EventType::PenSqueeze,
                EventSource::User,
                mouse_target,
                timestamp.clone(),
                EventData::None,
            ));
        }
        if double_tap {
            events.push(SyntheticEvent::new(
                EventType::PenDoubleTap,
                EventSource::User,
                mouse_target,
                timestamp.clone(),
                EventData::None,
            ));
        }
    }

    // Gesture Events

    if let Some(manager) = gesture_manager {
        let event_was_mouse_release = !current_mouse_down && previous_mouse_down;
        // A finger that lifts ends a drag as the release of the button does. `mouse_down()` never says it: the touch points are the
        // pointer of the primary seat while no button is held. Several fingers: the last one to lift is the release. While the left
        // button is held, its release is the end: Windows makes a mouse of the finger and tells the lift first and the button after
        // it, and an end told with the lift would leave the button no drag to drop.
        let primary_touches = |state: &FullWindowState| {
            state
                .touch_state
                .touch_points
                .as_ref()
                .iter()
                .filter(|point| point.seat_id == azul_core::window::PRIMARY_POINTER_SEAT)
                .count()
        };
        let event_was_touch_release = !current_state.mouse_state.left_down
            && primary_touches(previous_state) > 0
            && primary_touches(current_state) == 0;
        let event_was_release = event_was_mouse_release || event_was_touch_release;

        // W3C: DragStart / Drag / DragEnd fire on the drag SOURCE — the node
        // the gesture began on — for the WHOLE gesture, not on whatever the
        // cursor is over now (only DragEnter/Over/Leave/Drop follow the
        // cursor). The source is resolved once at DragStart (dll, from the
        // press point) and held in the manager. Before it is set the source
        // is the node the left button went down on (the press target). The
        // pointer is no longer on it when the first move passes the
        // threshold with one long step: a fast flick, a coalesced move, a
        // scripted move of a whole row. The node under the cursor is the
        // last resort. Without the source a drag whose cursor leaves the
        // dragged element stopped receiving Drag events — the "drag
        // suddenly stops" desync.
        let drag_source = manager
            .drag_source_node()
            .or_else(|| hover_manager.press_target(MouseButton::Left))
            .unwrap_or(mouse_target);

        // Detect DragStart (on the drag source)
        // `is_dragging()` first: once the drag has started, the detection (a
        // walk over every sample of the session for its total distance) is
        // not asked again on every move of it.
        // Only while a button is held: Windows tells the finger first and
        // presses the button when the finger has moved already. Until then
        // the pointer is still where the mouse was left, and the drag would
        // pick up the node there instead of the one under the finger.
        if current_mouse_down && !manager.is_dragging() && manager.detect_drag().is_some() {
            events.push(SyntheticEvent::new(
                EventType::DragStart,
                EventSource::User,
                drag_source,
                timestamp.clone(),
                make_mouse_data(MouseButton::Left),
            ));
        }

        // Detect Drag (continuous movement, on the drag source)
        if manager.is_dragging() && current_mouse_down {
            let current_pos = current_state.mouse_state.cursor_position.get_position();
            let previous_pos = previous_state.mouse_state.cursor_position.get_position();

            if current_pos != previous_pos {
                events.push(SyntheticEvent::new(
                    EventType::Drag,
                    EventSource::User,
                    drag_source,
                    timestamp.clone(),
                    make_mouse_data(MouseButton::Left),
                ));
            }
        }

        // Detect DragEnd (on the drag source)
        if manager.is_dragging() && event_was_release {
            events.push(SyntheticEvent::new(
                EventType::DragEnd,
                EventSource::User,
                drag_source,
                timestamp.clone(),
                make_mouse_data(MouseButton::Left),
            ));

            // When mouse is released during a node drag, generate a Drop event
            // on the current drop target (the node under the cursor). A finger that
            // dragged releases the mouse over nothing (its lift is no click), so its
            // drop goes to the node under the finger. A drag that the system took
            // away drops nothing.
            if manager.is_node_drag_active()
                && event_was_mouse_release
                && !manager.drag_was_cancelled()
            {
                let touches = |state: &FullWindowState, point: &azul_core::window::TouchPoint| {
                    state
                        .touch_state
                        .touch_points
                        .as_ref()
                        .iter()
                        .any(|p| p.seat_id == point.seat_id && p.id == point.id)
                };
                let under_the_finger = previous_state
                    .touch_state
                    .touch_points
                    .as_ref()
                    .iter()
                    .filter(|p| p.seat_id == azul_core::window::PRIMARY_POINTER_SEAT)
                    .find(|p| !touches(current_state, p))
                    .and_then(|p| {
                        hover_manager.hover_node_full_for(
                            &crate::managers::hover::InputPointId::Touch(
                                azul_core::window::touch_point_key(p.seat_id, p.id),
                            ),
                        )
                    });
                events.push(SyntheticEvent::new(
                    EventType::Drop,
                    EventSource::User,
                    // W3C: Drop targets the node under the pointer
                    under_the_finger.unwrap_or(mouse_target),
                    timestamp.clone(),
                    make_mouse_data(MouseButton::Left),
                ));
            }
        }

        // Detect DragEnter/DragOver/DragLeave events on drop targets
        // W3C: These fire ON the drop target node (the node UNDER the cursor)
        if manager.is_node_drag_active() && current_mouse_down {
            let current_hover = hover_manager.current_hover_node();
            let previous_hover = hover_manager.previous_hover_node();

            // If the hover node changed, generate DragLeave on old + DragEnter on new
            if current_hover != previous_hover {
                if let Some(prev_node) = previous_hover {
                    events.push(SyntheticEvent::new(
                        EventType::DragLeave,
                        EventSource::User,
                        DomNodeId {
                            dom: root_node.dom,
                            node: NodeHierarchyItemId::from_crate_internal(Some(prev_node)),
                        },
                        timestamp.clone(),
                        EventData::None,
                    ));
                }
                if let Some(curr_node) = current_hover {
                    events.push(SyntheticEvent::new(
                        EventType::DragEnter,
                        EventSource::User,
                        DomNodeId {
                            dom: root_node.dom,
                            node: NodeHierarchyItemId::from_crate_internal(Some(curr_node)),
                        },
                        timestamp.clone(),
                        EventData::None,
                    ));
                }
            }

            // DragOver fires continuously while hovering a drop target
            if let Some(curr_node) = current_hover {
                events.push(SyntheticEvent::new(
                    EventType::DragOver,
                    EventSource::User,
                    DomNodeId {
                        dom: root_node.dom,
                        node: NodeHierarchyItemId::from_crate_internal(Some(curr_node)),
                    },
                    timestamp.clone(),
                    EventData::None,
                ));
            }
        }

        // Detect DoubleClick (targeted at hovered node), ONCE — on the release
        // that completes the gesture.
        //
        // `detect_double_click()` is a pure predicate over the two most recent
        // ENDED input sessions and nothing consumes them: they stay the newest
        // pair until the next PRESS. So without an edge of its own this raised
        // the same double-click on every later pass — and the pass that carries
        // it recurses (a focus change or a `RefreshDom` re-enters
        // `process_window_events`), advancing only `previous_window_state`,
        // never the gesture manager. That is why double-clicking the custom
        // title bar in AzWidgets maximized the window and instantly restored
        // it: the framework's `-azul-app-region: drag` handler TOGGLES
        // `flags.frame`, and it ran twice for one gesture.
        //
        // The mouse-release edge is the right gate because that release is what
        // ends the second session and makes the predicate true in the first
        // place. An INJECTED native double-click is exempt: it has its own
        // consumption (the event loop clears the latch at the end of the pass)
        // and its injection point — `CallbackChange::InjectNativeGesture`, the
        // e2e `double_click` op, iOS/Android recognizers — carries no button
        // transition to hang an edge off.
        if manager.has_injected_double_click()
            || (event_was_mouse_release && manager.detect_double_click())
        {
            events.push(SyntheticEvent::new(
                EventType::DoubleClick,
                EventSource::User,
                mouse_target,
                timestamp.clone(),
                make_mouse_data(MouseButton::Left),
            ));
        }

        // Detect LongPress (targeted at hovered node)
        if let Some(long_press) = manager.detect_long_press() {
            if !long_press.callback_invoked {
                events.push(SyntheticEvent::new(
                    EventType::LongPress,
                    EventSource::User,
                    mouse_target,
                    timestamp.clone(),
                    make_mouse_data(MouseButton::Left),
                ));
            }
        }

        // Detect Swipe gestures (targeted at hovered node)
        // At the release only (or an injected native swipe): the session
        // of a fast drag answers "swipe" for as long as it is kept.
        if let Some(direction) = manager.swipe_to_tell(event_was_mouse_release) {
            use crate::managers::gesture::GestureDirection;
            let event_type = match direction {
                GestureDirection::Left => EventType::SwipeLeft,
                GestureDirection::Right => EventType::SwipeRight,
                GestureDirection::Up => EventType::SwipeUp,
                GestureDirection::Down => EventType::SwipeDown,
            };
            events.push(SyntheticEvent::new(
                event_type,
                EventSource::User,
                mouse_target,
                timestamp.clone(),
                EventData::None,
            ));
        }

        // Detect Pinch gestures (targeted at hovered node)
        if let Some(pinch) = manager.detect_pinch() {
            let event_type = if pinch.scale < 1.0 {
                EventType::PinchIn
            } else {
                EventType::PinchOut
            };
            events.push(SyntheticEvent::new(
                event_type,
                EventSource::User,
                mouse_target,
                timestamp.clone(),
                EventData::None,
            ));
        }

        // Detect Rotation gestures (targeted at hovered node)
        if let Some(rotation) = manager.detect_rotation() {
            let event_type = if rotation.angle_radians > 0.0 {
                EventType::RotateClockwise
            } else {
                EventType::RotateCounterClockwise
            };
            events.push(SyntheticEvent::new(
                event_type,
                EventSource::User,
                mouse_target,
                timestamp.clone(),
                EventData::None,
            ));
        }

        // Detect Pen events (targeted at hovered node)
        if let Some(pen_state) = manager.get_pen_state() {
            if pen_state.in_contact {
                let current_pos = current_state.mouse_state.cursor_position.get_position();
                let previous_pos = previous_state.mouse_state.cursor_position.get_position();

                if current_pos != previous_pos {
                    events.push(SyntheticEvent::new(
                        EventType::TouchMove, // Use TouchMove as fallback
                        EventSource::User,
                        mouse_target,
                        timestamp.clone(),
                        EventData::None,
                    ));
                }
            }
        }
    }

    // Manager Events (Scroll, Text Input, etc.)

    for manager in managers {
        events.extend(manager.get_pending_events(timestamp.clone()));
    }

    // Deduplication

    deduplicate_synthetic_events(events)
}

#[cfg(test)]
mod tests {
    use azul_core::window::{OptionVirtualKeyCode, VirtualKeyCode, VirtualKeyCodeVec};

    use super::*;

    fn ts() -> Instant {
        Instant::Tick(SystemTick::new(0))
    }

    fn default_state() -> FullWindowState {
        FullWindowState::default()
    }

    fn state_with_key(vk: VirtualKeyCode) -> FullWindowState {
        let mut s = default_state();
        s.keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::Some(vk);
        s.keyboard_state.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(vec![vk]);
        s
    }

    fn state_with_left_down(x: f32, y: f32) -> FullWindowState {
        let mut s = default_state();
        s.mouse_state.cursor_position = CursorPosition::InWindow(LogicalPosition::new(x, y));
        s.mouse_state.left_down = true;
        s
    }

    fn state_with_cursor(x: f32, y: f32) -> FullWindowState {
        let mut s = default_state();
        s.mouse_state.cursor_position = CursorPosition::InWindow(LogicalPosition::new(x, y));
        s
    }

    fn empty_providers() -> Vec<&'static dyn EventProvider> {
        vec![]
    }

    fn run_determine(current: &FullWindowState, previous: &FullWindowState) -> Vec<SyntheticEvent> {
        let focus = crate::managers::focus_cursor::FocusManager::new();
        let hover = crate::managers::hover::HoverManager::new();
        let filedrop = crate::managers::file_drop::FileDropManager::new();
        let providers = empty_providers();
        determine_all_events(
            current,
            previous,
            &hover,
            &focus,
            &filedrop,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(),
        )
    }

    // === Touch tests ===
    //
    // Regression guard for a hole that made the whole touch surface
    // write-only: every backend wrote `FullWindowState.touch_state` and
    // `determine_all_events` never read it, so `HoverEventFilter::TouchStart`
    // handlers (slider, split-pane, map) could not fire on ANY platform.

    fn n_of(events: &[SyntheticEvent], ty: EventType) -> usize {
        events.iter().filter(|e| e.event_type == ty).count()
    }

    fn state_with_touch(points: &[(u64, f32, f32)]) -> FullWindowState {
        state_with_seat_touch(
            &points
                .iter()
                .map(|(id, x, y)| (azul_core::window::PRIMARY_POINTER_SEAT, *id, *x, *y))
                .collect::<Vec<_>>(),
        )
    }

    fn state_with_seat_touch(points: &[(u64, u64, f32, f32)]) -> FullWindowState {
        use azul_core::window::{TouchPoint, TouchPointVec};
        let mut s = default_state();
        let pts: Vec<TouchPoint> = points
            .iter()
            .map(|(seat_id, id, x, y)| TouchPoint {
                seat_id: *seat_id,
                id: *id,
                position: LogicalPosition::new(*x, *y),
                force: 0.5,
                // Contact geometry: 0.0 = not reported by this backend.
                major: 0.0,
                minor: 0.0,
                orientation_rad: 0.0,
                tool_type: azul_core::window::TouchToolType::Unknown,
            })
            .collect();
        s.touch_state.num_touches = pts.len();
        s.touch_state.touch_points = TouchPointVec::from_vec(pts);
        s
    }

    /// 9b-ii-a-i-c: a contact is (seat, id). Two seats' finger 0 are two
    /// starts stamped with their seats; one seat lifting its finger ends
    /// only its own contact, and the other's held finger stays quiet.
    #[test]
    fn touch_contacts_are_keyed_by_seat_and_id() {
        let seat = 7u64;
        let both = state_with_seat_touch(&[(0, 0, 10.0, 20.0), (seat, 0, 30.0, 40.0)]);
        let events = run_determine(&both, &default_state());
        let mut starts: Vec<(u64, u64)> = events
            .iter()
            .filter(|e| e.event_type == EventType::TouchStart)
            .filter_map(|e| match &e.data {
                EventData::Touch(t) => Some((t.seat_id, t.id)),
                _ => None,
            })
            .collect();
        starts.sort_unstable();
        assert_eq!(
            starts,
            vec![(0, 0), (seat, 0)],
            "two seats, two contacts, same raw id"
        );

        // Seat 0 lifts; the other seat's finger 0 is untouched.
        let only_seat = state_with_seat_touch(&[(seat, 0, 30.0, 40.0)]);
        let events = run_determine(&only_seat, &both);
        let ends: Vec<u64> = events
            .iter()
            .filter(|e| e.event_type == EventType::TouchEnd)
            .filter_map(|e| match &e.data {
                EventData::Touch(t) => Some(t.seat_id),
                _ => None,
            })
            .collect();
        assert_eq!(ends, vec![0], "only the primary's contact ended");
        assert_eq!(n_of(&events, EventType::TouchStart), 0);
        assert_eq!(n_of(&events, EventType::TouchMove), 0);

        // The hover keys never collide: the primary keeps its raw id.
        use azul_core::window::touch_point_key;
        assert_eq!(touch_point_key(0, 5), 5);
        assert_ne!(touch_point_key(seat, 0), touch_point_key(0, 0));
        assert_ne!(touch_point_key(seat, 0), touch_point_key(seat + 1, 0));
    }

    #[test]
    fn touch_start_fires_for_a_newly_down_point() {
        let events = run_determine(&state_with_touch(&[(1, 10.0, 20.0)]), &default_state());
        let ts: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == EventType::TouchStart)
            .collect();
        assert_eq!(ts.len(), 1);
        match &ts[0].data {
            EventData::Touch(t) => {
                assert_eq!(t.id, 1);
                assert_eq!(t.position, LogicalPosition::new(10.0, 20.0));
            }
            other => panic!("TouchStart must carry EventData::Touch, got {other:?}"),
        }
    }

    #[test]
    fn touch_move_fires_only_when_the_point_moved() {
        let held = state_with_touch(&[(1, 10.0, 20.0)]);
        assert_eq!(n_of(&run_determine(&held, &held), EventType::TouchMove), 0);

        let moved = state_with_touch(&[(1, 11.0, 20.0)]);
        assert_eq!(n_of(&run_determine(&moved, &held), EventType::TouchMove), 1);
        assert_eq!(
            n_of(&run_determine(&moved, &held), EventType::TouchStart),
            0
        );
    }

    #[test]
    fn touch_end_fires_for_a_point_that_disappeared() {
        let down = state_with_touch(&[(1, 10.0, 20.0), (2, 30.0, 40.0)]);
        let one_left = state_with_touch(&[(2, 30.0, 40.0)]);
        let events = run_determine(&one_left, &down);
        assert_eq!(n_of(&events, EventType::TouchEnd), 1);
        let ended = events
            .iter()
            .find(|e| e.event_type == EventType::TouchEnd)
            .expect("a TouchEnd exists");
        match &ended.data {
            EventData::Touch(t) => assert_eq!(t.id, 1),
            other => panic!("TouchEnd must carry EventData::Touch, got {other:?}"),
        }
    }

    #[test]
    fn no_touch_events_without_a_touch_state_delta() {
        let events = run_determine(&default_state(), &default_state());
        assert_eq!(n_of(&events, EventType::TouchStart), 0);
        assert_eq!(n_of(&events, EventType::TouchMove), 0);
        assert_eq!(n_of(&events, EventType::TouchEnd), 0);
    }

    #[test]
    fn touch_cancel_is_never_synthesised() {
        // `TouchState` has no cancel channel; lifting every point is
        // indistinguishable from a cancel, so the determination emits TouchEnd
        // and the debug op refuses `touch_cancel` by name rather than letting a
        // cancellation test go green on end semantics.
        //
        // Both fingers resolve to the SAME target here (no per-touch hit test
        // is published in this fixture, so both fall back to the root), and
        // `deduplicate_synthetic_events` coalesces by (target, event_type) —
        // pre-existing engine policy, the same thing that collapses two
        // simultaneous MouseDowns. So one TouchEnd survives, and zero
        // TouchCancels, which is the property under test.
        let down = state_with_touch(&[(1, 10.0, 20.0), (2, 30.0, 40.0)]);
        let events = run_determine(&default_state(), &down);
        assert_eq!(n_of(&events, EventType::TouchEnd), 1);
        assert_eq!(n_of(&events, EventType::TouchCancel), 0);
    }

    // === Keyboard tests ===

    #[test]
    fn keydown_fires_when_key_newly_pressed() {
        let events = run_determine(&state_with_key(VirtualKeyCode::A), &default_state());
        let kd: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyDown)
            .collect();
        assert_eq!(kd.len(), 1);
        assert!(matches!(kd[0].data, EventData::Keyboard(_)));
    }

    #[test]
    fn keydown_skipped_when_same_key_held() {
        let s = state_with_key(VirtualKeyCode::A);
        let events = run_determine(&s, &s);
        let kd = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyDown)
            .count();
        assert_eq!(kd, 0, "KeyDown should not fire when same key held");
    }

    #[test]
    fn keydown_fires_for_different_key() {
        let events = run_determine(
            &state_with_key(VirtualKeyCode::B),
            &state_with_key(VirtualKeyCode::A),
        );
        let kd = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyDown)
            .count();
        assert_eq!(kd, 1);
    }

    #[test]
    fn keyup_fires_when_key_released() {
        let events = run_determine(&default_state(), &state_with_key(VirtualKeyCode::A));
        let ku: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyUp)
            .collect();
        assert_eq!(ku.len(), 1);
        assert!(matches!(ku[0].data, EventData::Keyboard(_)));
    }

    #[test]
    fn backspace_keydown_has_keyboard_data() {
        let events = run_determine(&state_with_key(VirtualKeyCode::Back), &default_state());
        let kd: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyDown)
            .collect();
        assert_eq!(kd.len(), 1);
        match &kd[0].data {
            EventData::Keyboard(kb) => assert_eq!(kb.key_code, VirtualKeyCode::Back as u32),
            other => panic!("Expected Keyboard data, got {other:?}"),
        }
    }

    // === Mouse tests ===

    #[test]
    fn mousedown_fires_on_left_press() {
        let events = run_determine(
            &state_with_left_down(100.0, 200.0),
            &state_with_cursor(100.0, 200.0),
        );
        let md = events
            .iter()
            .filter(|e| e.event_type == EventType::MouseDown)
            .count();
        assert_eq!(md, 1);
    }

    #[test]
    fn mouseup_fires_on_left_release() {
        let events = run_determine(
            &state_with_cursor(100.0, 200.0),
            &state_with_left_down(100.0, 200.0),
        );
        let mu = events
            .iter()
            .filter(|e| e.event_type == EventType::MouseUp)
            .count();
        assert_eq!(mu, 1);
    }

    #[test]
    fn no_events_when_state_unchanged() {
        let s = default_state();
        let events = run_determine(&s, &s);
        assert!(
            events.is_empty(),
            "Got {} events when state unchanged",
            events.len()
        );
    }

    #[test]
    fn mousemove_fires_on_cursor_move() {
        let events = run_determine(
            &state_with_cursor(150.0, 250.0),
            &state_with_cursor(100.0, 200.0),
        );
        let mo = events
            .iter()
            .filter(|e| e.event_type == EventType::MouseMove)
            .count();
        assert_eq!(mo, 1);
    }

    #[test]
    fn key_repeat_fires_keydown_when_previous_cleared() {
        // Simulates what the platform layer does for key repeat:
        // previous has current_virtual_keycode=None (cleared by platform),
        // current has Some(Left). This should fire KeyDown even though
        // the key was already pressed in the previous frame.
        let mut previous = state_with_key(VirtualKeyCode::Left);
        // Platform clears this for repeat detection:
        previous.keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::None;

        let current = state_with_key(VirtualKeyCode::Left);

        let events = run_determine(&current, &previous);
        let kd = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyDown)
            .count();
        assert_eq!(
            kd, 1,
            "Key repeat should fire KeyDown when previous is cleared"
        );
    }

    #[test]
    fn key_repeat_skipped_when_previous_not_cleared() {
        // Without the platform fix: both previous and current have Same(Left).
        // KeyDown should NOT fire (this documents the limitation that the
        // platform layer MUST clear previous for repeats).
        let previous = state_with_key(VirtualKeyCode::Left);
        let current = state_with_key(VirtualKeyCode::Left);

        let events = run_determine(&current, &previous);
        let kd = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyDown)
            .count();
        assert_eq!(kd, 0, "Without platform clearing, repeat is not detected");
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::cast_precision_loss)]
mod autotest_generated {
    use azul_core::{
        geom::{LogicalSize, PhysicalPositionI32},
        hit_test::{FullHitTest, HitTest, HitTestItem},
        window::{OptionVirtualKeyCode, VirtualKeyCode, VirtualKeyCodeVec, DarkLightMode},
    };
    use azul_css::{corety::OptionU32, AzString};

    use super::*;
    use crate::managers::{
        file_drop::FileDropManager,
        focus_cursor::FocusManager,
        gesture::{
            DetectedLongPress, DetectedPinch, DetectedRotation, GestureAndDragManager,
            GestureDirection, NativeGestureEvent,
        },
        hover::{HoverManager, InputPointId},
    };

    // ------------------------------------------------------------------
    // Fixtures
    // ------------------------------------------------------------------

    fn ts(tick: u64) -> Instant {
        Instant::Tick(SystemTick::new(tick))
    }

    fn node(dom: usize, n: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId { inner: dom },
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
        }
    }

    fn root() -> DomNodeId {
        node(0, 0)
    }

    fn ev(event_type: EventType, target: DomNodeId, tick: u64) -> SyntheticEvent {
        SyntheticEvent::new(
            event_type,
            EventSource::User,
            target,
            ts(tick),
            EventData::None,
        )
    }

    fn hit_item() -> HitTestItem {
        HitTestItem {
            point_in_viewport: LogicalPosition::new(0.0, 0.0),
            point_relative_to_item: Default::default(),
            is_focusable: false,
            is_virtual_view_hit: None,
            hit_depth: 0,
        }
    }

    /// A hit test where `(dom, node)` pairs are "regular" hits.
    fn hits(pairs: &[(usize, usize)]) -> FullHitTest {
        let mut ht = FullHitTest::empty(None);
        for (dom, n) in pairs {
            ht.hovered_nodes
                .entry(DomId { inner: *dom })
                .or_insert_with(HitTest::empty)
                .regular_hit_test_nodes
                .insert(NodeId::new(*n), hit_item());
        }
        ht
    }

    /// Hover manager with `previous` recorded first, so it lands at frame 1.
    fn hover_with(previous: FullHitTest, current: FullHitTest) -> HoverManager {
        let mut hm = HoverManager::new();
        hm.push_hit_test(InputPointId::Mouse, previous);
        hm.push_hit_test(InputPointId::Mouse, current);
        hm
    }

    /// A hover manager that has also SEEN the left button go down on `press`.
    ///
    /// Click synthesis keys off the press target, not off hover history, so a
    /// test about clicking has to record the press the way the real pass does
    /// — through `apply_press_target_capture`, which is what the dll calls
    /// after `determine_all_events` on the MouseDown pass.
    fn hover_with_press(
        previous: FullHitTest,
        current: FullHitTest,
        press: DomNodeId,
    ) -> HoverManager {
        let mut hm = hover_with(previous, current);
        let mut down = vec![SyntheticEvent::new(
            EventType::MouseDown,
            EventSource::User,
            press,
            ts(0),
            EventData::Mouse(azul_core::events::MouseEventData {
                button: MouseButton::Left,
                ..Default::default()
            }),
        )];
        hm.apply_press_target_capture(&mut down, &|_, _| false);
        hm
    }

    fn state() -> FullWindowState {
        FullWindowState::default()
    }

    fn cursor_at(x: f32, y: f32) -> FullWindowState {
        let mut s = state();
        s.mouse_state.cursor_position = CursorPosition::InWindow(LogicalPosition::new(x, y));
        s
    }

    /// Test-only `EventProvider` that replays a fixed list of events.
    struct StaticProvider(Vec<SyntheticEvent>);

    impl EventProvider for StaticProvider {
        fn get_pending_events(&self, _timestamp: Instant) -> Vec<SyntheticEvent> {
            self.0.clone()
        }
    }

    /// Test-only `EventProvider` that stamps events with the timestamp it is handed.
    struct EchoProvider(DomNodeId);

    impl EventProvider for EchoProvider {
        fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
            vec![SyntheticEvent::new(
                EventType::Scroll,
                EventSource::User,
                self.0,
                timestamp,
                EventData::None,
            )]
        }
    }

    fn count(events: &[SyntheticEvent], ty: EventType) -> usize {
        events.iter().filter(|e| e.event_type == ty).count()
    }

    fn only(events: &[SyntheticEvent], ty: EventType) -> SyntheticEvent {
        let matching: Vec<_> = events.iter().filter(|e| e.event_type == ty).collect();
        assert_eq!(
            matching.len(),
            1,
            "expected exactly one {ty:?}, got {matching:?}"
        );
        matching[0].clone()
    }

    /// `determine_all_events` with default managers and no providers.
    fn run(
        current: &FullWindowState,
        previous: &FullWindowState,
        hover: &HoverManager,
        gesture: Option<&GestureAndDragManager>,
        wheel: Option<LogicalPosition>,
    ) -> Vec<SyntheticEvent> {
        let focus = FocusManager::new();
        let file_drop = FileDropManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();
        determine_all_events(
            current,
            previous,
            hover,
            &focus,
            &file_drop,
            gesture,
            &providers,
            wheel,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        )
    }

    /// `determine_all_events` with an empty hover manager and no gestures.
    fn run_plain(current: &FullWindowState, previous: &FullWindowState) -> Vec<SyntheticEvent> {
        run(current, previous, &HoverManager::new(), None, None)
    }

    // ==================================================================
    // get_all_hovered_nodes  (numeric: zero / min_max / overflow)
    // ==================================================================

    #[test]
    fn hovered_nodes_empty_manager_is_empty_at_frame_zero() {
        let hm = HoverManager::new();
        assert!(get_all_hovered_nodes(&hm, 0).is_empty());
    }

    #[test]
    fn hovered_nodes_frame_index_usize_max_does_not_panic() {
        let hm = hover_with(hits(&[(0, 1)]), hits(&[(0, 2)]));
        // VecDeque::get(usize::MAX) must return None, not index out of bounds.
        assert!(get_all_hovered_nodes(&hm, usize::MAX).is_empty());
        assert!(get_all_hovered_nodes(&hm, usize::MAX - 1).is_empty());
    }

    #[test]
    fn hovered_nodes_frame_index_past_history_is_empty() {
        let hm = hover_with(hits(&[(0, 1)]), hits(&[(0, 2)]));
        assert_eq!(get_all_hovered_nodes(&hm, 0).len(), 1);
        assert_eq!(get_all_hovered_nodes(&hm, 1).len(), 1);
        assert!(get_all_hovered_nodes(&hm, 2).is_empty());
        assert!(get_all_hovered_nodes(&hm, 100).is_empty());
    }

    #[test]
    fn hovered_nodes_history_is_capped_at_five_frames() {
        let mut hm = HoverManager::new();
        for i in 0..8_usize {
            hm.push_hit_test(InputPointId::Mouse, hits(&[(0, i)]));
        }
        // Most recent push is frame 0.
        assert!(get_all_hovered_nodes(&hm, 0).contains(&(DomId { inner: 0 }, NodeId::new(7))));
        // Ring buffer keeps 5 frames: nodes 7,6,5,4,3.
        assert!(get_all_hovered_nodes(&hm, 4).contains(&(DomId { inner: 0 }, NodeId::new(3))));
        assert!(
            get_all_hovered_nodes(&hm, 5).is_empty(),
            "frame 5 must have been evicted by the 5-frame cap"
        );
    }

    #[test]
    fn hovered_nodes_walks_every_hit_dom_not_just_the_root() {
        let hm = hover_with(
            FullHitTest::empty(None),
            hits(&[(0, 1), (0, 2), (7, 3), (usize::MAX, 4)]),
        );
        let set = get_all_hovered_nodes(&hm, 0);
        assert_eq!(set.len(), 4);
        assert!(set.contains(&(DomId { inner: 0 }, NodeId::new(1))));
        assert!(set.contains(&(DomId { inner: 7 }, NodeId::new(3))));
        assert!(set.contains(&(DomId { inner: usize::MAX }, NodeId::new(4))));
    }

    #[test]
    fn hovered_nodes_accepts_extreme_node_ids() {
        // NodeId is a plain usize index here; no encoding happens in this
        // function, so even usize::MAX must round-trip untouched.
        let hm = hover_with(
            FullHitTest::empty(None),
            hits(&[(0, 0), (0, usize::MAX), (0, usize::MAX - 1)]),
        );
        let set = get_all_hovered_nodes(&hm, 0);
        assert_eq!(set.len(), 3);
        assert!(set.contains(&(DomId { inner: 0 }, NodeId::new(usize::MAX))));
        assert!(set.contains(&(DomId { inner: 0 }, NodeId::ZERO)));
    }

    #[test]
    fn hovered_nodes_ignores_non_regular_hits() {
        let mut ht = FullHitTest::empty(None);
        let mut hit = HitTest::empty();
        hit.cursor_hit_test_nodes.insert(
            NodeId::new(9),
            azul_core::hit_test::CursorHitTestItem {
                cursor_type: azul_core::hit_test::CursorType::Default,
                hit_depth: 0,
                point_in_viewport: LogicalPosition::new(0.0, 0.0),
            },
        );
        ht.hovered_nodes.insert(DomId { inner: 0 }, hit);
        let mut hm = HoverManager::new();
        hm.push_hit_test(InputPointId::Mouse, ht);
        assert!(
            get_all_hovered_nodes(&hm, 0).is_empty(),
            "only regular hits count as hovered"
        );
    }

    // ==================================================================
    // detect_window_state_events
    // ==================================================================

    #[test]
    fn window_state_identical_states_yield_no_events() {
        let s = state();
        assert!(detect_window_state_events(&s, &s, ts(0)).is_empty());
    }

    #[test]
    fn window_resize_reports_the_current_dimensions() {
        let mut current = state();
        current.size.dimensions = LogicalSize::new(1234.0, 5678.0);
        let events = detect_window_state_events(&current, &state(), ts(0));
        let e = only(&events, EventType::WindowResize);
        match e.data {
            EventData::Window(w) => {
                let rect = w.size.expect("resize carries a size");
                assert_eq!(rect.origin.x, 0.0);
                assert_eq!(rect.size.width, 1234.0);
                assert_eq!(rect.size.height, 5678.0);
            }
            other => panic!("expected Window data, got {other:?}"),
        }
    }

    #[test]
    fn window_resize_below_the_quantization_step_is_not_a_resize() {
        // LogicalSize::eq quantizes to 1/1000, so a sub-milli-pixel change is
        // *not* a size change and must not spam WindowResize every frame.
        let previous = state();
        let mut current = state();
        current.size.dimensions = LogicalSize::new(640.0004, 480.0);
        assert!(detect_window_state_events(&current, &previous, ts(0)).is_empty());

        current.size.dimensions = LogicalSize::new(640.5, 480.0);
        assert_eq!(
            count(
                &detect_window_state_events(&current, &previous, ts(0)),
                EventType::WindowResize
            ),
            1
        );
    }

    #[test]
    fn window_resize_nan_dimensions_are_stable_and_do_not_panic() {
        let mut nan = state();
        nan.size.dimensions = LogicalSize::new(f32::NAN, f32::NAN);
        // quantize() maps NaN to a single sentinel, so NaN == NaN: a window
        // stuck at NaN must not emit a resize on every single frame.
        assert!(
            detect_window_state_events(&nan, &nan.clone(), ts(0)).is_empty(),
            "NaN size compared against itself must not fire a resize"
        );

        // ...but a real -> NaN transition still reports (and forwards the NaN).
        let events = detect_window_state_events(&nan, &state(), ts(0));
        let e = only(&events, EventType::WindowResize);
        match e.data {
            EventData::Window(w) => {
                assert!(w.size.expect("size").size.width.is_nan());
            }
            other => panic!("expected Window data, got {other:?}"),
        }
    }

    #[test]
    fn window_resize_infinite_dimensions_do_not_panic() {
        let mut current = state();
        current.size.dimensions = LogicalSize::new(f32::INFINITY, f32::NEG_INFINITY);
        let events = detect_window_state_events(&current, &state(), ts(0));
        assert_eq!(count(&events, EventType::WindowResize), 1);
    }

    #[test]
    fn window_move_saturates_extreme_i32_coordinates_into_f32() {
        let mut current = state();
        current.position = WindowPosition::Initialized(PhysicalPositionI32 {
            x: i32::MIN,
            y: i32::MAX,
        });
        let events = detect_window_state_events(&current, &state(), ts(0));
        let e = only(&events, EventType::WindowMove);
        match e.data {
            EventData::Window(w) => {
                let pos = w.position.expect("move carries a position");
                assert_eq!(pos.x, i32::MIN as f32);
                // i32::MAX is not representable in f32: it rounds *up* to 2^31.
                assert_eq!(pos.y, 2_147_483_648.0_f32);
            }
            other => panic!("expected Window data, got {other:?}"),
        }
    }

    #[test]
    fn window_move_to_uninitialized_emits_nothing() {
        let previous = {
            let mut s = state();
            s.position = WindowPosition::Initialized(PhysicalPositionI32 { x: 5, y: 5 });
            s
        };
        // current.position == Uninitialized: state *changed*, but there is no
        // position to report, so no event.
        let events = detect_window_state_events(&state(), &previous, ts(0));
        assert_eq!(count(&events, EventType::WindowMove), 0);
    }

    #[test]
    fn window_move_fires_for_relative_child_window_positions() {
        let mut current = state();
        current.position =
            WindowPosition::RelativeToParentWindow(PhysicalPositionI32 { x: -3, y: 9 });
        let events = detect_window_state_events(&current, &state(), ts(0));
        let e = only(&events, EventType::WindowMove);
        match e.data {
            EventData::Window(w) => {
                let pos = w.position.expect("position");
                assert_eq!(pos.x, -3.0);
                assert_eq!(pos.y, 9.0);
            }
            other => panic!("expected Window data, got {other:?}"),
        }
    }

    #[test]
    fn window_theme_change_emits_exactly_one_theme_event() {
        let mut current = state();
        current.mode = DarkLightMode::Dark;
        let events = detect_window_state_events(&current, &state(), ts(0));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, EventType::ThemeChange);
        assert_eq!(events[0].target, root());
    }

    #[test]
    fn window_mouse_enter_leave_transitions_are_exclusive() {
        let inside = cursor_at(1.0, 1.0);
        let outside = {
            let mut s = state();
            s.mouse_state.cursor_position =
                CursorPosition::OutOfWindow(LogicalPosition::new(1.0, 1.0));
            s
        };
        let uninit = state();

        let enter = detect_window_state_events(&inside, &uninit, ts(0));
        assert_eq!(count(&enter, EventType::MouseEnter), 1);
        assert_eq!(count(&enter, EventType::MouseLeave), 0);

        let leave = detect_window_state_events(&outside, &inside, ts(0));
        assert_eq!(count(&leave, EventType::MouseLeave), 1);
        assert_eq!(count(&leave, EventType::MouseEnter), 0);

        // OutOfWindow -> Uninitialized: neither is "in window", so nothing fires.
        let neither = detect_window_state_events(&uninit, &outside, ts(0));
        assert!(neither.is_empty());
    }

    #[test]
    fn window_state_events_all_target_the_root_node() {
        let mut current = cursor_at(10.0, 10.0);
        current.size.dimensions = LogicalSize::new(800.0, 600.0);
        current.position = WindowPosition::Initialized(PhysicalPositionI32 { x: 1, y: 2 });
        current.mode = DarkLightMode::Dark;

        let events = detect_window_state_events(&current, &state(), ts(7));
        assert_eq!(events.len(), 4, "resize + move + theme + mouse-enter");
        assert!(events.iter().all(|e| e.target == root()));
        assert!(events.iter().all(|e| e.timestamp == ts(7)));
        assert!(events.iter().all(|e| e.source == EventSource::User));
    }

    #[test]
    fn min_dimensions_change_resizes_in_one_detector_but_not_the_other() {
        // detect_window_state_events compares the whole WindowSize (incl. the
        // min/max constraints), determine_all_events compares only `.dimensions`.
        // Documenting the divergence: a min-size-only change resizes in one and
        // not in the other.
        let mut current = state();
        current.size.min_dimensions = Some(LogicalSize::new(100.0, 100.0)).into();

        let differ = detect_window_state_events(&current, &state(), ts(0));
        assert_eq!(count(&differ, EventType::WindowResize), 1);

        let all = run_plain(&current, &state());
        assert_eq!(
            count(&all, EventType::WindowResize),
            0,
            "determine_all_events only diffs `size.dimensions`"
        );
    }

    // ==================================================================
    // determine_events_from_managers
    // ==================================================================

    #[test]
    fn from_managers_no_change_no_providers_is_empty() {
        let s = state();
        let providers: Vec<&dyn EventProvider> = Vec::new();
        assert!(determine_events_from_managers(&s, &s, &providers, ts(0)).is_empty());
    }

    #[test]
    fn from_managers_collapses_a_flood_of_identical_events() {
        let s = state();
        let target = node(0, 4);
        let provider = StaticProvider(
            (0..5_000)
                .map(|i| ev(EventType::Scroll, target, i))
                .collect(),
        );
        let providers: Vec<&dyn EventProvider> = vec![&provider];
        let events = determine_events_from_managers(&s, &s, &providers, ts(0));
        assert_eq!(events.len(), 1, "same (target, type) must coalesce");
        assert_eq!(events[0].event_type, EventType::Scroll);
    }

    #[test]
    fn from_managers_dedup_keeps_the_latest_timestamp() {
        let s = state();
        let target = node(0, 4);
        let provider = StaticProvider(vec![
            ev(EventType::Scroll, target, 1),
            ev(EventType::Scroll, target, 9),
            ev(EventType::Scroll, target, 5),
        ]);
        let providers: Vec<&dyn EventProvider> = vec![&provider];
        let events = determine_events_from_managers(&s, &s, &providers, ts(0));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].timestamp, ts(9));
    }

    #[test]
    fn from_managers_dedup_survives_u64_max_timestamps() {
        let s = state();
        let target = node(0, 4);
        let provider = StaticProvider(vec![
            ev(EventType::Scroll, target, u64::MAX),
            ev(EventType::Scroll, target, 0),
        ]);
        let providers: Vec<&dyn EventProvider> = vec![&provider];
        let events = determine_events_from_managers(&s, &s, &providers, ts(0));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].timestamp, ts(u64::MAX));
    }

    #[test]
    fn from_managers_provider_event_dedups_against_the_window_event() {
        let mut current = state();
        current.mode = DarkLightMode::Dark;
        // The provider claims the exact same (root, ThemeChange) slot.
        let provider = StaticProvider(vec![ev(EventType::ThemeChange, root(), 3)]);
        let providers: Vec<&dyn EventProvider> = vec![&provider];
        let events = determine_events_from_managers(&current, &state(), &providers, ts(0));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, EventType::ThemeChange);
        assert_eq!(events[0].timestamp, ts(3), "the later timestamp wins");
    }

    /// PORTED 2026-08-20 from the deleted `layout/tests/event_determination.rs`
    /// (`test_determine_events_deduplicates`). That file was gated behind
    /// `DISABLED_event_tests`, a feature no job enabled, and it could not have
    /// compiled anyway — it glob-imported `azul_layout::event_determination::*`
    /// for `EventProvider`/`SyntheticEvent`/`EventType`, which live in
    /// `azul_core::events`. Its scenario lives here instead, where it runs in
    /// `cargo test --lib`: TWO DISTINCT provider objects claiming the same
    /// (target, event_type) slot must collapse to one event. The sibling
    /// `from_managers_dedup_keeps_the_latest_timestamp` covers one provider
    /// emitting duplicates; this covers the across-providers case.
    #[test]
    fn two_distinct_providers_colliding_on_one_slot_dedup() {
        let s = state();
        let a = StaticProvider(vec![ev(EventType::Input, root(), 0)]);
        let b = StaticProvider(vec![ev(EventType::Input, root(), 0)]);
        let providers: Vec<&dyn EventProvider> = vec![&a, &b];
        let events = determine_events_from_managers(&s, &s, &providers, ts(0));
        assert_eq!(events.len(), 1, "two providers, one slot: {events:?}");
        assert_eq!(events[0].event_type, EventType::Input);
    }

    #[test]
    fn from_managers_forwards_its_timestamp_to_every_provider() {
        let s = state();
        let provider = EchoProvider(node(0, 2));
        let providers: Vec<&dyn EventProvider> = vec![&provider];
        let events = determine_events_from_managers(&s, &s, &providers, ts(4242));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].timestamp, ts(4242));
    }

    #[test]
    fn from_managers_many_providers_with_distinct_targets_all_survive() {
        let s = state();
        let owned: Vec<StaticProvider> = (0..256_usize)
            .map(|i| StaticProvider(vec![ev(EventType::Scroll, node(i % 4, i), 0)]))
            .collect();
        let providers: Vec<&dyn EventProvider> =
            owned.iter().map(|p| p as &dyn EventProvider).collect();
        let events = determine_events_from_managers(&s, &s, &providers, ts(0));
        assert_eq!(events.len(), 256);
    }

    #[test]
    fn from_managers_empty_provider_lists_are_harmless() {
        let s = state();
        let empty = StaticProvider(Vec::new());
        let providers: Vec<&dyn EventProvider> = vec![&empty, &empty, &empty];
        assert!(determine_events_from_managers(&s, &s, &providers, ts(0)).is_empty());
    }

    // ==================================================================
    // determine_all_events - mouse buttons / bitmask
    // ==================================================================

    #[test]
    fn all_buttons_pressed_at_once_reports_a_full_bitmask() {
        let mut current = cursor_at(10.0, 10.0);
        current.mouse_state.left_down = true;
        current.mouse_state.right_down = true;
        current.mouse_state.middle_down = true;

        let events = run_plain(&current, &cursor_at(10.0, 10.0));
        // NOTE: the three per-button MouseDowns share (target, MouseDown), so
        // deduplication collapses them into a single event - the first (Left).
        let down = only(&events, EventType::MouseDown);
        match down.data {
            EventData::Mouse(m) => {
                assert_eq!(m.buttons, 0b0000_0111, "left|right|middle bitmask");
                assert_eq!(m.button, MouseButton::Left);
                assert_eq!(m.position, LogicalPosition::new(10.0, 10.0));
            }
            other => panic!("expected Mouse data, got {other:?}"),
        }
    }

    #[test]
    fn releasing_every_button_clears_the_bitmask() {
        let mut previous = cursor_at(10.0, 10.0);
        previous.mouse_state.left_down = true;
        previous.mouse_state.right_down = true;
        previous.mouse_state.middle_down = true;

        let events = run_plain(&cursor_at(10.0, 10.0), &previous);
        let up = only(&events, EventType::MouseUp);
        match up.data {
            EventData::Mouse(m) => assert_eq!(m.buttons, 0),
            other => panic!("expected Mouse data, got {other:?}"),
        }
    }

    #[test]
    fn mouse_events_carry_the_live_modifier_state() {
        let mut current = cursor_at(0.0, 0.0);
        current.keyboard_state.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(vec![
            VirtualKeyCode::LShift,
            VirtualKeyCode::RControl,
            VirtualKeyCode::LAlt,
            VirtualKeyCode::LWin,
        ]);
        current.mouse_state.left_down = true;

        let events = run_plain(&current, &cursor_at(0.0, 0.0));
        let down = only(&events, EventType::MouseDown);
        match down.data {
            EventData::Mouse(m) => {
                assert!(
                    m.modifiers.shift && m.modifiers.ctrl && m.modifiers.alt && m.modifiers.meta
                );
            }
            other => panic!("expected Mouse data, got {other:?}"),
        }
    }

    #[test]
    fn mouse_position_falls_back_to_origin_when_the_cursor_is_unknown() {
        // cursor_position is Uninitialized -> get_position() is None -> (0,0).
        let mut current = state();
        current.mouse_state.left_down = true;
        let events = run_plain(&current, &state());
        let down = only(&events, EventType::MouseDown);
        match down.data {
            EventData::Mouse(m) => assert_eq!(m.position, LogicalPosition::new(0.0, 0.0)),
            other => panic!("expected Mouse data, got {other:?}"),
        }
    }

    // ==================================================================
    // determine_all_events - wheel delta (numeric edges)
    // ==================================================================

    #[test]
    fn wheel_delta_none_emits_no_scroll() {
        let s = state();
        assert_eq!(
            count(
                &run(&s, &s, &HoverManager::new(), None, None),
                EventType::Scroll
            ),
            0
        );
    }

    #[test]
    fn wheel_delta_zero_emits_no_scroll() {
        let s = state();
        let events = run(
            &s,
            &s,
            &HoverManager::new(),
            None,
            Some(LogicalPosition::new(0.0, 0.0)),
        );
        assert_eq!(count(&events, EventType::Scroll), 0);
    }

    #[test]
    fn wheel_delta_negative_zero_emits_no_scroll() {
        // IEEE-754: -0.0 == 0.0, so a signed-zero delta must stay silent.
        let s = state();
        let events = run(
            &s,
            &s,
            &HoverManager::new(),
            None,
            Some(LogicalPosition::new(-0.0, -0.0)),
        );
        assert_eq!(count(&events, EventType::Scroll), 0);
    }

    #[test]
    fn wheel_delta_nan_still_emits_a_scroll_and_forwards_the_nan() {
        // NaN != 0.0 is true, so a NaN delta *does* fire. Assert it is passed
        // through untouched rather than silently turning into 0.
        let s = state();
        let events = run(
            &s,
            &s,
            &HoverManager::new(),
            None,
            Some(LogicalPosition::new(f32::NAN, f32::NAN)),
        );
        let scroll = only(&events, EventType::Scroll);
        match scroll.data {
            EventData::Scroll(sd) => {
                assert!(sd.delta.x.is_nan() && sd.delta.y.is_nan());
                assert_eq!(sd.delta_mode, ScrollDeltaMode::Pixel);
            }
            other => panic!("expected Scroll data, got {other:?}"),
        }
    }

    #[test]
    fn wheel_delta_infinite_is_forwarded_without_saturation() {
        let s = state();
        let events = run(
            &s,
            &s,
            &HoverManager::new(),
            None,
            Some(LogicalPosition::new(f32::INFINITY, f32::NEG_INFINITY)),
        );
        let scroll = only(&events, EventType::Scroll);
        match scroll.data {
            EventData::Scroll(sd) => {
                assert_eq!(sd.delta.x, f32::INFINITY);
                assert_eq!(sd.delta.y, f32::NEG_INFINITY);
            }
            other => panic!("expected Scroll data, got {other:?}"),
        }
    }

    #[test]
    fn wheel_scroll_targets_the_hovered_node_not_the_root() {
        let s = state();
        let hm = hover_with(hits(&[(2, 6)]), hits(&[(2, 6)]));
        let events = run(&s, &s, &hm, None, Some(LogicalPosition::new(0.0, -120.0)));
        let scroll = only(&events, EventType::Scroll);
        assert_eq!(scroll.target, node(2, 6));
    }

    // ==================================================================
    // determine_all_events - cursor movement + f32 quantization
    // ==================================================================

    #[test]
    fn mousemove_ignores_sub_quantum_cursor_jitter() {
        // LogicalPosition::eq quantizes to 1/1000 px: a 0.4 micro-pixel move is
        // no move at all, and must not wake the whole event pipeline.
        let events = run_plain(&cursor_at(100.0004, 0.0), &cursor_at(100.0, 0.0));
        assert_eq!(count(&events, EventType::MouseMove), 0);

        let events = run_plain(&cursor_at(100.5, 0.0), &cursor_at(100.0, 0.0));
        assert_eq!(count(&events, EventType::MouseMove), 1);
    }

    #[test]
    fn mouseover_treats_saturating_far_coordinates_as_unchanged() {
        // quantize() saturates on f32 -> i64: 1e30 and f32::MAX both land on
        // i64::MAX, so this "move" is invisible to the comparison. Deterministic
        // and panic-free is what matters here.
        let events = run_plain(&cursor_at(1e30, 0.0), &cursor_at(f32::MAX, 0.0));
        assert!(events.is_empty(), "got {events:?}");
    }

    #[test]
    fn mousemove_nan_cursor_positions_do_not_panic_or_thrash() {
        let events = run_plain(
            &cursor_at(f32::NAN, f32::NAN),
            &cursor_at(f32::NAN, f32::NAN),
        );
        assert_eq!(
            count(&events, EventType::MouseMove),
            0,
            "a NaN cursor stuck in place must not fire MouseMove every frame"
        );

        // NaN -> real coordinate is a genuine move.
        let events = run_plain(&cursor_at(5.0, 5.0), &cursor_at(f32::NAN, f32::NAN));
        assert_eq!(count(&events, EventType::MouseMove), 1);
    }

    #[test]
    fn mousemove_never_fires_while_the_cursor_is_outside_the_window() {
        let mut current = state();
        current.mouse_state.cursor_position =
            CursorPosition::OutOfWindow(LogicalPosition::new(9.0, 9.0));
        let events = run_plain(&current, &state());
        assert_eq!(count(&events, EventType::MouseMove), 0);
    }

    #[test]
    fn entering_the_window_emits_mouse_enter_at_the_root() {
        let events = run_plain(&cursor_at(3.0, 3.0), &state());
        let enter = only(&events, EventType::MouseEnter);
        assert_eq!(enter.target, root());
        // Uninitialized -> InWindow is also a position change.
        assert_eq!(count(&events, EventType::MouseMove), 1);
    }

    #[test]
    fn leaving_the_window_emits_mouse_leave_at_the_root() {
        let mut current = state();
        current.mouse_state.cursor_position =
            CursorPosition::OutOfWindow(LogicalPosition::new(3.0, 3.0));
        let events = run_plain(&current, &cursor_at(3.0, 3.0));
        let leave = only(&events, EventType::MouseLeave);
        assert_eq!(leave.target, root());
    }

    // ==================================================================
    // determine_all_events - per-node hover chain (W3C enter/leave)
    // ==================================================================

    #[test]
    fn hover_chain_diff_emits_leave_for_lost_and_enter_for_gained_nodes() {
        let s = state();
        let hm = hover_with(hits(&[(0, 1), (0, 3)]), hits(&[(0, 1), (0, 5)]));
        let events = run(&s, &s, &hm, None, None);

        let leave = only(&events, EventType::MouseLeave);
        assert_eq!(leave.target, node(0, 3));
        let enter = only(&events, EventType::MouseEnter);
        assert_eq!(enter.target, node(0, 5));
        // The lost node also gets the BUBBLING half of the pair. This
        // assertion used to be a bare `events.len() == 2`, which broke the
        // moment `MouseOut` was wired up beside `MouseLeave` — a total is the
        // wrong shape for "these nodes got these events", because it fails for
        // a correct addition. Assert the actual claim instead: node 1 stayed
        // hovered, so NOTHING is addressed to it.
        let out = only(&events, EventType::MouseOut);
        assert_eq!(out.target, node(0, 3));
        // ...and the GAINED node gets the bubbling half of ITS pair. W3C
        // defines two mirror pairs (enter/leave do not bubble, over/out do);
        // the gain side was missing `MouseOver` entirely because that event
        // was being spent on cursor movement instead.
        let over = only(&events, EventType::MouseOver);
        assert_eq!(over.target, node(0, 5));
        assert!(
            !events.iter().any(|e| e.target == node(0, 1)),
            "node 1 stayed hovered and must receive no enter/leave event, got {:?}",
            events
                .iter()
                .filter(|e| e.target == node(0, 1))
                .map(|e| e.event_type)
                .collect::<Vec<_>>(),
        );
    }

    /// The whole point of the split: moving WITHIN a node must not re-fire
    /// the entry event. Before this, `MouseOver` fired on every cursor move,
    /// so an app using it as "the pointer entered" got a firehose instead.
    #[test]
    fn moving_within_a_node_fires_mousemove_but_not_mouseover() {
        let s0 = cursor_at(10.0, 10.0);
        let s1 = cursor_at(20.0, 20.0);
        // Same hover chain both frames: nothing entered, nothing left.
        let hm = hover_with(hits(&[(0, 1)]), hits(&[(0, 1)]));
        let events = run(&s1, &s0, &hm, None, None);

        assert_eq!(count(&events, EventType::MouseMove), 1);
        assert_eq!(
            count(&events, EventType::MouseOver),
            0,
            "the pointer never left node 1, so it never re-entered it"
        );
        assert_eq!(count(&events, EventType::MouseEnter), 0);
    }

    /// `MouseOver` and `MouseEnter` are a PAIR and must agree on the node and
    /// on when they fire - only their propagation differs. Emitting them from
    /// the same loop is what keeps them from drifting apart.
    #[test]
    fn mouseover_and_mouseenter_fire_together_on_the_same_node() {
        let s = state();
        let hm = hover_with(hits(&[]), hits(&[(0, 7)]));
        let events = run(&s, &s, &hm, None, None);

        let enter = only(&events, EventType::MouseEnter);
        let over = only(&events, EventType::MouseOver);
        assert_eq!(enter.target, over.target);
        assert_eq!(enter.target, node(0, 7));
    }

    /// Both mirror pairs, in one gesture: node 3 is left, node 5 is entered,
    /// and each gets exactly its bubbling and non-bubbling half.
    #[test]
    fn both_mirror_pairs_are_complete_on_a_hover_change() {
        let s = state();
        let hm = hover_with(hits(&[(0, 3)]), hits(&[(0, 5)]));
        let events = run(&s, &s, &hm, None, None);

        for (ty, expected) in [
            (EventType::MouseLeave, node(0, 3)),
            (EventType::MouseOut, node(0, 3)),
            (EventType::MouseEnter, node(0, 5)),
            (EventType::MouseOver, node(0, 5)),
        ] {
            let ev = only(&events, ty);
            assert_eq!(ev.target, expected, "{ty:?} went to the wrong node");
        }
    }

    /// Entering a node three levels down gains the whole chain: one
    /// MouseEnter per node, but ONE MouseOver, at the topmost node (it
    /// bubbles to the rest) - not one per node, each bubbling to every
    /// ancestor. Leaving is the mirror: one MouseOut at the old topmost node.
    #[test]
    fn mouseover_and_mouseout_fire_once_at_the_topmost_node() {
        let s = state();
        let hm = hover_with(hits(&[(0, 0)]), hits(&[(0, 0), (0, 1), (0, 2), (0, 3)]));
        let events = run(&s, &s, &hm, None, None);
        assert_eq!(count(&events, EventType::MouseEnter), 3);
        let over = only(&events, EventType::MouseOver);
        assert_eq!(over.target, node(0, 3), "the topmost (deepest) node");
        let out = only(&events, EventType::MouseOut);
        assert_eq!(out.target, node(0, 0), "the topmost node before");

        // The topmost node is unchanged (a node behind it appeared): no
        // MouseOver, no MouseOut.
        let hm = hover_with(hits(&[(0, 0), (0, 3)]), hits(&[(0, 0), (0, 2), (0, 3)]));
        let events = run(&s, &s, &hm, None, None);
        assert_eq!(count(&events, EventType::MouseEnter), 1);
        assert_eq!(count(&events, EventType::MouseOver), 0);
        assert_eq!(count(&events, EventType::MouseOut), 0);
    }

    #[test]
    fn hover_chain_diff_spans_child_doms() {
        let s = state();
        let hm = hover_with(FullHitTest::empty(None), hits(&[(0, 1), (9, 2)]));
        let events = run(&s, &s, &hm, None, None);
        assert_eq!(count(&events, EventType::MouseEnter), 2);
        assert!(events.iter().any(|e| e.target == node(9, 2)));
        assert!(events.iter().any(|e| e.target == node(0, 1)));
    }

    #[test]
    fn hover_chain_enter_targets_round_trip_through_the_1_based_encoding() {
        // NodeHierarchyItemId stores `index + 1`; make sure the edge indices
        // survive the encode/decode round-trip in the emitted target.
        for id in [0_usize, 1, 12_345, usize::MAX - 1] {
            let s = state();
            let hm = hover_with(FullHitTest::empty(None), hits(&[(0, id)]));
            let events = run(&s, &s, &hm, None, None);
            let enter = only(&events, EventType::MouseEnter);
            assert_eq!(
                enter.target.node.into_crate_internal(),
                Some(NodeId::new(id)),
                "target NodeId must decode back to {id}"
            );
        }
    }

    #[test]
    fn node_level_and_window_level_enter_collapse_at_the_root() {
        // Node 0 of DOM 0 *is* the root target, so its per-node MouseEnter and
        // the window-level MouseEnter share a dedup slot.
        let hm = hover_with(FullHitTest::empty(None), hits(&[(0, 0)]));
        let events = run(&cursor_at(1.0, 1.0), &state(), &hm, None, None);
        assert_eq!(count(&events, EventType::MouseEnter), 1);
    }

    #[test]
    fn an_unchanged_hover_chain_emits_no_enter_or_leave() {
        let s = state();
        let hm = hover_with(hits(&[(0, 1), (4, 2)]), hits(&[(0, 1), (4, 2)]));
        let events = run(&s, &s, &hm, None, None);
        assert!(events.is_empty(), "got {events:?}");
    }

    // ==================================================================
    // determine_all_events - click synthesis
    // ==================================================================

    #[test]
    fn click_is_synthesized_when_release_lands_on_the_press_node() {
        let mut previous = cursor_at(20.0, 20.0);
        previous.mouse_state.left_down = true;
        let hm = hover_with_press(hits(&[(0, 8)]), hits(&[(0, 8)]), node(0, 8));

        let events = run(&cursor_at(20.0, 20.0), &previous, &hm, None, None);
        let click = only(&events, EventType::Click);
        assert_eq!(click.target, node(0, 8));
        assert_eq!(count(&events, EventType::MouseUp), 1);
    }

    #[test]
    fn no_click_when_the_hover_node_changed_between_press_and_release() {
        let mut previous = cursor_at(20.0, 20.0);
        previous.mouse_state.left_down = true;
        // Pressed on node 3, released over node 5 -> not a click.
        let hm = hover_with_press(hits(&[(0, 3)]), hits(&[(0, 5)]), node(0, 3));

        let events = run(&cursor_at(20.0, 20.0), &previous, &hm, None, None);
        assert_eq!(count(&events, EventType::Click), 0);
    }

    #[test]
    fn no_click_when_nothing_is_hovered() {
        let mut previous = cursor_at(20.0, 20.0);
        previous.mouse_state.left_down = true;
        // Empty hover manager: prev == curr == None, but None is not a node.
        let events = run_plain(&cursor_at(20.0, 20.0), &previous);
        assert_eq!(count(&events, EventType::Click), 0);
        assert_eq!(count(&events, EventType::MouseUp), 1);
    }

    // ==================================================================
    // determine_all_events - pointer seats (9b-ii)
    // ==================================================================

    /// `state` with a second cursor (`seat`) at `(x, y)`, left button as given.
    fn with_seat(mut s: FullWindowState, seat: u64, x: f32, y: f32, left: bool) -> FullWindowState {
        let ms = s.pointer_seat_mut(seat);
        ms.cursor_position = CursorPosition::InWindow(LogicalPosition::new(x, y));
        ms.left_down = left;
        s
    }

    fn seat_of(ev: &SyntheticEvent) -> u64 {
        match &ev.data {
            EventData::Mouse(m) => m.seat_id,
            other => panic!("not a mouse event: {other:?}"),
        }
    }

    #[test]
    fn a_second_seats_press_targets_the_node_under_that_seat() {
        // THE DEFECT: with one global MouseState, a second MPX cursor's press
        // was applied to the primary's state - dispatched at the PRIMARY
        // cursor's position, under the primary's hover. Now the seat's own
        // hover history decides the target, and the event says which seat.
        let mut hm = HoverManager::new();
        hm.push_hit_test(InputPointId::Mouse, hits(&[(0, 3)]));
        hm.push_hit_test(InputPointId::Seat(7), hits(&[(0, 9)]));

        let previous = with_seat(cursor_at(1.0, 1.0), 7, 50.0, 50.0, false);
        let current = with_seat(cursor_at(1.0, 1.0), 7, 50.0, 50.0, true);
        let events = run(&current, &previous, &hm, None, None);

        let down = only(&events, EventType::MouseDown);
        assert_eq!(
            down.target,
            node(0, 9),
            "under the SECOND cursor, not node 3"
        );
        assert_eq!(seat_of(&down), 7);
        match &down.data {
            EventData::Mouse(m) => assert_eq!(m.position, LogicalPosition::new(50.0, 50.0)),
            _ => unreachable!(),
        }
        // The primary did nothing, so no MOUSE event names it. (The hover-chain
        // diff still emits its `EventData::None` enter events for the primary's
        // freshly recorded hover, which is unrelated to seats.)
        assert!(
            events
                .iter()
                .filter(|e| matches!(e.data, EventData::Mouse(_)))
                .all(|e| seat_of(e) == 7),
            "{events:?}"
        );
    }

    #[test]
    fn the_primary_seats_events_carry_seat_zero_and_its_device() {
        let mut previous = cursor_at(20.0, 20.0);
        previous.mouse_state.pointer_device_id = 42;
        let mut current = previous.clone();
        current.mouse_state.left_down = true;
        let events = run_plain(&current, &previous);
        let down = only(&events, EventType::MouseDown);
        match &down.data {
            EventData::Mouse(m) => {
                assert_eq!(m.seat_id, azul_core::window::PRIMARY_POINTER_SEAT);
                // `device_id` used to be left at the default 0 on every real
                // event - the field existed and answered nothing.
                assert_eq!(m.device_id, 42);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_seat_that_vanished_releases_what_it_held() {
        // Removed master pointer: the previous state has the seat with Left
        // down, the current state has no such seat. Diffed against a default
        // state, so the release is derived and the press is not stuck.
        let previous = with_seat(state(), 5, 10.0, 10.0, true);
        let current = state();
        let events = run_plain(&current, &previous);
        let up = only(&events, EventType::MouseUp);
        assert_eq!(seat_of(&up), 5);
        assert_eq!(count(&events, EventType::MouseDown), 0);
    }

    #[test]
    fn a_new_seat_diffs_against_a_default_state() {
        // First ever event from a second cursor is a press: it must become a
        // MouseDown, not be absorbed as a baseline.
        let current = with_seat(state(), 5, 10.0, 10.0, true);
        let events = run_plain(&current, &state());
        assert_eq!(count(&events, EventType::MouseDown), 1);
        assert_eq!(seat_of(&only(&events, EventType::MouseDown)), 5);
    }

    #[test]
    fn a_click_is_per_seat() {
        // Seat 7 pressed on node 9 and releases on node 9: a Click for seat 7.
        // The primary pressed on node 3 and is still holding: no click for it,
        // and seat 7's release must not complete the primary's press.
        let mut hm = HoverManager::new();
        hm.push_hit_test(InputPointId::Mouse, hits(&[(0, 3)]));
        hm.push_hit_test(InputPointId::Seat(7), hits(&[(0, 9)]));
        let mut downs = vec![
            SyntheticEvent::new(
                EventType::MouseDown,
                EventSource::User,
                node(0, 3),
                ts(0),
                EventData::Mouse(azul_core::events::MouseEventData {
                    button: MouseButton::Left,
                    ..Default::default()
                }),
            ),
            SyntheticEvent::new(
                EventType::MouseDown,
                EventSource::User,
                node(0, 9),
                ts(0),
                EventData::Mouse(azul_core::events::MouseEventData {
                    button: MouseButton::Left,
                    seat_id: 7,
                    ..Default::default()
                }),
            ),
        ];
        hm.apply_press_target_capture(&mut downs, &|_, _| false);

        let mut previous = with_seat(cursor_at(1.0, 1.0), 7, 50.0, 50.0, true);
        previous.mouse_state.left_down = true;
        let mut current = previous.clone();
        current.pointer_seat_mut(7).left_down = false;
        let events = run(&current, &previous, &hm, None, None);

        let click = only(&events, EventType::Click);
        assert_eq!(click.target, node(0, 9));
        assert_eq!(seat_of(&click), 7);
        assert_eq!(count(&events, EventType::MouseUp), 1);
        assert_eq!(
            hm.press_target(MouseButton::Left),
            Some(node(0, 3)),
            "the primary's press is untouched"
        );
    }

    #[test]
    fn a_second_seats_wheel_scrolls_the_node_under_that_seat() {
        // Seat 0 hovers node 3, seat 7 hovers node 9. A wheel delta recorded
        // for seat 7 must aim the Scroll event at node 9 and say so.
        let mut hm = HoverManager::new();
        hm.push_hit_test(InputPointId::Mouse, hits(&[(0, 3)]));
        hm.push_hit_test(InputPointId::Seat(7), hits(&[(0, 9)]));
        let s = cursor_at(1.0, 1.0);
        let focus = crate::managers::focus_cursor::FocusManager::new();
        let fd = crate::managers::file_drop::FileDropManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();
        let events = determine_all_events(
            &s,
            &s,
            &hm,
            &focus,
            &fd,
            None,
            &providers,
            Some(LogicalPosition::new(0.0, -10.0)),
            7,
            ts(0),
        );
        let scroll = only(&events, EventType::Scroll);
        assert_eq!(scroll.target, node(0, 9), "under the SECOND cursor");
        match &scroll.data {
            EventData::Scroll(d) => assert_eq!(d.seat_id, 7),
            other => panic!("{other:?}"),
        }
        // The primary's wheel still goes to the primary's hover.
        let events = determine_all_events(
            &s,
            &s,
            &hm,
            &focus,
            &fd,
            None,
            &providers,
            Some(LogicalPosition::new(0.0, -10.0)),
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        assert_eq!(only(&events, EventType::Scroll).target, node(0, 3));
    }

    #[test]
    fn a_single_seat_state_derives_exactly_what_it_did_before() {
        // No `pointer_seats` entries: the refactor must be invisible.
        let mut previous = cursor_at(20.0, 20.0);
        previous.mouse_state.left_down = true;
        let hm = hover_with_press(hits(&[(0, 8)]), hits(&[(0, 8)]), node(0, 8));
        let events = run(&cursor_at(20.0, 20.0), &previous, &hm, None, None);
        assert_eq!(count(&events, EventType::Click), 1);
        assert_eq!(count(&events, EventType::MouseUp), 1);
        assert!(events
            .iter()
            .all(|e| !matches!(&e.data, EventData::Mouse(m) if m.seat_id != 0)));
    }

    // ==================================================================
    // determine_all_events - keyboard
    // ==================================================================

    #[test]
    fn keyboard_events_target_the_focused_node() {
        let mut current = state();
        current.keyboard_state.current_virtual_keycode =
            OptionVirtualKeyCode::Some(VirtualKeyCode::A);
        let mut focus = FocusManager::new();
        focus.set_focused_node(Some(node(3, 11)));

        let hover = HoverManager::new();
        let file_drop = FileDropManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();
        let events = determine_all_events(
            &current,
            &state(),
            &hover,
            &focus,
            &file_drop,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        let down = only(&events, EventType::KeyDown);
        assert_eq!(down.target, node(3, 11));
    }

    #[test]
    fn keyup_reports_the_previous_keycode_not_zero() {
        let mut previous = state();
        previous.keyboard_state.current_virtual_keycode =
            OptionVirtualKeyCode::Some(VirtualKeyCode::F12);
        let events = run_plain(&state(), &previous);
        let up = only(&events, EventType::KeyUp);
        match up.data {
            EventData::Keyboard(k) => {
                assert_eq!(k.key_code, VirtualKeyCode::F12 as u32);
                assert!(!k.repeat);
                assert!(k.char_code.is_none());
            }
            other => panic!("expected Keyboard data, got {other:?}"),
        }
    }

    #[test]
    fn no_keyboard_events_when_no_key_is_involved() {
        let s = state();
        let events = run_plain(&s, &s);
        assert_eq!(count(&events, EventType::KeyDown), 0);
        assert_eq!(count(&events, EventType::KeyUp), 0);
    }

    #[test]
    fn swapping_keys_in_one_frame_emits_keydown_but_no_keyup() {
        // Documented behaviour: KeyUp only fires on Some -> None. A direct
        // A -> B swap therefore emits KeyDown(B) and *drops* the KeyUp(A).
        let mut current = state();
        current.keyboard_state.current_virtual_keycode =
            OptionVirtualKeyCode::Some(VirtualKeyCode::B);
        let mut previous = state();
        previous.keyboard_state.current_virtual_keycode =
            OptionVirtualKeyCode::Some(VirtualKeyCode::A);

        let events = run_plain(&current, &previous);
        assert_eq!(count(&events, EventType::KeyDown), 1);
        assert_eq!(count(&events, EventType::KeyUp), 0);
    }

    // ==================================================================
    // determine_all_events - window state
    // ==================================================================

    #[test]
    fn dpi_change_emits_a_dpi_event_at_the_u32_extremes() {
        let mut current = state();
        current.size.dpi = u32::MAX;
        let mut previous = state();
        previous.size.dpi = 0;

        let events = run_plain(&current, &previous);
        assert_eq!(count(&events, EventType::WindowDpiChanged), 1);
        assert_eq!(count(&events, EventType::WindowResize), 0);
    }

    #[test]
    fn monitor_change_needs_a_known_monitor_on_both_sides() {
        let mut current = state();
        current.monitor_id = OptionU32::Some(2);

        // None -> Some(2): the window learned its monitor, that is not a move.
        let events = run_plain(&current, &state());
        assert_eq!(count(&events, EventType::WindowMonitorChanged), 0);

        let mut previous = state();
        previous.monitor_id = OptionU32::Some(1);
        let events = run_plain(&current, &previous);
        assert_eq!(count(&events, EventType::WindowMonitorChanged), 1);

        // Some(u32::MAX) -> None: still not a monitor change.
        let mut max = state();
        max.monitor_id = OptionU32::Some(u32::MAX);
        let events = run_plain(&state(), &max);
        assert_eq!(count(&events, EventType::WindowMonitorChanged), 0);
    }

    /// A maximize / restore / minimize / fullscreen transition must reach the
    /// app. Nothing derived an event from `flags.frame` before, so no callback
    /// could observe one — while two backends carried comments claiming they
    /// could.
    #[test]
    fn a_frame_transition_emits_exactly_one_event_per_change() {
        use azul_core::window::WindowFrame;

        let normal = state();
        let mut maximized = state();
        maximized.flags.frame = WindowFrame::Maximized;

        let events = run_plain(&maximized, &normal);
        assert_eq!(count(&events, EventType::WindowFrameChanged), 1);

        // Still maximized on the next frame -> no repeat.
        let events = run_plain(&maximized, &maximized.clone());
        assert_eq!(count(&events, EventType::WindowFrameChanged), 0);

        // And back again is its own transition.
        let events = run_plain(&normal, &maximized);
        assert_eq!(count(&events, EventType::WindowFrameChanged), 1);

        // Every distinct frame reachable from Normal is a transition.
        for frame in [
            WindowFrame::Minimized,
            WindowFrame::Maximized,
            WindowFrame::Fullscreen,
        ] {
            let mut to = state();
            to.flags.frame = frame;
            assert_eq!(
                count(&run_plain(&to, &normal), EventType::WindowFrameChanged),
                1,
                "Normal -> {frame:?} must be one event"
            );
        }
    }

    #[test]
    fn close_request_emits_window_close_once() {
        let mut current = state();
        current.flags.close_requested = true;
        let events = run_plain(&current, &state());
        assert_eq!(count(&events, EventType::WindowClose), 1);
        // Still requested on the next frame -> no repeat.
        let events = run_plain(&current, &current.clone());
        assert_eq!(count(&events, EventType::WindowClose), 0);
    }

    #[test]
    fn window_focus_transitions_emit_focus_in_and_out() {
        let unfocused = {
            let mut s = state();
            s.window_focused = false;
            s
        };
        let events = run_plain(&unfocused, &state());
        assert_eq!(count(&events, EventType::WindowFocusOut), 1);

        let events = run_plain(&state(), &unfocused);
        assert_eq!(count(&events, EventType::WindowFocusIn), 1);
    }

    /// 9b-ii-a-i: a second keyboard seat's key is its own event, stamped
    /// with the seat, and the primary's diff sees nothing.
    #[test]
    fn a_second_keyboard_seats_key_is_stamped_and_leaves_the_primary_alone() {
        use azul_core::window::{OptionVirtualKeyCode, VirtualKeyCode};
        let mut current = state();
        current.keyboard_seat_mut(7).current_virtual_keycode =
            OptionVirtualKeyCode::Some(VirtualKeyCode::A);
        let events = run_plain(&current, &state());
        let downs: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyDown)
            .collect();
        assert_eq!(downs.len(), 1, "one KeyDown, the seat's");
        match downs[0].data {
            EventData::Keyboard(d) => {
                assert_eq!(d.seat_id, 7);
                assert_eq!(d.key_code, VirtualKeyCode::A as u32);
            }
            ref other => panic!("not keyboard data: {other:?}"),
        }
        assert_eq!(
            current.keyboard_state.current_virtual_keycode,
            OptionVirtualKeyCode::None,
            "the primary keyboard is untouched"
        );
        let events = run_plain(&state(), &current);
        let ups: Vec<_> = events
            .iter()
            .filter(|e| e.event_type == EventType::KeyUp)
            .collect();
        assert_eq!(ups.len(), 1);
        assert!(matches!(ups[0].data, EventData::Keyboard(d) if d.seat_id == 7));
    }

    /// A keyboard seat that vanishes while a key is down releases it.
    #[test]
    fn a_vanished_keyboard_seat_releases_its_key() {
        use azul_core::window::{OptionVirtualKeyCode, VirtualKeyCode};
        let mut previous = state();
        previous.keyboard_seat_mut(9).current_virtual_keycode =
            OptionVirtualKeyCode::Some(VirtualKeyCode::B);
        let events = run_plain(&state(), &previous);
        assert_eq!(count(&events, EventType::KeyUp), 1);
        assert!(events
            .iter()
            .any(|e| matches!(e.data, EventData::Keyboard(d) if d.seat_id == 9)));
    }

    #[test]
    fn pointer_lock_transitions_emit_a_change_each_way_and_nothing_while_steady() {
        let locked = {
            let mut s = state();
            s.mouse_state.is_cursor_locked = true;
            s
        };
        assert_eq!(
            count(&run_plain(&locked, &state()), EventType::PointerLockChange),
            1,
            "taken"
        );
        // The platform dropped it (focus loss): the flag went false with no
        // request from the app, and the app must hear about it.
        assert_eq!(
            count(&run_plain(&state(), &locked), EventType::PointerLockChange),
            1,
            "lost"
        );
        assert_eq!(
            count(
                &run_plain(&locked, &locked.clone()),
                EventType::PointerLockChange
            ),
            0,
            "steady"
        );
    }

    #[test]
    fn determine_all_events_ignores_relative_child_window_moves() {
        // Divergence from detect_window_state_events, which *does* report it.
        let mut current = state();
        current.position =
            WindowPosition::RelativeToParentWindow(PhysicalPositionI32 { x: 4, y: 4 });
        let events = run_plain(&current, &state());
        assert_eq!(count(&events, EventType::WindowMove), 0);
    }

    #[test]
    fn determine_all_events_accepts_a_u64_max_timestamp() {
        let mut current = state();
        current.mode = DarkLightMode::Dark;
        let hover = HoverManager::new();
        let focus = FocusManager::new();
        let file_drop = FileDropManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();
        let events = determine_all_events(
            &current,
            &state(),
            &hover,
            &focus,
            &file_drop,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(u64::MAX),
        );
        let theme = only(&events, EventType::ThemeChange);
        assert_eq!(theme.timestamp, ts(u64::MAX));
    }

    // ==================================================================
    // determine_all_events - file drop
    // ==================================================================

    fn run_with_file_drop(file_drop: &FileDropManager) -> Vec<SyntheticEvent> {
        let s = state();
        let hover = HoverManager::new();
        let focus = FocusManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();
        determine_all_events(
            &s,
            &s,
            &hover,
            &focus,
            file_drop,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        )
    }

    #[test]
    fn hovering_a_file_emits_file_hover_and_suppresses_the_cancel() {
        let mut fd = FileDropManager::new();
        fd.set_hovered_file(Some(AzString::from(String::from("/tmp/a.png"))));
        fd.set_hovered_file(None); // latches hover_cancelled
        fd.set_hovered_file(Some(AzString::from(String::from("/tmp/b.png"))));
        assert!(fd.hover_was_cancelled(), "flag is still latched");

        let events = run_with_file_drop(&fd);
        assert_eq!(count(&events, EventType::FileHover), 1);
        assert_eq!(
            count(&events, EventType::FileHoverCancel),
            0,
            "an active hover must win over the stale cancel flag"
        );
    }

    #[test]
    fn a_cancelled_hover_emits_file_hover_cancel() {
        let mut fd = FileDropManager::new();
        fd.set_hovered_file(Some(AzString::from(String::from("/tmp/a.png"))));
        fd.set_hovered_file(None);

        let events = run_with_file_drop(&fd);
        assert_eq!(count(&events, EventType::FileHoverCancel), 1);
        assert_eq!(count(&events, EventType::FileHover), 0);
    }

    #[test]
    fn an_empty_path_still_counts_as_a_hovered_file() {
        let mut fd = FileDropManager::new();
        fd.set_hovered_file(Some(AzString::from(String::new())));
        let events = run_with_file_drop(&fd);
        assert_eq!(count(&events, EventType::FileHover), 1);
    }

    #[test]
    fn pathological_file_paths_do_not_panic() {
        // 256 KiB of text, an interior NUL, an RTL override and astral-plane
        // codepoints - the event pass must not touch the bytes at all.
        let mut path = "\u{202e}🎉\u{0}".repeat(4);
        path.push_str(&"ß".repeat(256 * 1024));
        let mut fd = FileDropManager::new();
        fd.set_dropped_file(Some(AzString::from(path)));
        fd.set_hovered_file(Some(AzString::from(String::from("\u{feff}"))));

        let events = run_with_file_drop(&fd);
        assert_eq!(count(&events, EventType::FileDrop), 1);
        assert_eq!(count(&events, EventType::FileHover), 1);
    }

    #[test]
    fn a_multi_file_drop_still_emits_exactly_one_file_drop_event() {
        let mut fd = FileDropManager::new();
        fd.set_dropped_files(
            (0..1000)
                .map(|i| AzString::from(format!("/tmp/{i}.bin")))
                .collect(),
        );
        let events = run_with_file_drop(&fd);
        assert_eq!(count(&events, EventType::FileDrop), 1);
    }

    /// A drop handler that rebuilds the page makes the pass run again for the
    /// new DOM; that re-run reads the same manager and must not see the drop
    /// (or the drag move) a second time.
    #[test]
    fn a_re_run_of_the_pass_emits_no_second_drop_or_hover() {
        let mut fd = FileDropManager::new();
        fd.set_hovered_file(Some(AzString::from(String::from("/tmp/a.png"))));
        assert_eq!(count(&run_with_file_drop(&fd), EventType::FileHover), 1);
        fd.mark_events_delivered();
        assert_eq!(count(&run_with_file_drop(&fd), EventType::FileHover), 0);
        assert_eq!(count(&run_with_file_drop(&fd), EventType::FileHoverCancel), 0);

        fd.set_dropped_file(Some(AzString::from(String::from("/tmp/a.png"))));
        let first = run_with_file_drop(&fd);
        assert_eq!(count(&first, EventType::FileDrop), 1);
        assert_eq!(count(&first, EventType::FileHover), 0, "the drop ended the drag");
        fd.mark_events_delivered();
        let again = run_with_file_drop(&fd);
        assert_eq!(count(&again, EventType::FileDrop), 0);
        assert_eq!(count(&again, EventType::FileHoverCancel), 0);
    }

    #[test]
    fn file_events_target_the_hovered_node() {
        let s = state();
        let hover = hover_with(hits(&[(1, 4)]), hits(&[(1, 4)]));
        let focus = FocusManager::new();
        let mut fd = FileDropManager::new();
        fd.set_dropped_file(Some(AzString::from(String::from("/tmp/x"))));
        let providers: Vec<&dyn EventProvider> = Vec::new();
        let events = determine_all_events(
            &s,
            &s,
            &hover,
            &focus,
            &fd,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        let drop = only(&events, EventType::FileDrop);
        assert_eq!(drop.target, node(1, 4));
    }

    /// A KeyDown carries the platform's auto-repeat verdict.
    ///
    /// The payload's `repeat` was hardcoded `false`, so a text field (which
    /// wants repeats) and a jump button (which does not) could not tell a held
    /// key from a fresh press — however carefully the backend had worked it
    /// out. X11 infers it from detectable auto-repeat, Wayland from its own
    /// client-side replay, Android from `KeyEvent.repeat_count`, macOS from
    /// `isARepeat` and Win32 from `lParam` bit 30; all five landed in
    /// `KeyboardState.is_repeat` and stopped there.
    #[test]
    fn a_keydown_carries_the_platforms_repeat_verdict() {
        use azul_core::events::EventData;

        for repeat in [false, true] {
            let previous = state();
            let mut current = state();
            current.keyboard_state.current_virtual_keycode = Some(VirtualKeyCode::A).into();
            current.keyboard_state.is_repeat = repeat;

            let events = run_plain(&current, &previous);
            let kd = only(&events, EventType::KeyDown);
            match kd.data {
                EventData::Keyboard(k) => assert_eq!(
                    k.repeat, repeat,
                    "KeyDown must report the platform's repeat verdict",
                ),
                ref other => panic!("KeyDown must carry keyboard data, got {other:?}"),
            }
        }
    }

    /// A RELEASE is never a repeat, even if the flag was left set.
    #[test]
    fn a_keyup_is_never_a_repeat() {
        use azul_core::events::EventData;

        let mut previous = state();
        previous.keyboard_state.current_virtual_keycode = Some(VirtualKeyCode::A).into();
        let mut current = state();
        // Deliberately still set: the KeyUp payload must not depend on the
        // backend having cleared it.
        current.keyboard_state.is_repeat = true;

        let events = run_plain(&current, &previous);
        let ku = only(&events, EventType::KeyUp);
        match ku.data {
            EventData::Keyboard(k) => assert!(!k.repeat, "a release is never a repeat"),
            ref other => panic!("KeyUp must carry keyboard data, got {other:?}"),
        }
    }

    /// `ModifiersChanged` fires when the held modifier set moves.
    ///
    /// The producer for it has been correct all along; what was missing is
    /// that NO backend ever wrote `keyboard_state.modifiers`. It is derived
    /// from `pressed_virtual_keycodes`, and the derived accessors
    /// (`shift_down()` and friends) were right — so shortcuts worked and the
    /// stored field stayed at its default, which made this diff compare two
    /// identical defaults and never fire.
    #[test]
    fn modifiers_changed_fires_when_the_held_modifier_set_moves() {
        let hover = HoverManager::new();
        let focus = FocusManager::new();
        let fd = FileDropManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();

        let before = state();
        let mut after = state();
        after
            .keyboard_state
            .pressed_virtual_keycodes
            .insert_hm_item(VirtualKeyCode::LShift);
        after.keyboard_state.sync_modifiers();

        assert!(
            after.keyboard_state.modifiers.shift,
            "sync_modifiers must carry the pressed set into the stored field",
        );

        let events = determine_all_events(
            &after,
            &before,
            &hover,
            &focus,
            &fd,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        assert_eq!(
            count(&events, EventType::ModifiersChanged),
            1,
            "pressing shift must emit exactly one ModifiersChanged",
        );

        // Holding it is not a change.
        let events = determine_all_events(
            &after,
            &after,
            &hover,
            &focus,
            &fd,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(1),
        );
        assert_eq!(
            count(&events, EventType::ModifiersChanged),
            0,
            "an unchanged modifier set must stay silent",
        );

        // And releasing it moves back.
        let events = determine_all_events(
            &before,
            &after,
            &hover,
            &focus,
            &fd,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(2),
        );
        assert_eq!(
            count(&events, EventType::ModifiersChanged),
            1,
            "releasing shift must emit ModifiersChanged too",
        );
    }

    /// Without the sync, the field stays default and the event cannot fire —
    /// this is the exact shape of the bug, kept as a test so a regression in
    /// the sync call sites shows up here rather than as silently dead events.
    #[test]
    fn an_unsynced_modifier_set_emits_nothing() {
        let hover = HoverManager::new();
        let focus = FocusManager::new();
        let fd = FileDropManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();

        let before = state();
        let mut after = state();
        after
            .keyboard_state
            .pressed_virtual_keycodes
            .insert_hm_item(VirtualKeyCode::LShift);
        // deliberately NOT synced

        assert!(
            after.keyboard_state.shift_down(),
            "the derived accessor sees the key — this is why the gap was invisible",
        );
        assert!(!after.keyboard_state.modifiers.shift);
        let events = determine_all_events(
            &after,
            &before,
            &hover,
            &focus,
            &fd,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        assert_eq!(count(&events, EventType::ModifiersChanged), 0);
    }

    // ==================================================================
    // determine_all_events - gestures (native injection)
    // ==================================================================

    fn pinch(scale: f32) -> GestureAndDragManager {
        let mut g = GestureAndDragManager::new();
        g.inject_native_gesture(NativeGestureEvent::Pinch(DetectedPinch {
            scale,
            center: LogicalPosition::new(0.0, 0.0),
            initial_distance: 0.0,
            current_distance: 0.0,
            duration_ms: 0,
            began: true,
            ended: false,
        }));
        g
    }

    fn rotation(angle_radians: f32) -> GestureAndDragManager {
        let mut g = GestureAndDragManager::new();
        g.inject_native_gesture(NativeGestureEvent::Rotation(DetectedRotation {
            angle_radians,
            center: LogicalPosition::new(0.0, 0.0),
            duration_ms: 0,
        }));
        g
    }

    /// A node-drag active + a source recorded: Drag / DragEnd fire on the
    /// SOURCE for the whole gesture, even after the cursor moved onto a
    /// different node. This is the "the drag no longer stops when the
    /// cursor leaves the dragged element" guarantee.
    fn dragging_from(source: DomNodeId) -> GestureAndDragManager {
        use azul_core::drag::{DragContext, DragData};
        let mut g = GestureAndDragManager::new();
        g.active_drag = Some(DragContext::node_drag(
            source.dom,
            source.node.into_crate_internal().unwrap(),
            LogicalPosition::new(5.0, 5.0),
            DragData::new(),
            1,
        ));
        g.set_drag_source_node(source);
        g
    }

    #[test]
    fn drag_and_drag_end_fire_on_the_source_not_the_node_under_the_cursor() {
        let source = node(0, 1);
        let over = node(0, 9); // the cursor is over a DIFFERENT node now
                               // The hover reports node 9 as current; the drag moved (pos changed).
        let hover = hover_with(hits(&[(0, 1)]), hits(&[(0, 9)]));
        let mut prev = cursor_at(5.0, 5.0);
        prev.mouse_state.left_down = true;
        let mut cur = cursor_at(400.0, 400.0);
        cur.mouse_state.left_down = true; // still held → this is a Drag move
        let g = dragging_from(source);

        let drag = only(&run(&cur, &prev, &hover, Some(&g), None), EventType::Drag);
        assert_eq!(
            drag.target, source,
            "Drag sticks to the source, not {over:?}"
        );

        // Release: DragEnd on the source; Drop (node-drag) on the hover.
        let up_prev = {
            let mut s = cursor_at(400.0, 400.0);
            s.mouse_state.left_down = true;
            s
        };
        let up_cur = cursor_at(400.0, 400.0); // left_down false = release
        let ev = run(&up_cur, &up_prev, &hover, Some(&g), None);
        assert_eq!(
            only(&ev, EventType::DragEnd).target,
            source,
            "DragEnd on the source"
        );
        assert_eq!(
            only(&ev, EventType::Drop).target,
            over,
            "Drop on the node under the cursor"
        );
    }

    /// A drag that a finger began ends when the finger lifts: the touch points are not a button of the mouse state, so only the
    /// release of a button ended a drag before. No drop follows where the finger is not the mouse of the window (no button goes up).
    #[test]
    fn a_finger_that_lifts_ends_the_drag_it_began() {
        use azul_core::window::{TouchPoint, TouchPointVec, TouchToolType, PRIMARY_POINTER_SEAT};
        let source = node(0, 1);
        let hover = hover_with(hits(&[(0, 1)]), hits(&[(0, 9)]));
        let finger = |id: u64| TouchPoint {
            id,
            seat_id: PRIMARY_POINTER_SEAT,
            position: LogicalPosition::new(5.0, 5.0),
            force: 0.5,
            major: 0.0,
            minor: 0.0,
            orientation_rad: 0.0,
            tool_type: TouchToolType::Unknown,
        };
        let touching = |ids: &[u64]| {
            let mut s = cursor_at(5.0, 5.0);
            s.touch_state.touch_points = TouchPointVec::from_vec(ids.iter().map(|id| finger(*id)).collect());
            s.touch_state.num_touches = ids.len();
            s
        };
        let g = dragging_from(source);

        let lifted = run(&touching(&[]), &touching(&[1]), &hover, Some(&g), None);
        assert_eq!(only(&lifted, EventType::DragEnd).target, source, "DragEnd on the source");
        assert_eq!(count(&lifted, EventType::Drop), 0, "no drop for a finger");

        let held = run(&touching(&[1]), &touching(&[1]), &hover, Some(&g), None);
        assert_eq!(count(&held, EventType::DragEnd), 0, "a finger that stays does not end it");

        let one_of_two = run(&touching(&[2]), &touching(&[1, 2]), &hover, Some(&g), None);
        assert_eq!(count(&one_of_two, EventType::DragEnd), 0, "the last finger to lift ends it");
    }

    /// Windows makes a mouse of the finger and tells both, the lift first and the release of the button in a message of its own. The
    /// drag ends once, with the button, and drops on the node under the mouse.
    ///
    /// Mutation: the lift ends the drag while the button is held: `DragEnd` comes with the lift, and no `Drop` at all.
    #[test]
    fn a_finger_that_lifts_before_its_button_ends_the_drag_with_the_button() {
        use azul_core::window::{TouchPoint, TouchPointVec, TouchToolType, PRIMARY_POINTER_SEAT};
        let source = node(0, 1);
        let hover = hover_with(hits(&[(0, 1)]), hits(&[(0, 9)]));
        let mut held = cursor_at(5.0, 5.0);
        held.mouse_state.left_down = true;
        let mut touching = held.clone();
        touching.touch_state.touch_points = TouchPointVec::from_vec(vec![TouchPoint {
            id: 3,
            seat_id: PRIMARY_POINTER_SEAT,
            position: LogicalPosition::new(5.0, 5.0),
            force: 0.5,
            major: 0.0,
            minor: 0.0,
            orientation_rad: 0.0,
            tool_type: TouchToolType::Finger,
        }]);
        touching.touch_state.num_touches = 1;
        let g = dragging_from(source);

        let lifted = run(&held, &touching, &hover, Some(&g), None);
        assert_eq!(
            count(&lifted, EventType::DragEnd),
            0,
            "the button is still held"
        );
        assert_eq!(count(&lifted, EventType::Drop), 0);

        // The right button of a real mouse is no button of the finger: that drag ends with the lift.
        let mut other_button = touching.clone();
        other_button.mouse_state.left_down = false;
        other_button.mouse_state.right_down = true;
        let mut other_button_lifted = held.clone();
        other_button_lifted.mouse_state = other_button.mouse_state;
        let lifted = run(&other_button_lifted, &other_button, &hover, Some(&g), None);
        assert_eq!(count(&lifted, EventType::DragEnd), 1);

        let released = run(&cursor_at(5.0, 5.0), &held, &hover, Some(&g), None);
        assert_eq!(only(&released, EventType::DragEnd).target, source);
        assert_eq!(
            only(&released, EventType::Drop).target,
            node(0, 9),
            "the node under the mouse"
        );
    }

    /// The first finger is the mouse of the window, and the lift of a finger that dragged releases the button over nothing (it is
    /// no click). What it dragged is dropped on the node under the FINGER. A drag the system took away drops nothing, and its
    /// source still hears that it is over.
    #[test]
    fn what_a_finger_drags_is_dropped_on_the_node_under_the_finger() {
        use azul_core::window::{TouchPoint, TouchPointVec, TouchToolType, PRIMARY_POINTER_SEAT};
        let source = node(0, 1);
        let mut hover = hover_with(hits(&[(0, 1)]), FullHitTest::empty(None));
        hover.push_hit_test(InputPointId::Touch(3), hits(&[(0, 7)]));
        let mut held = cursor_at(5.0, 5.0);
        held.mouse_state.left_down = true;
        held.touch_state.touch_points = TouchPointVec::from_vec(vec![TouchPoint {
            id: 3,
            seat_id: PRIMARY_POINTER_SEAT,
            position: LogicalPosition::new(5.0, 5.0),
            force: 0.5,
            major: 0.0,
            minor: 0.0,
            orientation_rad: 0.0,
            tool_type: TouchToolType::Unknown,
        }]);
        held.touch_state.num_touches = 1;
        let mut lifted = state();
        lifted.mouse_state.cursor_position =
            CursorPosition::OutOfWindow(LogicalPosition::new(5.0, 5.0));

        let mut g = dragging_from(source);
        let told = run(&lifted, &held, &hover, Some(&g), None);
        assert_eq!(only(&told, EventType::DragEnd).target, source);
        assert_eq!(
            only(&told, EventType::Drop).target,
            node(0, 7),
            "the node under the finger"
        );
        assert_eq!(count(&told, EventType::Click), 0, "a drag is no click");

        g.cancel_drag_at_its_release();
        let taken = run(&lifted, &held, &hover, Some(&g), None);
        assert_eq!(
            only(&taken, EventType::DragEnd).target,
            source,
            "the source hears the end"
        );
        assert_eq!(count(&taken, EventType::Drop), 0, "nothing is dropped");
    }

    /// A drag that passes the threshold with its first long step has left the node it began on. The `DragStart` still fires on the node
    /// the button went down on, as a drag that takes short steps does.
    #[test]
    fn a_drag_start_fires_on_the_node_that_was_pressed_when_the_first_step_is_long() {
        let pressed = node(0, 1);
        let under_the_cursor = node(0, 9);
        let hover = hover_with_press(hits(&[(0, 1)]), hits(&[(0, 9)]), pressed);
        let mut g = GestureAndDragManager::new();
        g.start_input_session(
            LogicalPosition::new(5.0, 5.0),
            ts(0),
            1,
            WindowPosition::Uninitialized,
            LogicalPosition::new(5.0, 5.0),
        );
        g.record_input_sample(LogicalPosition::new(5.0, 100.0), ts(1), 1, LogicalPosition::new(5.0, 100.0));
        let held = |y: f32| {
            let mut s = cursor_at(5.0, y);
            s.mouse_state.left_down = true;
            s
        };
        let start = only(&run(&held(100.0), &held(5.0), &hover, Some(&g), None), EventType::DragStart);
        assert_eq!(start.target, pressed, "not the node under the cursor, {under_the_cursor:?}");
    }

    /// A finger moves before the system has pressed the button for it (Windows), or a second finger goes on after the first has
    /// lifted. No button is held, so nothing was picked up. The drag begins with the button, on the node that it pressed.
    ///
    /// Mutation: `detect_drag` alone decides: the node under the old place of the mouse is dragged.
    #[test]
    fn no_drag_starts_before_a_button_is_held() {
        let pressed = node(0, 1);
        let mut g = GestureAndDragManager::new();
        g.start_input_session(
            LogicalPosition::new(5.0, 5.0),
            ts(0),
            1,
            WindowPosition::Uninitialized,
            LogicalPosition::new(5.0, 5.0),
        );
        g.record_input_sample(
            LogicalPosition::new(5.0, 100.0),
            ts(1),
            1,
            LogicalPosition::new(5.0, 100.0),
        );
        assert!(g.detect_drag().is_some(), "the finger has moved far enough");

        let old_place_of_the_mouse = hover_with(hits(&[(0, 9)]), hits(&[(0, 9)]));
        let up = cursor_at(300.0, 300.0);
        let told = run(&up, &up, &old_place_of_the_mouse, Some(&g), None);
        assert_eq!(count(&told, EventType::DragStart), 0, "nothing is held");

        let mut down = cursor_at(5.0, 100.0);
        down.mouse_state.left_down = true;
        let hover = hover_with_press(hits(&[(0, 1)]), hits(&[(0, 1)]), pressed);
        let told = run(&down, &up, &hover, Some(&g), None);
        assert_eq!(only(&told, EventType::DragStart).target, pressed);
    }

    #[test]
    fn a_finished_drag_stops_reporting_a_source() {
        // The getter is gated on an active drag: once it ends, no stale source.
        let mut g = dragging_from(node(0, 1));
        assert_eq!(g.drag_source_node(), Some(node(0, 1)));
        g.active_drag = None;
        assert_eq!(g.drag_source_node(), None);
    }

    #[test]
    fn pinch_scale_below_one_is_pinch_in_at_and_above_one_is_pinch_out() {
        let s = state();
        for (scale, expected) in [
            (0.0_f32, EventType::PinchIn),
            (0.999_999, EventType::PinchIn),
            (f32::NEG_INFINITY, EventType::PinchIn),
            (1.0, EventType::PinchOut),
            (1.000_001, EventType::PinchOut),
            (f32::INFINITY, EventType::PinchOut),
        ] {
            let g = pinch(scale);
            let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
            assert_eq!(count(&events, expected), 1, "scale {scale} -> {expected:?}");
        }
    }

    #[test]
    fn pinch_scale_nan_is_deterministic_and_does_not_panic() {
        // `pinch.scale < 1.0` is false for NaN, so NaN classifies as PinchOut.
        // The point is that it is *deterministic* and never panics.
        let s = state();
        let g = pinch(f32::NAN);
        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&events, EventType::PinchOut), 1);
        assert_eq!(count(&events, EventType::PinchIn), 0);
    }

    #[test]
    fn rotation_sign_selects_the_direction_including_signed_zero_and_nan() {
        let s = state();
        for (angle, expected) in [
            (0.1_f32, EventType::RotateClockwise),
            (f32::INFINITY, EventType::RotateClockwise),
            (-0.1, EventType::RotateCounterClockwise),
            (0.0, EventType::RotateCounterClockwise),
            (-0.0, EventType::RotateCounterClockwise),
            (f32::NAN, EventType::RotateCounterClockwise),
            (f32::NEG_INFINITY, EventType::RotateCounterClockwise),
        ] {
            let g = rotation(angle);
            let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
            assert_eq!(count(&events, expected), 1, "angle {angle} -> {expected:?}");
        }
    }

    #[test]
    fn every_swipe_direction_maps_to_its_own_event_type() {
        let s = state();
        for (dir, expected) in [
            (GestureDirection::Left, EventType::SwipeLeft),
            (GestureDirection::Right, EventType::SwipeRight),
            (GestureDirection::Up, EventType::SwipeUp),
            (GestureDirection::Down, EventType::SwipeDown),
        ] {
            let mut g = GestureAndDragManager::new();
            g.inject_native_gesture(NativeGestureEvent::Swipe(dir));
            let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
            assert_eq!(count(&events, expected), 1, "{dir:?} -> {expected:?}");
            assert_eq!(events.len(), 1);
        }
    }

    #[test]
    fn long_press_is_suppressed_once_the_callback_ran() {
        let s = state();
        for (invoked, expected) in [(false, 1_usize), (true, 0)] {
            let mut g = GestureAndDragManager::new();
            g.inject_native_gesture(NativeGestureEvent::LongPress(DetectedLongPress {
                position: LogicalPosition::new(1.0, 1.0),
                duration_ms: u64::MAX,
                callback_invoked: invoked,
                session_id: 0,
            }));
            let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
            assert_eq!(count(&events, EventType::LongPress), expected);
        }
    }

    #[test]
    fn a_double_click_fires_exactly_one_event() {
        let s = state();
        let mut g = GestureAndDragManager::new();
        g.inject_native_gesture(NativeGestureEvent::DoubleClick);
        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&events, EventType::DoubleClick), 1);
    }

    /// Two complete press/release cycles at the same spot, the way the shell
    /// records them (`record_gesture_input` -> `start_input_session` /
    /// `end_current_session`).
    fn manager_after_a_real_double_click() -> GestureAndDragManager {
        let mut g = GestureAndDragManager::new();
        // 6 ticks == 100 ms at the nominal 60 fps `SystemTick` rate, well
        // inside the 500 ms double-click window.
        for tick in [0_u64, 6] {
            g.start_input_session(
                LogicalPosition::new(40.0, 12.0),
                ts(tick),
                1,
                WindowPosition::Uninitialized,
                LogicalPosition::new(40.0, 12.0),
            );
            g.end_current_session();
        }
        g
    }

    fn left_down_at(x: f32, y: f32) -> FullWindowState {
        let mut s = cursor_at(x, y);
        s.mouse_state.left_down = true;
        s
    }

    #[test]
    fn a_double_click_is_raised_by_the_release_that_completes_it() {
        let g = manager_after_a_real_double_click();
        let events = run(
            &cursor_at(40.0, 12.0),
            &left_down_at(40.0, 12.0),
            &HoverManager::new(),
            Some(&g),
            None,
        );
        assert_eq!(count(&events, EventType::DoubleClick), 1);
    }

    #[test]
    fn a_completed_double_click_is_not_raised_again_by_a_later_pass() {
        // `detect_double_click()` is a pure predicate over the two most recent
        // ENDED sessions, and nothing consumes them — they stay the newest pair
        // until the next PRESS. Every pass after the release therefore used to
        // raise the SAME double-click again: the recursion inside
        // `process_window_events` (which advances `previous_window_state` but
        // not the gesture manager) fires immediately, a mouse move fires later.
        // Because the `-azul-app-region: drag` handler TOGGLES `flags.frame`,
        // that is a window that maximizes and instantly restores itself.
        let g = manager_after_a_real_double_click();
        let released = cursor_at(40.0, 12.0);

        // 1. The recursion: previous == current, so no button transition at all.
        let recursed = run(&released, &released, &HoverManager::new(), Some(&g), None);
        assert_eq!(
            count(&recursed, EventType::DoubleClick),
            0,
            "the same double-click was raised again on re-entry: {recursed:?}"
        );

        // 2. A later pass carrying an unrelated change (the cursor moved).
        let moved = run(
            &cursor_at(41.0, 13.0),
            &released,
            &HoverManager::new(),
            Some(&g),
            None,
        );
        assert_eq!(
            count(&moved, EventType::DoubleClick),
            0,
            "the same double-click was raised again on a mouse move: {moved:?}"
        );
    }

    #[test]
    fn a_fresh_gesture_manager_produces_no_gesture_events() {
        let s = state();
        let g = GestureAndDragManager::new();
        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert!(events.is_empty(), "got {events:?}");
    }

    #[test]
    fn gesture_events_target_the_hovered_node() {
        let s = state();
        let hm = hover_with(hits(&[(3, 12)]), hits(&[(3, 12)]));
        let g = pinch(0.5);
        let events = run(&s, &s, &hm, Some(&g), None);
        let e = only(&events, EventType::PinchIn);
        assert_eq!(e.target, node(3, 12));
    }

    // ==================================================================
    // determine_all_events - pen / stylus diffing
    // ==================================================================

    #[test]
    fn pen_events_require_the_pending_flag() {
        let s = state();
        let mut g = GestureAndDragManager::new();
        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            0.5,
            (0.0, 0.0),
            true,
            false,
            false,
            1,
        );
        g.clear_pen_event_pending();

        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&events, EventType::PenEnter), 0);
        assert_eq!(count(&events, EventType::PenDown), 0);
    }

    #[test]
    fn pen_entering_proximity_emits_pen_enter() {
        let s = state();
        let mut g = GestureAndDragManager::new();
        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            0.0,
            (0.0, 0.0),
            false,
            false,
            false,
            1,
        );
        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&events, EventType::PenEnter), 1);
        assert_eq!(count(&events, EventType::PenLeave), 0);
    }

    #[test]
    fn pen_leaving_proximity_emits_pen_leave() {
        let s = state();
        let mut g = GestureAndDragManager::new();
        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            0.0,
            (0.0, 0.0),
            false,
            false,
            false,
            1,
        );
        g.clear_pen_state();
        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&events, EventType::PenLeave), 1);
        assert_eq!(count(&events, EventType::PenEnter), 0);
    }

    #[test]
    fn pen_contact_transitions_emit_pen_down_then_pen_up() {
        let s = state();
        let mut g = GestureAndDragManager::new();
        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            0.0,
            (0.0, 0.0),
            false,
            false,
            false,
            1,
        );
        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            1.0,
            (0.0, 0.0),
            true,
            false,
            false,
            1,
        );
        let down = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&down, EventType::PenDown), 1);
        assert_eq!(
            count(&down, EventType::PenMove),
            0,
            "position did not change"
        );

        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            0.0,
            (0.0, 0.0),
            false,
            false,
            false,
            1,
        );
        let up = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&up, EventType::PenUp), 1);
        assert_eq!(count(&up, EventType::PenDown), 0);
    }

    #[test]
    fn pen_movement_emits_pen_move() {
        let s = state();
        let mut g = GestureAndDragManager::new();
        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            1.0,
            (0.0, 0.0),
            true,
            false,
            false,
            1,
        );
        g.update_pen_state(
            LogicalPosition::new(40.0, 90.0),
            1.0,
            (0.0, 0.0),
            true,
            false,
            false,
            1,
        );
        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&events, EventType::PenMove), 1);
    }

    #[test]
    fn a_pen_stuck_at_nan_does_not_emit_a_phantom_pen_move() {
        // LogicalPosition::eq quantizes NaN to a single sentinel, so NaN == NaN
        // and a stuck-at-NaN pen must stay quiet instead of firing every frame.
        let s = state();
        let mut g = GestureAndDragManager::new();
        let nan = LogicalPosition::new(f32::NAN, f32::NAN);
        g.update_pen_state(nan, 1.0, (f32::NAN, f32::NAN), true, false, false, 1);
        g.update_pen_state(nan, 1.0, (f32::NAN, f32::NAN), true, false, false, 1);
        let events = run(&s, &s, &HoverManager::new(), Some(&g), None);
        assert_eq!(count(&events, EventType::PenMove), 0);
        assert!(events.is_empty(), "got {events:?}");
    }

    #[test]
    fn a_pen_in_contact_emits_touch_move_when_the_cursor_moves() {
        let mut g = GestureAndDragManager::new();
        g.update_pen_state(
            LogicalPosition::new(1.0, 1.0),
            1.0,
            (0.0, 0.0),
            true,
            false,
            false,
            1,
        );
        g.clear_pen_event_pending(); // isolate the TouchMove path from PenEnter

        let events = run(
            &cursor_at(50.0, 50.0),
            &cursor_at(10.0, 10.0),
            &HoverManager::new(),
            Some(&g),
            None,
        );
        assert_eq!(count(&events, EventType::TouchMove), 1);
    }

    // ==================================================================
    // determine_all_events - manager providers + dedup
    // ==================================================================

    #[test]
    fn provider_events_are_appended_and_deduplicated() {
        let s = state();
        let hover = HoverManager::new();
        let focus = FocusManager::new();
        let file_drop = FileDropManager::new();
        let target = node(0, 42);
        let provider = StaticProvider(vec![
            ev(EventType::Scroll, target, 2),
            ev(EventType::Scroll, target, 8),
            ev(EventType::KeyDown, target, 1),
        ]);
        let providers: Vec<&dyn EventProvider> = vec![&provider];

        let events = determine_all_events(
            &s,
            &s,
            &hover,
            &focus,
            &file_drop,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        assert_eq!(events.len(), 2);
        assert_eq!(only(&events, EventType::Scroll).timestamp, ts(8));
    }

    #[test]
    fn a_provider_can_collide_with_a_wheel_scroll_on_the_same_node() {
        let s = state();
        let hover = HoverManager::new();
        let focus = FocusManager::new();
        let file_drop = FileDropManager::new();
        // Same (root, Scroll) slot as the wheel-generated event.
        let provider = StaticProvider(vec![ev(EventType::Scroll, root(), u64::MAX)]);
        let providers: Vec<&dyn EventProvider> = vec![&provider];

        let events = determine_all_events(
            &s,
            &s,
            &hover,
            &focus,
            &file_drop,
            None,
            &providers,
            Some(LogicalPosition::new(0.0, -1.0)),
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        assert_eq!(count(&events, EventType::Scroll), 1);
        assert_eq!(
            events[0].timestamp,
            ts(u64::MAX),
            "dedup keeps the later timestamp"
        );
    }

    #[test]
    fn a_completely_idle_frame_produces_nothing() {
        let s = state();
        let g = GestureAndDragManager::new();
        let hover = HoverManager::new();
        let focus = FocusManager::new();
        let file_drop = FileDropManager::new();
        let empty = StaticProvider(Vec::new());
        let providers: Vec<&dyn EventProvider> = vec![&empty];
        let events = determine_all_events(
            &s,
            &s,
            &hover,
            &focus,
            &file_drop,
            Some(&g),
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            ts(0),
        );
        assert!(events.is_empty(), "got {events:?}");
    }
}

/// Guards of audit area A6.
#[cfg(test)]
mod audit_a6_tests {
    use azul_core::hit_test::{FullHitTest, HitTest, HitTestItem};

    use super::*;
    use crate::managers::{
        file_drop::FileDropManager,
        focus_cursor::FocusManager,
        hover::{HoverManager, InputPointId},
    };

    /// A hit test over `node` of the root dom.
    fn over(node: usize) -> FullHitTest {
        let mut ht = FullHitTest::empty(None);
        ht.hovered_nodes
            .entry(DomId { inner: 0 })
            .or_insert_with(HitTest::empty)
            .regular_hit_test_nodes
            .insert(
                NodeId::new(node),
                HitTestItem {
                    point_in_viewport: LogicalPosition::new(0.0, 0.0),
                    point_relative_to_item: Default::default(),
                    is_focusable: false,
                    is_virtual_view_hit: None,
                    hit_depth: 0,
                },
            );
        ht
    }

    /// One event pass over a window whose state did not change (a key pass
    /// would add its key events; the hover part is the same).
    fn pass(hover: &HoverManager) -> Vec<SyntheticEvent> {
        let state = FullWindowState::default();
        let focus = FocusManager::new();
        let file_drop = FileDropManager::new();
        let providers: Vec<&dyn EventProvider> = Vec::new();
        determine_all_events(
            &state,
            &state,
            hover,
            &focus,
            &file_drop,
            None,
            &providers,
            None,
            azul_core::window::PRIMARY_POINTER_SEAT,
            Instant::Tick(SystemTick::new(0)),
        )
    }

    /// The four events of a hover change: enter, leave, over, out.
    fn hover_events(events: &[SyntheticEvent]) -> usize {
        events
            .iter()
            .filter(|e| {
                matches!(
                    e.event_type,
                    EventType::MouseEnter
                        | EventType::MouseLeave
                        | EventType::MouseOver
                        | EventType::MouseOut
                )
            })
            .count()
    }

    /// A6-09: the pointer moved from node 3 to node 7 (two hit tests). The
    /// pass of that move is told (enter 7, leave 3, over 7, out 3) and takes
    /// it; a pass that follows without a new hit test - a key, a window
    /// event, the re-run after a callback rebuilt the DOM - is told nothing,
    /// where it used to get the same four events again, every time. The next
    /// hit test is news again.
    /// Mutation: the `hover_change_pending` gate removed from
    /// `determine_all_events` (or `push_hit_test` not marking the point)
    /// fails the second (the third) assertion.
    #[test]
    fn a_hover_change_is_told_once_per_hit_test() {
        let mut hover = HoverManager::new();
        hover.push_hit_test(InputPointId::Mouse, over(3));
        hover.push_hit_test(InputPointId::Mouse, over(7));
        assert_eq!(hover_events(&pass(&hover)), 4, "the move's own pass");

        hover.mark_hover_changes_delivered();
        assert_eq!(hover_events(&pass(&hover)), 0, "a pass without a new hit test");
        assert_eq!(hover_events(&pass(&hover)), 0, "and the one after it");

        hover.push_hit_test(InputPointId::Mouse, over(3));
        assert_eq!(hover_events(&pass(&hover)), 4, "back over node 3: news again");
        hover.mark_hover_changes_delivered();
        // A hit test that finds the same node is a new frame and no change.
        hover.push_hit_test(InputPointId::Mouse, over(3));
        assert_eq!(hover_events(&pass(&hover)), 0);
    }

    /// A manager whose host never marks a delivery (one fed by hand, the
    /// e2e runner) is told about its two newest frames on every ask, as it
    /// was.
    #[test]
    fn a_manager_nobody_marks_answers_as_before() {
        let mut hover = HoverManager::new();
        hover.push_hit_test(InputPointId::Mouse, over(3));
        hover.push_hit_test(InputPointId::Mouse, over(7));
        assert_eq!(hover_events(&pass(&hover)), 4);
        assert_eq!(hover_events(&pass(&hover)), 4);
    }
}

#[cfg(test)]
#[path = "system_style_notice_test.rs"]
mod system_style_notice_test;
