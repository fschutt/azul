//! macOS Event handling - converts NSEvent to Azul events and dispatches callbacks.

use azul_core::{
    callbacks::LayoutCallbackInfo,
    dom::{DomId, NodeId, ScrollbarOrientation},
    events::{EventFilter, MouseButton, ProcessEventResult},
    geom::{LogicalPosition, PhysicalPositionI32},
    hit_test::{CursorTypeHitTest, FullHitTest},
    window::{
        CursorPosition, KeyboardState, MouseCursorType, MouseState, OptionMouseCursorType,
        VirtualKeyCode, WindowFrame,
    },
};
use azul_layout::{
    callbacks::CallbackInfo,
    managers::{
        hover::InputPointId,
        scroll_state::{ScrollbarComponent, ScrollbarHit},
    },
    solver3::display_list::DisplayList,
    window::LayoutWindow,
    window_state::FullWindowState,
};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::NSPoint;

use super::{super::common::debug_server::LogCategory, MacOSWindow};
// Keycode table lives in `common` so it is tested on every host (macOS builds don't run in CI).
use super::keyboard_layout::virtual_key_for_keycode as convert_keycode;
// Re-export common types
pub(super) use crate::desktop::shell2::common::event::HitTestNode;
// Import V2 cross-platform event processing trait
use crate::desktop::shell2::common::event::{
    PlatformWindow, BUTTON_STATE_LEFT, BUTTON_STATE_MIDDLE, BUTTON_STATE_NONE, BUTTON_STATE_RIGHT,
};
use crate::{log_debug, log_error, log_info, log_trace, log_warn};

// macOS hardware keycodes for modifier keys
const MACOS_KEYCODE_LSHIFT: u16 = 0x38;
const MACOS_KEYCODE_LCONTROL: u16 = 0x3B;
const MACOS_KEYCODE_LALT: u16 = 0x3A;
const MACOS_KEYCODE_LWIN: u16 = 0x37;
const MACOS_KEYCODE_RSHIFT: u16 = 0x3C;
const MACOS_KEYCODE_RCONTROL: u16 = 0x3E;
const MACOS_KEYCODE_RALT: u16 = 0x3D;
const MACOS_KEYCODE_RWIN: u16 = 0x36;
const MACOS_KEYCODE_CAPSLOCK: u16 = 0x39;

/// Device-dependent modifier masks (IOKit `IOLLEvent.h`) in the low 16 bits of `modifierFlags`.
/// Needed to distinguish left/right keys and detect individual releases when the opposite twin
/// keeps the device-independent class flag set.
const NX_DEVICE_LCONTROL: usize = 0x0000_0001;
const NX_DEVICE_LSHIFT: usize = 0x0000_0002;
const NX_DEVICE_RSHIFT: usize = 0x0000_0004;
const NX_DEVICE_LWIN: usize = 0x0000_0008;
const NX_DEVICE_RWIN: usize = 0x0000_0010;
const NX_DEVICE_LALT: usize = 0x0000_0020;
const NX_DEVICE_RALT: usize = 0x0000_0040;
const NX_DEVICE_RCONTROL: usize = 0x0000_2000;

fn button_to_flags(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => BUTTON_STATE_LEFT,
        MouseButton::Right => BUTTON_STATE_RIGHT,
        MouseButton::Middle => BUTTON_STATE_MIDDLE,
        _ => BUTTON_STATE_NONE,
    }
}

/// Converts macOS bottom-left window coordinates to Azul top-left logical coordinates.
#[inline]
pub(super) fn macos_to_azul_coords(location: NSPoint, window_height: f32) -> LogicalPosition {
    LogicalPosition::new(location.x as f32, window_height - location.y as f32)
}

/// Maps `NSEvent` scroll/momentum phase to [`azul_core::events::ScrollPhase`].
pub(super) fn scroll_phase_of(
    phase: objc2_app_kit::NSEventPhase,
) -> azul_core::events::ScrollPhase {
    use azul_core::events::ScrollPhase;
    use objc2_app_kit::NSEventPhase;
    if phase == NSEventPhase::Began {
        ScrollPhase::Began
    } else if phase == NSEventPhase::Changed || phase == NSEventPhase::Stationary {
        ScrollPhase::Changed
    } else if phase == NSEventPhase::Ended || phase == NSEventPhase::Cancelled {
        ScrollPhase::Ended
    } else {
        ScrollPhase::None
    }
}

/// Result of processing a macOS event, determining redraw, relayout, or window close actions.
///
/// Maps from `azul_core::events::ProcessEventResult` for consumption by `macos/mod.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EventProcessResult {
    /// No action needed
    DoNothing,
    /// Request redraw with existing display list (scroll offset change, etc.)
    RequestRedraw,
    /// Regenerate display list from existing layout tree (text edit, no DOM rebuild)
    UpdateDisplayList,
    /// Restyle or runtime edit changed layout properties; re-run layout on the existing `StyledDom`
    /// via `incremental_relayout()` without invoking `layout_callback`.
    RegenerateLayoutIncremental,
    /// Full DOM rebuild needed (layout callback will be re-invoked)
    RegenerateDisplayList,
    /// Window should close
    CloseWindow,
}

impl MacOSWindow {
    /// Convert ProcessEventResult to platform-specific EventProcessResult
    #[inline]
    fn convert_process_result(result: azul_core::events::ProcessEventResult) -> EventProcessResult {
        use azul_core::events::ProcessEventResult as PER;
        match result {
            PER::DoNothing => EventProcessResult::DoNothing,
            PER::ShouldReRenderCurrentWindow => EventProcessResult::RequestRedraw,
            PER::ShouldUpdateDisplayListCurrentWindow => EventProcessResult::UpdateDisplayList,
            PER::UpdateHitTesterAndProcessAgain => EventProcessResult::RegenerateDisplayList,
            // Route restyle relayouts to incremental_relayout() instead of full DOM regeneration.
            PER::ShouldIncrementalRelayout => EventProcessResult::RegenerateLayoutIncremental,
            PER::ShouldRegenerateDomCurrentWindow => EventProcessResult::RegenerateDisplayList,
            PER::ShouldRegenerateDomAllWindows => EventProcessResult::RegenerateDisplayList,
        }
    }

    /// Converts a `ProcessEventResult` and fans `ShouldRegenerateDomAllWindows` out to all other
    /// registered windows before the local enum drops all-windows scope.
    fn convert_result_with_fanout(
        &mut self,
        result: azul_core::events::ProcessEventResult,
    ) -> EventProcessResult {
        use azul_core::events::ProcessEventResult as PER;
        if result == PER::ShouldRegenerateDomAllWindows {
            let self_ptr = self as *mut MacOSWindow;
            for wptr in super::registry::get_all_window_ptrs() {
                if wptr == self_ptr {
                    continue; // self is handled by the returned result
                }
                let w = unsafe { &mut *wptr };
                w.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                w.request_redraw();
            }
        }
        Self::convert_process_result(result)
    }

    // `route_pointer_press`, `route_pointer_move`, and `end_scrollbar_drag` come from
    // `PlatformWindow` (`azul_layout::press_router`); this file adds only the macOS result fan-out.

    /// Process a mouse button down event.
    pub fn handle_mouse_down(
        &mut self,
        event: &NSEvent,
        button: MouseButton,
    ) -> EventProcessResult {
        let location = unsafe { event.locationInWindow() };
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);

        // A press on azul's own content (a `WKWebView` takes its own) gives
        // the keyboard back to the render view if a web view held it.
        self.reclaim_keyboard_from_webviews();

        // Route through the shared press router first (scrollbar, then content) before mutating state.
        if let Some(result) = PlatformWindow::route_pointer_press(
            self,
            position,
            button,
            "macos.handle_mouse_down.scrollbar_click",
        ) {
            return self.convert_result_with_fanout(result);
        }

        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_mouse_down");

        // Update mouse state
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);

        // Set appropriate button flag
        match button {
            MouseButton::Left => self.common.mouse_state_mut().left_down = true,
            MouseButton::Right => self.common.mouse_state_mut().right_down = true,
            MouseButton::Middle => self.common.mouse_state_mut().middle_down = true,
            _ => {}
        }

        // Record input sample for gesture detection (button down starts new session)
        self.record_input_sample(position, button_to_flags(button), true, false, None);

        // Perform hit testing and update last_hit_test
        self.update_hit_test(position);

        // Feed Wacom/pen pressure+tilt (tablet events arrive as mouse events).
        self.feed_tablet_pen(event, position, true);

        // Dispatch via V2 cross-platform event system (hit-test diffing and callback propagation).
        let result = self.process_window_events(0);

        self.convert_result_with_fanout(result)
    }

    /// Process a mouse button up event.
    pub fn handle_mouse_up(&mut self, event: &NSEvent, button: MouseButton) -> EventProcessResult {
        let location = unsafe { event.locationInWindow() };
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);
        self.release_button(position, button, Some(event))
    }

    /// Releases `button` at the current cursor location when a native menu tracking loop consumed
    /// the OS mouse-up event.
    pub fn release_button_taken_by_menu(&mut self, button: MouseButton) -> EventProcessResult {
        let location = self.window.mouseLocationOutsideOfEventStream();
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);
        self.release_button(position, button, None)
    }

    /// The release pass of `button` at `position`; `event` is the OS's release, when there was
    /// one.
    pub(super) fn release_button(
        &mut self,
        position: LogicalPosition,
        button: MouseButton,
        event: Option<&NSEvent>,
    ) -> EventProcessResult {
        // End any active scrollbar drag first so the latched button state is cleared.
        let scrollbar_release = PlatformWindow::end_scrollbar_drag(
            self,
            position,
            button,
            "macos.handle_mouse_up.scrollbar_drag",
        );
        if let Some(result) = scrollbar_release {
            return self.convert_result_with_fanout(result);
        }

        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_mouse_up");

        // Update mouse state - clear appropriate button flag
        match button {
            MouseButton::Left => self.common.mouse_state_mut().left_down = false,
            MouseButton::Right => self.common.mouse_state_mut().right_down = false,
            MouseButton::Middle => self.common.mouse_state_mut().middle_down = false,
            _ => {}
        }

        // Record input sample for gesture detection (button up ends session)
        self.record_input_sample(position, button_to_flags(button), false, true, None);

        // Perform hit testing and update last_hit_test
        self.update_hit_test(position);

        // Feed Wacom/pen state on tablet events (pen tip lifted = not in contact).
        if let Some(event) = event {
            self.feed_tablet_pen(event, position, false);
        }

        // Queue right-click context menu for presentation after `&mut MacOSWindow` is dropped;
        // running a nested NSMenu tracking loop here would allow timers to alias `&mut self`, and
        // returning early would skip dispatching MouseUp(Right).
        if button == MouseButton::Right {
            // Resolve the front-most ancestor node carrying a context menu.
            self.resolve_context_menu(position);
        }

        // Use V2 cross-platform event system - automatically detects MouseUp
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Updates gesture-manager pen state from tablet-subtype mouse events for W3C PointerEvent
    /// fields (pressure, tilt, tangential pressure, twist, eraser).
    fn feed_tablet_pen(&mut self, event: &NSEvent, position: LogicalPosition, in_contact: bool) {
        use objc2_app_kit::NSEventSubtype;
        let subtype = unsafe { event.subtype() };
        if subtype == NSEventSubtype::TabletProximity {
            // A mouse event that carries the pen's proximity instead of a
            // sample (AppKit sends both forms): the same as `tabletProximity:`.
            self.note_tablet_proximity(event);
            return;
        }
        if subtype != NSEventSubtype::TabletPoint {
            return;
        }
        self.feed_tablet_point(event, position, in_contact);
    }

    /// Records a tablet-point sample (`pressure`, `tilt`, `tangentialPressure`, `rotation`, barrel
    /// buttons); tool kind/ID come from the preceding proximity event via `note_tablet_proximity`.
    fn feed_tablet_point(&mut self, event: &NSEvent, position: LogicalPosition, in_contact: bool) {
        use azul_layout::managers::gesture::TabletToolKind;
        use objc2_app_kit::NSEventButtonMask;
        let pressure = unsafe { event.pressure() };
        let tilt = unsafe { event.tilt() }; // NSPoint components in -1.0..=1.0
        let tangential = unsafe { event.tangentialPressure() };
        let rotation_deg = unsafe { event.rotation() };
        let device_id = unsafe { event.pointingDeviceID() } as u64;
        // The pen's side switches (the lower and upper rocker of a Wacom
        // grip pen) - unless a driver mapped them to mouse buttons, in which
        // case they arrive as right / middle presses instead.
        let buttons = unsafe { event.buttonMask() };
        let barrel = buttons.contains(NSEventButtonMask::PenLowerSide)
            || buttons.contains(NSEventButtonMask::PenUpperSide);
        let Some(lw) = self.common.layout_window.as_mut() else {
            return;
        };
        let manager = &mut lw.gesture_drag_manager;
        let tool = manager.get_pen_state().map(|p| (p.tool_kind, p.tool_id));
        let is_eraser = tool.is_some_and(|(kind, _)| kind == TabletToolKind::Eraser);
        manager.update_pen_state_full(
            position,
            pressure,
            // NSEvent tilt is a -1..1 fraction; approximate to degrees (±90°).
            (tilt.x as f32 * 90.0, tilt.y as f32 * 90.0),
            in_contact,
            is_eraser,
            barrel,
            device_id,
            tangential,
            rotation_deg * core::f32::consts::PI / 180.0,
            tool.map_or(0, |(_, id)| id),
        );
    }

    /// Updates pen tool state and `pointer_source` on tablet proximity enter/leave events.
    fn note_tablet_proximity(&mut self, event: &NSEvent) {
        use azul_core::events::PointerSource;
        use azul_layout::managers::gesture::TabletToolKind;
        use objc2_app_kit::NSPointingDeviceType;
        let entering = unsafe { event.isEnteringProximity() };
        if !entering {
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.gesture_drag_manager.clear_pen_state();
            }
            self.common.mouse_state_mut().pointer_source = PointerSource::Mouse;
            return;
        }
        let device_type = unsafe { event.pointingDeviceType() };
        let kind = if device_type == NSPointingDeviceType::Pen {
            TabletToolKind::Stylus
        } else if device_type == NSPointingDeviceType::Eraser {
            TabletToolKind::Eraser
        } else if device_type == NSPointingDeviceType::Cursor {
            // A puck: a mouse-shaped tool on the tablet.
            TabletToolKind::Mouse
        } else {
            TabletToolKind::Unknown
        };
        let device_id = unsafe { event.pointingDeviceID() } as u64;
        // Tool serial ID truncated to 32 bits to match Wintab on other platforms.
        let tool_id = unsafe { event.uniqueID() } as u32;
        let position = self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
            .get_position()
            .unwrap_or(LogicalPosition { x: 0.0, y: 0.0 });
        if let Some(lw) = self.common.layout_window.as_mut() {
            let manager = &mut lw.gesture_drag_manager;
            manager.update_pen_state_full(
                position,
                0.0,
                (0.0, 0.0),
                false,
                kind == TabletToolKind::Eraser,
                false,
                device_id,
                0.0,
                0.0,
                tool_id,
            );
            manager.set_pen_tool_kind(kind);
        }
        self.common.mouse_state_mut().pointer_source = match kind {
            TabletToolKind::Eraser => PointerSource::Eraser,
            TabletToolKind::Mouse => PointerSource::Mouse,
            _ => PointerSource::Pen,
        };
    }

    /// `tabletProximity:` - a pen entered or left the tablet's range.
    pub fn handle_tablet_proximity(&mut self, event: &NSEvent) -> EventProcessResult {
        self.snapshot_window_state_baseline("macos.handle_tablet_proximity");
        self.note_tablet_proximity(event);
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Handles standalone `tabletPoint:` events when pressure, tilt, or rotation changes without
    /// cursor movement.
    pub fn handle_tablet_point(&mut self, event: &NSEvent) -> EventProcessResult {
        use objc2_app_kit::NSEventButtonMask;
        let location = unsafe { event.locationInWindow() };
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);
        self.snapshot_window_state_baseline("macos.handle_tablet_point");
        let in_contact = self.common.current_window_state().mouse_state.left_down
            || unsafe { event.buttonMask() }.contains(NSEventButtonMask::PenTip);
        self.feed_tablet_point(event, position, in_contact);
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Process a mouse move event.
    pub fn handle_mouse_move(&mut self, event: &NSEvent) -> EventProcessResult {
        let location = unsafe { event.locationInWindow() };
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);

        // A held scrollbar thumb takes the move (not part of the normal event
        // system); the shared helper records the cursor and swallows the delta.
        if let Some(result) = PlatformWindow::route_pointer_move(
            self,
            position,
            "macos.handle_mouse_move.scrollbar_drag",
        ) {
            return self.convert_result_with_fanout(result);
        }

        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_mouse_move");

        // Update mouse state
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);

        // Record input sample for gesture detection (movement during button press)
        let button_state = if self.common.current_window_state().mouse_state.left_down {
            BUTTON_STATE_LEFT
        } else {
            BUTTON_STATE_NONE
        } | if self.common.current_window_state().mouse_state.right_down {
            BUTTON_STATE_RIGHT
        } else {
            BUTTON_STATE_NONE
        } | if self.common.current_window_state().mouse_state.middle_down {
            BUTTON_STATE_MIDDLE
        } else {
            BUTTON_STATE_NONE
        };
        self.record_input_sample(position, button_state, false, false, None);

        // Update hit test
        self.update_hit_test(position);

        // Feed Wacom/pen state on tablet events (in contact iff the tip/button is down).
        let pen_in_contact = self.common.current_window_state().mouse_state.left_down;
        self.feed_tablet_pen(event, position, pen_in_contact);

        // Update OS cursor from CSS cursor properties before callbacks run so callbacks can override.
        if let Some(layout_window) = self.common.layout_window.as_ref() {
            if let Some(hit_test) = layout_window
                .hover_manager
                .get_current(&InputPointId::Mouse)
            {
                let cursor_test = layout_window.compute_cursor_type_hit_test(hit_test);
                // Update the window state cursor type
                self.common.mouse_state_mut().mouse_cursor_type =
                    Some(cursor_test.cursor_icon).into();
                // Set the actual OS cursor
                let cursor_name = self.map_cursor_type_to_macos(cursor_test.cursor_icon);
                self.set_cursor(cursor_name);
            }
        }

        // V2 system will detect MouseOver/MouseEnter/MouseLeave/Drag from state diff
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Process mouse entered window event.
    pub fn handle_mouse_entered(&mut self, event: &NSEvent) -> EventProcessResult {
        let location = unsafe { event.locationInWindow() };
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);

        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_mouse_entered");

        // Update mouse state - cursor is now in window
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);

        // Update hit test
        self.update_hit_test(position);

        // V2 system will detect MouseEnter events from state diff
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Process mouse exited window event.
    pub fn handle_mouse_exited(&mut self, event: &NSEvent) -> EventProcessResult {
        let location = unsafe { event.locationInWindow() };
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);

        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_mouse_exited");

        // Update mouse state - cursor left window
        self.common.mouse_state_mut().cursor_position = CursorPosition::OutOfWindow(position);

        // Clear last hit test since mouse is out
        if let Some(ref mut layout_window) = self.common.layout_window {
            layout_window
                .hover_manager
                .push_hit_test(InputPointId::Mouse, FullHitTest::empty(None));
        }

        // V2 system will detect MouseLeave events from state diff
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Process a scroll wheel event.
    pub fn handle_scroll_wheel(&mut self, event: &NSEvent) -> EventProcessResult {
        // scrollingDeltaX/Y and hasPreciseScrollingDeltas are macOS 10.7+.
        // On pre-10.7, fall back to deltaX/Y (which return discrete wheel ticks).
        let has_modern_scroll = unsafe {
            use objc2::sel;
            let sel = sel!(scrollingDeltaX);
            objc2::msg_send![event, respondsToSelector: sel]
        };
        let (raw_delta_x, raw_delta_y, has_precise) = if has_modern_scroll {
            let dx = unsafe { event.scrollingDeltaX() };
            let dy = unsafe { event.scrollingDeltaY() };
            let precise = unsafe { event.hasPreciseScrollingDeltas() };
            (dx, dy, precise)
        } else {
            // Pre-10.7 fallback: discrete wheel deltas.
            let dx = unsafe { event.deltaX() };
            let dy = unsafe { event.deltaY() };
            (dx, dy, false)
        };

        // Record the natural-scrolling flag (matching Wayland's `axis_relative_direction`) without
        // re-inverting deltas, since AppKit already applied it to `scrollingDeltaX/Y`.
        let direction_inverted = if has_modern_scroll {
            unsafe { event.isDirectionInvertedFromDevice() }
        } else {
            // Pre-10.7 has no notion of it; the preference did not exist yet.
            false
        };
        if let Some(ref mut lw) = self.common.layout_window {
            lw.scroll_manager.scroll_direction_inverted = direction_inverted;
        }

        // `hasPreciseScrollingDeltas` distinguishes continuous trackpad/Magic Mouse gestures from
        // ratcheting wheel ticks (analogous to Wayland `wl_pointer.axis_source`).
        self.common.mouse_state_mut().pointer_source = if has_precise {
            azul_core::events::PointerSource::Touchpad
        } else {
            azul_core::events::PointerSource::Mouse
        };

        // Where the deltas lie in the fingers' gesture and in the OS momentum
        // after it (10.7+, like the precise deltas; a wheel has neither).
        let (ns_phase, ns_momentum_phase) = if has_modern_scroll {
            unsafe { (event.phase(), event.momentumPhase()) }
        } else {
            (
                objc2_app_kit::NSEventPhase::None,
                objc2_app_kit::NSEventPhase::None,
            )
        };

        // Precise deltas are already pixels; discrete wheel lines scale to match X11/Win32.
        use crate::desktop::shell2::common::event::discrete_scroll_delta_to_pixels;
        let delta_x = discrete_scroll_delta_to_pixels(raw_delta_x, has_precise);
        let delta_y = discrete_scroll_delta_to_pixels(raw_delta_y, has_precise);

        let location = unsafe { event.locationInWindow() };
        let window_height = self.common.current_window_state().size.dimensions.height;
        let position = macos_to_azul_coords(location, window_height);

        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_scroll_wheel");

        // Update hit test first so scroll_manager can resolve scroll targets.
        self.update_hit_test(position);

        // Trace the scroll-target resolution: the wheel only scrolls when the
        // hover hit test exposes scroll_hit_test_nodes under the cursor.
        if let Some(layout_window) = self.get_layout_window_mut() {
            use azul_layout::managers::hover::InputPointId;
            let (hovered, scrollable) = layout_window
                .hover_manager
                .get_current(&InputPointId::Mouse)
                .map(|ht| {
                    (
                        ht.hovered_nodes
                            .values()
                            .map(|h| h.regular_hit_test_nodes.len())
                            .sum::<usize>(),
                        ht.hovered_nodes
                            .values()
                            .map(|h| h.scroll_hit_test_nodes.len())
                            .sum::<usize>(),
                    )
                })
                .unwrap_or((0, 0));
            crate::log_debug!(
                LogCategory::Input,
                "[scrollWheel] hit test at ({:.1},{:.1}): {} hovered, {} scrollable",
                position.x,
                position.y,
                hovered,
                scrollable
            );
        }

        // Classify scroll input source by precision and phase so TrackpadEnd triggers rubber-band spring-back.
        let source = {
            use azul_layout::managers::scroll_state::ScrollInputSource;
            if has_precise {
                let phase = unsafe { event.phase() };
                let momentum_phase = unsafe { event.momentumPhase() };
                // Treat Cancelled like Ended because interrupted momentum also marks gesture end with zero delta.
                if phase == objc2_app_kit::NSEventPhase::Ended
                    || phase == objc2_app_kit::NSEventPhase::Cancelled
                    || momentum_phase == objc2_app_kit::NSEventPhase::Ended
                    || momentum_phase == objc2_app_kit::NSEventPhase::Cancelled
                {
                    ScrollInputSource::TrackpadEnd
                } else if momentum_phase == objc2_app_kit::NSEventPhase::Began
                    || momentum_phase == objc2_app_kit::NSEventPhase::Changed
                {
                    // Classify OS momentum separately so the physics timer preserves rubber-band spring-back.
                    ScrollInputSource::TrackpadMomentum
                } else {
                    ScrollInputSource::TrackpadContinuous
                }
            } else {
                ScrollInputSource::WheelDiscrete
            }
        };

        // Queue scroll deltas for the physics timer; allow zero-delta TrackpadEnd through so
        // overshoot rubber-banding starts when fingers lift.
        let is_trackpad_end =
            source == azul_layout::managers::scroll_state::ScrollInputSource::TrackpadEnd;
        // Whether a box took the sideways part of this event: then a
        // two-finger gesture is a scroll, not a page swipe (see below).
        let mut scrolled_across = false;
        if delta_x.abs() > 0.01 || delta_y.abs() > 0.01 || is_trackpad_end {
            let mut should_start_timer = false;
            let mut input_queue_clone = None;

            if let Some(layout_window) = self.get_layout_window_mut() {
                use azul_core::task::Instant;
                use azul_layout::managers::hover::InputPointId;

                let now = Instant::from(std::time::Instant::now());

                if let Some((dom_id, node_id, start_timer)) =
                    layout_window.scroll_manager.record_scroll_from_hit_test(
                        // AppKit already applies natural-scrolling sign, so pass default sign to ScrollManager.
                        delta_x as f32,
                        delta_y as f32,
                        source,
                        // Provenance: the phase-classified source already
                        // tells wheel and trackpad apart on macOS (trackpad
                        // gestures carry phases; a ratcheting wheel doesn't).
                        match source {
                            azul_layout::managers::scroll_state::ScrollInputSource::TrackpadContinuous
                            | azul_layout::managers::scroll_state::ScrollInputSource::TrackpadMomentum
                            | azul_layout::managers::scroll_state::ScrollInputSource::TrackpadEnd => {
                                azul_layout::managers::scroll_state::ScrollInputDevice::Touchpad
                            }
                            _ => azul_layout::managers::scroll_state::ScrollInputDevice::MouseWheel,
                        },
                        &layout_window.hover_manager,
                        &InputPointId::Mouse,
                        now,
                    )
                {
                    crate::log_debug!(
                        LogCategory::Input,
                        "[scrollWheel] queued for node {:?}/{:?}, start_timer={}",
                        dom_id, node_id, start_timer
                    );
                    // The offset moves by minus the device delta under the
                    // traditional sign; AppKit already applied the user's
                    // direction to `delta_x`.
                    let across = -delta_x as f32;
                    scrolled_across = layout_window
                        .scroll_manager
                        .get_scroll_node_info(dom_id, node_id)
                        .is_some_and(|info| {
                            (across < -0.01 && info.current_offset.x > 0.5)
                                || (across > 0.01
                                    && info.current_offset.x < info.max_scroll_x - 0.5)
                        });
                    // Only start the scroll timer if not already registered, so mid-gesture events
                    // do not overwrite the active `ScrollPhysicsState`.
                    should_start_timer = start_timer
                        && !layout_window
                            .timers
                            .contains_key(&azul_core::task::SCROLL_MOMENTUM_TIMER_ID);
                    if start_timer {
                        input_queue_clone = Some(
                            layout_window.scroll_manager.get_input_queue()
                        );
                    }
                }
                // The OS's own phases for `CallbackInfo::get_scroll_phase` /
                // `get_scroll_momentum_phase`: the source above only says
                // finger, momentum or end - not `Began`, nor which ended.
                layout_window.scroll_manager.set_pending_wheel_phases(
                    scroll_phase_of(ns_phase),
                    scroll_phase_of(ns_momentum_phase),
                );
            }

            // Start the scroll momentum timer if this is the first input
            // (must be done outside the borrow of layout_window)
            if should_start_timer {
                if let Some(queue) = input_queue_clone {
                    let timer = azul_layout::scroll_timer::create_scroll_physics_timer(
                        queue,
                        self.common.system_style.scroll_physics.clone(),
                        self.common.frame_interval_nanos(),
                    );
                    self.start_timer(azul_core::task::SCROLL_MOMENTUM_TIMER_ID.id, timer);
                }
            }
        }

        // Synthesize pinch events from Ctrl + scroll (matching Windows), while still delivering the scroll.
        let ctrl_held = unsafe { event.modifierFlags() }.contains(NSEventModifierFlags::Control);
        if ctrl_held && self.common.app.synthesize_pinch_from_ctrl_wheel() {
            self.ctrl_scroll_pinch(
                ns_phase,
                ns_momentum_phase,
                raw_delta_y,
                has_precise,
                position,
            );
        }

        // Detect two-finger horizontal swipe gestures on precise non-momentum events when no box scrolled horizontally.
        if has_precise {
            use azul_layout::managers::gesture::{NativeGestureEvent, TrackpadGesturePhase};
            use objc2_app_kit::NSEventPhase;
            let phase = unsafe { event.phase() };
            let swipe_phase = if phase == NSEventPhase::Began {
                // The user's setting, read once per gesture.
                let enabled: bool = unsafe {
                    objc2::msg_send![
                        objc2::class!(NSEvent),
                        isSwipeTrackingFromScrollEventsEnabled
                    ]
                };
                enabled.then_some(TrackpadGesturePhase::Began)
            } else if phase == NSEventPhase::Changed || phase == NSEventPhase::Stationary {
                Some(TrackpadGesturePhase::Changed)
            } else if phase == NSEventPhase::Ended || phase == NSEventPhase::Cancelled {
                Some(TrackpadGesturePhase::Ended)
            } else {
                None
            };
            // Finger motion in device terms: AppKit's deltas follow the
            // natural-scrolling preference, the swipe follows the fingers.
            let to_fingers = if direction_inverted { 1.0 } else { -1.0 };
            let finger = LogicalPosition::new(
                (raw_delta_x * to_fingers) as f32,
                (raw_delta_y * to_fingers) as f32,
            );
            if let (Some(swipe_phase), Some(layout_window)) =
                (swipe_phase, self.get_layout_window_mut())
            {
                let manager = &mut layout_window.gesture_drag_manager;
                if let Some(dir) =
                    manager.trackpad_scroll_swipe(swipe_phase, finger, scrolled_across)
                {
                    manager.inject_native_gesture(NativeGestureEvent::Swipe(dir));
                }
            }
        }

        // V2 system will detect Scroll event from ScrollManager state
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Synthesizes pinch gestures from Ctrl + scroll (discrete wheel ticks emit a 10% begin+end
    /// pinch per notch; trackpad gestures accumulate deltas across phases and ignore momentum).
    fn ctrl_scroll_pinch(
        &mut self,
        ns_phase: objc2_app_kit::NSEventPhase,
        ns_momentum_phase: objc2_app_kit::NSEventPhase,
        raw_delta_y: f64,
        has_precise: bool,
        center: LogicalPosition,
    ) {
        use azul_layout::managers::gesture::{
            DetectedPinch, NativeGestureEvent, TrackpadGesturePhase,
            CTRL_WHEEL_PINCH_STEP_PER_NOTCH,
        };
        use objc2_app_kit::NSEventPhase;
        let Some(lw) = self.common.layout_window.as_mut() else {
            return;
        };
        let manager = &mut lw.gesture_drag_manager;
        if !has_precise {
            if let Some(pinch) = DetectedPinch::from_ctrl_wheel_notches(raw_delta_y as f32, center)
            {
                manager.inject_native_gesture(NativeGestureEvent::Pinch(pinch));
            }
            return;
        }
        if ns_momentum_phase != NSEventPhase::None {
            return;
        }
        let phase = if ns_phase == NSEventPhase::Began {
            TrackpadGesturePhase::Began
        } else if ns_phase == NSEventPhase::Changed || ns_phase == NSEventPhase::Stationary {
            TrackpadGesturePhase::Changed
        } else if ns_phase == NSEventPhase::Ended || ns_phase == NSEventPhase::Cancelled {
            TrackpadGesturePhase::Ended
        } else {
            // Ignore MayBegin (fingers resting before movement) and phaseless events.
            return;
        };
        let notches = raw_delta_y as f32
            / crate::desktop::shell2::common::event::WHEEL_SCROLL_PIXELS_PER_LINE;
        if let Some(pinch) =
            manager.trackpad_magnify(phase, notches * CTRL_WHEEL_PINCH_STEP_PER_NOTCH, center)
        {
            manager.inject_native_gesture(NativeGestureEvent::Pinch(pinch));
        }
    }

    /// Process a key down event.
    pub fn handle_key_down(&mut self, event: &NSEvent) -> EventProcessResult {
        let key_code = unsafe { event.keyCode() };
        let modifiers = unsafe { event.modifierFlags() };

        // Extract Unicode character from event
        let character = unsafe {
            event.characters().and_then(|s| {
                let s_str = s.to_string();
                s_str.chars().next()
            })
        };

        let focused = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied());
        crate::log_debug!(
            LogCategory::Input,
            "[handle_key_down] keyCode={}, char={:?}, cmd={}, ctrl={}, focused={:?}",
            key_code,
            character,
            modifiers.contains(NSEventModifierFlags::Command),
            modifiers.contains(NSEventModifierFlags::Control),
            focused
        );

        // Snapshot previous state before mutating; for key repeats, clear `current_virtual_keycode`
        // in the snapshot so state diffing sees `None -> Some(key)` and fires `VirtualKeyDown`.
        let is_repeat = unsafe { event.isARepeat() };
        let mut prev_snapshot = self.common.current_window_state().clone();
        if is_repeat {
            prev_snapshot.keyboard_state.current_virtual_keycode =
                azul_core::window::OptionVirtualKeyCode::None;
        }
        self.set_previous_window_state(prev_snapshot);

        // Propagate repeat flag into keyboard_state so callbacks can distinguish held repeats.
        self.common.keyboard_state_mut().is_repeat = is_repeat;

        // Stage printable text via `record_text_input` before event dispatch (matching X11/Wayland)
        // so `VirtualKeyDown` runs first and callbacks can suppress text insertion via `prevent_default()`.
        // (`interpretKeyEvents` -> `insertText:` is unreliable under objc2 protocol conformance.)
        if let Some(ch) = character {
            let is_control_char = ch.is_control();
            let has_cmd = modifiers.contains(NSEventModifierFlags::Command);
            let has_ctrl = modifiers.contains(NSEventModifierFlags::Control);
            // macOS function keys (arrows, F1-F12, etc.) produce Unicode chars in the
            // Private Use Area (U+F700-U+F7FF). These are NOT is_control() but must
            // not be inserted as text — they are navigation/action keys.
            let is_function_key = ('\u{F700}'..='\u{F7FF}').contains(&ch);

            if !is_control_char && !is_function_key && !has_cmd && !has_ctrl {
                let text_input = ch.to_string();
                crate::log_debug!(
                    LogCategory::Input,
                    "[handle_key_down] recording text '{}' for this pass",
                    text_input
                );
                if let Some(layout_window) = self.get_layout_window_mut() {
                    layout_window.record_text_input(&text_input);
                }
            }
        }

        // Update keyboard state with keycode
        self.update_keyboard_state(key_code, modifiers, true);

        // V2 system will detect VirtualKeyDown from state diff
        let result = self.process_window_events(0);
        crate::log_debug!(
            LogCategory::Input,
            "[handle_key_down] process_window_events result={:?}",
            result
        );
        self.convert_result_with_fanout(result)
    }

    /// Process a key up event.
    pub fn handle_key_up(&mut self, event: &NSEvent) -> EventProcessResult {
        let key_code = unsafe { event.keyCode() };
        let modifiers = unsafe { event.modifierFlags() };

        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_key_up");

        // Update keyboard state
        self.update_keyboard_state(key_code, modifiers, false);

        // A release is never a repeat. Without clearing it, the flag set by the
        // last keyDown would stay true for every later reader.
        self.common.keyboard_state_mut().is_repeat = false;

        // V2 system will detect VirtualKeyUp from state diff
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Processes IME text input (`insertText:replacementRange:`) via `CallbackChange::CreateTextInput`
    /// so non-ASCII/CJK composition commits and scrolls the selection into view.
    /// (Key-down printable input is staged via `record_text_input` in `handle_key_down` instead.)
    pub fn handle_text_input(&mut self, text: &str) {
        use azul_layout::callbacks::CallbackChange;

        let focused = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied());
        let has_cursor = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.text_edit_manager.has_active_editing())
            .unwrap_or(false);
        crate::log_debug!(
            LogCategory::Input,
            "[handle_text_input] text='{}', focused={:?}, has_cursor={}",
            text,
            focused,
            has_cursor
        );

        // Snapshot state before dispatching synthetic Input events in case a callback re-enters.
        self.snapshot_window_state_baseline("macos.handle_text_input");

        let result = self.apply_user_change(&CallbackChange::CreateTextInput { text: text.into() });
        let result = self.finish_text_input(result);

        // Route text edits through incremental relayout/display-list paths (`apply_text_changeset`
        // already refreshed the text cache and display list).
        let event_result = self.convert_result_with_fanout(result);
        match event_result {
            EventProcessResult::RegenerateDisplayList => {
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                self.request_redraw();
            }
            EventProcessResult::UpdateDisplayList => {
                self.common.display_list_dirty = true;
                self.request_redraw();
            }
            // Line-count changes return ShouldIncrementalRelayout; apply via incremental relayout.
            EventProcessResult::RegenerateLayoutIncremental => {
                self.apply_incremental_relayout_result();
            }
            EventProcessResult::RequestRedraw => {
                self.request_redraw();
            }
            _ => {}
        }

        // Keep requesting redraws while scroll animations or CSS transitions remain active.
        let still_animating = self.common.layout_window.as_ref().is_some_and(|lw| {
            lw.scroll_manager.has_active_animations() || lw.needs_animation_frame()
        });
        if still_animating {
            self.request_redraw();
        }
    }

    /// Processes a `flagsChanged:` modifier event using `keyCode` to identify the exact left/right
    /// modifier key or Caps Lock that changed.
    pub fn handle_flags_changed(&mut self, event: &NSEvent) -> EventProcessResult {
        let modifiers = unsafe { event.modifierFlags() };
        let key_code = unsafe { event.keyCode() };
        let raw = modifiers.0 as usize;

        // Read device-dependent modifier bits so releasing one Shift while the other stays held
        // reports key-up accurately; Caps Lock uses the class flag because it toggles on press.
        let is_down = match key_code {
            MACOS_KEYCODE_LSHIFT => raw & NX_DEVICE_LSHIFT != 0,
            MACOS_KEYCODE_RSHIFT => raw & NX_DEVICE_RSHIFT != 0,
            MACOS_KEYCODE_LCONTROL => raw & NX_DEVICE_LCONTROL != 0,
            MACOS_KEYCODE_RCONTROL => raw & NX_DEVICE_RCONTROL != 0,
            MACOS_KEYCODE_LALT => raw & NX_DEVICE_LALT != 0,
            MACOS_KEYCODE_RALT => raw & NX_DEVICE_RALT != 0,
            MACOS_KEYCODE_LWIN => raw & NX_DEVICE_LWIN != 0,
            MACOS_KEYCODE_RWIN => raw & NX_DEVICE_RWIN != 0,
            MACOS_KEYCODE_CAPSLOCK => modifiers.contains(NSEventModifierFlags::CapsLock),
            // Fn and anything else this table doesn't map: no engine key.
            _ => return EventProcessResult::DoNothing,
        };

        // Skip dispatch if engine state already matches the OS modifier state.
        let Some(vk) = self.convert_keycode(key_code) else {
            return EventProcessResult::DoNothing;
        };
        if self
            .common
            .current_window_state()
            .keyboard_state
            .is_key_down(vk)
            == is_down
        {
            return EventProcessResult::DoNothing;
        }

        // Snapshot previous state before updating modifier flags.
        self.snapshot_window_state_baseline("macos.handle_flags_changed");

        flags_changed_keyboard_state(
            self.common.keyboard_state_mut(),
            key_code,
            modifiers,
            is_down,
        );

        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Process a window resize event.
    pub fn handle_resize(&mut self, new_width: f64, new_height: f64) -> EventProcessResult {
        use azul_core::geom::LogicalSize;

        let new_size = LogicalSize {
            width: new_width as f32,
            height: new_height as f32,
        };

        // Save previous selector context for change detection.
        let old_context = self.dynamic_selector_context.clone();

        // Snapshot previous state before updating dimensions so WindowResize diffs fire.
        self.snapshot_window_state_baseline("macos.handle_resize");

        // Record OS-reported size under `WindowStateSource::Os` to keep the OS-sync baseline aligned
        // and prevent `sync_window_state()` from echoing stale `setContentSize` calls during live resize.
        self.common.update_window_state(
            crate::desktop::shell2::common::event::WindowStateSource::Os,
            |ws| ws.size.dimensions = new_size,
        );

        // Update dynamic selector context with new viewport dimensions
        self.dynamic_selector_context.viewport_width = new_width as f32;
        self.dynamic_selector_context.viewport_height = new_height as f32;
        self.dynamic_selector_context.orientation = if new_width > new_height {
            azul_css::dynamic_selector::OrientationType::Landscape
        } else {
            azul_css::dynamic_selector::OrientationType::Portrait
        };

        // Check if DPI changed (window may have moved to different display)
        let current_hidpi = self.get_hidpi_factor();
        let old_hidpi = self.common.current_window_state().size.get_hidpi_factor();

        if (current_hidpi.inner.get() - old_hidpi.inner.get()).abs() > 0.001 {
            log_info!(
                LogCategory::Window,
                "[Resize] DPI changed: {} -> {}",
                old_hidpi.inner.get(),
                current_hidpi.inner.get()
            );
            // Same Os-source routing as the dimension write above (the scale is
            // an OS fact; keep the OS-sync baseline in lockstep).
            let new_dpi = (current_hidpi.inner.get() * 96.0) as u32;
            self.common.update_window_state(
                crate::desktop::shell2::common::event::WindowStateSource::Os,
                |ws| ws.size.dpi = new_dpi,
            );
            // The CPU frame at the new scale is repainted in full.
            self.cpu_frame_scale_changed();
        }

        // Notify compositor of resize (this is private in mod.rs, so we inline it here)
        if let Err(e) = self.handle_compositor_resize() {
            log_error!(LogCategory::Rendering, "Compositor resize failed: {}", e);
        }

        // Check if viewport dimensions actually changed (debounce rapid resize events)
        let viewport_changed =
            (old_context.viewport_width - self.dynamic_selector_context.viewport_width).abs() > 0.5
                || (old_context.viewport_height - self.dynamic_selector_context.viewport_height)
                    .abs()
                    > 0.5;

        if !viewport_changed {
            // No significant change, just update compositor. The pass still runs
            // so the (sub-pixel) delta is consumed here instead of being left
            // live for an unrelated later pass to re-detect as a resize.
            let result = self.process_window_events(0);
            return self
                .convert_result_with_fanout(result)
                .max(EventProcessResult::RequestRedraw);
        }

        // Request full DOM regeneration on resize only when recorded window-size queries,
        // breakpoints, or orientation change (`request_regeneration_for_resize`, matching other backends).
        let old_logical = LogicalSize::new(
            old_context.viewport_width,
            old_context.viewport_height,
        );
        let new_logical = LogicalSize::new(
            self.dynamic_selector_context.viewport_width,
            self.dynamic_selector_context.viewport_height,
        );
        let full = self
            .common
            .request_regeneration_for_resize(old_logical, new_logical);
        if full {
            log_debug!(
                LogCategory::Layout,
                "[Resize] boundary crossed: {}x{} -> {}x{} — re-running layout()",
                old_context.viewport_width,
                old_context.viewport_height,
                self.dynamic_selector_context.viewport_width,
                self.dynamic_selector_context.viewport_height
            );
        }

        // Dispatch the size transition (WindowResize + any size-conditional
        // restyle) and consume the delta.
        let result = self.process_window_events(0);

        // Ensure at least RequestRedraw so the compositor presents the resized surface.
        self.convert_result_with_fanout(result)
            .max(EventProcessResult::RequestRedraw)
    }

    /// Processes a file drop (`EventType::FileDrop`), called by the `NSDraggingDestination`
    /// `performDragOperation:` delegate on `GLView` / `CPUView`.
    pub fn handle_file_drop(
        &mut self,
        position: LogicalPosition,
        paths: Vec<String>,
    ) -> EventProcessResult {
        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_file_drop");
        // Use the OS drag location directly since no mouse-move events arrive during an OS drag.
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);

        // Update cursor manager with dropped file
        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                // Pass all dropped file paths.
                layout_window
                    .file_drop_manager
                    .set_dropped_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }

        // Update hit test at the OS-provided drop location.
        self.update_hit_test(position);

        // V2 system will detect FileDrop event from state diff
        let result = self.process_window_events(0);

        // Clear dropped file after processing (one-shot event)
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_dropped_file(None);
        }

        self.convert_result_with_fanout(result)
    }

    /// Process a file drag entering / moving over the window (emits
    /// `EventType::FileHover`). Called by the `NSDraggingDestination`
    /// `draggingEntered:` / `draggingUpdated:` delegate (see `handle_file_drop`).
    pub fn handle_file_drag_entered(
        &mut self,
        position: LogicalPosition,
        paths: Vec<String>,
    ) -> EventProcessResult {
        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_file_drag_entered");

        // Record all hovered file paths.
        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                layout_window
                    .file_drop_manager
                    .set_hovered_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }

        // Update hit test at the OS-provided drag location.
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);
        self.update_hit_test(position);

        // V2 system detects FileHover from the file_drop_manager state.
        let result = self.process_window_events(0);
        self.convert_result_with_fanout(result)
    }

    /// Process a file drag leaving the window without a drop (emits
    /// `EventType::FileHoverCancel`). Called by the `NSDraggingDestination`
    /// `draggingExited:` delegate (see `handle_file_drop`).
    pub fn handle_file_drag_exited(&mut self) -> EventProcessResult {
        // Snapshot previous state before mutating window state.
        self.snapshot_window_state_baseline("macos.handle_file_drag_exited");

        // Clear the hovered file; the Some -> None transition latches the
        // one-shot hover-cancel flag so FileHoverCancel can fire this pass.
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_hovered_file(None);
        }

        // V2 system detects FileHoverCancel from the latched flag.
        let result = self.process_window_events(0);

        // Clear the one-shot hover-cancel flag after processing.
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.clear_hover_cancelled();
        }

        self.convert_result_with_fanout(result)
    }

    /// Convert macOS keycode to VirtualKeyCode.
    fn convert_keycode(&self, keycode: u16) -> Option<VirtualKeyCode> {
        convert_keycode(keycode)
    }
}

/// A key event's change to the keyboard state: the pressed set, the current
/// key, its physical position, the modifiers and the locks.
fn update_keyboard_state_of(
    keyboard_state: &mut KeyboardState,
    keycode: u16,
    modifiers: NSEventModifierFlags,
    is_down: bool,
) {
    use azul_core::window::VirtualKeyCode;

    // Translate to VirtualKeyCode first, but continue updating physical key, modifiers, and locks
    // even if the logical keymap returns None (e.g., media/OEM keys).
    let vk_opt = convert_keycode(keycode);

    if let Some(vk) = vk_opt {
        if is_down {
            // Add to pressed keys if not already present
            let mut already_pressed = false;
            for pressed_key in keyboard_state.pressed_virtual_keycodes.as_ref() {
                if *pressed_key == vk {
                    already_pressed = true;
                    break;
                }
            }
            if !already_pressed {
                // Convert to Vec, add, convert back
                let mut pressed_vec: Vec<VirtualKeyCode> =
                    keyboard_state.pressed_virtual_keycodes.as_ref().to_vec();
                pressed_vec.push(vk);
                keyboard_state.pressed_virtual_keycodes =
                    azul_core::window::VirtualKeyCodeVec::from_vec(pressed_vec);
            }
            keyboard_state.current_virtual_keycode =
                azul_core::window::OptionVirtualKeyCode::Some(vk);
        } else {
            // Remove from pressed keys
            let pressed_vec: Vec<VirtualKeyCode> = keyboard_state
                .pressed_virtual_keycodes
                .as_ref()
                .iter()
                .copied()
                .filter(|k| *k != vk)
                .collect();
            keyboard_state.pressed_virtual_keycodes =
                azul_core::window::VirtualKeyCodeVec::from_vec(pressed_vec);
            keyboard_state.current_virtual_keycode =
                azul_core::window::OptionVirtualKeyCode::None;
        }
    }

    // Record layout-independent Carbon physical keycode (unlike layout-dependent VirtualKeyCode).
    keyboard_state.current_physical_key = if is_down {
        azul_core::window::OptionPhysicalKey::Some(
            azul_core::window::PhysicalKey::from_macos_keycode(keycode),
        )
    } else {
        azul_core::window::OptionPhysicalKey::None
    };

    // `modifiers` is a pure function of the pressed set, so it is
    // recomputed wherever that set moves.
    keyboard_state.sync_modifiers();

    // Read Caps Lock from OS event flags (`NSEventModifierFlags` omits Num/Scroll Lock;
    // `NumericPad` indicates keypad origin, not Num Lock state).
    keyboard_state.locks.caps_lock = modifiers.contains(NSEventModifierFlags::CapsLock);
}

/// The keys AppKit reports through `flagsChanged:` (the modifiers and Caps
/// Lock): the keys `handle_flags_changed` maps, which always report their
/// release.
const FLAGS_CHANGED_KEYCODES: [u16; 9] = [
    MACOS_KEYCODE_LSHIFT,
    MACOS_KEYCODE_RSHIFT,
    MACOS_KEYCODE_LCONTROL,
    MACOS_KEYCODE_RCONTROL,
    MACOS_KEYCODE_LALT,
    MACOS_KEYCODE_RALT,
    MACOS_KEYCODE_LWIN,
    MACOS_KEYCODE_RWIN,
    MACOS_KEYCODE_CAPSLOCK,
];

/// Applies a `flagsChanged:` modifier update to `keyboard_state`.
///
/// When the last Command key is released, also clears non-modifier keys from the pressed set
/// because `NSApplication` suppresses `keyUp:` events while Command is held.
fn flags_changed_keyboard_state(
    keyboard_state: &mut KeyboardState,
    keycode: u16,
    modifiers: NSEventModifierFlags,
    is_down: bool,
) {
    update_keyboard_state_of(keyboard_state, keycode, modifiers, is_down);

    let cmd_released = !is_down && matches!(keycode, MACOS_KEYCODE_LWIN | MACOS_KEYCODE_RWIN);
    if !cmd_released || keyboard_state.super_down() {
        return;
    }
    let reports_its_release = |vk: &VirtualKeyCode| {
        FLAGS_CHANGED_KEYCODES
            .iter()
            .any(|kc| convert_keycode(*kc) == Some(*vk))
    };
    let pressed = keyboard_state.pressed_virtual_keycodes.as_ref();
    if pressed.iter().all(reports_its_release) {
        return;
    }
    let kept: Vec<VirtualKeyCode> = pressed.iter().copied().filter(reports_its_release).collect();
    keyboard_state.pressed_virtual_keycodes = azul_core::window::VirtualKeyCodeVec::from_vec(kept);
    keyboard_state.sync_modifiers();
}

impl MacOSWindow {
    /// Update keyboard state from event.
    fn update_keyboard_state(
        &mut self,
        keycode: u16,
        modifiers: NSEventModifierFlags,
        is_down: bool,
    ) {
        update_keyboard_state_of(self.common.keyboard_state_mut(), keycode, modifiers, is_down);
    }

    /// Handle compositor resize notification.
    fn handle_compositor_resize(&mut self) -> Result<(), String> {
        use webrender::api::units::{DeviceIntRect, DeviceIntSize, DevicePixelScale};

        // Get new physical size
        let physical_size = self.common.current_window_state().size.get_physical_size();
        let new_size = DeviceIntSize::new(physical_size.width as i32, physical_size.height as i32);
        let hidpi_factor = self.common.current_window_state().size.get_hidpi_factor();

        // Update WebRender document size
        let mut txn = webrender::Transaction::new();
        let device_rect = DeviceIntRect::from_size(new_size);
        // Layout outputs coordinates in CSS logical pixels.
        txn.set_document_view(device_rect, DevicePixelScale::new(hidpi_factor.inner.get()));

        // Send WebRender transaction on GPU backend only (no-op in CPU mode where render_api is None).
        if let Some(ref layout_window) = self.common.layout_window {
            if let Some(render_api) = self.common.render_api.as_mut() {
                let document_id = crate::desktop::wr_translate2::wr_translate_document_id(
                    layout_window.document_id,
                );
                crate::plog_trace!(
                    "[compositor] macOS resize: sending WebRender set_document_view txn"
                );
                render_api.send_transaction(document_id, txn);
            } else {
                crate::plog_trace!(
                    "[compositor] macOS resize: CPU backend, skipping WebRender txn"
                );
            }
        }

        // Resize GL viewport (if OpenGL backend)
        if let Some(ref gl_context) = self.gl_context {
            // Make context current
            unsafe {
                gl_context.makeCurrentContext();
            }

            // Resize viewport
            if let Some(ref gl) = self.gl_functions {
                use azul_core::gl as gl_types;
                gl.functions.viewport(
                    0,
                    0,
                    physical_size.width as gl_types::GLint,
                    physical_size.height as gl_types::GLint,
                );
            }
        }

        // Trigger CPU framebuffer resize on drawRect when no DisplayLink is actively driving frames.
        if let Some(cpu_view) = &self.cpu_view {
            let link_running = self
                .display_link
                .as_ref()
                .is_some_and(super::corevideo::DisplayLink::is_running);
            if !link_running {
                unsafe {
                    cpu_view.setNeedsDisplay(true);
                }
            }
        }

        Ok(())
    }

    /// Resolves the context menu under the pointer via `LayoutWindow::context_menu_under_pointer`
    /// and queues it (deferred out of `&mut MacOSWindow` borrow; see `pending_context_menu`).
    fn resolve_context_menu(&mut self, position: LogicalPosition) -> Option<()> {
        // A window with one surface shows its context menu inside itself: the engine opens it
        // from the long press / the secondary press the common event pass sees.
        if crate::desktop::shell2::common::event::PlatformWindow::has_one_surface(&*self) {
            return None;
        }
        let (owner, context_menu) = self
            .common
            .layout_window
            .as_ref()?
            .context_menu_under_pointer()?;

        log_debug!(
            LogCategory::Input,
            "[Context Menu] Queuing context menu at ({}, {}) for node {:?} with {} items",
            position.x,
            position.y,
            owner,
            context_menu.items.as_slice().len()
        );

        // Check if native context menus are enabled
        if self
            .common
            .current_window_state()
            .flags
            .use_native_context_menus
        {
            // A right-click context menu has no anchor control: it opens at
            // the cursor and sizes itself to its items.
            self.queue_native_context_menu_at_position(&context_menu, position, None);
        } else {
            self.show_window_based_context_menu(&context_menu, position);
        }

        Some(())
    }

    /// Builds an `NSMenu` and parks it in `pending_context_menu` for deferred presentation after
    /// `&mut MacOSWindow` is released (also used by `show_menu_from_callback`).
    pub(super) fn queue_native_context_menu_at_position(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        use objc2_app_kit::NSMenu;
        use objc2_foundation::{MainThreadMarker, NSPoint};

        let mtm = match MainThreadMarker::new() {
            Some(m) => m,
            None => {
                log_warn!(
                    LogCategory::Platform,
                    "[Context Menu] Not on main thread, cannot show menu"
                );
                return;
            }
        };

        let ns_menu = NSMenu::new(mtm);

        // Enforce anchor width as minimumWidth so dropdown menus are not narrower than their trigger.
        if let Some(width) = anchor.map(|a| a.size.width).filter(|w| *w > 0.0) {
            ns_menu.setMinimumWidth(f64::from(width));
        }

        // Build menu items recursively from Azul menu structure
        Self::recursive_build_nsmenu(&ns_menu, menu.items.as_slice(), &mtm, &mut self.menu_state);

        // Convert top-left Azul logical coordinates to bottom-left NSView coordinates for popUpMenu.
        let window_height = self.common.current_window_state().size.dimensions.height;
        let view_point = NSPoint {
            x: position.x as f64,
            y: (window_height - position.y) as f64,
        };

        // Retain the view: the pending menu outlives this `&mut self` borrow by
        // design, so it cannot hold a reference back into `self`.
        use objc2::Message;
        let view: Option<objc2::rc::Retained<objc2_app_kit::NSView>> =
            if let Some(ref gl_view) = self.gl_view {
                let v: &objc2_app_kit::NSView = &**gl_view;
                Some(v.retain())
            } else {
                self.cpu_view.as_ref().map(|cpu_view| {
                    let v: &objc2_app_kit::NSView = &**cpu_view;
                    v.retain()
                })
            };

        if let Some(view) = view {
            log_debug!(
                LogCategory::Input,
                "[Context Menu] Queued native menu at position ({}, {}) with {} items",
                position.x,
                position.y,
                menu.items.as_slice().len()
            );

            self.pending_context_menu = Some(super::PendingContextMenu {
                menu: ns_menu,
                view,
                location: view_point,
            });
        }
    }

    /// Queues an Azul window-based context menu at `position` for creation in event-loop Phase 3.
    fn show_window_based_context_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: LogicalPosition,
    ) {
        // Create menu window options using the unified menu system
        // This is identical to how menu bar menus work, but with cursor_pos instead of trigger_rect.
        // `position` is this window's logical px (its content's points).
        let menu_options = crate::desktop::menu::show_menu(
            menu.clone(),
            self.common.system_style.clone(),
            Some(self.screen_mapping()),
            None,           // No trigger rect for context menus (they spawn at cursor)
            Some(position), // Cursor position for menu positioning
            None,           // No parent menu
            // Execute picked menu items in this window (`drain_loop_work`).
            self.common.menu_picks.clone(),
        );

        // Queue window creation request for processing in Phase 3 of the event loop
        // The event loop will create the window with MacOSWindow::new_with_fc_cache()
        log_debug!(
            LogCategory::Window,
            "[macOS] Queuing window-based context menu at screen ({}, {}) - will be created in \
             event loop Phase 3",
            position.x,
            position.y
        );

        self.pending_window_creates.push(menu_options);
    }

    /// Recursively populates an `NSMenu` from Azul `MenuItem`s via `menu::build_menu_items`.
    pub(crate) fn recursive_build_nsmenu(
        menu: &objc2_app_kit::NSMenu,
        items: &[azul_core::menu::MenuItem],
        mtm: &objc2::MainThreadMarker,
        menu_state: &mut crate::desktop::shell2::macos::menu::MenuState,
    ) {
        let mut command_map = std::collections::HashMap::new();
        let mut next_tag = menu_state.next_tag();
        crate::desktop::shell2::macos::menu::build_menu_items(
            items,
            menu,
            &mut command_map,
            &mut next_tag,
            *mtm,
        );
        menu_state.merge_callbacks(command_map, next_tag);
    }

    // Helper Functions for V2 Event System

    /// Update hit test at given position and store in current_window_state.
    fn update_hit_test(&mut self, position: LogicalPosition) {
        // Delegate to the unified cross-platform hit test in PlatformWindow trait
        use crate::desktop::shell2::common::event::PlatformWindow;
        self.update_hit_test_at(position);
    }

    /// Get the first hovered node from current mouse hit test.
    fn get_first_hovered_node(&self) -> Option<HitTestNode> {
        use azul_layout::managers::hover::InputPointId;
        self.common
            .layout_window
            .as_ref()?
            .hover_manager
            .get_current(&InputPointId::Mouse)?
            .hovered_nodes
            .iter()
            .flat_map(|(dom_id, ht)| {
                ht.regular_hit_test_nodes
                    .keys()
                    .next()
                    .map(|node_id| HitTestNode {
                        dom_id: dom_id.inner as u64,
                        node_id: node_id.index() as u64,
                    })
            })
            .next()
    }

    // V2 event processing methods (`process_window_events`, `dispatch_events_propagated`,
    // `apply_user_change`) are implemented via `PlatformWindow` in `common/event.rs`.
}

#[cfg(test)]
mod keyboard_state_tests {
    use super::*;

    /// The Carbon keycode of the A key (its position on a US layout).
    const MACOS_KEYCODE_A: u16 = 0x00;

    fn command() -> NSEventModifierFlags {
        NSEventModifierFlags::Command
    }

    /// AppKit sends no `keyUp:` for a key released while Cmd is held, so
    /// after Cmd+A (no menu item takes it) the A key's only release is the
    /// Cmd key's `flagsChanged:`.
    #[test]
    fn a_letter_pressed_with_cmd_is_released_when_cmd_comes_up() {
        let mut ks = KeyboardState::default();
        flags_changed_keyboard_state(&mut ks, MACOS_KEYCODE_LWIN, command(), true);
        update_keyboard_state_of(&mut ks, MACOS_KEYCODE_A, command(), true);
        // (the A key goes up here; AppKit swallows its keyUp:)
        flags_changed_keyboard_state(
            &mut ks,
            MACOS_KEYCODE_LWIN,
            NSEventModifierFlags::empty(),
            false,
        );

        assert!(!ks.is_key_down(VirtualKeyCode::A), "{ks:?}");
        assert!(!ks.super_down(), "{ks:?}");
        assert!(ks.pressed_virtual_keycodes.as_ref().is_empty(), "{ks:?}");
        assert!(!ks.modifiers.meta, "{ks:?}");
    }

    /// Only the last Cmd key coming up ends the window in which key-ups are
    /// lost, and a modifier is never released by it: modifiers report their
    /// own release through `flagsChanged:`.
    #[test]
    fn a_letter_stays_down_while_the_other_cmd_key_is_held_and_shift_stays_down() {
        let mut ks = KeyboardState::default();
        let shift = NSEventModifierFlags::Shift;
        let shift_cmd = NSEventModifierFlags::Shift | NSEventModifierFlags::Command;
        flags_changed_keyboard_state(&mut ks, MACOS_KEYCODE_LSHIFT, shift, true);
        flags_changed_keyboard_state(&mut ks, MACOS_KEYCODE_LWIN, shift_cmd, true);
        flags_changed_keyboard_state(&mut ks, MACOS_KEYCODE_RWIN, shift_cmd, true);
        update_keyboard_state_of(&mut ks, MACOS_KEYCODE_A, shift_cmd, true);

        flags_changed_keyboard_state(&mut ks, MACOS_KEYCODE_LWIN, shift_cmd, false);
        assert!(ks.is_key_down(VirtualKeyCode::A), "{ks:?}");

        flags_changed_keyboard_state(&mut ks, MACOS_KEYCODE_RWIN, shift, false);
        assert!(!ks.is_key_down(VirtualKeyCode::A), "{ks:?}");
        assert!(ks.is_key_down(VirtualKeyCode::LShift), "{ks:?}");
        assert!(ks.modifiers.shift, "{ks:?}");
    }
}
