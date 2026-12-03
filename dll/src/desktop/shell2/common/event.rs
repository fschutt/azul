//! Cross-platform event processing system.
//!
//! Shares frame-to-frame `FullWindowState` diffing, W3C event propagation, scrollbar
//! press routing (`azul_layout::press_router`), and input translation across desktop and
//! mobile backends through [`PlatformWindow`] and [`CommonWindowState`].
//!
//! Architectural invariants:
//! - `previous_window_state` (event-diff baseline) and `os_synced_state` (OS-sync baseline)
//!   are tracked separately so OS-reported changes emit events without echoing back to the WM.
//! - Backends mutate state via [`CommonWindowState::update_window_state`] or
//!   [`CommonWindowState::update_unsynced_state`], snapshot before mutations, and run
//!   `PlatformWindow::process_window_events` to dispatch callbacks and apply updates.

use alloc::sync::Arc;
use core::cell::RefCell;
use std::collections::BTreeMap;

use azul_core::{
    callbacks::LayoutCallbackInfo,
    dom::{DomId, NodeId},
    events::{
        EventFilter, FocusEventFilter, PreCallbackFilterResult, ProcessEventResult, SyntheticEvent,
        SystemChange,
    },
    geom::LogicalPosition,
    gl::*,
    hit_test::{DocumentId, PipelineId},
    id::NodeId as CoreNodeId,
    refany::RefAny,
    resources::{IdNamespace, ImageCache, RendererResources},
    styled_dom::NodeHierarchyItemId,
    window::{RawWindowHandle, VirtualKeyCode},
    FastBTreeSet,
};
use azul_layout::{
    callbacks::{Callback as LayoutCallback, CallbackInfo, ExternalSystemCallbacks},
    event_determination::determine_all_events,
    hit_test::FullHitTest,
    window::{LayoutWindow, ScrollbarDragState},
    window_state::{self, FullWindowState},
};
use rust_fontconfig::FcFontCache;

use crate::{
    desktop::wr_translate2::{self, AsyncHitTester, WrRenderApi},
    log_debug, log_error, log_trace, log_warn,
};

/// Logs focus and popup routing decisions to stderr when `AZ_FOCUS_TRACE=1`.
///
/// Takes `ShellSettings::focus_trace` as its first argument (pass a local copy when
/// the window is borrowed).
macro_rules! focus_trace {
    ($on:expr, $($t:tt)*) => {
        if $on {
            eprintln!("[focus] {}", format_args!($($t)*));
        }
    };
}

const AUTO_SCROLL_EDGE_THRESHOLD: f32 = 30.0;
/// Scroll speed in logical pixels per second at the autoscroll band edge (900 px/s
/// equals 15 px per frame at 60 Hz, independent of display refresh rate or frame drops).
const AUTO_SCROLL_MAX_SPEED_PX_PER_SEC: f32 = 900.0;
/// Longest tick the speed is scaled by. A window that was starved for a
/// second must not answer with a second's worth of scrolling in one jump.
const AUTO_SCROLL_MAX_TICK_SECS: f32 = 1.0 / 20.0;

/// Per-timer state persisted across drag-autoscroll ticks to compute frame-rate-independent scroll deltas.
#[derive(Debug, Clone, Default)]
struct AutoScrollTimerState {
    /// `frame_start` of the previous tick, or `None` on the first tick (starts the clock without scrolling).
    last_tick: Option<azul_core::task::Instant>,
    /// Anchor of the active text-selection drag once the pointer exceeds the drag threshold
    /// ([`has_left_press_point`]); remains latched until button release.
    drag_started_at: Option<LogicalPosition>,
}

/// Returns `true` if `pointer` has moved at least `threshold` logical pixels from `anchor`
/// (returns `false` for zero displacement or non-finite coordinates).
fn has_left_press_point(anchor: LogicalPosition, pointer: LogicalPosition, threshold: f32) -> bool {
    let (dx, dy) = (pointer.x - anchor.x, pointer.y - anchor.y);
    if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
        return false;
    }
    let threshold = if threshold.is_finite() { threshold.max(0.0) } else { 0.0 };
    dx * dx + dy * dy >= threshold * threshold
}

/// Returns the autoscroll edge band depth along an axis of `extent`, capped at one third
/// of the box so short controls (such as a ~24 px single-line `TextInput`) keep a middle dead zone.
fn auto_scroll_edge_band(extent: f32) -> f32 {
    if !extent.is_finite() || extent <= 0.0 {
        return 0.0;
    }
    AUTO_SCROLL_EDGE_THRESHOLD.min(extent / 3.0)
}

/// Computes the autoscroll delta for this tick from the pointer position relative to
/// `container` and `tick_secs`; positive values scroll toward the content end (down/right).
fn auto_scroll_delta(
    container: azul_core::geom::LogicalRect,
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
/// Canonical discrete scroll step in logical pixels (one wheel detent or line).
/// All backends convert discrete wheel detents to this unit while keeping precise trackpad deltas raw.
pub const WHEEL_SCROLL_PIXELS_PER_LINE: f32 = 20.0;
// Keyboard scrolling (a line, a page, Home / End) is measured in ONE place:
// `LayoutWindow::scroll_container_by_keyboard`, which the shells and the
// headless E2E runner call.

#[repr(C)]
struct EmptyRefAnyData(u8);

/// Parse a node type string into a NodeType.
/// Supports tag names ("div", "p", "span", "button", etc.)
/// and text content ("text:Hello World").
fn parse_node_type_from_str(s: &str) -> azul_core::dom::NodeType {
    use azul_core::dom::NodeType;
    if let Some(text) = s.strip_prefix("text:") {
        // The text holds its characters as the input rule has them, as every text does.
        let text = azul_css::input_chars::normalize_input_text(text).into_owned();
        return NodeType::Text(azul_css::css::BoxOrStatic::heap(text.into()));
    }
    match s.to_lowercase().as_str() {
        "html" => NodeType::Html,
        "head" => NodeType::Head,
        "body" => NodeType::Body,
        "div" => NodeType::Div,
        "p" => NodeType::P,
        "article" => NodeType::Article,
        "section" => NodeType::Section,
        "nav" => NodeType::Nav,
        "aside" => NodeType::Aside,
        "header" => NodeType::Header,
        "footer" => NodeType::Footer,
        "main" => NodeType::Main,
        "h1" => NodeType::H1,
        "h2" => NodeType::H2,
        "h3" => NodeType::H3,
        "h4" => NodeType::H4,
        "h5" => NodeType::H5,
        "h6" => NodeType::H6,
        "br" => NodeType::Br,
        "hr" => NodeType::Hr,
        "pre" => NodeType::Pre,
        "blockquote" => NodeType::BlockQuote,
        "ul" => NodeType::Ul,
        "ol" => NodeType::Ol,
        "li" => NodeType::Li,
        "table" => NodeType::Table,
        "thead" => NodeType::THead,
        "tbody" => NodeType::TBody,
        "tr" => NodeType::Tr,
        "th" => NodeType::Th,
        "td" => NodeType::Td,
        "form" => NodeType::Form,
        "label" => NodeType::Label,
        "input" => NodeType::Input,
        "button" => NodeType::Button,
        "select" => NodeType::Select,
        "textarea" => NodeType::TextArea,
        "span" => NodeType::Span,
        "a" => NodeType::A,
        "em" => NodeType::Em,
        "strong" => NodeType::Strong,
        "b" => NodeType::B,
        "i" => NodeType::I,
        "u" => NodeType::U,
        "code" => NodeType::Code,
        "img" | "image" => NodeType::Div, // image needs ImageRef, fallback to div
        "canvas" => NodeType::Canvas,
        "svg" => NodeType::Svg,
        "details" => NodeType::Details,
        "summary" => NodeType::Summary,
        "figure" => NodeType::Figure,
        "figcaption" => NodeType::FigCaption,
        _ => NodeType::Div, // default to div for unknown tags
    }
}

/// Maximum depth for recursive event processing (prevents infinite loops from callbacks)
// Event Processing Configuration

/// Maximum event-processing recursion depth when callbacks rebuild the DOM.
/// Shared with `azul_layout::e2e::runner` so headless runs match desktop shells.
const MAX_EVENT_RECURSION_DEPTH: usize = azul_layout::window::MAX_EVENT_RECURSION_DEPTH;

// Clipboard helpers delegate OS dispatch and typed `ClipboardPayload` conversion to `super::clipboard`.
use super::clipboard::{
    clipboard_content_to_payload, get_system_clipboard, payload_to_clipboard_content,
    set_system_clipboard,
};

/// Timer callback that autoscrolls the enclosing scroll container while a drag is active
/// and the pointer is near or past its edge; terminates once the drag ends.
extern "C" fn auto_scroll_timer_callback(
    mut data: RefAny,
    mut timer_info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    use azul_core::task::TerminateTimer;

    // Elapsed seconds since the previous tick so scroll speed is independent of refresh rate.
    let frame_start = timer_info.frame_start.clone();
    let tick_secs = match data.downcast_mut::<AutoScrollTimerState>() {
        Some(mut state) => {
            let elapsed = state.last_tick.as_ref().map_or(0.0, |last| {
                #[allow(clippy::cast_precision_loss)]
                {
                    frame_start.duration_since(last).as_nanos() as f32 / 1_000_000_000.0
                }
            });
            state.last_tick = Some(frame_start.clone());
            elapsed
        }
        // Fallback when timer state is absent: step by one nominal frame.
        None => timer_info.callback_info.get_layout_window().frame_step_s(),
    };

    // Access window state through callback_info
    let callback_info = &timer_info.callback_info;

    // Get current mouse position from window state
    let full_window_state = callback_info.get_current_window_state();

    // Keep timer alive for text-selection drags, node DnD, and OS file hovers (XDND/OLE has no button state).
    let dragging = full_window_state.mouse_state.left_down
        || callback_info.is_drag_active()
        || callback_info.get_hovered_file().is_some();
    if !dragging {
        return azul_core::callbacks::TimerCallbackReturn::terminate_unchanged();
    }

    // Accept OutOfWindow positions so dragging past the edge keeps scrolling (X11 LeaveNotify / Win32 WM_MOUSELEAVE).
    let mouse_position = match &full_window_state.mouse_state.cursor_position {
        azul_core::window::CursorPosition::InWindow(pos)
        | azul_core::window::CursorPosition::OutOfWindow(pos) => *pos,
        azul_core::window::CursorPosition::Uninitialized => {
            return azul_core::callbacks::TimerCallbackReturn::terminate_unchanged();
        }
    };

    // Text-selection drags only autoscroll after crossing the drag threshold so edge clicks do not shift the target.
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
                // Fallback when timer state is absent: test distance from anchor directly.
                None => has_left_press_point(anchor, mouse_position, threshold),
            };
            if !started {
                return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
            }
        }
    }

    // Use the focused node for text selection, falling back to the hovered node for DnD or file hovers.
    let anchor_node = callback_info
        .get_focused_node()
        .or_else(|| callback_info.get_deepest_hovered_node());
    let focused_node = match anchor_node {
        Some(node) => node,
        None => {
            return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
        }
    };

    let dom_id = focused_node.dom;
    let node_id = match focused_node.node.into_crate_internal() {
        Some(id) => id,
        None => {
            return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
        }
    };

    // Resolve the scroll box via LayoutWindow::drag_autoscroll_box (includes self-scrolling editables such as TextInput).
    let _ = node_id;
    let scroll_parent = match callback_info
        .get_layout_window()
        .drag_autoscroll_box(focused_node)
        .and_then(|n| n.node.into_crate_internal())
    {
        Some(parent_id) => parent_id,
        None => {
            // No scrollable ancestor; keep the timer running.
            return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
        }
    };

    // Get scroll node info for the scrollable ancestor
    let scroll_info = match callback_info.get_scroll_node_info(dom_id, scroll_parent) {
        Some(info) => info,
        None => {
            return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
        }
    };

    // `container_rect` is the static padding-box scrollport; subtract ancestor `ScrollChain`
    // offsets to convert `mouse_position` from window space into scrollport space.
    let ancestor_scroll = callback_info
        .get_layout_window()
        .scroll_manager
        .ancestor_scroll_offset(dom_id, scroll_parent);

    // Calculate scroll delta based on mouse distance from container edges
    let container = azul_core::geom::LogicalRect {
        origin: LogicalPosition::new(
            scroll_info.container_rect.origin.x - ancestor_scroll.x,
            scroll_info.container_rect.origin.y - ancestor_scroll.y,
        ),
        size: scroll_info.container_rect.size,
    };
    let delta = auto_scroll_delta(container, mouse_position, tick_secs);
    let (delta_x, delta_y) = (delta.x, delta.y);

    if delta_x.abs() < 0.01 && delta_y.abs() < 0.01 {
        // Mouse within container bounds — no scroll needed but keep timer running
        return azul_core::callbacks::TimerCallbackReturn::continue_unchanged();
    }

    // Calculate new scroll position and push ScrollTo
    let new_pos = LogicalPosition {
        x: (scroll_info.current_offset.x + delta_x)
            .max(0.0)
            .min(scroll_info.max_scroll_x),
        y: (scroll_info.current_offset.y + delta_y)
            .max(0.0)
            .min(scroll_info.max_scroll_y),
    };

    let hierarchy_id = NodeHierarchyItemId::from_crate_internal(Some(scroll_parent));
    timer_info.scroll_to(dom_id, hierarchy_id, new_pos);

    // Return DoNothing rather than RefreshDom: scroll_to already schedules a render via CallbackChange::ScrollTo.
    azul_core::callbacks::TimerCallbackReturn {
        should_update: azul_core::callbacks::Update::DoNothing,
        should_terminate: TerminateTimer::Continue,
    }
}

// Focus Restyle Helper

/// Queues a soft-keyboard visibility request on `LayoutWindow` so focus changes and
/// `CallbackInfo::request_soft_keyboard` apply in a defined order.
fn request_soft_keyboard_shared(window: Option<&mut LayoutWindow>, visible: bool) {
    if let Some(lw) = window {
        lw.text_edit_manager.request_soft_keyboard(visible);
    }
}

/// Shows or hides the platform soft keyboard (no-op on desktop; Android uses `InputMethodManager`,
/// while iOS drives visibility via `UIKeyInput` first-responder changes).
#[allow(unused_variables)]
fn set_soft_keyboard_visible(visible: bool) {
    #[cfg(target_os = "android")]
    crate::desktop::shell2::android::set_soft_keyboard_visible(visible);
    #[cfg(target_os = "ios")]
    crate::desktop::shell2::ios::set_soft_keyboard_visible(visible);
}

/// Plays a `HapticRequest` on the platform actuator (no-op on desktop backends without haptic hardware).
#[allow(unused_variables)]
fn play_haptic_native(request: &azul_core::haptics::HapticRequest) {
    #[cfg(target_os = "macos")]
    crate::desktop::shell2::macos::play_haptic(request);
    #[cfg(target_os = "android")]
    crate::desktop::shell2::android::play_haptic(request);
    #[cfg(target_os = "ios")]
    crate::desktop::shell2::ios::play_haptic(request);

    // Pen actuators are device-level (Windows only; macOS and Android have no public pen haptic API).
    #[cfg(target_os = "windows")]
    if request.target == azul_core::haptics::HapticTarget::Pen {
        crate::desktop::extra::haptics::windows::play_pen(request);
    }

    // Desktop gamepad rumble uses `gilrs` on Windows, Linux, and macOS (platform arms skip `HapticTarget::Gamepad`).
    // Android uses JNI `Vibrator`, and iOS caches per-controller CoreHaptics engines in `gamepad::apple`.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    if let azul_core::haptics::HapticTarget::Gamepad(pad) = request.target {
        // Select motor via `wants_strong_motor` in core (shared with Android).
        crate::desktop::extra::gamepad::desktop::rumble(
            pad,
            request.intensity_clamped(),
            request.duration_ms,
            request.wants_strong_motor(),
        );
    }
}

/// Dispatches a `SoundDecision` already approved by `SoundManager` to the platform audio or haptic backend.
fn play_sound_native(
    decision: &azul_core::sound::SoundDecision,
) -> azul_core::sound::SoundOutcome {
    use azul_core::sound::{SoundOutcome, SoundRoute};

    match &decision.route {
        SoundRoute::Haptic(pattern) => {
            play_haptic_native(&azul_core::haptics::HapticRequest::new(
                *pattern,
                azul_core::haptics::HapticTarget::System,
            ));
            SoundOutcome::Played
        }
        SoundRoute::Silent(why) => SoundOutcome::Skipped(String::from(why.code())),
        route @ (SoundRoute::Effect { .. }
        | SoundRoute::Ringtone { .. }
        | SoundRoute::MediaAction { .. }) => play_route_native(route),
    }
}

/// The platform's player of a sound route (an effect, a tone, a camera sound).
#[cfg(target_os = "android")]
fn play_route_native(route: &azul_core::sound::SoundRoute) -> azul_core::sound::SoundOutcome {
    crate::desktop::shell2::android::play_system_sound(route)
}

/// Desktop sound player (macOS alert/beep, Windows `MessageBeep`); unsupported routes return failure.
#[cfg(not(target_os = "android"))]
fn play_route_native(route: &azul_core::sound::SoundRoute) -> azul_core::sound::SoundOutcome {
    crate::desktop::extra::system_sounds::play(route)
}

/// Handles a restyle touching only `transform` and `opacity` (`GpuValueCache` keys):
/// publishes updated values and repaints, or rebuilds the DOM display list if unbound.
fn gpu_only_restyle_result(
    layout_window: &mut LayoutWindow,
    dom_id: DomId,
    restyle_result: &azul_core::styled_dom::RestyleResult,
) -> ProcessEventResult {
    if layout_window.publish_gpu_only_restyle(dom_id, &restyle_result.changed_nodes) {
        // Clear the paint-only pending CSS diff so headless service_frame does not treat it as a pending layout.
        layout_window.serve_paint_dirt(dom_id);
        ProcessEventResult::ShouldReRenderCurrentWindow
    } else {
        repaint_restyled_dom(layout_window, dom_id)
    }
}

/// Rebuilds the display list for `dom_id` after a paint-only restyle (clearing its staged
/// CSS diff) and requests a window repaint.
fn repaint_restyled_dom(layout_window: &mut LayoutWindow, dom_id: DomId) -> ProcessEventResult {
    layout_window.regenerate_display_list_for_dom(dom_id);
    ProcessEventResult::ShouldReRenderCurrentWindow
}

/// Re-runs the CSS cascade for `dom_id` when a drag state (`:dragging`, `:drag-over`)
/// changes and the sheet contains a left-of-subject rule (`left_state_mask`); returns whether it ran.
fn recascade_for_a_drag_state(
    layout_window: &mut LayoutWindow,
    dom_id: DomId,
    state: azul_css::dynamic_selector::PseudoStateType,
) -> bool {
    let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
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

/// Patches restyled decorations (background, border color, shadow) into the existing
/// display list via `patch_restyled_decorations`, falling back to a full DOM display-list rebuild.
fn repaint_restyled_nodes(
    layout_window: &mut LayoutWindow,
    dom_id: DomId,
    restyle_result: &azul_core::styled_dom::RestyleResult,
) -> ProcessEventResult {
    if layout_window.patch_restyled_decorations(dom_id, &restyle_result.changed_nodes) {
        return ProcessEventResult::ShouldReRenderCurrentWindow;
    }
    repaint_restyled_dom(layout_window, dom_id)
}

/// Applies an incremental `:seat-focus` restyle for a non-primary seat across affected DOMs.
fn apply_seat_focus_restyle(
    layout_window: &mut LayoutWindow,
    old_focus: Option<azul_core::dom::DomNodeId>,
    new_focus: Option<azul_core::dom::DomNodeId>,
) -> ProcessEventResult {
    use azul_core::diff::ChangeAccumulator;

    let old_focus = old_focus.filter(|n| {
        layout_window
            .focus_manager
            .seats_focusing(n)
            .iter()
            .all(|s| *s == 0)
    });
    let per_dom = layout_window.focus_change_per_dom(old_focus, new_focus);
    if per_dom.is_empty() {
        return ProcessEventResult::DoNothing;
    }
    let mut result = ProcessEventResult::DoNothing;
    for (dom_id, azul_layout::window::DomFocusChange { lost, gained, .. }) in per_dom {
        let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
            result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
            continue;
        };
        let restyle_result = layout_result
            .styled_dom
            .restyle_on_seat_focus_change(lost, gained);
        let r = if restyle_result.changed_nodes.is_empty() {
            // Seat focus rings are painted as a display-list post-pass, so rebuild even without CSS changes.
            if lost.is_some() || gained.is_some() {
                repaint_restyled_dom(layout_window, dom_id)
            } else {
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
        } else if restyle_result.gpu_only_changes {
            gpu_only_restyle_result(layout_window, dom_id, &restyle_result)
        } else {
            let mut accumulator = ChangeAccumulator::new();
            accumulator.merge_restyle_result(&restyle_result);
            if accumulator.needs_layout() {
                ProcessEventResult::ShouldIncrementalRelayout
            } else if accumulator.needs_paint_only() {
                repaint_restyled_dom(layout_window, dom_id)
            } else {
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
        };
        result = result.max(r);
    }
    result
}

/// Applies `:focus` and `:focus-within` restyles across all DOMs touched by a focus transition
/// (handles cross-DOM moves into or out of a `VirtualView`).
fn apply_focus_restyle(
    layout_window: &mut LayoutWindow,
    old_focus: Option<azul_core::dom::DomNodeId>,
    new_focus: Option<azul_core::dom::DomNodeId>,
) -> ProcessEventResult {
    let per_dom = layout_window.focus_change_per_dom(old_focus, new_focus);
    if per_dom.is_empty() {
        // No CSS restyle needed, but the caret and `:focus` paint depend on focus state.
        return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
    }
    let mut result = ProcessEventResult::DoNothing;
    for (dom_id, change) in per_dom {
        result = result.max(apply_focus_restyle_in_dom(layout_window, dom_id, change));
    }
    result
}

/// Returns `true` for focus-transition events (`Blur`, `FocusOut`, `Change`, `Focus`, `FocusIn`)
/// that name their transitioning node rather than targeting the current focus.
const fn is_focus_transition(event_type: azul_core::events::EventType) -> bool {
    use azul_core::events::EventType;
    matches!(
        event_type,
        EventType::Blur
            | EventType::FocusOut
            | EventType::Change
            | EventType::Focus
            | EventType::FocusIn
    )
}

fn apply_focus_restyle_in_dom(
    layout_window: &mut LayoutWindow,
    dom_id: DomId,
    change: azul_layout::window::DomFocusChange,
) -> ProcessEventResult {
    use azul_core::styled_dom::FocusChange;

    let (old_focus, new_focus) = (change.lost, change.gained);

    // The states before the flip: a declared `animation` fades from them.
    let before = layout_window.node_states(dom_id, old_focus.into_iter().chain(new_focus));
    // Focus visibility (`:focus-visible`) is set by the activating input route before restyling.
    let visible = layout_window.focus_manager.focus_is_visible;
    let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
        return ProcessEventResult::ShouldReRenderCurrentWindow;
    };

    // Apply restyle for focus change
    let mut restyle_result = layout_result.styled_dom.restyle_on_focus_change(
        FocusChange {
            lost_focus: old_focus,
            gained_focus: new_focus,
        },
        (change.lost_within, change.gained_within),
    );
    if let (Some(gained), true) = (new_focus, visible) {
        restyle_result.merge(
            layout_result
                .styled_dom
                .restyle_on_focus_visibility(gained, true),
        );
    }
    let _faded = layout_window.seed_state_change_transitions(dom_id, &before, &restyle_result.changed_nodes);

    log_debug!(
        super::debug_server::LogCategory::Input,
        "[Event] Focus restyle: needs_layout={}, needs_display_list={}, changed_nodes={}, \
         max_scope={:?}",
        restyle_result.needs_layout,
        restyle_result.needs_display_list,
        restyle_result.changed_nodes.len(),
        restyle_result.max_relayout_scope
    );

    if restyle_result.changed_nodes.is_empty() {
        // Focus rings, carets, and `:focus`-conditional borders are evaluated during display-list
        // construction rather than restyle, so rebuild the focused DOM's display list whenever focus changed.
        if old_focus.is_none() && new_focus.is_none() {
            return ProcessEventResult::ShouldReRenderCurrentWindow;
        }
        return repaint_restyled_dom(layout_window, dom_id);
    }

    stage_css_dirty(layout_window, dom_id, &restyle_result);

    if restyle_result.needs_layout {
        ProcessEventResult::ShouldIncrementalRelayout
    } else if restyle_result.gpu_only_changes {
        gpu_only_restyle_result(layout_window, dom_id, &restyle_result)
    } else {
        // Paint-only property changes (e.g., border color) are not GPU-cacheable and do not
        // trigger layout; rebuild this DOM's display list directly.
        repaint_restyled_dom(layout_window, dom_id)
    }
}

/// The css diff of a restyle, staged for the next layout pass of `dom_id`: `LayoutWindow::stage_css_dirty`, which the e2e runner
/// and the content chokepoint call as well (this was a second copy of its body).
fn stage_css_dirty(
    layout_window: &mut LayoutWindow,
    dom_id: DomId,
    restyle_result: &azul_core::styled_dom::RestyleResult,
) {
    layout_window.stage_css_dirty(dom_id, restyle_result);
}

/// Applies an incremental `:active` restyle for press and release transitions; on release,
/// deactivates all active nodes in the DOM because the pointer may have moved off target.
fn apply_active_restyle(
    layout_window: &mut LayoutWindow,
    pressed_per_dom: BTreeMap<DomId, Vec<NodeId>>,
    released: bool,
) -> ProcessEventResult {
    use azul_core::diff::ChangeAccumulator;

    let mut result = ProcessEventResult::DoNothing;
    let dom_ids: Vec<DomId> = if released {
        layout_window.layout_results.keys().copied().collect()
    } else {
        pressed_per_dom.keys().copied().collect()
    };
    for dom_id in dom_ids {
        let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
            continue;
        };
        let deactivated: Vec<NodeId> = if released {
            layout_result
                .styled_dom
                .styled_nodes
                .as_container()
                .internal
                .iter()
                .enumerate()
                .filter(|(_, n)| n.styled_node_state.active)
                .map(|(i, _)| NodeId::new(i))
                .collect()
        } else {
            Vec::new()
        };
        // Per CSS Selectors 4, `:active` applies to the target and its ancestors;
        // MouseDown hits only the deepest node, so walk up the hierarchy here.
        let activated = {
            let hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
            let mut out = Vec::new();
            for node in pressed_per_dom.get(&dom_id).cloned().unwrap_or_default() {
                let mut cur = Some(node);
                while let Some(n) = cur {
                    if !out.contains(&n) {
                        out.push(n);
                    }
                    cur = hierarchy
                        .get(n)
                        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
                }
            }
            out
        };
        if deactivated.is_empty() && activated.is_empty() {
            continue;
        }
        // The states before the flip: a declared `animation` fades from them.
        let before = layout_window.node_states(
            dom_id,
            deactivated.iter().chain(activated.iter()).copied(),
        );
        let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
            continue;
        };
        let restyle_result = layout_result.styled_dom.restyle_on_state_change(
            None, // focus
            None, // hover
            Some(azul_core::styled_dom::ActiveChange {
                deactivated,
                activated,
            }),
        );
        let _faded = layout_window.seed_state_change_transitions(dom_id, &before, &restyle_result.changed_nodes);

        if restyle_result.changed_nodes.is_empty() {
            continue;
        }

        stage_css_dirty(layout_window, dom_id, &restyle_result);

        let r = if restyle_result.gpu_only_changes {
            gpu_only_restyle_result(layout_window, dom_id, &restyle_result)
        } else {
            let mut accumulator = ChangeAccumulator::new();
            accumulator.merge_restyle_result(&restyle_result);
            if accumulator.needs_layout() {
                ProcessEventResult::ShouldIncrementalRelayout
            } else if accumulator.needs_paint_only() {
                repaint_restyled_nodes(layout_window, dom_id, &restyle_result)
            } else {
                // No layout or paint changes (e.g., cursor-only property); clear staged diff and request repaint.
                layout_window.serve_paint_dirt(dom_id);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
        };

        result = result.max_self(r);
    }
    result
}

/// Applies an incremental `:hover` restyle for `MouseEnter` / `MouseLeave` targets and
/// classifies the resulting `ProcessEventResult`.
pub(crate) fn apply_hover_restyle(
    layout_window: &mut LayoutWindow,
    changes_per_dom: BTreeMap<DomId, azul_core::styled_dom::HoverChange>,
) -> ProcessEventResult {
    use azul_core::diff::ChangeAccumulator;

    let mut result = ProcessEventResult::DoNothing;
    for (dom_id, hover_change) in changes_per_dom {
        // The states before the flip: a declared `animation` fades from them.
        let before = layout_window.node_states(
            dom_id,
            hover_change
                .left_nodes
                .iter()
                .chain(hover_change.entered_nodes.iter())
                .copied(),
        );
        let Some(layout_result) = layout_window.layout_results.get_mut(&dom_id) else {
            continue;
        };
        let restyle_result = layout_result.styled_dom.restyle_on_state_change(
            None, // focus
            Some(hover_change),
            None, // active
        );
        // Before the empty check: a property in mid-fade is invisible to the
        // restyle's diff (its override answers for both states), and its
        // reversal is still owed.
        let _faded = layout_window.seed_state_change_transitions(dom_id, &before, &restyle_result.changed_nodes);
        if restyle_result.changed_nodes.is_empty() {
            continue;
        }

        stage_css_dirty(layout_window, dom_id, &restyle_result);

        // Classify restyle changes: GPU-only updates, paint-only display-list rebuilds, or incremental relayout.
        let r = if restyle_result.gpu_only_changes {
            gpu_only_restyle_result(layout_window, dom_id, &restyle_result)
        } else {
            let mut accumulator = ChangeAccumulator::new();
            accumulator.merge_restyle_result(&restyle_result);
            if accumulator.needs_layout() {
                ProcessEventResult::ShouldIncrementalRelayout
            } else if accumulator.needs_paint_only() {
                repaint_restyled_nodes(layout_window, dom_id, &restyle_result)
            } else {
                // No layout or paint changes (e.g., cursor-only property); clear staged diff and request repaint.
                layout_window.serve_paint_dirt(dom_id);
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
        };
        result = result.max(r);
    }
    result
}

// CSD resize edges

/// Frameless window edge hit by a pointer press within [`CSD_RESIZE_BAND_PX`]; backends
/// map this to native interactive resize (`xdg_toplevel.resize`, `_NET_WM_MOVERESIZE`, `WM_NCLBUTTONDOWN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsdResizeEdge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Width of the invisible resize band along frameless-window borders.
pub const CSD_RESIZE_BAND_PX: f32 = 8.0;

/// Hit-tests the CSD resize band along the edges of a window of `size`; callers gate on
/// undecorated window flags.
#[must_use]
pub fn csd_resize_edge_at(
    pos: LogicalPosition,
    size: azul_core::geom::LogicalSize,
    band: f32,
) -> Option<CsdResizeEdge> {
    let l = pos.x <= band;
    let r = pos.x >= size.width - band;
    let t = pos.y <= band;
    let b = pos.y >= size.height - band;
    Some(match (l, r, t, b) {
        (true, _, true, _) => CsdResizeEdge::TopLeft,
        (_, true, true, _) => CsdResizeEdge::TopRight,
        (true, _, _, true) => CsdResizeEdge::BottomLeft,
        (_, true, _, true) => CsdResizeEdge::BottomRight,
        (true, ..) => CsdResizeEdge::Left,
        (_, true, ..) => CsdResizeEdge::Right,
        (_, _, true, _) => CsdResizeEdge::Top,
        (_, _, _, true) => CsdResizeEdge::Bottom,
        _ => return None,
    })
}

/// Returns `true` if a scrollbar-handled button event should stop before updating `mouse_state`
/// or running the event pass. Presses on a scrollbar stop here; releases ending a thumb drag
/// must continue so `left_down` clears and the gesture session closes.
pub const fn scrollbar_stops_the_button_event(is_down: bool, scrollbar_acted: bool) -> bool {
    scrollbar_acted && is_down
}

#[cfg(test)]
mod scrollbar_button_event_tests {
    use super::scrollbar_stops_the_button_event;

    /// A press on a scrollbar part is the scrollbar's alone: a press on a
    /// thumb is not a press on the document, and its own handler answers it.
    #[test]
    fn a_press_on_a_scrollbar_part_is_the_scrollbars_alone() {
        assert!(scrollbar_stops_the_button_event(true, true));
    }

    /// Unhandled button events pass through to the normal event pipeline.
    #[test]
    fn a_button_the_scrollbar_did_not_act_on_always_continues() {
        assert!(!scrollbar_stops_the_button_event(true, false));
        assert!(!scrollbar_stops_the_button_event(false, false));
    }

    /// Releases ending a scrollbar thumb drag must not be swallowed so `left_down` clears
    /// and the release pipeline runs.
    #[test]
    fn a_release_that_ends_a_scrollbar_drag_still_reports_the_button_going_up() {
        assert!(!scrollbar_stops_the_button_event(false, true));
    }
}

/// Returns the node to classify a `DragStart` against, preferring the press-point
/// `drag_source` over the current hover target (coalesced motion can move 50-100 px before threshold).
pub(crate) fn drag_classification_target(
    drag_source: Option<azul_core::dom::DomNodeId>,
    event_target: Option<azul_core::dom::DomNodeId>,
) -> Option<azul_core::dom::DomNodeId> {
    drag_source.or(event_target)
}

/// Returns sorted, deduplicated node IDs in `styled_dom` that registered `EventFilter::Window`
/// callbacks (from `StyledDom::nodes_with_window_callbacks`).
pub(crate) fn nodes_listening_to_window_events(
    styled_dom: &azul_core::styled_dom::StyledDom,
) -> Vec<NodeId> {
    let mut nodes: Vec<NodeId> = styled_dom
        .nodes_with_window_callbacks
        .as_ref()
        .iter()
        .filter_map(|id| id.into_crate_internal())
        .collect();
    nodes.sort_unstable();
    nodes.dedup();
    nodes
}

#[cfg(test)]
mod drag_classification_tests {
    use azul_core::{
        dom::{DomId, DomNodeId, NodeId},
        styled_dom::NodeHierarchyItemId,
    };

    use super::drag_classification_target;

    fn node(i: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
        }
    }

    #[test]
    fn a_drag_is_classified_from_where_it_started() {
        // The pointer has already moved on - that must not decide what is
        // being dragged.
        assert_eq!(
            drag_classification_target(Some(node(7)), Some(node(99))),
            Some(node(7))
        );
    }

    #[test]
    fn without_a_press_node_the_events_own_target_stands_in() {
        assert_eq!(drag_classification_target(None, Some(node(99))), Some(node(99)));
        assert_eq!(drag_classification_target(None, None), None);
    }
}

/// Returns the CSD resize edge for a pointer press if `frameless` is true and the window
/// is neither maximized nor fullscreen. Backends determine `frameless` (on X11 only
/// `WindowDecorations::None` lacks WM handles; on Wayland `NoTitle` and `NoControls` use CSD too).
pub fn csd_resize_edge_for_press(
    pos: LogicalPosition,
    frameless: bool,
    size: azul_core::geom::LogicalSize,
    frame: azul_core::window::WindowFrame,
    band: f32,
) -> Option<CsdResizeEdge> {
    if !frameless {
        return None;
    }
    if matches!(
        frame,
        azul_core::window::WindowFrame::Maximized | azul_core::window::WindowFrame::Fullscreen
    ) {
        return None;
    }
    csd_resize_edge_at(pos, size, band)
}

#[cfg(test)]
mod csd_resize_edge_tests {
    use azul_core::geom::{LogicalPosition, LogicalSize};

    use super::*;

    fn size() -> LogicalSize {
        LogicalSize {
            width: 800.0,
            height: 600.0,
        }
    }

    #[test]
    fn corners_edges_and_center() {
        let p = |x, y| LogicalPosition { x, y };
        assert_eq!(
            csd_resize_edge_at(p(2.0, 2.0), size(), 8.0),
            Some(CsdResizeEdge::TopLeft)
        );
        assert_eq!(
            csd_resize_edge_at(p(797.0, 3.0), size(), 8.0),
            Some(CsdResizeEdge::TopRight)
        );
        assert_eq!(
            csd_resize_edge_at(p(1.0, 599.0), size(), 8.0),
            Some(CsdResizeEdge::BottomLeft)
        );
        assert_eq!(
            csd_resize_edge_at(p(799.0, 598.0), size(), 8.0),
            Some(CsdResizeEdge::BottomRight)
        );
        assert_eq!(
            csd_resize_edge_at(p(400.0, 4.0), size(), 8.0),
            Some(CsdResizeEdge::Top)
        );
        assert_eq!(
            csd_resize_edge_at(p(400.0, 597.0), size(), 8.0),
            Some(CsdResizeEdge::Bottom)
        );
        assert_eq!(
            csd_resize_edge_at(p(3.0, 300.0), size(), 8.0),
            Some(CsdResizeEdge::Left)
        );
        assert_eq!(
            csd_resize_edge_at(p(796.0, 300.0), size(), 8.0),
            Some(CsdResizeEdge::Right)
        );
        assert_eq!(csd_resize_edge_at(p(400.0, 300.0), size(), 8.0), None);
        // just inside the band boundary
        assert_eq!(
            csd_resize_edge_at(p(8.0, 300.0), size(), 8.0),
            Some(CsdResizeEdge::Left)
        );
        assert_eq!(csd_resize_edge_at(p(8.1, 300.0), size(), 8.0), None);
    }

    /// Maximized and fullscreen windows have no resizable CSD edges, keeping the top 8 px
    /// band available for title-bar clicks.
    #[test]
    fn a_maximized_window_has_no_resize_edges() {
        use azul_core::window::{WindowDecorations, WindowFrame};
        let top = LogicalPosition { x: 400.0, y: 2.0 };

        // Undecorated and normal: the band is active.
        assert_eq!(
            csd_resize_edge_for_press(
                top,
                true,
                size(),
                WindowFrame::Normal,
                8.0
            ),
            Some(CsdResizeEdge::Top)
        );

        // Undecorated and maximized: no edge to resize.
        assert_eq!(
            csd_resize_edge_for_press(
                top,
                true,
                size(),
                WindowFrame::Maximized,
                8.0
            ),
            None
        );
        assert_eq!(
            csd_resize_edge_for_press(
                top,
                true,
                size(),
                WindowFrame::Fullscreen,
                8.0
            ),
            None
        );

        // The window manager draws the frame: never our band.
        assert_eq!(
            csd_resize_edge_for_press(
                top,
                false,
                size(),
                WindowFrame::Normal,
                8.0
            ),
            None
        );
    }
}

// Button state bitfield constants for `record_input_sample`.
pub const BUTTON_STATE_NONE: u8 = 0x00;
pub const BUTTON_STATE_LEFT: u8 = 0x01;
pub const BUTTON_STATE_RIGHT: u8 = 0x02;
pub const BUTTON_STATE_MIDDLE: u8 = 0x04;

// Platform-Specific Timer Management

/// Hit test node structure for event routing.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct HitTestNode {
    pub dom_id: u64,
    pub node_id: u64,
}

/// Returns `true` for direct user-initiated input events (used to mark the app interactive
/// for `AZ_STARTUP=1`; excludes focus, window, and lifecycle events).
#[must_use]
pub fn is_user_input_event(event_type: azul_core::events::EventType) -> bool {
    use azul_core::events::EventType;
    matches!(
        event_type,
        EventType::MouseDown
            | EventType::MouseUp
            | EventType::Click
            | EventType::DoubleClick
            | EventType::ContextMenu
            | EventType::KeyDown
            | EventType::KeyUp
            | EventType::KeyPress
            | EventType::Scroll
            | EventType::TouchStart
            | EventType::TouchEnd
            | EventType::LongPress
    )
}

/// Disjoint mutable field borrows passed to `invoke_single_callback` so trait methods
/// avoid conflicting `&mut self` borrows.
pub struct InvokeSingleCallbackBorrows<'a> {
    /// Mutable layout window for callback invocation
    pub layout_window: &'a mut LayoutWindow,
    /// Raw window handle for platform identification
    pub window_handle: RawWindowHandle,
    /// OpenGL context pointer
    pub gl_context_ptr: &'a OptionGlContextPtr,
    /// Cloned font cache (FcFontCache doesn't support &mut access)
    pub fc_cache_clone: FcFontCache,
    /// System style (Arc, cheap to clone)
    pub system_style: Arc<azul_css::system::SystemStyle>,
    /// Previous window state
    pub previous_window_state: &'a Option<FullWindowState>,
    /// Current window state
    pub current_window_state: &'a FullWindowState,
    /// Renderer resources
    pub renderer_resources: &'a mut RendererResources,
}

/// Disjoint field borrows from `CommonWindowState` for a layout pass (`layout_window` is
/// `None` on X11/Wayland before initial layout).
pub struct LayoutPassBorrows<'a> {
    /// The layout window the pass drives
    pub layout_window: Option<&'a mut LayoutWindow>,
    /// The state the pass lays out against
    pub current_window_state: &'a FullWindowState,
    /// The event-diff baseline (callback passes report transitions from it)
    pub previous_window_state: &'a Option<FullWindowState>,
    /// The resource pool the pass fills
    pub renderer_resources: &'a mut RendererResources,
    /// OpenGL context pointer
    pub gl_context_ptr: &'a OptionGlContextPtr,
    /// Shared font cache
    pub fc_cache: &'a Arc<FcFontCache>,
    /// System style
    pub system_style: &'a Arc<azul_css::system::SystemStyle>,
    /// Shared application data
    pub app_data: &'a Arc<RefCell<RefAny>>,
    /// What the environment asked of the app, read once at its start
    pub settings: &'a crate::desktop::app_settings::AppSettings,
    /// The marks of the app's start (`AZ_STARTUP=1`): the pass reports its phases on it
    pub startup: &'a crate::desktop::startup_timeline::StartupTimeline,
}

/// Origin of a window-state mutation for [`CommonWindowState::update_window_state`]:
/// [`App`](WindowStateSource::App) pushes changes to the OS via `sync_window_state()`, while
/// [`Os`](WindowStateSource::Os) advances `os_synced_state` in lockstep to suppress echoes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowStateSource {
    /// Application/API requested change -> `sync_window_state()` applies it to the OS.
    App,
    /// OS-reported change (already applied) -> never echoed back.
    Os,
}

// Input-delta validation (R2)

// Window-state validation via `ShellSettings::validation_enabled`: always on in debug
// builds, opt-in via `AZ_VALIDATE=1` in release builds.

/// Returns the first event-bearing field on which two `FullWindowState` values differ.
/// Uses an exhaustive allow-list matching `determine_all_events` (excluding OS-synced or
/// bookkeeping fields such as `ime_position` and `title` updated outside event passes).
fn first_differing_state_field(a: &FullWindowState, b: &FullWindowState) -> Option<&'static str> {
    let FullWindowState {
        size,
        position,
        flags,
        window_focused,
        mode: theme,
        monitor_id,
        mouse_state,
        pointer_seats,
        keyboard_state,
        keyboard_seats,
        touch_state,
        // Not event-bearing — see the doc above. Never compared.
        platform_specific_options: _,
        window_id: _,
        title: _,
        layout_callback: _,
        ime_position: _,
        renderer_options: _,
        debug_state: _,
        background_color: _,
        active_route: _,
    } = a;

    if size.dimensions != b.size.dimensions {
        return Some("size.dimensions");
    }
    if size.dpi != b.size.dpi {
        return Some("size.dpi");
    }
    if *position != b.position {
        return Some("position");
    }
    if flags.frame != b.flags.frame {
        return Some("flags.frame");
    }
    if flags.close_requested != b.flags.close_requested {
        return Some("flags.close_requested");
    }
    if *window_focused != b.window_focused {
        return Some("window_focused");
    }
    if *theme != b.mode {
        return Some("theme");
    }
    if *monitor_id != b.monitor_id {
        return Some("monitor_id");
    }
    if *mouse_state != b.mouse_state {
        return Some("mouse_state");
    }
    // Non-primary pointer seats emit events just like the primary seat.
    if *pointer_seats != b.pointer_seats {
        return Some("pointer_seats");
    }
    if *keyboard_state != b.keyboard_state {
        return Some("keyboard_state");
    }
    if *keyboard_seats != b.keyboard_seats {
        return Some("keyboard_seats");
    }
    if *touch_state != b.touch_state {
        return Some("touch_state");
    }
    None
}

/// Outcome returned by [`PlatformWindow::request_window_close`].
#[derive(Debug, Clone, Copy)]
pub struct WindowCloseOutcome {
    /// `close_requested` remained `true` after the pass (no callback vetoed), so the close proceeds.
    pub confirmed: bool,
    /// The pass result, so a close callback that restyles (an "unsaved
    /// changes" prompt) still gets its relayout or repaint.
    pub result: ProcessEventResult,
}

/// Extracts fields diffed by `sync_window_state()` against `os_synced_state`, used by
/// [`CommonWindowState::update_unsynced_state`] to verify they remain unchanged.
fn os_synced_fields(
    state: &FullWindowState,
) -> (
    azul_css::AzString,
    azul_core::window::WindowSize,
    azul_core::window::WindowPosition,
    azul_core::window::WindowFlags,
) {
    (state.title.clone(), state.size, state.position, state.flags)
}

/// How a menu item's callback was triggered (see `PlatformWindow::invoke_menu_callback`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuInvocation {
    /// Activated via an OS menu or window-drawn menu outside an input pass;
    /// `site` names the backend for `AZ_VALIDATE`.
    Native { site: &'static str },
    /// The shared accelerator dispatch, inside an input pass.
    Accelerator,
}

pub fn check_input_delta_consumed(
    validation_enabled: bool,
    previous: Option<&FullWindowState>,
    current: &FullWindowState,
    site: &str,
) {
    if !validation_enabled {
        return;
    }
    let Some(previous) = previous else {
        return; // no baseline yet on the first frame
    };
    if let Some(field) = first_differing_state_field(previous, current) {
        log_error!(
            super::debug_server::LogCategory::Window,
            "[AZ_VALIDATE] unconsumed input delta at {}: previous_window_state.{} != \
             current_window_state.{} — a handler mutated the current state without running \
             process_window_events(), and this snapshot is about to delete that event",
            site,
            field,
            field
        );
        panic!(
            "[AZ_VALIDATE] unconsumed input delta at {site}: previous_window_state.{field} != \
             current_window_state.{field}"
        );
    }
}

// Pure platform input-translation functions used by `#[cfg(target_os = ...)]` backends;
// kept here so host `cargo test` runs exercise every platform table.

/// Decodes one UTF-16 code unit from a Win32 `WM_CHAR` / `WM_IME_CHAR` stream, pairing
/// surrogates via `high_surrogate`. Returns `None` while awaiting a low surrogate, on
/// unpaired low surrogates, or for control characters.
#[must_use]
pub fn win32_utf16_stream_char(high_surrogate: &mut Option<u16>, code_unit: u32) -> Option<char> {
    if (0xD800..=0xDBFF).contains(&code_unit) {
        *high_surrogate = Some(code_unit as u16);
        return None;
    }
    if (0xDC00..=0xDFFF).contains(&code_unit) {
        let high = high_surrogate.take()?;
        let pair = [high, code_unit as u16];
        return match char::decode_utf16(pair.iter().copied()).next() {
            Some(Ok(chr)) => Some(chr),
            _ => None,
        };
    }
    *high_surrogate = None;
    char::from_u32(code_unit).filter(|chr| !chr.is_control())
}

/// Converts Win32 `SPI_GETWHEELSCROLLLINES` to logical pixels per wheel notch by scaling
/// [`WHEEL_SCROLL_PIXELS_PER_LINE`] against the Windows default of 3 lines (`viewport_extent`
/// handles `WHEEL_PAGESCROLL`; `0` returns `0.0` to disable wheel scrolling).
#[must_use]
pub fn win32_wheel_pixels_per_notch(wheel_scroll_lines: u32, viewport_extent: f32) -> f32 {
    // The SPI_GETWHEELSCROLLLINES sentinel for "scroll one screen at a time".
    const WHEEL_PAGESCROLL: u32 = u32::MAX;
    const DEFAULT_WHEEL_SCROLL_LINES: f32 = 3.0;

    if wheel_scroll_lines == WHEEL_PAGESCROLL {
        viewport_extent
    } else {
        WHEEL_SCROLL_PIXELS_PER_LINE * (wheel_scroll_lines as f32 / DEFAULT_WHEEL_SCROLL_LINES)
    }
}

/// Converts one axis of a macOS scroll delta to logical pixels; precise devices pass
/// through raw, while discrete wheel line deltas (+/-1 per notch) scale by [`WHEEL_SCROLL_PIXELS_PER_LINE`].
#[must_use]
pub fn discrete_scroll_delta_to_pixels(raw_delta: f64, has_precise_deltas: bool) -> f64 {
    if has_precise_deltas {
        raw_delta
    } else {
        raw_delta * f64::from(WHEEL_SCROLL_PIXELS_PER_LINE)
    }
}

/// Translates a macOS hardware keycode (`NSEvent::keyCode`) to a [`VirtualKeyCode`]
/// (covers navigation/function/modifier keys whose PUA chars `U+F700..U+F7FF` are ignored
/// by text input). Keycode list: <https://eastmanreference.com/complete-list-of-applescript-key-codes>
#[must_use]
pub fn macos_keycode_to_virtual_key(keycode: u16) -> Option<VirtualKeyCode> {
    match keycode {
        0x00 => Some(VirtualKeyCode::A),
        0x01 => Some(VirtualKeyCode::S),
        0x02 => Some(VirtualKeyCode::D),
        0x03 => Some(VirtualKeyCode::F),
        0x04 => Some(VirtualKeyCode::H),
        0x05 => Some(VirtualKeyCode::G),
        0x06 => Some(VirtualKeyCode::Z),
        0x07 => Some(VirtualKeyCode::X),
        0x08 => Some(VirtualKeyCode::C),
        0x09 => Some(VirtualKeyCode::V),
        0x0B => Some(VirtualKeyCode::B),
        0x0C => Some(VirtualKeyCode::Q),
        0x0D => Some(VirtualKeyCode::W),
        0x0E => Some(VirtualKeyCode::E),
        0x0F => Some(VirtualKeyCode::R),
        0x10 => Some(VirtualKeyCode::Y),
        0x11 => Some(VirtualKeyCode::T),
        0x12 => Some(VirtualKeyCode::Key1),
        0x13 => Some(VirtualKeyCode::Key2),
        0x14 => Some(VirtualKeyCode::Key3),
        0x15 => Some(VirtualKeyCode::Key4),
        0x16 => Some(VirtualKeyCode::Key6),
        0x17 => Some(VirtualKeyCode::Key5),
        0x18 => Some(VirtualKeyCode::Equals),
        0x19 => Some(VirtualKeyCode::Key9),
        0x1A => Some(VirtualKeyCode::Key7),
        0x1B => Some(VirtualKeyCode::Minus),
        0x1C => Some(VirtualKeyCode::Key8),
        0x1D => Some(VirtualKeyCode::Key0),
        0x1E => Some(VirtualKeyCode::RBracket),
        0x1F => Some(VirtualKeyCode::O),
        0x20 => Some(VirtualKeyCode::U),
        0x21 => Some(VirtualKeyCode::LBracket),
        0x22 => Some(VirtualKeyCode::I),
        0x23 => Some(VirtualKeyCode::P),
        0x24 => Some(VirtualKeyCode::Return),
        0x25 => Some(VirtualKeyCode::L),
        0x26 => Some(VirtualKeyCode::J),
        0x27 => Some(VirtualKeyCode::Apostrophe),
        0x28 => Some(VirtualKeyCode::K),
        0x29 => Some(VirtualKeyCode::Semicolon),
        0x2A => Some(VirtualKeyCode::Backslash),
        0x2B => Some(VirtualKeyCode::Comma),
        0x2C => Some(VirtualKeyCode::Slash),
        0x2D => Some(VirtualKeyCode::N),
        0x2E => Some(VirtualKeyCode::M),
        0x2F => Some(VirtualKeyCode::Period),
        0x30 => Some(VirtualKeyCode::Tab),
        0x31 => Some(VirtualKeyCode::Space),
        0x32 => Some(VirtualKeyCode::Grave),
        0x33 => Some(VirtualKeyCode::Back),
        0x35 => Some(VirtualKeyCode::Escape),
        0x37 => Some(VirtualKeyCode::LWin), // Command
        0x38 => Some(VirtualKeyCode::LShift),
        0x39 => Some(VirtualKeyCode::Capital), // Caps Lock
        0x3A => Some(VirtualKeyCode::LAlt),    // Option
        0x3B => Some(VirtualKeyCode::LControl),
        0x36 => Some(VirtualKeyCode::RWin), // Right Command
        0x3C => Some(VirtualKeyCode::RShift),
        0x3D => Some(VirtualKeyCode::RAlt),
        0x3E => Some(VirtualKeyCode::RControl),
        // Keypad. Its digits/operators also produce ordinary characters, so the
        // text-insert path in handle_key_down keeps working; these entries are
        // what gives them a VirtualKeyDown as well.
        0x41 => Some(VirtualKeyCode::NumpadDecimal),
        0x43 => Some(VirtualKeyCode::NumpadMultiply),
        0x45 => Some(VirtualKeyCode::NumpadAdd),
        0x47 => Some(VirtualKeyCode::Numlock), // Keypad Clear sits in the NumLock position
        0x4B => Some(VirtualKeyCode::NumpadDivide),
        0x4C => Some(VirtualKeyCode::NumpadEnter),
        0x4E => Some(VirtualKeyCode::NumpadSubtract),
        0x51 => Some(VirtualKeyCode::NumpadEquals),
        0x52 => Some(VirtualKeyCode::Numpad0),
        0x53 => Some(VirtualKeyCode::Numpad1),
        0x54 => Some(VirtualKeyCode::Numpad2),
        0x55 => Some(VirtualKeyCode::Numpad3),
        0x56 => Some(VirtualKeyCode::Numpad4),
        0x57 => Some(VirtualKeyCode::Numpad5),
        0x58 => Some(VirtualKeyCode::Numpad6),
        0x59 => Some(VirtualKeyCode::Numpad7),
        0x5B => Some(VirtualKeyCode::Numpad8),
        0x5C => Some(VirtualKeyCode::Numpad9),
        // Function row. macOS orders these by hardware position, not by number.
        0x60 => Some(VirtualKeyCode::F5),
        0x61 => Some(VirtualKeyCode::F6),
        0x62 => Some(VirtualKeyCode::F7),
        0x63 => Some(VirtualKeyCode::F3),
        0x64 => Some(VirtualKeyCode::F8),
        0x65 => Some(VirtualKeyCode::F9),
        0x67 => Some(VirtualKeyCode::F11),
        0x6D => Some(VirtualKeyCode::F10),
        0x6E => Some(VirtualKeyCode::Apps), // PC "Menu" / contextual-menu key
        0x6F => Some(VirtualKeyCode::F12),
        0x76 => Some(VirtualKeyCode::F4),
        0x7A => Some(VirtualKeyCode::F1),
        0x78 => Some(VirtualKeyCode::F2),
        // The extended function row (`kVK_F13`..`kVK_F20`, Events.h), just as
        // scattered. Also what the Carbon global-hotkey backend inverts: a
        // missing arm made every F13..F20 hotkey `KeyNotMappable`.
        0x69 => Some(VirtualKeyCode::F13),
        0x6B => Some(VirtualKeyCode::F14),
        0x71 => Some(VirtualKeyCode::F15),
        0x6A => Some(VirtualKeyCode::F16),
        0x40 => Some(VirtualKeyCode::F17),
        0x4F => Some(VirtualKeyCode::F18),
        0x50 => Some(VirtualKeyCode::F19),
        0x5A => Some(VirtualKeyCode::F20),
        // Navigation cluster. These emit Private-Use-Area characters
        // (U+F700..U+F7FF), which handle_key_down correctly refuses to insert as
        // text — so without an entry here they produced no engine event AT ALL.
        0x73 => Some(VirtualKeyCode::Home),
        0x74 => Some(VirtualKeyCode::PageUp),
        0x75 => Some(VirtualKeyCode::Delete), // ForwardDelete (Back = 0x33 is Backspace)
        0x77 => Some(VirtualKeyCode::End),
        0x79 => Some(VirtualKeyCode::PageDown),
        0x7B => Some(VirtualKeyCode::Left),
        0x7C => Some(VirtualKeyCode::Right),
        0x7D => Some(VirtualKeyCode::Down),
        0x7E => Some(VirtualKeyCode::Up),
        _ => None,
    }
}

/// Maps a macOS hardware `keycode` using the active keyboard layout's unshifted character
/// (`layout_char`) so shortcuts follow layout letters (e.g., Cmd+Z on AZERTY/QWERTZ).
/// Keys producing non-ASCII characters or no character fall back to their physical US keycode.
#[must_use]
pub fn macos_keycode_in_layout(keycode: u16, layout_char: Option<char>) -> Option<VirtualKeyCode> {
    let place = macos_keycode_to_virtual_key(keycode)?;
    if !is_layout_key(place) {
        return Some(place);
    }
    layout_char
        .and_then(virtual_key_printing)
        .or(Some(place))
}

/// Whether the key at macOS keycode `keycode` takes its meaning from the
/// keyboard layout ([`macos_keycode_in_layout`] asks the layout only then).
#[must_use]
pub fn macos_keycode_follows_layout(keycode: u16) -> bool {
    macos_keycode_to_virtual_key(keycode).is_some_and(is_layout_key)
}

/// Whether a key's meaning comes from the keyboard layout: the letters,
/// digits and signs of the main block, the keys a layout engraves
/// differently. Everything else is named by its place on every layout.
const fn is_layout_key(key: VirtualKeyCode) -> bool {
    use VirtualKeyCode as K;
    matches!(
        key,
        K::A | K::B | K::C | K::D | K::E | K::F | K::G | K::H | K::I | K::J | K::K | K::L | K::M
            | K::N | K::O | K::P | K::Q | K::R | K::S | K::T | K::U | K::V | K::W | K::X | K::Y
            | K::Z | K::Key0 | K::Key1 | K::Key2 | K::Key3 | K::Key4 | K::Key5 | K::Key6
            | K::Key7 | K::Key8 | K::Key9 | K::Minus | K::Equals | K::LBracket | K::RBracket
            | K::Backslash | K::Semicolon | K::Apostrophe | K::Grave | K::Comma | K::Period
            | K::Slash
    )
}

/// The main-block key that prints the ASCII character `ch` on a US
/// keyboard - the inverse of the engraving, for a layout's answer. `None`
/// for anything that names no such key.
const fn virtual_key_printing(ch: char) -> Option<VirtualKeyCode> {
    use VirtualKeyCode as K;
    Some(match ch.to_ascii_lowercase() {
        'a' => K::A,
        'b' => K::B,
        'c' => K::C,
        'd' => K::D,
        'e' => K::E,
        'f' => K::F,
        'g' => K::G,
        'h' => K::H,
        'i' => K::I,
        'j' => K::J,
        'k' => K::K,
        'l' => K::L,
        'm' => K::M,
        'n' => K::N,
        'o' => K::O,
        'p' => K::P,
        'q' => K::Q,
        'r' => K::R,
        's' => K::S,
        't' => K::T,
        'u' => K::U,
        'v' => K::V,
        'w' => K::W,
        'x' => K::X,
        'y' => K::Y,
        'z' => K::Z,
        '0' => K::Key0,
        '1' => K::Key1,
        '2' => K::Key2,
        '3' => K::Key3,
        '4' => K::Key4,
        '5' => K::Key5,
        '6' => K::Key6,
        '7' => K::Key7,
        '8' => K::Key8,
        '9' => K::Key9,
        '-' => K::Minus,
        '=' => K::Equals,
        '[' => K::LBracket,
        ']' => K::RBracket,
        '\\' => K::Backslash,
        ';' => K::Semicolon,
        '\'' => K::Apostrophe,
        '`' => K::Grave,
        ',' => K::Comma,
        '.' => K::Period,
        '/' => K::Slash,
        _ => return None,
    })
}

/// Win32 `VK_*` constants used by [`win32_vkey_to_virtual_key`], transcribed so the table
/// compiles cross-platform and checked against `winuser` at compile time on Windows in `win_event.rs`.
#[allow(missing_docs)]
pub mod win32_vk {
    pub const VK_BACK: i32 = 0x08;
    pub const VK_TAB: i32 = 0x09;
    pub const VK_RETURN: i32 = 0x0D;
    pub const VK_SHIFT: i32 = 0x10;
    pub const VK_CONTROL: i32 = 0x11;
    pub const VK_MENU: i32 = 0x12;
    pub const VK_PAUSE: i32 = 0x13;
    pub const VK_CAPITAL: i32 = 0x14;
    pub const VK_KANA: i32 = 0x15;
    pub const VK_KANJI: i32 = 0x19;
    pub const VK_ESCAPE: i32 = 0x1B;
    pub const VK_CONVERT: i32 = 0x1C;
    pub const VK_NONCONVERT: i32 = 0x1D;
    pub const VK_SPACE: i32 = 0x20;
    pub const VK_PRIOR: i32 = 0x21;
    pub const VK_NEXT: i32 = 0x22;
    pub const VK_END: i32 = 0x23;
    pub const VK_HOME: i32 = 0x24;
    pub const VK_LEFT: i32 = 0x25;
    pub const VK_UP: i32 = 0x26;
    pub const VK_RIGHT: i32 = 0x27;
    pub const VK_DOWN: i32 = 0x28;
    pub const VK_SNAPSHOT: i32 = 0x2C;
    pub const VK_INSERT: i32 = 0x2D;
    pub const VK_DELETE: i32 = 0x2E;
    pub const VK_LWIN: i32 = 0x5B;
    pub const VK_RWIN: i32 = 0x5C;
    pub const VK_APPS: i32 = 0x5D;
    pub const VK_SLEEP: i32 = 0x5F;
    pub const VK_NUMPAD0: i32 = 0x60;
    pub const VK_NUMPAD1: i32 = 0x61;
    pub const VK_NUMPAD2: i32 = 0x62;
    pub const VK_NUMPAD3: i32 = 0x63;
    pub const VK_NUMPAD4: i32 = 0x64;
    pub const VK_NUMPAD5: i32 = 0x65;
    pub const VK_NUMPAD6: i32 = 0x66;
    pub const VK_NUMPAD7: i32 = 0x67;
    pub const VK_NUMPAD8: i32 = 0x68;
    pub const VK_NUMPAD9: i32 = 0x69;
    pub const VK_MULTIPLY: i32 = 0x6A;
    pub const VK_ADD: i32 = 0x6B;
    pub const VK_SUBTRACT: i32 = 0x6D;
    pub const VK_DECIMAL: i32 = 0x6E;
    pub const VK_DIVIDE: i32 = 0x6F;
    pub const VK_F1: i32 = 0x70;
    pub const VK_F2: i32 = 0x71;
    pub const VK_F3: i32 = 0x72;
    pub const VK_F4: i32 = 0x73;
    pub const VK_F5: i32 = 0x74;
    pub const VK_F6: i32 = 0x75;
    pub const VK_F7: i32 = 0x76;
    pub const VK_F8: i32 = 0x77;
    pub const VK_F9: i32 = 0x78;
    pub const VK_F10: i32 = 0x79;
    pub const VK_F11: i32 = 0x7A;
    pub const VK_F12: i32 = 0x7B;
    pub const VK_F13: i32 = 0x7C;
    pub const VK_F14: i32 = 0x7D;
    pub const VK_F15: i32 = 0x7E;
    pub const VK_F16: i32 = 0x7F;
    pub const VK_F17: i32 = 0x80;
    pub const VK_F18: i32 = 0x81;
    pub const VK_F19: i32 = 0x82;
    pub const VK_F20: i32 = 0x83;
    pub const VK_F21: i32 = 0x84;
    pub const VK_F22: i32 = 0x85;
    pub const VK_F23: i32 = 0x86;
    pub const VK_F24: i32 = 0x87;
    pub const VK_NUMLOCK: i32 = 0x90;
    pub const VK_SCROLL: i32 = 0x91;
    pub const VK_LSHIFT: i32 = 0xA0;
    pub const VK_RSHIFT: i32 = 0xA1;
    pub const VK_LCONTROL: i32 = 0xA2;
    pub const VK_RCONTROL: i32 = 0xA3;
    pub const VK_LMENU: i32 = 0xA4;
    pub const VK_RMENU: i32 = 0xA5;
    pub const VK_BROWSER_BACK: i32 = 0xA6;
    pub const VK_BROWSER_FORWARD: i32 = 0xA7;
    pub const VK_BROWSER_REFRESH: i32 = 0xA8;
    pub const VK_BROWSER_STOP: i32 = 0xA9;
    pub const VK_BROWSER_SEARCH: i32 = 0xAA;
    pub const VK_BROWSER_FAVORITES: i32 = 0xAB;
    pub const VK_BROWSER_HOME: i32 = 0xAC;
    pub const VK_VOLUME_MUTE: i32 = 0xAD;
    pub const VK_VOLUME_DOWN: i32 = 0xAE;
    pub const VK_VOLUME_UP: i32 = 0xAF;
    pub const VK_MEDIA_NEXT_TRACK: i32 = 0xB0;
    pub const VK_MEDIA_PREV_TRACK: i32 = 0xB1;
    pub const VK_MEDIA_STOP: i32 = 0xB2;
    pub const VK_MEDIA_PLAY_PAUSE: i32 = 0xB3;
    pub const VK_LAUNCH_MAIL: i32 = 0xB4;
    pub const VK_LAUNCH_MEDIA_SELECT: i32 = 0xB5;
    pub const VK_OEM_1: i32 = 0xBA;
    pub const VK_OEM_PLUS: i32 = 0xBB;
    pub const VK_OEM_COMMA: i32 = 0xBC;
    pub const VK_OEM_MINUS: i32 = 0xBD;
    pub const VK_OEM_PERIOD: i32 = 0xBE;
    pub const VK_OEM_2: i32 = 0xBF;
    pub const VK_OEM_3: i32 = 0xC0;
    pub const VK_OEM_4: i32 = 0xDB;
    pub const VK_OEM_5: i32 = 0xDC;
    pub const VK_OEM_6: i32 = 0xDD;
    pub const VK_OEM_7: i32 = 0xDE;
    pub const VK_OEM_102: i32 = 0xE2;
}

// Derived from winit's `platform_impl::windows::event` (Apache-2.0 notice in `shell2/windows/win_event.rs`).
#[allow(clippy::too_many_lines)]
// Exhaustive keycode table (keep generic and side-specific modifier arms separate).
#[allow(clippy::match_same_arms)]
#[allow(clippy::wildcard_imports)] // the VK_* constant block, same as the X11 table's defines::*
/// Maps a Win32 `WM_APPCOMMAND` ID to a [`VirtualKeyCode`] so media and browser keys
/// share keycode bindings across platforms.
#[must_use]
pub fn win32_appcommand_to_virtual_key(cmd: u16) -> Option<VirtualKeyCode> {
    // APPCOMMAND_* from winuser.h.
    Some(match cmd {
        1 => VirtualKeyCode::WebBack,
        2 => VirtualKeyCode::WebForward,
        3 => VirtualKeyCode::WebRefresh,
        4 => VirtualKeyCode::WebStop,
        5 => VirtualKeyCode::WebSearch,
        6 => VirtualKeyCode::WebFavorites,
        7 => VirtualKeyCode::WebHome,
        8 => VirtualKeyCode::Mute,
        9 => VirtualKeyCode::VolumeDown,
        10 => VirtualKeyCode::VolumeUp,
        11 => VirtualKeyCode::NextTrack,
        12 => VirtualKeyCode::PrevTrack,
        13 => VirtualKeyCode::MediaStop,
        14 => VirtualKeyCode::PlayPause,
        15 => VirtualKeyCode::Mail,
        16 => VirtualKeyCode::MediaSelect,
        // LAUNCH_APP1 / LAUNCH_APP2 are user-assignable and conventionally
        // My Computer and Calculator, which is what the keycodes are named
        // after.
        17 => VirtualKeyCode::MyComputer,
        18 => VirtualKeyCode::Calculator,
        _ => return None,
    })
}

pub fn win32_vkey_to_virtual_key(vkey: i32, oem_char: Option<char>) -> Option<VirtualKeyCode> {
    use win32_vk::*;

    match vkey {
        VK_BACK => Some(VirtualKeyCode::Back),
        VK_TAB => Some(VirtualKeyCode::Tab),
        VK_RETURN => Some(VirtualKeyCode::Return),
        VK_LSHIFT => Some(VirtualKeyCode::LShift),
        VK_RSHIFT => Some(VirtualKeyCode::RShift),
        VK_LCONTROL => Some(VirtualKeyCode::LControl),
        VK_RCONTROL => Some(VirtualKeyCode::RControl),
        VK_LMENU => Some(VirtualKeyCode::LAlt),
        VK_RMENU => Some(VirtualKeyCode::RAlt),
        // WM_KEYDOWN/WM_KEYUP emit generic modifier codes unless translated via MapVirtualKey;
        // map them to the left variant for shortcut state.
        VK_SHIFT => Some(VirtualKeyCode::LShift),
        VK_CONTROL => Some(VirtualKeyCode::LControl),
        VK_MENU => Some(VirtualKeyCode::LAlt),
        VK_PAUSE => Some(VirtualKeyCode::Pause),
        VK_CAPITAL => Some(VirtualKeyCode::Capital),
        VK_KANA => Some(VirtualKeyCode::Kana),
        VK_KANJI => Some(VirtualKeyCode::Kanji),
        VK_ESCAPE => Some(VirtualKeyCode::Escape),
        VK_CONVERT => Some(VirtualKeyCode::Convert),
        VK_NONCONVERT => Some(VirtualKeyCode::NoConvert),
        VK_SPACE => Some(VirtualKeyCode::Space),
        VK_PRIOR => Some(VirtualKeyCode::PageUp),
        VK_NEXT => Some(VirtualKeyCode::PageDown),
        VK_END => Some(VirtualKeyCode::End),
        VK_HOME => Some(VirtualKeyCode::Home),
        VK_LEFT => Some(VirtualKeyCode::Left),
        VK_UP => Some(VirtualKeyCode::Up),
        VK_RIGHT => Some(VirtualKeyCode::Right),
        VK_DOWN => Some(VirtualKeyCode::Down),
        VK_SNAPSHOT => Some(VirtualKeyCode::Snapshot),
        VK_INSERT => Some(VirtualKeyCode::Insert),
        VK_DELETE => Some(VirtualKeyCode::Delete),
        0x30 => Some(VirtualKeyCode::Key0),
        0x31 => Some(VirtualKeyCode::Key1),
        0x32 => Some(VirtualKeyCode::Key2),
        0x33 => Some(VirtualKeyCode::Key3),
        0x34 => Some(VirtualKeyCode::Key4),
        0x35 => Some(VirtualKeyCode::Key5),
        0x36 => Some(VirtualKeyCode::Key6),
        0x37 => Some(VirtualKeyCode::Key7),
        0x38 => Some(VirtualKeyCode::Key8),
        0x39 => Some(VirtualKeyCode::Key9),
        0x41 => Some(VirtualKeyCode::A),
        0x42 => Some(VirtualKeyCode::B),
        0x43 => Some(VirtualKeyCode::C),
        0x44 => Some(VirtualKeyCode::D),
        0x45 => Some(VirtualKeyCode::E),
        0x46 => Some(VirtualKeyCode::F),
        0x47 => Some(VirtualKeyCode::G),
        0x48 => Some(VirtualKeyCode::H),
        0x49 => Some(VirtualKeyCode::I),
        0x4A => Some(VirtualKeyCode::J),
        0x4B => Some(VirtualKeyCode::K),
        0x4C => Some(VirtualKeyCode::L),
        0x4D => Some(VirtualKeyCode::M),
        0x4E => Some(VirtualKeyCode::N),
        0x4F => Some(VirtualKeyCode::O),
        0x50 => Some(VirtualKeyCode::P),
        0x51 => Some(VirtualKeyCode::Q),
        0x52 => Some(VirtualKeyCode::R),
        0x53 => Some(VirtualKeyCode::S),
        0x54 => Some(VirtualKeyCode::T),
        0x55 => Some(VirtualKeyCode::U),
        0x56 => Some(VirtualKeyCode::V),
        0x57 => Some(VirtualKeyCode::W),
        0x58 => Some(VirtualKeyCode::X),
        0x59 => Some(VirtualKeyCode::Y),
        0x5A => Some(VirtualKeyCode::Z),
        VK_LWIN => Some(VirtualKeyCode::LWin),
        VK_RWIN => Some(VirtualKeyCode::RWin),
        VK_APPS => Some(VirtualKeyCode::Apps),
        VK_SLEEP => Some(VirtualKeyCode::Sleep),
        VK_NUMPAD0 => Some(VirtualKeyCode::Numpad0),
        VK_NUMPAD1 => Some(VirtualKeyCode::Numpad1),
        VK_NUMPAD2 => Some(VirtualKeyCode::Numpad2),
        VK_NUMPAD3 => Some(VirtualKeyCode::Numpad3),
        VK_NUMPAD4 => Some(VirtualKeyCode::Numpad4),
        VK_NUMPAD5 => Some(VirtualKeyCode::Numpad5),
        VK_NUMPAD6 => Some(VirtualKeyCode::Numpad6),
        VK_NUMPAD7 => Some(VirtualKeyCode::Numpad7),
        VK_NUMPAD8 => Some(VirtualKeyCode::Numpad8),
        VK_NUMPAD9 => Some(VirtualKeyCode::Numpad9),
        VK_MULTIPLY => Some(VirtualKeyCode::NumpadMultiply),
        VK_ADD => Some(VirtualKeyCode::NumpadAdd),
        VK_SUBTRACT => Some(VirtualKeyCode::NumpadSubtract),
        VK_DECIMAL => Some(VirtualKeyCode::NumpadDecimal),
        VK_DIVIDE => Some(VirtualKeyCode::NumpadDivide),
        VK_F1 => Some(VirtualKeyCode::F1),
        VK_F2 => Some(VirtualKeyCode::F2),
        VK_F3 => Some(VirtualKeyCode::F3),
        VK_F4 => Some(VirtualKeyCode::F4),
        VK_F5 => Some(VirtualKeyCode::F5),
        VK_F6 => Some(VirtualKeyCode::F6),
        VK_F7 => Some(VirtualKeyCode::F7),
        VK_F8 => Some(VirtualKeyCode::F8),
        VK_F9 => Some(VirtualKeyCode::F9),
        VK_F10 => Some(VirtualKeyCode::F10),
        VK_F11 => Some(VirtualKeyCode::F11),
        VK_F12 => Some(VirtualKeyCode::F12),
        VK_F13 => Some(VirtualKeyCode::F13),
        VK_F14 => Some(VirtualKeyCode::F14),
        VK_F15 => Some(VirtualKeyCode::F15),
        VK_F16 => Some(VirtualKeyCode::F16),
        VK_F17 => Some(VirtualKeyCode::F17),
        VK_F18 => Some(VirtualKeyCode::F18),
        VK_F19 => Some(VirtualKeyCode::F19),
        VK_F20 => Some(VirtualKeyCode::F20),
        VK_F21 => Some(VirtualKeyCode::F21),
        VK_F22 => Some(VirtualKeyCode::F22),
        VK_F23 => Some(VirtualKeyCode::F23),
        VK_F24 => Some(VirtualKeyCode::F24),
        VK_NUMLOCK => Some(VirtualKeyCode::Numlock),
        VK_SCROLL => Some(VirtualKeyCode::Scroll),
        VK_BROWSER_BACK => Some(VirtualKeyCode::NavigateBackward),
        VK_BROWSER_FORWARD => Some(VirtualKeyCode::NavigateForward),
        VK_BROWSER_REFRESH => Some(VirtualKeyCode::WebRefresh),
        VK_BROWSER_STOP => Some(VirtualKeyCode::WebStop),
        VK_BROWSER_SEARCH => Some(VirtualKeyCode::WebSearch),
        VK_BROWSER_FAVORITES => Some(VirtualKeyCode::WebFavorites),
        VK_BROWSER_HOME => Some(VirtualKeyCode::WebHome),
        VK_VOLUME_MUTE => Some(VirtualKeyCode::Mute),
        VK_VOLUME_DOWN => Some(VirtualKeyCode::VolumeDown),
        VK_VOLUME_UP => Some(VirtualKeyCode::VolumeUp),
        VK_MEDIA_NEXT_TRACK => Some(VirtualKeyCode::NextTrack),
        VK_MEDIA_PREV_TRACK => Some(VirtualKeyCode::PrevTrack),
        VK_MEDIA_STOP => Some(VirtualKeyCode::MediaStop),
        VK_MEDIA_PLAY_PAUSE => Some(VirtualKeyCode::PlayPause),
        VK_LAUNCH_MAIL => Some(VirtualKeyCode::Mail),
        VK_LAUNCH_MEDIA_SELECT => Some(VirtualKeyCode::MediaSelect),
        VK_OEM_PLUS => Some(VirtualKeyCode::Equals),
        VK_OEM_COMMA => Some(VirtualKeyCode::Comma),
        VK_OEM_MINUS => Some(VirtualKeyCode::Minus),
        VK_OEM_PERIOD => Some(VirtualKeyCode::Period),
        // These seven OEM codes identify physical key positions; resolve via the active layout character.
        VK_OEM_1 | VK_OEM_2 | VK_OEM_3 | VK_OEM_4 | VK_OEM_5 | VK_OEM_6 | VK_OEM_7 => {
            win32_oem_char_to_virtual_key(oem_char?)
        }
        VK_OEM_102 => Some(VirtualKeyCode::OEM102),
        _ => None,
    }
}

/// Resolves a character from the active Windows keyboard layout on `VK_OEM_1..VK_OEM_7`
/// to a [`VirtualKeyCode`]; characters without a dedicated code (such as umlauts or `#`)
/// return `None` and still arrive via `WM_CHAR`.
#[must_use]
pub fn win32_oem_char_to_virtual_key(oem_char: char) -> Option<VirtualKeyCode> {
    match oem_char {
        ';' => Some(VirtualKeyCode::Semicolon),
        '/' => Some(VirtualKeyCode::Slash),
        '`' => Some(VirtualKeyCode::Grave),
        '[' => Some(VirtualKeyCode::LBracket),
        ']' => Some(VirtualKeyCode::RBracket),
        '\'' => Some(VirtualKeyCode::Apostrophe),
        '\\' => Some(VirtualKeyCode::Backslash),
        _ => None,
    }
}

/// Updates [`MouseState`] for a single pointer button transition and cursor position without
/// clearing other held buttons (`Other(3)`/`Other(4)` record thumb back/forward bits in `other_buttons_mask`).
pub fn apply_pointer_button_state(
    mouse_state: &mut azul_core::window::MouseState,
    position: LogicalPosition,
    button: azul_core::events::MouseButton,
    is_down: bool,
) {
    use azul_core::{
        events::{
            MouseButton, MOUSE_BUTTON_BACK, MOUSE_BUTTON_FORWARD, MOUSE_OTHER_MASK_BACK,
            MOUSE_OTHER_MASK_FORWARD,
        },
        window::CursorPosition,
    };

    mouse_state.cursor_position = CursorPosition::InWindow(position);
    match button {
        MouseButton::Left => mouse_state.left_down = is_down,
        MouseButton::Right => mouse_state.right_down = is_down,
        MouseButton::Middle => mouse_state.middle_down = is_down,
        // Map thumb back/forward buttons (`Other(3)`/`Other(4)`) across backends (Win32 XBUTTON1/2, macOS otherMouse*, X11 8/9).
        MouseButton::Other(n) => {
            let mask = match n {
                MOUSE_BUTTON_BACK => MOUSE_OTHER_MASK_BACK,
                MOUSE_BUTTON_FORWARD => MOUSE_OTHER_MASK_FORWARD,
                // Buttons past forward are still delivered as pointer motion:
                // there is no filter naming them, so there is no bit to set.
                _ => return,
            };
            if is_down {
                mouse_state.other_down |= mask;
            } else {
                mouse_state.other_down &= !mask;
            }
        }
    }
}

/// Returns mouse buttons still marked pressed in `mouse_state` that are no longer down in
/// the OS `pressed` bitmask (bit 0 left, bit 1 right, bit 2 middle), used after native
/// menu loops swallow button-up events.
#[must_use]
pub fn buttons_released_meanwhile(
    mouse_state: &azul_core::window::MouseState,
    pressed: u64,
) -> Vec<azul_core::events::MouseButton> {
    use azul_core::events::MouseButton;
    [
        (mouse_state.left_down, 0b001_u64, MouseButton::Left),
        (mouse_state.right_down, 0b010_u64, MouseButton::Right),
        (mouse_state.middle_down, 0b100_u64, MouseButton::Middle),
    ]
    .into_iter()
    .filter(|(down, bit, _)| *down && pressed & bit == 0)
    .map(|(_, _, button)| button)
    .collect()
}

#[cfg(test)]
mod buttons_released_meanwhile_tests {
    use azul_core::{events::MouseButton, window::MouseState};

    use super::buttons_released_meanwhile;

    #[test]
    fn a_button_released_inside_a_native_menu_is_released_in_the_window_too() {
        let mut held = MouseState::default();
        held.left_down = true;
        assert_eq!(buttons_released_meanwhile(&held, 0), vec![MouseButton::Left]);
    }

    #[test]
    fn a_button_the_os_still_holds_stays_down() {
        let mut held = MouseState::default();
        held.left_down = true;
        held.right_down = true;
        assert_eq!(
            buttons_released_meanwhile(&held, 0b001),
            vec![MouseButton::Right],
            "left is still held, right went up in the menu"
        );
        assert!(buttons_released_meanwhile(&held, 0b011).is_empty());
    }

    #[test]
    fn a_window_holding_nothing_releases_nothing() {
        let idle = MouseState::default();
        assert!(buttons_released_meanwhile(&idle, 0).is_empty());
        assert!(buttons_released_meanwhile(&idle, 0b111).is_empty());
    }
}

/// Extracts the [`MouseButton`] from the high word of `WM_XBUTTONDOWN` / `WM_XBUTTONUP`
/// `wParam` (the low word holds modifier flags), mapping `XBUTTON1`/`XBUTTON2` to `Other(3)`/`Other(4)`.
#[must_use]
pub fn win32_xbutton_to_mouse_button(wparam: usize) -> Option<azul_core::events::MouseButton> {
    use azul_core::events::MouseButton;

    const XBUTTON1: u16 = 0x0001;
    const XBUTTON2: u16 = 0x0002;

    match ((wparam >> 16) & 0xFFFF) as u16 {
        XBUTTON1 => Some(MouseButton::Other(3)),
        XBUTTON2 => Some(MouseButton::Other(4)),
        _ => None,
    }
}

/// Applies a Win32 key transition to [`KeyboardState`]. Always updates `pressed_scancodes`
/// even when `virtual_key` is `None`, and preserves `current_virtual_keycode` for unmapped
/// keys so two-key rollover does not emit a spurious `KeyUp`.
pub fn apply_win32_key_state_change(
    keyboard_state: &mut azul_core::window::KeyboardState,
    virtual_key: Option<VirtualKeyCode>,
    scan_code: u32,
    is_down: bool,
) {
    use azul_core::window::OptionVirtualKeyCode;

    if is_down {
        if let Some(vk) = virtual_key {
            keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::Some(vk);
            keyboard_state.pressed_virtual_keycodes.insert_hm_item(vk);
        }
        keyboard_state.pressed_scancodes.insert_hm_item(scan_code);
    } else {
        if let Some(vk) = virtual_key {
            keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::None;
            keyboard_state.pressed_virtual_keycodes.remove_hm_item(&vk);
        }
        keyboard_state.pressed_scancodes.remove_hm_item(&scan_code);
    }
    // `modifiers` is a function of the pressed set, so it has to be
    // recomputed wherever that set moves.
    keyboard_state.sync_modifiers();
}

/// Infers an XI2 slave device's `PointerSource` via case-insensitive name matching
/// (checks `stylus`/`eraser` rather than `pen` to avoid substring false positives).
pub fn pointer_source_from_device_name(name: &str) -> azul_core::events::PointerSource {
    use azul_core::events::PointerSource;
    let n = name.to_ascii_lowercase();
    // Eraser before stylus: a Wacom eraser is named "... Pen eraser", which
    // also contains neither "stylus" nor anything else, but ordering it first
    // keeps the intent obvious if a driver ever spells both.
    if n.contains("eraser") {
        PointerSource::Eraser
    } else if n.contains("stylus") {
        PointerSource::Pen
    } else if n.contains("touchpad") || n.contains("trackpad") {
        PointerSource::Touchpad
    } else if n.contains("trackpoint") || n.contains("pointing stick") {
        PointerSource::Trackpoint
    } else if n.contains("trackball") {
        PointerSource::Trackball
    } else if n.contains("touchscreen") {
        PointerSource::Touchscreen
    } else if n.contains("mouse") {
        PointerSource::Mouse
    } else {
        // Return Unknown for unrecognized names instead of guessing Mouse.
        PointerSource::Unknown
    }
}

/// Classifies a Win32 mouse message from `GetMessageExtraInfo()` by masking the upper
/// `MI_WP_SIGNATURE` bits while ignoring the low-byte per-contact ID.
#[must_use]
pub const fn win32_pointer_source_from_extra_info(
    extra: usize,
) -> azul_core::events::PointerSource {
    use azul_core::events::PointerSource;
    /// The upper bits Windows stamps on a synthesized pointer message.
    const MI_WP_SIGNATURE: usize = 0xFF51_5700;
    /// Mask off the low byte (the contact id) before comparing.
    const SIGNATURE_MASK: usize = 0xFFFF_FF00;
    /// Within a signed message, distinguishes touch from pen.
    const MI_WP_TOUCH_FLAG: usize = 0x80;

    if (extra & SIGNATURE_MASK) == MI_WP_SIGNATURE {
        if (extra & MI_WP_TOUCH_FLAG) != 0 {
            PointerSource::Touchscreen
        } else {
            PointerSource::Pen
        }
    } else {
        PointerSource::Mouse
    }
}

/// Comparable key of OS IME state (window focus, active editing node, and caret rect);
/// backends cache it to skip redundant IME updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImeSyncKey {
    /// The IME only engages for the focused window.
    pub window_focused: bool,
    /// `(dom index, node index)` of the editing session, if any.
    pub editing_node: Option<(usize, usize)>,
    /// Where the over-the-spot candidate window belongs.
    pub cursor: Option<azul_core::selection::TextCursor>,
}

/// Builds the current [`ImeSyncKey`] from window focus and `LayoutWindow` state so all
/// backends derive it identically.
#[must_use]
pub fn ime_sync_key(window_focused: bool, layout_window: Option<&LayoutWindow>) -> ImeSyncKey {
    ImeSyncKey {
        window_focused,
        editing_node: layout_window.and_then(|lw| {
            let dom = lw.text_edit_manager.get_editing_dom_id()?;
            let node = lw.text_edit_manager.get_editing_node_id()?;
            Some((dom.inner, node.index()))
        }),
        cursor: layout_window.and_then(|lw| lw.text_edit_manager.get_primary_cursor()),
    }
}

/// App-wide undo/redo handle (`Arc`) shared across windows (no-op without the `json`
/// feature), also carrying the app's [`AppServices`] queues.
#[derive(Clone, Debug)]
pub struct SharedUndoManager {
    #[cfg(feature = "json")]
    inner: Arc<std::sync::Mutex<azul_layout::json::RefAnyUndoManager>>,
    services: azul_layout::managers::app_services::AppServices,
}

impl SharedUndoManager {
    pub fn new() -> Self {
        Self {
            #[cfg(feature = "json")]
            inner: Arc::new(std::sync::Mutex::new(
                azul_layout::json::RefAnyUndoManager::new(0),
            )),
            services: azul_layout::managers::app_services::AppServices::new(),
        }
    }

    /// A handle that carries `services` as the App's: an App that wants to observe or prepare
    /// them (the global hotkey manager of a test's recording backend), before its windows join.
    #[must_use]
    pub fn with_services(services: azul_layout::managers::app_services::AppServices) -> Self {
        Self {
            services,
            ..Self::new()
        }
    }

    /// The queues and slots this App's windows, run loop and platform backends share.
    #[must_use]
    pub const fn services(&self) -> &azul_layout::managers::app_services::AppServices {
        &self.services
    }

    /// Snapshot current app state into history. No-op (returns false) without json.
    pub fn commit(&self, _state: &RefAny) -> bool {
        #[cfg(feature = "json")]
        {
            self.inner
                .lock()
                .map(|mut m| m.commit(_state))
                .unwrap_or(false)
        }
        #[cfg(not(feature = "json"))]
        {
            false
        }
    }

    /// Undo the last committed app-state change. No-op (returns false) without json.
    pub fn undo(&self, _state: &mut RefAny) -> bool {
        #[cfg(feature = "json")]
        {
            self.inner
                .lock()
                .map(|mut m| m.undo(_state))
                .unwrap_or(false)
        }
        #[cfg(not(feature = "json"))]
        {
            false
        }
    }

    /// Redo a previously undone app-state change. No-op (returns false) without json.
    pub fn redo(&self, _state: &mut RefAny) -> bool {
        #[cfg(feature = "json")]
        {
            self.inner
                .lock()
                .map(|mut m| m.redo(_state))
                .unwrap_or(false)
        }
        #[cfg(not(feature = "json"))]
        {
            false
        }
    }
}

impl Default for SharedUndoManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Latching boolean paired with a monotonic generation counter so requests raised mid-work
/// (e.g., during user callbacks) are preserved when the prior epoch retires via `retire_unless_reraised`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LatchedRequest {
    set: bool,
    generation: u64,
}

impl LatchedRequest {
    /// A request that is already outstanding (a window that owes its first frame).
    #[must_use]
    pub fn raised() -> Self {
        Self {
            set: true,
            generation: 0,
        }
    }

    /// Sets the request bit and increments the generation counter even if already set.
    pub fn raise(&mut self) {
        self.set = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Is a request outstanding? Read-only on purpose: a gate that only wants
    /// to know must not be able to consume what it is asking about.
    #[must_use]
    pub fn pending(&self) -> bool {
        self.set
    }

    /// Returns the current generation epoch to capture before servicing the request.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.generation
    }

    /// Clears the request only if no newer `raise()` occurred since `seen`.
    pub fn retire_unless_reraised(&mut self, seen: u64) {
        if self.generation == seen {
            self.set = false;
        }
    }

    /// Returns whether a request is pending and clears it unconditionally; callers that may
    /// run callbacks mid-work must use `epoch()` + `retire_unless_reraised()` instead.
    #[must_use]
    pub fn take(&mut self) -> bool {
        std::mem::replace(&mut self.set, false)
    }
}

/// Encapsulates pending DOM rebuild and relayout requests behind [`CommonWindowState::request_regeneration`]
/// and [`LatchedRequest`] so reason tags and mid-flight requests stay consistent.
#[derive(Debug, Clone, Copy)]
pub struct RegenerationState {
    /// "The DOM must be rebuilt", latched so a render cannot eat a request
    /// that arrived while it was running.
    request: LatchedRequest,
    /// Why, forwarded to the user's `LayoutCallback` via
    /// `LayoutCallbackInfo::relayout_reason()`. Consumed (and reset to the
    /// implicit `RefreshDom`) by the `regenerate_layout()` call it describes.
    reason: azul_core::callbacks::RelayoutReason,
    /// Layout is already updated via `incremental_relayout()`; frame generation skips
    /// `regenerate_layout()` and only sends the WebRender transaction.
    relayout_only: bool,
    /// Defers a size-only relayout of the existing `StyledDom` to run once per frame,
    /// coalescing continuous drag-resize events; superseded by a pending full DOM rebuild.
    resize_relayout: bool,
    /// Distinguishes an actual DOM rebuild (`request_regeneration`) from a `request_relayout_only`
    /// frame signal so frame paths do not retire a pending rebuild as relayout-only.
    rebuild_owed: bool,
    /// Request generation of the most recent DOM rebuild ask, so frames only clear
    /// `rebuild_owed` when `rebuild_generation <= seen`.
    rebuild_generation: u64,
    /// WHERE the first request since the last layout pass was made (the caller of
    /// [`CommonWindowState::request_regeneration`]): the producer of the pass that serves it.
    /// A pass nobody expected (a second full layout right after the first picture) names its
    /// producer in the startup timeline (`layout_begin ... by=file:line`) instead of a bare
    /// `RefreshDom`, which every one of the 60-odd producers carries. `None` for the request a
    /// window is born with, and after a pass consumed what was asked.
    requested_at: Option<&'static core::panic::Location<'static>>,
    /// WHOSE answer asked for the rebuild, when it was a callback's `Update::RefreshDom` (the first
    /// such answer since the last layout pass): the node and event of an event callback, a timer, a
    /// thread's write-back, a resumed request. Shown next to `requested_at` (`via=...`): the line
    /// that raised the request is the same few lines for every callback of the app and of every widget.
    asked_by: Option<RefreshAsker>,
}

/// Whose callback answered `Update::RefreshDom` and so asked for a rebuild of the DOM
/// ([`CommonWindowState::note_refresh_asker`]): what the startup timeline prints as `via=...` for a
/// layout pass that a callback, and not the shell, asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshAsker {
    /// A callback of `node`, run for `event`.
    Event {
        /// The event the callback ran for.
        event: azul_core::events::EventType,
        /// The node whose callback answered.
        node: azul_core::dom::DomNodeId,
    },
    /// The timer with this id.
    Timer(usize),
    /// A thread's write-back (or a message of its worker): the thread, and the node whose lifecycle callback started it
    /// (`managers::thread_owner`) when it has one.
    ThreadWriteback {
        /// The thread that answered.
        thread: azul_core::task::ThreadId,
        /// The node that owns it.
        owner: Option<azul_core::dom::DomNodeId>,
    },
    /// The callback of a resumed request (a picker, a permission, a keyring answer).
    ResumedRequest,
}

/// What the startup timeline prints as the reason of a layout pass: the reason the request carries,
/// where it is known the place that made the request (`by=<file>:<line>`) and, when a callback's
/// answer asked for it, whose (`via=<event> on <node>`). `RefreshDom` alone is the tag of most of
/// the producers and does not say which one asked.
#[must_use]
pub fn layout_pass_reason(
    reason: azul_core::callbacks::RelayoutReason,
    requested_at: Option<&'static core::panic::Location<'static>>,
    via: Option<&str>,
) -> String {
    let by = requested_at.map_or_else(String::new, |at| format!(" by={}:{}", at.file(), at.line()));
    let via = via.map_or_else(String::new, |via| format!(" via={via}"));
    format!("{reason:?}{by}{via}")
}

/// How the timeline names the callback that asked for a rebuild: the event and the node of an event
/// callback (`PermissionChanged on node 1234 (a Camera .photo)`: the node as the DOM lint names it),
/// the timer's id, the thread's write-back.
#[must_use]
pub fn describe_refresh_asker(layout_window: Option<&LayoutWindow>, asker: RefreshAsker) -> String {
    let node_of = |node: azul_core::dom::DomNodeId| {
        node.node
            .into_crate_internal()
            .and_then(|node_id| {
                layout_window?
                    .layout_results
                    .get(&node.dom)
                    .map(|result| azul_layout::dom_lint::describe_node(&result.styled_dom, node_id))
            })
            .unwrap_or_else(|| format!("{node:?}"))
    };
    match asker {
        RefreshAsker::Event { event, node } => format!("{event:?} on {}", node_of(node)),
        RefreshAsker::Timer(id) => format!("timer {id}"),
        RefreshAsker::ThreadWriteback { thread, owner } => match owner {
            Some(owner) => format!("a thread's write-back ({thread:?}, started by {})", node_of(owner)),
            None => format!("a thread's write-back ({thread:?})"),
        },
        RefreshAsker::ResumedRequest => String::from("a resumed request"),
    }
}

impl RegenerationState {
    /// A window that has not laid out yet: the first frame is already owed and
    /// the user's `layout()` must see `RelayoutReason::Initial`.
    #[must_use]
    pub fn pending_initial() -> Self {
        Self {
            request: LatchedRequest::raised(),
            reason: azul_core::callbacks::RelayoutReason::Initial,
            relayout_only: false,
            resize_relayout: false,
            rebuild_owed: true,
            rebuild_generation: 0,
            requested_at: None,
            asked_by: None,
        }
    }

    /// Initial state for windows whose first frame is driven by a platform paint event
    /// (`WM_PAINT`, `drawRect:`, xdg `configure`), keeping `RelayoutReason::Initial`.
    #[must_use]
    pub fn idle_initial() -> Self {
        Self {
            request: LatchedRequest::default(),
            reason: azul_core::callbacks::RelayoutReason::Initial,
            relayout_only: false,
            resize_relayout: false,
            rebuild_owed: false,
            rebuild_generation: 0,
            requested_at: None,
            asked_by: None,
        }
    }
}

/// Which incremental relayout a backend asks
/// [`CommonWindowState::incremental_relayout`] for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncrementalRelayout {
    /// A restyle / runtime edit / scroll-driven pass on the existing
    /// StyledDom: solver3's reconcile diffs the node fingerprints, which is
    /// what classifies paint-dirt for the partial present.
    Restyle,
    /// Coalesced window-resize pass on an unchanged `StyledDom`, allowing solver3 to reuse its
    /// retained tree (`resize_only_hint`). Use only with `take_resize_relayout()`.
    Resize,
}

/// Resolves a window's initial light/dark theme via `azul_layout::window::resolve_window_mode`
/// in precedence order: `AZ_MODE`, app mode, `WindowCreateOptions::theme`, then probed `SystemStyle::theme`.
#[must_use]
pub fn initial_window_theme(
    app: azul_core::window::OptionDarkLightMode,
    requested: azul_core::window::OptionDarkLightMode,
    probed: azul_css::system::DarkLightMode,
) -> azul_core::window::DarkLightMode {
    let own = match requested {
        azul_core::window::OptionDarkLightMode::Some(theme) => theme,
        azul_core::window::OptionDarkLightMode::None => probed,
    };
    azul_layout::window::resolve_window_mode(app, own)
}

pub struct CommonWindowState {
    /// LayoutWindow integration (for UI callbacks and display list)
    pub layout_window: Option<LayoutWindow>,
    /// Live window state, kept private so mutations go through [`Self::update_window_state`],
    /// [`Self::update_unsynced_state`], or input accessors (`mouse_state_mut` and friends)
    /// to preserve OS-sync and event-diff invariants.
    current_window_state: FullWindowState,
    /// Explicitly defined background color for light theme from creation options
    pub background_color_light: azul_css::props::basic::OptionColorU,
    /// Explicitly defined background color for dark theme from creation options
    pub background_color_dark: azul_css::props::basic::OptionColorU,
    /// Event-diff baseline consumed by the previous `process_window_events` pass
    /// (distinct from [`Self::os_synced_state`]).
    pub previous_window_state: Option<FullWindowState>,
    /// OS-sync baseline confirmed by the window system, separate from `previous_window_state`
    /// so echo suppression does not erase event-diff transitions. `None` until [`Self::mark_os_synced`].
    pub os_synced_state: Option<FullWindowState>,
    // No `image_cache` field here: `LayoutWindow::image_cache` is the single owner updated via `apply_content_change`.
    /// Renderer resources (GPU textures, etc.)
    pub renderer_resources: RendererResources,
    /// Shared font cache (shared across windows)
    pub fc_cache: Arc<FcFontCache>,
    /// OpenGL context pointer with compiled SVG and FXAA shaders
    pub gl_context_ptr: OptionGlContextPtr,
    /// System style (shared across windows)
    pub system_style: Arc<azul_css::system::SystemStyle>,
    /// The accessibility preferences the platform reported of the user's settings the last time
    /// the style was adopted, BEFORE the environment's pins (`AZ_A11Y_*`) and this window's
    /// override were laid over them: the base a changed override is applied to again.
    pub detected_preferences: azul_css::accessibility::AccessibilityPreferences,
    /// What this window was told to take for the user's accessibility settings, whatever the
    /// platform reports (`CallbackInfo::set_accessibility_override`, the `set_system_accessibility`
    /// e2e op): every field it knows replaces the detected one. Empty: the platform's word.
    pub accessibility_override: azul_css::accessibility::AccessibilityPreferences,
    /// The language the platform reported the last time the style was adopted, BEFORE this
    /// window's override was laid over it: the base a changed override is applied to again, and
    /// what a shell's next read of the language is compared with.
    pub detected_language: azul_css::system::SystemLanguage,
    /// What this window was told to take for the language the system reports, whatever the
    /// platform says (`CallbackChange::SetSystemLanguageOverride`, the `set_system_language` e2e
    /// op). `None`: the platform's word. Not the app's own choice of language
    /// (`LayoutWindow::locale_override`), which outranks both.
    pub language_override: Option<azul_css::system::SystemLanguage>,
    /// Shared application data (used by callbacks, shared across windows)
    pub app_data: Arc<RefCell<RefAny>>,
    /// App-global undo/redo manager, shared across all windows (owned by the App).
    /// A callback's `commit_undo_snapshot` / `undo_app_state` / `redo_app_state`
    /// drives this; undo/redo relayouts all windows.
    pub undo_manager: SharedUndoManager,
    /// App-shared settings and preferences (mode, locale, natural scrolling, config flags).
    pub app: Arc<super::app_shared::AppShared>,
    /// Asynchronous WebRender hit-tester (`None` during X11/Wayland startup or in CPU mode; see `cpu_hit_tester`).
    pub hit_tester: Option<AsyncHitTester>,
    /// CPU-based hit tester for AZ_BACKEND=cpu mode.
    /// Rebuilt from layout results after each layout pass. Works without WebRender.
    pub cpu_hit_tester: Option<azul_layout::headless::CpuHitTester>,
    /// Last hovered node (for hover state tracking)
    pub last_hovered_node: Option<HitTestNode>,
    /// WebRender document ID. `None` only during X11/Wayland initialization.
    pub document_id: Option<DocumentId>,
    /// WebRender ID namespace. `None` only during X11/Wayland initialization.
    pub id_namespace: Option<IdNamespace>,
    /// Main render API for registering fonts, images, display lists.
    /// `None` only during X11/Wayland initialization.
    pub render_api: Option<WrRenderApi>,
    /// WebRender renderer (software or hardware depending on backend)
    pub renderer: Option<webrender::Renderer>,
    /// Pending DOM rebuild/relayout state (see [`RegenerationState`]); access via
    /// [`CommonWindowState::request_regeneration`] and related methods.
    pub regen: RegenerationState,
    /// Tracks whether a WebRender display list has been submitted so the first frame builds
    /// one even if `regenerate_layout()` returns `LayoutUnchanged`.
    pub display_list_initialized: bool,
    /// Whether the display list was updated internally (e.g. by text editing)
    /// and needs to be sent to WebRender without a full DOM rebuild.
    pub display_list_dirty: bool,
    /// In-place display-list content patch (e.g., a video frame) needs a paint without layout or display-list rebuild.
    pub content_repaint_pending: bool,
    /// Defers immediate content-change layout while dispatching callbacks whose
    /// `ProcessEventResult` will run a single combined layout afterward.
    pub defer_content_layout: bool,
    /// Whether the accessibility tree needs to be rebuilt and sent to the OS (set on focus
    /// change, DOM rebuild, or text edit; not on mouse move).
    pub a11y_dirty: bool,
    /// Creation and last-focus activation timestamps used by `desktop::app_events` to target
    /// app-level events; updated by [`Self::note_focus_gained`].
    pub app_order: azul_layout::managers::app_target::WindowActivationOrder,
    /// Last OS-reported desktop theme (retained even when the app pins a mode so switching
    /// back to system theme takes effect immediately; written via [`Self::adopt_desktop_theme`]).
    desktop_theme: azul_core::window::DarkLightMode,
    /// Last clear color passed to WebRender via [`Self::sync_renderer_clear_color`],
    /// or `None` before the first frame.
    renderer_clear_color: Option<azul_css::props::basic::ColorU>,
    /// App raised `flags.close_requested` and still owes one [`PlatformWindow::confirm_app_close`]
    /// pass before closing (WM-initiated closes run the protocol immediately).
    close_unconfirmed: bool,
    /// Whether a callback called `prevent_default()` on the keyboard pass that ran last
    /// ([`PlatformWindow::press_back`] reads it: the app took the key).
    pub key_default_prevented: bool,
    /// True when an E2E script owns the animation clock so wall-clock animation drivers stay disarmed.
    pub scripted_animation_clock: bool,
    /// An outside press dismissed this window's fallback menus, so its matching release must also be swallowed.
    menu_release_owed: bool,
    /// Menu items picked in child window-drawn menus, executed on this owner window via
    /// [`PlatformWindow::run_menu_picks`].
    pub menu_picks: crate::desktop::menu::MenuPicks,
    /// The platform id of the window that owns this one (`WindowCreateOptions::owned`),
    /// 0 for a window nobody owns. The owner's close asks this window to close.
    pub owner_window_id: u64,
    /// What the engine knows of the fold of this window's tab content (`WindowFlags::tab_content_hidden`): who decided it,
    /// so that a window of compact height (a phone held sideways) starts folded and a decision of the app's or of a person's
    /// holds for the session ([`Self::settle_tab_fold`], `azul_layout::tab_fold`).
    pub tab_fold: azul_layout::tab_fold::TabFold,
}

impl CommonWindowState {
    /// Releases the WebRender renderer inside a frame via `Renderer::deinit` (idempotent;
    /// safe from both `close()` and `Drop`, avoiding `SharedDepthTarget::drop` assertion panics in debug builds).
    pub fn deinit_renderer(&mut self) {
        if let Some(renderer) = self.renderer.take() {
            renderer.deinit();
        }
    }

    #[track_caller]
    pub fn request_regeneration(&mut self, reason: azul_core::callbacks::RelayoutReason) {
        // The FIRST ask since the last pass is the producer of the pass that serves it; a later ask
        // for the same pass is merged into it and does not move the blame.
        if self.regen.requested_at.is_none() {
            self.regen.requested_at = Some(core::panic::Location::caller());
        }
        self.regen.request.raise();
        self.regen.rebuild_owed = true;
        self.regen.rebuild_generation = self.regen.request.epoch();
        // A full rebuild supersedes any pending relayout-only flag (see RegenerationState::rebuild_owed).
        self.regen.relayout_only = false;
        if reason != azul_core::callbacks::RelayoutReason::RefreshDom {
            self.regen.reason = reason;
        }
    }

    /// Is a DOM rebuild outstanding? Read-only: a gate cannot consume the
    /// request it is only asking about.
    #[must_use]
    pub fn regeneration_pending(&self) -> bool {
        self.regen.request.pending()
    }

    /// The reason a pending regeneration carries, without consuming it.
    #[must_use]
    pub fn regeneration_reason(&self) -> azul_core::callbacks::RelayoutReason {
        self.regen.reason
    }

    /// Where the pending regeneration was first asked for (`file:line` of the caller of
    /// [`Self::request_regeneration`]), without consuming it; `None` for the request a window is
    /// born with and when nothing was asked since the last pass. The startup timeline prints it
    /// with every layout pass, so a pass nobody expected names who asked for it.
    #[must_use]
    pub fn regeneration_requested_at(&self) -> Option<&'static core::panic::Location<'static>> {
        self.regen.requested_at
    }

    /// A callback answered `Update::RefreshDom`: remember whose answer it was, for the layout pass
    /// that serves it. The first answer since the last pass is the one kept, as for
    /// [`Self::regeneration_requested_at`]; a pass consumes it.
    pub fn note_refresh_asker(&mut self, asker: RefreshAsker) {
        if self.regen.asked_by.is_none() {
            self.regen.asked_by = Some(asker);
        }
    }

    /// Whose callback answered the `RefreshDom` the pending regeneration serves, without consuming
    /// it; `None` when the shell asked for it itself.
    #[must_use]
    pub const fn regeneration_asker(&self) -> Option<RefreshAsker> {
        self.regen.asked_by
    }

    /// Consume the reason for the `regenerate_layout()` call about to run, and
    /// reset it to the implicit `RefreshDom` so a later untagged regeneration
    /// does not inherit a stale `Resize`/`RouteChange`.
    pub fn take_relayout_reason(&mut self) -> azul_core::callbacks::RelayoutReason {
        // The pass this serves has consumed what was asked: the next ask names its own producer.
        self.regen.requested_at = None;
        self.regen.asked_by = None;
        std::mem::replace(
            &mut self.regen.reason,
            azul_core::callbacks::RelayoutReason::RefreshDom,
        )
    }

    /// Returns the regeneration epoch to capture before rendering.
    #[must_use]
    pub fn regen_epoch(&self) -> u64 {
        self.regen.request.epoch()
    }

    /// Retires the regeneration request observed at `seen`, keeping it active if a mid-flight
    /// callback (such as a lifecycle hook) raised a new request.
    pub fn clear_regeneration_unless_reraised(&mut self, seen: u64) {
        self.regen.request.retire_unless_reraised(seen);
        // The rebuild this frame observed is serviced; one asked mid-flight
        // (a lifecycle callback returning RefreshDom) has a newer generation
        // and stays owed — and cleared `relayout_only` when it asked.
        if self.regen.rebuild_generation <= seen {
            self.regen.rebuild_owed = false;
        }
    }

    /// Takes and unconditionally clears any pending regeneration request (only safe when no
    /// user callback can run between taking and work; otherwise use [`Self::regen_epoch`] +
    /// [`Self::clear_regeneration_unless_reraised`]).
    #[must_use]
    pub fn take_regeneration(&mut self) -> bool {
        self.regen.rebuild_owed = false;
        self.regen.request.take()
    }

    /// Requests relayout on the existing `StyledDom` without rebuilding the DOM. Also raises
    /// the latched frame signal (unless `rebuild_owed` is set) so backend frame loops wake up.
    pub fn request_relayout_only(&mut self) {
        if !self.regen.rebuild_owed {
            self.regen.relayout_only = true;
        }
        self.regen.request.raise();
    }

    /// Is the relayout-only fast path requested? Read-only.
    #[must_use]
    pub fn relayout_only_pending(&self) -> bool {
        self.regen.relayout_only
    }

    /// Returns `true` if a full DOM rebuild (rather than a relayout-only pass) is pending.
    #[must_use]
    pub fn rebuild_owed(&self) -> bool {
        self.regen.rebuild_owed
    }

    /// Did the app raise a close the protocol has not run for yet (see the
    /// field)? Read-only.
    #[must_use]
    pub fn close_unconfirmed(&self) -> bool {
        self.close_unconfirmed
    }

    /// Take the app-raised close the protocol owes a pass (see the field).
    pub fn take_close_unconfirmed(&mut self) -> bool {
        core::mem::take(&mut self.close_unconfirmed)
    }

    /// Schedules a coalesced resize relayout on the existing `StyledDom` (consumed once per
    /// frame by [`Self::take_resize_relayout`]); callers must still trigger a platform redraw.
    pub fn request_resize_relayout(&mut self) {
        self.regen.resize_relayout = true;
    }

    /// Is the resize fast path requested? Read-only, for frame gates.
    #[must_use]
    pub fn resize_relayout_pending(&self) -> bool {
        self.regen.resize_relayout
    }

    /// Consume the resize fast-path request.
    #[must_use]
    pub fn take_resize_relayout(&mut self) -> bool {
        core::mem::take(&mut self.regen.resize_relayout)
    }

    /// Schedules a full DOM rebuild when recorded size queries, CSS breakpoints, orientation,
    /// or missing layout require it; otherwise schedules a coalesced resize relayout.
    /// Returns `true` if a full rebuild was requested.
    pub fn request_regeneration_for_resize(
        &mut self,
        old_logical: azul_core::geom::LogicalSize,
        new_logical: azul_core::geom::LogicalSize,
    ) -> bool {
        // A resize across the compact height folds or unfolds the tab content: the DOM is built again for the new flag.
        let folded_by_the_engine = self.settle_tab_fold(new_logical.height);
        let full = self.resize_needs_full_regeneration(old_logical, new_logical) || folded_by_the_engine;
        if full {
            self.request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
        } else {
            self.request_resize_relayout();
        }
        full
    }

    /// The decision behind [`Self::request_regeneration_for_resize`], without
    /// the side effect.
    #[must_use]
    pub fn resize_needs_full_regeneration(
        &self,
        old_logical: azul_core::geom::LogicalSize,
        new_logical: azul_core::geom::LogicalSize,
    ) -> bool {
        // First layout has not run yet.
        let Some(layout_window) = self.layout_window.as_ref() else {
            return true;
        };
        // The shared engine policy — the same fn the headless E2E runner
        // calls, so the corpus tests exactly what the shells run.
        layout_window.resize_needs_full_regeneration(old_logical, new_logical)
    }

    /// Consume the relayout-only request.
    #[must_use]
    pub fn take_relayout_only(&mut self) -> bool {
        std::mem::replace(&mut self.regen.relayout_only, false)
    }
}

impl CommonWindowState {
    /// Creates common window state from `current_window_state`, seeding the initial theme via
    /// [`initial_window_theme`]. Both `previous_window_state` and `os_synced_state` start as `None`.
    #[must_use]
    pub fn new(
        current_window_state: FullWindowState,
        requested_theme: azul_core::window::OptionDarkLightMode,
        background_color_light: azul_css::props::basic::OptionColorU,
        background_color_dark: azul_css::props::basic::OptionColorU,
        fc_cache: Arc<FcFontCache>,
        system_style: Arc<azul_css::system::SystemStyle>,
        app_data: Arc<RefCell<RefAny>>,
        undo_manager: SharedUndoManager,
        app: Arc<super::app_shared::AppShared>,
    ) -> Self {
        // Guard against SystemStyle::default() (Platform::Unknown), which causes @os(...) rules to fall back silently.
        debug_assert!(
            !(system_style.platform == azul_css::system::Platform::Unknown
                && azul_css::system::Platform::current() != azul_css::system::Platform::Unknown),
            "CommonWindowState::new got SystemStyle::default() (Platform::Unknown) on a platform \
             that knows what it is ({:?}). Pass `config.system_style` — the style AppConfig \
             detected at startup — or every @os(...) UA rule silently misses.",
            azul_css::system::Platform::current(),
        );
        let mut current_window_state = current_window_state;
        current_window_state.mode =
            initial_window_theme(app.mode(), requested_theme, system_style.mode);
        let desktop_theme = system_style.mode;
        // What the app's start discovered (and pinned from the environment): the base the
        // window's own override is laid over.
        let detected_preferences = system_style.preferences;
        let detected_language = system_style.language.clone();
        // Newer than every window the App has made, never focused.
        let app_order = azul_layout::managers::app_target::WindowActivationOrder::for_new_window(
            &undo_manager.services().activation_clock,
        );
        Self {
            layout_window: None,
            current_window_state,
            background_color_light,
            background_color_dark,
            previous_window_state: None,
            os_synced_state: None,
            renderer_resources: RendererResources::default(),
            fc_cache,
            gl_context_ptr: OptionGlContextPtr::None,
            system_style,
            detected_preferences,
            accessibility_override: azul_css::accessibility::AccessibilityPreferences::default(),
            detected_language,
            language_override: None,
            app_data,
            undo_manager,
            app,
            hit_tester: None,
            cpu_hit_tester: None,
            last_hovered_node: None,
            document_id: None,
            id_namespace: None,
            render_api: None,
            renderer: None,
            regen: RegenerationState::pending_initial(),
            display_list_initialized: false,
            display_list_dirty: false,
            content_repaint_pending: false,
            defer_content_layout: false,
            a11y_dirty: true,
            app_order,
            desktop_theme,
            renderer_clear_color: None,
            close_unconfirmed: false,
            key_default_prevented: false,
            scripted_animation_clock: super::debug_server::scripted_run_owns_the_clock(),
            menu_release_owed: false,
            menu_picks: crate::desktop::menu::MenuPicks::default(),
            owner_window_id: 0,
            tab_fold: azul_layout::tab_fold::TabFold::new(),
        }
    }

    /// Settles the fold of the window's tab content for a window `height` dp high, before a layout: a window of compact height
    /// (a touch platform or a simulated phone under 480 dp: a phone held sideways) starts with the content folded, the chevron
    /// unfolds it, and what the app started with or a person chose holds for the session (`azul_layout::tab_fold`). The flag is
    /// the app's own window flag, changed as a callback's `modify_window_state` changes it. Returns whether it changed: the
    /// layout the caller is about to run (or schedules) builds the DOM for the new value.
    pub fn settle_tab_fold(&mut self, height: f32) -> bool {
        let mut flags = self.current_window_state.flags;
        if !self.tab_fold.settle(&mut flags, height) {
            return false;
        }
        let hidden = flags.tab_content_hidden;
        self.update_window_state(WindowStateSource::App, |state| {
            state.flags.tab_content_hidden = hidden;
        });
        true
    }

    /// Returns the last OS-reported desktop theme (the window's displayed theme is `current_window_state().theme`).
    #[must_use]
    pub const fn desktop_theme(&self) -> azul_core::window::DarkLightMode {
        self.desktop_theme
    }

    /// The app's mode as this window applies it: the window's
    /// `LayoutWindow` mirror, or - before it has one - the app's own
    /// choice ([`Self::app`]).
    #[must_use]
    pub fn app_mode(&self) -> azul_core::window::OptionDarkLightMode {
        self.layout_window
            .as_ref()
            .map_or_else(|| self.app.mode(), |lw| lw.mode)
    }

    /// The light / dark this window must show now: the desktop's, under the
    /// app's mode and the `AZ_MODE` pin
    /// (`azul_layout::window::resolve_window_mode`, THE decision).
    #[must_use]
    pub fn resolved_window_mode(&self) -> azul_core::window::DarkLightMode {
        azul_layout::window::resolve_window_mode(self.app_mode(), self.desktop_theme)
    }

    /// Records a newly probed `desktop` theme and returns the mode this window should display
    /// if it changed (returns `None` when unchanged or pinned by the app).
    pub fn adopt_desktop_theme(
        &mut self,
        desktop: azul_core::window::DarkLightMode,
    ) -> Option<azul_core::window::DarkLightMode> {
        if desktop == self.desktop_theme {
            return None;
        }
        self.desktop_theme = desktop;
        let target = self.resolved_window_mode();
        (target != self.current_window_state.mode).then_some(target)
    }

    /// `style` as this window takes it: what the platform reported of the user's accessibility
    /// settings is remembered as the base ([`Self::detected_preferences`]), and the
    /// environment's pins (`AZ_A11Y_*`, read once at the app's start) and then this window's
    /// override ([`Self::accessibility_override`]) are laid over it. The same `Arc` when nothing
    /// is laid over.
    pub fn style_with_accessibility_pins(
        &mut self,
        style: Arc<azul_css::system::SystemStyle>,
    ) -> Arc<azul_css::system::SystemStyle> {
        self.detected_preferences = style.preferences;
        self.detected_language = style.language.clone();
        self.pinned_style(style)
    }

    /// `style` with the pins laid over its preferences and this window's language override over
    /// its language (the base is NOT updated).
    fn pinned_style(
        &self,
        style: Arc<azul_css::system::SystemStyle>,
    ) -> Arc<azul_css::system::SystemStyle> {
        let pin = self
            .app
            .settings()
            .css
            .accessibility
            .overlaid(&self.accessibility_override);
        let pinned = azul_css::system::SystemStyle::with_preferences_overlaid(style, &pin);
        match &self.language_override {
            Some(language) if pinned.language != *language => {
                let mut said = (*pinned).clone();
                said.language = language.clone();
                Arc::new(said)
            }
            _ => pinned,
        }
    }

    /// The languages that give a language the platform reports its right-to-left-ness: the app's
    /// own (`AppConfig::localization.known_languages`), and the language the window has now (a
    /// window that has no layout yet still keeps the direction it started with). What a shell
    /// resolves a tag against ([`azul_css::system::SystemLanguage::from_platform_tag`]) and what a
    /// re-discovery of the style is handed.
    #[must_use]
    pub fn languages_known(&self) -> Vec<azul_css::system::SystemLanguage> {
        let mut known: Vec<azul_css::system::SystemLanguage> = self
            .layout_window
            .as_ref()
            .map(|lw| lw.known_languages.as_ref().to_vec())
            .unwrap_or_default();
        let held = &self.system_style.language;
        if !held.id.as_str().is_empty() && !known.iter().any(|language| language.id == held.id) {
            known.push(held.clone());
        }
        known
    }

    /// The held style with what the PLATFORM last reported where the pins and the override are laid
    /// over it (the accessibility preferences and the language): the style a shell changes ONE
    /// thing of and hands to [`PlatformWindow::adopt_system_style`]. Taking the held style as it
    /// stands would record the pinned values as the platform's own, and a dropped override would
    /// leave them behind.
    #[must_use]
    pub fn platform_style(&self) -> azul_css::system::SystemStyle {
        let mut style = (*self.system_style).clone();
        style.set_preferences(self.detected_preferences);
        style.language = self.detected_language.clone();
        style
    }

    /// Replaces (or, with `reset`, first drops) this window's accessibility override and answers
    /// the style the window shows under it: the held style with the platform's last report as
    /// its preferences, the environment's pins and the new override laid over it. The caller
    /// adopts it ([`PlatformWindow::adopt_effective_style`]).
    pub fn restyled_for_accessibility_override(
        &mut self,
        preferences: &azul_css::accessibility::AccessibilityPreferences,
        reset: bool,
    ) -> Arc<azul_css::system::SystemStyle> {
        self.accessibility_override = if reset {
            *preferences
        } else {
            self.accessibility_override.overlaid(preferences)
        };
        self.pinned_style(Arc::new(self.platform_style()))
    }

    /// Replaces (or, with an empty `locale`, drops) this window's override of the language the
    /// system reports and answers the style the window shows under it: the held style with the
    /// platform's last report as its preferences and language, the environment's pins and the
    /// overrides laid over it. `locale` is resolved against the app's `known` languages (their
    /// right-to-left-ness); one that names no language drops the override, like an empty one. The
    /// caller adopts the style ([`PlatformWindow::adopt_effective_style`]).
    pub fn restyled_for_language_override(
        &mut self,
        locale: &str,
        known: &[azul_css::system::SystemLanguage],
    ) -> Arc<azul_css::system::SystemStyle> {
        self.language_override = azul_css::system::SystemLanguage::from_platform_tag(locale, known);
        self.pinned_style(Arc::new(self.platform_style()))
    }

    /// The window background material a window gets when `requested` is what the app asked for: the
    /// requested one, and `Opaque` while the user has the transparency effects off (Mica, acrylic,
    /// vibrancy and the like are exactly those). The shells apply it where they apply the material.
    #[must_use]
    pub fn effective_background_material(
        &self,
        requested: azul_core::window::WindowBackgroundMaterial,
    ) -> azul_core::window::WindowBackgroundMaterial {
        if self.system_style.preferences.reduced_transparency.is_on() {
            azul_core::window::WindowBackgroundMaterial::Opaque
        } else {
            requested
        }
    }

    /// Updates the window's displayed light/dark mode and refreshes any mode-derived background
    /// via [`Self::move_mode_background`].
    pub fn write_shown_mode(&mut self, mode: azul_core::window::DarkLightMode) {
        self.update_unsynced_state(|ws| ws.mode = mode);
        let held = Arc::clone(&self.system_style);
        self.move_mode_background(&held);
    }

    /// A second window of the app is pushed over `below` on a shell with one surface: what the system
    /// told the window on screen about the surface - the bars, the cutout and the keyboard - is the
    /// surface's, and the new window has it from its first layout. (Its size, density, mode and display
    /// are the options' the shell fills in before it makes the window: `views.rs` of the shell.)
    pub fn adopt_surface_of(&mut self, below: &Self) {
        if let (Some(layout_window), Some(below_window)) =
            (self.layout_window.as_mut(), below.layout_window.as_ref())
        {
            layout_window.safe_area_insets = below_window.safe_area_insets.clone();
            layout_window.display_features = below_window.display_features.clone();
        }
    }

    /// The window that was under a view is on screen again, `closed` being the view that was on top: the
    /// system told THAT window what happened to the surface meanwhile (a turn of the phone, another
    /// density, the bars, the night mode, the language), and this window takes it over - the size and
    /// density, the bars and the cutout, the mode it shows and the style it follows. Returns whether the
    /// mode or the style moved: the window is then restyled, not only built again.
    ///
    /// The caller owns the event baseline (snapshot before, pass after): the new size is an event of
    /// this window.
    pub fn take_over_surface_of(&mut self, closed: &Self) -> bool {
        let (size, mode) = {
            let state = closed.current_window_state();
            (state.size, state.mode)
        };
        let style_moved = *self.system_style != *closed.system_style;
        self.update_window_state(WindowStateSource::Os, |state| state.size = size);
        let mode_moved = self.current_window_state().mode != mode;
        if mode_moved {
            self.write_shown_mode(mode);
        }
        if style_moved {
            self.system_style = Arc::clone(&closed.system_style);
        }
        self.adopt_surface_of(closed);
        mode_moved || style_moved
    }

    /// Updates `background_color` when it matches a color derived from `derived_from` for
    /// either mode, leaving explicit app-set backgrounds and `None` untouched.
    pub fn move_mode_background(&mut self, derived_from: &azul_css::system::SystemStyle) {
        use azul_core::window::DarkLightMode;
        use azul_css::props::basic::OptionColorU;

        let Some(background) = self.current_window_state.background_color.into_option() else {
            return;
        };
        let (light, dark) = (self.background_color_light, self.background_color_dark);
        let derived = |mode| super::mode_background(mode, derived_from, light, dark);
        if background != derived(DarkLightMode::Light)
            && background != derived(DarkLightMode::Dark)
        {
            return;
        }
        let target = super::mode_background(
            self.current_window_state.mode,
            &self.system_style,
            light,
            dark,
        );
        if target != background {
            self.update_unsynced_state(|ws| ws.background_color = OptionColorU::Some(target));
        }
    }

    /// Returns the window's clear color ([`super::window_clear_color`]) from its background,
    /// system window background, or transparent for materials.
    #[must_use]
    pub fn clear_color(&self) -> azul_css::props::basic::ColorU {
        let ws = &self.current_window_state;
        super::window_clear_color(
            ws.background_color,
            ws.mode,
            Some(&*self.system_style),
            true,
            !matches!(
                ws.flags.background_material,
                azul_core::window::WindowBackgroundMaterial::Opaque
            ),
        )
    }

    /// Updates WebRender's clear color to match [`Self::clear_color`] before rendering,
    /// forcing a full redraw when it changes so partial-present buffers do not retain stale background pixels.
    pub fn sync_renderer_clear_color(&mut self) -> azul_css::props::basic::ColorU {
        let color = self.clear_color();
        if self.renderer_clear_color != Some(color) {
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.set_clear_color(crate::desktop::wr_translate2::wr_translate_color_f(
                    azul_css::props::basic::ColorF::from(color),
                ));
                renderer.force_redraw();
                self.renderer_clear_color = Some(color);
            }
        }
        color
    }

    /// Returns the native chrome appearance override (e.g., macOS `NSWindow.appearance`),
    /// or `None` to inherit the desktop appearance when following the system.
    #[must_use]
    pub fn native_chrome_mode(&self) -> Option<azul_core::window::DarkLightMode> {
        use azul_core::window::DarkLightMode;

        let app = self.app_mode();
        // THE decision (`resolve_window_mode`), asked for both desktops: an
        // answer that does not depend on the desktop is a pin.
        let pinned = azul_layout::window::resolve_window_mode(app, DarkLightMode::Light)
            == azul_layout::window::resolve_window_mode(app, DarkLightMode::Dark);
        let shown = self.current_window_state.mode;
        (pinned || shown != self.desktop_theme).then_some(shown)
    }

    /// Stamps the process-wide activation clock when a backend receives keyboard focus so
    /// app-level events target the most recently focused window.
    pub fn note_focus_gained(&mut self) {
        self.app_order
            .note_focused(&self.undo_manager.services().activation_clock);
    }

    /// Installs `layout_window` after joining it to the app's shared services via `LayoutWindow::join_app`.
    pub fn set_layout_window(&mut self, mut layout_window: LayoutWindow) {
        layout_window.join_app(self.undo_manager.services());
        self.layout_window = Some(layout_window);
    }

    /// Returns disjoint mutable borrows needed for a layout pass (see [`LayoutPassBorrows`]).
    pub fn layout_borrows(&mut self) -> LayoutPassBorrows<'_> {
        LayoutPassBorrows {
            layout_window: self.layout_window.as_mut(),
            current_window_state: &self.current_window_state,
            previous_window_state: &self.previous_window_state,
            renderer_resources: &mut self.renderer_resources,
            gl_context_ptr: &self.gl_context_ptr,
            fc_cache: &self.fc_cache,
            system_style: &self.system_style,
            app_data: &self.app_data,
            settings: self.app.settings(),
            startup: self.app.startup(),
        }
    }

    /// Re-runs layout on the existing `StyledDom` and rebuilds the CPU hit-tester so hit targets
    /// stay current; backends call [`PlatformWindow::incremental_relayout_dispatching`] to also deliver `NodeResized`.
    pub(in crate::desktop::shell2::common) fn incremental_relayout(
        &mut self,
        kind: IncrementalRelayout,
        debug_messages: &mut Option<Vec<azul_css::LayoutDebugMessage>>,
    ) -> Result<(), String> {
        {
            let borrows = self.layout_borrows();
            let Some(layout_window) = borrows.layout_window else {
                return Ok(());
            };
            match kind {
                IncrementalRelayout::Restyle => super::layout::incremental_relayout(
                    layout_window,
                    borrows.current_window_state,
                    borrows.renderer_resources,
                    debug_messages,
                )?,
                IncrementalRelayout::Resize => super::layout::incremental_relayout_for_resize(
                    layout_window,
                    borrows.current_window_state,
                    borrows.renderer_resources,
                    debug_messages,
                )?,
            }
        }
        self.rebuild_cpu_hit_tester();
        Ok(())
    }

    /// Drains queued `VirtualView` updates via [`super::layout::drain_virtual_view_updates`]
    /// and rebuilds the CPU hit-tester if any child DOM changed.
    pub fn drain_virtual_view_updates(&mut self) -> bool {
        match self.layout_window.as_mut() {
            Some(lw) => super::layout::drain_virtual_view_updates(lw, self.cpu_hit_tester.as_mut()),
            None => false,
        }
    }

    /// Returns the target frame interval in nanoseconds from `LayoutWindow::frame_interval_nanos`
    /// (capped by `max_frame_rate`), or the default fallback interval.
    #[must_use]
    pub fn frame_interval_nanos(&self) -> u64 {
        self.layout_window.as_ref().map_or_else(
            || azul_core::window::frame_interval_nanos(None, None),
            LayoutWindow::frame_interval_nanos,
        )
    }

    /// [`Self::frame_interval_nanos`] as a `std` duration.
    #[must_use]
    pub fn frame_interval(&self) -> std::time::Duration {
        std::time::Duration::from_nanos(self.frame_interval_nanos())
    }

    /// Rebuilds the CPU hit-tester cache when `result` is not `LayoutUnchanged`
    /// (skipping ~12% rebuild overhead on unchanged frames).
    pub fn rebuild_cpu_hit_tester_after(
        &mut self,
        result: &super::layout::LayoutRegenerateResult,
    ) {
        if *result != super::layout::LayoutRegenerateResult::LayoutUnchanged {
            self.rebuild_cpu_hit_tester();
        }
    }

    pub fn rebuild_cpu_hit_tester(&mut self) {
        if let (Some(cpu_ht), Some(lw)) =
            (self.cpu_hit_tester.as_mut(), self.layout_window.as_ref())
        {
            // `AZ_TRACE_HIT`, as this window's settings say (`WindowSettings::trace_hit`).
            cpu_ht.set_trace(lw.settings.window.trace_hit);
            cpu_ht.rebuild_from_layout_with_gpu(&lw.layout_results, Some(&lw.gpu_state_manager));
        }
    }

    /// Returns a shared reference to the live window state (mutations go through
    /// [`Self::update_window_state`] or [`Self::update_unsynced_state`]).
    #[must_use]
    pub fn current_window_state(&self) -> &FullWindowState {
        &self.current_window_state
    }

    /// Mutates `current_window_state` tagged with its [`WindowStateSource`]: `App` updates only
    /// `current` for `sync_window_state()`, while `Os` updates `os_synced_state` in lockstep to
    /// suppress echo without touching `previous_window_state`.
    pub fn update_window_state(
        &mut self,
        source: WindowStateSource,
        apply: impl Fn(&mut FullWindowState),
    ) {
        apply(&mut self.current_window_state);
        if source == WindowStateSource::Os {
            if let Some(synced) = self.os_synced_state.as_mut() {
                apply(synced);
            }
        }
    }

    /// Returns mutable access to the primary `MouseState` (never diffed by `sync_window_state()`,
    /// though callers still owe an event pass).
    pub fn mouse_state_mut(&mut self) -> &mut azul_core::window::MouseState {
        &mut self.current_window_state.mouse_state
    }

    /// Returns mutable access to the `MouseState` for `seat_id` (delegates to
    /// [`Self::mouse_state_mut`] for the primary seat).
    pub fn pointer_seat_mut(&mut self, seat_id: u64) -> &mut azul_core::window::MouseState {
        self.current_window_state.pointer_seat_mut(seat_id)
    }

    /// Returns mutable access to `seat_id`'s `KeyboardState` (the primary's for seat 0).
    pub fn keyboard_seat_mut(&mut self, seat_id: u64) -> &mut azul_core::window::KeyboardState {
        self.current_window_state.keyboard_seat_mut(seat_id)
    }

    /// Returns mutable access to the primary `KeyboardState` (see [`Self::mouse_state_mut`]).
    pub fn keyboard_state_mut(&mut self) -> &mut azul_core::window::KeyboardState {
        &mut self.current_window_state.keyboard_state
    }

    /// Returns mutable access to `TouchState` (see [`Self::mouse_state_mut`]).
    pub fn touch_state_mut(&mut self) -> &mut azul_core::window::TouchState {
        &mut self.current_window_state.touch_state
    }

    /// Mutates fields not tracked by `sync_window_state()` (such as `window_focused`, `theme`,
    /// `ime_position`, or input states); asserts under validation that OS-synced fields are unchanged.
    pub fn update_unsynced_state<R>(&mut self, apply: impl FnOnce(&mut FullWindowState) -> R) -> R {
        let before = self
            .app
            .settings()
            .shell
            .validation_enabled()
            .then(|| os_synced_fields(&self.current_window_state));
        let out = apply(&mut self.current_window_state);
        if let Some(before) = before {
            assert!(
                before == os_synced_fields(&self.current_window_state),
                "update_unsynced_state changed an OS-SYNCED field (title/size/position/flags); it \
                 has to go through update_window_state so the baseline decision is made"
            );
        }
        out
    }

    /// Snapshots `current_window_state` into `previous_window_state` after checking for
    /// unconsumed deltas (mirroring [`PlatformWindow::snapshot_window_state_baseline`]).
    pub fn snapshot_window_state_baseline(&mut self, site: &str) {
        check_input_delta_consumed(
            self.app.settings().shell.validation_enabled(),
            self.previous_window_state.as_ref(),
            &self.current_window_state,
            site,
        );
        self.previous_window_state = Some(self.current_window_state.clone());
    }

    /// Seeds or advances `os_synced_state` to `current_window_state` once the OS window matches
    /// it, keeping [`Self::take_os_sync_diff`] a no-op until then.
    pub fn mark_os_synced(&mut self) {
        self.os_synced_state = Some(self.current_window_state.clone());
    }

    /// The OS-sync baseline, without advancing it.
    #[must_use]
    pub fn os_sync_baseline(&self) -> Option<&FullWindowState> {
        self.os_synced_state.as_ref()
    }

    /// Returns `(baseline, current)` for `sync_window_state()` and advances `os_synced_state`
    /// to `current`, or `None` before [`Self::mark_os_synced`].
    pub fn take_os_sync_diff(&mut self) -> Option<(FullWindowState, FullWindowState)> {
        let baseline = self.os_synced_state.take()?;
        let current = self.current_window_state.clone();
        self.os_synced_state = Some(current.clone());
        Some((baseline, current))
    }

    /// Perform a hit test using whichever backend is available (GPU or CPU).
    ///
    /// Encapsulates the GPU vs CPU dispatch so callers don't need if/else chains.
    pub fn perform_hit_test(
        &mut self,
        position: LogicalPosition,
    ) -> azul_core::hit_test::FullHitTest {
        use azul_core::window::CursorPosition;

        // Rebuild hit-tester if boxes moved via in-place CSS transforms/offsets without a layout pass.
        if self
            .layout_window
            .as_mut()
            .is_some_and(|lw| lw.take_boxes_moved_in_place())
        {
            self.rebuild_cpu_hit_tester();
        }

        let focused_node = self
            .layout_window
            .as_ref()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied());

        let layout_results_ptr = match self.layout_window.as_ref() {
            Some(lw) => lw as *const LayoutWindow,
            None => return azul_core::hit_test::FullHitTest::empty(focused_node),
        };

        // Hit-test via the unified layout-based `cpu_hit_tester` across all render backends.
        if let Some(cpu_ht) = self.cpu_hit_tester.as_mut() {
            // SAFETY: neither layout_results nor the managers are modified by
            // hit testing
            let lw = unsafe { &*layout_results_ptr };
            // Refresh child VirtualView offsets updated in place without a layout pass.
            cpu_ht.sync_view_placements(&lw.layout_results);
            let resolve = |d: DomId, n: NodeId| lw.scroll_manager.get_current_offset(d, n);
            // Same map the CPU raster paints reference frames from.
            let resolve_tf = |d: DomId, n: NodeId| lw.gpu_state_manager.painted_transform_of(d, n);
            // Pass transform-cache stamps so unchanged DOMs skip recomputing rotated bounds.
            let frame_stamps = |d: DomId| {
                lw.gpu_state_manager
                    .get_cache(d)
                    .map_or([0; 6], azul_core::gpu::GpuValueCache::transform_stamps)
            };
            cpu_ht.sync_frame_bounds(&resolve_tf, &frame_stamps);
            let cpu_ht = &*cpu_ht;
            let nodes =
                cpu_ht.hit_test_scrolled_stamped(position, &resolve, &resolve_tf, &frame_stamps);
            // A finger beside a small control still presses it: on a phone (a window whose
            // platform has a touch floor) a touch that lands on no interactive box's own pixels
            // is for the nearest one within the floor's reach (`azul_layout::hit_slop`). A mouse
            // never gets here with a floor: a desktop window has none.
            let meant = lw
                .system_style
                .as_ref()
                .and_then(|style| azul_layout::hit_slop::touch_floor(&style.platform))
                .and_then(|floor| {
                    cpu_ht.touch_slop_hit(
                        position,
                        floor,
                        &[],
                        &resolve,
                        &resolve_tf,
                        Some(&frame_stamps),
                    )
                });
            // The box the finger meant first, then what the point is in (its scrollers and the
            // rest stay hit, as they are without the slop).
            let nodes = match meant {
                Some(hit) => {
                    let mut hits = vec![hit];
                    hits.extend(nodes);
                    hits
                }
                None => nodes,
            };
            return crate::desktop::wr_translate2::convert_cpu_hit_test_to_full(
                cpu_ht,
                &nodes,
                focused_node,
                &lw.layout_results,
                position,
                &resolve,
                &resolve_tf,
            );
        }

        azul_core::hit_test::FullHitTest::empty(focused_node)
    }
}

/// Generates `PlatformWindow` getter/setter methods by delegating per-field borrows to
/// `self.$field` (`CommonWindowState`).
#[macro_export]
macro_rules! impl_platform_window_getters {
    ($field:ident) => {
        fn get_layout_window_mut(&mut self) -> Option<&mut LayoutWindow> {
            self.$field.layout_window.as_mut()
        }
        fn get_layout_window(&self) -> Option<&LayoutWindow> {
            self.$field.layout_window.as_ref()
        }
        fn get_current_window_state(&self) -> &FullWindowState {
            self.$field.current_window_state()
        }
        fn get_previous_window_state(&self) -> &Option<FullWindowState> {
            &self.$field.previous_window_state
        }
        fn set_previous_window_state(&mut self, state: FullWindowState) {
            self.$field.previous_window_state = Some(state);
        }
        fn get_renderer_resources_mut(&mut self) -> &mut RendererResources {
            &mut self.$field.renderer_resources
        }
        fn get_fc_cache(&self) -> &Arc<FcFontCache> {
            &self.$field.fc_cache
        }
        fn get_gl_context_ptr(&self) -> &OptionGlContextPtr {
            &self.$field.gl_context_ptr
        }
        fn get_system_style(&self) -> &Arc<azul_css::system::SystemStyle> {
            &self.$field.system_style
        }
        fn get_app_data(&self) -> &Arc<RefCell<RefAny>> {
            &self.$field.app_data
        }
        fn get_undo_manager(&self) -> &$crate::desktop::shell2::common::event::SharedUndoManager {
            &self.$field.undo_manager
        }
        fn get_app_shared(
            &self,
        ) -> &Arc<$crate::desktop::shell2::common::app_shared::AppShared> {
            &self.$field.app
        }
        fn get_common_mut(
            &mut self,
        ) -> &mut $crate::desktop::shell2::common::event::CommonWindowState {
            &mut self.$field
        }
        fn get_scrollbar_drag_state(&self) -> Option<&ScrollbarDragState> {
            // Held thumb state lives on LayoutWindow (shared with scripted and E2E paths).
            self.$field
                .layout_window
                .as_ref()
                .and_then(|lw| lw.scrollbar_drag())
        }
        fn get_cpu_hit_tester(&self) -> Option<&azul_layout::headless::CpuHitTester> {
            self.$field.cpu_hit_tester.as_ref()
        }
        fn get_last_hovered_node(
            &self,
        ) -> Option<&$crate::desktop::shell2::common::HitTestNode> {
            self.$field.last_hovered_node.as_ref()
        }
        fn set_last_hovered_node(
            &mut self,
            node: Option<$crate::desktop::shell2::common::HitTestNode>,
        ) {
            self.$field.last_hovered_node = node;
        }
        fn get_document_id(&self) -> DocumentId {
            self.$field
                .document_id
                .expect("document_id not initialized")
        }
        fn get_id_namespace(&self) -> IdNamespace {
            self.$field
                .id_namespace
                .expect("id_namespace not initialized")
        }
        fn get_render_api(&self) -> &WrRenderApi {
            self.$field
                .render_api
                .as_ref()
                .expect("render_api not initialized")
        }
        fn get_render_api_mut(&mut self) -> &mut WrRenderApi {
            self.$field
                .render_api
                .as_mut()
                .expect("render_api not initialized")
        }
        fn get_renderer(&self) -> Option<&webrender::Renderer> {
            self.$field.renderer.as_ref()
        }
        fn get_renderer_mut(&mut self) -> Option<&mut webrender::Renderer> {
            self.$field.renderer.as_mut()
        }
        fn mark_display_list_dirty(&mut self) {
            self.$field.display_list_dirty = true;
        }
        fn take_display_list_dirty(&mut self) -> bool {
            let v = self.$field.display_list_dirty;
            self.$field.display_list_dirty = false;
            v
        }
    };
}

/// What a window did with the system's BACK ([`PlatformWindow::press_back`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackOutcome {
    /// The app, a popup or a pushed view took it: the shell stays.
    Consumed,
    /// Nothing took it: the shell leaves as the system does.
    Leave,
}

/// Cross-platform window trait providing default implementations for event processing,
/// W3C dispatch, and scrollbar press routing over per-backend state getters
/// (see `impl_platform_window_getters!`).
pub trait PlatformWindow {
    // Required: Simple Getter Methods

    // Layout Window Access

    /// Get mutable access to the layout window
    fn get_layout_window_mut(&mut self) -> Option<&mut LayoutWindow>;

    /// Writes a clipboard payload via this window (overridden by backends such as Wayland
    /// that route through the window rather than a process-wide registry).
    fn write_clipboard_payload(
        &mut self,
        payload: &crate::desktop::shell2::common::clipboard::ClipboardPayload,
    ) -> bool {
        set_system_clipboard(self.registry_window_id(), payload)
    }

    /// Reads the system clipboard via this window (see [`Self::write_clipboard_payload`]).
    fn read_clipboard_payload(&mut self) -> Option<crate::desktop::shell2::common::clipboard::ClipboardPayload> {
        get_system_clipboard(self.registry_window_id())
    }

    /// Get immutable access to the layout window
    fn get_layout_window(&self) -> Option<&LayoutWindow>;

    // Window State Access

    /// Returns the live window state (mutations go through [`CommonWindowState::update_window_state`]
    /// or [`CommonWindowState::update_unsynced_state`] via [`Self::get_common_mut`]).
    fn get_current_window_state(&self) -> &FullWindowState;

    /// Get the previous window state (if available)
    fn get_previous_window_state(&self) -> &Option<FullWindowState>;

    /// Set the previous window state
    fn set_previous_window_state(&mut self, state: FullWindowState);

    /// Runs the shared window-close protocol: lowers any pre-raised `close_requested`,
    /// snapshots the baseline, flips `close_requested` to `true`, dispatches `WindowClose`,
    /// and reports whether no callback vetoed.
    fn request_window_close(&mut self, site: &str) -> WindowCloseOutcome {
        // Clear the unconfirmed-close flag once the protocol runs.
        let _ = self.get_common_mut().take_close_unconfirmed();
        if self.get_current_window_state().flags.close_requested {
            self.get_common_mut()
                .update_window_state(WindowStateSource::App, |ws| {
                    ws.flags.close_requested = false;
                });
            self.discard_input_delta(site);
        } else {
            self.snapshot_window_state_baseline(site);
        }
        self.get_common_mut()
            .update_window_state(WindowStateSource::App, |ws| {
                ws.flags.close_requested = true;
            });
        let result = self.process_window_events(0);
        let confirmed = self.get_current_window_state().flags.close_requested;
        if confirmed {
            self.close_owed();
        } else {
            // A veto lowered the flag the protocol raised: the app's answer to
            // this request, not input owed to a later pass. Left in the
            // baseline, the next snapshot read it as an unconsumed delta.
            if let Some(mut previous) = self.get_previous_window_state().clone() {
                previous.flags.close_requested = false;
                self.set_previous_window_state(previous);
            }
        }
        WindowCloseOutcome { confirmed, result }
    }

    /// Runs [`Self::request_window_close`] after flushing any pending DOM rebuild so close
    /// guards inspect current app state (for top-level loops only, not inside `regenerate_layout`).
    fn run_close_protocol(&mut self, site: &str) -> WindowCloseOutcome {
        if self.get_common_mut().rebuild_owed() {
            let seen = self.get_common_mut().regen_epoch();
            if let Err(e) = self.regenerate_layout() {
                log_warn!(
                    super::debug_server::LogCategory::Window,
                    "[close] rebuilding the DOM before the close request failed: {}",
                    e
                );
            }
            self.get_common_mut()
                .clear_regeneration_unless_reraised(seen);
        }
        self.request_window_close(site)
    }

    /// Confirms an app-initiated close (`CommonWindowState::close_unconfirmed`) by running
    /// [`Self::run_close_protocol`] before the backend loop closes the window; returns `None` if already confirmed.
    fn confirm_app_close(&mut self, site: &str) -> Option<WindowCloseOutcome> {
        if !self.get_common_mut().close_unconfirmed() {
            return None;
        }
        let outcome = self.run_close_protocol(site);
        if !outcome.confirmed && outcome.result != ProcessEventResult::DoNothing {
            self.get_common_mut()
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        }
        Some(outcome)
    }

    /// Snapshots `current_window_state` into `previous_window_state` before top-level input
    /// mutation, asserting no unconsumed delta remains.
    fn snapshot_window_state_baseline(&mut self, site: &str) {
        check_input_delta_consumed(
            self.app_settings().shell.validation_enabled(),
            self.get_previous_window_state().as_ref(),
            self.get_current_window_state(),
            site,
        );
        let current = self.get_current_window_state().clone();
        self.set_previous_window_state(current);
    }

    /// Unchecked creation-time baseline seed for initial window construction before any event pass has run.
    fn seed_window_state_baseline(&mut self, _site: &str) {
        let current = self.get_current_window_state().clone();
        self.set_previous_window_state(current);
    }

    /// Advances `previous_window_state` without dispatching events when the shell intentionally
    /// consumes an input (e.g., scrollbar drag or popup dismissal).
    fn discard_input_delta(&mut self, _site: &str) {
        let current = self.get_current_window_state().clone();
        self.set_previous_window_state(current);
    }

    /// Advances only the keyboard portion of `previous_window_state` when the shell consumes
    /// a key (e.g., popup dismissal) while keeping pointer/window deltas.
    fn consume_keyboard_delta(&mut self, _site: &str) {
        let Some(mut previous) = self.get_previous_window_state().clone() else {
            return;
        };
        let current = self.get_current_window_state();
        previous.keyboard_state = current.keyboard_state.clone();
        previous.keyboard_seats = current.keyboard_seats.clone();
        self.set_previous_window_state(previous);
    }

    /// Synthesizes a modifier+key press and release sequence through normal key passes so
    /// native menu commands respect key handlers and `prevent_default`, keeping pre-held modifiers down.
    fn press_shortcut_keys(
        &mut self,
        keys: &[azul_core::window::VirtualKeyCode],
        site: &str,
    ) -> ProcessEventResult {
        let Some(&key) = keys.last() else {
            return ProcessEventResult::DoNothing;
        };

        self.snapshot_window_state_baseline(site);
        let pressed_here: Vec<azul_core::window::VirtualKeyCode> = {
            let keyboard = self.get_common_mut().keyboard_state_mut();
            let mut pressed_here: Vec<azul_core::window::VirtualKeyCode> = Vec::new();
            for k in keys {
                if !keyboard.is_key_down(*k) {
                    keyboard.pressed_virtual_keycodes.insert_hm_item(*k);
                    pressed_here.push(*k);
                }
            }
            keyboard.current_virtual_keycode = azul_core::window::OptionVirtualKeyCode::Some(key);
            keyboard.is_repeat = false;
            keyboard.sync_modifiers();
            pressed_here
        };
        let down = self.process_window_events(0);

        self.snapshot_window_state_baseline(site);
        {
            let keyboard = self.get_common_mut().keyboard_state_mut();
            for k in &pressed_here {
                keyboard.pressed_virtual_keycodes.remove_hm_item(k);
            }
            // The key itself is a tap, even if the engine had it down already:
            // a key held with Cmd never gets its macOS `keyUp:`.
            keyboard.pressed_virtual_keycodes.remove_hm_item(&key);
            keyboard.current_virtual_keycode = azul_core::window::OptionVirtualKeyCode::None;
            keyboard.sync_modifiers();
        }
        let up = self.process_window_events(0);
        down.max(up)
    }

    /// The system's BACK (Android's Back key or gesture, a pushed view's back swipe): what the window does with
    /// it, in this order - the ONE entry every platform and the e2e use:
    ///
    /// 1. The key goes to the app first, as an Escape through the ordinary key passes
    ///    ([`Self::press_shortcut_keys`]): the handlers hear it. Escape's own default action
    ///    (clear the focus) does not run for BACK: a control or a field that has the focus does not
    ///    swallow the key, and the window it leaves does not lose its focus. With a popup on top (a
    ///    window with one surface shows its popups inside itself) the keyboard scoping lets only the
    ///    top popup hear it, and an `outside` / `escape` popup the engine closes itself.
    /// 2. It was TAKEN when a popup is open (a dialog that does not close on Escape still holds
    ///    BACK), when a callback called `prevent_default()` (an app that closes its own page on
    ///    Escape), or when a callback moved the focus (a page that hands it on).
    /// 3. Else the top pushed view - a second window of the app on a window with one surface -
    ///    goes ([`Self::pop_view`]).
    /// 4. Else [`BackOutcome::Leave`]: nothing in the app took it, the shell leaves as the system
    ///    does (Android: the task moves to the back).
    ///
    /// Returns the outcome and what the key passes asked of the frame (the caller follows it).
    fn press_back(&mut self) -> (BackOutcome, ProcessEventResult) {
        let overlays_open = self.get_layout_window().is_some_and(|lw| {
            lw.transient_windows
                .open_windows()
                .iter()
                .any(|w| w.overlay.is_some())
        });
        let focus_before = self
            .get_layout_window()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied());
        self.get_common_mut().key_default_prevented = false;
        // The layout window knows the pass is a BACK: the key's default actions do not run, and a callback can ask
        // (`CallbackInfo::is_system_back`) so a widget that gives Escape a meaning of its own leaves it alone.
        if let Some(layout_window) = self.get_layout_window_mut() {
            layout_window.set_back_key_pass(true);
        }
        let result = self.press_shortcut_keys(&[azul_core::window::VirtualKeyCode::Escape], "back");
        if let Some(layout_window) = self.get_layout_window_mut() {
            layout_window.set_back_key_pass(false);
        }
        let prevented = self.get_common_mut().key_default_prevented;
        let focus_after = self
            .get_layout_window()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied());
        if overlays_open || prevented || focus_before != focus_after {
            return (BackOutcome::Consumed, result);
        }
        if self.pop_view() {
            return (BackOutcome::Consumed, result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow));
        }
        (BackOutcome::Leave, result)
    }

    /// A window with ONE surface shows a second window of the app as a view pushed over this one: close the top
    /// one (the app's `CloseRequested` callbacks may veto, as for a window of its own). `false` when there is no
    /// view above this window. The default: none.
    fn pop_view(&mut self) -> bool {
        false
    }

    // Resource Access

    /// Get mutable access to renderer resources
    fn get_renderer_resources_mut(&mut self) -> &mut RendererResources;

    /// Get the font cache
    fn get_fc_cache(&self) -> &Arc<FcFontCache>;

    /// Get the OpenGL context pointer
    fn get_gl_context_ptr(&self) -> &OptionGlContextPtr;

    /// Get the system style
    fn get_system_style(&self) -> &Arc<azul_css::system::SystemStyle>;

    /// Get mutable access to the underlying CommonWindowState
    fn get_common_mut(&mut self) -> &mut CommonWindowState;

    /// Get the shared application data
    fn get_app_data(&self) -> &Arc<RefCell<RefAny>>;

    /// Get the app-global undo/redo manager (shared across all windows)
    fn get_undo_manager(&self) -> &SharedUndoManager;

    /// What the app chose and configured, shared by every window of it: its mode, its
    /// language, the natural-scrolling preference, the two config flags
    /// ([`CommonWindowState::app`]).
    fn get_app_shared(&self) -> &Arc<super::app_shared::AppShared>;

    /// What the environment asked of this window's app, read once at the app's start
    /// ([`super::app_shared::AppShared::settings`]).
    fn app_settings(&self) -> &crate::desktop::app_settings::AppSettings {
        self.get_app_shared().settings()
    }

    /// `AZ_FOCUS_TRACE`: one line per focus or popup decision (the `focus_trace!` macro).
    fn focus_trace(&self) -> bool {
        self.app_settings().shell.focus_trace
    }

    // Scrollbar State

    /// The scrollbar thumb the pointer holds, if any. Read-only: only the
    /// press router starts and ends a drag (`route_pointer_press`,
    /// `end_scrollbar_drag`, the `ModifyWindowState` arm).
    fn get_scrollbar_drag_state(&self) -> Option<&ScrollbarDragState>;

    // Hit Testing

    /// Returns the unified layout-based hit tester.
    fn get_cpu_hit_tester(&self) -> Option<&azul_layout::headless::CpuHitTester>;

    /// Get the last hovered node
    fn get_last_hovered_node(&self) -> Option<&HitTestNode>;

    /// Set the last hovered node
    fn set_last_hovered_node(&mut self, node: Option<HitTestNode>);

    // WebRender Infrastructure

    /// Get the document ID
    fn get_document_id(&self) -> DocumentId;

    /// Get the ID namespace
    fn get_id_namespace(&self) -> IdNamespace;

    /// Get the render API
    fn get_render_api(&self) -> &WrRenderApi;

    /// Get mutable access to render API
    fn get_render_api_mut(&mut self) -> &mut WrRenderApi;

    /// Get the renderer (if available)
    fn get_renderer(&self) -> Option<&webrender::Renderer>;

    /// Get mutable access to renderer
    fn get_renderer_mut(&mut self) -> Option<&mut webrender::Renderer>;

    // Timers and Threads

    /// Get raw window handle for spawning child windows
    fn get_raw_window_handle(&self) -> RawWindowHandle;

    // Frame Regeneration

    /// Arms the ~16 ms caret/selection tween timer whenever a display-list build starts a tween
    /// (the timer self-terminates on completion).
    fn arm_caret_tween_timer_if_needed(&mut self) {
        use azul_core::task::CARET_TWEEN_TIMER_ID;
        let needs_tween_timer = self
            .get_layout_window()
            .map(|lw| {
                lw.text_edit_manager.tween.is_active()
                    && !lw.timers.contains_key(&CARET_TWEEN_TIMER_ID)
            })
            .unwrap_or(false);
        if !needs_tween_timer {
            return;
        }
        let timer = self
            .get_layout_window()
            .map(|lw| lw.create_caret_tween_timer());
        if let Some(timer) = timer {
            if let Some(lw) = self.get_layout_window_mut() {
                lw.timers.insert(CARET_TWEEN_TIMER_ID, timer.clone());
            }
            self.start_timer(CARET_TWEEN_TIMER_ID.id, timer);
        }
    }

    /// Arms the scroll physics timer if `ScrollInputQueue` has queued input from callbacks,
    /// caret glides, or wheel events (self-terminates when idle).
    fn arm_scroll_physics_timer_if_needed(&mut self) {
        use azul_core::task::SCROLL_MOMENTUM_TIMER_ID;
        let needs_scroll_timer = self
            .get_layout_window()
            .map(|lw| {
                lw.scroll_manager.scroll_input_queue.has_pending()
                    && !lw.timers.contains_key(&SCROLL_MOMENTUM_TIMER_ID)
            })
            .unwrap_or(false);
        if !needs_scroll_timer {
            return;
        }
        let timer = self.get_layout_window().map(|lw| {
            let physics = lw
                .system_style
                .as_ref()
                .map(|s| s.scroll_physics.clone())
                .unwrap_or_default();
            azul_layout::scroll_timer::create_scroll_physics_timer(
                lw.scroll_manager.get_input_queue(),
                physics,
                lw.frame_interval_nanos(),
            )
        });
        if let Some(timer) = timer {
            if let Some(lw) = self.get_layout_window_mut() {
                lw.timers.insert(SCROLL_MOMENTUM_TIMER_ID, timer.clone());
            }
            self.start_timer(SCROLL_MOMENTUM_TIMER_ID.id, timer);
        }
    }

    /// Repaces frame-rate drivers and arms any framework animation timers (caret tween,
    /// scroll physics, CSS animations) with pending work.
    fn arm_animation_drivers_if_needed(&mut self) {
        self.repace_frame_drivers();
        self.arm_caret_tween_timer_if_needed();
        self.arm_scroll_physics_timer_if_needed();
        self.arm_css_animation_timer_if_needed();
    }

    /// Re-registers running frame-paced timers whose interval no longer matches
    /// `frame_drivers_off_pace` (e.g., after moving monitors or changing `max_frame_rate`).
    fn repace_frame_drivers(&mut self) {
        let off_pace = self
            .get_layout_window()
            .map(azul_layout::window::LayoutWindow::frame_drivers_off_pace)
            .unwrap_or_default();
        for (id, timer) in off_pace {
            if let Some(lw) = self.get_layout_window_mut() {
                lw.timers.insert(id, timer.clone());
            }
            self.start_timer(id.id, timer);
        }
    }

    /// Can this window show anything right now? Not while it is hidden or
    /// minimized. (A fully covered window is the layout window's
    /// `window_occluded`, set by the shell that can tell.)
    fn window_can_show(&self) -> bool {
        let flags = &self.get_current_window_state().flags;
        flags.is_visible && flags.frame != azul_core::window::WindowFrame::Minimized
    }

    /// Refresh which live animations nobody can see
    /// (`LayoutWindow::update_animation_culling`).
    fn refresh_animation_culling(&mut self) {
        let window_can_show = self.window_can_show();
        if let Some(lw) = self.get_layout_window_mut() {
            lw.update_animation_culling(window_can_show);
        }
    }

    /// Arms the CSS animation frame timer while transitions or keyframe tracks are active
    /// (needed on CPU as well as WebRender backends).
    fn arm_css_animation_timer_if_needed(&mut self) {
        use azul_core::task::CSS_ANIMATION_TIMER_ID;
        // A scripted E2E run owns the animation clock: its animations move
        // only with the scenario's `tick_animations`, never on the wall clock
        // between two ops (`CommonWindowState::scripted_animation_clock`).
        if self.get_common_mut().scripted_animation_clock {
            return;
        }
        // Refresh animation culling first so scrolled-out or hidden tracks do not arm the timer.
        self.refresh_animation_culling();
        let needs = self.get_layout_window().is_some_and(|lw| {
            lw.needs_animation_frame() && !lw.timers.contains_key(&CSS_ANIMATION_TIMER_ID)
        });
        if !needs {
            return;
        }
        let timer = self
            .get_layout_window()
            .map(azul_layout::window::LayoutWindow::create_css_animation_timer);
        if let Some(timer) = timer {
            if let Some(lw) = self.get_layout_window_mut() {
                lw.timers.insert(CSS_ANIMATION_TIMER_ID, timer.clone());
            }
            self.start_timer(CSS_ANIMATION_TIMER_ID.id, timer);
        }
    }

    /// Advances CSS animations and keyframe tracks by wall-clock time via `tick_animations_now`,
    /// returning needed frame work and disarming the timer once all animations settle.
    fn advance_css_animations_now(&mut self) -> ProcessEventResult {
        use azul_core::task::CSS_ANIMATION_TIMER_ID;
        // Scripted E2E runs drive animations explicitly rather than via wall-clock ticks.
        if self.get_common_mut().scripted_animation_clock {
            return ProcessEventResult::DoNothing;
        }
        let window_can_show = self.window_can_show();
        let (had_work, dt) = {
            let Some(lw) = self.get_layout_window_mut() else {
                return ProcessEventResult::DoNothing;
            };
            let now = azul_core::task::Instant::now();
            // Poll loops (X11/Wayland) may invoke this between frames; skip until the next step is due.
            if !lw.css_animation_step_due(&now) {
                return ProcessEventResult::DoNothing;
            }
            // Cull first: an animation nobody can see (scrolled out of its
            // clip, hidden, in a minimized or covered window) is no work for
            // this frame. Its clock still advances in the tick below.
            lw.update_animation_culling(window_can_show);
            let had_work = lw.needs_animation_frame();
            // The same step `tick_animations_now` is about to take: real time
            // since the previous tick, one frame of this window after an
            // idle period.
            let dt = lw.animation_step_at(&now);
            lw.tick_animations_now();
            (had_work, dt)
        };
        if !had_work {
            self.disarm_css_animation_timer_if_idle();
            return ProcessEventResult::DoNothing;
        }

        // Sample `-azul-animation-in` / `-azul-animation-out` tracks once per frame.
        let mut result = ProcessEventResult::DoNothing;
        if self
            .get_layout_window()
            .is_some_and(LayoutWindow::has_track_work)
        {
            let track_changes = {
                let borrows = self.prepare_callback_invocation();
                let system_callbacks = ExternalSystemCallbacks::rust_internal();
                let frame_start = (system_callbacks.get_system_time_fn.cb)();
                borrows.layout_window.run_track_frames(
                    dt,
                    frame_start,
                    &borrows.window_handle,
                    borrows.gl_context_ptr,
                    borrows.system_style.clone(),
                    &system_callbacks,
                    borrows.previous_window_state,
                    borrows.current_window_state,
                    borrows.renderer_resources,
                )
            };
            for change in &track_changes {
                result = result.max(self.apply_user_change(change));
            }
        }

        // Classify required work (relayout, display-list rebuild, or repaint) and disarm if settled.
        let work = self.take_animation_frame_work();
        // A settled step still owes this frame, so the final value reaches
        // the screen; only then does the driver go idle.
        self.disarm_css_animation_timer_if_idle();
        result.max(work)
    }

    /// Collects pending animation frame work from `LayoutWindow`, rebuilding the display list the frame owes
    /// (`serve_animation_frame_work`: the shells present the list they have), and marks paint-only frames
    /// so headless `service_frame` paints without re-running layout.
    fn take_animation_frame_work(&mut self) -> ProcessEventResult {
        let work = match self.get_layout_window_mut() {
            Some(lw) => lw.serve_animation_frame_work(),
            None => return ProcessEventResult::DoNothing,
        };
        if work == ProcessEventResult::ShouldReRenderCurrentWindow {
            self.get_common_mut().content_repaint_pending = true;
        }
        work
    }

    /// Stops the CSS animation timer once no animations remain active.
    fn disarm_css_animation_timer_if_idle(&mut self) {
        use azul_core::task::CSS_ANIMATION_TIMER_ID;
        let idle = match self.get_layout_window_mut() {
            Some(lw) if !lw.needs_animation_frame() => {
                lw.timers.remove(&CSS_ANIMATION_TIMER_ID);
                // Culled tracks may remain. They keep their clock, parked,
                // until a pass finds one visible again and re-arms the
                // driver (`arm_css_animation_timer_if_needed`).
                lw.park_culled_tracks();
                true
            }
            _ => false,
        };
        if idle {
            self.stop_timer(CSS_ANIMATION_TIMER_ID.id);
        }
    }

    /// Dispatches queued `Input` (out-of-pipeline edits such as deletions, paste, Enter) and
    /// `TextChanged` (post-commit text updates) notifications after passes that can commit text.
    fn dispatch_text_notifications(&mut self) -> ProcessEventResult {
        use azul_core::{
            callbacks::Update,
            events::{EventData, EventSource, EventType, SyntheticEvent},
        };

        let mut result = ProcessEventResult::DoNothing;
        let (edited, changed) = match self.get_layout_window_mut() {
            Some(lw) => (
                lw.take_text_edit_notifications(),
                lw.take_text_changed_notifications(),
            ),
            None => return result,
        };
        if edited.is_empty() && changed.is_empty() {
            return result;
        }

        let now = azul_core::task::Instant::now();
        for (event_type, targets) in [
            (EventType::Input, edited),
            (EventType::TextChanged, changed),
        ] {
            if targets.is_empty() {
                continue;
            }
            let events: Vec<_> = targets
                .into_iter()
                .map(|node| {
                    SyntheticEvent::new(
                        event_type,
                        EventSource::User,
                        node,
                        now.clone(),
                        EventData::None,
                    )
                })
                .collect();
            let (dispatch_result, update, _, _) = self.dispatch_events_propagated(&events);
            result = result.max(dispatch_result);
            if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
                result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
            }
        }
        result
    }

    /// Rebuilds the DOM and lays it out once (per-backend implementation).
    /// Call [`PlatformWindow::regenerate_layout`] from frame paths so lifecycle callbacks run.
    fn regenerate_layout_once(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String>;

    /// Rebuilds the DOM and loops up to [`MAX_LIFECYCLE_REGEN_PASSES`] while lifecycle
    /// callbacks request refreshes (`Update::RefreshDom`), logging if the cap is hit.
    fn regenerate_layout(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        use azul_layout::window::MAX_LIFECYCLE_REGEN_PASSES;

        // Log under Window rather than Layout so timing diagnostics stay visible when Layout logs are muted.
        let _span = crate::log_span!(
            crate::desktop::shell2::common::debug_server::LogCategory::Window,
            "regenerate_layout",
        );
        let started = std::time::Instant::now();

        // The startup timeline (`AZ_STARTUP=1`) counts every layout of the app and says why each ran:
        // the reason the pending request carries is the one this pass consumes.
        let startup = self.get_app_shared().startup_handle();
        let layout_no = if startup.enabled() {
            let (reason, requested_at, asker) = {
                let common = self.get_common_mut();
                (
                    common.regeneration_reason(),
                    common.regeneration_requested_at(),
                    common.regeneration_asker(),
                )
            };
            let via =
                asker.map(|asker| describe_refresh_asker(self.get_layout_window(), asker));
            startup.layout_begin(&layout_pass_reason(reason, requested_at, via.as_deref()))
        } else {
            0
        };

        self.poll_transient_mailbox();
        // The fold of the tab content for the window's height, as a window of compact height starts it: before the DOM is
        // built, so that the build reads the flag the window has (the first layout of a phone held sideways included).
        let common = self.get_common_mut();
        let height = common.current_window_state().size.dimensions.height;
        common.settle_tab_fold(height);
        // Every layout pass ends with the accessibility pass; the refill below
        // only runs when none did (`refill_a11y_tree_unless_refreshed`).
        let a11y_updates_before = self.a11y_tree_updates();
        let mut result = self.regenerate_layout_once()?;
        let mut passes = 1usize;

        for _pass in 1..MAX_LIFECYCLE_REGEN_PASSES {
            // Popups first: a dismissal queues its `Dismissed` lifecycle event,
            // which the drain below then delivers in this same call.
            self.sync_transient_windows();
            // The overlay that opened this pass takes the keyboard.
            self.autofocus_overlays();
            // An inline-docked panel dropped onto another zone (or torn off /
            // docked back) re-grafts the layout tree: that is a layout change
            // of its own, whether or not its `Docked` handler asked for one.
            // ... and an overlay that opened, closed or moved (a one-surface window shows its
            // popups inside the page) is a layout change of its own.
            let docks_changed = self.get_layout_window().is_some_and(|lw| {
                lw.transient_docks_changed() || lw.transient_overlays_changed()
            });
            let lifecycle_wants_pass = self.dispatch_pending_lifecycle_events();
            if !lifecycle_wants_pass && !docks_changed {
                self.refill_a11y_tree_unless_refreshed(a11y_updates_before);
                self.flush_a11y_tree_update();
                // A rebuild is not animation time: a glide that ticked just
                // before it resumes where it stood instead of jumping by the
                // rebuild's duration.
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.forget_animation_stall();
                }
                self.arm_animation_drivers_if_needed();
                // A layout callback may have started a request; its result must not wait for input.
                self.sync_capability_pump_timer();
                _span.note(format_args!(
                    "{passes} pass(es) in {:.2}ms",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
                if self.a11y_tree_updates().is_some_and(|n| n > 0) {
                    startup.mark_once("a11y_tree_first_built");
                }
                startup.layout_end(layout_no, passes, "");
                return Ok(result);
            }
            // The startup timeline (`AZ_STARTUP=1`) says why this layout runs again, and whose callback asked.
            let asker = self.get_common_mut().regeneration_asker();
            let via = asker.map_or_else(String::new, |asker| {
                format!(" via={}", describe_refresh_asker(self.get_layout_window(), asker))
            });
            startup.mark_with("layout_extra_pass", || {
                format!("#{layout_no} lifecycle_refresh={lifecycle_wants_pass} docks_changed={docks_changed}{via}")
            });
            result = self.regenerate_layout_once()?;
            passes += 1;
        }
        self.sync_transient_windows();

        // One last drain, so callbacks still RUN on the final pass even though we
        // will not lay out again for them.
        if self.dispatch_pending_lifecycle_events() {
            if let Some(lw) = self.get_layout_window_mut() {
                lw.frame_report.hit_depth_cap = true;
            }
        }
        self.refill_a11y_tree_unless_refreshed(a11y_updates_before);
        self.flush_a11y_tree_update();
        if let Some(lw) = self.get_layout_window_mut() {
            lw.forget_animation_stall();
        }
        self.arm_animation_drivers_if_needed();
        self.sync_capability_pump_timer();
        // Warn when lifecycle refreshes fail to converge within MAX_LIFECYCLE_REGEN_PASSES.
        crate::log_warn!(
            crate::desktop::shell2::common::debug_server::LogCategory::Window,
            "[regenerate_layout] hit the lifecycle cap: {passes} FULL relayouts in {:.2}ms \
             without converging",
            started.elapsed().as_secs_f64() * 1000.0
        );
        startup.layout_end(layout_no, passes, "hit the lifecycle cap");
        Ok(result)
    }

    /// How many accessibility passes the window's layout window ran so far
    /// (`LayoutWindow::a11y_tree_updates`); `None` without one.
    fn a11y_tree_updates(&self) -> Option<u64> {
        self.get_layout_window().map(|lw| lw.a11y_tree_updates)
    }

    /// Rebuilds the accessibility tree via [`Self::refill_a11y_tree_after_regeneration`] only
    /// if the layout pass did not already update it since `updates_before`.
    fn refill_a11y_tree_unless_refreshed(&mut self, updates_before: Option<u64>) {
        let updates_now = self.a11y_tree_updates();
        if updates_now.is_none() || updates_now == updates_before {
            self.refill_a11y_tree_after_regeneration();
        }
    }

    /// Rebuilds `a11y_manager.last_tree_update` after DOM regeneration so backends have an
    /// updated accessibility tree ready for [`Self::flush_a11y_tree_update`].
    #[cfg(feature = "a11y")]
    fn refill_a11y_tree_after_regeneration(&mut self) {
        if let Some(lw) = self.get_layout_window_mut() {
            lw.update_a11y_tree();
        }
    }

    /// No-op without the `a11y` feature (there is no tree to rebuild).
    #[cfg(not(feature = "a11y"))]
    fn refill_a11y_tree_after_regeneration(&mut self) {}

    /// Rebuilds the accessibility tree after scrolling at most once per 100 ms while a scroll
    /// is active so screen-reader node bounds stay current.
    #[cfg(feature = "a11y")]
    fn rebuild_a11y_after_scroll_if_due(&mut self) {
        const MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
        if let Some(lw) = self.get_layout_window_mut() {
            if lw.a11y_rebuild_after_scroll_due(std::time::Instant::now(), MIN_INTERVAL) {
                lw.update_a11y_tree();
            }
        }
    }

    /// No-op without the `a11y` feature.
    #[cfg(not(feature = "a11y"))]
    fn rebuild_a11y_after_scroll_if_due(&mut self) {}

    /// Resizes the platform surface to match `current_window_state.size` for app-initiated resizes.
    /// Default is a no-op because X11/Windows/macOS resize via OS configure/paint round-trips;
    /// backends allocating their own swapchain buffers (Wayland `wl_shm`) must override.
    fn resize_platform_surface(&mut self, _width: i32, _height: i32) {}

    /// Requests a DOM rebuild before the next frame with `reason` via [`CommonWindowState::request_regeneration`].
    #[track_caller]
    fn request_regeneration(&mut self, reason: azul_core::callbacks::RelayoutReason) {
        self.get_common_mut().request_regeneration(reason);
    }

    /// Synchronously rebuilds the DOM now for `reason`, retiring only the epoch captured before
    /// layout so mid-flight lifecycle refreshes remain pending.
    #[track_caller]
    fn regenerate_now(
        &mut self,
        reason: azul_core::callbacks::RelayoutReason,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        self.get_common_mut().request_regeneration(reason);
        let seen = self.get_common_mut().regen_epoch();
        let result = self.regenerate_layout();
        self.get_common_mut()
            .clear_regeneration_unless_reraised(seen);
        result
    }

    /// Mark that the display list was updated internally and needs sending to WebRender
    fn mark_display_list_dirty(&mut self);

    /// Maps a [`ContentDirtyTier`] to a [`ProcessEventResult`], avoiding `display_list_dirty`
    /// on in-place `Paint` patches (e.g., video tiles) so frames repaint without rebuilding the display list.
    fn content_change_result(
        &mut self,
        tier: Option<azul_layout::overlay::ContentDirtyTier>,
    ) -> ProcessEventResult {
        use azul_layout::overlay::ContentDirtyTier;
        let Some(tier) = tier else {
            return ProcessEventResult::DoNothing;
        };
        match tier {
            ContentDirtyTier::RebuildDisplayList => self.mark_display_list_dirty(),
            ContentDirtyTier::Paint => self.get_common_mut().content_repaint_pending = true,
            ContentDirtyTier::Unchanged
            | ContentDirtyTier::PaintHidden
            | ContentDirtyTier::Relayout => {}
        }
        tier.to_process_event_result()
    }

    /// Check and clear the display_list_dirty flag
    fn take_display_list_dirty(&mut self) -> bool;

    /// Schedules a relayout on the existing `StyledDom` without rebuilding the DOM (also raises
    /// the latched frame signal via [`CommonWindowState::request_relayout_only`]).
    fn request_relayout_only(&mut self) {
        self.get_common_mut().request_relayout_only();
    }

    /// Consume the relayout-only request.
    #[must_use]
    fn take_relayout_only(&mut self) -> bool {
        self.get_common_mut().take_relayout_only()
    }

    // Callback Invocation Preparation

    /// Returns disjoint field borrows needed by `invoke_single_callback`.
    fn prepare_callback_invocation(&mut self) -> InvokeSingleCallbackBorrows<'_>;

    // Required: Timer Management (Platform-Specific)

    /// Starts a platform timer for `timer_id` (Win32 `SetTimer`, macOS `NSTimer`, X11 timer
    /// manager, Wayland `timerfd`); on expiration, backends tick timers and process events.
    fn start_timer(&mut self, timer_id: usize, timer: azul_layout::timer::Timer);

    /// Stops the platform timer for `timer_id`.
    fn stop_timer(&mut self, timer_id: usize);

    // Required: Thread Management (Platform-Specific)

    /// Starts the ~16 ms thread-polling timer (reserved ID `0xFFFF` on Win32).
    fn start_thread_poll_timer(&mut self);

    /// Stops the thread-polling timer when no active threads require polling.
    fn stop_thread_poll_timer(&mut self);

    /// Returns `true` if active threads require frame-level polling (`LayoutWindow::thread_poll_needed`).
    fn thread_poll_needed(&self) -> bool {
        self.get_layout_window()
            .is_some_and(azul_layout::window::LayoutWindow::thread_poll_needed)
    }

    /// Starts or stops the thread poll timer on transitions relative to `was_needed`.
    fn sync_thread_poll_timer(&mut self, was_needed: bool) {
        let needed = self.thread_poll_needed();
        if needed && !was_needed {
            self.start_thread_poll_timer();
        } else if !needed && was_needed {
            self.stop_thread_poll_timer();
        }
    }

    /// Adds `threads` to `layout_window.threads` for completion polling.
    fn add_threads(
        &mut self,
        threads: BTreeMap<azul_core::task::ThreadId, azul_layout::thread::Thread>,
    );

    /// Removes finished or canceled threads matching `thread_ids` from the pool.
    fn remove_threads(
        &mut self,
        thread_ids: &std::collections::BTreeSet<azul_core::task::ThreadId>,
    );

    // Required: Window Creation (Platform-Specific)

    /// Queues `WindowCreateOptions` on `pending_window_creates` for the event loop to instantiate.
    fn queue_window_create(&mut self, options: azul_layout::window_state::WindowCreateOptions);

    /// Returns this window's key in the backend window registry (derived from `RawWindowHandle`;
    /// returns `0` on headless).
    fn registry_window_id(&self) -> u64 {
        use azul_core::window::RawWindowHandle;
        match self.get_raw_window_handle() {
            RawWindowHandle::MacOS(h) => h.ns_window as usize as u64,
            RawWindowHandle::Windows(h) => h.hwnd as usize as u64,
            RawWindowHandle::Xlib(h) => h.window,
            RawWindowHandle::Wayland(h) => h.surface as usize as u64,
            _ => 0,
        }
    }

    /// Requests layout regeneration and redraw on every other open window (e.g., for
    /// `Update::RefreshDomAllWindows` or parent-popup synchronization).
    fn request_regeneration_all_windows(&mut self) {}

    /// Resets incremental caches on this window and asks all windows to rebuild for an app
    /// theme or live-rice change (`AZ_RICING=watch`).
    fn rebuild_all_windows_for_app_theme(&mut self) -> ProcessEventResult {
        self.request_regeneration_all_windows();
        if let Some(lw) = self.get_layout_window_mut() {
            lw.layout_cache.reset_incremental();
        }
        self.request_regeneration(azul_core::callbacks::RelayoutReason::ThemeChange);
        ProcessEventResult::ShouldRegenerateDomCurrentWindow
    }

    /// Sets whether mouse events pass through this window (used for drag proxies; macOS
    /// `setIgnoresMouseEvents:`).
    fn set_window_mouse_transparent(&mut self, _transparent: bool) {}

    /// Returns `true` if the backend routes keys directly to focus-taking popups (macOS/Win32
    /// active windows, Wayland `active_popup`). Non-focus-taking list popups always route
    /// navigation keys through the parent via [`Self::forward_keys_to_popup`].
    fn popups_route_keys_natively(&self) -> bool {
        false
    }

    /// Runs the event pass for popups that received forwarded keys from this window (where the
    /// backend can reach them directly rather than waiting for the popup's next pass).
    fn deliver_forwarded_keys(&mut self) {}

    /// Dismisses any fallback window-based menus opened by this window and returns whether
    /// any were open (native menus and X11/Wayland grabs dismiss themselves).
    fn dismiss_menu_windows(&mut self) -> bool {
        false
    }

    /// `<transient-window>`, parent side: after a layout pass, turn the
    /// engine's popup diff into child windows / mailbox writes, and act on
    /// popups that dismissed themselves. See `common::transient`.
    fn sync_transient_windows(&mut self) {
        let parent_id = self.registry_window_id();
        let parent_state = self.get_current_window_state().clone();
        let mapping = self.window_to_screen();
        let focus_trace = self.focus_trace();
        let Some(lw) = self.get_layout_window_mut() else {
            return;
        };
        // What the next layout pass measures its popups' room against.
        lw.screen_mapping = mapping;
        let outcome =
            super::transient::sync_parent(parent_id, &parent_state, lw, mapping, focus_trace);
        for options in outcome.create {
            self.queue_window_create(options);
        }
        if outcome.wake_all {
            self.request_regeneration_all_windows();
        }
        // A callback in one of the popups closed "the window": this one.
        if outcome.close_owner {
            self.request_close_by_app();
        }
        // ... or started a thread: this window's.
        for (thread_id, thread) in outcome.threads {
            let _ = self.apply_user_change(&azul_layout::callbacks::CallbackChange::AddThread {
                thread_id,
                thread,
                owner: None,
            });
        }
    }

    /// A window with one surface shows its popups inside itself: a popup you work in (a dialog,
    /// a picker) takes the keyboard when it appears, as the popup window did in its own window
    /// ([`LayoutWindow::overlay_autofocus_target`]). Run after the pass that laid the overlay out.
    fn autofocus_overlays(&mut self) {
        let Some(target) = self
            .get_layout_window_mut()
            .and_then(LayoutWindow::overlay_autofocus_target)
        else {
            return;
        };
        let (old_focus, visible) = self
            .get_layout_window()
            .map(|lw| {
                (
                    lw.focus_manager.get_focused_node().copied(),
                    lw.focus_manager.focus_is_visible,
                )
            })
            .unwrap_or((None, false));
        let result = self.apply_system_change(&SystemChange::SetFocus {
            new_focus: Some(target),
            old_focus,
            visible,
        });
        if !matches!(result, ProcessEventResult::DoNothing) {
            self.mark_display_list_dirty();
        }
    }

    /// Does this window have ONE surface - a phone, or a desktop window put on a phone display
    /// (`WindowFlags::display_preset`)? Then it cannot open another window: its popups and dialogs
    /// are shown inside it, over the page ([`LayoutWindow::overlay_bounds`]), so are its menus
    /// ([`LayoutWindow::open_menu_overlay`]), and a second window of the app is a view pushed over
    /// it that fills the surface.
    fn has_one_surface(&self) -> bool {
        let state = self.get_current_window_state();
        self.get_layout_window()
            .is_some_and(|lw| lw.effective_presentation(state).is_one_surface())
    }

    /// Opens `menu` inside this window if it has one surface ([`Self::has_one_surface`]):
    /// it hangs from `anchor` (the control's rect), or from `at` when it was opened at a point. The
    /// menu is part of the page the next regeneration builds, so one is asked for. Returns whether
    /// the window took the menu; `false` leaves it to the shell.
    fn open_menu_inside_window(
        &mut self,
        menu: &azul_core::menu::Menu,
        at: LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) -> bool {
        if !self.has_one_surface() {
            return false;
        }
        let window = self.get_current_window_state().size.dimensions;
        let anchor = anchor.unwrap_or_else(|| {
            azul_core::geom::LogicalRect::new(at, azul_core::geom::LogicalSize::zero())
        });
        if let Some(lw) = self.get_layout_window_mut() {
            lw.open_menu_overlay(menu, anchor, window);
        }
        self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        true
    }

    /// A window that shows its menus inside itself shows the context menu of the node under the
    /// pointer there: the secondary press (the `ContextMenu` request the engine makes of a right
    /// release, the menu key and the accessibility action) and the long press of a finger ask for
    /// it. `None`: nothing was asked, or the shell shows menus its own way.
    fn open_context_menu_overlay(
        &mut self,
        events: &[azul_core::events::SyntheticEvent],
    ) -> Option<ProcessEventResult> {
        use azul_core::events::EventType;

        if !events
            .iter()
            .any(|e| matches!(e.event_type, EventType::ContextMenu | EventType::LongPress))
            || !self.has_one_surface()
        {
            return None;
        }
        let at = self
            .get_current_window_state()
            .mouse_state
            .cursor_position
            .get_position()?;
        let (_owner, menu) = self.get_layout_window()?.context_menu_under_pointer()?;
        self.open_menu_inside_window(&menu, at, None)
            .then_some(ProcessEventResult::ShouldRegenerateDomCurrentWindow)
    }

    /// Closes transient popups owned by this window when it closes (idempotent).
    fn close_transient_windows(&mut self) {
        let Some(lw) = self.get_layout_window_mut() else {
            return;
        };
        if super::transient::close_parent(lw) {
            self.request_regeneration_all_windows();
        }
    }

    /// Notifies backends whose run loops may remain parked that a close was requested asynchronously.
    fn close_owed(&mut self) {}

    /// Initiates an app-requested close (`CallbackInfo::close_window`), deferring the close
    /// protocol (`confirm_app_close`) until after the current frame so `CloseRequested` callbacks can veto.
    fn request_close_by_app(&mut self) {
        if !self.get_current_window_state().flags.close_requested {
            self.get_common_mut().close_unconfirmed = true;
        }
        self.get_common_mut()
            .update_window_state(WindowStateSource::App, |ws| {
                ws.flags.close_requested = true;
            });
        // Sync previous_window_state with the raised flag so the next snapshot does not
        // report it as an unconsumed delta before confirm_app_close lowers and re-raises it.
        if let Some(mut previous) = self.get_previous_window_state().clone() {
            previous.flags.close_requested = true;
            self.set_previous_window_state(previous);
        }
        self.close_owed();
    }

    /// Applies the window hit/alpha shape `rects` (in physical pixels) after a CPU present
    /// when `WindowFlags::shape_from_alpha` is set (no-op on macOS, which hit-tests alpha directly).
    fn apply_window_shape(&mut self, _rects: &[azul_layout::cpurender::ShapeRect]) {}

    /// Start the OS's own eyedropper for `request_id` (macOS: the system
    /// sampler). `true` if one started - the answer arrives through the app's `channel`
    /// (`EyedropperChannel::push_result`). The default has none.
    fn start_native_eyedropper(
        &mut self,
        _request_id: u64,
        _channel: &azul_layout::managers::eyedropper::EyedropperChannel,
    ) -> bool {
        false
    }

    /// Captures the screen for the eyedropper loupe window, or returns `None` if unavailable/declined.
    fn capture_screen_for_eyedropper(&mut self) -> Option<crate::desktop::eyedropper::Screenshot> {
        None
    }

    /// Services queued `pick_screen_color` requests via the native sampler or fullscreen loupe,
    /// reporting cancellation if neither is available.
    fn dispatch_eyedropper_requests(&mut self) {
        // The app's channel: the picks its windows queued, and where the answers are parked.
        let Some(channel) = self
            .get_layout_window()
            .map(|lw| lw.app_services.eyedropper.clone())
        else {
            return;
        };
        for req in channel.drain_requests() {
            if self.start_native_eyedropper(req.request_id, &channel) {
                continue;
            }
            let dpi = self.get_current_window_state().size.dpi;
            match self.capture_screen_for_eyedropper().and_then(|shot| {
                crate::desktop::eyedropper::loupe_window(shot, req.request_id, dpi, &channel)
            }) {
                Some(options) => {
                    log_debug!(
                        super::debug_server::LogCategory::Window,
                        "[eyedropper] opening the loupe window for request {}",
                        req.request_id
                    );
                    self.queue_window_create(options);
                }
                None => crate::desktop::eyedropper::finish(&channel, req.request_id, None),
            }
        }
    }

    /// Returns whether applying `position` via `sync_window_state` moves the window (`false`
    /// for Wayland popups lacking `xdg_popup.reposition`, where tear-off drags track the pointer directly).
    fn window_follows_position_changes(&self) -> bool {
        true
    }

    /// `<transient-window>`, popup side: close if the parent said so; move
    /// and resize to the placement the parent last wrote (the anchor moved,
    /// the content re-measured) - a torn-off toplevel only resizes.
    fn poll_transient_mailbox(&mut self) {
        use super::transient::{poll_popup, proxy_is_following, PopupAction};
        // A drag proxy (a torn panel the parent is dragging) must let the mouse
        // through to the parent that owns the gesture; a settled window takes
        // its own clicks again.
        let following = proxy_is_following(self.get_current_window_state());
        self.set_window_mouse_transparent(following);
        match poll_popup(self.get_current_window_state()) {
            // A popup that closes already (it dismissed itself, which is what
            // closed it in its parent) is not asked to close a second time.
            PopupAction::Close if self.get_current_window_state().flags.close_requested => {}
            PopupAction::Close => {
                self.blur_focus_before_close();
                let _ = self.request_window_close("transient.closed_by_parent");
            }
            PopupAction::Place { position, size } => {
                self.get_common_mut()
                    .update_window_state(WindowStateSource::App, |ws| {
                        if let Some(p) = position {
                            ws.position = p;
                        }
                        ws.size.dimensions = size;
                    });
                self.sync_window_state();
            }
            PopupAction::Nothing => {}
        }
    }

    /// Dispatches `Blur` and `FocusOut` to a closing popup's focused node so inputs commit on
    /// close, and refreshes all windows if a callback requests a DOM update.
    fn blur_focus_before_close(&mut self) {
        use azul_core::{
            callbacks::Update,
            events::{EventData, EventSource, EventType, SyntheticEvent},
        };

        let Some(focused) = self
            .get_layout_window()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied())
        else {
            return;
        };
        if let Some(lw) = self.get_layout_window_mut() {
            lw.focus_manager
                .set_focused_node_with_visibility(None, false);
        }
        let now = azul_core::task::Instant::now();
        let events = [
            SyntheticEvent::new(
                EventType::Blur,
                EventSource::User,
                focused,
                now.clone(),
                EventData::None,
            ),
            SyntheticEvent::new(
                EventType::FocusOut,
                EventSource::User,
                focused,
                now,
                EventData::None,
            ),
        ];
        let (_, update, _, _) = self.dispatch_events_propagated(&events);
        focus_trace!(
            self.focus_trace(),
            "closing popup blurred {focused:?} (callback update {update:?})"
        );
        if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
            self.request_regeneration_all_windows();
        }
    }

    /// Returns this window's native webview backend, creating it on first use (`None` if unsupported).
    fn webview_backend(&mut self) -> Option<&mut dyn super::webview::WebViewBackend> {
        None
    }

    /// Pumps pending webview placements, operations, and callbacks via [`super::webview::pump`].
    fn pump_webviews(&mut self) -> ProcessEventResult {
        super::webview::pump(self)
    }

    /// Routes a pointer event from a compositing shell (Linux) to the `<webview>` page at `at`;
    /// returns whether a page handled it.
    fn route_webview_pointer(
        &mut self,
        at: LogicalPosition,
        event: azul_layout::managers::webview::WebViewPointer,
    ) -> bool {
        let routed = self
            .get_layout_window_mut()
            .is_some_and(|lw| lw.route_webview_pointer(at, event));
        if routed {
            let _ = super::webview::sync(self);
        }
        routed
    }

    /// Routes a native key event to the focused `<webview>` page; returns `true` if the page
    /// consumed it and the window should skip its own key handling.
    fn route_webview_key(&mut self, native_key: u32, native_scan: u32, pressed: bool) -> bool {
        let modifiers = self.get_current_window_state().keyboard_state.modifiers;
        let routed = self.get_layout_window_mut().is_some_and(|lw| {
            lw.route_webview_key(native_key, native_scan, pressed, modifiers)
        });
        if routed {
            let _ = super::webview::sync(self);
        }
        routed
    }

    /// `<transient-window>`, both sides, on every input transition:
    /// - a popup dismisses itself on Escape / focus loss (per its policy),
    /// - a parent dismisses its `outside`-dismissable popups on a fresh press.
    fn process_transient_dismissal(&mut self) {
        use super::transient::{dismiss_outside_on_press, popup_dismiss_cause, post_dismissed};
        let Some(previous) = self.get_previous_window_state().clone() else {
            return;
        };
        let current = self.get_current_window_state().clone();

        // Swallow the matching release of a press that dismissed this window's menus.
        if self.get_common_mut().menu_release_owed
            && super::transient::fresh_release(&previous, &current)
        {
            self.get_common_mut().menu_release_owed = false;
            self.discard_input_delta("menu.outside_release");
            return;
        }

        // A pick the app runs keeps its popups open (the loupe takes the focus).
        let pick_in_flight = self
            .get_layout_window()
            .is_some_and(|lw| lw.app_services.eyedropper.in_flight_anywhere());
        if let Some(cause) = popup_dismiss_cause(&previous, &current, pick_in_flight) {
            // Fallback window-based menus have no parent mailbox; close directly so the owner tears down the chain.
            let is_window_menu = super::transient::mailbox_of(&current).is_none()
                && current.flags.window_type == azul_core::window::WindowType::Menu;
            if post_dismissed(&current) || is_window_menu {
                log_debug!(
                    super::debug_server::LogCategory::Window,
                    "[transient] popup dismissing itself: {cause:?}"
                );
                // Swallow the dismissing Escape/deactivation delta on the popup so request_window_close
                // does not trigger AZ_VALIDATE; the parent keeps its own window state.
                self.discard_input_delta("transient.dismissed");
                // Escape closes rather than cancels so focused edits commit before close.
                self.blur_focus_before_close();
                let _ = self.request_window_close("transient.dismissed");
                self.request_regeneration_all_windows();
            }
            return;
        }
        // The window is closing for a reason of its own (a torn-off
        // toplevel's close button): the parent's node closes with it.
        if super::transient::post_dismissed_on_close(&previous, &current) {
            log_debug!(
                super::debug_server::LogCategory::Window,
                "[transient] closing window reports itself dismissed"
            );
            self.request_regeneration_all_windows();
            return;
        }

        // Dismiss fallback menus on outside press or Escape, and keep modal-dialog parents inert
        // (swallowing the press and its matching release).
        let modal_dialog_open = self.get_layout_window().is_some_and(|lw| {
            lw.transient_windows.open_windows().iter().any(|w| {
                w.placement.anchor == azul_core::transient::TransientAnchor::Dialog
                    && w.torn.is_none()
                    && !w.has_no_surface()
            })
        });
        if modal_dialog_open && super::transient::fresh_press(&previous, &current) {
            self.discard_input_delta("transient.modal_dialog_parent_press");
            self.get_common_mut().menu_release_owed = true;
            return;
        }

        let menu_press = super::transient::fresh_press(&previous, &current);
        let menu_escape = super::transient::fresh_escape(&previous, &current);
        if (menu_press || menu_escape) && self.dismiss_menu_windows() {
            log_debug!(
                super::debug_server::LogCategory::Window,
                "[menu] the owner dismissed its menu windows (press={menu_press} \
                 escape={menu_escape})"
            );
            if menu_press {
                self.discard_input_delta("menu.outside_press");
                self.get_common_mut().menu_release_owed = true;
            } else {
                self.consume_keyboard_delta("menu.escape_dismissed");
            }
            self.request_regeneration_all_windows();
            return;
        }

        let (by_press, by_escape, by_deactivation) = match self.get_layout_window_mut() {
            Some(lw) => (
                dismiss_outside_on_press(&previous, &current, lw)
                    | super::transient::dismiss_overlays_on_press(&previous, &current, lw),
                super::transient::dismiss_on_escape(&previous, &current, lw)
                    | super::transient::dismiss_overlay_on_escape(&previous, &current, lw),
                super::transient::dismiss_list_popups_on_deactivation(&previous, &current, lw),
            ),
            None => (false, false, false),
        };
        if by_escape {
            // Consume the Escape key delta on the parent so it does not also trigger ClearFocus.
            self.consume_keyboard_delta("transient.escape_dismissed");
        }
        let dismissed_any = by_press || by_escape || by_deactivation;
        if dismissed_any {
            log_debug!(
                super::debug_server::LogCategory::Window,
                "[transient] the parent dismissed its popups (press={by_press} escape={by_escape} \
                 deactivation={by_deactivation})"
            );
            // The Dismissed lifecycle event is queued; a regeneration drains it.
            self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            self.request_regeneration_all_windows();
        }
    }

    /// Forwards keyboard transitions from a parent window to an open popup mailbox: all keys
    /// for focus-taking popups (unless `popups_route_keys_natively()` is true), and list
    /// navigation keys for combobox list popups ([`super::transient::parent_key_route`]).
    fn forward_keys_to_popup(&mut self) -> bool {
        use azul_layout::managers::text_input::TextInputSource;

        use super::transient::ParentKeyRoute;

        let (keyboard, previous_key) = {
            let current = self.get_current_window_state();
            match self.get_previous_window_state() {
                Some(previous) if previous.keyboard_state != current.keyboard_state => (
                    current.keyboard_state.clone(),
                    previous.keyboard_state.current_virtual_keycode,
                ),
                _ => return false,
            }
        };
        // Focus-taking popups consume every key; list popups leave focus on the invoker and
        // take only list navigation keys.
        let (owner, list) = {
            let Some(lw) = self.get_layout_window() else {
                return false;
            };
            (
                super::transient::keyboard_owner_mailbox(lw),
                super::transient::list_popup_mailbox(lw),
            )
        };
        let key = keyboard
            .current_virtual_keycode
            .into_option()
            .or_else(|| previous_key.into_option());
        let route = super::transient::parent_key_route(
            owner.is_some(),
            list.is_some(),
            self.popups_route_keys_natively(),
            key,
        );
        let (mailbox, whole_keyboard) = match (route, owner, list) {
            (ParentKeyRoute::KeyboardOwner, Some(m), _) => (m, true),
            (ParentKeyRoute::ListPopup, _, Some(m)) => (m, false),
            _ => return false,
        };
        // Transfer pending keyboard text from the parent's focused node to the popup's mailbox.
        let text = self.get_layout_window_mut().filter(|_| whole_keyboard).and_then(|lw| {
            let mut typed = String::new();
            lw.text_input_manager.pending_changesets.retain_mut(|q| {
                let from_this_key = q.source == TextInputSource::Keyboard
                    && q.seat_id == azul_core::window::PRIMARY_POINTER_SEAT;
                if from_this_key {
                    typed.push_str(q.edit.inserted_text.as_str());
                }
                !from_this_key
            });
            (!typed.is_empty()).then_some(typed)
        });
        let key = keyboard.current_virtual_keycode.into_option();
        let taken = super::transient::forward_key(
            &mailbox,
            super::transient::ForwardedKey {
                keyboard,
                previous_key,
                text,
            },
        );
        focus_trace!(
            self.focus_trace(),
            "key {key:?} reached window {} while a popup holds the keyboard: forwarded={taken}",
            self.registry_window_id()
        );
        if !taken {
            return false;
        }
        self.consume_keyboard_delta("transient.key_forwarded");
        self.deliver_forwarded_keys();
        true
    }

    // Required: Menu Display (Platform-Specific)

    /// Displays a menu at `position` (native menu or fallback DOM window per `use_native_context_menus`);
    /// `anchor` gives the trigger node's logical rect in parent coordinates for minimum width and flipping.
    fn show_menu_from_callback(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    );

    // Required: Tooltip Display (Platform-Specific)

    /// Displays a tooltip with `text` anchored to `anchor` (wrapped at `TOOLTIP_MAX_WIDTH` and
    /// positioned via `FloatingPlacement::tooltip(anchor)` or Wayland's compositor positioner).
    fn show_tooltip_from_callback(&mut self, text: &str, anchor: azul_core::geom::LogicalRect);

    /// Hides any currently displayed tooltip.
    fn hide_tooltip_from_callback(&mut self);

    /// Returns this window's content-area origin and scale in screen units for placing floating
    /// popups, or `None` on backends without screen coordinates (Wayland, headless, mobile).
    fn window_to_screen(&self) -> Option<azul_layout::placement::WindowToScreen> {
        None
    }

    /// Ends the active gesture session and hands the title-bar drag to the window manager
    /// (required because the WM grab swallows the matching `ButtonRelease`).
    fn hand_drag_to_window_manager(&mut self) {
        if let Some(lw) = self.get_layout_window_mut() {
            lw.gesture_drag_manager.end_current_session();
        }
        self.handle_begin_interactive_move();
    }

    /// Starts a native WM-managed interactive window move (required trait method with no default).
    fn handle_begin_interactive_move(&mut self);

    /// Releases pointer lock on focus loss through `handle_set_pointer_lock(false)` so backends
    /// balance OS state (e.g., Win32 `ShowCursor` counter, macOS cursor association, X11 grab,
    /// Wayland constraint destruction) without silently re-locking on focus return.
    fn release_pointer_lock_on_focus_loss(&mut self) {
        if !self.get_current_window_state().mouse_state.is_cursor_locked {
            return;
        }
        let _ = self.handle_set_pointer_lock(false);
        self.get_common_mut()
            .update_window_state(WindowStateSource::Os, |s| {
                s.mouse_state.is_cursor_locked = false;
            });
    }

    /// Confines and hides (or releases) the pointer, returning whether the lock is actually held
    /// (`RawMouseMotion` is gated on the returned state; default returns `false`).
    fn handle_set_pointer_lock(&mut self, _locked: bool) -> bool {
        // Default implementation holds no pointer lock.
        false
    }

    /// Synchronize the platform window properties (title, size, position, etc.)
    /// with `current_window_state`. Called after callbacks have potentially
    /// modified window state via `ModifyWindowState`.
    fn sync_window_state(&mut self);

    // Provided: Exhaustive Callback Change Processing (Cross-Platform)

    /// Routes C-API `DeleteBackward` / `DeleteForward` changes through `delete_selection` so
    /// range selections, undo history, and caret blink behave identically to keyboard deletes.
    fn apply_capi_delete(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        forward: bool,
    ) -> ProcessEventResult {
        let target = azul_core::dom::DomNodeId {
            dom: dom_id,
            node: NodeHierarchyItemId::from_crate_internal(Some(node_id)),
        };
        let now = azul_core::task::Instant::now();
        let Some(lw) = self.get_layout_window_mut() else {
            return ProcessEventResult::DoNothing;
        };
        if lw.delete_selection(target, forward).is_none() {
            return ProcessEventResult::DoNothing;
        }
        // Editing keeps the caret solid while it happens, same as typing.
        lw.text_edit_manager.blink.reset_blink_on_input(now);
        ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
    }

    /// Applies a single user-initiated [`CallbackChange`] via an exhaustive match.
    fn apply_user_change(
        &mut self,
        change: &azul_layout::callbacks::CallbackChange,
    ) -> ProcessEventResult {
        use azul_core::callbacks::Update;
        use azul_layout::callbacks::CallbackChange;

        match change {
            CallbackChange::SetAnimationMomentum {
                node,
                velocity_x,
                velocity_y,
            } => {
                if let Some(n) = node.node.into_crate_internal() {
                    if let Some(layout_window) = self.get_layout_window_mut() {
                        layout_window.apply_animation_momentum(n, *velocity_x, *velocity_y);
                    }
                }
                return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
            }

            CallbackChange::TickAnimations { dt_micros, steps } => {
                let dt = *dt_micros as f32 / 1_000_000.0;
                if let Some(layout_window) = self.get_layout_window_mut() {
                    for _ in 0..(*steps).max(1) {
                        // `tick_animations`, NOT `tick_animations_now`:
                        // bypassing the wall clock is the entire purpose.
                        layout_window.tick_animations(dt);
                    }
                }
                // Sample keyframe tracks once per tick (guarded against duplicate invocation).
                let track_changes = {
                    let borrows = self.prepare_callback_invocation();
                    let system_callbacks = ExternalSystemCallbacks::rust_internal();
                    let frame_start = (system_callbacks.get_system_time_fn.cb)();
                    borrows.layout_window.run_track_frames(
                        dt,
                        frame_start,
                        &borrows.window_handle,
                        borrows.gl_context_ptr,
                        borrows.system_style.clone(),
                        &system_callbacks,
                        borrows.previous_window_state,
                        borrows.current_window_state,
                        borrows.renderer_resources,
                    )
                };
                let mut extra = ProcessEventResult::DoNothing;
                for change in &track_changes {
                    extra = extra.max(self.apply_user_change(change));
                }
                // Settled steps still owe one final frame to render the identity transform.
                return extra.max(self.take_animation_frame_work());
            }

            // Not executed on the desktop shell (`E2eSession` is unreachable here); StopE2eJson is a documented no-op.
            CallbackChange::StopE2eJson { .. } => ProcessEventResult::DoNothing,

            CallbackChange::ExecuteE2eJson { .. } => {
                // eprintln, not the e2e logger: `azul_layout::e2e` is itself
                // behind `e2e-server`, so the message would vanish in exactly
                // the builds most likely to hit this.
                eprintln!(
                    "[azul] execute_e2e_json: NOT IMPLEMENTED on the desktop shell — the script \
                     was DROPPED. The E2eSession continuation slot is not reachable from \
                     apply_user_change yet. Both Async (queue + driver timer) and Sync (block the \
                     caller) are still to be wired."
                );
                ProcessEventResult::DoNothing
            }

            // === Window State ===
            CallbackChange::ModifyWindowState { state } => {
                let mut old_state = self.get_current_window_state().clone();
                // Raising `close_requested` (e.g., from a CSD close button) schedules close confirmation.
                if state.flags.close_requested && !old_state.flags.close_requested {
                    self.get_common_mut().close_unconfirmed = true;
                    self.close_owed();
                }

                // Route scripted pointer transitions through the scrollbar press router first and fold
                // scrollbar-consumed changes into `old_state` so they do not also fire document events.
                let pointer_to_scrollbar = old_state.mouse_state != state.mouse_state
                    && self.route_pointer_transition(&mut old_state.mouse_state, &state.mouse_state);

                let mouse_state_changed = old_state.mouse_state != state.mouse_state;
                // For the gesture sessions below (`record_scripted_pointer_sample`).
                let pointer_was_down = old_state.mouse_state.left_down
                    || old_state.mouse_state.right_down
                    || old_state.mouse_state.middle_down;

                // Resolve pushed light/dark mode against `AZ_MODE` and app mode via `resolve_window_mode`.
                let theme = azul_layout::window::resolve_window_mode(
                    self.get_common_mut().app_mode(),
                    state.mode,
                );
                let theme_changed = old_state.mode != theme;
                // Propagate non-primary seat diffs just like primary mouse state.
                let seats_changed = old_state.pointer_seats != state.pointer_seats;
                let keyboard_state_changed = old_state.keyboard_state != state.keyboard_state
                    || old_state.keyboard_seats != state.keyboard_seats;
                // Detect window-level transitions (focus, position, size) via the standard diff pass.
                let focus_changed = old_state.window_focused != state.window_focused
                    || old_state.flags.has_focus != state.flags.has_focus;
                let position_changed = old_state.position != state.position;
                let size_changed = old_state.size.dimensions != state.size.dimensions;
                // Copy pre-change dimensions before `old_state` is moved into `set_previous_window_state`.
                let old_dims = old_state.size.dimensions;
                let dpi_changed = old_state.size.dpi != state.size.dpi;
                // Include touch state transitions in the state-diff gate.
                let touch_state_changed = old_state.touch_state != state.touch_state;
                
                let anything_changed = mouse_state_changed
                    || seats_changed
                    || keyboard_state_changed
                    || focus_changed
                    || position_changed
                    || size_changed
                    || dpi_changed
                    || touch_state_changed;

                // Save baseline before modifying state (also advance if scrollbar consumed the transition).
                if anything_changed || pointer_to_scrollbar {
                    self.set_previous_window_state(old_state);
                }

                // Apply state changes
                self.get_common_mut()
                    .update_window_state(WindowStateSource::App, |current| {
                        current.title = state.title.clone();
                        current.size = state.size;
                        current.position = state.position;
                        current.flags = state.flags;
                        current.background_color = state.background_color;
                        current.mouse_state = state.mouse_state;
                        current.pointer_seats = state.pointer_seats.clone();
                        current.keyboard_state = state.keyboard_state.clone();
                        current.keyboard_seats = state.keyboard_seats.clone();
                        current.touch_state = state.touch_state.clone();
                        current.window_focused = state.window_focused;
                        current.mode = theme;
                                            });
                // The pushed state carries the background the app read; when
                // its mode derived it, it moves with the pushed mode (a
                // background the app set in this push stays its own).
                if theme_changed {
                    let common = self.get_common_mut();
                    let held = Arc::clone(&common.system_style);
                    common.move_mode_background(&held);
                }

                if state.flags.close_requested {
                    return ProcessEventResult::DoNothing;
                }

                let mut result = ProcessEventResult::ShouldReRenderCurrentWindow;

                // Size or DPI changes invalidate rasterized pixels and require layout.

                if size_changed || dpi_changed {
                    // Notify the platform surface for app-initiated resizes (compositor resizes handle this at configure).
                    let (w, h) = (
                        state.size.dimensions.width as i32,
                        state.size.dimensions.height as i32,
                    );
                    crate::log_debug!(
                        crate::desktop::shell2::common::debug_server::LogCategory::Window,
                        "[resize] APP-initiated {}x{} (size_changed={} dpi_changed={}) — calling \
                         resize_platform_surface + regenerate",
                        w,
                        h,
                        size_changed,
                        dpi_changed
                    );
                    if w > 0 && h > 0 {
                        let _span = crate::log_span!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "resize_platform_surface",
                        );
                        self.resize_platform_surface(w, h);
                    } else {
                        // Log non-positive resize dimensions that the platform surface cannot represent.
                        crate::log_warn!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[resize] REFUSED a {w}x{h} platform resize — the engine will still \
                             relayout, so the surface and the layout are now out of step"
                        );
                    }
                    if dpi_changed {
                        // DPI changes rescale rasterized pixels and alter text metrics; skip the resize fast path.
                        self.request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
                    } else {
                        // Follow the resize policy via `request_regeneration_for_resize`.
                        let full = self
                            .get_common_mut()
                            .request_regeneration_for_resize(old_dims, state.size.dimensions);
                        crate::log_debug!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[resize] APP-initiated path chose {} ({}x{} -> {}x{})",
                            if full {
                                "FULL regeneration (boundary crossed)"
                            } else {
                                "fast relayout (no boundary crossed)"
                            },
                            old_dims.width,
                            old_dims.height,
                            state.size.dimensions.width,
                            state.size.dimensions.height,
                        );
                    }
                }

                // The ROOT stands on the insets it was last laid out for: the simulated device
                // (`WindowFlags::display_preset`) and a window that starts or stops drawing under the bars
                // (`extend_into_safe_area`) move them with no change of size, and the layout pass that puts the root
                // where they leave it is owed - what the shells ask for when the system's insets arrive. (A flag alone
                // carried no pass: the root stayed where the last one had left it until something else asked for one.)
                let insets_moved = self
                    .get_layout_window()
                    .is_some_and(|lw| lw.safe_area_moved_since_layout(self.get_current_window_state()));
                if insets_moved {
                    self.request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
                }

                // App-initiated theme mode change: run the same restyle/rebuild decision as an OS mode switch.
                if theme_changed {
                    result = result.max(self.mode_change_tier());
                }
                // Mouse state changed → update hit test before the event pass
                if mouse_state_changed {
                    let mouse_pos = self
                        .get_current_window_state()
                        .mouse_state
                        .cursor_position
                        .get_position();
                    if let Some(pos) = mouse_pos {
                        self.update_hit_test_at(pos);
                    }
                    // A press, move or release a scrollbar did not take is an
                    // input session's, as a device's is.
                    if !pointer_to_scrollbar {
                        self.record_scripted_pointer_sample(pointer_was_down);
                    }
                }
                // Each other seat hit-tests at ITS OWN cursor, into its own
                // hover history, so the event pass targets its press at the
                // node under that cursor and not under the primary's.
                if seats_changed {
                    for seat in state.pointer_seats.as_ref() {
                        if let Some(pos) = seat.state.cursor_position.get_position() {
                            self.update_seat_hit_test_at(seat.seat_id, pos);
                        }
                    }
                }

                // Run the state-diff pass once for all modified window and input fields.
                if anything_changed {
                    let nested = self.process_window_events(0);
                    result = result.max(nested);
                }

                result
            }

            CallbackChange::QueueWindowStateSequence { states } => {
                let mut result = ProcessEventResult::DoNothing;
                // A queued state sets the window's own fields (title, size, position, flags) only where it differs from the state before
                // it in the sequence. A callback that ran between two states (a click's handler that puts the window on a simulated phone
                // sets the display preset and the system bars) changed them on the window, and a later state built before it carries the
                // old values: it must not undo that.
                let mut before = {
                    let current = self.get_current_window_state();
                    (current.title.clone(), current.size, current.position, current.flags)
                };
                for queued_state in states {
                    let mut old_state = self.get_current_window_state().clone();
                    // Route each queued state through the scrollbar press router first.
                    let pointer_to_scrollbar = old_state.mouse_state != queued_state.mouse_state
                        && self.route_pointer_transition(
                            &mut old_state.mouse_state,
                            &queued_state.mouse_state,
                        );
                    // The gesture sessions below (`record_scripted_pointer_sample`).
                    let mouse_state_changed = old_state.mouse_state != queued_state.mouse_state;
                    let pointer_was_down = old_state.mouse_state.left_down
                        || old_state.mouse_state.right_down
                        || old_state.mouse_state.middle_down;
                    self.set_previous_window_state(old_state);

                    self.get_common_mut()
                        .update_window_state(WindowStateSource::App, |current| {
                            current.mouse_state = queued_state.mouse_state;
                            current.pointer_seats = queued_state.pointer_seats.clone();
                            current.keyboard_state = queued_state.keyboard_state.clone();
                            current.keyboard_seats = queued_state.keyboard_seats.clone();
                            if queued_state.title != before.0 {
                                current.title = queued_state.title.clone();
                            }
                            if queued_state.size != before.1 {
                                current.size = queued_state.size;
                            }
                            if queued_state.position != before.2 {
                                current.position = queued_state.position;
                            }
                            if queued_state.flags != before.3 {
                                current.flags = queued_state.flags;
                            }
                        });
                    before = (
                        queued_state.title.clone(),
                        queued_state.size,
                        queued_state.position,
                        queued_state.flags,
                    );

                    for seat in queued_state.pointer_seats.as_ref() {
                        if let Some(pos) = seat.state.cursor_position.get_position() {
                            self.update_seat_hit_test_at(seat.seat_id, pos);
                        }
                    }
                    // A pointer the scrollbar took is not over the content:
                    // no hover re-resolve for it, as on a physical thumb drag.
                    let mouse_pos = queued_state.mouse_state.cursor_position.get_position();
                    if let (Some(pos), false) = (mouse_pos, pointer_to_scrollbar) {
                        self.update_hit_test_at(pos);
                    } else if matches!(
                        queued_state.mouse_state.cursor_position,
                        azul_core::window::CursorPosition::OutOfWindow(_)
                    ) && !pointer_to_scrollbar
                    {
                        // The pointer left the window (a scripted tap ends so): nothing is under it, as the shells' leave
                        // handlers clear the hover chain.
                        if let Some(lw) = self.get_layout_window_mut() {
                            lw.hover_manager.push_hit_test(
                                azul_layout::managers::hover::InputPointId::Mouse,
                                azul_core::hit_test::FullHitTest::empty(None),
                            );
                        }
                    }
                    // As in `ModifyWindowState`: an input session's press /
                    // move / release, as a device's is.
                    if mouse_state_changed && !pointer_to_scrollbar {
                        self.record_scripted_pointer_sample(pointer_was_down);
                    }

                    let nested = self.process_window_events(0);
                    result = result.max(nested);
                    if pointer_to_scrollbar {
                        result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
                    }
                }
                result
            }

            CallbackChange::CreateNewWindow { options } => {
                // An owned window's owner is the window whose callback opened it.
                let creator = self.registry_window_id();
                self.queue_window_create(super::owned_window::with_owner(options, creator));
                ProcessEventResult::DoNothing
            }

            CallbackChange::CloseWindow => {
                // Forward close requests from a transient popup to its owner window (`SyncOutcome::close_owner`).
                if super::transient::post_close_owner(self.get_current_window_state()) {
                    self.request_regeneration_all_windows();
                } else {
                    self.request_close_by_app();
                }
                ProcessEventResult::DoNothing
            }

            // === Focus ===
            CallbackChange::SetSeatFocusTarget { seat_id, target } => {
                // Resolve target against the specified seat's current focus (no pre-layout deferral).
                use azul_layout::managers::focus_cursor::{resolve_focus_target, FocusResolution};
                let Some(lw) = self.get_layout_window_mut() else {
                    return ProcessEventResult::DoNothing;
                };
                let current = lw.focus_manager.focused_node_for(*seat_id);
                let out_of_scope = lw.focus_out_of_scope_doms();
                let new_focus = match resolve_focus_target(
                    target,
                    &lw.layout_results,
                    current,
                    &out_of_scope,
                ) {
                    Ok(FocusResolution::Resolved(n)) => Some(n),
                    Ok(FocusResolution::ClearRequested) => None,
                    // `resolve_focus_target` (not the `_or_defer` twin)
                    // never yields this; a seat exists only once input
                    // arrived, after the first layout.
                    Ok(FocusResolution::Deferred) => return ProcessEventResult::DoNothing,
                    Ok(FocusResolution::NotFound) => {
                        crate::log_debug!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[SetSeatFocusTarget] seat {} target matched nothing - keeping its \
                             focus: {:?}",
                            seat_id,
                            target
                        );
                        return ProcessEventResult::DoNothing;
                    }
                    Err(w) => {
                        crate::log_warn!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[SetSeatFocusTarget] seat {} resolution FAILED: {:?} (target {:?})",
                            seat_id,
                            w,
                            target
                        );
                        return ProcessEventResult::DoNothing;
                    }
                };
                if new_focus == current {
                    return ProcessEventResult::DoNothing;
                }
                lw.focus_manager.set_focused_node_for(*seat_id, new_focus);
                if let Some(n) = new_focus {
                    use azul_layout::managers::scroll_into_view::ScrollIntoViewOptions;
                    let now = azul_core::task::Instant::now();
                    lw.scroll_node_into_view(n, ScrollIntoViewOptions::nearest(), now);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::SetFocusTarget { target } => {
                // Resolve once, logging misses while preserving focus, and deferring pre-layout targets.
                use azul_layout::managers::focus_cursor::FocusResolution;

                let resolution = if let Some(lw) = self.get_layout_window_mut() {
                    {
                        let out_of_scope = lw.focus_out_of_scope_doms();
                        azul_layout::managers::focus_cursor::resolve_focus_target_or_defer(
                            &mut lw.focus_manager,
                            target,
                            &lw.layout_results,
                            &out_of_scope,
                        )
                    }
                } else {
                    return ProcessEventResult::DoNothing;
                };

                let new_focus = match resolution {
                    Ok(FocusResolution::Resolved(n)) => {
                        crate::log_debug!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[SetFocusTarget] resolved {:?} -> node {:?}",
                            target,
                            n
                        );
                        Some(n)
                    }
                    Ok(FocusResolution::ClearRequested) => {
                        crate::log_debug!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[SetFocusTarget] explicit NoFocus — clearing focus: {:?}",
                            target
                        );
                        None
                    }
                    // Unmatched target must not clear the existing focus or caret.
                    Ok(FocusResolution::NotFound) => {
                        crate::log_debug!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[SetFocusTarget] target matched nothing — keeping current focus: {:?}",
                            target
                        );
                        return ProcessEventResult::DoNothing;
                    }
                    Ok(FocusResolution::Deferred) => {
                        // Queue pre-layout focus target for `finalize_pending_focus_changes()`.
                        crate::log_debug!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[SetFocusTarget] focus target queued until first layout: {:?}",
                            target
                        );
                        return ProcessEventResult::DoNothing;
                    }
                    Err(w) => {
                        crate::log_warn!(
                            crate::desktop::shell2::common::debug_server::LogCategory::Window,
                            "[SetFocusTarget] resolution FAILED: {:?} (target {:?})",
                            w,
                            target
                        );
                        return ProcessEventResult::DoNothing;
                    }
                };

                // Capture `old_focus` so both ends are restyled (matching `SystemChange::SetFocus`).
                let old_focus = self
                    .get_layout_window()
                    .and_then(|lw| lw.focus_manager.get_focused_node().copied());

                if let Some(new_focus) = new_focus {
                    // Focus a specific node
                    let timer_action = if let Some(lw) = self.get_layout_window_mut() {
                        lw.focus_manager.set_focused_node(Some(new_focus));

                        use azul_layout::managers::scroll_into_view::ScrollIntoViewOptions;
                        let now = azul_core::task::Instant::now();
                        lw.scroll_node_into_view(new_focus, ScrollIntoViewOptions::nearest(), now);

                        let ws = lw.current_window_state.clone();
                        let action = lw.handle_focus_change_for_cursor_blink(Some(new_focus), &ws);
                        // Finalize pending contenteditable focus immediately so the caret and blink timer initialize.
                        lw.finalize_pending_focus_changes();
                        Some(action)
                    } else {
                        None
                    };

                    if let Some(action) = timer_action {
                        match action {
                            azul_layout::CursorBlinkTimerAction::Start(timer) => {
                                self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                            }
                            azul_layout::CursorBlinkTimerAction::Restart(timer) => {
                                self.stop_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id);
                                self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                            }
                            azul_layout::CursorBlinkTimerAction::Stop => {
                                self.stop_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id);
                            }
                            azul_layout::CursorBlinkTimerAction::NoChange => {}
                        }
                    }
                    let restyled = self
                        .get_layout_window_mut()
                        .map_or(ProcessEventResult::DoNothing, |lw| {
                            apply_focus_restyle(lw, old_focus, Some(new_focus))
                        });
                    restyled.max(ProcessEventResult::ShouldReRenderCurrentWindow)
                } else {
                    // Clear focus
                    let timer_action = if let Some(lw) = self.get_layout_window_mut() {
                        lw.focus_manager.set_focused_node(None);
                        let ws = lw.current_window_state.clone();
                        let action = lw.handle_focus_change_for_cursor_blink(None, &ws);
                        // Symmetric with the focus branch above (runner parity).
                        lw.finalize_pending_focus_changes();
                        Some(action)
                    } else {
                        None
                    };

                    if let Some(action) = timer_action {
                        match action {
                            azul_layout::CursorBlinkTimerAction::Start(_)
                            | azul_layout::CursorBlinkTimerAction::Restart(_) => {}
                            azul_layout::CursorBlinkTimerAction::Stop => {
                                self.stop_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id);
                            }
                            azul_layout::CursorBlinkTimerAction::NoChange => {}
                        }
                    }
                    // Restyle the node that lost focus.
                    let restyled = self
                        .get_layout_window_mut()
                        .map_or(ProcessEventResult::DoNothing, |lw| {
                            apply_focus_restyle(lw, old_focus, None)
                        });
                    restyled.max(ProcessEventResult::ShouldReRenderCurrentWindow)
                }
            }

            // === Propagation Control (consumed by dispatch loop, no-op here) ===
            CallbackChange::StopPropagation
            | CallbackChange::StopImmediatePropagation
            | CallbackChange::PreventDefault => ProcessEventResult::DoNothing,

            // === Debug Server Management ===
            #[cfg(feature = "debug-server")]
            CallbackChange::StartHttpServer { port } => {
                let component_map = std::sync::Arc::new(std::sync::Mutex::new(
                    azul_core::xml::ComponentMap::default(),
                ));
                let (_handle, rx) =
                    crate::desktop::shell2::common::debug_server::start_debug_server_with_startup(
                        *port,
                        self.get_app_shared().startup_handle(),
                    );
                let app_data = self.get_app_data().borrow().clone();
                let window_id = self
                    .get_current_window_state()
                    .window_id
                    .as_str()
                    .to_string();
                let get_system_time_fn =
                    azul_layout::callbacks::ExternalSystemCallbacks::rust_internal()
                        .get_system_time_fn;

                let debug_timer = azul_layout::e2e::create_debug_timer(
                    app_data,
                    get_system_time_fn,
                    rx,
                    component_map,
                    window_id,
                );

                self.start_timer(azul_layout::e2e::DEBUG_TIMER_ID, debug_timer);
                ProcessEventResult::DoNothing
            }
            #[cfg(not(feature = "debug-server"))]
            CallbackChange::StartHttpServer { .. } => ProcessEventResult::DoNothing,

            #[cfg(feature = "debug-server")]
            CallbackChange::StopHttpServer => {
                self.stop_timer(azul_layout::e2e::DEBUG_TIMER_ID);
                azul_layout::e2e::take_logs(); // Clear logs if necessary
                if let Some(server) = azul_layout::e2e::get_debug_server() {
                    server.shutdown();
                    azul_layout::e2e::clear_debug_server();
                }
                ProcessEventResult::DoNothing
            }
            #[cfg(not(feature = "debug-server"))]
            CallbackChange::StopHttpServer => ProcessEventResult::DoNothing,

            // === The frame tap: state of the window; the CPU frame calls it ===
            CallbackChange::SetFrameTap { tap } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.frame_tap = Some(tap.clone());
                }
                // The tap hears the next frame, whole: ask for one.
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::ClearFrameTap => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.frame_tap = None;
                }
                ProcessEventResult::DoNothing
            }

            // === Timer Management ===
            CallbackChange::AddTimer { timer_id, timer } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.timers.insert(*timer_id, timer.clone());
                    // Clear any stale node ownership for this timer ID before binding a new one.
                    lw.thread_owners.forget_timer(timer_id);
                }
                self.start_timer(timer_id.id, timer.clone());
                ProcessEventResult::DoNothing
            }

            CallbackChange::RemoveTimer { timer_id } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.timers.remove(timer_id);
                    lw.thread_owners.forget_timer(timer_id);
                }
                self.stop_timer(timer_id.id);
                ProcessEventResult::DoNothing
            }

            // === Thread Management ===
            CallbackChange::AddThread {
                thread_id,
                thread,
                owner,
            } => {
                // Threads spawned inside a transient popup are adopted by its owner unless bound to a node.
                if owner.is_none()
                    && super::transient::post_owner_thread(
                        self.get_current_window_state(),
                        *thread_id,
                        thread.clone(),
                    )
                {
                    self.request_regeneration_all_windows();
                    return ProcessEventResult::DoNothing;
                }
                let was_needed = self.thread_poll_needed();
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.add_thread_owned_by(*thread_id, thread.clone(), *owner);
                }
                self.sync_thread_poll_timer(was_needed);
                ProcessEventResult::DoNothing
            }

            // Signal thread termination without blocking; final writebacks drain once the worker finishes.
            CallbackChange::StopThread { thread_id } => {
                let was_needed = self.thread_poll_needed();
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.stop_thread(thread_id);
                }
                // A thread winding down is polled until it leaves (its grace period).
                self.sync_thread_poll_timer(was_needed);
                ProcessEventResult::DoNothing
            }

            // Retire finished/detached threads without joining still-running workers.
            CallbackChange::RemoveThread { thread_id } => {
                let was_needed = self.thread_poll_needed();
                if let Some(lw) = self.get_layout_window_mut() {
                    drop(lw.remove_thread(thread_id));
                }
                self.sync_thread_poll_timer(was_needed);
                ProcessEventResult::DoNothing
            }

            // === Content Modifications ===
            CallbackChange::ChangeNodeAccessibilityState { node_id, states } => {
                // Update runtime accessibility states directly so toggles without DOM rebuilds notify screen readers.
                let dom_id = node_id.dom;
                let Some(nid) = node_id.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                let mut changed = false;
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(lr) = lw.layout_results.get_mut(&dom_id) {
                        let mut nodes = lr.styled_dom.node_data.as_container_mut();
                        if let Some(node) = nodes.get_mut(nid) {
                            let mut info = node
                                .accessibility
                                .as_ref()
                                .map_or_else(Default::default, |b| (**b).clone());
                            if info.states != *states {
                                info.states = states.clone();
                                node.set_accessibility_info(info);
                                changed = true;
                            }
                        }
                    }
                }
                if changed {
                    // Tell the platform adapter to re-read: an update nobody is
                    // notified of is the same as no update at all.
                    self.get_common_mut().a11y_dirty = true;
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::ChangeNodeAccessibilityValue { node_id, value } => {
                let dom_id = node_id.dom;
                let Some(nid) = node_id.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                let mut changed = false;
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(lr) = lw.layout_results.get_mut(&dom_id) {
                        let mut nodes = lr.styled_dom.node_data.as_container_mut();
                        if let Some(node) = nodes.get_mut(nid) {
                            let mut info = node
                                .accessibility
                                .as_ref()
                                .map_or_else(Default::default, |b| (**b).clone());
                            let new_val = azul_css::OptionString::Some(value.clone());
                            if info.accessibility_value != new_val {
                                info.accessibility_value = new_val;
                                node.set_accessibility_info(info);
                                changed = true;
                            }
                        }
                    }
                }
                if changed {
                    self.get_common_mut().a11y_dirty = true;
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::ChangeNodeText { node_id, text } => {
                let dom_id = node_id.dom;
                let internal_node_id = match node_id.node.into_crate_internal() {
                    Some(id) => id,
                    None => return ProcessEventResult::DoNothing,
                };

                // Update text via `LayoutWindow::set_node_text` (no-op if unchanged; avoids resetting
                // incremental layout caches so only the modified paragraph re-shapes).
                if let Some(lw) = self.get_layout_window_mut() {
                    if !lw.set_node_text(dom_id, internal_node_id, text) {
                        return ProcessEventResult::DoNothing;
                    }
                }
                ProcessEventResult::ShouldIncrementalRelayout
            }

            CallbackChange::RecordDocumentEdit { changeset } => {
                // Record structural edit only; the app reads the changeset, updates its model, and regenerates.
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.record_document_edit(changeset.clone());
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::MarkDocumentEditApplied { id } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.mark_document_edit_applied(*id);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::MarkDocumentEditAppliedWithInverse { id, inverse } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.mark_document_edit_applied_with_inverse(*id, inverse.clone());
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::MarkTextRevisionSynced { revision } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.mark_text_revision_synced(*revision);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::UndoStructuralEdit => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.undo_structural_edit();
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::RedoStructuralEdit => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.redo_structural_edit();
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::ChangeNodeImage {
                dom_id,
                node_id,
                image,
                update_type: _,
                dirty_rect,
            } => {
                // Apply image change via overlay + journal: patches the display list in place for
                // same-size swaps without mutating `StyledDom`, or resets incremental cache on size changes.
                let tier = self.get_layout_window_mut().map(|lw| {
                    lw.apply_content_change(azul_layout::overlay::ContentChange::Image {
                        dom_id: *dom_id,
                        node_id: *node_id,
                        image: image.clone(),
                        dirty_rect: *dirty_rect,
                    })
                    .tier
                });
                self.content_change_result(tier)
            }

            // A frame invokes a canvas only when its inputs changed
            // (`LayoutWindow::image_callback_inputs`); these are the app's
            // explicit "draw again".
            CallbackChange::UpdateImageCallback { dom_id, node_id } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.invalidate_image_callback(*dom_id, *node_id);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::UpdateAllImageCallbacks => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.invalidate_all_image_callbacks();
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // Re-render material backgrounds and shadows if the window's material light changed.
            CallbackChange::SetMaterialLight { light } => {
                let changed = self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.set_material_light(*light));
                if changed {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // Publish the app-wide light first so new windows inherit it, then update this and other open windows.
            CallbackChange::SetAppLight { light } => {
                if !azul_core::light::set_app_light(*light) {
                    return ProcessEventResult::DoNothing;
                }
                self.adopt_app_light_in_other_windows();
                let changed = self
                    .get_layout_window_mut()
                    .is_some_and(azul_layout::window::LayoutWindow::adopt_app_light);
                if changed {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            CallbackChange::MediaTransport { node, op } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.media_player_manager.apply(*node, *op);
                }
                // EventProvider drains the queued transition on the next pass; no repaint needed here alone.
                ProcessEventResult::DoNothing
            }

            CallbackChange::WebViewCommand { node, command } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    // Queued for the backend; the web view pump
                    // (`common::webview`) applies it on its next turn.
                    let _ = lw.webviews.queue_command(*node, command);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::SimulateWebViewReport { report } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    // Delivered by the web view pump, like a backend's.
                    lw.webviews.push_simulated(report.clone());
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::SettleScrollGesture => {
                // EventProvider drains `ScrollEnd` on a pass, and the physics timer that closes a wheel gesture runs
                // none: the end waited for the next input (a pointer move), and a list that renders the rows in
                // view once a scroll settles showed blank rows until then. A gesture that was not open owes nothing.
                let owes_the_end = self.get_layout_window_mut().is_some_and(|lw| {
                    lw.scroll_manager.settle_scroll_gesture();
                    !lw.scroll_manager.pending_scroll_phase.is_empty()
                });
                if owes_the_end {
                    self.process_window_events(0)
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // Re-invoking a VirtualView only updates its child display list; repaint the host window without rebuilding the root list.
            CallbackChange::UpdateVirtualView { dom_id, node_id } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let mut updates = BTreeMap::new();
                    let mut set = FastBTreeSet::new();
                    set.insert(*node_id);
                    updates.insert(*dom_id, set);
                    lw.queue_virtual_view_updates(updates);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::UpdateAllVirtualViews => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.queue_all_virtual_view_reinvoke();
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::ChangeNodeImageMask {
                dom_id,
                node_id,
                mask,
            } => {
                let tier = self.get_layout_window_mut().map(|lw| {
                    lw.apply_content_change(azul_layout::overlay::ContentChange::ImageMask {
                        dom_id: *dom_id,
                        node_id: *node_id,
                        mask: mask.clone(),
                    })
                    .tier
                });
                self.content_change_result(tier)
            }

            CallbackChange::ChangeNodeCssProperties {
                dom_id,
                node_id,
                properties,
            } => {
                // Apply CSS property change via `ContentChange::NodeCss`, deferring layout while `defer_content_layout` is set.
                let for_host = self.get_common_mut().defer_content_layout;
                let tier = self.get_layout_window_mut().map(|lw| {
                    let change = azul_layout::overlay::ContentChange::NodeCss {
                        dom_id: *dom_id,
                        node_id: *node_id,
                        props: properties.as_ref().to_vec(),
                        override_only: false,
                    };
                    if for_host {
                        lw.apply_content_change_for_host(change).tier
                    } else {
                        lw.apply_content_change(change).tier
                    }
                });
                self.content_change_result(tier)
            }

            CallbackChange::OverrideNodeCssProperties {
                dom_id,
                node_id,
                properties,
            } => {
                // Fast-path override channel (animation frames): cascade-only
                // write, no inline-vec sync — same chokepoint, override_only.
                let tier = self.get_layout_window_mut().map(|lw| {
                    lw.apply_content_change(azul_layout::overlay::ContentChange::NodeCss {
                        dom_id: *dom_id,
                        node_id: *node_id,
                        props: properties.as_ref().to_vec(),
                        override_only: true,
                    })
                    .tier
                });
                self.content_change_result(tier)
            }

            CallbackChange::SetNodeStyle {
                dom_id,
                node_id,
                style,
            } => {
                // Apply inline style replacement via `ContentChange::NodeStyle`, deferring layout while `defer_content_layout` is set.
                let for_host = self.get_common_mut().defer_content_layout;
                let tier = self.get_layout_window_mut().map(|lw| {
                    let change = azul_layout::overlay::ContentChange::NodeStyle {
                        dom_id: *dom_id,
                        node_id: *node_id,
                        style: style.clone(),
                    };
                    if for_host {
                        lw.apply_content_change_for_host(change).tier
                    } else {
                        lw.apply_content_change(change).tier
                    }
                });
                self.content_change_result(tier)
            }

            CallbackChange::ScrollTo {
                dom_id,
                node_id,
                position,
                unclamped,
            } => {
                log_debug!(
                    super::debug_server::LogCategory::EventLoop,
                    "[SCROLL] ScrollTo dom={:?} node={:?} pos=({:.1},{:.1}) unclamped={}",
                    dom_id,
                    node_id,
                    position.x,
                    position.y,
                    unclamped
                );
                let external = ExternalSystemCallbacks::rust_internal();
                let now = (external.get_system_time_fn.cb)();

                let mut needs_virtual_view_update = false;

                if let Some(internal_node_id) = node_id.into_crate_internal() {
                    if let Some(lw) = self.get_layout_window_mut() {
                        // The physics timer hands over rubber-band positions
                        // it already clamped (`unclamped`).
                        needs_virtual_view_update = lw.apply_scroll_offset(
                            *dom_id,
                            internal_node_id,
                            *position,
                            *unclamped,
                            now,
                        );
                    }
                }

                if needs_virtual_view_update {
                    // VirtualView needs new content — force display list rebuild
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    // Normal scroll — lightweight repaint (scroll offsets only)
                    ProcessEventResult::ShouldReRenderCurrentWindow
                }
            }
            CallbackChange::SetVirtualViewGeometry {
                dom_id,
                node_id,
                materialized,
                virtual_rect,
            } => {
                // Update VirtualView clip/virtual geometry without re-invoking its callback (`Some` sets, `None` keeps).
                if let Some(internal_node_id) = node_id.into_crate_internal() {
                    if let Some(lw) = self.get_layout_window_mut() {
                        lw.apply_virtual_view_geometry(
                            *dom_id,
                            internal_node_id,
                            (*materialized).into(),
                            (*virtual_rect).into(),
                        );
                    }
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::ScrollIntoView { node_id, options } => {
                let now = azul_core::task::Instant::now();
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.scroll_node_into_view(*node_id, *options, now);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::SetKeyboardInset { height } => {
                // The debug op `set_keyboard_inset`: a keyboard the shell did not report, through the window's own writer.
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.set_keyboard_inset(*height, azul_core::task::Instant::now(), false);
                }
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
            }

            CallbackChange::ScrollActiveCursorIntoView => {
                // The app (or an assistive technology) asks for the caret:
                // an input like any other, performed now.
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.reveal_for_input(azul_layout::managers::scroll_state::RevealRequest::Caret);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // === Image/Font Cache ===
            CallbackChange::AddImageToCache { id, image } => {
                // Register image in `LayoutWindow::image_cache` and request a display-list rebuild.
                let tier = self.get_layout_window_mut().map(|lw| {
                    lw.apply_content_change(azul_layout::overlay::ContentChange::ImageById {
                        id: id.clone(),
                        image: Some(image.clone()),
                    })
                    .tier
                });
                self.content_change_result(tier)
            }

            CallbackChange::RemoveImageFromCache { id } => {
                let tier = self.get_layout_window_mut().map(|lw| {
                    lw.apply_content_change(azul_layout::overlay::ContentChange::ImageById {
                        id: id.clone(),
                        image: None,
                    })
                    .tier
                });
                self.content_change_result(tier)
            }

            CallbackChange::ReloadSystemFonts => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.font_manager
                        .replace_fc_cache(FcFontCache::build().into());
                }
                ProcessEventResult::DoNothing
            }

            // === Menu / Tooltip ===
            CallbackChange::OpenMenu {
                menu,
                position,
                anchor,
            } => {
                let cursor = self
                    .get_current_window_state()
                    .mouse_state
                    .cursor_position
                    .get_position();
                let pos = crate::desktop::menu::resolve_open_menu_position(
                    *position,
                    menu.position,
                    cursor,
                    *anchor,
                );
                // A window with one surface has no second window and no native menu for it: the
                // engine shows the menu over the page, which the regeneration builds.
                if self.open_menu_inside_window(menu, pos, *anchor) {
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    self.show_menu_from_callback(menu, pos, *anchor);
                    ProcessEventResult::ShouldReRenderCurrentWindow
                }
            }

            CallbackChange::CapturePointer { node, seat_id } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.pointer_capture = Some(azul_layout::managers::hover::PointerCapture {
                        seat_id: *seat_id,
                        node: *node,
                    });
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::ReleasePointerCapture => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.pointer_capture = None;
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::SetTransientWindowOpen { node, open } => {
                // Only the root DOM owns transient popups; child DOM node IDs are invalid here.
                let Some(node_id) = node.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                if node.dom != DomId::ROOT_ID {
                    log_warn!(
                        super::debug_server::LogCategory::Window,
                        "[transient] set_transient_window_open on a non-root dom {:?}: ignored",
                        node.dom
                    );
                    return ProcessEventResult::DoNothing;
                }
                // When called from inside a popup window targeting its own root, mirror Escape dismissal
                // (post `dismissed` to parent mailbox, close popup, and wake windows to fire `Dismissed`).
                let is_transient_node_here = self.get_layout_window().is_some_and(|lw| {
                    lw.layout_results
                        .get(&DomId::ROOT_ID)
                        .and_then(|r| {
                            r.styled_dom.node_data.as_container().get(node_id).map(|n| {
                                matches!(
                                    n.get_node_type(),
                                    azul_core::dom::NodeType::TransientWindow(_)
                                )
                            })
                        })
                        .unwrap_or(false)
                });
                if !is_transient_node_here && !*open {
                    if super::transient::post_dismissed(self.get_current_window_state()) {
                        log_debug!(
                            super::debug_server::LogCategory::Window,
                            "[transient] popup-side set_transient_window_open(false): \
                             self-dismissing"
                        );
                        // Deferred close, exactly like CallbackChange::CloseWindow:
                        // the backend's loop runs the close protocol. No baseline
                        // snapshot here — we are mid-pass.
                        self.get_common_mut()
                            .update_window_state(WindowStateSource::App, |ws| {
                                ws.flags.close_requested = true;
                            });
                        self.request_regeneration_all_windows();
                        return ProcessEventResult::ShouldReRenderCurrentWindow;
                    }
                    return ProcessEventResult::DoNothing;
                }
                // Save current focus on popup open so closing restores it at this single seam.
                let focus_now = self
                    .get_layout_window()
                    .and_then(|lw| lw.focus_manager.get_focused_node().copied());
                let restore_to = {
                    let opening = *open;
                    self.get_layout_window_mut().and_then(|lw| {
                        if opening {
                            if let Some(f) = focus_now {
                                let visible = lw.focus_manager.focus_is_visible;
                                lw.transient_windows
                                    .remember_focus_before_open(node_id, f, visible);
                            }
                            None
                        } else {
                            lw.transient_windows.take_focus_before_open(node_id)
                        }
                    })
                };
                let changed = self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.transient_windows.set_forced_open(node_id, *open));
                focus_trace!(
                    self.focus_trace(),
                    "set_transient_window_open node={node_id:?} open={open} changed={changed} \
                     focus_now={focus_now:?}"
                );
                if let Some((target, was_visible)) = restore_to.filter(|_| changed) {
                    let old_focus = focus_now;
                    // Restore both focus and `:focus-visible` ring visibility when closing.
                    let r = self.apply_system_change(&SystemChange::SetFocus {
                        new_focus: Some(target),
                        old_focus,
                        visible: was_visible,
                    });
                    log_debug!(
                        super::debug_server::LogCategory::Window,
                        "[transient] popup closed - focus returned to {:?}",
                        target
                    );
                    let _ = r;
                }
                if changed {
                    // The popup set is reconciled after a layout pass.
                    self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // A control INSIDE an overlay (a popup this window shows inside itself) closes "its
            // window": the user dismissing it, as the OS's close box did for a window of its own.
            CallbackChange::DismissTransientWindow { node } => {
                let Some(node_id) = node.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                if node.dom != DomId::ROOT_ID {
                    return ProcessEventResult::DoNothing;
                }
                let dismissed = self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.dismiss_transient_window(node_id).is_some());
                if dismissed {
                    // The `Dismissed` event is queued and the focus owed back; both are paid by the
                    // next pass.
                    self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            CallbackChange::SetTransientWindowTorn { node, torn } => {
                let Some(node_id) = node.node.into_crate_internal() else {
                    return ProcessEventResult::DoNothing;
                };
                if node.dom != DomId::ROOT_ID {
                    log_warn!(
                        super::debug_server::LogCategory::Window,
                        "[transient] set_transient_window_torn on a non-root dom {:?}: ignored",
                        node.dom
                    );
                    return ProcessEventResult::DoNothing;
                }
                let changed = self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.set_transient_window_torn(node_id, *torn));
                if changed {
                    // The surface change (popup <-> toplevel) is synced after
                    // a layout pass, which also drains the TornOff/Docked event.
                    self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            CallbackChange::PickScreenColor => {
                // Queue eyedropper request on this window's manager and push to app services immediately.
                if let Some(lw) = self.get_layout_window_mut() {
                    let id = lw.eyedropper_manager.begin_request(&lw.app_services.eyedropper);
                    lw.app_services.eyedropper.push_request(
                        azul_layout::managers::eyedropper::EyedropperRequest { request_id: id },
                    );
                }
                self.dispatch_eyedropper_requests();
                ProcessEventResult::DoNothing
            }

            CallbackChange::ShowTooltip { text, anchor } => {
                self.show_tooltip_from_callback(text.as_str(), *anchor);
                ProcessEventResult::DoNothing
            }

            CallbackChange::HideTooltip => {
                self.hide_tooltip_from_callback();
                ProcessEventResult::DoNothing
            }

            // === Text Editing ===
            CallbackChange::InsertText {
                dom_id,
                node_id,
                text,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let hierarchy_id = NodeHierarchyItemId::from_crate_internal(Some(*node_id));
                    let dom_node_id = azul_core::dom::DomNodeId {
                        dom: *dom_id,
                        node: hierarchy_id,
                    };
                    let old_inline_content = lw.get_text_before_textinput(*dom_id, *node_id);
                    let old_text = lw.extract_text_from_inline_content(&old_inline_content);
                    use azul_layout::managers::text_input::TextInputSource;
                    lw.text_input_manager.record_input(
                        dom_node_id,
                        text.to_string(),
                        old_text,
                        TextInputSource::Programmatic,
                    );
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::DeleteBackward { dom_id, node_id } => {
                self.apply_capi_delete(*dom_id, *node_id, false)
            }

            CallbackChange::DeleteForward { dom_id, node_id } => {
                self.apply_capi_delete(*dom_id, *node_id, true)
            }

            CallbackChange::MoveCursor {
                dom_id,
                node_id,
                cursor,
            } => {
                // Route through `handle_cursor_movement` (`extend_selection = false`) so the display list rebuilds.
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.handle_cursor_movement(*dom_id, *node_id, *cursor, false);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::SetSelection {
                dom_id,
                node_id,
                selection,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let node = azul_core::dom::DomNodeId {
                        dom: *dom_id,
                        node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                    };
                    lw.set_app_selection(node, *selection);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            CallbackChange::SetTextChangeset { changeset } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.text_input_manager.set_changeset(changeset.clone());
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::ToggleTextFormat { host, format } => {
                // The toolbar's B / I / U: the typing style at the caret.
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.toggle_text_format(*host, *format);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::ResetEditorContent { host, caret_at_end } => {
                // The app's next DOM is the editor's content; the caret is
                // placed once it is laid out.
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.reset_editor_content(*host, *caret_at_end);
                }
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
            }

            CallbackChange::PlaceCaretAfterRebuild {
                host,
                node_path,
                position,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let _ = lw.place_caret_after_rebuild(*host, node_path.clone(), *position);
                }
                ProcessEventResult::DoNothing
            }

            // === Cursor Movement ===
            CallbackChange::MoveCursorLeft { .. }
            | CallbackChange::MoveCursorRight { .. }
            | CallbackChange::MoveCursorUp { .. }
            | CallbackChange::MoveCursorDown { .. }
            | CallbackChange::MoveCursorToLineStart { .. }
            | CallbackChange::MoveCursorToLineEnd { .. }
            | CallbackChange::MoveCursorToDocumentStart { .. }
            | CallbackChange::MoveCursorToDocumentEnd { .. } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.apply_app_cursor_move(change);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // What the e2e op `back` asks for: the window's own BACK handling. A BACK nothing takes
            // would make the shell leave the app (`BackOutcome::Leave`); a script never does.
            CallbackChange::PressBack => self.press_back().1,

            CallbackChange::SelectAllText { dom_id, node_id } => {
                let target = azul_core::dom::DomNodeId {
                    dom: *dom_id,
                    node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                };
                let selected = self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.select_all_text(target));
                if selected {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // === Clipboard ===
            CallbackChange::SetCopyContent { target: _, content } => {
                // Commit `On::Copy` override directly to the OS clipboard.
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.clipboard_manager.set_copy_content(content.clone());
                }
                if let Some(payload) = clipboard_content_to_payload(content) {
                    self.write_clipboard_payload(&payload);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::SetCutContent { target: _, content } => {
                // A user On::Cut callback overrode the clipboard content. Commit it
                // to the OS clipboard (deletion of the selected text is handled by
                // the CutToClipboard shortcut / user code, as before).
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.clipboard_manager.set_copy_content(content.clone());
                }
                if let Some(payload) = clipboard_content_to_payload(content) {
                    self.write_clipboard_payload(&payload);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::SetSelectAllRange { target, range } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.set_app_selection(*target, azul_core::selection::Selection::Range(*range));
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::PasteFromClipboard => {
                // Read and apply the OS clipboard payload just like Ctrl+V.
                let pasted = self
                    .read_clipboard_payload()
                    .as_ref()
                    .and_then(payload_to_clipboard_content);
                match pasted {
                    Some(content) => {
                        self.apply_user_change(&CallbackChange::Paste { content })
                    }
                    None => ProcessEventResult::DoNothing,
                }
            }

            CallbackChange::Paste { content } => {
                // Stage injected paste content, dispatch `Paste`, and apply unless vetoed (used by E2E `apply_paste`).
                use azul_layout::window::PasteOutcome;

                let target = self
                    .get_layout_window()
                    .and_then(|lw| lw.focus_manager.get_focused_node().copied())
                    .unwrap_or(azul_core::dom::DomNodeId {
                        dom: DomId { inner: 0 },
                        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
                    });
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.clipboard_manager.set_paste_content(content.clone());
                }
                let now = {
                    #[cfg(feature = "std")]
                    {
                        azul_core::task::Instant::from(std::time::Instant::now())
                    }
                    #[cfg(not(feature = "std"))]
                    {
                        azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0))
                    }
                };
                let paste_event = SyntheticEvent::new(
                    azul_core::events::EventType::Paste,
                    azul_core::events::EventSource::User,
                    target,
                    now,
                    azul_core::events::EventData::None,
                );
                let (mut result, update, prevented, _) =
                    self.dispatch_events_propagated(&[paste_event]);
                if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
                    result = result.max_self(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                }
                if let Some(lw) = self.get_layout_window_mut() {
                    if !prevented {
                        result = result.max(match lw.paste_clipboard_content(content) {
                            PasteOutcome::Nothing => ProcessEventResult::DoNothing,
                            PasteOutcome::Text => {
                                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                            }
                            PasteOutcome::Structural => {
                                ProcessEventResult::ShouldIncrementalRelayout
                            }
                        });
                        // Land recorded paste text immediately since scripted ops have no trailing pass.
                        let landed = lw.apply_pending_text_and_reveal();
                        result = result.max(landed.event_result());
                    }
                    lw.clipboard_manager.clear_paste();
                }
                result
            }

            // === Multi-Cursor ===
            CallbackChange::AddCursor {
                dom_id,
                node_id,
                cursor,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let node = azul_core::dom::DomNodeId {
                        dom: *dom_id,
                        node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                    };
                    lw.add_app_cursor(node, *cursor);
                }
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }

            CallbackChange::AddSelectionRange {
                dom_id,
                node_id,
                range,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let node = azul_core::dom::DomNodeId {
                        dom: *dom_id,
                        node: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
                    };
                    lw.add_app_selection_range(node, *range);
                }
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }

            CallbackChange::RemoveSelectionById { selection_id } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(ref mut mc) = lw.text_edit_manager.multi_cursor {
                        let _ = mc.remove_selection(*selection_id);
                        lw.text_edit_manager.mark_dirty();
                    }
                }
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }

            // === Debug / Hit Test ===
            CallbackChange::RequestHitTestUpdate { position } => {
                self.update_hit_test_at(*position);
                ProcessEventResult::DoNothing
            }

            CallbackChange::ProcessTextSelectionClick { position, time_ms } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.process_mouse_click_for_selection(*position, *time_ms);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // === Cursor Blink ===
            CallbackChange::SetCursorVisibility { visible } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.text_edit_manager.blink.set_visibility(*visible);
                    // Fall back to the tween's DOM ID when the blink driver drives a focus-ring glide without an edit session.
                    let dom = lw
                        .text_edit_manager
                        .get_editing_dom_id()
                        .or(lw.text_edit_manager.tween.dom_id);
                    if let Some(dom_id) = dom {
                        // The carets are shown or hidden in place; a list that
                        // cannot be patched is rebuilt.
                        if lw.apply_caret_visibility_in_place(dom_id).is_some() {
                            return ProcessEventResult::ShouldReRenderCurrentWindow;
                        }
                        lw.regenerate_display_list_for_dom(dom_id);
                    }
                }
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            }

            CallbackChange::ToggleCursorVisibility => {
                let mut changed = false;
                let mut patched = false;
                if let Some(lw) = self.get_layout_window_mut() {
                    let now = azul_core::task::Instant::now();
                    let before = lw.text_edit_manager.blink.is_visible;
                    if lw.text_edit_manager.blink.should_blink(&now) {
                        lw.text_edit_manager.blink.toggle_visibility();
                    } else {
                        lw.text_edit_manager.blink.set_visibility(true);
                    }
                    changed = lw.text_edit_manager.blink.is_visible != before;
                    // Only update the display list when blink visibility actually flips, patching carets in place when possible.
                    if changed {
                        if let Some(dom_id) = lw.text_edit_manager.get_editing_dom_id() {
                            patched = lw.apply_caret_visibility_in_place(dom_id).is_some();
                            if !patched {
                                lw.regenerate_display_list_for_dom(dom_id);
                            }
                        }
                    }
                }
                if changed && patched {
                    ProcessEventResult::ShouldReRenderCurrentWindow
                } else if changed {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            CallbackChange::ResetCursorBlink => {
                if let Some(lw) = self.get_layout_window_mut() {
                    let now = azul_core::task::Instant::now();
                    lw.text_edit_manager.blink.reset_blink_on_input(now);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::StartCursorBlinkTimer => {
                let timer = if let Some(lw) = self.get_layout_window_mut() {
                    if lw.text_edit_manager.blink.is_blink_timer_active() {
                        None
                    } else {
                        lw.text_edit_manager.blink.set_blink_timer_active(true);
                        let ws = lw.current_window_state.clone();
                        Some(lw.create_cursor_blink_timer(&ws))
                    }
                } else {
                    None
                };

                if let Some(timer) = timer {
                    if let Some(lw) = self.get_layout_window_mut() {
                        lw.timers
                            .insert(azul_core::task::CURSOR_BLINK_TIMER_ID, timer.clone());
                    }
                    self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::StopCursorBlinkTimer => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if lw.text_edit_manager.blink.is_blink_timer_active() {
                        lw.text_edit_manager.blink.set_blink_timer_active(false);
                        lw.timers.remove(&azul_core::task::CURSOR_BLINK_TIMER_ID);
                    }
                }
                self.stop_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id);
                ProcessEventResult::DoNothing
            }

            // === Text Input ===
            CallbackChange::WheelInput { delta_x, delta_y } => {
                // Route synthetic wheel input through `ScrollInputQueue` for physics-timer smoothing.
                use azul_layout::managers::{
                    hover::InputPointId,
                    scroll_state::{ScrollInputDevice, ScrollInputSource},
                };
                let now = azul_core::task::Instant::from(std::time::Instant::now());
                let recorded = self
                    .get_layout_window_mut()
                    .and_then(|lw| {
                        lw.scroll_manager.record_scroll_from_hit_test(
                            *delta_x,
                            *delta_y,
                            ScrollInputSource::WheelDiscrete,
                            // Mouse wheel clicks glide to an exact `delta * wheel_multiplier` target.
                            ScrollInputDevice::MouseWheel,
                            &lw.hover_manager,
                            &InputPointId::Mouse,
                            now,
                        )
                    })
                    .is_some();
                if !recorded {
                    crate::log_debug!(
                        crate::desktop::shell2::common::debug_server::LogCategory::EventLoop,
                        "[wheel] no scrollable node under the pointer — delta ({}, {}) dropped",
                        delta_x,
                        delta_y
                    );
                }
                // The state-diff pass synthesizes the `Scroll` event from the
                // recorded delta (wheel-as-zoom widgets) and its tail arms the
                // physics timer for the queued input.
                self.process_window_events(0)
            }

            CallbackChange::CreateTextInput { text } => {
                // Process text input
                let affected_nodes = if let Some(lw) = self.get_layout_window_mut() {
                    lw.process_text_input(text.as_str())
                } else {
                    BTreeMap::new()
                };

                if affected_nodes.is_empty() {
                    return ProcessEventResult::DoNothing;
                }

                // Build and dispatch synthetic text events
                let now = {
                    #[cfg(feature = "std")]
                    {
                        azul_core::task::Instant::from(std::time::Instant::now())
                    }
                    #[cfg(not(feature = "std"))]
                    {
                        azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0))
                    }
                };

                let text_events: Vec<_> = affected_nodes
                    .keys()
                    .map(|dom_node_id| {
                        azul_core::events::SyntheticEvent::new(
                            azul_core::events::EventType::Input,
                            azul_core::events::EventSource::User,
                            *dom_node_id,
                            now.clone(),
                            azul_core::events::EventData::None,
                        )
                    })
                    .collect();

                let mut result = ProcessEventResult::DoNothing;
                let mut text_prevented = false;

                if !text_events.is_empty() {
                    let (text_changes_result, text_update, text_prevent_default, _) =
                        self.dispatch_events_propagated(&text_events);
                    text_prevented = text_prevent_default;
                    result = result.max_self(text_changes_result);
                    if matches!(
                        text_update,
                        Update::RefreshDom | Update::RefreshDomAllWindows
                    ) {
                        result =
                            result.max_self(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                    }
                }

                // Clear any vetoed edit record so the next pass does not apply it.
                if text_prevented {
                    if let Some(lw) = self.get_layout_window_mut() {
                        lw.text_input_manager.clear_changeset();
                    }
                    return result;
                }

                // Land the changeset and reveal the caret if it landed - the
                // one tail every text-input path shares. A size change asks
                // for the incremental relayout (scroll container update).
                if let Some(lw) = self.get_layout_window_mut() {
                    let landed = lw.apply_pending_text_and_reveal();
                    result = result.max(landed.event_result());
                }

                result
            }

            // An input method's composition, from a caller that holds only a
            // `CallbackInfo` (the E2E ops). The same `LayoutWindow` calls the
            // platform IME clients make; a commit inserts through the typed
            // text arm above, and the pass after it fires the Composition*
            // event the step queued.
            CallbackChange::ImePreedit {
                text,
                cursor_begin,
                cursor_end,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.ime_set_preedit(text.as_str().to_string(), *cursor_begin, *cursor_end);
                }
                self.process_window_events(0)
                    .max(ProcessEventResult::ShouldReRenderCurrentWindow)
            }
            CallbackChange::ImeCommit { text } => {
                let insert = self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.ime_commit(text.as_str()));
                let mut result = ProcessEventResult::ShouldReRenderCurrentWindow;
                if insert {
                    result = result.max(
                        self.apply_user_change(&CallbackChange::CreateTextInput {
                            text: text.clone(),
                        }),
                    );
                }
                result.max(self.process_window_events(0))
            }
            CallbackChange::ImeCancel => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.ime_cancel();
                }
                self.process_window_events(0)
                    .max(ProcessEventResult::ShouldReRenderCurrentWindow)
            }

            // === Window Move ===
            CallbackChange::BeginInteractiveMove => {
                self.hand_drag_to_window_manager();
                ProcessEventResult::DoNothing
            }

            CallbackChange::SetPointerLock { locked } => {
                // Query the OS grab result first because `RawMouseMotion` must only fire when the lock is actually held.
                let granted = self.handle_set_pointer_lock(*locked);
                let ks = self.get_current_window_state().mouse_state.is_cursor_locked;
                if ks != granted {
                    self.get_common_mut()
                        .update_window_state(WindowStateSource::Os, |s| {
                            s.mouse_state.is_cursor_locked = granted;
                        });
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::SetSystemAudioTakeover { active } => {
                // Request OS audio takeover (immediate on iOS, async on Android, no-op on desktop).
                use azul_core::media_session::SystemAudioChange;
                let answer = self.get_layout_window().and_then(|lw| {
                    crate::desktop::extra::media_keys::set_system_audio_takeover(
                        *active,
                        &lw.app_services.media_keys,
                    )
                });
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.media_session_manager.set_system_audio_active(*active);
                    if *active {
                        match answer {
                            Some(true) => lw
                                .media_session_manager
                                .push_system_audio_change(SystemAudioChange::Granted),
                            Some(false) => lw
                                .media_session_manager
                                .push_system_audio_change(SystemAudioChange::Lost),
                            None => {}
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            // Raise window via `window_activation::raise_window` (shared with MPRIS `Raise`).
            CallbackChange::RaiseWindow => {
                let handle = self.get_raw_window_handle();
                if !crate::desktop::extra::window_activation::raise_window(handle) {
                    // A policy answer (Windows without the foreground right,
                    // Wayland always), not a transient failure: say so once
                    // per request rather than retrying.
                    log_warn!(
                        super::debug_server::LogCategory::EventLoop,
                        "[azul] raise_window() declined by the platform for window {}",
                        self.registry_window_id(),
                    );
                }
                ProcessEventResult::DoNothing
            }

            // Clear sticky hotkey failure so the next pump retries registration and updates `layout()` status.
            CallbackChange::RetryGlobalHotkey { hotkey } => {
                if let Some(lw) = self.get_layout_window() {
                    lw.global_hotkeys.shared().retry(*hotkey);
                }
                ProcessEventResult::DoNothing
            }

            // === Drag & Drop ===
            CallbackChange::SetDragData { mime_type, data } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(ctx) = lw.gesture_drag_manager.get_drag_context_mut() {
                        if let Some(node_drag) = ctx.as_node_drag_mut() {
                            node_drag
                                .drag_data
                                .set_data(mime_type.clone(), data.clone());
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::AcceptDrop => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(ctx) = lw.gesture_drag_manager.get_drag_context_mut() {
                        if let Some(node_drag) = ctx.as_node_drag_mut() {
                            node_drag.drop_accepted = true;
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::SetDropEffect { effect } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(ctx) = lw.gesture_drag_manager.get_drag_context_mut() {
                        if let Some(node_drag) = ctx.as_node_drag_mut() {
                            node_drag.drop_effect = *effect;
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetDragImage { id, offset } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.gesture_drag_manager
                        .set_drag_image(azul_layout::managers::gesture::DragImage {
                            id: id.clone(),
                            offset: *offset,
                        });
                }
                ProcessEventResult::DoNothing
            }

            // === DOM Mutation (Debug API) ===
            CallbackChange::InsertChildNode {
                dom_id,
                parent_node_id,
                node_type_str,
                position,
                classes,
                id,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(layout_result) = lw.layout_results.get_mut(dom_id) {
                        let parent_idx = parent_node_id.index();
                        if parent_idx < layout_result.styled_dom.node_data.as_ref().len() {
                            // Parse node_type_str into a NodeType
                            let node_type = parse_node_type_from_str(node_type_str.as_str());

                            // Build a Dom with the correct node type
                            let mut dom = azul_core::dom::Dom::create_node(node_type);

                            // Set classes and ID on the root
                            if let Some(id_str) = id {
                                dom = dom.with_id(id_str.clone());
                            }
                            for class in classes.iter() {
                                dom = dom.with_class(class.clone());
                            }

                            // The node goes in as the creation of the styled
                            // DOM would have placed it: the retained author
                            // sheet, its generated content and inheritance.
                            let sd = &mut layout_result.styled_dom;
                            if !sd.insert_runtime_child(*parent_node_id, dom.root) {
                                log_warn!(
                                    super::debug_server::LogCategory::EventLoop,
                                    "[InsertChildNode] parent {:?} is not on the rightmost spine \
                                     of the flat DOM, which can only take a last child at its \
                                     end; the node went under the DOM root",
                                    parent_node_id
                                );
                            }
                            let _ = position; // only append-as-last-child is representable
                        }
                    }
                    // Reset incremental layout cache because the tree structure changed.
                    lw.layout_cache.reset_incremental();
                    // Rebuild display list for the modified DOM.
                    lw.regenerate_display_list_for_dom(*dom_id);
                }
                ProcessEventResult::ShouldIncrementalRelayout
            }

            CallbackChange::DeleteNode { dom_id, node_id } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(layout_result) = lw.layout_results.get_mut(dom_id) {
                        let idx = node_id.index();
                        let node_count = layout_result.styled_dom.node_data.as_ref().len();
                        if idx < node_count && idx != 0 {
                            // Tombstone: set node to empty Div and unlink from hierarchy
                            layout_result.styled_dom.node_data.as_container_mut()[*node_id]
                                .set_node_type(azul_core::dom::NodeType::Div);
                            layout_result.styled_dom.node_data.as_container_mut()[*node_id]
                                .set_ids_and_classes(Vec::new().into());
                            layout_result.styled_dom.node_data.as_container_mut()[*node_id]
                                .set_callbacks(Vec::new().into());

                            // Unlink from hierarchy: connect prev sibling to next sibling
                            let hierarchy = &mut layout_result.styled_dom.node_hierarchy;
                            let prev_sib = hierarchy.as_container()[*node_id].previous_sibling_id();
                            let next_sib = hierarchy.as_container()[*node_id].next_sibling_id();
                            let parent = hierarchy.as_container()[*node_id].parent_id();

                            // Connect prev → next
                            if let Some(prev) = prev_sib {
                                hierarchy.as_container_mut()[prev].next_sibling =
                                    NodeId::into_raw(&next_sib);
                            } else if let Some(p) = parent {
                                // First-child deletion: parent first-child update needs hierarchy tombstoning.
                            }
                            if let Some(next) = next_sib {
                                hierarchy.as_container_mut()[next].previous_sibling =
                                    NodeId::into_raw(&prev_sib);
                            } else if let Some(p) = parent {
                                // This node was the last child — update parent's last_child
                                hierarchy.as_container_mut()[p].last_child =
                                    NodeId::into_raw(&prev_sib);
                            }

                            // Zero out the deleted node's hierarchy pointers
                            hierarchy.as_container_mut()[*node_id].parent = 0;
                            hierarchy.as_container_mut()[*node_id].previous_sibling = 0;
                            hierarchy.as_container_mut()[*node_id].next_sibling = 0;
                            hierarchy.as_container_mut()[*node_id].last_child = 0;
                        }
                    }
                }
                ProcessEventResult::ShouldIncrementalRelayout
            }

            // Update node IDs/classes and restyle via `LayoutWindow::set_node_ids_and_classes` (no-op if unchanged).
            CallbackChange::SetNodeIdsAndClasses {
                dom_id,
                node_id,
                ids_and_classes,
            } => {
                let changed = self.get_layout_window_mut().is_some_and(|lw| {
                    lw.set_node_ids_and_classes(*dom_id, *node_id, ids_and_classes)
                });
                if changed {
                    ProcessEventResult::ShouldIncrementalRelayout
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // Tab order is collected from node data on Tab press, so updating `tab_index` needs no layout or repaint.
            CallbackChange::SetNodeTabIndex {
                dom_id,
                node_id,
                tab_index,
            } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    if let Some(layout_result) = lw.layout_results.get_mut(dom_id) {
                        let idx = node_id.index();
                        if idx < layout_result.styled_dom.node_data.as_ref().len() {
                            layout_result.styled_dom.node_data.as_container_mut()[*node_id]
                                .set_tab_index(*tab_index);
                            // A node that got its first tab index can take focus now: the
                            // DOM's list of those nodes is made again (A6-16b).
                            layout_result.styled_dom.rebuild_derived_node_lists();
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            CallbackChange::RemountDom { xml } => {
                // The E2E `mount` / `unmount` document is per-window state, not
                // a process-global sink: store it on the window and let
                // `regenerate_layout` read it back on the next pass.
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.e2e_mount
                        .set(xml.as_ref().map(|s| s.as_str().to_string()));
                }
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
            }

            // === Routing ===
            CallbackChange::SwitchRoute { pattern, params } => {
                // Look up the route in LayoutWindow.routes and swap the layout callback
                let found_cb = self.get_layout_window().and_then(|lw| {
                    lw.routes.as_ref().iter().find_map(|route| {
                        if route.pattern.as_str() == pattern.as_str() {
                            Some(route.layout_callback.clone())
                        } else {
                            None
                        }
                    })
                });

                if let Some(new_cb) = found_cb {
                    self.get_common_mut().update_unsynced_state(|ws| {
                        // Swap layout callback
                        ws.layout_callback = new_cb;
                        // Store the active route match (pattern + params)
                        ws.active_route = azul_core::resources::OptionRouteMatch::Some(
                            azul_core::resources::RouteMatch {
                                pattern: pattern.clone(),
                                params: params.clone(),
                            },
                        );
                    });
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    log_warn!(
                        super::debug_server::LogCategory::EventLoop,
                        "[azul] SwitchRoute: no route found for pattern '{}'",
                        pattern.as_str(),
                    );
                    ProcessEventResult::DoNothing
                }
            }

            // === Native Gesture Injection ===
            CallbackChange::InjectNativeGesture { gesture } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.gesture_drag_manager.inject_native_gesture(*gesture);
                }
                // Run `process_window_events` immediately so latched gestures (e.g., DoubleClick) dispatch before the next change.
                self.process_window_events(0)
            }

            // Out-of-band accessibility action routed through shared `dispatch_accessibility_actions`.
            CallbackChange::PerformAccessibilityAction {
                dom_id,
                node_id,
                action,
            } => {
                #[cfg(feature = "a11y")]
                {
                    self.dispatch_accessibility_actions(vec![(*dom_id, *node_id, action.clone())]);
                    // Always redraw because actions like Focus/Scroll modify manager state without triggering callbacks.
                    ProcessEventResult::ShouldReRenderCurrentWindow
                }
                #[cfg(not(feature = "a11y"))]
                {
                    // Log warning when `a11y` feature is disabled so ignored actions are not silent.
                    log_warn!(
                        super::debug_server::LogCategory::EventLoop,
                        "[azul] PerformAccessibilityAction on dom {} node {} ignored: this build \
                         has the `a11y` feature disabled, so no accessibility action can be \
                         applied",
                        dom_id.inner,
                        node_id.index(),
                    );
                    let _ = action;
                    ProcessEventResult::DoNothing
                }
            }

            // Queue outward haptic/sound effects for post-pass platform drain; neither triggers a repaint.
            CallbackChange::PlayHaptic { request } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.haptic_manager.play_request(*request);
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::PlaySound { sound } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.sound_manager.play(*sound);
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetSoundsMuted { muted } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.sound_manager.set_muted(*muted);
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::RequestSoftKeyboard { visible } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.text_edit_manager.request_soft_keyboard(*visible);
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetNowPlaying { info } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.media_session_manager.set(info.clone());
                }
                ProcessEventResult::DoNothing
            }
            CallbackChange::SetRemoteSelections { owner, selections } => {
                // Remote carets only change pixels; repaint without relayout.
                let changed = self.get_layout_window_mut().is_some_and(|lw| {
                    lw.text_edit_manager
                        .multi_cursor
                        .as_mut()
                        .is_some_and(|mc| mc.set_owner_selections(*owner, selections.as_ref()))
                });
                if changed {
                    if let Some(lw) = self.get_layout_window_mut() {
                        lw.text_edit_manager.mark_dirty();
                    }
                    ProcessEventResult::ShouldReRenderCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            CallbackChange::SetSelectionOwnerColor { owner, color } => {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.text_edit_manager
                        .set_owner_color(*owner, color.clone().into_option());
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }
            CallbackChange::CommitUndoSnapshot => {
                // Clone the Arc first so the `&self` borrow ends before we
                // borrow `&self` again via get_undo_manager().
                let app_data = self.get_app_data().clone();
                let snap = app_data.borrow();
                self.get_undo_manager().commit(&snap);
                ProcessEventResult::DoNothing // committing a snapshot doesn't change the UI
            }

            CallbackChange::UndoAppState => {
                let app_data = self.get_app_data().clone();
                let ok = self.get_undo_manager().undo(&mut app_data.borrow_mut());
                if ok {
                    ProcessEventResult::ShouldRegenerateDomAllWindows
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            CallbackChange::RedoAppState => {
                let app_data = self.get_app_data().clone();
                let ok = self.get_undo_manager().redo(&mut app_data.borrow_mut());
                if ok {
                    ProcessEventResult::ShouldRegenerateDomAllWindows
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            CallbackChange::SetLocale { locale } => {
                // Publish app locale and re-localize in place, rebuilding the DOM only if `layout()` depended on locale/RTL.
                self.get_app_shared().set_locale(Some(locale.as_str()));
                let rebuild = match self.get_layout_window_mut() {
                    Some(lw) => {
                        let change = lw.set_locale(locale.as_str());
                        change.needs_new_dom(lw.depends_on_locale, lw.depends_on_text_direction)
                    }
                    None => return ProcessEventResult::DoNothing,
                };
                if rebuild {
                    // The rebuilt DOM is translated into the new locale.
                    return ProcessEventResult::ShouldRegenerateDomCurrentWindow;
                }
                if self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.relocalize_laid_out_text())
                {
                    ProcessEventResult::ShouldIncrementalRelayout
                } else {
                    ProcessEventResult::DoNothing
                }
            }
            CallbackChange::SetMode { mode } => {
                // Publish app mode first for new windows, update other open windows, then update this window.
                self.get_app_shared().set_mode(*mode);
                self.adopt_app_mode_in_other_windows();

                let Some(target) = self.mirror_app_mode() else {
                    // Pinned to the current mode; no repaint needed here.
                    return ProcessEventResult::DoNothing;
                };
                // Snapshot baseline mid-pass so `write_shown_mode` produces a `ThemeChanged` event.
                let old_state = self.get_current_window_state().clone();
                self.set_previous_window_state(old_state);
                // The canvas moves with the mode when the mode derived it.
                self.get_common_mut().write_shown_mode(target);
                let nested = self.process_window_events(0);

                self.mode_change_tier().max(nested)
            }
            CallbackChange::SetAccessibilityOverride { preferences, reset } => {
                // This window's own: the platform's report stays the base
                // (`CommonWindowState::detected_preferences`), the override is laid over it, and
                // the window adopts the result like any other change of the system's style - a
                // restyle (a text scale re-solves every size), a rebuild only where `layout()`
                // read the preferences.
                let style = self
                    .get_common_mut()
                    .restyled_for_accessibility_override(preferences, *reset);
                if !self.adopt_effective_style(style) {
                    ProcessEventResult::DoNothing
                } else if self.get_common_mut().regeneration_pending() {
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                } else {
                    ProcessEventResult::ShouldIncrementalRelayout
                }
            }
            CallbackChange::SetSystemLanguageOverride { locale } => {
                // This window's own: the platform's report stays the base
                // (`CommonWindowState::detected_language`), the override is laid over it, and the
                // window adopts the result like any other change of the system's style - the text
                // translated again in place, a rebuild only where `layout()` read the locale, and
                // nothing at all while the app chose its own language (`set_locale`).
                self.adopt_language_override(locale.as_str())
            }
            CallbackChange::SetTheme { theme } => {
                // App theme changes can alter widget structure, so publish globally and flag every
                // window for DOM rebuild (`common::layout::regenerate_layout` adopts the new theme).
                azul_core::app_theme::set_app_theme(theme.as_str());
                // Compare against resolved app theme (`AZ_THEME` can override the requested name).
                let already = self
                    .get_layout_window()
                    .is_some_and(|lw| lw.app_theme == azul_core::app_theme::app_theme());
                if already {
                    return ProcessEventResult::DoNothing;
                }
                self.rebuild_all_windows_for_app_theme()
            }
        }
    }

    // Provided: Exhaustive System Change Processing (Cross-Platform)

    /// Applies a single framework-determined [`SystemChange`] via an exhaustive match.
    fn apply_system_change(&mut self, change: &SystemChange) -> ProcessEventResult {
        match change {
            // === Text Selection ===
            SystemChange::TextSelectionClick {
                position,
                timestamp,
            } => {
                let external = ExternalSystemCallbacks::rust_internal();
                let current_instant = (external.get_system_time_fn.cb)();
                let duration_since_event = current_instant.duration_since(timestamp);
                // Convert `Duration` via `as_millis_u64` (handles both Tick and SystemTimeDiff).
                let current_time_ms = duration_since_event.as_millis_u64();
                if let Some(layout_window) = self.get_layout_window_mut() {
                    // Selection handle press starts a handle drag rather than collapsing the selection.
                    if layout_window.begin_selection_handle_drag(*position) {
                        return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                    }
                    // Selection changes rebuild only the touched DOM's display list inside `layout_window`.
                    if layout_window
                        .process_mouse_click_for_selection(*position, current_time_ms)
                        .is_some()
                    {
                        return ProcessEventResult::ShouldReRenderCurrentWindow;
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::TextSelectionDrag {
                start_position,
                current_position,
            } => {
                log_debug!(
                    super::debug_server::LogCategory::Input,
                    "[DRAG] TextSelectionDrag start=({:.1},{:.1}) current=({:.1},{:.1})",
                    start_position.x,
                    start_position.y,
                    current_position.x,
                    current_position.y
                );
                // Suppress text selection if a node drag is active
                let node_dragging = self
                    .get_layout_window()
                    .map(|lw| lw.gesture_drag_manager.is_node_drag_active())
                    .unwrap_or(false);
                if node_dragging {
                    return ProcessEventResult::DoNothing;
                }
                if let Some(layout_window) = self.get_layout_window_mut() {
                    // Held selection handles track the pointer directly rather than re-anchoring at the press point.
                    if layout_window.selection_handle_drag_active() {
                        return if layout_window.process_selection_handle_drag(*current_position) {
                            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                        } else {
                            ProcessEventResult::DoNothing
                        };
                    }
                    // The drag rebuilds the list of the DOM it selects in (the layout window
                    // does): a present, not a second rebuild of the window's.
                    if layout_window
                        .process_mouse_drag_for_selection(*start_position, *current_position)
                        .is_some()
                    {
                        return ProcessEventResult::ShouldReRenderCurrentWindow;
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::ApplySelectionOp {
                target,
                op,
                seat_id,
            } => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    // Apply selection op to the specified key seat's caret.
                    if layout_window.apply_selection_op_for_seat(*seat_id, *target, op) {
                        return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                    }
                }
                ProcessEventResult::DoNothing
            }

            // === Keyboard Shortcuts ===
            SystemChange::CopyToClipboard => {
                if let Some(layout_window) = self.get_layout_window() {
                    // Copy from the active editing DOM rather than assuming `DomId::ROOT_ID`.
                    let dom_id = layout_window
                        .text_edit_manager
                        .get_editing_dom_id()
                        .unwrap_or(DomId { inner: 0 });
                    let clipboard_content =
                        layout_window.get_selected_content_for_clipboard(&dom_id);
                    log_debug!(
                        super::debug_server::LogCategory::Resources,
                        "[copy] editing_dom={:?} extracted={}",
                        dom_id,
                        clipboard_content.is_some()
                    );
                    if let Some(clipboard_content) = clipboard_content {
                        match clipboard_content_to_payload(&clipboard_content) {
                            Some(payload) => {
                                self.write_clipboard_payload(&payload);
                            }
                            None => {
                                log_debug!(
                                    super::debug_server::LogCategory::Resources,
                                    "[copy] extracted content produced NO payload — nothing \
                                     written to the OS clipboard"
                                );
                            }
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::CutToClipboard { target } => {
                let mut affected = false;
                // Extract clipboard payload before mutably borrowing the window to write it (Wayland routes via window).
                let payload = self.get_layout_window_mut().and_then(|layout_window| {
                    // Cut from the active editing DOM (see `CopyToClipboard` above).
                    let dom_id = layout_window
                        .text_edit_manager
                        .get_editing_dom_id()
                        .unwrap_or(DomId { inner: 0 });
                    layout_window
                        .get_selected_content_for_clipboard(&dom_id)
                        .as_ref()
                        .and_then(clipboard_content_to_payload)
                });
                let committed = payload.is_some_and(|p| self.write_clipboard_payload(&p));
                if committed {
                    if let Some(layout_window) = self.get_layout_window_mut() {
                        // Cross-block cut: the copy above already joined the
                        // multi-paragraph text; the delete is the atomic
                        // replace-merge changeset.
                        let deleted = if layout_window
                            .text_edit_manager
                            .get_cross_block_selection()
                            .is_some()
                        {
                            layout_window.delete_cross_block_selection().is_some()
                        } else {
                            layout_window.delete_selection(*target, false).is_some()
                        };
                        if deleted {
                            affected = true;
                        }
                    }
                }
                if affected {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            SystemChange::PasteFromClipboard => {
                // Read clipboard before borrowing `layout_window` (Wayland reads through `self`).
                let pasted = self
                    .read_clipboard_payload()
                    .as_ref()
                    .and_then(payload_to_clipboard_content);
                if let Some(layout_window) = self.get_layout_window_mut() {
                    if let Some(clipboard_content) = pasted {
                        // Delegate paste handling to `LayoutWindow::paste_clipboard_content`.
                        use azul_layout::window::PasteOutcome;
                        return match layout_window.paste_clipboard_content(&clipboard_content) {
                            PasteOutcome::Nothing => ProcessEventResult::DoNothing,
                            PasteOutcome::Text => {
                                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                            }
                            PasteOutcome::Structural => {
                                ProcessEventResult::ShouldIncrementalRelayout
                            }
                        };
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::SelectAllText => {
                // Ctrl+A over the focused editing host, every block of it:
                // `LayoutWindow::select_all_text`, where layout tests reach it.
                let Some(lw) = self.get_layout_window_mut() else {
                    return ProcessEventResult::DoNothing;
                };
                let Some(focused_node) = lw.focus_manager.focused_node else {
                    return ProcessEventResult::DoNothing;
                };
                let selected = lw.select_all_text(focused_node);
                log_debug!(
                    super::debug_server::LogCategory::Layout,
                    "[select-all] focus {:?} -> selected: {}",
                    focused_node,
                    selected
                );
                if selected {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            SystemChange::UndoTextEdit { target } => {
                // The primary's text undo, its caret put back where the edit
                // found it: `LayoutWindow::undo_text_edit`, the body the e2e
                // runner calls too.
                let Some(layout_window) = self.get_layout_window_mut() else {
                    return ProcessEventResult::DoNothing;
                };
                if layout_window.undo_text_edit(*target) {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            SystemChange::RedoTextEdit { target } => {
                let Some(layout_window) = self.get_layout_window_mut() else {
                    return ProcessEventResult::DoNothing;
                };
                if layout_window.redo_text_edit(*target) {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            SystemChange::SeatShortcut {
                seat_id,
                target,
                shortcut,
            } => {
                // Non-primary seat shortcuts act only on that seat's caret and node without touching primary state.
                use azul_core::events::KeyboardShortcut;
                // Hoisted past the mutable layout-window borrow: a Wayland
                // copy or paste is routed on the window that asked.
                match shortcut {
                    KeyboardShortcut::SelectAll => {
                        let Some(layout_window) = self.get_layout_window_mut() else {
                            return ProcessEventResult::DoNothing;
                        };
                        if layout_window.select_all_for_seat(*seat_id, *target) {
                            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                        } else {
                            ProcessEventResult::DoNothing
                        }
                    }
                    KeyboardShortcut::Copy | KeyboardShortcut::Cut => {
                        // Extract formatted seat selection before publishing via `self`.
                        let payload = self
                            .get_layout_window_mut()
                            .and_then(|lw| lw.seat_selected_content_for_clipboard(*seat_id))
                            .as_ref()
                            .and_then(clipboard_content_to_payload);
                        let Some(payload) = payload else {
                            return ProcessEventResult::DoNothing;
                        };
                        let committed = self.write_clipboard_payload(&payload);
                        if !committed || matches!(shortcut, KeyboardShortcut::Copy) {
                            return ProcessEventResult::DoNothing;
                        }
                        let Some(layout_window) = self.get_layout_window_mut() else {
                            return ProcessEventResult::DoNothing;
                        };
                        // Cut: the seat's Delete op removes its (anchored) selection.
                        let delete = azul_core::events::SelectionOp::new(
                            azul_core::events::SelectionDirection::Backward,
                            azul_core::events::SelectionStep::Character,
                            azul_core::events::SelectionMode::Delete,
                        );
                        if layout_window.apply_selection_op_for_seat(*seat_id, *target, &delete) {
                            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                        } else {
                            ProcessEventResult::DoNothing
                        }
                    }
                    KeyboardShortcut::Paste => {
                        let pasted = self
                            .read_clipboard_payload()
                            .as_ref()
                            .and_then(payload_to_clipboard_content);
                        let Some(clipboard_content) = pasted else {
                            return ProcessEventResult::DoNothing;
                        };
                        let Some(layout_window) = self.get_layout_window_mut() else {
                            return ProcessEventResult::DoNothing;
                        };
                        let text = clipboard_content.plain_text.as_str().to_string();
                        // The styled content is readable by the app's paste
                        // handler (`get_clipboard_content`), as for the primary.
                        layout_window
                            .clipboard_manager
                            .set_paste_content(clipboard_content);
                        let affected = layout_window.record_text_input_for_seat(*seat_id, &text);
                        if affected.is_empty() {
                            ProcessEventResult::DoNothing
                        } else {
                            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                        }
                    }
                    KeyboardShortcut::Undo => {
                        let Some(layout_window) = self.get_layout_window_mut() else {
                            return ProcessEventResult::DoNothing;
                        };
                        match layout_window.undo_text_edit_for_seat(*target, *seat_id) {
                            Some(restore) => {
                                let (cursor, anchor) = match (restore.range, restore.cursor) {
                                    (Some(range), _) => (range.end, Some(range.start)),
                                    (None, Some(cursor)) => (cursor, None),
                                    (None, None) => {
                                        return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                                    }
                                };
                                // The seat's caret goes back into the block its
                                // edit was in.
                                let block = layout_window
                                    .text_edit_manager
                                    .seat_caret(*seat_id)
                                    .filter(|c| c.node == *target)
                                    .map(|c| c.block)
                                    .or_else(|| layout_window.text_block_named_by(*target));
                                if let Some(block) = block {
                                    layout_window.text_edit_manager.set_seat_selection(
                                        *seat_id, *target, block, cursor, anchor,
                                    );
                                }
                                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                            }
                            None => ProcessEventResult::DoNothing,
                        }
                    }
                    KeyboardShortcut::Redo => {
                        let Some(layout_window) = self.get_layout_window_mut() else {
                            return ProcessEventResult::DoNothing;
                        };
                        if layout_window.redo_text_edit_for_seat(*target, *seat_id) {
                            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                        } else {
                            ProcessEventResult::DoNothing
                        }
                    }
                }
            }

            SystemChange::AddCursorAtClick { position } => {
                // Ctrl+Click: run `process_mouse_click_for_selection` then merge back the prior cursors.
                if let Some(layout_window) = self.get_layout_window_mut() {
                    // Save existing multi-cursor selections
                    let old_selections = layout_window
                        .text_edit_manager
                        .multi_cursor
                        .as_ref()
                        .map(|mc| mc.selections.clone())
                        .unwrap_or_default();
                    let old_block = layout_window
                        .text_edit_manager
                        .multi_cursor
                        .as_ref()
                        .map(|mc| mc.block);

                    // `time_ms` is unused because multi-click count now lives on `gesture_drag_manager`.
                    layout_window.process_mouse_click_for_selection(*position, 0);

                    // Now add back the old cursors
                    if let Some(ref mut mc) = layout_window.text_edit_manager.multi_cursor {
                        // Only merge if the text block matches (the old
                        // carets index the same runs)
                        if old_block == Some(mc.block) {
                            // The new cursor is already in mc.selections[0].
                            // Prepend the old selections.
                            let new_cursor = mc.selections.clone();
                            mc.selections = old_selections;
                            mc.selections.extend(new_cursor);
                            mc.merge_overlapping();
                        }
                    }

                    return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::SelectNextOccurrence { target } => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    if layout_window.select_next_occurrence() {
                        return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                    }
                }
                ProcessEventResult::DoNothing
            }

            // === Text Input ===
            SystemChange::ApplyPendingTextInput => ProcessEventResult::DoNothing,

            SystemChange::ApplyTextChangeset => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    let changeset_result = layout_window.apply_text_changeset();
                    if !changeset_result.dirty_nodes.is_empty() {
                        if changeset_result.needs_relayout {
                            return ProcessEventResult::ShouldIncrementalRelayout;
                        }
                        return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                    }
                }
                ProcessEventResult::DoNothing
            }

            // === Drag & Drop ===
            SystemChange::ActivateNodeDrag { dom_id, node_id } => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    let drag_data = azul_core::drag::DragData::new();
                    layout_window
                        .gesture_drag_manager
                        .activate_node_drag(*dom_id, *node_id, drag_data, None);
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            SystemChange::ActivateWindowDrag => {
                let win_pos = self.get_current_window_state().position;
                if let Some(layout_window) = self.get_layout_window_mut() {
                    layout_window
                        .gesture_drag_manager
                        .activate_window_drag(win_pos, None);
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::InitDragVisualState => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    // Raise `:dragging` on the dragged node; `update_drag_visual` sets the drag image on first move.
                    if let Some(ctx) = layout_window.gesture_drag_manager.get_drag_context() {
                        if let Some(node_drag) = ctx.as_node_drag() {
                            let dom_id = node_drag.dom_id;
                            let node_id = node_drag.node_id;

                            if let Some(layout_result) =
                                layout_window.layout_results.get_mut(&dom_id)
                            {
                                let mut styled_nodes =
                                    layout_result.styled_dom.styled_nodes.as_container_mut();
                                if let Some(styled_node) = styled_nodes.get_mut(node_id) {
                                    styled_node.styled_node_state.dragging = true;
                                }
                            }
                            // The rules that read `:dragging` left of their subject see it
                            // now, and the list shows what they restyled.
                            if recascade_for_a_drag_state(
                                layout_window,
                                dom_id,
                                azul_css::dynamic_selector::PseudoStateType::Dragging,
                            ) {
                                return repaint_restyled_dom(layout_window, dom_id);
                            }
                        }
                    }
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            SystemChange::SetDragOverState { target, active } => {
                if let Some(target_node_id) = target.node.into_crate_internal() {
                    if let Some(layout_window) = self.get_layout_window_mut() {
                        let written = layout_window
                            .layout_results
                            .get_mut(&target.dom)
                            .is_some_and(|layout_result| {
                                let mut styled_nodes =
                                    layout_result.styled_dom.styled_nodes.as_container_mut();
                                match styled_nodes.get_mut(target_node_id) {
                                    Some(styled_node) => {
                                        styled_node.styled_node_state.drag_over = *active;
                                        true
                                    }
                                    None => false,
                                }
                            });
                        if written {
                            // As for `:dragging`: a rule with `:drag-over` left of its
                            // subject is cascaded when the state is written.
                            if recascade_for_a_drag_state(
                                layout_window,
                                target.dom,
                                azul_css::dynamic_selector::PseudoStateType::DragOver,
                            ) {
                                return repaint_restyled_dom(layout_window, target.dom);
                            }
                            return ProcessEventResult::ShouldReRenderCurrentWindow;
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::UpdateDropTarget { target } => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    if let Some(ctx) = layout_window.gesture_drag_manager.get_drag_context_mut() {
                        if let Some(node_drag) = ctx.as_node_drag_mut() {
                            node_drag.previous_drop_target = node_drag.current_drop_target;
                            node_drag.current_drop_target =
                                azul_core::dom::OptionDomNodeId::Some(*target);
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::UpdateDragGpuTransform => match self.get_layout_window_mut() {
                // The drag image or the dragged node follows the pointer
                // through the GPU values; the first move rebuilds the list.
                Some(layout_window) => layout_window.update_drag_visual(),
                None => ProcessEventResult::DoNothing,
            },

            SystemChange::DeactivateDrag => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    // Clear :dragging pseudo-state
                    if let Some(ctx) = layout_window.gesture_drag_manager.get_drag_context() {
                        if let Some(node_drag) = ctx.as_node_drag() {
                            let dom_id = node_drag.dom_id;
                            let node_id = node_drag.node_id;
                            if let Some(layout_result) =
                                layout_window.layout_results.get_mut(&dom_id)
                            {
                                let mut styled_nodes =
                                    layout_result.styled_dom.styled_nodes.as_container_mut();
                                if let Some(styled_node) = styled_nodes.get_mut(node_id) {
                                    styled_node.styled_node_state.dragging = false;
                                }
                            }
                        }
                    }

                    // Clear :drag-over on current drop target
                    if let Some(ctx) = layout_window.gesture_drag_manager.get_drag_context() {
                        if let Some(node_drag) = ctx.as_node_drag() {
                            if let azul_core::dom::OptionDomNodeId::Some(drop_target) =
                                &node_drag.current_drop_target
                            {
                                let dom_id = drop_target.dom;
                                if let Some(target_node_id) = drop_target.node.into_crate_internal()
                                {
                                    if let Some(layout_result) =
                                        layout_window.layout_results.get_mut(&dom_id)
                                    {
                                        let mut styled_nodes = layout_result
                                            .styled_dom
                                            .styled_nodes
                                            .as_container_mut();
                                        if let Some(styled_node) =
                                            styled_nodes.get_mut(target_node_id)
                                        {
                                            styled_node.styled_node_state.drag_over = false;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // The rules that read a drag state left of their subject held by
                    // the states that just went: cascaded again, and their list built.
                    let dragged_in = layout_window
                        .gesture_drag_manager
                        .get_drag_context()
                        .and_then(|ctx| ctx.as_node_drag())
                        .map(|node_drag| {
                            (
                                node_drag.dom_id,
                                match &node_drag.current_drop_target {
                                    azul_core::dom::OptionDomNodeId::Some(target) => {
                                        Some(target.dom)
                                    }
                                    azul_core::dom::OptionDomNodeId::None => None,
                                },
                            )
                        });
                    if let Some((source_dom, target_dom)) = dragged_in {
                        use azul_css::dynamic_selector::PseudoStateType;
                        if recascade_for_a_drag_state(
                            layout_window,
                            source_dom,
                            PseudoStateType::Dragging,
                        ) {
                            layout_window.regenerate_display_list_for_dom(source_dom);
                        }
                        if let Some(target_dom) = target_dom {
                            if recascade_for_a_drag_state(
                                layout_window,
                                target_dom,
                                PseudoStateType::DragOver,
                            ) {
                                layout_window.regenerate_display_list_for_dom(target_dom);
                            }
                        }
                    }

                    // What followed the pointer is painted where layout put
                    // it again (the :dragging restyle rebuilds the list).
                    layout_window.end_drag_visual();

                    // End drag session
                    if layout_window.gesture_drag_manager.is_dragging() {
                        layout_window.gesture_drag_manager.end_drag();
                    }
                }
                ProcessEventResult::ShouldReRenderCurrentWindow
            }

            // === Focus ===
            SystemChange::SetFocus {
                new_focus,
                old_focus,
                visible,
            } => {
                let mut result = ProcessEventResult::ShouldReRenderCurrentWindow;

                let timer_action = if let Some(layout_window) = self.get_layout_window_mut() {
                    // Track visibility change so even same-node focus-ring modality switches rebuild the display list.
                    let visibility_changed =
                        layout_window.focus_manager.focus_is_visible != *visible;
                    // Apply `:focus-visible` modality before restyling so the rebuilt display list emits the ring.
                    layout_window
                        .focus_manager
                        .set_focused_node_with_visibility(*new_focus, *visible);

                    // Scroll newly focused node into view
                    if let Some(focus_node) = new_focus {
                        use azul_layout::managers::scroll_into_view::ScrollIntoViewOptions;
                        let now = azul_core::task::Instant::now();
                        layout_window.scroll_node_into_view(
                            *focus_node,
                            ScrollIntoViewOptions::nearest(),
                            now,
                        );
                    }

                    // Handle cursor blink timer
                    let window_state = layout_window.current_window_state.clone();
                    let timer_action = layout_window
                        .handle_focus_change_for_cursor_blink(*new_focus, &window_state);

                    // Restyle old and new focus nodes (compared as `DomNodeId` to distinguish DOMs).
                    if old_focus != new_focus {
                        let restyle_result =
                            apply_focus_restyle(layout_window, *old_focus, *new_focus);
                        result = result.max(restyle_result);
                    } else if visibility_changed {
                        // Same node with flipped `:focus-visible` modality: rebuild the display list for the ring.
                        if let Some(focus_node) = *new_focus {
                            let seen = match (
                                focus_node.node.into_crate_internal(),
                                layout_window.layout_results.get_mut(&focus_node.dom),
                            ) {
                                (Some(node), Some(lr)) => {
                                    Some(lr.styled_dom.restyle_on_focus_visibility(node, *visible))
                                }
                                _ => None,
                            };
                            if let Some(seen) = seen {
                                stage_css_dirty(layout_window, focus_node.dom, &seen);
                                if seen.needs_layout {
                                    result =
                                        result.max(ProcessEventResult::ShouldIncrementalRelayout);
                                }
                            }
                            layout_window.regenerate_display_list_for_dom(focus_node.dom);
                        }
                        result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
                    }

                    Some(timer_action)
                } else {
                    None
                };

                // Apply timer action outside layout_window borrow
                if let Some(timer_action) = timer_action {
                    match timer_action {
                        azul_layout::CursorBlinkTimerAction::Start(timer) => {
                            self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                            request_soft_keyboard_shared(self.get_layout_window_mut(), true);
                        }
                        azul_layout::CursorBlinkTimerAction::Restart(timer) => {
                            self.stop_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id);
                            self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                            request_soft_keyboard_shared(self.get_layout_window_mut(), true);
                        }
                        azul_layout::CursorBlinkTimerAction::Stop => {
                            self.stop_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id);
                            request_soft_keyboard_shared(self.get_layout_window_mut(), false);
                        }
                        azul_layout::CursorBlinkTimerAction::NoChange => {}
                    }
                }

                result
            }

            SystemChange::SetSeatFocus {
                seat_id,
                new_focus,
                old_focus,
            } => {
                // Move non-primary seat focus and scroll into view (primary caret/blink/keyboard remain untouched).
                match self.get_layout_window_mut() {
                    Some(layout_window) if old_focus != new_focus => {
                        layout_window
                            .focus_manager
                            .set_focused_node_for(*seat_id, *new_focus);
                        if let Some(focus_node) = new_focus {
                            use azul_layout::managers::scroll_into_view::ScrollIntoViewOptions;
                            let now = azul_core::task::Instant::now();
                            layout_window.scroll_node_into_view(
                                *focus_node,
                                ScrollIntoViewOptions::nearest(),
                                now,
                            );
                        }
                        // Restyle `:seat-focus` across affected DOMs.
                        let r = apply_seat_focus_restyle(layout_window, *old_focus, *new_focus);
                        r.max(ProcessEventResult::ShouldReRenderCurrentWindow)
                    }
                    _ => ProcessEventResult::DoNothing,
                }
            }

            SystemChange::ClearAllSelections => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    // Clear all selections by collapsing ranges to cursors
                    if let Some(ref mut mc) = layout_window.text_edit_manager.multi_cursor {
                        if let Some(cursor) = mc.get_primary_cursor() {
                            mc.set_single_cursor(cursor);
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::FinalizePendingFocusChanges => {
                // Drain deferred pre-layout focus target first and start its OS blink timer.
                let deferred_blink = self
                    .get_layout_window_mut()
                    .and_then(LayoutWindow::drain_deferred_focus_target);
                if let Some(timer) = deferred_blink {
                    if let Some(lw) = self.get_layout_window_mut() {
                        lw.timers
                            .insert(azul_core::task::CURSOR_BLINK_TIMER_ID, timer.clone());
                    }
                    self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                }

                // Also start any blink timer already seeded into the engine map by the initial layout tail.
                let unarmed = self
                    .get_layout_window_mut()
                    .and_then(LayoutWindow::take_unarmed_blink_timer);
                if let Some(timer) = unarmed {
                    self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                }

                // New caret sessions add a `CursorRect` to the display list and require a display-list update.
                let mut session_created = false;
                let timer_creation_needed =
                    if let Some(layout_window) = self.get_layout_window_mut() {
                        let needs_init = layout_window.focus_manager.needs_cursor_initialization();
                        if needs_init {
                            let cursor_initialized = layout_window.finalize_pending_focus_changes();
                            session_created = cursor_initialized;
                            if cursor_initialized {
                                if !layout_window
                                    .text_edit_manager
                                    .blink
                                    .is_blink_timer_active()
                                {
                                    layout_window
                                        .text_edit_manager
                                        .blink
                                        .set_blink_timer_active(true);
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };

                if timer_creation_needed {
                    let timer = if let Some(layout_window) = self.get_layout_window() {
                        let current_window_state = self.get_current_window_state();
                        Some(layout_window.create_cursor_blink_timer(current_window_state))
                    } else {
                        None
                    };
                    if let Some(timer) = timer {
                        self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                    }
                }
                if session_created {
                    ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                } else if timer_creation_needed {
                    ProcessEventResult::ShouldReRenderCurrentWindow
                } else {
                    ProcessEventResult::DoNothing
                }
            }

            // === Scroll ===
            SystemChange::ScrollSelectionIntoView => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    use azul_layout::managers::scroll_state::RevealRequest;

                    let request =
                        if let Some(_focused_node) = layout_window.focus_manager.focused_node {
                            let has_range = layout_window
                                .text_edit_manager
                                .multi_cursor
                                .as_ref()
                                .map(|mc| {
                                    // Check only the local user's ranges so peer selections do not enable Cut.
                                    mc.local_selections().any(|s| {
                                        matches!(
                                            &s.selection,
                                            azul_core::selection::Selection::Range(_)
                                        )
                                    })
                                })
                                .unwrap_or(false);
                            if has_range {
                                RevealRequest::Selection
                            } else {
                                RevealRequest::Caret
                            }
                        } else {
                            return ProcessEventResult::DoNothing;
                        };

                    // Reveal the cursor/selection for this input now, consuming the pending request.
                    layout_window.reveal_for_input(request);
                    return ProcessEventResult::ShouldUpdateDisplayListCurrentWindow;
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::ScrollNodeIntoView { target } => {
                if let Some(layout_window) = self.get_layout_window_mut() {
                    use azul_layout::managers::scroll_into_view::ScrollIntoViewOptions;
                    let now = azul_core::task::Instant::now();
                    layout_window.scroll_node_into_view(
                        *target,
                        ScrollIntoViewOptions::nearest(),
                        now,
                    );
                    return ProcessEventResult::ShouldReRenderCurrentWindow;
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::ScrollCursorIntoViewAfterTextInput => {
                // Honor pending `RevealRequest`s for custom post-filters without scrolling on unrelated passes.
                if let Some(layout_window) = self.get_layout_window_mut() {
                    if layout_window.perform_pending_reveal(false) {
                        return ProcessEventResult::ShouldReRenderCurrentWindow;
                    }
                }
                ProcessEventResult::DoNothing
            }

            // === Auto-Scroll Timer ===
            SystemChange::StartAutoScrollTimer => {
                if let Some(layout_window) = self.get_layout_window() {
                    let timer_id = azul_core::task::DRAG_AUTOSCROLL_TIMER_ID;
                    if !layout_window.timers.contains_key(&timer_id) {
                        use azul_core::{
                            refany::RefAny,
                            task::{Duration as AzulDuration, SystemTimeDiff},
                        };
                        use azul_layout::timer::{Timer, TimerCallbackType};

                        const DEFAULT_REFRESH_RATE_HZ: u32 = 60;
                        let frame_time_nanos = 1_000_000_000 / DEFAULT_REFRESH_RATE_HZ;
                        let external = ExternalSystemCallbacks::rust_internal();

                        let timer = Timer::create(
                            RefAny::new(AutoScrollTimerState::default()),
                            auto_scroll_timer_callback as TimerCallbackType,
                            external.get_system_time_fn,
                        )
                        .with_interval(AzulDuration::System(
                            SystemTimeDiff {
                                secs: 0,
                                nanos: frame_time_nanos,
                            },
                        ));

                        if let Some(layout_window) = self.get_layout_window_mut() {
                            layout_window.add_timer(timer_id, timer.clone());
                            self.start_timer(azul_core::task::DRAG_AUTOSCROLL_TIMER_ID.id, timer);
                            return ProcessEventResult::ShouldReRenderCurrentWindow;
                        }
                    }
                }
                ProcessEventResult::DoNothing
            }

            SystemChange::StopAutoScrollTimer => {
                let timer_id = azul_core::task::DRAG_AUTOSCROLL_TIMER_ID;
                if let Some(layout_window) = self.get_layout_window_mut() {
                    if layout_window.timers.contains_key(&timer_id) {
                        layout_window.remove_timer(&timer_id);
                        self.stop_timer(azul_core::task::DRAG_AUTOSCROLL_TIMER_ID.id);
                    }
                }
                ProcessEventResult::DoNothing
            }
        }
    }

    // Provided: Hit Testing (Cross-Platform)

    /// Updates the hover manager with a layout-based hit test at `position`.
    fn update_hit_test_at(&mut self, position: LogicalPosition) {
        use azul_layout::managers::hover::InputPointId;

        // Single dispatch via CommonWindowState — handles GPU vs CPU internally
        let hit_test = self.get_common_mut().perform_hit_test(position);

        // Store hit test in hover manager
        if let Some(layout_window) = self.get_layout_window_mut() {
            layout_window
                .hover_manager
                .push_hit_test(InputPointId::Mouse, hit_test);
        }
    }

    /// Updates the hover manager for a non-primary pointer seat (folds `PRIMARY_POINTER_SEAT` to [`Self::update_hit_test_at`]).
    fn update_seat_hit_test_at(&mut self, seat_id: u64, position: LogicalPosition) {
        use azul_layout::managers::hover::InputPointId;
        let input_id = InputPointId::for_seat(seat_id);
        if input_id == InputPointId::Mouse {
            return self.update_hit_test_at(position);
        }
        let hit_test = self.get_common_mut().perform_hit_test(position);
        if let Some(layout_window) = self.get_layout_window_mut() {
            layout_window
                .hover_manager
                .push_hit_test(input_id, hit_test);
        }
    }

    // Provided: Callback Invocation (Cross-Platform)

    /// Returns the deepest node under the current drag gesture's press position, or `None` if no gesture is active.
    fn drag_source_node(&mut self) -> Option<azul_core::dom::DomNodeId> {
        let start = self.drag_press_position()?;
        let hit = self.get_common_mut().perform_hit_test(start);
        if self.app_settings().shell.hit_debug {
            for (dom_id, h) in &hit.hovered_nodes {
                let mut nodes: Vec<_> = h
                    .regular_hit_test_nodes
                    .iter()
                    .map(|(n, item)| (n.index(), item.hit_depth))
                    .collect();
                nodes.sort_by_key(|(_, d)| *d);
                eprintln!(
                    "[hit-debug] drag_source start={start:?} dom={dom_id:?} \
                     nodes(id,depth)={nodes:?}"
                );
                if let Some(tester) = self.get_common_mut().cpu_hit_tester.as_ref() {
                    for (n, _) in &nodes {
                        for (rect, chain, clips) in
                            tester.debug_entries_for(*dom_id, NodeId::new(*n))
                        {
                            eprintln!(
                                "[hit-debug]   node {n}: rect={rect:?} chain={chain} \
                                 clips={clips:?}"
                            );
                        }
                    }
                }
            }
        }
        // The front-most hit (by hit depth, not by NodeId: a grafted
        // inline-docked panel sits under a zone with a higher id).
        azul_layout::managers::hover::deepest_node_across_doms(&hit)
    }

    /// Where the current drag gesture was pressed (window-local).
    fn drag_press_position(&self) -> Option<LogicalPosition> {
        Some(
            self.get_layout_window()?
                .gesture_drag_manager
                .get_current_session()?
                .first_sample()?
                .position,
        )
    }

    /// Returns `true` if `target` or an ancestor declares `-azul-app-region: drag` (stopped by `no-drag` on a descendant).
    fn node_is_window_drag_region(&self, target: azul_core::dom::DomNodeId) -> bool {
        use azul_css::props::style::transform::StyleAppRegion;

        let Some(lw) = self.get_layout_window() else {
            return false;
        };
        let Some(lr) = lw.layout_results.get(&target.dom) else {
            return false;
        };
        let Some(mut node) = target.node.into_crate_internal() else {
            return false;
        };

        let hierarchy = lr.styled_dom.node_hierarchy.as_container();
        let states = lr.styled_dom.styled_nodes.as_container();
        for _ in 0..32 {
            // Bounded: a title bar is never 32 levels deep, and an unbounded
            // walk on a malformed tree would hang the event loop.
            let Some(sn) = states.get(node) else { break };
            match azul_layout::solver3::getters::get_app_region(
                &lr.styled_dom,
                node,
                &sn.styled_node_state,
            ) {
                azul_layout::solver3::getters::MultiValue::Exact(StyleAppRegion::Drag) => {
                    return true
                }
                azul_layout::solver3::getters::MultiValue::Exact(StyleAppRegion::NoDrag) => {
                    return false
                }
                _ => {}
            }
            match hierarchy.get(node).and_then(|h| h.parent_id()) {
                Some(parent) => node = parent,
                None => break,
            }
        }
        false
    }

    fn dispatch_events_propagated(
        &mut self,
        events: &[azul_core::events::SyntheticEvent],
    ) -> (ProcessEventResult, azul_core::callbacks::Update, bool, bool) {
        use azul_core::{
            callbacks::{CoreCallbackData, Update},
            dom::{DomId, NodeId as CoreNodeId},
            events::{EventFilter, EventPhase, SyntheticEvent},
            id::NodeId,
            styled_dom::NodeHierarchyItem,
        };

        // Handle `-azul-app-region: drag` (window drag on DragStart, maximize toggle on DoubleClick,
        // or transient tear-off drag inside `<transient-window>`).
        for ev in events {
            use azul_core::events::EventType;
            // An inline-docked panel grip updates the drag proxy during Drag and decides placement on DragEnd.
            let inline_tear_active = self
                .get_layout_window()
                .is_some_and(|lw| lw.inline_tear.is_some());
            if inline_tear_active {
                match ev.event_type {
                    EventType::Drag => {
                        // Move the child proxy window from the parent so the grip tracks the cursor.
                        if let Some(cursor) = self
                            .get_current_window_state()
                            .mouse_state
                            .cursor_position
                            .get_position()
                        {
                            let drive = self.get_layout_window().and_then(|lw| {
                                let (node, origin) = lw.inline_tear_origin_at(cursor)?;
                                let m = super::transient::inline_tear_mailbox(lw, node)?;
                                Some((m, origin))
                            });
                            if let Some((mailbox, origin)) = drive {
                                super::transient::drive_proxy(&mailbox, origin);
                                self.request_regeneration_all_windows();
                            }
                        }
                        continue;
                    }
                    EventType::DragEnd => {
                        let cursor = self
                            .get_current_window_state()
                            .mouse_state
                            .cursor_position
                            .get_position()
                            .unwrap_or(LogicalPosition::zero());
                        // Stop driving the proxy, then let the engine decide
                        // what the drop meant (dock back inline, re-dock onto
                        // another zone, or stay floating where it was dropped).
                        if let Some(mailbox) = self.get_layout_window().and_then(|lw| {
                            let node = lw.inline_tear?.node;
                            super::transient::inline_tear_mailbox(lw, node)
                        }) {
                            super::transient::release_proxy(&mailbox);
                        }
                        let changed = self
                            .get_layout_window_mut()
                            .is_some_and(|lw| lw.end_inline_tear(cursor));
                        if changed {
                            log_debug!(
                                super::debug_server::LogCategory::Window,
                                "[transient] inline panel dropped at {cursor:?}: re-laying out"
                            );
                        }
                        self.request_regeneration_all_windows();
                        continue;
                    }
                    _ => {}
                }
            }
            match ev.event_type {
                EventType::Drag
                    if super::transient::tear_drag_active(self.get_current_window_state()) =>
                {
                    let follows = self.window_follows_position_changes();
                    if let Some(position) =
                        super::transient::tear_drag_move(self.get_current_window_state(), follows)
                    {
                        self.get_common_mut()
                            .update_window_state(WindowStateSource::App, |ws| {
                                ws.position = position
                            });
                    }
                    continue;
                }
                EventType::DragEnd
                    if super::transient::tear_drag_active(self.get_current_window_state()) =>
                {
                    let follows = self.window_follows_position_changes();
                    if super::transient::tear_drag_end(self.get_current_window_state(), follows) {
                        log_debug!(
                            super::debug_server::LogCategory::Window,
                            "[transient] tear-off drag ended; reporting the drop to the parent"
                        );
                        self.request_regeneration_all_windows();
                    }
                    continue;
                }
                _ => {}
            }
            let is_drag_start = matches!(ev.event_type, EventType::DragStart);
            let is_double = matches!(ev.event_type, EventType::DoubleClick);
            if !(is_drag_start || is_double) {
                continue;
            }
            // Classify DragStart against the press-point node (`drag_source_node`) rather than current hover.
            let target = if is_drag_start {
                self.drag_source_node().unwrap_or(ev.target)
            } else {
                ev.target
            };
            let is_region = self.node_is_window_drag_region(target);
            log_debug!(
                super::debug_server::LogCategory::Input,
                "[app-region] {:?} on {:?} (drag region: {})",
                ev.event_type,
                target,
                is_region
            );
            if !is_region {
                continue;
            }
            if is_drag_start {
                let press = self.drag_press_position();
                if super::transient::tear_drag_begin(self.get_current_window_state(), press) {
                    log_debug!(
                        super::debug_server::LogCategory::Window,
                        "[transient] tear-off drag begins"
                    );
                    continue;
                }
                if super::transient::mailbox_of(self.get_current_window_state()).is_some() {
                    continue; // popups without tearoff ignore the drag strip
                }
                // Inline-docked panel grip: tear off the panel rather than the host window.
                let panel = target
                    .node
                    .into_crate_internal()
                    .filter(|_| target.dom == azul_core::dom::DomId::ROOT_ID)
                    .and_then(|n| {
                        self.get_layout_window()
                            .and_then(|lw| lw.inline_docked_panel_of(n))
                    });
                if let (Some(panel), Some(press)) = (panel, press) {
                    let began = self
                        .get_layout_window_mut()
                        .is_some_and(|lw| lw.begin_inline_tear(panel, press));
                    if began {
                        log_debug!(
                            super::debug_server::LogCategory::Window,
                            "[transient] inline panel {panel:?} tear-off drag begins"
                        );
                        // The panel tore off immediately: create its frameless
                        // proxy window now so it follows the cursor from the
                        // first move, not only once the pointer leaves us.
                        self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        continue;
                    }
                }
                self.hand_drag_to_window_manager();
            } else {
                // Double-click on a drag region toggles the frame, the way
                // double-clicking a native title bar does.
                let cur = self.get_common_mut().current_window_state().flags.frame;
                let next = if cur == azul_core::window::WindowFrame::Maximized {
                    azul_core::window::WindowFrame::Normal
                } else {
                    azul_core::window::WindowFrame::Maximized
                };
                // `flags` is OS-synced (see `os_synced_fields`), so update via `update_window_state`.
                self.get_common_mut()
                    .update_window_state(WindowStateSource::App, |ws| ws.flags.frame = next);
            }
        }

        // Internal struct to track a planned callback invocation
        #[derive(Clone)]
        struct PlannedInvocation {
            dom_id: DomId,
            node_id: NodeId,
            callback_data: CoreCallbackData,
            /// Event type this callback handles (`preventDefault` vetoes only this event).
            event_type: azul_core::events::EventType,
            /// Pointer seat for this event; `capture_pointer` calls bind to this seat.
            seat_id: u64,
            /// Which of the pass's events (its index in `events`) this
            /// callback answers: propagation is controlled per event.
            event_index: usize,
        }

        // Phase 1: Build dispatch plan (read-only access to layout_window)
        let planned_callbacks: Vec<PlannedInvocation> = {
            let layout_window = match self.get_layout_window() {
                Some(lw) => lw,
                None => return (ProcessEventResult::DoNothing, Update::DoNothing, false, false),
            };

            let focused_node = layout_window.focus_manager.get_focused_node().cloned();
            let mut planned = Vec::new();

            for (event_index, event) in events.iter().enumerate() {
                let event_filters =
                    azul_core::events::event_type_to_filters(event.event_type, &event.data);

                for filter in &event_filters {
                    match filter {
                        EventFilter::Hover(_) => {
                            // W3C Capture -> Target -> Bubble propagation across DOMs (continuing from a VirtualView root to its host).
                            let layout_results = &layout_window.layout_results;
                            let virtual_views = &layout_window.virtual_view_manager;
                            let reached = azul_core::events::hover_callbacks_along_paths(
                                event,
                                *filter,
                                layout_window.event_pointer_target(event),
                                &|dom| layout_results.get(&dom).map(|lr| &lr.styled_dom),
                                &|dom| virtual_views.host_of_nested_dom(dom),
                            );
                            for (at, callback_data) in reached {
                                let Some(node_id) = at.node.into_crate_internal() else {
                                    continue;
                                };
                                planned.push(PlannedInvocation {
                                    dom_id: at.dom,
                                    node_id,
                                    callback_data,
                                    event_type: event.event_type,
                                    seat_id: azul_layout::managers::hover::seat_of_event(event),
                                    event_index,
                                });
                            }
                        }
                        EventFilter::Focus(_) => {
                            // Target focus events to the originating seat's focus, except focus-transition
                            // events (`Blur`, `FocusOut`, `Change`, `Focus`, `FocusIn`) which name their own node.
                            let event_seat = azul_layout::managers::hover::seat_of_event(event);
                            let seat_focus = if is_focus_transition(event.event_type) {
                                Some(event.target)
                            } else if event_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                                focused_node
                            } else {
                                layout_window.focus_manager.focused_node_for(event_seat)
                            };
                            if let Some(ref focused) = seat_focus {
                                let dom_id = focused.dom;
                                if let Some(node_id) = focused.node.into_crate_internal() {
                                    if let Some(lr) = layout_window.layout_results.get(&dom_id) {
                                        let ndc = lr.styled_dom.node_data.as_container();
                                        if let Some(nd) = ndc.get(node_id) {
                                            for cb in nd.get_callbacks().as_ref().iter() {
                                                if cb.event == *filter {
                                                    planned.push(PlannedInvocation {
                                                        dom_id,
                                                        node_id,
                                                        callback_data: cb.clone(),
                                                        event_type: event.event_type,
                                                        seat_id: azul_layout::managers::hover::seat_of_event(event),
                                                        event_index,
                                                    });
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        EventFilter::Window(window_filter) => {
                            // Dispatch window events to registered nodes from `nodes_with_window_callbacks` when `window_listener_hears` matches.
                            if !azul_core::events::window_listener_hears(*window_filter, event) {
                                continue;
                            }
                            // Keys: on a window with one surface the popups are IN this window,
                            // and who hears a key is the engine's call (the top overlay holds the
                            // keyboard; a closed one hears nothing).
                            let is_key = matches!(
                                window_filter,
                                azul_core::events::WindowEventFilter::TextInput
                                    | azul_core::events::WindowEventFilter::VirtualKeyDown
                                    | azul_core::events::WindowEventFilter::VirtualKeyUp
                            );
                            for (dom_id, lr) in &layout_window.layout_results {
                                let ndc = lr.styled_dom.node_data.as_container();
                                for node_id in nodes_listening_to_window_events(&lr.styled_dom) {
                                    if is_key
                                        && !layout_window.key_listener_hears(
                                            *dom_id,
                                            node_id,
                                            self.get_current_window_state(),
                                        )
                                    {
                                        continue;
                                    }
                                    if let Some(nd) = ndc.get(node_id) {
                                        for cb in nd.get_callbacks().as_ref().iter() {
                                            if cb.event == *filter {
                                                planned.push(PlannedInvocation {
                                                    dom_id: *dom_id,
                                                    node_id,
                                                    callback_data: cb.clone(),
                                                    event_type: event.event_type,
                                                    seat_id:
                                                        azul_layout::managers::hover::seat_of_event(
                                                            event,
                                                        ),
                                                    event_index,
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        EventFilter::External(_) | EventFilter::Application(_) => {
                            // Fire Application/External events (e.g., media state) on all matching nodes.
                            for (dom_id, lr) in &layout_window.layout_results {
                                let ndc = lr.styled_dom.node_data.as_container();
                                for node_idx in 0..ndc.len() {
                                    let node_id = NodeId::new(node_idx);
                                    if let Some(nd) = ndc.get(node_id) {
                                        for cb in nd.get_callbacks().as_ref().iter() {
                                            if cb.event == *filter {
                                                planned.push(PlannedInvocation {
                                                    dom_id: *dom_id,
                                                    node_id,
                                                    callback_data: cb.clone(),
                                                    event_type: event.event_type,
                                                    seat_id:
                                                        azul_layout::managers::hover::seat_of_event(
                                                            event,
                                                        ),
                                                    event_index,
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        EventFilter::Component(_) => {
                            // Lifecycle events (Mount/Unmount/Update/Resize) fire only on `event.target` with no propagation.
                            let dom_id = event.target.dom;
                            let Some(node_id) = event.target.node.into_crate_internal() else {
                                continue;
                            };
                            let Some(lr) = layout_window.layout_results.get(&dom_id) else {
                                continue;
                            };
                            let ndc = lr.styled_dom.node_data.as_container();
                            let Some(nd) = ndc.get(node_id) else {
                                continue;
                            };
                            for cb in nd.get_callbacks().as_ref().iter() {
                                if cb.event == *filter {
                                    planned.push(PlannedInvocation {
                                        dom_id,
                                        node_id,
                                        callback_data: cb.clone(),
                                        event_type: event.event_type,
                                        seat_id: azul_layout::managers::hover::seat_of_event(event),
                                        event_index,
                                    });
                                }
                            }
                        }
                    }
                }
            }

            planned
        };

        // Phase 2: Invoke planned callbacks (mutable access)
        if planned_callbacks.is_empty() {
            return (ProcessEventResult::DoNothing, Update::DoNothing, false, false);
        }

        let borrows = self.prepare_callback_invocation();
        let mut all_updates: Vec<Update> = Vec::new();
        let mut all_changes: Vec<azul_layout::callbacks::CallbackChange> = Vec::new();
        // Lifecycle-started timers to bind to their owner node after `AddTimer` applies.
        let mut node_timers: Vec<(azul_core::task::TimerId, azul_core::dom::DomNodeId)> =
            Vec::new();
        let mut any_prevent_default = false;
        // Track `preventDefault` per event type so vetoing a key does not cancel a simultaneous wheel scroll.
        let mut prevented_event_types: alloc::collections::BTreeSet<azul_core::events::EventType> =
            alloc::collections::BTreeSet::new();

        // Track W3C propagation flags per event index (stop_propagation skips other nodes; stop_immediate_propagation halts all remaining handlers).
        let mut propagation_stopped = false;
        let mut propagation_stopped_node: Option<(DomId, NodeId)> = None;
        let mut immediately_stopped = false;
        let mut current_event: Option<usize> = None;
        // The first callback of this dispatch that answered a refresh: the window's next layout pass names it.
        let mut first_refresher: Option<RefreshAsker> = None;

        for planned in planned_callbacks {
            if current_event != Some(planned.event_index) {
                current_event = Some(planned.event_index);
                propagation_stopped = false;
                propagation_stopped_node = None;
                immediately_stopped = false;
            }
            if immediately_stopped {
                continue;
            }
            if propagation_stopped
                && propagation_stopped_node
                    .is_none_or(|(dom, nid)| dom != planned.dom_id || nid != planned.node_id)
            {
                // The event crossed to a different node after stop_propagation → skip
                continue;
            }

            let mut callback = LayoutCallback::from_core(planned.callback_data.callback);
            // Set the event target so `info.get_hit_node()` — and thus
            // `open_menu_for_hit_node()` / `get_hit_node_rect()` — resolves to the
            // node the event was dispatched to (was a null node before).
            let hit_node = azul_core::dom::DomNodeId {
                dom: planned.dom_id,
                node: NodeHierarchyItemId::from_crate_internal(Some(planned.node_id)),
            };
            let (changes, update) = borrows.layout_window.invoke_single_callback_at(
                hit_node,
                &mut callback,
                &mut planned.callback_data.refany.clone(),
                &borrows.window_handle,
                borrows.gl_context_ptr,
                borrows.system_style.clone(),
                &ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );

            all_updates.push(update);
            if first_refresher.is_none() && update != Update::DoNothing {
                first_refresher = Some(RefreshAsker::Event {
                    event: planned.event_type,
                    node: hit_node,
                });
            }

            // Check propagation control in the changes
            let mut should_stop_immediate = false;
            let mut should_stop_propagation = false;
            for change in &changes {
                use azul_layout::callbacks::CallbackChange;
                match change {
                    CallbackChange::PreventDefault => {
                        any_prevent_default = true;
                        prevented_event_types.insert(planned.event_type);
                    }
                    CallbackChange::StopImmediatePropagation => {
                        should_stop_immediate = true;
                    }
                    CallbackChange::StopPropagation => {
                        should_stop_propagation = true;
                    }
                    _ => {}
                }
            }

            // Bind pointer captures to the event's seat and lifecycle threads/timers to the target node.
            let binds_threads = azul_layout::managers::thread_owner::binds_threads_to_node(
                &planned.callback_data.event,
            );
            // Its timers too (the map's tile sweep): they stop with the node.
            if binds_threads {
                for change in &changes {
                    if let azul_layout::callbacks::CallbackChange::AddTimer { timer_id, .. } =
                        change
                    {
                        node_timers.push((*timer_id, hit_node));
                    }
                }
            }
            all_changes.extend(changes.into_iter().map(|c| match c {
                azul_layout::callbacks::CallbackChange::CapturePointer { node, .. } => {
                    azul_layout::callbacks::CallbackChange::CapturePointer {
                        node,
                        seat_id: planned.seat_id,
                    }
                }
                azul_layout::callbacks::CallbackChange::AddThread {
                    thread_id,
                    thread,
                    owner: None,
                } if binds_threads => azul_layout::callbacks::CallbackChange::AddThread {
                    thread_id,
                    thread,
                    owner: Some(hit_node),
                },
                other => other,
            }));

            // stopPropagation: record that we should stop after remaining same-node handlers
            if should_stop_propagation && !propagation_stopped {
                propagation_stopped = true;
                propagation_stopped_node = Some((planned.dom_id, planned.node_id));
            }

            // stopImmediatePropagation: skip all remaining handlers for this event.
            if should_stop_immediate {
                immediately_stopped = true;
            }
        }

        // Drop borrows before calling apply_user_change on self
        drop(borrows);
        if let Some(asker) = first_refresher {
            self.get_common_mut().note_refresh_asker(asker);
        }

        // Apply all accumulated user changes, tracking max ProcessEventResult
        let mut changes_result = ProcessEventResult::DoNothing;
        for change in &all_changes {
            let r = self.apply_user_change(change);
            changes_result = changes_result.max(r);
        }
        if let Some(lw) = self.get_layout_window_mut() {
            for (timer_id, owner) in node_timers {
                // Only a timer that is still running: a later change of the
                // same pass may have removed it again.
                if lw.timers.contains_key(&timer_id) {
                    lw.thread_owners.bind_timer(timer_id, owner);
                }
            }
        }

        // Compute the maximum update level across all callbacks
        let merged_update = all_updates
            .iter()
            .copied()
            .fold(Update::DoNothing, |acc, u| acc.max(u));

        let scroll_prevented =
            prevented_event_types.contains(&azul_core::events::EventType::Scroll);
        (
            changes_result,
            merged_update,
            any_prevent_default,
            scroll_prevented,
        )
    }

    // Provided: Input Recording for Gesture Detection

    /// Opens, feeds, and closes gesture sessions for non-primary pointer seats from the `pointer_seats` state diff.
    fn feed_seat_gesture_sessions(&mut self) {
        use azul_core::window::{CursorPosition, WindowPosition};

        let previous_seats: azul_core::window::PointerSeatVec = self
            .get_previous_window_state()
            .as_ref()
            .map(|p| p.pointer_seats.clone())
            .unwrap_or_default();
        let current = self.get_current_window_state();
        let window_position = current.position;
        let screen_of = |p: LogicalPosition| match window_position {
            WindowPosition::Initialized(pos) => {
                LogicalPosition::new(pos.x as f32 + p.x, pos.y as f32 + p.y)
            }
            WindowPosition::Uninitialized | WindowPosition::RelativeToParentWindow(_) => p,
        };
        let buttons_of = |m: &azul_core::window::MouseState| -> u8 {
            u8::from(m.left_down)
                | (if m.right_down { 2 } else { 0 })
                | (if m.middle_down { 4 } else { 0 })
        };
        // (seat, position, buttons now, buttons before, moved)
        let mut edges: Vec<(u64, LogicalPosition, u8, u8, bool)> = Vec::new();
        let previous_seat = |id: u64| previous_seats.as_ref().iter().find(|s| s.seat_id == id);
        for seat in current.pointer_seats.as_ref() {
            let prev = previous_seat(seat.seat_id).map(|s| &s.state);
            let pos = match seat.state.cursor_position {
                CursorPosition::InWindow(p) => p,
                _ => continue,
            };
            let now_buttons = buttons_of(&seat.state);
            let before = prev.map_or(0, buttons_of);
            let moved = prev.is_none_or(|p| p.cursor_position.get_position() != Some(pos));
            edges.push((seat.seat_id, pos, now_buttons, before, moved));
        }
        for gone in previous_seats.as_ref() {
            if current.pointer_seat(gone.seat_id).is_some() {
                continue;
            }
            let pos = gone
                .state
                .cursor_position
                .get_position()
                .unwrap_or_else(LogicalPosition::zero);
            edges.push((gone.seat_id, pos, 0, buttons_of(&gone.state), false));
        }
        if edges.is_empty() {
            return;
        }
        #[cfg(feature = "std")]
        let now = azul_core::task::Instant::from(std::time::Instant::now());
        #[cfg(not(feature = "std"))]
        let now = azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0));
        let Some(lw) = self.get_layout_window_mut() else {
            return;
        };
        let manager = &mut lw.gesture_drag_manager;
        for (seat_id, pos, now_buttons, before_buttons, moved) in edges {
            if now_buttons != 0 && before_buttons == 0 {
                manager.seat_down(
                    seat_id,
                    pos,
                    now.clone(),
                    now_buttons,
                    window_position,
                    screen_of(pos),
                );
            } else if now_buttons == 0 && before_buttons != 0 {
                manager.seat_up(seat_id, pos, now.clone(), screen_of(pos));
            } else if now_buttons != 0 && moved {
                let _ = manager.seat_move(seat_id, pos, now.clone(), screen_of(pos));
            }
        }
    }

    fn record_input_sample(
        &mut self,
        position: LogicalPosition,
        button_state: u8,
        is_button_down: bool,
        is_button_up: bool,
        platform_screen_position: Option<LogicalPosition>,
    ) {
        // Capture window position before mutably borrowing `layout_window`.
        let window_position = self.get_current_window_state().position;

        // Compute screen-absolute cursor position (preferring native coords when supplied) so window-drag deltas do not jiggle.
        let screen_position = if let Some(native_screen_pos) = platform_screen_position {
            // Platform provided native screen coords (e.g. GetCursorPos on Win32,
            // x_root/y_root on X11) - these are always correct regardless of DPI.
            native_screen_pos
        } else {
            // Fallback: compute from window position + cursor local position.
            // Correct on macOS (both are in logical points).
            // On Wayland: window_position is Uninitialized → falls back to window-local.
            match window_position {
                azul_core::window::WindowPosition::Initialized(pos) => {
                    LogicalPosition::new(pos.x as f32 + position.x, pos.y as f32 + position.y)
                }
                // No reliable absolute origin → fall back to window-local coords.
                azul_core::window::WindowPosition::Uninitialized
                | azul_core::window::WindowPosition::RelativeToParentWindow(_) => position,
            }
        };

        // Get access to gesture manager
        let layout_window = match self.get_layout_window_mut() {
            Some(lw) => lw,
            None => return,
        };

        // Get current time (platform-specific, use system clock)
        #[cfg(feature = "std")]
        let current_time = azul_core::task::Instant::from(std::time::Instant::now());

        #[cfg(not(feature = "std"))]
        let current_time = azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0));

        let manager = &mut layout_window.gesture_drag_manager;

        // Record based on event type
        if is_button_down {
            // Start new input session — pass current window position and
            // screen-absolute cursor position for stable drag delta
            manager.start_input_session(
                position,
                current_time.clone(),
                button_state,
                window_position,
                screen_position,
            );
        } else if is_button_up {
            // End current session
            manager.end_current_session();
        } else {
            // Record ongoing movement
            manager.record_input_sample(
                position,
                current_time.clone(),
                button_state,
                screen_position,
            );
        }

        // Periodically clear old samples (every frame is fine)
        manager.clear_old_sessions(current_time);
    }

    /// Feeds primary-pointer gesture sessions for scripted state changes (`ModifyWindowState` / `QueueWindowStateSequence`);
    /// `was_down` indicates whether a button was already pressed before this change.
    fn record_scripted_pointer_sample(&mut self, was_down: bool) {
        let (position, buttons, is_down) = {
            let ms = &self.get_current_window_state().mouse_state;
            let Some(position) = ms.cursor_position.get_position() else {
                return;
            };
            let mut buttons = BUTTON_STATE_NONE;
            if ms.left_down {
                buttons |= BUTTON_STATE_LEFT;
            }
            if ms.right_down {
                buttons |= BUTTON_STATE_RIGHT;
            }
            if ms.middle_down {
                buttons |= BUTTON_STATE_MIDDLE;
            }
            (
                position,
                buttons,
                ms.left_down || ms.right_down || ms.middle_down,
            )
        };
        self.record_input_sample(
            position,
            buttons,
            is_down && !was_down,
            was_down && !is_down,
            None,
        );
    }

    // Provided: Event Processing (Cross-Platform)

    /// Applies an accessibility action from assistive technology to layout managers and returns
    /// a map of affected nodes to `(event_filters, needs_relayout)`.
    #[cfg(feature = "a11y")]
    fn record_accessibility_action(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        action: azul_core::dom::AccessibilityAction,
    ) -> BTreeMap<azul_core::dom::DomNodeId, (Vec<EventFilter>, bool)> {
        use std::collections::BTreeMap;

        let layout_window = match self.get_layout_window_mut() {
            Some(lw) => lw,
            None => return BTreeMap::new(),
        };

        // The injectable clock, not the wall clock: a11y-driven scroll and caret
        // timing must freeze with the rest of the engine under `freeze_test_clock`,
        // or no e2e scenario can assert on them.
        let now = azul_core::task::Instant::now();

        // Delegate to LayoutWindow's process_accessibility_action
        // This has direct mutable access to all managers and returns affected nodes
        layout_window.process_accessibility_action(dom_id, node_id, action, now)
    }

    /// Dispatches the synthetic events produced by `process_accessibility_action` through normal propagation.
    #[cfg(feature = "a11y")]
    fn dispatch_accessibility_events(
        &mut self,
        affected: &BTreeMap<azul_core::dom::DomNodeId, (Vec<EventFilter>, bool)>,
    ) -> azul_core::callbacks::Update {
        use azul_core::events::{
            EventData, EventSource, EventType, FocusEventFilter, HoverEventFilter, KeyModifiers,
            MouseButton, MouseEventData, SyntheticEvent,
        };

        let timestamp = azul_core::task::Instant::System(std::time::Instant::now().into());
        let mut events = Vec::new();
        for (node, (filters, _needs_relayout)) in affected {
            // Synthetic pointer events carry the node's centre as the cursor
            // position so callbacks that read it (get_cursor_relative_to_node)
            // see a sane in-bounds point.
            let centre = self
                .get_layout_window()
                .and_then(|lw| lw.get_node_layout_rect(*node))
                .map(|r| LogicalPosition {
                    x: r.origin.x + r.size.width / 2.0,
                    y: r.origin.y + r.size.height / 2.0,
                })
                .unwrap_or(LogicalPosition { x: 0.0, y: 0.0 });
            let mouse_data = || {
                EventData::Mouse(MouseEventData {
                    position: centre,
                    button: MouseButton::Left,
                    buttons: 0,
                    modifiers: KeyModifiers::default(),
                    ..Default::default()
                })
            };
            for f in filters {
                let (event_type, data) = match f {
                    // Map the Default accessibility action to Click so screen-reader activation triggers widgets.
                    EventFilter::Hover(HoverEventFilter::Click) => (EventType::Click, mouse_data()),
                    EventFilter::Hover(HoverEventFilter::MouseUp)
                    | EventFilter::Focus(FocusEventFilter::MouseUp) => {
                        (EventType::MouseUp, mouse_data())
                    }
                    EventFilter::Hover(HoverEventFilter::MouseDown)
                    | EventFilter::Focus(FocusEventFilter::MouseDown) => {
                        (EventType::MouseDown, mouse_data())
                    }
                    _ => continue,
                };
                events.push(SyntheticEvent::new(
                    event_type,
                    EventSource::Synthetic,
                    *node,
                    timestamp.clone(),
                    data,
                ));
            }
        }
        if events.is_empty() {
            return azul_core::callbacks::Update::DoNothing;
        }
        let (_, update, _, _) = self.dispatch_events_propagated(&events);
        update
    }

    /// Applies a batch of decoded accessibility actions and dispatches their callbacks; returns
    /// whether any action produced affected nodes (callers redraw on any non-empty batch).
    #[cfg(feature = "a11y")]
    fn dispatch_accessibility_actions(
        &mut self,
        actions: Vec<(DomId, NodeId, azul_core::dom::AccessibilityAction)>,
    ) -> bool {
        if actions.is_empty() {
            return false;
        }

        // A screen reader's activation is the user's click: a permission request its callback
        // causes may go out like after a click (the mouse state never moves for it).
        if actions
            .iter()
            .any(|(_, _, action)| matches!(action, azul_core::dom::AccessibilityAction::Default))
        {
            if let Some(layout_window) = self.get_layout_window_mut() {
                layout_window.permission_manager.note_gesture();
            }
        }

        // The injectable clock, not the wall clock: a11y-driven scroll and caret
        // timing must freeze with the rest of the engine under `freeze_test_clock`,
        // or no e2e scenario can assert on them.
        let now = azul_core::task::Instant::now();
        let mut anything_changed = false;

        for (dom_id, node_id, action) in actions {
            let affected = match self.get_layout_window_mut() {
                Some(lw) => lw.process_accessibility_action(dom_id, node_id, action, now.clone()),
                None => continue,
            };
            if affected.is_empty() {
                continue;
            }
            anything_changed = true;
            self.get_common_mut().display_list_dirty = true;
            // Dispatch callbacks mapped from the action (e.g., synthetic Click/MouseUp).
            let update = self.dispatch_accessibility_events(&affected);
            if !matches!(update, azul_core::callbacks::Update::DoNothing) {
                // The callback asked for a refresh (e.g. RefreshDom from a zoom
                // button) — regenerate on the next frame, exactly like
                // pointer-event dispatch does.
                self.get_common_mut()
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            }
        }

        self.get_common_mut().a11y_dirty = true;
        anything_changed
    }

    /// Returns `true` if the backend's menu bar handles accelerators natively (e.g., AppKit key
    /// equivalents); context menus always use [`Self::dispatch_menu_accelerators`].
    fn native_menu_bar_accelerators(&self) -> bool {
        false
    }

    /// Dispatches matching keyboard accelerators against the root DOM menu bar (unless handled
    /// natively) and ancestor context menus on key-down, returning `Some` if an item ran.
    fn dispatch_menu_accelerators(&mut self) -> Option<ProcessEventResult> {
        use azul_core::dom::{DomId, NodeId};

        let pressed = {
            let now = self
                .get_current_window_state()
                .keyboard_state
                .current_virtual_keycode
                .into_option();
            let before = self
                .get_previous_window_state()
                .as_ref()
                .and_then(|p| p.keyboard_state.current_virtual_keycode.into_option());
            match now {
                Some(key) if before != Some(key) => key,
                _ => return None,
            }
        };
        let keyboard = self.get_current_window_state().keyboard_state.clone();
        let native_bar = self.native_menu_bar_accelerators();

        let callback = self.get_layout_window().and_then(|lw| {
            let lr = lw.layout_results.get(&DomId::ROOT_ID)?;
            let nodes = lr.styled_dom.node_data.as_container();
            let from_bar = if native_bar {
                None
            } else {
                // Scan DOM nodes for the menu bar because software-menubar wrapping places it below `NodeId::ZERO`.
                nodes
                    .internal
                    .iter()
                    .find_map(azul_core::dom::NodeData::get_menu_bar)
                    .and_then(|menu| menu.find_accelerated_item(&keyboard, pressed))
            };
            let from_context = if from_bar.is_some() {
                None
            } else {
                // The context menus a right-click on the focused node would
                // open: the node's own, then its ancestors'.
                let hierarchy = lr.styled_dom.node_hierarchy.as_container();
                let mut current = lw
                    .focus_manager
                    .get_focused_node()
                    .filter(|f| f.dom == DomId::ROOT_ID)
                    .and_then(|f| f.node.into_crate_internal());
                let mut found = None;
                while let Some(n) = current {
                    found = nodes
                        .get(n)
                        .and_then(azul_core::dom::NodeData::get_context_menu)
                        .and_then(|menu| menu.find_accelerated_item(&keyboard, pressed));
                    if found.is_some() {
                        break;
                    }
                    current = hierarchy.get(n).and_then(|h| h.parent_id());
                }
                found
            };
            from_bar
                .or(from_context)
                .and_then(|item| item.callback.as_ref().cloned())
        });

        callback.map(|cb| self.invoke_menu_callback(cb, MenuInvocation::Accelerator))
    }

    /// Executes menu callbacks picked in child fallback menus ([`CommonWindowState::menu_picks`])
    /// in the context of this owner window.
    fn run_menu_picks(&mut self) -> ProcessEventResult {
        let picks = self.get_common_mut().menu_picks.take();
        let mut result = ProcessEventResult::DoNothing;
        for callback in picks {
            result = result.max(self.invoke_menu_callback(
                callback,
                MenuInvocation::Native {
                    site: "menu.window_drawn_pick",
                },
            ));
        }
        // A popup (a `<transient-window>` that opened the menu) only mirrors
        // its owner's subtree: a rebuild it owes is every window's, the rule
        // the event pass applies (`common::transient`).
        if matches!(
            result,
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
                | ProcessEventResult::ShouldIncrementalRelayout
                | ProcessEventResult::UpdateHitTesterAndProcessAgain
        ) && super::transient::mailbox_of(self.get_current_window_state()).is_some()
        {
            self.request_regeneration_all_windows();
        }
        result
    }

    /// Invokes a menu item's callback via `CallbackInfo` and applies its changes; advances the
    /// window-state baseline only for `Native` invocations (accelerator passes consume their own delta).
    fn invoke_menu_callback(
        &mut self,
        callback: azul_core::menu::CoreMenuCallback,
        how: MenuInvocation,
    ) -> ProcessEventResult {
        use azul_core::callbacks::Update;
        use azul_layout::callbacks::{Callback, MenuCallback};

        let raw_handle = self.get_raw_window_handle();
        let mut menu_callback = MenuCallback {
            callback: Callback::from_core(callback.callback),
            refany: callback.refany,
        };
        let (changes, update) = {
            let common = self.get_common_mut();
            let borrows = common.layout_borrows();
            let Some(layout_window) = borrows.layout_window else {
                return ProcessEventResult::DoNothing;
            };
            if matches!(how, MenuInvocation::Native { .. }) {
                // A menu item the user chose is a user action, like a click in the window: a
                // permission request its callback causes may go out (an accelerator is a key
                // press of an input pass, noted there).
                layout_window.permission_manager.note_gesture();
            }
            layout_window.invoke_single_callback(
                &mut menu_callback.callback,
                &mut menu_callback.refany,
                &raw_handle,
                borrows.gl_context_ptr,
                borrows.system_style.clone(),
                &ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            )
        };

        if let MenuInvocation::Native { site } = how {
            self.snapshot_window_state_baseline(site);
        }
        let mut result = ProcessEventResult::DoNothing;
        for change in &changes {
            result = result.max(self.apply_user_change(change));
        }
        if matches!(update, Update::RefreshDom | Update::RefreshDomAllWindows) {
            result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
        }
        if update == Update::RefreshDomAllWindows
            || result == ProcessEventResult::ShouldRegenerateDomAllWindows
        {
            // Menu callbacks mutate shared app state, so refresh all other open windows.
            result = result.max(ProcessEventResult::ShouldRegenerateDomAllWindows);
            self.request_regeneration_all_windows();
        }
        // Window-state changes the callback made (title, size, close) reach
        // the OS now, as after a native click. The surrounding input pass
        // syncs after an accelerator.
        if matches!(how, MenuInvocation::Native { .. }) {
            self.sync_window_state();
        }
        if matches!(
            result,
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
                | ProcessEventResult::ShouldRegenerateDomAllWindows
                | ProcessEventResult::ShouldIncrementalRelayout
                | ProcessEventResult::UpdateHitTesterAndProcessAgain
        ) {
            self.get_common_mut()
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        }
        result
    }

    /// Runs [`CommonWindowState::incremental_relayout`] and dispatches resulting lifecycle events
    /// (`NodeResized`), regenerating immediately if any callback requests a DOM refresh.
    fn incremental_relayout_dispatching(
        &mut self,
        kind: IncrementalRelayout,
        debug_messages: &mut Option<Vec<azul_css::LayoutDebugMessage>>,
    ) -> Result<(), String> {
        self.get_common_mut()
            .incremental_relayout(kind, debug_messages)?;
        if self.dispatch_pending_lifecycle_events() {
            self.regenerate_layout()?;
        }
        Ok(())
    }

    /// Adopt a freshly discovered [`SystemStyle`]: the preferences it reports are the new base
    /// the environment's pins and this window's override are laid over
    /// ([`CommonWindowState::style_with_accessibility_pins`]), and the result is adopted
    /// ([`Self::adopt_effective_style`]). Returns whether anything changed at all.
    ///
    /// THE funnel of every change of the system's style - the platform's observers, the
    /// re-discoveries, the mobile shells' readers all end here.
    fn adopt_system_style(&mut self, new_style: Arc<azul_css::system::SystemStyle>) -> bool {
        let new_style = self.get_common_mut().style_with_accessibility_pins(new_style);
        self.adopt_effective_style(new_style)
    }

    /// The platform reported these accessibility preferences (a shell's read of UIKit, of the
    /// Android framework, of the workspace): when they are not what it reported the last time,
    /// the window adopts the style that carries them ([`Self::adopt_system_style`], so the pins
    /// and the window's override are laid over them). Returns whether anything changed.
    ///
    /// THE entry of a shell that reads the preferences on its own schedule (a poll, a
    /// notification, a resume) and has nothing else of the style to say.
    fn adopt_reported_preferences(
        &mut self,
        reported: azul_css::accessibility::AccessibilityPreferences,
    ) -> bool {
        if self.get_common_mut().detected_preferences == reported {
            return false;
        }
        let mut style = self.get_common_mut().platform_style();
        style.set_preferences(reported);
        self.adopt_system_style(Arc::new(style))
    }

    /// The platform reported this language (a shell's read of the phone's configuration, of
    /// `NSLocale`, of the user's locale name): when it is not the one it reported the last time,
    /// the window adopts the style that carries it ([`Self::adopt_system_style`]). The engine
    /// does the rest: the laid-out text is translated again in place, or `layout()` runs again
    /// where it read the locale, unless the app chose its own language. Returns whether
    /// anything changed.
    fn adopt_reported_language(&mut self, reported: azul_css::system::SystemLanguage) -> bool {
        if self.get_common_mut().detected_language == reported {
            return false;
        }
        let mut style = self.get_common_mut().platform_style();
        style.language = reported;
        self.adopt_system_style(Arc::new(style))
    }

    /// [`Self::adopt_reported_preferences`] from a shell's own schedule (a poll, a notification, a
    /// resume), at TOP level: when the platform's report moved, the window adopts it and the event
    /// pass that tells its listeners (`WindowEventFilter::SystemStyleChanged`) follows at once -
    /// an idle window has no other pass to carry the event. Answers the pass's result for the
    /// shell to route, `None` when nothing moved.
    ///
    /// NEVER from inside a pass (a callback's change goes through
    /// `CallbackChange::SetAccessibilityOverride`; the notice it raises is told by the window's
    /// next pass).
    fn adopt_reported_preferences_and_tell(
        &mut self,
        reported: azul_css::accessibility::AccessibilityPreferences,
    ) -> Option<ProcessEventResult> {
        self.adopt_reported_and_tell(reported, None)
    }

    /// [`Self::adopt_reported_preferences_and_tell`] for a shell that reads the language as well
    /// (`language`: `None` where this read did not look at it, or the platform names none): the
    /// two reports are adopted as ONE change of the style and ONE pass tells it - the phone's
    /// language and its text size moving together is one `SystemStyleChanged`, not two.
    fn adopt_reported_and_tell(
        &mut self,
        preferences: azul_css::accessibility::AccessibilityPreferences,
        language: Option<azul_css::system::SystemLanguage>,
    ) -> Option<ProcessEventResult> {
        // Contract shape (snapshot -> mutate -> pass): the adoption is the mutation. Only when the
        // platform's report moved - a poll that finds nothing costs nothing.
        let common = self.get_common_mut();
        let preferences_moved = common.detected_preferences != preferences;
        let language_moved = language
            .as_ref()
            .is_some_and(|reported| common.detected_language != *reported);
        if !preferences_moved && !language_moved {
            return None;
        }
        let mut style = common.platform_style();
        style.set_preferences(preferences);
        if let Some(language) = language {
            style.language = language;
        }
        self.snapshot_window_state_baseline("adopt_reported");
        if !self.adopt_system_style(Arc::new(style)) {
            return None;
        }
        Some(self.process_window_events(0))
    }

    /// [`Self::adopt_reported_language`] from a shell's own schedule, at TOP level, with the pass
    /// that tells the window's `SystemStyleChanged` listeners (see
    /// [`Self::adopt_reported_preferences_and_tell`]). `None` when the language did not move.
    fn adopt_reported_language_and_tell(
        &mut self,
        reported: azul_css::system::SystemLanguage,
    ) -> Option<ProcessEventResult> {
        let preferences = self.get_common_mut().detected_preferences;
        self.adopt_reported_and_tell(preferences, Some(reported))
    }

    /// The window takes the system's language to be `locale` (a tag), whatever the platform
    /// reports (`CallbackChange::SetSystemLanguageOverride`), and answers what the pass that
    /// called must do about it: nothing, a restyle, or a rebuild of the DOM where `layout()` read
    /// the locale. An empty `locale` puts the platform's language back.
    fn adopt_language_override(&mut self, locale: &str) -> ProcessEventResult {
        let known: Vec<azul_css::system::SystemLanguage> = self
            .get_layout_window()
            .map(|lw| lw.known_languages.as_ref().to_vec())
            .unwrap_or_default();
        if !locale.trim().is_empty()
            && azul_css::system::SystemLanguage::from_platform_tag(locale, &known).is_none()
        {
            log_warn!(
                crate::desktop::shell2::common::debug_server::LogCategory::Layout,
                "[system_language] \"{locale}\" names no language: the override is dropped"
            );
        }
        let style = self
            .get_common_mut()
            .restyled_for_language_override(locale, &known);
        if !self.adopt_effective_style(style) {
            ProcessEventResult::DoNothing
        } else if self.get_common_mut().regeneration_pending() {
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
        } else {
            ProcessEventResult::ShouldIncrementalRelayout
        }
    }

    /// The window background material has to be applied again: the user switched the transparency
    /// effects on or off, and the material a window shows is the requested one or `Opaque`
    /// ([`CommonWindowState::effective_background_material`]). A shell that has such a material
    /// (macOS vibrancy, Windows Mica and acrylic, a Wayland blur) overrides it; the others have
    /// nothing to apply.
    fn reapply_background_material(&mut self) {}

    /// Adopts a new [`SystemStyle`] that already carries the pins, choosing between a full DOM rebuild
    /// (when `layout()` declared a dependency on changed facets) and a restyle of the existing `StyledDom`
    /// after resetting incremental caches; returns whether anything changed.
    fn adopt_effective_style(&mut self, new_style: Arc<azul_css::system::SystemStyle>) -> bool {
        let old_style = Arc::clone(&self.get_common_mut().system_style);
        // Trigger on the window theme delta in the event baseline rather than `SystemStyle` equality alone.
        let theme_delta = {
            let common = self.get_common_mut();
            common
                .previous_window_state
                .as_ref()
                .is_some_and(|prev| prev.mode != common.current_window_state.mode)
        };
        if *old_style == *new_style && !theme_delta {
            return false;
        }

        // Determine full-rebuild vs restyle before installing `new_style`; pure mode flips rebuild only if `layout()` read mode/style.
        let style_changed = *old_style != *new_style;
        let needs_full = self.get_layout_window().is_none_or(|lw| {
            (theme_delta && lw.mode_change_needs_new_dom())
                || (style_changed
                    && lw.system_style_change_needs_full_regeneration(&old_style, &new_style))
        });

        self.get_common_mut().system_style = Arc::clone(&new_style);
        // The transparency effects switched: the window's own material is the requested one or opaque.
        if old_style.preferences.reduced_transparency != new_style.preferences.reduced_transparency {
            self.reapply_background_material();
        }

        // Re-derive mode-dependent window background from the new style while preserving app-set backgrounds.
        self.get_common_mut().move_mode_background(&old_style);

        if let Some(lw) = self.get_layout_window_mut() {
            // Sync the new system style into `LayoutWindow` directly for the restyle branch.
            lw.set_system_style(Arc::clone(&new_style));
        }

        // Reset incremental caches on both branches so stale solved trees/display lists are not reused across styles.
        if let Some(lw) = self.get_layout_window_mut() {
            lw.layout_cache.reset_incremental();
        }

        if needs_full {
            self.get_common_mut()
                .request_regeneration(azul_core::callbacks::RelayoutReason::ModeChange);
            return true;
        }
        // Re-translate text in place when only the OS language changed and the DOM does not depend on it.
        if old_style.language != new_style.language {
            if let Some(lw) = self.get_layout_window_mut() {
                let _ = lw.relocalize_laid_out_text();
            }
        }
        let mut debug_messages = None;
        if let Err(e) =
            self.incremental_relayout_dispatching(IncrementalRelayout::Restyle, &mut debug_messages)
        {
            log_warn!(
                crate::desktop::shell2::common::debug_server::LogCategory::Layout,
                "[system_style] restyle failed: {e} — falling back to a full regeneration"
            );
            self.get_common_mut()
                .request_regeneration(azul_core::callbacks::RelayoutReason::ModeChange);
        } else {
            // Layout is already up to date on the existing StyledDom: take the
            // established relayout-only path (skip regenerate_layout, still
            // rebuild the hit-tester and send the full transaction).
            self.get_common_mut().request_relayout_only();
        }
        true
    }

    /// Returns the update tier for a mode change on this window after resetting incremental caches.
    fn mode_change_tier(&mut self) -> ProcessEventResult {
        let rebuild = self
            .get_layout_window()
            .is_none_or(|lw| lw.mode_change_needs_new_dom());
        if let Some(lw) = self.get_layout_window_mut() {
            lw.layout_cache.reset_incremental();
        }
        if rebuild {
            self.request_regeneration(azul_core::callbacks::RelayoutReason::ModeChange);
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
        } else {
            ProcessEventResult::ShouldIncrementalRelayout
        }
    }

    /// Mirrors the app's mode into this window and returns the resolved light/dark mode if it changed.
    fn mirror_app_mode(&mut self) -> Option<azul_core::window::DarkLightMode> {
        let mode = self.get_app_shared().mode();
        let common = self.get_common_mut();
        if let Some(lw) = common.layout_window.as_mut() {
            lw.mode = mode;
        }
        let target = common.resolved_window_mode();
        (target != common.current_window_state().mode).then_some(target)
    }

    /// Adopts the app's mode on an inactive window (snapshots baseline, writes mode, runs event
    /// pass for `ThemeChanged`, and calls [`Self::adopt_system_style`]); returns whether mode changed.
    fn adopt_app_mode(&mut self) -> bool {
        let Some(target) = self.mirror_app_mode() else {
            return false;
        };
        self.snapshot_window_state_baseline("adopt_app_mode");
        self.get_common_mut().write_shown_mode(target);
        let _ = self.process_window_events(0);
        let held = Arc::clone(&self.get_common_mut().system_style);
        self.adopt_system_style(held);
        true
    }

    /// Like [`Self::adopt_app_mode`] for windows in a parent/popup stack that cannot run an
    /// event pass immediately: writes the mode and queues a `ModeChange` rebuild for the next frame.
    fn adopt_app_mode_deferred(&mut self) -> bool {
        let Some(target) = self.mirror_app_mode() else {
            return false;
        };
        self.snapshot_window_state_baseline("adopt_app_mode_deferred");
        self.get_common_mut().write_shown_mode(target);
        self.discard_input_delta("adopt_app_mode_deferred");
        if let Some(lw) = self.get_layout_window_mut() {
            lw.layout_cache.reset_incremental();
        }
        self.request_regeneration(azul_core::callbacks::RelayoutReason::ModeChange);
        true
    }

    /// Propagates the app's mode to all other open windows (backends with registries walk them).
    fn adopt_app_mode_in_other_windows(&mut self) {}

    /// Propagates the app's light settings to all other open windows.
    fn adopt_app_light_in_other_windows(&mut self) {}

    /// Stops OS timers owned by nodes that unmounted during layout (`managers::thread_owner`).
    fn stop_timers_of_unmounted_nodes(&mut self) {
        let stopped = self
            .get_layout_window_mut()
            .map(|lw| lw.thread_owners.take_timers_to_stop())
            .unwrap_or_default();
        for timer_id in stopped {
            self.stop_timer(timer_id.id);
        }
    }

    /// Drains `LayoutWindow.pending_lifecycle_events` (Mount/Unmount/Update/Resize) after layout
    /// and returns `true` if any callback requested a DOM refresh.
    fn dispatch_pending_lifecycle_events(&mut self) -> bool {
        // The rebuild that queued these events also unmounted nodes: their
        // timers stop before anything else runs.
        self.stop_timers_of_unmounted_nodes();

        // Snapshot both queues up front so we hold no borrow on the layout
        // window when invoking callbacks (callbacks may mutate it).
        let (events, unmount_invocations) = match self.get_layout_window_mut() {
            Some(lw) => (
                core::mem::take(&mut lw.pending_lifecycle_events),
                core::mem::take(&mut lw.pending_unmount_invocations),
            ),
            None => return false,
        };

        let mut any_refresh = false;

        if !events.is_empty() {
            let (_, update, _, _) = self.dispatch_events_propagated(&events);
            if !matches!(update, azul_core::callbacks::Update::DoNothing) {
                any_refresh = true;
            }
        }

        // `BeforeUnmount` callbacks carry pre-resolved `(CoreCallbackData, SyntheticEvent)` pairs
        // because the old `NodeId` is stale after reconciliation.
        if !unmount_invocations.is_empty() {
            let borrows = self.prepare_callback_invocation();
            let mut all_changes: Vec<azul_layout::callbacks::CallbackChange> = Vec::new();
            let mut unmount_asker: Option<RefreshAsker> = None;
            for (callback_data, event) in &unmount_invocations {
                let mut callback =
                    azul_layout::callbacks::Callback::from_core(callback_data.callback.clone());
                let (changes, update) = borrows.layout_window.invoke_single_callback(
                    &mut callback,
                    &mut callback_data.refany.clone(),
                    &borrows.window_handle,
                    borrows.gl_context_ptr,
                    borrows.system_style.clone(),
                    &ExternalSystemCallbacks::rust_internal(),
                    borrows.previous_window_state,
                    borrows.current_window_state,
                    borrows.renderer_resources,
                );
                if !matches!(update, azul_core::callbacks::Update::DoNothing) {
                    any_refresh = true;
                    unmount_asker.get_or_insert(RefreshAsker::Event {
                        event: event.event_type,
                        node: event.target,
                    });
                }
                all_changes.extend(changes);
            }
            drop(borrows);
            if let Some(asker) = unmount_asker {
                self.get_common_mut().note_refresh_asker(asker);
            }
            for change in &all_changes {
                let _ = self.apply_user_change(change);
            }
        }

        any_refresh
    }

    /// Drains queued haptic requests at the end of the outermost event pass or timer/thread turn.
    fn drain_haptics(&mut self) {
        let pending = self
            .get_layout_window_mut()
            .filter(|lw| lw.haptic_manager.has_pending())
            .map(|lw| lw.haptic_manager.take_pending())
            .unwrap_or_default();
        for request in &pending {
            play_haptic_native(request);
        }
    }

    /// Returns `true` if this window dispatches system sounds and haptics to the OS (headless
    /// windows only record them in `SoundManager`).
    fn plays_system_sounds(&self) -> bool {
        true
    }

    /// Evaluates queued sound requests through `SoundManager` (mute, OS switches, pacing, and
    /// `AZ_SOUNDS` settings) and plays admitted sounds at the end of the outermost pass.
    fn drain_system_sounds(&mut self) {
        use azul_core::sound::{SoundOutcome, SoundPlatform};

        use crate::desktop::shell_settings::SoundsMode;

        if !self
            .get_layout_window()
            .is_some_and(|lw| lw.sound_manager.has_pending())
        {
            return;
        }
        let mode = self.get_app_shared().settings().shell.sounds;
        let headless = !self.plays_system_sounds();
        let audio = self.get_system_style().audio;
        let now_ms = azul_layout::probe::monotonic_now_nanos() / 1_000_000;

        let Some(lw) = self.get_layout_window_mut() else {
            return;
        };
        let first_sequence = lw.sound_manager.next_sequence();
        let decisions = lw
            .sound_manager
            .process(SoundPlatform::current(), audio, Some(now_ms));
        let dropped = lw.sound_manager.take_dropped();
        let skipped = if headless {
            Some("headless")
        } else if mode == SoundsMode::Off {
            Some("AZ_SOUNDS=off")
        } else {
            None
        };
        for decision in &decisions {
            let outcome = skipped.map_or_else(
                || play_sound_native(decision),
                |why| SoundOutcome::Skipped(String::from(why)),
            );
            lw.sound_manager.record_outcome(decision.sequence, outcome);
        }
        if dropped > 0 {
            log_warn!(
                super::debug_server::LogCategory::Input,
                "[sound] {dropped} sound request(s) dropped: more than {} waited for one pass",
                azul_core::sound::MAX_PENDING_SOUNDS,
            );
        }
        if mode == SoundsMode::Log {
            for record in lw
                .sound_manager
                .records()
                .filter(|record| record.sequence >= first_sequence)
            {
                super::log_gate::emit_at(
                    super::debug_server::LogLevel::Info,
                    super::debug_server::LogCategory::Input,
                    format!("[sound] {}", record.describe()),
                    None,
                );
            }
        }
    }

    /// Processes window events by diffing `current_window_state` against `previous_window_state`,
    /// dispatching matching callbacks, applying changes, and recursing up to `MAX_EVENT_RECURSION_DEPTH`.
    fn process_window_events(&mut self, depth: usize) -> ProcessEventResult {
        // Record recursion/frame work metrics for E2E invalidation-loop diagnostics.
        #[allow(clippy::cast_possible_truncation)]
        let depth_u32 = depth as u32;
        if let Some(lw) = self.get_layout_window_mut() {
            lw.sync_frame_report();
            let r = &mut lw.frame_report;
            r.relayout_iterations = r.relayout_iterations.max(depth_u32 + 1);
        }

        // Propagate `apply_system_change` repaint/relayout results from the popup focus blocks below.
        let mut restored = ProcessEventResult::DoNothing;

        // Restore focus owed to the parent after a popup dismissal (Escape, outside press, or self-close).
        if let Some((target, was_visible)) = self
            .get_layout_window_mut()
            .and_then(|lw| lw.transient_windows.take_pending_focus_restore())
        {
            let old_focus = self
                .get_layout_window()
                .and_then(|lw| lw.focus_manager.get_focused_node().copied());
            // Restore focus only if the user has not already moved focus elsewhere (matches HTML popover close behavior).
            // Focus that sat INSIDE an overlay the user closed (a popup shown inside this window) was not moved by
            // the user: it is lost with the overlay, and goes back.
            let lost_with_overlay = match (old_focus, self.get_layout_window_mut()) {
                (Some(f), Some(lw)) => lw.focus_is_inside_dismissed_overlay(f),
                _ => false,
            };
            let focus_moved_away = old_focus.is_some_and(|f| f != target) && !lost_with_overlay;
            if focus_moved_away {
                focus_trace!(
                    self.focus_trace(),
                    "dismissal did NOT return focus to {target:?}: the user moved it to \
                     {old_focus:?}"
                );
            } else {
                let r = self.apply_system_change(&SystemChange::SetFocus {
                    new_focus: Some(target),
                    old_focus,
                    visible: was_visible,
                });
                restored = restored.max(r);
                // Refresh the focus ring when focus remained on the invoker while the popup was open.
                if old_focus == Some(target)
                    && self
                        .get_layout_window_mut()
                        .is_some_and(LayoutWindow::refresh_focus_ring)
                {
                    restored =
                        restored.max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
                }
                focus_trace!(
                    self.focus_trace(),
                    "dismissal returned focus to {target:?} (ring={was_visible})"
                );
                log_debug!(
                    super::debug_server::LogCategory::Window,
                    "[transient] dismissal returned focus to {:?} (ring={})",
                    target,
                    was_visible
                );
            }
        }

        // Autofocus the first tab stop of a newly opened focus-taking popup once (list popups keep focus on their invoker).
        if super::transient::mailbox_of(self.get_current_window_state()).is_some()
            && super::transient::popup_takes_focus(self.get_current_window_state())
            && !super::transient::popup_autofocused(self.get_current_window_state())
        {
            let needs_autofocus = self
                .get_layout_window()
                .is_some_and(|lw| lw.focus_manager.get_focused_node().is_none());
            if needs_autofocus {
                // Prefer an explicit `autofocus` node, else the first tab stop.
                let target = self.get_layout_window().and_then(|lw| {
                    let explicit = lw.layout_results.iter().find_map(|(dom_id, lr)| {
                        let nd = lr.styled_dom.node_data.as_container();
                        (0..nd.len())
                            .map(NodeId::new)
                            .find(|n| {
                                nd.get(*n)
                                    .is_some_and(azul_core::dom::NodeData::has_autofocus)
                            })
                            .map(|n| azul_core::dom::DomNodeId {
                                dom: *dom_id,
                                node: NodeHierarchyItemId::from_crate_internal(Some(n)),
                            })
                    });
                    explicit.or_else(|| {
                        match azul_layout::managers::focus_cursor::resolve_focus_target(
                            &azul_core::callbacks::FocusTarget::First,
                            &lw.layout_results,
                            None,
                            &lw.focus_out_of_scope_doms(),
                        ) {
                            Ok(azul_layout::managers::focus_cursor::FocusResolution::Resolved(
                                n,
                            )) => Some(n),
                            _ => None,
                        }
                    })
                });
                focus_trace!(self.focus_trace(), "popup autofocus: target={target:?}");
                if let Some(target) = target {
                    // Propagate `:focus-visible` modality from the opener across the popup boundary.
                    let inherit = super::transient::opened_with_visible_focus(
                        self.get_current_window_state(),
                    );
                    focus_trace!(
                        self.focus_trace(),
                        "popup autofocus: ring inherited={inherit}"
                    );
                    let r = self.apply_system_change(&SystemChange::SetFocus {
                        new_focus: Some(target),
                        old_focus: None,
                        visible: inherit,
                    });
                    restored = restored.max(r);
                    super::transient::mark_popup_autofocused(self.get_current_window_state());
                }
            }
        }

        // List popups keep focus on the invoker and drive their active option via parent-forwarded navigation keys.

        let mut result = self.process_window_events_inner(depth).max(restored);

        // Replay keys forwarded by the parent while this popup held keyboard ownership, each as a standalone pass.
        if depth == 0 {
            let forwarded =
                super::transient::take_forwarded_keys(self.get_current_window_state());
            for key in forwarded {
                // Seed the previous key from the parent's diff so auto-repeat triggers a fresh KeyDown here.
                let mut spent = self.get_current_window_state().clone();
                spent.keyboard_state.current_virtual_keycode = key.previous_key;
                self.set_previous_window_state(spent);
                focus_trace!(
                    self.focus_trace(),
                    "popup {} replays a forwarded key {:?} (text {:?})",
                    self.registry_window_id(),
                    key.keyboard.current_virtual_keycode.into_option(),
                    key.text
                );
                *self.get_common_mut().keyboard_state_mut() = key.keyboard;
                if let Some(text) = key.text.as_deref() {
                    if let Some(lw) = self.get_layout_window_mut() {
                        let _ = lw.record_text_input(text);
                    }
                }
                result = result.max(self.process_window_events_inner(depth));
            }
        }

        // Refresh all windows when a callback inside a transient popup requests a DOM rebuild so its owner updates.
        if result == ProcessEventResult::ShouldRegenerateDomCurrentWindow
            && super::transient::mailbox_of(self.get_current_window_state()).is_some()
        {
            result = ProcessEventResult::ShouldRegenerateDomAllWindows;
        }

        // Consume the state delta after dispatch (except at the recursion depth cap) so subsequent
        // redraws or recursive passes do not re-emit the same transition (`CallbackInfo::get_previous_window_state`
        // reads the pre-pass state during dispatch).
        if depth < MAX_EVENT_RECURSION_DEPTH {
            let consumed = self.get_current_window_state().clone();
            self.set_previous_window_state(consumed);
        }

        if let Some(lw) = self.get_layout_window_mut() {
            lw.frame_report.terminal_result = result as u8;
        }

        // A display-list pass may have left a caret tween in flight, and a
        // callback may have pushed scroll input (caret-into-view glide,
        // scroll_to_animated) that no platform wheel handler will drain.
        self.arm_animation_drivers_if_needed();

        // Drain out-of-band media keys (Linux MPRIS) as paired press+release key events.
        if depth == 0 {
            let window = self.get_raw_window_handle();
            let exposed = self.get_app_shared().expose_system_media_controls();
            if let Some(lw) = self.get_layout_window() {
                crate::desktop::extra::media_keys::ensure_started(window, exposed, &lw.app_services);
            }
            // Drain media-key seek requests into `MediaSessionManager` on this pass.
            if let Some(lw) = self.get_layout_window_mut() {
                for request in lw.app_services.media_keys.drain_media_controls() {
                    lw.media_session_manager.push_request(request);
                }
            }
            // Read process-wide session changes (screen lock/sleep) into `device_event_manager`.
            if let Some(lw) = self.get_layout_window_mut() {
                crate::desktop::extra::session::ensure_started(&lw.app_services.session);
                lw.device_event_manager
                    .read_session_log(&lw.app_services.session);
            }
            // Drain system audio interruption/focus changes into `media_session_manager`.
            if let Some(lw) = self.get_layout_window_mut() {
                for change in lw.app_services.media_keys.drain_system_audio_changes() {
                    lw.media_session_manager.push_system_audio_change(change);
                }
            }
            if let Some(position_us) = self
                .get_layout_window_mut()
                .and_then(|lw| lw.media_session_manager.take_seeked())
            {
                crate::desktop::extra::media_keys::announce_seeked(position_us);
            }
            let keys = self
                .get_layout_window()
                .map(|lw| lw.app_services.media_keys.drain_media_keys())
                .unwrap_or_default();
            for key in keys {
                use azul_core::window::OptionVirtualKeyCode;
                self.get_common_mut()
                    .update_window_state(WindowStateSource::App, |ws| {
                        ws.keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::Some(key);
                    });
                result = result.max(self.process_window_events_inner(depth + 1));
                self.get_common_mut()
                    .update_window_state(WindowStateSource::App, |ws| {
                        ws.keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::None;
                    });
                result = result.max(self.process_window_events_inner(depth + 1));
            }
        }

        // Drain queued haptics at depth 0 only so adjacent-dedup coalesces within a single pass.
        if depth == 0 {
            self.drain_haptics();
        }

        // Drain queued system sounds at depth 0 only so neighbor deduplication runs across the pass.
        if depth == 0 {
            self.drain_system_sounds();
        }

        // Drain MPRIS `Raise` requests targeted at this window's `registry_window_id`.
        if depth == 0 {
            let id = self.registry_window_id();
            if self
                .get_layout_window()
                .is_some_and(|lw| lw.app_services.raise.take_raise_request(id))
            {
                let handle = self.get_raw_window_handle();
                if !crate::desktop::extra::window_activation::raise_window(handle) {
                    // Log OS policy declines (e.g., Windows foreground lock, Wayland) rather than failing silently.
                    log_warn!(
                        super::debug_server::LogCategory::EventLoop,
                        "[azul] window raise declined by the platform for window {}",
                        id,
                    );
                }
            }
        }

        // Drain the combined soft-keyboard queue at depth 0 (last writer wins between focus and app requests).
        if depth == 0 {
            let request = self
                .get_layout_window_mut()
                .and_then(|lw| lw.text_edit_manager.take_soft_keyboard_request());
            if let Some(visible) = request {
                set_soft_keyboard_visible(visible);
            }
        }

        // Drain dirty media-session metadata at depth 0 so `take_if_dirty` coalesces across the pass.
        if depth == 0 {
            let announce = self
                .get_layout_window_mut()
                .and_then(|lw| lw.media_session_manager.take_if_dirty());
            if let Some(info) = announce {
                let window = self.get_raw_window_handle();
                let exposed = self.get_app_shared().expose_system_media_controls();
                if let Some(lw) = self.get_layout_window() {
                    crate::desktop::extra::media_keys::publish_now_playing(
                        &info,
                        window,
                        exposed,
                        &lw.app_services,
                    );
                }
            }
        }

        // Deliver resumable-API completions at depth 0 so nested passes inside `apply_user_change`
        // do not re-entrantly drain the queue.
        if depth == 0 {
            if let Some((resume_result, resume_update)) = self.invoke_completed_requests() {
                result = result.max(resume_result);
                if matches!(
                    resume_update,
                    azul_core::callbacks::Update::RefreshDom
                        | azul_core::callbacks::Update::RefreshDomAllWindows
                ) {
                    result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                }
            }
        }

        result
    }

    /// Inner implementation of [`Self::process_window_events`].
    fn process_window_events_inner(&mut self, depth: usize) -> ProcessEventResult {
        // `AZ_FOCUS_TRACE`, asked once: the layout window is borrowed for most of this pass.
        let focus_trace_on = self.focus_trace();
        if depth >= MAX_EVENT_RECURSION_DEPTH {
            log_warn!(
                super::debug_server::LogCategory::EventLoop,
                "[PlatformWindow] Max event recursion depth {} reached",
                MAX_EVENT_RECURSION_DEPTH
            );
            if let Some(lw) = self.get_layout_window_mut() {
                lw.frame_report.hit_depth_cap = true;
            }
            return ProcessEventResult::DoNothing;
        }

        // Drain async capability channels before event determination so new inputs fire on this pass.
        if depth == 0 {
            if let Some(lw) = self.get_layout_window_mut() {
                super::capability_pump::pump(lw);
            }
            self.sync_capability_pump_timer();
            // The app's lifecycle events a system callback (or the debug server) queued: the app's handler runs now,
            // on the loop thread, like a menu click (`desktop::lifecycle`).
            if self
                .get_layout_window()
                .is_some_and(|lw| lw.app_services.lifecycle.has_queued_lifecycle_events())
            {
                // (a rebuild the handler asked for is requested inside `deliver`)
                let _ = crate::desktop::lifecycle::deliver(self);
            }
            self.process_transient_dismissal();
            // Run after dismissal so an Escape that closed the popup is not forwarded.
            self.forward_keys_to_popup();
        }

        // Record user-gesture admission before callbacks run so resulting layout passes observe it.
        let gesture = {
            let current = self.get_current_window_state();
            let previous = self.get_previous_window_state().as_ref().unwrap_or(current);
            super::user_gesture::user_gesture_between(previous, current)
        };
        if gesture {
            if let Some(layout_window) = self.get_layout_window_mut() {
                layout_window.permission_manager.note_gesture();
            }
        }

        // Get previous state (or use current as fallback for first frame)
        let has_previous = self.get_previous_window_state().is_some();
        // Feed non-primary pointer seat gesture sessions from `pointer_seats` diffs before borrowing state.
        self.feed_seat_gesture_sessions();

        let previous_state = self
            .get_previous_window_state()
            .as_ref()
            .unwrap_or(self.get_current_window_state());

        let current_state = self.get_current_window_state();


        // Get gesture manager for gesture detection (if available)
        let gesture_manager = self.get_layout_window().map(|lw| &lw.gesture_drag_manager);

        // Detect all events that occurred by comparing states
        // Using new SyntheticEvent architecture with determine_all_events()

        // Get managers for event detection
        let focus_manager = self.get_layout_window().map(|w| &w.focus_manager);
        let file_drop_manager = self.get_layout_window().map(|w| &w.file_drop_manager);
        let hover_manager = self.get_layout_window().map(|w| &w.hover_manager);

        // Collect EventProvider managers (text, sensors, gamepad, geolocation, permission, biometric, keyring).
        let providers_ref = self.get_layout_window().map(|w| {
            (
                &w.text_input_manager,
                &w.sensor_manager,
                &w.gamepad_manager,
                &w.geolocation_manager,
                &w.permission_manager,
                &w.biometric_manager,
                &w.keyring_manager,
                &w.eyedropper_manager,
                // Include scroll-phase, text-edit, and device-event providers.
                &w.scroll_manager,
                &w.text_edit_manager,
                &w.device_event_manager,
                // Include gesture-drag provider (DialRotate/DialClick).
                &w.gesture_drag_manager,
                // Include media-session provider.
                &w.media_session_manager,
                // Include media-player playback provider.
                &w.media_player_manager,
            )
        });

        // Snapshot pending structural edit notification (`DocumentEdit`).
        let document_edit_provider = self
            .get_layout_window()
            .map(|w| w.document_edit_event_provider());
        // The system's style changed since the last pass (an accessibility option, the accent, the
        // fonts): a snapshot of the notice (it is `Copy`), cleared below once collected.
        let system_style_provider = self.get_layout_window().map(|w| w.system_style_notice);

        // Build list of EventProvider managers
        let mut event_providers: Vec<&dyn azul_core::events::EventProvider> = Vec::new();
        if let Some(p) = document_edit_provider.as_ref() {
            event_providers.push(p as &dyn azul_core::events::EventProvider);
        }
        if let Some(p) = system_style_provider.as_ref() {
            event_providers.push(p as &dyn azul_core::events::EventProvider);
        }
        if let Some((tm, sm, gm, geo, pm, bm, km, ed, scroll, te, dev, dial, media, player)) =
            providers_ref
        {
            event_providers.push(tm as &dyn azul_core::events::EventProvider);
            event_providers.push(sm as &dyn azul_core::events::EventProvider);
            event_providers.push(gm as &dyn azul_core::events::EventProvider);
            event_providers.push(geo as &dyn azul_core::events::EventProvider);
            event_providers.push(pm as &dyn azul_core::events::EventProvider);
            event_providers.push(bm as &dyn azul_core::events::EventProvider);
            event_providers.push(km as &dyn azul_core::events::EventProvider);
            event_providers.push(ed as &dyn azul_core::events::EventProvider);
            event_providers.push(scroll as &dyn azul_core::events::EventProvider);
            event_providers.push(te as &dyn azul_core::events::EventProvider);
            event_providers.push(dev as &dyn azul_core::events::EventProvider);
            event_providers.push(dial as &dyn azul_core::events::EventProvider);
            event_providers.push(media as &dyn azul_core::events::EventProvider);
            event_providers.push(player as &dyn azul_core::events::EventProvider);
        }

        // Get current timestamp
        #[cfg(feature = "std")]
        let timestamp = azul_core::task::Instant::from(std::time::Instant::now());
        #[cfg(not(feature = "std"))]
        let timestamp = azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0));

        // Raw wheel delta recorded by the platform scroll handler this pass (if
        // any). Drives a synthesized Scroll event aimed at the hovered node so
        // wheel-as-zoom widgets (the map) react; cleared right after dispatch.
        let wheel_delta = self
            .get_layout_window()
            .and_then(|w| w.scroll_manager.pending_wheel_event);
        let wheel_seat = self
            .get_layout_window()
            .map_or(azul_core::window::PRIMARY_POINTER_SEAT, |w| {
                w.scroll_manager.pending_wheel_seat
            });

        // Determine all events (returns Vec<SyntheticEvent>)
        let mut synthetic_events = if let (Some(fm), Some(fdm), Some(hm)) =
            (focus_manager, file_drop_manager, hover_manager)
        {
            determine_all_events(
                self.get_current_window_state(),
                previous_state,
                hm,
                fm,
                fdm,
                gesture_manager,
                &event_providers,
                wheel_delta,
                wheel_seat,
                timestamp,
            )
        } else {
            // Fallback: no events if managers not available
            Vec::new()
        };

        // The startup timeline (`AZ_STARTUP=1`): the first pass that brings an input event is the first input
        // the app handles, whoever sent it (the OS, or the debug server's synthetic events).
        if synthetic_events.iter().any(|e| is_user_input_event(e.event_type)) {
            let startup = self.get_app_shared().startup();
            if startup.mark_once_with("first_event", || {
                let first = synthetic_events
                    .iter()
                    .find(|e| is_user_input_event(e.event_type))
                    .map_or(String::new(), |e| format!("{:?}", e.event_type));
                format!("type={first}")
            }) && startup.table_printed()
            {
                // The table came out at the first present: the interactive moment is told on its own line.
                crate::desktop::shell2::common::log_gate::startup_line(&format!(
                    "[startup] first_event handled at {:.3} ms",
                    startup.at_us_of("first_event").unwrap_or(0) as f64 / 1000.0
                ));
            }
        }

        // Pointer captures, one body for every shell and the e2e runner (`LayoutWindow::apply_input_captures`): the
        // capture a node asked for (`capture_pointer`) first, then the press-target capture, so the holder of the
        // pointer hears the release once.
        if let Some(lw) = self.get_layout_window_mut() {
            lw.apply_input_captures(&mut synthetic_events);
        }

        // Clear the sensor/gamepad pending-event flags now that this pass has
        // collected their events (the immutable event_providers borrow ended
        // above). One SensorChanged/GamepadInput fires per change, not per frame.
        if let Some(w) = self.get_layout_window_mut() {
            // Mark `DocumentEdit` notified once collected so unacked rebuilds reject the edit.
            if synthetic_events
                .iter()
                .any(|e| e.event_type == azul_core::events::EventType::DocumentEdit)
            {
                w.mark_document_edit_notified();
            }
            // `SystemStyleChange` is one event per change: collected by this pass, so the next
            // one starts silent.
            w.system_style_notice.clear_pending_event();
            // A drag move, a drop and a cancelled drag are one event each: the
            // re-runs of this pass (a callback rebuilt the DOM) must not emit
            // them again. The dropped files stay readable for the callbacks.
            w.file_drop_manager.mark_events_delivered();
            w.sensor_manager.clear_pending_event();
            w.gamepad_manager.clear_pending_event();
            w.media_session_manager.clear_pending_requests();
            w.geolocation_manager.clear_pending_event();
            w.permission_manager.clear_pending_changed();
            w.biometric_manager.clear_pending_event();
            w.keyring_manager.clear_pending_event();
            w.eyedropper_manager.clear_pending_event();
            // Media playback (11c): `get_pending_events` takes `&self`, so a
            // transition left queued would re-emit its event on every pass
            // for the life of the window.
            w.media_player_manager.clear_pending_event();
            // Drain one-shot pending events from scroll, composition, and device providers.
            w.scroll_manager.pending_scroll_phase.clear();
            let _ = w.text_edit_manager.take_pending_composition();
            let _ = w.text_edit_manager.take_pending_seat_compositions();
            let _ = w.device_event_manager.take_pending();
            let _ = w.device_event_manager.take_pending_session();
            let _ = w.device_event_manager.take_raw_motion();
            let _ = w.gamepad_manager.take_pending_hotplug();
            w.gesture_drag_manager.clear_pen_event_pending();
            // The dial, for the same reason: `get_pending_events` takes
            // `&self`, so a rotation left armed would re-emit DialRotate on
            // every pass for the life of the window.
            w.gesture_drag_manager.clear_pending_dial();
            // Barrel gestures are one-shot: leaving them latched would
            // re-fire PenSqueeze on every pass for the life of the window.
            let _ = w.gesture_drag_manager.take_pen_barrel_gestures();
            // Native gestures stay alive until post-dispatch cleanup (`CallbackInfo::get_pinch()`); mark LongPress invoked.
            if synthetic_events
                .iter()
                .any(|e| e.event_type == azul_core::events::EventType::LongPress)
            {
                w.gesture_drag_manager.mark_current_long_press_invoked();
            }
        }

        // Dispatch menu accelerators before DOM key handlers (mirrors AppKit key equivalents) and remove handled KeyDowns.
        let accelerator_result = match self.dispatch_menu_accelerators() {
            Some(result) => {
                synthetic_events.retain(|e| {
                    !(e.event_type == azul_core::events::EventType::KeyDown
                        && azul_layout::managers::hover::seat_of_event(e)
                            == azul_core::window::PRIMARY_POINTER_SEAT)
                });
                result
            }
            None => ProcessEventResult::DoNothing,
        };

        if synthetic_events.is_empty() {
            return accelerator_result;
        }

        // A window with one surface shows a context menu inside itself.
        let context_menu_result = self.open_context_menu_overlay(&synthetic_events);

        // Arm or stop `TOOLTIP_DELAY_TIMER_ID` on hover transitions over nodes with `title` (default 400 ms).
        {
            let hover_time_ms = self.get_system_style().input.hover_time_ms;
            let tooltip_action = self
                .get_layout_window()
                .map(|lw| lw.handle_hover_change_for_tooltip(hover_time_ms));

            if let Some(action) = tooltip_action {
                match action {
                    azul_layout::TooltipTimerAction::Start(timer) => {
                        if let Some(lw) = self.get_layout_window_mut() {
                            lw.timers
                                .insert(azul_core::task::TOOLTIP_DELAY_TIMER_ID, timer.clone());
                        }
                        self.start_timer(azul_core::task::TOOLTIP_DELAY_TIMER_ID.id, timer);
                    }
                    azul_layout::TooltipTimerAction::Stop => {
                        if let Some(lw) = self.get_layout_window_mut() {
                            lw.timers.remove(&azul_core::task::TOOLTIP_DELAY_TIMER_ID);
                        }
                        self.stop_timer(azul_core::task::TOOLTIP_DELAY_TIMER_ID.id);
                        self.hide_tooltip_from_callback();
                    }
                    azul_layout::TooltipTimerAction::NoChange => {}
                }
            }
        }

        // Mark hover transitions delivered so passes without a new hit test do not re-emit enter/leave.
        if let Some(lw) = self.get_layout_window_mut() {
            lw.hover_manager.mark_hover_changes_delivered();
        }

        // Apply incremental `:hover` restyles for this pass's `MouseEnter` / `MouseLeave` targets.
        let hover_restyle_result: Option<ProcessEventResult> = {
            use std::collections::BTreeMap;
            let mut per_dom: BTreeMap<DomId, azul_core::styled_dom::HoverChange> = BTreeMap::new();
            for ev in &synthetic_events {
                let is_enter = ev.event_type == azul_core::events::EventType::MouseEnter;
                let is_leave = ev.event_type == azul_core::events::EventType::MouseLeave;
                if !is_enter && !is_leave {
                    continue;
                }
                let Some(node) = ev.target.node.into_crate_internal() else {
                    continue;
                };
                let entry = per_dom.entry(ev.target.dom).or_insert_with(|| {
                    azul_core::styled_dom::HoverChange {
                        left_nodes: Vec::new(),
                        entered_nodes: Vec::new(),
                    }
                });
                if is_enter {
                    entry.entered_nodes.push(node);
                } else {
                    entry.left_nodes.push(node);
                }
            }
            if per_dom.is_empty() {
                None
            } else {
                self.get_layout_window_mut()
                    .map(|lw| apply_hover_restyle(lw, per_dom))
            }
        };

        // The `:active` twin of the block above — see `apply_active_restyle`.
        let active_restyle_result: Option<ProcessEventResult> = {
            use std::collections::BTreeMap;
            let mut pressed: BTreeMap<DomId, Vec<NodeId>> = BTreeMap::new();
            let mut released = false;
            let mut key_up = false;
            for ev in &synthetic_events {
                match ev.event_type {
                    azul_core::events::EventType::MouseDown => {
                        if let Some(node) = ev.target.node.into_crate_internal() {
                            pressed.entry(ev.target.dom).or_default().push(node);
                        }
                    }
                    azul_core::events::EventType::MouseUp => released = true,
                    azul_core::events::EventType::KeyUp => key_up = true,
                    _ => {}
                }
            }
            // Clear `pressed_by_key` on key-up or pointer release.
            if key_up || released {
                if let Some(lw) = self.get_layout_window_mut() {
                    released |= core::mem::take(&mut lw.focus_manager.pressed_by_key);
                }
            }
            if pressed.is_empty() && !released {
                None
            } else {
                self.get_layout_window_mut()
                    .map(|lw| apply_active_restyle(lw, pressed, released))
            }
        };

        // Arm one-shot long-press wakeup timer on MouseDown so motionless holds trigger `detect_long_press`.
        {
            let has_mouse_down = synthetic_events
                .iter()
                .any(|ev| ev.event_type == azul_core::events::EventType::MouseDown);
            if has_mouse_down {
                let threshold_ms = self
                    .get_layout_window()
                    .map(|lw| lw.gesture_drag_manager.config.long_press_time_threshold_ms);
                if let Some(threshold_ms) = threshold_ms {
                    // +15ms so the pass runs safely past the threshold.
                    let timer = super::capability_pump::make_one_shot_pass_timer(threshold_ms + 15);
                    if let Some(lw) = self.get_layout_window_mut() {
                        lw.add_timer(azul_core::task::LONG_PRESS_TIMER_ID, timer.clone());
                    }
                    self.start_timer(azul_core::task::LONG_PRESS_TIMER_ID.id, timer);
                }
            }
        }

        // Keep auto-scroll timer active for non-text drags (node DnD and OS file hovers).
        let autoscroll_start_result: Option<ProcessEventResult> = {
            let wants = synthetic_events.iter().any(|ev| {
                matches!(
                    ev.event_type,
                    azul_core::events::EventType::FileHover
                        | azul_core::events::EventType::Drag
                        | azul_core::events::EventType::DragStart
                )
            });
            if wants {
                Some(self.apply_system_change(&SystemChange::StartAutoScrollTimer))
            } else {
                None
            }
        };

        // Cancel active drag on Escape or window focus loss.
        let drag_cancel_result: Option<ProcessEventResult> = {
            let drag_active = self
                .get_layout_window()
                .is_some_and(|lw| lw.gesture_drag_manager.is_dragging());
            let wants_cancel = drag_active
                && synthetic_events.iter().any(|ev| match ev.event_type {
                    azul_core::events::EventType::WindowFocusOut => true,
                    azul_core::events::EventType::KeyDown => matches!(
                        self.get_current_window_state()
                            .keyboard_state
                            .current_virtual_keycode,
                        azul_core::window::OptionVirtualKeyCode::Some(VirtualKeyCode::Escape,)
                    ),
                    _ => false,
                });
            if wants_cancel {
                Some(self.apply_system_change(&SystemChange::DeactivateDrag))
            } else {
                None
            }
        };

        // Sync window activation state to `LayoutWindow` and rebuild display list for focus ring and `:backdrop`.
        let activation_result: Option<ProcessEventResult> = {
            let activation_changed = synthetic_events.iter().any(|ev| {
                matches!(
                    ev.event_type,
                    azul_core::events::EventType::WindowFocusIn
                        | azul_core::events::EventType::WindowFocusOut
                )
            });
            if activation_changed {
                let (window_focused, has_focus) = {
                    let ws = self.get_current_window_state();
                    (ws.window_focused, ws.flags.has_focus)
                };
                let rebuilt = self
                    .get_layout_window_mut()
                    .is_some_and(|lw| lw.apply_window_activation(window_focused, has_focus));
                focus_trace!(
                    self.focus_trace(),
                    "window activation: focused={window_focused} has_focus={has_focus} \
                     rebuilt={rebuilt}"
                );
                rebuilt.then_some(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow)
            } else {
                None
            }
        };

        // Pause caret blink while unfocused and resume when refocused if editing remains active.
        {
            let focus_out = synthetic_events
                .iter()
                .any(|ev| ev.event_type == azul_core::events::EventType::WindowFocusOut);
            let focus_in = synthetic_events
                .iter()
                .any(|ev| ev.event_type == azul_core::events::EventType::WindowFocusIn);
            if focus_out && !focus_in {
                // Pause: keep ALL editing/blink state, only the OS timer dies.
                let was_running = self
                    .get_layout_window_mut()
                    .map(|lw| lw.pause_cursor_blink_for_window_blur())
                    .unwrap_or(false);
                if was_running {
                    self.stop_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id);
                }
            } else if focus_in {
                // Resume blink idempotently without disturbing caret or selection state.
                let timer = self.get_layout_window_mut().and_then(|lw| {
                    let ws = lw.current_window_state.clone();
                    lw.resume_cursor_blink_after_window_focus(&ws)
                });
                if let Some(timer) = timer {
                    self.start_timer(azul_core::task::CURSOR_BLINK_TIMER_ID.id, timer);
                }
            }
        }

        // Update active drag position before callbacks so drag handlers see current `DragContext.current_position`.
        {
            let mouse_pos = self
                .get_current_window_state()
                .mouse_state
                .cursor_position
                .get_position();
            if let (Some(pos), Some(layout_window)) = (mouse_pos, self.get_layout_window_mut()) {
                if layout_window.gesture_drag_manager.is_dragging() {
                    layout_window
                        .gesture_drag_manager
                        .update_active_drag_positions(pos);
                }
            }
        }

        // Get mouse hit test if available (clone early to avoid borrow conflicts)
        use azul_layout::managers::hover::InputPointId;
        let hit_test_for_dispatch = self
            .get_layout_window()
            .and_then(|lw| lw.hover_manager.get_current(&InputPointId::Mouse))
            .cloned();

        // DragStart hit tests are stored directly in `DragContext` upon activation.

        // Pre-event-dispatch processing (hit tests must already be updated by platform handlers).

        // Text input flows via `CallbackChange::CreateTextInput` / `SystemChange::PasteFromClipboard`;
        // accessibility tree updates run post-layout and actions via `record_accessibility_action`.

        // Pre-callback internal event filtering (detect framework-handled patterns from updated managers).

        // Latch text-selection drag anchor at press time when pressing selectable content.
        {
            let (left_down, pos, finger_down) = {
                let st = self.get_current_window_state();
                (
                    st.mouse_state.left_down,
                    st.mouse_state.cursor_position.get_position(),
                    // A finger drags to scroll: it does not arm a selection drag over text
                    // (`touch_selection`), only a selection handle does.
                    super::touch_selection::finger_is_down(st.touch_state.touch_points.as_ref()),
                )
            };
            // Arm text-selection drag on left press edge over selectable text (excluding window drag
            // regions and `user-select: none`); avoid walking hit nodes on plain pointer moves.
            let press_edge = left_down
                && self
                    .get_layout_window()
                    .is_some_and(|lw| !lw.prev_left_down);
            let press_targets: Vec<azul_core::dom::DomNodeId> = hit_test_for_dispatch
                .as_ref()
                .filter(|_| press_edge)
                .map(|ht| {
                    ht.hovered_nodes
                        .iter()
                        .flat_map(|(dom_id, hit)| {
                            hit.regular_hit_test_nodes.keys().map(move |nid| {
                                azul_core::dom::DomNodeId {
                                    dom: *dom_id,
                                    node: NodeHierarchyItemId::from_crate_internal(Some(*nid)),
                                }
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let press_on_editable = press_edge && press_targets.iter().any(|dnid| {
                if self.node_is_window_drag_region(*dnid) {
                    return false;
                }
                let Some(nid) = dnid.node.into_crate_internal() else {
                    return false;
                };
                self.get_layout_window().is_some_and(|lw| {
                    lw.layout_results.get(&dnid.dom).is_some_and(|lr| {
                        if azul_layout::solver3::getters::is_node_contenteditable_inherited(
                            &lr.styled_dom,
                            nid,
                        ) {
                            return true;
                        }
                        // Plain, selectable text: what a document selection
                        // drags across.
                        let states = lr.styled_dom.styled_nodes.as_container();
                        // Hit tests report block containers (`<p>`) rather than text nodes; check node and children.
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
                                        cur = hierarchy.get(n).and_then(|h| h.next_sibling_id());
                                    }
                                    false
                                });
                        has_text
                            && states.get(nid).is_some_and(|sn| {
                                azul_layout::solver3::getters::is_text_selectable(
                                    &lr.styled_dom,
                                    nid,
                                    &sn.styled_node_state,
                                )
                            })
                    })
                })
            });
            if let Some(lw) = self.get_layout_window_mut() {
                if left_down && !lw.prev_left_down {
                    // Also arm selection drag when pressing a selection handle (which may hang outside text).
                    let press_on_handle = pos.is_some_and(|p| lw.selection_handle_at(p).is_some());
                    lw.text_selection_drag_anchor = super::touch_selection::press_selection_anchor(
                        press_on_editable,
                        press_on_handle,
                        finger_down,
                        pos,
                    );
                } else if !left_down {
                    lw.text_selection_drag_anchor = None;
                    // The finger lifted: whatever handle was held is released.
                    lw.end_selection_handle_drag();
                }
                lw.prev_left_down = left_down;
            }
        }

        let current_window_state = self.get_current_window_state();

        // Filter events via the configurable input interpreter callback.
        // Default: standard desktop keybindings (arrows, Ctrl+C/V, etc.)
        // Can be replaced on LayoutWindow for vim, game controls, etc.
        let pre_filter = if let Some(layout_window) = self.get_layout_window() {
            use azul_core::events::{InputInterpreterInfo, InputInterpreterState};
            let seat_focus = azul_core::events::seat_focus_of_events(
                &synthetic_events,
                &layout_window.focus_manager,
            );
            let info = InputInterpreterInfo {
                events: &synthetic_events,
                seat_focus: &seat_focus,
                hit_test: hit_test_for_dispatch.as_ref(),
                keyboard_state: &current_window_state.keyboard_state,
                mouse_state: &current_window_state.mouse_state,
                state: InputInterpreterState {
                    focused_node: layout_window.focus_manager.get_focused_node().copied(),
                    // Only text-editing focus claims arrow keys; other widgets and scroll containers keep them.
                    focus_is_editable: layout_window
                        .focus_manager
                        .get_focused_node()
                        .and_then(|f| {
                            let node = f.node.into_crate_internal()?;
                            let lr = layout_window.layout_results.get(&f.dom)?;
                            Some(
                                azul_layout::solver3::getters::is_node_contenteditable_inherited(
                                    &lr.styled_dom,
                                    node,
                                ),
                            )
                        })
                        .unwrap_or(false),
                    click_count: 1,
                    // Where the press that began this drag landed — latched
                    // above, and only when it was on an editable.
                    drag_start_position: layout_window.text_selection_drag_anchor,
                    has_selection: layout_window
                        .text_edit_manager
                        .multi_cursor
                        .as_ref()
                        .map(|mc| {
                            mc.local_selections().any(|s| {
                                matches!(&s.selection, azul_core::selection::Selection::Range(_))
                            })
                        })
                        .unwrap_or(false),
                    // A focus with a Paste callback (a terminal: no text of
                    // its own, no selection the engine knows) asks for the
                    // paste chord - only the engine can read the clipboard.
                    focus_hears_paste: layout_window
                        .focus_manager
                        .get_focused_node()
                        .and_then(|f| {
                            let node = f.node.into_crate_internal()?;
                            let lr = layout_window.layout_results.get(&f.dom)?;
                            Some(azul_layout::solver3::getters::node_has_callback_for(
                                &lr.styled_dom,
                                node,
                                azul_core::dom::EventFilter::Focus(
                                    azul_core::events::FocusEventFilter::Paste,
                                ),
                            ))
                        })
                        .unwrap_or(false),
                },
            };
            let interpreter = &layout_window.input_interpreter;
            let ctx = interpreter
                .ctx
                .as_ref()
                .map(|r| r.clone())
                .unwrap_or_else(|| RefAny::new(EmptyRefAnyData(0)));
            // SAFETY / no-store invariant:
            // `InputInterpreterCallbackType` is an `extern "C" fn`, which cannot be
            // generic over a lifetime, so its info pointer is typed
            // `*const InputInterpreterInfo<'static>`. The `info` we pass actually
            // borrows this stack frame (events, hit_test, keyboard/mouse state),
            // so the `'static` here is a deliberate lifetime *erasure*, not a real
            // promise that the data lives forever.
            //
            // The contract every interpreter callback must uphold (and the built-in
            // `default_input_interpreter_extern` does): the pointer and anything
            // reachable through it are valid ONLY for the duration of this
            // synchronous `(interpreter.cb)(...)` call. The callback must read it
            // immediately and must NOT store the pointer, nor any reference derived
            // from it, beyond the call. `info` is guaranteed live across the call
            // because it is dropped only at the end of this block, after the call
            // returns.
            let info_ptr =
                &info as *const InputInterpreterInfo as *const InputInterpreterInfo<'static>;
            // direct-cb-call: the interpreter's context is its first argument.
            (interpreter.cb)(ctx, info_ptr)
        } else {
            PreCallbackFilterResult {
                system_changes: Vec::new(),
                user_events: synthetic_events.clone(),
            }
        };

        // Track overall processing result
        let mut result = ProcessEventResult::DoNothing;

        // VirtualView re-invocation for scroll edge detection runs inside `apply_user_change` (`ScrollTo`).

        // Get external callbacks for system time
        let external = ExternalSystemCallbacks::rust_internal();

        // Apply pre-callback system changes, deferring Copy/Cut/Paste until after W3C clipboard callbacks can veto.
        let mut deferred_clipboard: Vec<SystemChange> = Vec::new();
        for system_change in &pre_filter.system_changes {
            match system_change {
                SystemChange::CopyToClipboard
                | SystemChange::CutToClipboard { .. }
                | SystemChange::PasteFromClipboard => {
                    deferred_clipboard.push(system_change.clone());
                }
                _ => {
                    let r = self.apply_system_change(system_change);
                    result = result.max(r);
                }
            }
        }

        // Event filtering and callback dispatch (W3C propagation)

        // Capture focus state before callbacks for post-callback filtering
        let old_focus = self
            .get_layout_window()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied());

        // Dispatch user events via W3C propagation while deferring immediate content-change layouts.
        let deferring = core::mem::replace(&mut self.get_common_mut().defer_content_layout, true);
        let (changes_result, callback_update, prevent_default, scroll_prevented) =
            self.dispatch_events_propagated(&pre_filter.user_events);
        // What `press_back` asks after the key pass it ran: did the app take the key?
        if pre_filter
            .user_events
            .iter()
            .any(|e| e.event_type == azul_core::events::EventType::KeyDown)
        {
            self.get_common_mut().key_default_prevented = prevent_default;
        }
        self.get_common_mut().defer_content_layout = deferring;
        result = result.max(changes_result);

        // Emit `AZ_FOCUS_TRACE` summary for key routing.
        if self.focus_trace() {
            let is_popup =
                super::transient::mailbox_of(self.get_current_window_state()).is_some();
            let key = self
                .get_current_window_state()
                .keyboard_state
                .current_virtual_keycode
                .into_option();
            for e in pre_filter
                .user_events
                .iter()
                .filter(|e| e.event_type == azul_core::events::EventType::KeyDown)
            {
                eprintln!(
                    "[focus] KeyDown {key:?} reached window {} (popup={is_popup}): target={:?} \
                     focused={old_focus:?} prevented={prevent_default}",
                    self.registry_window_id(),
                    e.target
                );
            }
        }

        // Clear per-pass wheel/pinch state after dispatch (`CallbackInfo::get_scroll_delta`/`get_pinch`
        // read them live) and cancel queued scroll input if a `Scroll` callback called `preventDefault`.
        let wheel_claimed = scroll_prevented;
        if let Some(w) = self.get_layout_window_mut() {
            if wheel_claimed {
                w.scroll_manager.cancel_queued_scroll_input();
            }
            // Discard pass-local wheel/gesture state after dispatch so later vetoes cannot consume future scrolls.
            w.scroll_manager.forget_queued_scroll_input();
            w.scroll_manager.pending_wheel_event = None;
            w.gesture_drag_manager.clear_native_gesture();
            // A touch pinch dispatched this pass does not `begin` its gesture
            // again on the next pass that sees the same two touches.
            w.gesture_drag_manager.note_pinch_dispatched();
        }

        // Dispatch deferred W3C clipboard events and run default OS clipboard actions unless prevented.
        if !deferred_clipboard.is_empty() {
            let clip_target = old_focus.unwrap_or(azul_core::dom::DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            });
            let has_paste = deferred_clipboard
                .iter()
                .any(|c| matches!(c, SystemChange::PasteFromClipboard));
            if has_paste {
                let pasted = self.read_clipboard_payload()
                    .as_ref()
                    .and_then(payload_to_clipboard_content);
                if let Some(clipboard_content) = pasted {
                    if let Some(lw) = self.get_layout_window_mut() {
                        lw.clipboard_manager.set_paste_content(clipboard_content);
                    }
                }
            }
            let now_ts = {
                #[cfg(feature = "std")]
                {
                    azul_core::task::Instant::from(std::time::Instant::now())
                }
                #[cfg(not(feature = "std"))]
                {
                    azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0))
                }
            };
            let clip_events: Vec<azul_core::events::SyntheticEvent> = deferred_clipboard
                .iter()
                .map(|c| {
                    let et = match c {
                        SystemChange::CopyToClipboard => azul_core::events::EventType::Copy,
                        SystemChange::CutToClipboard { .. } => azul_core::events::EventType::Cut,
                        _ => azul_core::events::EventType::Paste,
                    };
                    azul_core::events::SyntheticEvent::new(
                        et,
                        azul_core::events::EventSource::User,
                        clip_target,
                        now_ts.clone(),
                        azul_core::events::EventData::None,
                    )
                })
                .collect();
            let (clip_result, _clip_update, clip_prevented, _) =
                self.dispatch_events_propagated(&clip_events);
            result = result.max(clip_result);
            if !clip_prevented {
                for change in &deferred_clipboard {
                    let r = self.apply_system_change(change);
                    result = result.max(r);
                }
            }
            if has_paste {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.clipboard_manager.clear_paste();
                }
            }
        }

        let mut should_recurse = false;

        use azul_core::callbacks::Update;
        match callback_update {
            Update::RefreshDom => {
                self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                should_recurse = true;
            }
            Update::RefreshDomAllWindows => {
                self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                result = result.max(ProcessEventResult::ShouldRegenerateDomAllWindows);
                should_recurse = true;
            }
            Update::DoNothing => {}
        }

        // Post-callback system changes

        let mut post_system_changes: Vec<SystemChange> = Vec::new();

        // Auto-activate node drag
        let had_drag_start = pre_filter
            .user_events
            .iter()
            .any(|e| matches!(e.event_type, azul_core::events::EventType::DragStart));

        if had_drag_start {
            // Classify DragStart against the press-point node rather than current hover.
            let press_target = drag_classification_target(
                self.drag_source_node(),
                pre_filter
                    .user_events
                    .iter()
                    .find(|e| matches!(e.event_type, azul_core::events::EventType::DragStart))
                    .map(|e| e.target),
            );

            // Detect which drag activation to perform (pure analysis, no mutation)
            let drag_activation = if let Some(layout_window) = self.get_layout_window() {
                use azul_layout::managers::hover::InputPointId;
                let hit_test = layout_window
                    .hover_manager
                    .get_current(&InputPointId::Mouse)
                    .cloned();

                if let Some(hit_test) = hit_test {
                    let mut found = None;
                    'outer: for (dom_id, hit_test_data) in &hit_test.hovered_nodes {
                        if let Some(layout_result) = layout_window.layout_results.get(dom_id) {
                            let node_data_container =
                                layout_result.styled_dom.node_data.as_container();
                            let node_hierarchy =
                                layout_result.styled_dom.node_hierarchy.as_container();

                            let deepest_node = hit_test_data
                                .regular_hit_test_nodes
                                .iter()
                                .max_by_key(|(node_id, _)| {
                                    let mut depth = 0usize;
                                    let mut current = Some(**node_id);
                                    while let Some(nid) = current {
                                        depth += 1;
                                        current =
                                            node_hierarchy.get(nid).and_then(|h| h.parent_id());
                                    }
                                    depth
                                });

                            // The press node wins; the deepest node under the
                            // pointer NOW is only the fallback for a drag whose
                            // press position could not be hit-tested.
                            let start_node = press_target
                                .filter(|t| t.dom == *dom_id)
                                .and_then(|t| t.node.into_crate_internal())
                                .or(deepest_node.map(|(n, _)| *n));
                            if let Some(target_node_id) = start_node {
                                let mut current = Some(target_node_id);
                                while let Some(node_id) = current {
                                    if let Some(node_data) = node_data_container.get(node_id) {
                                        let is_draggable =
                                            node_data.attributes().as_ref().iter().any(|attr| {
                                                matches!(
                                                    attr,
                                                    azul_core::dom::AttributeType::Draggable(true)
                                                )
                                            });
                                        if is_draggable {
                                            found = Some(SystemChange::ActivateNodeDrag {
                                                dom_id: *dom_id,
                                                node_id,
                                            });
                                            break 'outer;
                                        }
                                    }
                                    current =
                                        node_hierarchy.get(node_id).and_then(|h| h.parent_id());
                                }
                            }
                        }
                    }
                    found
                } else {
                    None
                }
            } else {
                None
            };

            match drag_activation {
                Some(change) => {
                    post_system_changes.push(change);
                    post_system_changes.push(SystemChange::InitDragVisualState);
                }
                None => {
                    post_system_changes.push(SystemChange::ActivateWindowDrag);
                }
            }

            // Store the drag source node so DragStart/Drag/DragEnd target it throughout the gesture.
            if let Some(source) = self.drag_source_node() {
                if let Some(lw) = self.get_layout_window_mut() {
                    lw.gesture_drag_manager.set_drag_source_node(source);
                }
            }
        }

        // Set `:drag-over` pseudo-state on `DragEnter` / `DragLeave` targets
        for event in &pre_filter.user_events {
            match event.event_type {
                azul_core::events::EventType::DragEnter => {
                    post_system_changes.push(SystemChange::SetDragOverState {
                        target: event.target,
                        active: true,
                    });
                    post_system_changes.push(SystemChange::UpdateDropTarget {
                        target: event.target,
                    });
                }
                azul_core::events::EventType::DragLeave => {
                    post_system_changes.push(SystemChange::SetDragOverState {
                        target: event.target,
                        active: false,
                    });
                }
                _ => {}
            }
        }

        // Force re-render during active drag
        let is_node_dragging = self
            .get_layout_window()
            .map(|lw| lw.gesture_drag_manager.is_node_drag_active())
            .unwrap_or(false);
        if is_node_dragging {
            post_system_changes.push(SystemChange::UpdateDragGpuTransform);
        }

        // Deactivate drag on `DragEnd`
        let had_drag_end = pre_filter
            .user_events
            .iter()
            .any(|e| matches!(e.event_type, azul_core::events::EventType::DragEnd));
        if had_drag_end {
            post_system_changes.push(SystemChange::DeactivateDrag);
        }

        // Post-callback internal event filtering

        let new_focus = self
            .get_layout_window()
            .and_then(|lw| lw.focus_manager.get_focused_node().copied());

        // Post-filter via configurable callback (default: scroll-into-view, auto-scroll)
        let post_filter_changes = if let Some(layout_window) = self.get_layout_window() {
            let pf = &layout_window.post_filter;
            let slice = azul_core::events::SystemChangeVecSlice {
                ptr: pre_filter.system_changes.as_ptr(),
                len: pre_filter.system_changes.len(),
            };
            let old_dn = old_focus.unwrap_or(azul_core::dom::DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(None),
            });
            let new_dn = new_focus.unwrap_or(azul_core::dom::DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(None),
            });
            let ctx = pf
                .ctx
                .as_ref()
                .map(|r| r.clone())
                .unwrap_or_else(|| RefAny::new(EmptyRefAnyData(0)));
            // direct-cb-call: the policy's context is its first argument.
            let result_vec: azul_core::events::SystemChangeVec =
                (pf.cb)(ctx, prevent_default, slice, old_dn, new_dn);
            result_vec.into_library_owned_vec()
        } else {
            azul_core::events::post_callback_filter_system_changes(
                prevent_default,
                &pre_filter.system_changes,
                old_focus,
                new_focus,
            )
        };
        post_system_changes.extend(post_filter_changes);

        // Detect if focus changed (for focus event dispatch later)
        let focus_changed = post_system_changes
            .iter()
            .any(|c| matches!(c, SystemChange::SetFocus { .. }));

        // Apply all post-callback system changes via apply_system_change
        for system_change in &post_system_changes {
            let r = self.apply_system_change(system_change);
            result = result.max(r);
        }

        // Apply pending text edits and reveal the caret only when an edit actually landed.
        let should_apply_text_input = post_system_changes
            .iter()
            .any(|c| matches!(c, SystemChange::ApplyPendingTextInput));

        if should_apply_text_input {
            let landed = self
                .get_layout_window_mut()
                .map(|lw| lw.apply_pending_text_and_reveal());
            if let Some(landed) = landed {
                result = result.max(landed.event_result());
                if landed.revealed {
                    result = result.max(ProcessEventResult::ShouldReRenderCurrentWindow);
                    should_recurse = true;
                }
            }
        } else if prevent_default {
            // Discard vetoed pending text edits so they do not apply on a subsequent pass.
            if let Some(lw) = self.get_layout_window_mut() {
                lw.text_input_manager.clear_changeset();
            }
        }

        // Mouse click-to-focus (W3C default behavior)
        let mut mouse_click_focus_changed = false;
        if !prevent_default {
            let has_mouse_down = synthetic_events
                .iter()
                .any(|e| matches!(e.event_type, azul_core::events::EventType::MouseDown));

            if has_mouse_down {
                // Find nearest focusable ancestor along the front-most hit's event path for the pressing seat.
                let press_seat = synthetic_events
                    .iter()
                    .find(|e| e.event_type == azul_core::events::EventType::MouseDown)
                    .map_or(
                        azul_core::window::PRIMARY_POINTER_SEAT,
                        azul_layout::managers::hover::seat_of_event,
                    );
                let hit_for_focus = if press_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                    hit_test_for_dispatch.clone()
                } else {
                    self.get_layout_window().and_then(|lw| {
                        lw.hover_manager
                            .get_current(&InputPointId::for_seat(press_seat))
                            .cloned()
                    })
                };
                let clicked_focusable_node = match (&hit_for_focus, self.get_layout_window()) {
                    (Some(hit_test), Some(layout_window)) => {
                        let results = &layout_window.layout_results;
                        let virtual_views = &layout_window.virtual_view_manager;
                        azul_layout::managers::hover::focusable_under_pointer(
                            hit_test,
                            |dom_id, nid| {
                                results.get(&dom_id).is_some_and(|lr| {
                                    lr.styled_dom
                                        .node_data
                                        .as_container()
                                        .get(nid)
                                        .is_some_and(azul_core::dom::NodeData::is_focusable)
                                })
                            },
                            |dom_id, nid| {
                                results
                                    .get(&dom_id)
                                    .and_then(|lr| lr.styled_dom.event_parent_of(nid))
                            },
                            // Past a VirtualView page's root the walk goes on
                            // at its host (user ruling 2026-10-03).
                            |dom_id| virtual_views.host_of_nested_dom(dom_id),
                        )
                    }
                    _ => None,
                };

                if press_seat != azul_core::window::PRIMARY_POINTER_SEAT {
                    // Move only the non-primary seat's focus without disturbing primary focus or caret.
                    let seat_old = self
                        .get_layout_window()
                        .and_then(|lw| lw.focus_manager.focused_node_for(press_seat));
                    if seat_old != clicked_focusable_node {
                        let r = self.apply_system_change(&SystemChange::SetSeatFocus {
                            seat_id: press_seat,
                            new_focus: clicked_focusable_node,
                            old_focus: seat_old,
                        });
                        result = result.max(r);
                    }
                } else if let Some(new_focus_target) = clicked_focusable_node {
                    // DOM + node: the same index in another DOM (a page in a
                    // VirtualView) is a different node and a real focus move.
                    if old_focus != Some(new_focus_target) {
                        let r = self.apply_system_change(&SystemChange::SetFocus {
                            new_focus: Some(new_focus_target),
                            old_focus,
                            // Pointer focus does not show the keyboard focus ring.
                            visible: false,
                        });
                        result = result.max(r);
                        mouse_click_focus_changed = true;
                    }
                } else if old_focus.is_some() {
                    // Clicking a non-focusable area blurs current focus unless pressing a scrollbar.
                    let on_scrollbar = hit_test_for_dispatch.as_ref().is_some_and(|ht| {
                        ht.hovered_nodes
                            .values()
                            .any(|h| !h.scrollbar_hit_test_nodes.is_empty())
                    });
                    if !on_scrollbar {
                        let r = self.apply_system_change(&SystemChange::SetFocus {
                            new_focus: None,
                            old_focus,
                            visible: false,
                        });
                        result = result.max(r);
                        mouse_click_focus_changed = true;
                    }
                }
            }
        }

        // Keyboard default actions (Tab navigation, Enter/Space activation, Escape)
        let mut default_action_focus_changed = false;
        let mut synthetic_click_target: Option<azul_core::dom::DomNodeId> = None;
        // The editing host whose typing style a format key just toggled
        // (Ctrl/Cmd+B / I / U at a caret): told after the match, like the
        // synthetic click (EVENTS7).
        let mut typing_style_changed_at: Option<azul_core::dom::DomNodeId> = None;

        // The Escape of the system's BACK (`press_back`) is heard by the handlers above; its default action (clear
        // the focus) is not BACK's: it does not run.
        let back_pass = self
            .get_layout_window()
            .is_some_and(LayoutWindow::is_back_key_pass);
        if !prevent_default && !back_pass {
            let has_key_event = pre_filter
                .user_events
                .iter()
                .any(|e| matches!(e.event_type, azul_core::events::EventType::KeyDown));

            if has_key_event {
                // Run default actions for every seat that pressed a key in this pass, in arrival order.
                let mut key_seats: Vec<u64> = Vec::new();
                for e in pre_filter
                    .user_events
                    .iter()
                    .filter(|e| matches!(e.event_type, azul_core::events::EventType::KeyDown))
                {
                    let seat = azul_layout::managers::hover::seat_of_event(e);
                    if !key_seats.contains(&seat) {
                        key_seats.push(seat);
                    }
                }
                for key_seat in key_seats {
                    let current_window_state = self.get_current_window_state();
                    let keyboard_state = if key_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                        &current_window_state.keyboard_state
                    } else {
                        current_window_state
                            .keyboard_seat(key_seat)
                            .unwrap_or(&current_window_state.keyboard_state)
                    };
                    let focused_node = if key_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                        old_focus
                    } else {
                        self.get_layout_window()
                            .and_then(|lw| lw.focus_manager.focused_node_for(key_seat))
                    };
                    let layout_window = self.get_layout_window();

                    if let Some(layout_window) = layout_window {
                        // Query editing state so Enter/Backspace/Delete at block boundaries produce structural edits.
                        let editing_state = layout_window
                            .build_editing_query_state_for_seat(key_seat, focused_node);
                        // Run spatial navigation against live geometry (scroll offsets, transforms, focus scope).
                        let default_action_result = layout_window.keyboard_default_action(
                            keyboard_state,
                            focused_node,
                            prevent_default,
                            editing_state.as_ref(),
                        );
                        focus_trace!(
                            focus_trace_on,
                            "key default action (seat {key_seat}, focused {focused_node:?}): {:?}",
                            default_action_result.action
                        );

                        if default_action_result.has_action() {
                            use azul_core::events::DefaultAction;

                            match &default_action_result.action {
                                DefaultAction::FocusNext
                                | DefaultAction::FocusPrevious
                                | DefaultAction::FocusFirst
                                | DefaultAction::FocusLast
                                | DefaultAction::FocusUp
                                | DefaultAction::FocusDown
                                | DefaultAction::FocusLeft
                                | DefaultAction::FocusRight => {
                                    let focus_target =
                                    azul_layout::default_actions::default_action_to_focus_target(
                                        &default_action_result.action,
                                    );
                                    if let Some(focus_target) = focus_target {
                                        // Resolve target using the same live layout environment.
                                        let resolve_result = layout_window
                                            .resolve_focus_target_live(&focus_target, focused_node);
                                        // Tab with no tabbable target keeps existing focus (browser behavior).
                                        use azul_layout::managers::focus_cursor::FocusResolution;
                                        if let Ok(FocusResolution::Resolved(new_focus_node)) =
                                            resolve_result
                                        {
                                            let change = if key_seat
                                                == azul_core::window::PRIMARY_POINTER_SEAT
                                            {
                                                SystemChange::SetFocus {
                                                    new_focus: Some(new_focus_node),
                                                    old_focus: focused_node,
                                                    // Keyboard focus shows the `:focus-visible` ring.
                                                    visible: true,
                                                }
                                            } else {
                                                SystemChange::SetSeatFocus {
                                                    seat_id: key_seat,
                                                    new_focus: Some(new_focus_node),
                                                    old_focus: focused_node,
                                                }
                                            };
                                            let r = self.apply_system_change(&change);
                                            result = result.max(r);
                                            default_action_focus_changed = true;
                                        }
                                    }
                                }

                                DefaultAction::ClearFocus => {
                                    let change =
                                        if key_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                                            SystemChange::SetFocus {
                                                new_focus: None,
                                                old_focus,
                                                visible: false,
                                            }
                                        } else {
                                            SystemChange::SetSeatFocus {
                                                seat_id: key_seat,
                                                new_focus: None,
                                                old_focus: focused_node,
                                            }
                                        };
                                    let r = self.apply_system_change(&change);
                                    result = result.max(r);
                                    default_action_focus_changed = true;
                                }

                                DefaultAction::ActivateFocusedElement { target } => {
                                    synthetic_click_target = Some(*target);
                                    // Keep `:active` state raised until KeyUp releases it.
                                    if let (Some(node), Some(lw)) = (
                                        target.node.into_crate_internal(),
                                        self.get_layout_window_mut(),
                                    ) {
                                        lw.focus_manager.pressed_by_key = true;
                                        let mut pressed = std::collections::BTreeMap::new();
                                        pressed.insert(target.dom, vec![node]);
                                        result =
                                            result.max(apply_active_restyle(lw, pressed, false));
                                    }
                                }

                                DefaultAction::InsertLineBreakAtCursor { target } => {
                                    // Plain-text Enter/Shift+Enter: record and apply a literal `\n` immediately.
                                    if let Some(lw) = self.get_layout_window_mut() {
                                        if let Some(node_id) = target.node.into_crate_internal() {
                                            let old_inline =
                                                lw.get_text_before_textinput(target.dom, node_id);
                                            let old_text =
                                                lw.extract_text_from_inline_content(&old_inline);
                                            use azul_layout::managers::text_input::TextInputSource;
                                            lw.text_input_manager.record_input(
                                                *target,
                                                "\n".to_string(),
                                                old_text,
                                                TextInputSource::Keyboard,
                                            );
                                        }
                                    }
                                    // Land it, and reveal the caret only if it
                                    // landed - the same tail the pass runs.
                                    let landed = self
                                        .get_layout_window_mut()
                                        .map(|lw| lw.apply_pending_text_and_reveal());
                                    if let Some(landed) = landed {
                                        result = result.max(landed.event_result());
                                        if landed.revealed {
                                            result = result.max(
                                                ProcessEventResult::ShouldReRenderCurrentWindow,
                                            );
                                        }
                                    }
                                    // Applied outside the record pipeline's event
                                    // window — owe the host its Input dispatch.
                                    if let Some(lw) = self.get_layout_window_mut() {
                                        lw.text_edit_manager
                                            .pending_edit_notifications
                                            .push(*target);
                                    }
                                }

                                DefaultAction::SplitBlockAtCursor { .. }
                                | DefaultAction::MergeWithPrevious { .. }
                                | DefaultAction::MergeWithNext { .. } => {
                                    // Record structural edit without mutating DOM; charge relayout for materialized preview.
                                    if let Some(lw) = self.get_layout_window_mut() {
                                        if lw
                                            .record_structural_default_action_for_seat(
                                                key_seat,
                                                &default_action_result.action,
                                            )
                                            .is_some()
                                        {
                                            result = result
                                                .max(ProcessEventResult::ShouldIncrementalRelayout);
                                        }
                                    }
                                }

                                DefaultAction::ScrollFocusedContainer { direction, amount } => {
                                    // Scroll the nearest overflowing container around focused or hovered node.
                                    if let Some(lw) = self.get_layout_window_mut() {
                                        let focused = lw.focus_manager.focused_node;
                                        let now: azul_core::task::Instant = std::time::Instant::now().into();
                                        if lw.scroll_focused_container_by_keyboard(
                                            focused,
                                            *direction,
                                            *amount,
                                            std::time::Duration::from_millis(150).into(),
                                            now,
                                        ) {
                                            result = result.max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
                                        }
                                    }
                                }

                                DefaultAction::ScrollContainer {
                                    container,
                                    direction,
                                    amount,
                                } => {
                                    // Scroll container hit by css-nav-1 spatial navigation boundary.
                                    if let Some(lw) = self.get_layout_window_mut() {
                                        let now: azul_core::task::Instant =
                                            std::time::Instant::now().into();
                                        if lw.scroll_container_by_keyboard(
                                            *container,
                                            *direction,
                                            *amount,
                                            std::time::Duration::from_millis(150).into(),
                                            now,
                                        ) {
                                            result = result.max(
                                                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow,
                                            );
                                        }
                                    }
                                }

                                DefaultAction::None => {}

                                DefaultAction::SubmitForm { form_node } => {
                                    // Submit the target form node.
                                    let now = {
                                        #[cfg(feature = "std")]
                                        {
                                            azul_core::task::Instant::from(std::time::Instant::now())
                                        }
                                        #[cfg(not(feature = "std"))]
                                        {
                                            azul_core::task::Instant::Tick(
                                                azul_core::task::SystemTick::new(0),
                                            )
                                        }
                                    };
                                    // Validate form controls before submitting (HTML order: emit `Invalid` and abort on failure).
                                    let invalid = {
                                        let lw = self.get_layout_window();
                                        lw.map(|lw| {
                                            azul_layout::form::validate_form(
                                                *form_node,
                                                &lw.layout_results,
                                                &|node| {
                                                    let id = node.node.into_crate_internal()?;
                                                    let content =
                                                        lw.get_text_before_textinput(node.dom, id);
                                                    Some(
                                                        lw.extract_text_from_inline_content(
                                                            &content,
                                                        ),
                                                    )
                                                },
                                            )
                                        })
                                        .unwrap_or_default()
                                    };

                                    if invalid.is_empty() {
                                        // Clear stale validation errors once the form passes validation.
                                        if let Some(lw) = self.get_layout_window_mut() {
                                            lw.form_validation_manager.set_failures([]);
                                        }
                                        let ev = azul_core::events::SyntheticEvent::new(
                                            azul_core::events::EventType::Submit,
                                            azul_core::events::EventSource::User,
                                            *form_node,
                                            now,
                                            azul_core::events::EventData::None,
                                        );
                                        let (r, _u, _p, _s) = self.dispatch_events_propagated(&[ev]);
                                        result = result.max(r);
                                    } else {
                                        // Store validation states before dispatching `Invalid` so `get_validity_state` sees them.
                                        if let Some(lw) = self.get_layout_window_mut() {
                                            lw.form_validation_manager.set_failures(
                                                invalid.iter().map(|f| (f.node, f.state)),
                                            );
                                        }
                                        // Dispatch `Invalid` for all failing controls in document order.
                                        let events: Vec<_> = invalid
                                            .iter()
                                            .map(|failure| {
                                                azul_core::events::SyntheticEvent::new(
                                                    azul_core::events::EventType::Invalid,
                                                    azul_core::events::EventSource::User,
                                                    failure.node,
                                                    now.clone(),
                                                    azul_core::events::EventData::None,
                                                )
                                            })
                                            .collect();
                                        let (r, _u, _p, _s) = self.dispatch_events_propagated(&events);
                                        result = result.max(r);
                                    }
                                }

                                DefaultAction::ResetForm { form_node } => {
                                    let now = {
                                        #[cfg(feature = "std")]
                                        {
                                            azul_core::task::Instant::from(std::time::Instant::now())
                                        }
                                        #[cfg(not(feature = "std"))]
                                        {
                                            azul_core::task::Instant::Tick(
                                                azul_core::task::SystemTick::new(0),
                                            )
                                        }
                                    };
                                    // Fire cancellable `Reset` before restoring default `value` attributes (HTML order).
                                    let ev = azul_core::events::SyntheticEvent::new(
                                        azul_core::events::EventType::Reset,
                                        azul_core::events::EventSource::User,
                                        *form_node,
                                        now,
                                        azul_core::events::EventData::None,
                                    );
                                    let (r, _u, prevented, _s) = self.dispatch_events_propagated(&[ev]);
                                    result = result.max(r);

                                    if !prevented {
                                        // Restore each control's default `Value` attribute.
                                        let restores = self
                                            .get_layout_window()
                                            .map(|lw| {
                                                azul_layout::form::default_values(
                                                    *form_node,
                                                    &lw.layout_results,
                                                )
                                            })
                                            .unwrap_or_default();
                                        for (node, value) in restores {
                                            let change =
                                            azul_layout::callbacks::CallbackChange::ChangeNodeText {
                                                node_id: node,
                                                text: value.into(),
                                            };
                                            result = result.max(self.apply_user_change(&change));
                                        }
                                    }
                                }

                                DefaultAction::ToggleTextFormat { target, format } => {
                                    // Toggle caret typing format (`Ctrl/Cmd+B/I/U`) for the primary seat.
                                    if key_seat == azul_core::window::PRIMARY_POINTER_SEAT
                                        && self
                                            .get_layout_window_mut()
                                            .is_some_and(|lw| lw.toggle_text_format(*target, *format))
                                    {
                                        typing_style_changed_at = Some(*target);
                                    }
                                }

                                DefaultAction::UndoTextEdit { target } => {
                                    // Primary-seat `Ctrl/Cmd+Z` undo (non-primary seats route via `SeatShortcut`).
                                    if key_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                                        let change = SystemChange::UndoTextEdit { target: *target };
                                        result = result.max(self.apply_system_change(&change));
                                    }
                                }

                                DefaultAction::RedoTextEdit { target } => {
                                    if key_seat == azul_core::window::PRIMARY_POINTER_SEAT {
                                        let change = SystemChange::RedoTextEdit { target: *target };
                                        result = result.max(self.apply_system_change(&change));
                                    }
                                }

                                DefaultAction::CloseModal { .. } | DefaultAction::SelectAllText => {
                                    // Placeholder for future implementation
                                }
                            }
                        }
                    }
                }
            }
        }

        // Gamepad D-pad spatial navigation; drain edge mask unconditionally so vetoed presses do not linger.
        let gamepad_pressed = self
            .get_layout_window_mut()
            .map_or(0, |lw| lw.gamepad_manager.take_pending_pressed());
        if !prevent_default && gamepad_pressed != 0 {
            use azul_layout::managers::focus_cursor::FocusResolution;

            let action =
                azul_layout::default_actions::determine_gamepad_default_action(gamepad_pressed);
            if let Some(focus_target) =
                azul_layout::default_actions::default_action_to_focus_target(&action)
            {
                let focused_node = old_focus;
                if let Some(layout_window) = self.get_layout_window() {
                    // The live env (scroll offsets, transforms, focus scope),
                    // the same one the arrow keys use.
                    let resolve_result =
                        layout_window.resolve_focus_target_live(&focus_target, focused_node);
                    // Keep current focus when no target exists in the pressed direction.
                    if let Ok(FocusResolution::Resolved(new_focus_node)) = resolve_result {
                        let r = self.apply_system_change(&SystemChange::SetFocus {
                            new_focus: Some(new_focus_node),
                            old_focus: focused_node,
                            // A D-pad is a keyboard-class navigation device,
                            // so the focus ring must show.
                            visible: true,
                        });
                        result = result.max(r);
                        default_action_focus_changed = true;
                    }
                }
            }
        }

        // Dispatch post-commit `Input` / `TextChanged` notifications.
        result = result.max(self.dispatch_text_notifications());

        // Synthetic click dispatch (from Enter/Space activation)
        if let Some(click_target) = synthetic_click_target {
            if depth + 1 < MAX_EVENT_RECURSION_DEPTH {
                // Create a SyntheticEvent for the click and dispatch through propagation
                let click_event = azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::Click,
                    azul_core::events::EventSource::User,
                    click_target,
                    {
                        #[cfg(feature = "std")]
                        {
                            azul_core::task::Instant::from(std::time::Instant::now())
                        }
                        #[cfg(not(feature = "std"))]
                        {
                            azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0))
                        }
                    },
                    azul_core::events::EventData::None,
                );

                let (click_changes_result, click_update, _, _) =
                    self.dispatch_events_propagated(&[click_event]);
                result = result.max(click_changes_result);

                if matches!(
                    click_update,
                    Update::RefreshDom | Update::RefreshDomAllWindows
                ) {
                    self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                    should_recurse = true;
                }

                log_debug!(
                    super::debug_server::LogCategory::Input,
                    "[Event] Dispatched synthetic click for element activation: {:?}",
                    click_target
                );
            }
        }

        // Notify editing host of typing-style changes after the toggle.
        if let Some(host) = typing_style_changed_at {
            if depth + 1 < MAX_EVENT_RECURSION_DEPTH {
                let changed = azul_core::events::SyntheticEvent::new(
                    azul_core::events::EventType::TypingStyleChanged,
                    azul_core::events::EventSource::User,
                    host,
                    azul_core::task::Instant::now(),
                    azul_core::events::EventData::None,
                );
                let (changed_result, changed_update, _, _) =
                    self.dispatch_events_propagated(&[changed]);
                result = result.max(changed_result);
                if matches!(
                    changed_update,
                    Update::RefreshDom | Update::RefreshDomAllWindows
                ) {
                    self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                }
            }
        }

        // Trace-level log because this runs on every event pass including mouse moves.
        log_trace!(
            super::debug_server::LogCategory::Input,
            "[Event] Focus check: focus_changed={}, default_action_focus_changed={}, \
             mouse_click_focus_changed={}, depth={}, old_focus={:?}",
            focus_changed,
            default_action_focus_changed,
            mouse_click_focus_changed,
            depth,
            old_focus
        );

        if (focus_changed || default_action_focus_changed || mouse_click_focus_changed)
            && depth + 1 < MAX_EVENT_RECURSION_DEPTH
        {
            // Capture new focus before clearing selections.
            let new_focus = self
                .get_layout_window()
                .and_then(|lw| lw.focus_manager.get_focused_node().copied());

            log_debug!(
                super::debug_server::LogCategory::Input,
                "[Event] Focus changed! old_focus={:?}, new_focus={:?}",
                old_focus,
                new_focus
            );

            // Clear selections when focus changes (standard UI behavior)
            if let Some(layout_window) = self.get_layout_window_mut() {
                if let Some(ref mut mc) = layout_window.text_edit_manager.multi_cursor {
                    if let Some(cursor) = mc.get_primary_cursor() {
                        mc.set_single_cursor(cursor);
                    }
                }
            }

            // Dispatch focus callbacks (`FocusLost` on old node, `FocusReceived` on new node)
            {
                let now = {
                    #[cfg(feature = "std")]
                    {
                        azul_core::task::Instant::from(std::time::Instant::now())
                    }
                    #[cfg(not(feature = "std"))]
                    {
                        azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0))
                    }
                };

                let mut focus_events = Vec::new();

                // FocusLost (Blur) on old node
                if let Some(old_node) = old_focus {
                    log_debug!(
                        super::debug_server::LogCategory::Input,
                        "[Event] Dispatching FocusLost to node {:?}",
                        old_node
                    );
                    focus_events.push(azul_core::events::SyntheticEvent::new(
                        azul_core::events::EventType::Blur,
                        azul_core::events::EventSource::User,
                        old_node,
                        now.clone(),
                        azul_core::events::EventData::None,
                    ));
                    // Emit `Change` once on blur when leaving an active edit session...
                    let was_editing = self
                        .get_layout_window()
                        .and_then(|lw| lw.text_edit_manager.get_editing_node_id())
                        .is_some();
                    // ...and only if the committed text differs from the focus-time snapshot.
                    let value_differs = self
                        .get_layout_window()
                        .and_then(|lw| {
                            let node_id = old_node.node.into_crate_internal()?;
                            let content = lw.get_text_before_textinput(old_node.dom, node_id);
                            let current = lw.extract_text_from_inline_content(&content);
                            lw.text_edit_manager
                                .value_changed_since_focus(old_node, &current)
                        })
                        .unwrap_or(false);
                    if was_editing && value_differs {
                        focus_events.push(azul_core::events::SyntheticEvent::new(
                            azul_core::events::EventType::Change,
                            azul_core::events::EventSource::User,
                            old_node,
                            now.clone(),
                            azul_core::events::EventData::None,
                        ));
                    }
                    // Emit bubbling `FocusOut` alongside `Blur`.
                    focus_events.push(azul_core::events::SyntheticEvent::new(
                        azul_core::events::EventType::FocusOut,
                        azul_core::events::EventSource::User,
                        old_node,
                        now.clone(),
                        azul_core::events::EventData::None,
                    ));
                }

                // FocusReceived on new node
                if let Some(new_node) = new_focus {
                    log_debug!(
                        super::debug_server::LogCategory::Input,
                        "[Event] Dispatching FocusReceived to node {:?}",
                        new_node
                    );
                    focus_events.push(azul_core::events::SyntheticEvent::new(
                        azul_core::events::EventType::Focus,
                        azul_core::events::EventSource::User,
                        new_node,
                        now.clone(),
                        azul_core::events::EventData::None,
                    ));
                    // FocusIn: the bubbling twin of Focus, same reasoning as
                    // FocusOut above.
                    focus_events.push(azul_core::events::SyntheticEvent::new(
                        azul_core::events::EventType::FocusIn,
                        azul_core::events::EventSource::User,
                        new_node,
                        now.clone(),
                        azul_core::events::EventData::None,
                    ));

                    // Record text baseline on focus so blur can detect value changes.
                    if let Some(lw) = self.get_layout_window_mut() {
                        if let Some(node_id) = new_node.node.into_crate_internal() {
                            let content = lw.get_text_before_textinput(new_node.dom, node_id);
                            let value = lw.extract_text_from_inline_content(&content);
                            lw.text_edit_manager
                                .snapshot_value_at_focus(new_node, value);
                        }
                    }
                }

                if !focus_events.is_empty() {
                    let (focus_changes_result, focus_update, _, _) =
                        self.dispatch_events_propagated(&focus_events);
                    result = result.max(focus_changes_result);
                    if matches!(
                        focus_update,
                        Update::RefreshDom | Update::RefreshDomAllWindows
                    ) {
                        self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        result = result.max(ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                    }
                }
            }

            // Update `previous_state` before recursing so the same key event does not re-trigger.
            let current = self.get_current_window_state().clone();
            self.set_previous_window_state(current);

            // Recurse to process any further events that may have been triggered
            let focus_result = self.process_window_events(depth + 1);
            result = result.max(focus_result);
        }

        // Recurse if needed (DOM regeneration)
        if should_recurse && depth + 1 < MAX_EVENT_RECURSION_DEPTH {
            // Update `previous_state` before recursing so the same input delta does not re-fire callbacks.
            let current = self.get_current_window_state().clone();
            self.set_previous_window_state(current);

            let recursive_result = self.process_window_events(depth + 1);
            result = result.max(recursive_result);
        }

        // Titlebar window drag is handled by `csd-title` DragStart/Drag callbacks.

        // Finalize pending focus changes (cursor init + blink timer)
        let r = self.apply_system_change(&SystemChange::FinalizePendingFocusChanges);
        result = result.max(r);

        // Fold incremental `:hover` restyle outcome into the pass result.
        if let Some(r) = hover_restyle_result {
            result = result.max(r);
        }

        // ...and its `:active` twin.
        if let Some(r) = active_restyle_result {
            result = result.max(r);
        }

        // Fold drag-autoscroll timer start outcome.
        if let Some(r) = autoscroll_start_result {
            result = result.max(r);
        }

        // Fold Escape / focus-loss drag cancellation outcome.
        if let Some(r) = drag_cancel_result {
            result = result.max(r);
        }

        // ...and the lists the window (de)activation rebuilt.
        if let Some(r) = activation_result {
            result = result.max(r);
        }
        result = result.max(accelerator_result);
        if let Some(r) = context_menu_result {
            result = result.max(r);
        }

        // Top-level housekeeping: re-sync capability pump timer and flush incremental a11y tree updates.
        if depth == 0 {
            self.sync_capability_pump_timer();
            self.rebuild_a11y_after_scroll_if_due();
            self.flush_a11y_tree_update();
        }

        result
    }

    /// Re-arms this window's debug-server poll (`DEBUG_TIMER_ID`) at the busy rate when a
    /// debug request is announced (no-op without a registered poll).
    fn rearm_debug_poll(&mut self) {
        #[cfg(feature = "debug-server")]
        {
            use azul_core::task::{Duration, SystemTimeDiff, TimerId};
            let id = TimerId {
                id: azul_layout::e2e::DEBUG_TIMER_ID,
            };
            let Some(timer) = self
                .get_layout_window()
                .and_then(|lw| lw.timers.get(&id))
                .cloned()
            else {
                return;
            };
            let timer = timer.with_interval(Duration::System(SystemTimeDiff::from_millis(
                azul_layout::e2e::DEBUG_POLL_BUSY_MS,
            )));
            if let Some(lw) = self.get_layout_window_mut() {
                lw.timers.insert(id, timer.clone());
            }
            self.start_timer(id.id, timer);
        }
    }

    /// Calls [`Self::rearm_debug_poll`] if a debug request was announced for this window.
    fn serve_debug_request_wake(&mut self) {
        // Re-arm per window using the per-window wake flag.
        #[cfg(feature = "debug-server")]
        if self
            .get_layout_window()
            .is_some_and(azul_layout::e2e::take_debug_request_wake_for)
        {
            self.rearm_debug_poll();
        }
    }

    fn process_timers_and_threads(&mut self) -> bool {
        use azul_core::callbacks::Update;

        // A debug request queued since the last turn re-arms the debug poll
        // at the busy rate before the timers below are looked at.
        self.serve_debug_request_wake();

        // Verify no prior platform handler left an unconsumed input delta before processing timers.
        check_input_delta_consumed(
            self.app_settings().shell.validation_enabled(),
            self.get_previous_window_state().as_ref(),
            self.get_current_window_state(),
            "process_timers_and_threads",
        );

        // The results below are acted on at the end of this function: the
        // callbacks' CSS writes are laid out once, by the relayout they ask
        // for (`defer_content_layout`).
        let deferring = core::mem::replace(&mut self.get_common_mut().defer_content_layout, true);
        let (timer_changes_result, timer_results) = self.invoke_expired_timers();
        let mut max_changes_result = timer_changes_result;
        let mut needs_redraw = timer_changes_result != ProcessEventResult::DoNothing;
        let mut needs_layout_regeneration = false;
        // Propagate `RefreshDomAllWindows` across all windows of the app.
        let mut refresh_all_windows = timer_results.contains(&Update::RefreshDomAllWindows);

        for update in &timer_results {
            // apply_user_change was already called inside invoke_expired_timers
            // We just check if the callback requested a visual update
            match update {
                Update::RefreshDom | Update::RefreshDomAllWindows => {
                    needs_redraw = true;
                    needs_layout_regeneration = true;
                }
                _ => {}
            }
        }

        if let Some((thread_changes_result, thread_update)) = self.invoke_thread_callbacks() {
            // apply_user_change was already called inside invoke_thread_callbacks
            max_changes_result = max_changes_result.max(thread_changes_result);
            if thread_changes_result != ProcessEventResult::DoNothing {
                needs_redraw = true;
            }
            refresh_all_windows |= thread_update == Update::RefreshDomAllWindows;
            match thread_update {
                Update::RefreshDom | Update::RefreshDomAllWindows => {
                    needs_redraw = true;
                    needs_layout_regeneration = true;
                }
                _ => {}
            }
        }

        // Deliver resumable-API completions issued by timers, writebacks, or OS delegates.
        if let Some((resume_changes_result, resume_update)) = self.invoke_completed_requests() {
            max_changes_result = max_changes_result.max(resume_changes_result);
            if resume_changes_result != ProcessEventResult::DoNothing {
                needs_redraw = true;
            }
            refresh_all_windows |= resume_update == Update::RefreshDomAllWindows;
            match resume_update {
                Update::RefreshDom | Update::RefreshDomAllWindows => {
                    needs_redraw = true;
                    needs_layout_regeneration = true;
                    self.get_common_mut()
                        .note_refresh_asker(RefreshAsker::ResumedRequest);
                }
                _ => {}
            }
        }

        // Dispatch post-commit text notifications for timer/thread edits (`CreateTextInput`) and honor `RefreshDom`.
        let text_result = self.dispatch_text_notifications();
        if text_result != ProcessEventResult::DoNothing {
            max_changes_result = max_changes_result.max(text_result);
            needs_redraw = true;
        }
        self.get_common_mut().defer_content_layout = deferring;

        // Also sync window state after all changes
        self.sync_window_state();

        // Check `max_changes_result` as well as `timer_results`/`thread_update`: `apply_user_change`
        // can run nested event passes whose callbacks return `RefreshDom` (must not downgrade to relayout-only).
        if max_changes_result >= ProcessEventResult::ShouldRegenerateDomCurrentWindow {
            needs_layout_regeneration = true;
            needs_redraw = true;
        }

        // Refresh all windows when requested by updates, nested passes, or any rebuild inside a transient popup.
        if refresh_all_windows
            || max_changes_result == ProcessEventResult::ShouldRegenerateDomAllWindows
            || (needs_layout_regeneration
                && super::transient::mailbox_of(self.get_current_window_state()).is_some())
        {
            self.request_regeneration_all_windows();
        }

        // Request a full DOM rebuild only on `RefreshDom`; `ShouldUpdateDisplayListCurrentWindow`
        // only needs a repaint.
        if needs_layout_regeneration {
            self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        }

        // If changes produced a new display list (e.g. text edit), mark it dirty
        // so build_atomic_txn sends it to WebRender without a full DOM rebuild.
        if max_changes_result >= ProcessEventResult::ShouldUpdateDisplayListCurrentWindow {
            self.mark_display_list_dirty();
            needs_redraw = true;
        }

        // Handle in-place DOM/style/text mutations (`ShouldIncrementalRelayout`) by re-running layout
        // on the existing `StyledDom` immediately (gated below `needs_layout_regeneration`).
        if max_changes_result >= ProcessEventResult::ShouldIncrementalRelayout
            && !needs_layout_regeneration
        {
            let mut debug_messages = None;
            if let Err(e) = self
                .incremental_relayout_dispatching(IncrementalRelayout::Restyle, &mut debug_messages)
            {
                crate::log_warn!(
                    crate::desktop::shell2::common::debug_server::LogCategory::Layout,
                    "timer-driven incremental relayout failed: {e} — falling back to a full \
                     regeneration"
                );
                self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            } else {
                self.request_relayout_only();
            }
            needs_redraw = true;
        }

        // A timer callback can move the caret (CreateTextInput from the E2E
        // harness, an app timer editing text) and build the display list that
        // starts the tween — arm its driver here too, not only after input.
        self.arm_animation_drivers_if_needed();

        // Drain haptics and system sounds queued by this timer/thread turn.
        self.drain_haptics();
        self.drain_system_sounds();

        needs_redraw
    }

    /// Routes a physical pointer press through [`LayoutWindow::route_press`].
    /// Returns `Some` if a scrollbar consumed the press (updating `mouse_state` and swallowing
    /// the delta), or `None` to continue the normal event path.
    fn route_pointer_press(
        &mut self,
        position: LogicalPosition,
        button: azul_core::events::MouseButton,
        site: &str,
    ) -> Option<ProcessEventResult> {
        let now = (ExternalSystemCallbacks::rust_internal().get_system_time_fn.cb)();
        let target = self
            .get_layout_window_mut()?
            .route_press(position, button, now);
        if !target.is_scrollbar() {
            return None;
        }
        self.get_common_mut().update_unsynced_state(|ws| {
            apply_pointer_button_state(&mut ws.mouse_state, position, button, true);
        });
        self.discard_input_delta(site);
        // A thumb press repaints the held bar; a track or arrow press moved
        // the box. Either way the offset reaches the screen through the
        // lightweight scroll transaction, not a relayout.
        Some(ProcessEventResult::ShouldReRenderCurrentWindow)
    }

    /// Routes a pointer move to an active scrollbar thumb drag via [`LayoutWindow::route_move`],
    /// updating cursor position and swallowing the delta when consumed.
    fn route_pointer_move(
        &mut self,
        position: LogicalPosition,
        site: &str,
    ) -> Option<ProcessEventResult> {
        // Every mouse move lands here: ask the cheap question first.
        self.get_scrollbar_drag_state()?;
        let now = (ExternalSystemCallbacks::rust_internal().get_system_time_fn.cb)();
        if !self.get_layout_window_mut()?.route_move(position, now) {
            return None;
        }
        self.get_common_mut().update_unsynced_state(|ws| {
            ws.mouse_state.cursor_position = azul_core::window::CursorPosition::InWindow(position);
        });
        self.discard_input_delta(site);
        Some(ProcessEventResult::ShouldReRenderCurrentWindow)
    }

    /// Releases a held scrollbar thumb via [`LayoutWindow::route_release`], clearing the
    /// latched button in `mouse_state` and swallowing the delta (`None` if no drag was active).
    fn end_scrollbar_drag(
        &mut self,
        position: LogicalPosition,
        button: azul_core::events::MouseButton,
        site: &str,
    ) -> Option<ProcessEventResult> {
        self.get_scrollbar_drag_state()?;
        let now = (ExternalSystemCallbacks::rust_internal().get_system_time_fn.cb)();
        if !self.get_layout_window_mut()?.route_release(button, now) {
            return None;
        }
        self.get_common_mut().update_unsynced_state(|ws| {
            apply_pointer_button_state(&mut ws.mouse_state, position, button, false);
        });
        self.discard_input_delta(site);
        Some(ProcessEventResult::ShouldReRenderCurrentWindow)
    }

    /// Routes scripted pointer state transitions through [`LayoutWindow::route_pointer_transition`],
    /// folding scrollbar-consumed changes into `baseline` and returning whether it acted.
    fn route_pointer_transition(
        &mut self,
        baseline: &mut azul_core::window::MouseState,
        current: &azul_core::window::MouseState,
    ) -> bool {
        let now = (ExternalSystemCallbacks::rust_internal().get_system_time_fn.cb)();
        match self.get_layout_window_mut() {
            Some(lw) => lw.route_pointer_transition(baseline, current, now),
            None => false,
        }
    }

    // Provided: Timer Invocation (Cross-Platform)

    /// Checks expired timers via `tick_timers()`, invokes callbacks via `run_single_timer()`,
    /// and returns `(max_result, updates)` for backend event loops (`WM_TIMER`, `NSTimer`, `select()`, `timerfd`).
    fn invoke_expired_timers(&mut self) -> (ProcessEventResult, Vec<azul_core::callbacks::Update>) {
        use azul_core::{callbacks::Update, task::TimerId};
        use azul_layout::callbacks::ExternalSystemCallbacks;

        // Stop timers for any nodes unmounted outside `regenerate_layout` (e.g., VirtualView rebuilds).
        self.stop_timers_of_unmounted_nodes();

        // Get current system time
        let system_callbacks = ExternalSystemCallbacks::rust_internal();
        let current_time = (system_callbacks.get_system_time_fn.cb)();
        let frame_start: azul_core::task::Instant = current_time.clone();

        // First, get expired timer IDs without borrowing self
        let expired_timer_ids: Vec<TimerId> = {
            let layout_window = match self.get_layout_window_mut() {
                Some(lw) => lw,
                None => return (ProcessEventResult::DoNothing, Vec::new()),
            };
            layout_window.tick_timers(current_time)
        };

        if expired_timer_ids.is_empty() {
            return (ProcessEventResult::DoNothing, Vec::new());
        }

        // Capability-pump and long-press timers use inert markers; their work runs as a pass after the timer loop.
        let capability_pump_fired = expired_timer_ids
            .iter()
            .any(|t| *t == azul_core::task::CAPABILITY_PUMP_TIMER_ID);
        // Trigger long-press evaluation only when `Timer::invoke` admits it past its delay (not every poll loop).
        let mut long_press_due = false;

        // Extend selection during drag-autoscroll frames even when the pointer is stationary outside the window.
        let drag_autoscroll_fired = expired_timer_ids
            .iter()
            .any(|t| *t == azul_core::task::DRAG_AUTOSCROLL_TIMER_ID);
        // CSS animation timer callback is a marker; `advance_css_animations_now` checks whether a frame step is due.
        let css_animation_fired = expired_timer_ids
            .iter()
            .any(|t| *t == azul_core::task::CSS_ANIMATION_TIMER_ID);

        let mut all_results = Vec::new();
        let mut changes_result = ProcessEventResult::DoNothing;

        // Process each expired timer
        for timer_id in expired_timer_ids {
            // Prepare borrows fresh for each timer invocation
            let borrows = self.prepare_callback_invocation();

            let runs_before = borrows
                .layout_window
                .timers
                .get(&timer_id)
                .map(|t| t.run_count);
            let (changes, update) = borrows.layout_window.run_single_timer(
                timer_id.id,
                frame_start.clone(),
                &borrows.window_handle,
                borrows.gl_context_ptr,
                borrows.system_style.clone(),
                &ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );
            // Inspect before applying changes because one-shot timers queue their own `RemoveTimer`.
            if timer_id == azul_core::task::LONG_PRESS_TIMER_ID
                && borrows
                    .layout_window
                    .timers
                    .get(&timer_id)
                    .map(|t| t.run_count)
                    != runs_before
            {
                long_press_due = true;
            }

            // Apply changes immediately so inter-timer visibility works
            // (e.g., timer A removes timer B → B shouldn't fire)
            drop(borrows);

            for change in &changes {
                let r = self.apply_user_change(change);
                changes_result = changes_result.max(r);
            }

            // Mark frame for redraw if callback requested it
            if update == Update::RefreshDom || update == Update::RefreshDomAllWindows {
                self.get_common_mut()
                    .note_refresh_asker(RefreshAsker::Timer(timer_id.id));
                self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            }

            all_results.push(update);
        }

        if css_animation_fired {
            changes_result = changes_result.max(self.advance_css_animations_now());
        }

        if drag_autoscroll_fired {
            // The pointer is the drag focus wherever it is — OutOfWindow
            // coordinates are valid input here for the same reason the timer
            // itself accepts them (dragging past the edge is the whole point).
            let pointer = match &self.get_current_window_state().mouse_state.cursor_position {
                azul_core::window::CursorPosition::InWindow(p)
                | azul_core::window::CursorPosition::OutOfWindow(p) => Some(*p),
                azul_core::window::CursorPosition::Uninitialized => None,
            };
            let held = self.get_current_window_state().mouse_state.left_down;
            // A node drag suppresses text selection — the same gate
            // SystemChange::TextSelectionDrag applies.
            let node_dragging = self
                .get_layout_window()
                .is_some_and(|lw| lw.gesture_drag_manager.is_node_drag_active());
            if held && !node_dragging {
                if let (Some(pointer), Some(lw)) = (pointer, self.get_layout_window_mut()) {
                    // The anchor lives on the multi-cursor state, so the start
                    // argument is unused; a missing editing session makes this
                    // a no-op, which is what a node/file drag wants.
                    if lw
                        .process_mouse_drag_for_selection(pointer, pointer)
                        .is_some()
                    {
                        changes_result = changes_result
                            .max(ProcessEventResult::ShouldUpdateDisplayListCurrentWindow);
                    }
                }
            }
        }

        if long_press_due {
            // Inject a current-timestamp sample on stationary holds so `detect_long_press` measures actual hold duration.
            #[cfg(feature = "std")]
            let now = azul_core::task::Instant::from(std::time::Instant::now());
            #[cfg(not(feature = "std"))]
            let now = azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0));
            if let Some(lw) = self.get_layout_window_mut() {
                lw.gesture_drag_manager.record_hold_sample(now);
            }
        }

        if capability_pump_fired || long_press_due {
            let r = self.process_window_events(0);
            changes_result = changes_result.max(r);
        }

        // Record total timer batch duration in telemetry (`app_timer_frame_seconds`).
        #[cfg(feature = "telemetry")]
        {
            let now = (azul_layout::callbacks::ExternalSystemCallbacks::rust_internal()
                .get_system_time_fn
                .cb)();
            #[allow(clippy::cast_precision_loss)]
            let seconds = now.duration_since(&frame_start).as_nanos() as f64 / 1e9;
            azul_layout::telemetry::record_timer_frame(seconds);
        }

        (changes_result, all_results)
    }

    /// Configures `CAPABILITY_PUMP_TIMER_ID` to match active gamepad/sensor/geolocation
    /// subscriptions, removing the timer when none are active so idle apps burn no CPU.
    fn sync_capability_pump_timer(&mut self) {
        use azul_core::task::CAPABILITY_PUMP_TIMER_ID;

        let desired_ms = self
            .get_layout_window()
            .and_then(super::capability_pump::desired_interval_ms);
        let armed_ms = self.get_layout_window().and_then(|lw| {
            lw.timers
                .get(&CAPABILITY_PUMP_TIMER_ID)
                .and_then(super::capability_pump::timer_interval_ms)
        });

        if desired_ms == armed_ms {
            return;
        }

        if armed_ms.is_some() {
            if let Some(lw) = self.get_layout_window_mut() {
                lw.timers.remove(&CAPABILITY_PUMP_TIMER_ID);
            }
            self.stop_timer(CAPABILITY_PUMP_TIMER_ID.id);
        }

        if let Some(ms) = desired_ms {
            let timer = super::capability_pump::make_pump_timer(ms);
            if let Some(lw) = self.get_layout_window_mut() {
                lw.add_timer(CAPABILITY_PUMP_TIMER_ID, timer.clone());
            }
            self.start_timer(CAPABILITY_PUMP_TIMER_ID.id, timer);
        }
    }

    /// Pushes pending incremental accessibility tree updates (`a11y_manager.last_tree_update`)
    /// to the platform adapter at the end of top-level event passes (overridden by desktop backends).
    fn flush_a11y_tree_update(&mut self) {}

    // Provided: Thread Callback Invocation (Cross-Platform)

    /// Delivers completed resumable-API requests (`azul_layout::request`) FIFO in a bounded
    /// loop (raising DOM rebuilds when requested) and returns `None` if none were delivered.
    fn invoke_completed_requests(
        &mut self,
    ) -> Option<(ProcessEventResult, azul_core::callbacks::Update)> {
        use azul_layout::callbacks::ExternalSystemCallbacks;

        const MAX_RESUME_ROUNDS: usize = 1024;

        // Automatic Db syncs that are due run first, so their status
        // callbacks are among the completions delivered below.
        crate::desktop::extra::sqlite::tick_auto_sync();

        let mut delivered_any = false;
        let mut changes_result = ProcessEventResult::DoNothing;
        let mut update = azul_core::callbacks::Update::DoNothing;

        for _ in 0..MAX_RESUME_ROUNDS {
            let completed = azul_layout::request::take_completed();
            if completed.is_empty() {
                break;
            }
            self.get_layout_window()?;
            delivered_any = true;

            let borrows = self.prepare_callback_invocation();
            let (changes, round_update) = borrows.layout_window.run_completed_requests(
                completed,
                &borrows.window_handle,
                borrows.gl_context_ptr,
                borrows.system_style.clone(),
                &ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );
            drop(borrows);

            for change in &changes {
                let r = self.apply_user_change(change);
                changes_result = changes_result.max(r);
            }
            update.max_self(round_update);
        }

        // Raise requested rebuilds across all windows because the request queue is process-wide
        // and the delivering pass's caller (e.g., a closing popup) may discard its return value.
        if matches!(
            update,
            azul_core::callbacks::Update::RefreshDom
                | azul_core::callbacks::Update::RefreshDomAllWindows
        ) {
            self.get_common_mut()
                .note_refresh_asker(RefreshAsker::ResumedRequest);
            self.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            self.request_regeneration_all_windows();
        }

        delivered_any.then_some((changes_result, update))
    }

    /// Polls active threads for completion, invokes writeback callbacks, and returns
    /// `Some((result, max_update))` if any threads ran (called from backend timer loops).
    fn invoke_thread_callbacks(
        &mut self,
    ) -> Option<(ProcessEventResult, azul_core::callbacks::Update)> {
        use azul_layout::callbacks::ExternalSystemCallbacks;

        // Check if we have threads to poll
        let has_threads = {
            let layout_window = self.get_layout_window()?;
            !layout_window.threads.is_empty()
        };

        if !has_threads {
            return None;
        }

        // Get app_data from the platform window (shared across all windows)
        let app_data_arc = self.get_app_data().clone();

        // Prepare borrows for thread invocation
        let borrows = self.prepare_callback_invocation();

        // Call run_all_threads on the layout_window
        let mut app_data = app_data_arc.borrow_mut();
        let (changes, update, asker) = borrows.layout_window.run_all_threads_naming_the_asker(
            &mut app_data,
            &borrows.window_handle,
            borrows.gl_context_ptr,
            borrows.system_style.clone(),
            &ExternalSystemCallbacks::rust_internal(),
            borrows.previous_window_state,
            borrows.current_window_state,
            borrows.renderer_resources,
        );

        drop(app_data);
        drop(borrows);

        // The thread whose answer asks for a layout pass, and the node that started it: named in the startup timeline.
        if let Some(thread) = asker {
            let owner = self
                .get_layout_window()
                .and_then(|lw| lw.thread_owners.owner(&thread));
            self.get_common_mut()
                .note_refresh_asker(RefreshAsker::ThreadWriteback { thread, owner });
        }

        let mut changes_result = ProcessEventResult::DoNothing;
        for change in &changes {
            let r = self.apply_user_change(change);
            changes_result = changes_result.max(r);
        }

        Some((changes_result, update))
    }
}

#[cfg(test)]
mod tests {
    /// Focusing a node in a nested `VirtualView` DOM must restyle that child DOM rather than the root DOM.
    #[test]
    fn focusing_a_node_in_a_nested_dom_restyles_that_dom_not_the_root() {
        use azul_core::{
            dom::{Dom, DomId, DomNodeId, NodeId, NodeType},
            resources::RendererResources,
            styled_dom::{NodeHierarchyItemId, StyledDom},
        };
        use azul_layout::{
            callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
        };

        fn two_level(text: &str) -> StyledDom {
            let mut dom = Dom::create_node(NodeType::Div).with_child(
                Dom::create_node(NodeType::Div).with_child(
                    Dom::create_text_do_not_use_without_block_level_wrapper(text),
                ),
            );
            StyledDom::create(&mut dom, azul_css::css::Css::empty())
        }

        let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::build()).unwrap();
        let rr = RendererResources::default();
        let cb = ExternalSystemCallbacks::rust_internal();
        let mut dbg = None;
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.layout_and_generate_display_list(two_level("chrome"), &ws, &rr, &cb, &mut dbg)
            .unwrap();
        let child = DomId { inner: 1 };
        let mut page = two_level("page");
        page.dom_id = child;
        lw.layout_dom_recursive_with_viewport(page, &ws, &rr, &cb, &mut dbg, None)
            .unwrap();

        let node = NodeId::new(1);
        let focused = |lw: &LayoutWindow, dom: DomId| {
            lw.layout_results[&dom]
                .styled_dom
                .styled_nodes
                .as_container()[node]
                .styled_node_state
                .focused
        };
        assert!(
            !focused(&lw, DomId::ROOT_ID) && !focused(&lw, child),
            "harness: nothing focused"
        );

        let target = DomNodeId {
            dom: child,
            node: NodeHierarchyItemId::from_crate_internal(Some(node)),
        };
        let _ = apply_focus_restyle(&mut lw, None, Some(target));

        assert!(
            focused(&lw, child),
            "the nested DOM's node must take :focus"
        );
        assert!(
            !focused(&lw, DomId::ROOT_ID),
            "the root node with the same index took :focus"
        );
    }

    /// Focus changes that alter no CSS rules still rebuild the display list so the post-pass focus ring updates.
    #[test]
    fn a_focus_change_without_a_style_delta_rebuilds_the_display_list() {
        use azul_core::{
            dom::{Dom, DomId, DomNodeId, NodeId, TabIndex},
            geom::LogicalSize,
            resources::{RendererResources, SystemAnimations},
            styled_dom::{NodeHierarchyItemId, StyledDom},
        };
        use azul_layout::{
            callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
            window::LayoutWindow, window_state::FullWindowState,
        };

        let mut dom = Dom::create_body();
        for label in ["one", "two"] {
            let mut d = Dom::create_div();
            d.set_tab_index(TabIndex::Auto);
            dom = dom.with_child(d.with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(label),
            ));
        }
        let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());

        let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::build()).unwrap();
        lw.system_animations_override = Some(SystemAnimations::default());
        let rr = RendererResources::default();
        let cb = ExternalSystemCallbacks::rust_internal();
        let mut dbg = None;
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.layout_and_generate_display_list(styled, &ws, &rr, &cb, &mut dbg)
            .unwrap();

        let ends_with_ring = |lw: &LayoutWindow| {
            matches!(
                lw.layout_results[&DomId::ROOT_ID].display_list.items.last(),
                Some(DisplayListItem::Border { .. })
            )
        };
        assert!(!ends_with_ring(&lw), "harness: nothing focused, no ring");

        // Keyboard focus lands on "one" (node 1): no CSS rule mentions :focus,
        // so the restyle reports no changed node.
        let target = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(1))),
        };
        lw.focus_manager
            .set_focused_node_with_visibility(Some(target), true);
        let r = apply_focus_restyle(&mut lw, None, Some(target));

        assert_eq!(
            r,
            ProcessEventResult::ShouldReRenderCurrentWindow,
            "the list is rebuilt here and the shell is asked to present it - not to rebuild the \
             root's list again"
        );
        assert!(
            ends_with_ring(&lw),
            "the display list was rebuilt with the focus ring appended"
        );
    }

    #[test]
    fn the_public_focus_api_restyles_both_ends_too() {
        // Verify that the programmatic `SetFocusTarget` arm invokes `apply_focus_restyle` on both branches.
        let src = include_str!("event.rs");
        let arm = src
            .split_once("CallbackChange::SetFocusTarget { target } => {")
            .expect("the programmatic focus arm exists")
            .1;
        let arm = &arm[..arm
            .find("// === Propagation Control")
            .unwrap_or(arm.len())];
        assert_eq!(
            arm.matches("apply_focus_restyle(").count(),
            2,
            "both the focus and the clear branch must restyle the node they moved focus off"
        );
    }

    #[test]
    fn a_focus_change_with_a_style_delta_rebuilds_the_display_list() {
        use azul_core::{
            dom::{Dom, DomId, DomNodeId, NodeId, TabIndex},
            geom::LogicalSize,
            resources::{RendererResources, SystemAnimations},
            styled_dom::{NodeHierarchyItemId, StyledDom},
        };
        use azul_css::{
            dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
            props::{
                basic::color::ColorU,
                layout::{LayoutHeight, LayoutWidth},
                property::CssProperty,
                style::{
                    BorderStyle, LayoutBorderBottomWidth, LayoutBorderLeftWidth,
                    LayoutBorderRightWidth, LayoutBorderTopWidth, StyleBorderBottomColor,
                    StyleBorderBottomStyle, StyleBorderLeftColor, StyleBorderLeftStyle,
                    StyleBorderRightColor, StyleBorderRightStyle, StyleBorderTopColor,
                    StyleBorderTopStyle,
                },
            },
        };
        use azul_layout::{
            callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
            window::LayoutWindow, window_state::FullWindowState,
        };

        /// Resting border color of a field.
        const PLAIN: ColorU = ColorU::new_rgb(0xac, 0xac, 0xac);
        /// `:focus` ring border color.
        const RING: ColorU = ColorU::new_rgb(0x42, 0x86, 0xf4);

        // Field style: 1 px solid PLAIN border, switching to RING while focused.
        let field_style = || {
            CssPropertyWithConditionsVec::from_vec(vec![
                CssPropertyWithConditions::simple(CssProperty::const_width(
                    LayoutWidth::const_px(120),
                )),
                CssPropertyWithConditions::simple(CssProperty::const_height(
                    LayoutHeight::const_px(24),
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_top_width(
                    LayoutBorderTopWidth::const_px(1),
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_bottom_width(
                    LayoutBorderBottomWidth::const_px(1),
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_left_width(
                    LayoutBorderLeftWidth::const_px(1),
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_right_width(
                    LayoutBorderRightWidth::const_px(1),
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_top_style(
                    StyleBorderTopStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(
                    StyleBorderBottomStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_left_style(
                    StyleBorderLeftStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
                    StyleBorderRightStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_top_color(
                    StyleBorderTopColor { inner: PLAIN },
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_bottom_color(
                    StyleBorderBottomColor { inner: PLAIN },
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_left_color(
                    StyleBorderLeftColor { inner: PLAIN },
                )),
                CssPropertyWithConditions::simple(CssProperty::const_border_right_color(
                    StyleBorderRightColor { inner: PLAIN },
                )),
                CssPropertyWithConditions::on_focus(CssProperty::const_border_top_color(
                    StyleBorderTopColor { inner: RING },
                )),
                CssPropertyWithConditions::on_focus(CssProperty::const_border_bottom_color(
                    StyleBorderBottomColor { inner: RING },
                )),
                CssPropertyWithConditions::on_focus(CssProperty::const_border_left_color(
                    StyleBorderLeftColor { inner: RING },
                )),
                CssPropertyWithConditions::on_focus(CssProperty::const_border_right_color(
                    StyleBorderRightColor { inner: RING },
                )),
            ])
        };

        let mut dom = Dom::create_body();
        for _ in 0..2 {
            let mut d = Dom::create_div();
            d.set_tab_index(TabIndex::Auto);
            dom = dom.with_child(d.with_css_props(field_style()));
        }
        let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());

        let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::build()).unwrap();
        lw.system_animations_override = Some(SystemAnimations::default());
        let rr = RendererResources::default();
        let cb = ExternalSystemCallbacks::rust_internal();
        let mut dbg = None;
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.layout_and_generate_display_list(styled, &ws, &rr, &cb, &mut dbg)
            .unwrap();

        // Count borders painted in the focus ring color in the built display list.
        let ringed_borders = |lw: &LayoutWindow| {
            lw.layout_results[&DomId::ROOT_ID]
                .display_list
                .items
                .iter()
                .filter(|i| match i {
                    DisplayListItem::Border { colors, .. } => {
                        colors.top.as_ref().and_then(|v| v.get_property()).map(|c| c.inner)
                            == Some(RING)
                    }
                    _ => false,
                })
                .count()
        };
        let node = |idx: usize| DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        };

        assert_eq!(
            ringed_borders(&lw),
            0,
            "harness: nothing is focused, so nothing is painted in the ring colour"
        );

        // A click focuses the first field.
        let first = node(1);
        lw.focus_manager
            .set_focused_node_with_visibility(Some(first), false);
        let r = apply_focus_restyle(&mut lw, None, Some(first));
        assert_eq!(
            r,
            ProcessEventResult::ShouldReRenderCurrentWindow,
            "the list is rebuilt here and the shell is asked to present it - not to rebuild the \
             root's list again"
        );
        assert_eq!(
            ringed_borders(&lw),
            1,
            "the field that gained :focus is painted ringed"
        );

        // Tab moves focus to the second field.
        let second = node(2);
        lw.focus_manager
            .set_focused_node_with_visibility(Some(second), true);
        let r = apply_focus_restyle(&mut lw, Some(first), Some(second));
        assert_eq!(
            r,
            ProcessEventResult::ShouldReRenderCurrentWindow,
            "the list is rebuilt here and the shell is asked to present it - not to rebuild the \
             root's list again"
        );
        assert_eq!(
            ringed_borders(&lw),
            1,
            "exactly ONE field is ringed after a Tab - the old one let go of it"
        );
    }

    use azul_core::{
        geom::{LogicalSize, PhysicalPositionI32},
        icon::{IconProviderHandle, SharedIconProvider},
        resources::AppConfig,
        window::{CursorPosition, VirtualKeyCode, WindowFrame, WindowPosition, DarkLightMode},
    };
    use azul_layout::window_state::WindowCreateOptions;

    use super::*;
    use crate::desktop::shell2::headless::HeadlessWindow;

    // R2: the unconsumed-input-delta guard

    /// Builds `AppShared` settings with `AZ_VALIDATE=1` isolated from process environment.
    fn validating_app() -> Arc<crate::desktop::shell2::common::app_shared::AppShared> {
        let settings = crate::desktop::app_settings::AppSettings::from_lookup(
            &azul_css::env::MapEnv::new().with("AZ_VALIDATE", "1"),
        );
        assert!(
            settings.shell.validation_enabled(),
            "the gate of these settings is OFF, so check_input_delta_consumed cannot fire and \
             this suite proves nothing"
        );
        Arc::new(
            crate::desktop::shell2::common::app_shared::AppShared::with_settings(
                &AppConfig::default(),
                settings,
            ),
        )
    }

    fn state_pair() -> (FullWindowState, FullWindowState) {
        (FullWindowState::default(), FullWindowState::default())
    }

    #[test]
    #[should_panic(
        expected = "unconsumed input delta at test.cursor: previous_window_state.mouse_state"
    )]
    fn check_input_delta_consumed_panics_on_an_unconsumed_cursor_move() {
        let (previous, mut current) = state_pair();
        current.mouse_state.cursor_position =
            CursorPosition::InWindow(LogicalPosition::new(12.0, 34.0));
        check_input_delta_consumed(true, Some(&previous), &current, "test.cursor");
    }

    #[test]
    #[should_panic(
        expected = "unconsumed input delta at test.resize: previous_window_state.size.dimensions"
    )]
    fn check_input_delta_consumed_panics_on_an_unconsumed_resize() {
        let (previous, mut current) = state_pair();
        current.size.dimensions = LogicalSize::new(1234.0, 567.0);
        check_input_delta_consumed(true, Some(&previous), &current, "test.resize");
    }

    #[test]
    #[should_panic(
        expected = "unconsumed input delta at test.move: previous_window_state.position"
    )]
    fn check_input_delta_consumed_panics_on_an_unconsumed_window_move() {
        let (previous, mut current) = state_pair();
        current.position = WindowPosition::Initialized(PhysicalPositionI32::new(400, 300));
        check_input_delta_consumed(true, Some(&previous), &current, "test.move");
    }

    #[test]
    #[should_panic(expected = "unconsumed input delta at test.dpi: previous_window_state.size.dpi")]
    fn check_input_delta_consumed_panics_on_an_unconsumed_dpi_change() {
        let (previous, mut current) = state_pair();
        current.size.dpi = 192;
        check_input_delta_consumed(true, Some(&previous), &current, "test.dpi");
    }

    #[test]
    #[should_panic(expected = "unconsumed input delta at test.theme: previous_window_state.theme")]
    fn check_input_delta_consumed_panics_on_an_unconsumed_theme_change() {
        let (previous, mut current) = state_pair();
        current.mode = match current.mode {
            DarkLightMode::Dark => DarkLightMode::Light,
            DarkLightMode::Light => DarkLightMode::Dark,
        };
        check_input_delta_consumed(true, Some(&previous), &current, "test.theme");
    }

    /// Negative control: without this the panicking tests above could pass for
    /// the wrong reason (any panic at all satisfies a substring that happens to
    /// match).
    #[test]
    fn check_input_delta_consumed_is_silent_on_a_consumed_delta() {
        let (mut previous, mut current) = state_pair();
        current.mouse_state.cursor_position =
            CursorPosition::InWindow(LogicalPosition::new(12.0, 34.0));
        current.size.dimensions = LogicalSize::new(1234.0, 567.0);
        // What the end of a pass does: advance the event baseline.
        previous.clone_from(&current);
        check_input_delta_consumed(true, Some(&previous), &current, "test.consumed");
    }

    /// The first frame has no baseline to consume.
    #[test]
    fn check_input_delta_consumed_is_silent_without_a_baseline() {
        let (_, mut current) = state_pair();
        current.size.dimensions = LogicalSize::new(1234.0, 567.0);
        check_input_delta_consumed(true, None, &current, "test.first-frame");
    }

    /// Ensures `first_differing_state_field` ignores non-event fields (such as `title` and `ime_position`).
    #[test]
    fn check_input_delta_consumed_ignores_fields_no_event_is_derived_from() {
        let (previous, mut current) = state_pair();
        current.title = "a different title".to_string().into();
        current.ime_position =
            azul_core::window::ImePosition::Initialized(azul_core::geom::LogicalRect::new(
                LogicalPosition::new(1.0, 2.0),
                LogicalSize::new(3.0, 4.0),
            ));
        // NOT flags.frame any more: `EventType::WindowFrameChanged` is derived
        // from it now, so it belongs with the event-bearing fields. The rest of
        // `flags` is still pushed to the OS against a different baseline.
        current.flags.is_always_on_top = !previous.flags.is_always_on_top;
        check_input_delta_consumed(true, Some(&previous), &current, "test.not-event-bearing");
    }

    /// A layout pass is handed the settings of the app its window belongs to: what
    /// `regenerate_layout` reads (the reconcile trace) and what the shells ask for the layout
    /// trace is the app's, not a process-wide answer.
    #[test]
    fn the_layout_pass_borrows_the_settings_of_the_app_of_its_window() {
        let mut window = headless_stub();
        let of_the_app = window.get_app_shared().settings().clone();
        assert!(of_the_app.shell.validate, "the stub's app asked for the validation gate");
        assert_eq!(*window.common.layout_borrows().settings, of_the_app);
        assert_eq!(window.app_settings(), &of_the_app);
        assert!(!window.focus_trace(), "nothing asked for the focus trace");
    }

    fn headless_stub() -> HeadlessWindow {
        HeadlessWindow::with_app_shared(
            WindowCreateOptions::default(),
            Arc::new(RefCell::new(RefAny::new(()))),
            SharedUndoManager::new(),
            validating_app(),
            AppConfig::default(),
            SharedIconProvider::from_handle(IconProviderHandle::default()),
            Arc::new(FcFontCache::default()),
            None,
        )
        .unwrap()
    }

    /// Close requests confirm when no callback vetoes `close_requested`.
    #[test]
    fn a_close_request_with_no_callback_confirms() {
        let mut window = headless_stub();
        assert!(
            !window.get_current_window_state().flags.close_requested,
            "a fresh window is not already closing"
        );

        let outcome = window.request_window_close("test.close");

        assert!(outcome.confirmed, "nothing vetoed, so the close proceeds");
        assert!(
            window.get_current_window_state().flags.close_requested,
            "the flag stands for the backend to act on"
        );
    }

    /// A callback clearing `close_requested` during the pass vetoes the close.
    #[test]
    fn clearing_the_flag_during_the_pass_vetoes_the_close() {
        let mut window = headless_stub();

        // Emulate a vetoing callback; verdict is read from state after the pass.
        let outcome = window.request_window_close("test.close.vetoed");
        assert!(outcome.confirmed);

        window
            .common
            .update_window_state(WindowStateSource::App, |ws| {
                ws.flags.close_requested = false;
            });
        window.discard_input_delta("test.close.vetoed.cleanup");
        assert!(
            !window.get_current_window_state().flags.close_requested,
            "a cleared flag is what every backend reads as 'stay open'"
        );
    }

    /// The close protocol leaves no unconsumed state delta after completion.
    #[test]
    fn the_close_protocol_leaves_no_unconsumed_delta() {
        let mut window = headless_stub();

        let _ = window.request_window_close("test.close.consumed");

        // Would panic if the flip were still outstanding.
        window.snapshot_window_state_baseline("test.close.next-handler");
    }

    /// `snapshot_window_state_baseline` panics under `AZ_VALIDATE` if a prior handler left an unconsumed delta.
    #[test]
    #[should_panic(expected = "unconsumed input delta at test.next-handler")]
    fn snapshot_window_state_baseline_trips_on_a_delta_the_previous_handler_left_live() {
        let mut window = headless_stub();
        window.snapshot_window_state_baseline("test.seed");
        // A handler that mutates and returns without running a pass.
        window.common.update_unsynced_state(|ws| {
            ws.mouse_state.cursor_position =
                CursorPosition::InWindow(LogicalPosition::new(80.0, 90.0));
        });
        window.snapshot_window_state_baseline("test.next-handler");
    }

    /// The sanctioned escape hatch: a handler that consumed the input itself
    /// (scrollbar-thumb drag, a key eaten by an open popup) advances the
    /// baseline so the next snapshot does not read its mutation as a lost event.
    #[test]
    fn discard_input_delta_suppresses_the_guard_for_a_swallowed_input() {
        let mut window = headless_stub();
        window.snapshot_window_state_baseline("test.seed");
        window.common.update_unsynced_state(|ws| {
            ws.mouse_state.cursor_position =
                CursorPosition::InWindow(LogicalPosition::new(80.0, 90.0));
        });
        window.discard_input_delta("test.scrollbar-drag");
        window.snapshot_window_state_baseline("test.next-handler");
    }

    // The OS-sync / event-diff baseline split

    /// OS-reported geometry changes preserve the event-diff delta while leaving the OS-sync diff empty.
    #[test]
    fn os_reported_resize_keeps_the_event_delta_and_echoes_nothing() {
        let mut window = headless_stub();
        window
            .common
            .update_window_state(WindowStateSource::App, |ws| {
                ws.size.dimensions = LogicalSize::new(800.0, 600.0);
                ws.flags.frame = WindowFrame::Normal;
            });
        window.common.mark_os_synced();
        let before = window.common.current_window_state().clone();
        window.common.previous_window_state = Some(before.clone());

        window
            .common
            .update_window_state(WindowStateSource::Os, |ws| {
                ws.size.dimensions = LogicalSize::new(1234.0, 567.0);
                ws.flags.frame = WindowFrame::Maximized;
            });

        let baseline = window
            .common
            .previous_window_state
            .as_ref()
            .expect("event baseline was seeded above");
        assert_eq!(
            baseline.size.dimensions, before.size.dimensions,
            "update_window_state must never write the EVENT baseline — doing so zeroes the \
             previous->current diff and the resize reaches no callback"
        );
        assert_ne!(
            baseline.size.dimensions,
            window.common.current_window_state().size.dimensions,
            "the resize delta must still be there for the pass to dispatch"
        );

        let (synced, current) = window
            .common
            .take_os_sync_diff()
            .expect("the OS-sync baseline was seeded by mark_os_synced");
        assert_eq!(
            synced.size.dimensions, current.size.dimensions,
            "an OS-reported size must leave a ZERO sync diff, or sync_window_state pushes the \
             size we last saw back at the OS mid-drag"
        );
        assert_eq!(
            synced.flags.frame, current.flags.frame,
            "same for the frame flag: the Fullscreen sync arm is a TOGGLE, so a stale OS baseline \
             flaps the window in and out forever"
        );
    }

    /// The other direction: an APP-requested change is exactly what the sync is
    /// for, so it must still show up in the diff.
    #[test]
    fn app_requested_change_is_left_for_the_os_sync_to_push() {
        let mut window = headless_stub();
        window
            .common
            .update_window_state(WindowStateSource::App, |ws| {
                ws.flags.frame = WindowFrame::Normal;
            });
        window.common.mark_os_synced();
        window
            .common
            .update_window_state(WindowStateSource::App, |ws| {
                ws.flags.frame = WindowFrame::Fullscreen;
            });

        let (synced, current) = window
            .common
            .take_os_sync_diff()
            .expect("the OS-sync baseline was seeded by mark_os_synced");
        assert_ne!(
            synced.flags.frame, current.flags.frame,
            "an App-sourced change is not on the OS yet — the sync has to push it"
        );
        assert_eq!(current.flags.frame, WindowFrame::Fullscreen);
    }

    // Win32: UTF-16 text stream

    #[test]
    fn win32_utf16_stream_pairs_a_surrogate_pair_into_one_char() {
        let mut carry = None;
        // U+20BB7 (a supplementary-plane CJK ideograph) = D842 DFB7.
        assert_eq!(None, win32_utf16_stream_char(&mut carry, 0xD842));
        assert_eq!(Some(0xD842), carry);
        assert_eq!(
            Some('\u{20BB7}'),
            win32_utf16_stream_char(&mut carry, 0xDFB7)
        );
        assert_eq!(None, carry, "the carry must be cleared after the pair");

        // U+1F600 GRINNING FACE = D83D DE00 (an IME emoji commit).
        assert_eq!(None, win32_utf16_stream_char(&mut carry, 0xD83D));
        assert_eq!(
            Some('\u{1F600}'),
            win32_utf16_stream_char(&mut carry, 0xDE00)
        );
    }

    #[test]
    fn win32_utf16_stream_passes_bmp_text_and_drops_controls() {
        let mut carry = None;
        assert_eq!(
            Some('a'),
            win32_utf16_stream_char(&mut carry, u32::from('a'))
        );
        assert_eq!(
            Some('\u{3042}'),
            win32_utf16_stream_char(&mut carry, 0x3042)
        );
        // Backspace / Return / Escape arrive as WM_CHAR too and are not text.
        assert_eq!(None, win32_utf16_stream_char(&mut carry, 0x08));
        assert_eq!(None, win32_utf16_stream_char(&mut carry, 0x0D));
        assert_eq!(None, win32_utf16_stream_char(&mut carry, 0x1B));
    }

    #[test]
    fn win32_utf16_stream_rejects_orphaned_surrogates() {
        let mut carry = None;
        // A low half with no high half is not a character.
        assert_eq!(None, win32_utf16_stream_char(&mut carry, 0xDFB7));
        assert_eq!(None, carry);
        // A high half followed by ordinary text: the orphan is dropped, the
        // text still arrives.
        assert_eq!(None, win32_utf16_stream_char(&mut carry, 0xD842));
        assert_eq!(
            Some('x'),
            win32_utf16_stream_char(&mut carry, u32::from('x'))
        );
        assert_eq!(None, carry);
    }

    // Win32: wheel notch distance

    #[test]
    fn win32_wheel_pixels_per_notch_tracks_the_user_setting() {
        // The Windows default of 3 lines must stay bit-identical to the shared
        // per-line constant (and therefore to X11 and macOS).
        assert_eq!(
            WHEEL_SCROLL_PIXELS_PER_LINE,
            win32_wheel_pixels_per_notch(3, 800.0)
        );
        // Doubling the Control Panel setting doubles the scroll distance —
        // the setting was captured and consumed by nobody before.
        assert_eq!(
            WHEEL_SCROLL_PIXELS_PER_LINE * 2.0,
            win32_wheel_pixels_per_notch(6, 800.0)
        );
        // 0 lines is a legal setting: "wheel scrolling off".
        assert_eq!(0.0, win32_wheel_pixels_per_notch(0, 800.0));
        // WHEEL_PAGESCROLL (u32::MAX): "one screen at a time".
        assert_eq!(800.0, win32_wheel_pixels_per_notch(u32::MAX, 800.0));
    }

    // macOS discrete wheel deltas report lines; engine expects logical pixels.

    #[test]
    fn discrete_scroll_delta_is_scaled_to_pixels_and_precise_deltas_are_not() {
        // One wheel notch (~1 line) has to travel the same distance it does on
        // X11/Win32; passing the line count through raw made macOS wheels crawl.
        assert_eq!(
            f64::from(WHEEL_SCROLL_PIXELS_PER_LINE),
            discrete_scroll_delta_to_pixels(1.0, false)
        );
        assert_eq!(
            -f64::from(WHEEL_SCROLL_PIXELS_PER_LINE) * 3.0,
            discrete_scroll_delta_to_pixels(-3.0, false)
        );
        // A trackpad already reports pixels.
        assert_eq!(7.5, discrete_scroll_delta_to_pixels(7.5, true));
        assert_eq!(0.0, discrete_scroll_delta_to_pixels(0.0, false));
    }

    // macOS hardware keycode tests (kept here so host CI runs cover them).

    #[test]
    fn macos_keycode_conversion() {
        assert_eq!(Some(VirtualKeyCode::A), macos_keycode_to_virtual_key(0x00));
        assert_eq!(
            Some(VirtualKeyCode::Return),
            macos_keycode_to_virtual_key(0x24)
        );
        assert_eq!(
            Some(VirtualKeyCode::Space),
            macos_keycode_to_virtual_key(0x31)
        );
        assert_eq!(
            Some(VirtualKeyCode::LShift),
            macos_keycode_to_virtual_key(0x38)
        );
        assert_eq!(
            Some(VirtualKeyCode::LControl),
            macos_keycode_to_virtual_key(0x3B)
        );
        assert_eq!(
            Some(VirtualKeyCode::LAlt),
            macos_keycode_to_virtual_key(0x3A)
        );
        assert_eq!(
            Some(VirtualKeyCode::LWin),
            macos_keycode_to_virtual_key(0x37)
        );
        assert_eq!(None, macos_keycode_to_virtual_key(0xFF));
    }

    /// Shortcuts resolve by layout character rather than physical key position (e.g., AZERTY/QWERTZ Cmd+Z).
    #[test]
    fn on_a_french_or_german_keyboard_the_key_that_prints_z_is_z() {
        assert_eq!(macos_keycode_in_layout(0x0D, Some('z')), Some(VirtualKeyCode::Z));
        assert_eq!(macos_keycode_in_layout(0x06, Some('w')), Some(VirtualKeyCode::W));
        assert_eq!(macos_keycode_in_layout(0x0C, Some('a')), Some(VirtualKeyCode::A));
        assert_eq!(macos_keycode_in_layout(0x10, Some('z')), Some(VirtualKeyCode::Z));
        assert_eq!(macos_keycode_in_layout(0x06, Some('y')), Some(VirtualKeyCode::Y));
        // AZERTY's m sits where US has the semicolon, its comma where US has m.
        assert_eq!(macos_keycode_in_layout(0x29, Some('m')), Some(VirtualKeyCode::M));
        assert_eq!(macos_keycode_in_layout(0x2E, Some(',')), Some(VirtualKeyCode::Comma));
    }

    /// Keys whose layout prints non-ASCII or non-alphanumeric symbols fall back to their physical US keycode.
    #[test]
    fn a_key_whose_layout_prints_no_ascii_sign_keeps_its_place() {
        assert_eq!(macos_keycode_in_layout(0x12, Some('&')), Some(VirtualKeyCode::Key1));
        assert_eq!(macos_keycode_in_layout(0x13, Some('é')), Some(VirtualKeyCode::Key2));
        assert_eq!(macos_keycode_in_layout(0x29, Some('ö')), Some(VirtualKeyCode::Semicolon));
        assert_eq!(macos_keycode_in_layout(0x00, None), Some(VirtualKeyCode::A));
    }

    /// Return, Tab, the arrows and the modifiers mean their place, whatever a
    /// layout says about them.
    #[test]
    fn a_key_that_prints_no_character_never_follows_the_layout() {
        assert_eq!(macos_keycode_in_layout(0x24, Some('z')), Some(VirtualKeyCode::Return));
        assert_eq!(macos_keycode_in_layout(0x30, Some('q')), Some(VirtualKeyCode::Tab));
        assert_eq!(macos_keycode_in_layout(0x37, Some('a')), Some(VirtualKeyCode::LWin));
        assert_eq!(macos_keycode_in_layout(0x7B, Some('w')), Some(VirtualKeyCode::Left));
        assert_eq!(macos_keycode_in_layout(0xFF, Some('z')), None);
    }

    /// The navigation cluster emits Private-Use-Area characters that the
    /// text-input filter (correctly) refuses to insert, so a missing entry here
    /// means the key produces NO engine event whatsoever.
    #[test]
    fn macos_keycode_conversion_navigation() {
        assert_eq!(
            Some(VirtualKeyCode::Home),
            macos_keycode_to_virtual_key(0x73)
        );
        assert_eq!(
            Some(VirtualKeyCode::End),
            macos_keycode_to_virtual_key(0x77)
        );
        assert_eq!(
            Some(VirtualKeyCode::PageUp),
            macos_keycode_to_virtual_key(0x74)
        );
        assert_eq!(
            Some(VirtualKeyCode::PageDown),
            macos_keycode_to_virtual_key(0x79)
        );
        // ForwardDelete, NOT Backspace (0x33 = Back).
        assert_eq!(
            Some(VirtualKeyCode::Delete),
            macos_keycode_to_virtual_key(0x75)
        );
        assert_eq!(
            Some(VirtualKeyCode::Back),
            macos_keycode_to_virtual_key(0x33)
        );
        assert_eq!(
            Some(VirtualKeyCode::Left),
            macos_keycode_to_virtual_key(0x7B)
        );
        assert_eq!(Some(VirtualKeyCode::Up), macos_keycode_to_virtual_key(0x7E));
    }

    /// Pin macOS function-row hardware keycode mappings (non-sequential order).
    #[test]
    fn macos_keycode_conversion_function_row() {
        assert_eq!(Some(VirtualKeyCode::F1), macos_keycode_to_virtual_key(0x7A));
        assert_eq!(Some(VirtualKeyCode::F2), macos_keycode_to_virtual_key(0x78));
        assert_eq!(Some(VirtualKeyCode::F3), macos_keycode_to_virtual_key(0x63));
        assert_eq!(Some(VirtualKeyCode::F4), macos_keycode_to_virtual_key(0x76));
        assert_eq!(Some(VirtualKeyCode::F5), macos_keycode_to_virtual_key(0x60));
        assert_eq!(Some(VirtualKeyCode::F6), macos_keycode_to_virtual_key(0x61));
        assert_eq!(Some(VirtualKeyCode::F7), macos_keycode_to_virtual_key(0x62));
        assert_eq!(Some(VirtualKeyCode::F8), macos_keycode_to_virtual_key(0x64));
        assert_eq!(Some(VirtualKeyCode::F9), macos_keycode_to_virtual_key(0x65));
        assert_eq!(
            Some(VirtualKeyCode::F10),
            macos_keycode_to_virtual_key(0x6D)
        );
        assert_eq!(
            Some(VirtualKeyCode::F11),
            macos_keycode_to_virtual_key(0x67)
        );
        assert_eq!(
            Some(VirtualKeyCode::F12),
            macos_keycode_to_virtual_key(0x6F)
        );
    }

    #[test]
    fn macos_keycode_conversion_keypad_and_right_modifiers() {
        assert_eq!(
            Some(VirtualKeyCode::Numpad0),
            macos_keycode_to_virtual_key(0x52)
        );
        assert_eq!(
            Some(VirtualKeyCode::Numpad7),
            macos_keycode_to_virtual_key(0x59)
        );
        assert_eq!(
            Some(VirtualKeyCode::Numpad8),
            macos_keycode_to_virtual_key(0x5B)
        );
        assert_eq!(
            Some(VirtualKeyCode::Numpad9),
            macos_keycode_to_virtual_key(0x5C)
        );
        assert_eq!(
            Some(VirtualKeyCode::NumpadEnter),
            macos_keycode_to_virtual_key(0x4C)
        );
        assert_eq!(
            Some(VirtualKeyCode::NumpadDecimal),
            macos_keycode_to_virtual_key(0x41)
        );
        assert_eq!(
            Some(VirtualKeyCode::NumpadAdd),
            macos_keycode_to_virtual_key(0x45)
        );
        assert_eq!(
            Some(VirtualKeyCode::NumpadSubtract),
            macos_keycode_to_virtual_key(0x4E)
        );
        assert_eq!(
            Some(VirtualKeyCode::NumpadMultiply),
            macos_keycode_to_virtual_key(0x43)
        );
        assert_eq!(
            Some(VirtualKeyCode::NumpadDivide),
            macos_keycode_to_virtual_key(0x4B)
        );

        // Right-hand modifiers must NOT collapse onto their left twins.
        assert_eq!(
            Some(VirtualKeyCode::RWin),
            macos_keycode_to_virtual_key(0x36)
        );
        assert_eq!(
            Some(VirtualKeyCode::RShift),
            macos_keycode_to_virtual_key(0x3C)
        );
        assert_eq!(
            Some(VirtualKeyCode::RAlt),
            macos_keycode_to_virtual_key(0x3D)
        );
        assert_eq!(
            Some(VirtualKeyCode::RControl),
            macos_keycode_to_virtual_key(0x3E)
        );
        assert_eq!(
            Some(VirtualKeyCode::Capital),
            macos_keycode_to_virtual_key(0x39)
        );
        assert_eq!(
            Some(VirtualKeyCode::Apps),
            macos_keycode_to_virtual_key(0x6E)
        );
    }

    // Win32 VK_* mapping tests (kept here so host CI runs cover them).

    #[test]
    fn win32_vkey_conversion() {
        let vk = |code: i32| win32_vkey_to_virtual_key(code, None);
        assert_eq!(Some(VirtualKeyCode::Back), vk(win32_vk::VK_BACK));
        assert_eq!(Some(VirtualKeyCode::Return), vk(win32_vk::VK_RETURN));
        assert_eq!(Some(VirtualKeyCode::Space), vk(win32_vk::VK_SPACE));
        assert_eq!(Some(VirtualKeyCode::Escape), vk(win32_vk::VK_ESCAPE));
        assert_eq!(Some(VirtualKeyCode::Key0), vk(0x30));
        assert_eq!(Some(VirtualKeyCode::Key9), vk(0x39));
        assert_eq!(Some(VirtualKeyCode::A), vk(0x41));
        assert_eq!(Some(VirtualKeyCode::Z), vk(0x5A));
        // Not a VK code any Windows version defines.
        assert_eq!(None, vk(0xFF));
    }

    /// Generic Win32 modifier codes (`VK_SHIFT`, `VK_CONTROL`, `VK_MENU`) map to left-side variants.
    #[test]
    fn win32_vkey_conversion_generic_and_sided_modifiers() {
        let vk = |code: i32| win32_vkey_to_virtual_key(code, None);
        assert_eq!(Some(VirtualKeyCode::LShift), vk(win32_vk::VK_SHIFT));
        assert_eq!(Some(VirtualKeyCode::LControl), vk(win32_vk::VK_CONTROL));
        assert_eq!(Some(VirtualKeyCode::LAlt), vk(win32_vk::VK_MENU));

        assert_eq!(Some(VirtualKeyCode::LShift), vk(win32_vk::VK_LSHIFT));
        assert_eq!(Some(VirtualKeyCode::RShift), vk(win32_vk::VK_RSHIFT));
        assert_eq!(Some(VirtualKeyCode::LControl), vk(win32_vk::VK_LCONTROL));
        assert_eq!(Some(VirtualKeyCode::RControl), vk(win32_vk::VK_RCONTROL));
        assert_eq!(Some(VirtualKeyCode::LAlt), vk(win32_vk::VK_LMENU));
        assert_eq!(Some(VirtualKeyCode::RAlt), vk(win32_vk::VK_RMENU));
        assert_eq!(Some(VirtualKeyCode::LWin), vk(win32_vk::VK_LWIN));
        assert_eq!(Some(VirtualKeyCode::RWin), vk(win32_vk::VK_RWIN));
    }

    #[test]
    fn win32_vkey_conversion_navigation_keypad_and_function_row() {
        let vk = |code: i32| win32_vkey_to_virtual_key(code, None);
        // PRIOR/NEXT are PageUp/PageDown, which is the easy one to transpose.
        assert_eq!(Some(VirtualKeyCode::PageUp), vk(win32_vk::VK_PRIOR));
        assert_eq!(Some(VirtualKeyCode::PageDown), vk(win32_vk::VK_NEXT));
        assert_eq!(Some(VirtualKeyCode::Home), vk(win32_vk::VK_HOME));
        assert_eq!(Some(VirtualKeyCode::End), vk(win32_vk::VK_END));
        assert_eq!(Some(VirtualKeyCode::Insert), vk(win32_vk::VK_INSERT));
        assert_eq!(Some(VirtualKeyCode::Delete), vk(win32_vk::VK_DELETE));
        assert_eq!(Some(VirtualKeyCode::Left), vk(win32_vk::VK_LEFT));
        assert_eq!(Some(VirtualKeyCode::Up), vk(win32_vk::VK_UP));

        assert_eq!(Some(VirtualKeyCode::Numpad0), vk(win32_vk::VK_NUMPAD0));
        assert_eq!(Some(VirtualKeyCode::Numpad9), vk(win32_vk::VK_NUMPAD9));
        assert_eq!(
            Some(VirtualKeyCode::NumpadMultiply),
            vk(win32_vk::VK_MULTIPLY)
        );
        assert_eq!(Some(VirtualKeyCode::NumpadAdd), vk(win32_vk::VK_ADD));
        assert_eq!(
            Some(VirtualKeyCode::NumpadSubtract),
            vk(win32_vk::VK_SUBTRACT)
        );
        assert_eq!(
            Some(VirtualKeyCode::NumpadDecimal),
            vk(win32_vk::VK_DECIMAL)
        );
        assert_eq!(Some(VirtualKeyCode::NumpadDivide), vk(win32_vk::VK_DIVIDE));

        // The function row is contiguous from VK_F1, all 24 of it.
        for n in 0..24 {
            assert!(
                win32_vkey_to_virtual_key(win32_vk::VK_F1 + n, None).is_some(),
                "VK_F{} has no VirtualKeyCode",
                n + 1
            );
        }
        assert_eq!(Some(VirtualKeyCode::F12), vk(win32_vk::VK_F12));
        assert_eq!(Some(VirtualKeyCode::F24), vk(win32_vk::VK_F24));
    }

    /// Layout-dependent `VK_OEM_1..VK_OEM_7` codes resolve only via the active layout character (`None` yields `None`).
    #[test]
    fn win32_oem_keys_resolve_through_the_active_layout_and_not_by_position() {
        assert_eq!(
            Some(VirtualKeyCode::Semicolon),
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_1, Some(';'))
        );
        assert_eq!(
            Some(VirtualKeyCode::Backslash),
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_5, Some('\\'))
        );
        // Same physical position with a layout character that has no dedicated VirtualKeyCode.
        assert_eq!(
            None,
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_1, Some('ü'))
        );
        assert_eq!(None, win32_vkey_to_virtual_key(win32_vk::VK_OEM_1, None));

        // Layout-independent OEM codes retain their meaning regardless of layout character.
        assert_eq!(
            Some(VirtualKeyCode::Equals),
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_PLUS, Some('ü'))
        );
        assert_eq!(
            Some(VirtualKeyCode::Comma),
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_COMMA, None)
        );
        assert_eq!(
            Some(VirtualKeyCode::Minus),
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_MINUS, None)
        );
        assert_eq!(
            Some(VirtualKeyCode::Period),
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_PERIOD, None)
        );
        // The 102nd key of an ISO keyboard has its own code.
        assert_eq!(
            Some(VirtualKeyCode::OEM102),
            win32_vkey_to_virtual_key(win32_vk::VK_OEM_102, None)
        );
    }

    // Pointer state a scrollbar consumes

    /// The seeded scroll box. Not node 0: the root DOM's node 0 is the
    /// viewport scroller, which the scrollbar layer orders specially.
    const SCROLL_BOX: CoreNodeId = CoreNodeId::new(1);

    /// Creates a 200x100 scroll box over 1000 px content with a 12 px vertical scrollbar and returns its thumb center.
    fn seed_a_scroll_box_thumb(window: &mut HeadlessWindow) -> LogicalPosition {
        use azul_core::dom::ScrollbarOrientation;

        let dom = DomId { inner: 0 };
        let lw = window
            .common
            .layout_window
            .as_mut()
            .expect("the stub has a layout window");
        lw.scroll_manager.register_or_update_scroll_node(
            dom,
            SCROLL_BOX,
            azul_core::geom::LogicalRect::new(
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(200.0, 100.0),
            ),
            LogicalSize::new(200.0, 1000.0),
            azul_core::task::Instant::now(),
            azul_layout::solver3::scrollbar::ScrollbarPresence::None,
            azul_layout::solver3::scrollbar::ScrollbarPresence::Classic { thickness: 12.0 },
        );
        lw.scroll_manager.calculate_scrollbar_states();
        let bar = lw
            .scroll_manager
            .get_scrollbar_state(dom, SCROLL_BOX, ScrollbarOrientation::Vertical)
            .expect("the box overflows, so it has a vertical bar");
        LogicalPosition::new(
            bar.track_rect.origin.x + bar.track_rect.size.width / 2.0,
            bar.track_rect.origin.y + bar.button_size + bar.thumb_offset + bar.thumb_length / 2.0,
        )
    }

    /// Scrollbar presses record physical button state in `mouse_state` while swallowing the event delta.
    #[test]
    fn a_scrollbar_press_records_the_button_and_swallows_the_delta() {
        let mut window = headless_stub();
        let at = seed_a_scroll_box_thumb(&mut window);
        window.snapshot_window_state_baseline("test.seed");

        let routed = window.route_pointer_press(
            at,
            azul_core::events::MouseButton::Left,
            "test.scrollbar.press",
        );

        assert!(routed.is_some(), "a press on the thumb is the scrollbar's");
        assert!(
            window.get_scrollbar_drag_state().is_some(),
            "a thumb press holds the thumb"
        );
        assert!(
            window.get_current_window_state().mouse_state.left_down,
            "the thumb is being HELD: left_down must be true for the whole drag"
        );
        assert_eq!(
            window
                .get_current_window_state()
                .mouse_state
                .cursor_position,
            CursorPosition::InWindow(at),
            "the press position must reach the live pointer state"
        );
        assert!(
            !window.get_current_window_state().mouse_state.right_down
                && !window.get_current_window_state().mouse_state.middle_down,
            "only the button that changed may be written"
        );
        // Verify delta was swallowed (snapshot panics if unconsumed).
        window.snapshot_window_state_baseline("test.scrollbar.next-handler");
    }

    /// A press the router gives to the content leaves the pointer state
    /// alone: the caller's normal path writes it and runs the pass.
    #[test]
    fn a_press_beside_the_scrollbar_is_left_to_the_caller() {
        let mut window = headless_stub();
        let _ = seed_a_scroll_box_thumb(&mut window);
        window.snapshot_window_state_baseline("test.seed");

        let routed = window.route_pointer_press(
            LogicalPosition::new(50.0, 50.0),
            azul_core::events::MouseButton::Left,
            "test.content.press",
        );

        assert!(routed.is_none());
        assert!(window.get_scrollbar_drag_state().is_none());
        assert!(!window.get_current_window_state().mouse_state.left_down);
    }

    /// While the thumb is held, a move is the thumb's: the live cursor
    /// follows the hardware, and the delta is swallowed (no MouseMove).
    #[test]
    fn a_move_while_the_thumb_is_held_records_the_cursor_and_swallows_the_delta() {
        let mut window = headless_stub();
        let at = seed_a_scroll_box_thumb(&mut window);
        window.snapshot_window_state_baseline("test.seed");
        let _ = window.route_pointer_press(
            at,
            azul_core::events::MouseButton::Left,
            "test.scrollbar.press",
        );

        let to = LogicalPosition::new(at.x, at.y + 10.0);
        let routed = window.route_pointer_move(to, "test.scrollbar.move");

        assert!(routed.is_some(), "the held thumb takes the move");
        assert_eq!(
            window
                .get_current_window_state()
                .mouse_state
                .cursor_position,
            CursorPosition::InWindow(to)
        );
        let scrolled = window
            .get_layout_window()
            .and_then(|lw| {
                lw.scroll_manager
                    .get_current_offset(DomId { inner: 0 }, SCROLL_BOX)
            })
            .map_or(0.0, |o| o.y);
        assert!(scrolled > 0.0, "dragging the thumb down scrolls the box");
        window.snapshot_window_state_baseline("test.scrollbar.next-handler");
    }

    /// Ending a scrollbar drag clears the button state latched at press time.
    #[test]
    fn ending_a_scrollbar_drag_releases_the_button_the_press_latched() {
        let mut window = headless_stub();
        let down_at = seed_a_scroll_box_thumb(&mut window);
        window.snapshot_window_state_baseline("test.seed");

        let _ = window.route_pointer_press(
            down_at,
            azul_core::events::MouseButton::Left,
            "test.scrollbar.press",
        );
        assert!(
            window.get_scrollbar_drag_state().is_some(),
            "a thumb press starts a drag"
        );

        let up_at = LogicalPosition::new(down_at.x, down_at.y + 80.0);
        let ended = window.end_scrollbar_drag(
            up_at,
            azul_core::events::MouseButton::Left,
            "test.scrollbar.release",
        );

        assert!(ended.is_some(), "an active drag must report that it ended");
        assert!(
            window.get_scrollbar_drag_state().is_none(),
            "the drag is over"
        );
        assert!(
            !window.get_current_window_state().mouse_state.left_down,
            "the release must clear the button the press set"
        );
        assert_eq!(
            window
                .get_current_window_state()
                .mouse_state
                .cursor_position,
            CursorPosition::InWindow(up_at)
        );
        window.snapshot_window_state_baseline("test.scrollbar.next-handler");

        assert!(
            window
                .end_scrollbar_drag(
                    up_at,
                    azul_core::events::MouseButton::Left,
                    "test.scrollbar.none",
                )
                .is_none(),
            "with no drag active the caller must run its normal button-up path"
        );
    }

    /// Pins `SCROLLBAR_ARROW_STEP_PX` (in `azul_layout`) equal to `WHEEL_SCROLL_PIXELS_PER_LINE`.
    #[test]
    #[allow(clippy::float_cmp)]
    fn a_scrollbar_arrow_step_is_one_wheel_line() {
        assert_eq!(
            azul_layout::press_router::SCROLLBAR_ARROW_STEP_PX,
            WHEEL_SCROLL_PIXELS_PER_LINE
        );
    }

    /// Extra mouse buttons without dedicated fields move the cursor without clearing held primary buttons.
    #[test]
    fn an_extra_button_press_records_the_position_without_clearing_held_buttons() {
        let mut mouse = azul_core::window::MouseState::default();
        mouse.left_down = true;
        apply_pointer_button_state(
            &mut mouse,
            LogicalPosition::new(7.0, 9.0),
            azul_core::events::MouseButton::Other(3),
            true,
        );
        assert!(
            mouse.left_down,
            "a thumb button may not release the left one"
        );
        assert_eq!(
            mouse.cursor_position,
            CursorPosition::InWindow(LogicalPosition::new(7.0, 9.0))
        );
    }

    // Win32 X-buttons (mouse 4/5)

    /// `win32_xbutton_to_mouse_button` reads the high word of `wParam` while ignoring low-word modifier flags.
    #[test]
    fn win32_xbutton_reads_the_high_word_not_the_whole_wparam() {
        use azul_core::events::MouseButton;

        const MK_SHIFT: usize = 0x0004;
        const MK_CONTROL: usize = 0x0008;

        assert_eq!(
            win32_xbutton_to_mouse_button(0x0001 << 16),
            Some(MouseButton::Other(3)),
            "XBUTTON1 is the thumb BACK button"
        );
        assert_eq!(
            win32_xbutton_to_mouse_button(0x0002 << 16),
            Some(MouseButton::Other(4)),
            "XBUTTON2 is the thumb FORWARD button"
        );
        // Modifiers ride in the low word and must not change the answer.
        assert_eq!(
            win32_xbutton_to_mouse_button((0x0001 << 16) | MK_SHIFT | MK_CONTROL),
            Some(MouseButton::Other(3))
        );
        assert_eq!(win32_xbutton_to_mouse_button(MK_SHIFT), None);
        assert_eq!(win32_xbutton_to_mouse_button(0x0003 << 16), None);
    }

    // Win32 key state

    /// Unmapped Win32 keys still record their physical scancodes.
    #[test]
    fn an_unmapped_win32_key_still_records_its_scancode() {
        let mut ks = azul_core::window::KeyboardState::default();

        apply_win32_key_state_change(&mut ks, None, 0x6A, true);
        assert!(
            ks.pressed_scancodes.as_ref().contains(&0x6A),
            "an unmapped key is still a key that is DOWN"
        );
        assert!(
            ks.pressed_virtual_keycodes.as_ref().is_empty(),
            "there is no virtual key to record"
        );

        apply_win32_key_state_change(&mut ks, None, 0x6A, false);
        assert!(
            ks.pressed_scancodes.as_ref().is_empty(),
            "and the release must be able to take it back out again"
        );
    }

    /// Unmapped Win32 keys preserve `current_virtual_keycode` so held keys do not emit spurious `KeyUp`s.
    #[test]
    fn an_unmapped_win32_key_does_not_release_the_key_still_held() {
        let mut ks = azul_core::window::KeyboardState::default();
        apply_win32_key_state_change(&mut ks, Some(VirtualKeyCode::A), 0x1E, true);

        // A media key pressed and released while A is still down.
        apply_win32_key_state_change(&mut ks, None, 0x6A, true);
        assert_eq!(
            ks.current_virtual_keycode,
            azul_core::window::OptionVirtualKeyCode::Some(VirtualKeyCode::A),
            "an unmapped PRESS must not synthesize a KeyUp for the held key"
        );
        apply_win32_key_state_change(&mut ks, None, 0x6A, false);
        assert_eq!(
            ks.current_virtual_keycode,
            azul_core::window::OptionVirtualKeyCode::Some(VirtualKeyCode::A),
            "nor must its RELEASE"
        );
        assert!(
            ks.pressed_virtual_keycodes
                .as_ref()
                .contains(&VirtualKeyCode::A),
            "A is still held throughout"
        );
        assert!(
            ks.pressed_scancodes.as_ref().contains(&0x1E)
                && !ks.pressed_scancodes.as_ref().contains(&0x6A),
            "the physical set tracks both keys correctly"
        );
    }

    /// The mapped case still has to work, and the release must remove both.
    #[test]
    fn a_mapped_win32_key_records_both_the_scancode_and_the_virtual_key() {
        let mut ks = azul_core::window::KeyboardState::default();

        apply_win32_key_state_change(&mut ks, Some(VirtualKeyCode::A), 0x1E, true);
        assert!(ks.pressed_scancodes.as_ref().contains(&0x1E));
        assert!(ks
            .pressed_virtual_keycodes
            .as_ref()
            .contains(&VirtualKeyCode::A));
        assert_eq!(
            ks.current_virtual_keycode,
            azul_core::window::OptionVirtualKeyCode::Some(VirtualKeyCode::A)
        );

        apply_win32_key_state_change(&mut ks, Some(VirtualKeyCode::A), 0x1E, false);
        assert!(ks.pressed_scancodes.as_ref().is_empty());
        assert!(ks.pressed_virtual_keycodes.as_ref().is_empty());
        assert_eq!(
            ks.current_virtual_keycode,
            azul_core::window::OptionVirtualKeyCode::None
        );
    }

    // The IME re-sync key

    /// Focus is part of the key, so losing it re-syncs. A backend that left it
    /// out kept the IME engaged for an unfocused window.
    #[test]
    fn losing_the_focus_changes_the_ime_sync_key() {
        let window = headless_stub();
        let focused = ime_sync_key(true, window.get_layout_window());
        let blurred = ime_sync_key(false, window.get_layout_window());
        assert_ne!(focused, blurred);
        assert_eq!(focused, ime_sync_key(true, window.get_layout_window()));
        assert_eq!(
            focused.editing_node, None,
            "nothing is being edited in a freshly built window"
        );
    }

    // What a window-frame transition actually does

    /// Verifies that `flags.frame` and `flags.close_requested` are event-bearing while non-event flags are ignored.
    #[test]
    fn a_window_frame_transition_is_event_bearing() {
        // It was NOT, and this test asserted so. `EventType::WindowFrameChanged`
        // is now derived from `flags.frame`, so an unconsumed change here IS a
        // lost event and the guard has to say so.
        let (previous, mut current) = state_pair();
        current.flags.frame = WindowFrame::Fullscreen;
        assert_eq!(
            first_differing_state_field(&previous, &current),
            Some("flags.frame")
        );

        let (previous, mut current) = state_pair();
        current.flags.close_requested = true;
        assert_eq!(
            first_differing_state_field(&previous, &current),
            Some("flags.close_requested")
        );

        // Negative control: the rest of `flags` is still skipped. These are
        // pushed to the OS by sync_window_state against a different baseline,
        // and no event is derived from them.
        let (previous, mut current) = state_pair();
        current.flags.is_always_on_top = !previous.flags.is_always_on_top;
        assert_eq!(
            first_differing_state_field(&previous, &current),
            None,
            "flags is not compared wholesale"
        );
    }

    #[test]
    fn a_second_seats_button_is_event_bearing() {
        // Non-primary seat button changes are also event-bearing.
        let (previous, mut current) = state_pair();
        current.pointer_seat_mut(4).left_down = true;
        assert_eq!(
            first_differing_state_field(&previous, &current),
            Some("pointer_seats")
        );
    }

    // Source-text invariants for platform-gated `macos/` and `windows/` modules.

    const MACOS_MOD_RS: &str = include_str!("../macos/mod.rs");
    const RUN_RS: &str = include_str!("../run.rs");
    const WINDOWS_MOD_RS: &str = include_str!("../windows/mod.rs");

    /// The body of `source`'s first `fn name`, up to the next method in the
    /// same impl block (4-space indent, this file's style).
    fn fn_body<'a>(source: &'a str, name: &str) -> &'a str {
        let start = source
            .find(name)
            .unwrap_or_else(|| panic!("{name} not found — was it renamed?"));
        let rest = &source[start..];
        match rest[1..].find("\n    fn ") {
            Some(end) => &rest[..=end],
            None => rest,
        }
    }

    /// Ensures the launch-time fallback menu stub (`setup_main_menu`) runs before window
    /// creation so it does not overwrite the DOM's main menu.
    #[test]
    fn the_macos_menu_stub_is_installed_before_the_first_window() {
        let stub = RUN_RS
            .find("setup_main_menu(")
            .expect("run.rs installs the launch-time menu stub");
        let window = RUN_RS
            .find("MacOSWindow::new_with_fc_cache(")
            .expect("run.rs creates the root macOS window");
        assert!(
            stub < window,
            "setup_main_menu() must run before MacOSWindow::new_with_fc_cache():              a \
             stub installed after the window overwrites the DOM's menu bar"
        );
        assert_eq!(
            RUN_RS.matches("setup_main_menu(").count(),
            1,
            "the stub is installed exactly once, before the window"
        );
    }

    #[test]
    fn the_macos_menu_runloop_is_entered_from_exactly_one_place() {
        let call_sites = MACOS_MOD_RS
            .matches("popUpMenuPositioningItem_atLocation_inView")
            .count();
        assert_eq!(
            call_sites, 1,
            "every synchronous menu pop-up must go through present_pending_context_menu, which is \
             only ever called with no &mut MacOSWindow live"
        );

        let presenter = MACOS_MOD_RS
            .find("fn present_pending_context_menu")
            .expect("present_pending_context_menu is THE presenter");
        let struct_after = MACOS_MOD_RS
            .find("pub struct MacOSWindow")
            .expect("the presenter sits directly above the window struct");
        let call = MACOS_MOD_RS
            .find("popUpMenuPositioningItem_atLocation_inView")
            .expect("checked above");
        assert!(
            call > presenter && call < struct_after,
            "the one pop-up call must be inside present_pending_context_menu"
        );
    }

    /// Ensures callback-opened macOS context menus are queued rather than presented synchronously inside a `&mut` borrow.
    #[test]
    fn a_callback_opened_native_menu_is_parked_not_presented() {
        let body = fn_body(MACOS_MOD_RS, "fn show_menu_from_callback");
        assert!(
            body.contains("queue_native_context_menu_at_position"),
            "the native branch must QUEUE the menu"
        );
        assert!(
            body.contains("schedule_pending_menu_presentation"),
            "and hand the presentation to a later run-loop turn"
        );
        assert!(
            !body.contains("popUpMenuPositioningItem"),
            "it must never pop the menu up while &mut self is held"
        );
    }

    /// Ensures macOS context menu selections wake the event loop and drain loop work immediately after unwinding.
    #[test]
    fn a_menu_selection_never_waits_for_the_next_unrelated_event() {
        const MACOS_MENU_RS: &str = include_str!("../macos/menu.rs");

        let action = MACOS_MENU_RS
            .find("fn menu_item_action")
            .expect("menuItemAction: handler exists");
        assert!(
            MACOS_MENU_RS[action..].contains("postEvent_atStart"),
            "menuItemAction: must post a wake event after queueing the tag"
        );

        // Match call sites (`(&`) and ensure each `present_pending_context_menu` drains loop work afterward.
        let mut call_sites = 0usize;
        let mut from = 0usize;
        while let Some(i) = MACOS_MOD_RS[from..].find("present_pending_context_menu(&") {
            let at = from + i;
            call_sites += 1;
            let after = &MACOS_MOD_RS[at..(at + 1600).min(MACOS_MOD_RS.len())];
            assert!(
                after.contains("drain_loop_work"),
                "present_pending_context_menu call site #{call_sites} is not followed by \
                 drain_loop_work — the picked item's action would wait for the next unrelated \
                 event"
            );
            from = at + 1;
        }
        assert_eq!(
            call_sites, 3,
            "expected the three menu presenters (GLView, CPUView, right_mouse_up)"
        );
    }

    /// Pins Win32 `WndProc` handlers for required mouse, DPI, theme, and input messages.
    #[test]
    fn the_win32_wndproc_handles_the_messages_it_used_to_drop() {
        for (name, value) in [
            ("WM_XBUTTONDOWN", "0x020B"),
            ("WM_XBUTTONUP", "0x020C"),
            ("WM_ENTERSIZEMOVE", "0x0231"),
            ("WM_EXITSIZEMOVE", "0x0232"),
        ] {
            assert!(
                WINDOWS_MOD_RS.contains(&format!("const {name}: u32 = {value};")),
                "{name} ({value}) is not even declared"
            );
            assert!(
                WINDOWS_MOD_RS.contains(&format!("{name} =>"))
                    || WINDOWS_MOD_RS.contains(&format!("{name} |")),
                "{name} is declared but the window procedure has no arm for it"
            );
        }
    }

    /// Ensures the Win32 modal size/move timer uses a distinct ID from the thread-poll timer.
    #[test]
    fn the_win32_modal_pump_timer_has_its_own_id() {
        fn timer_id(name: &str) -> &'static str {
            WINDOWS_MOD_RS
                .lines()
                .find_map(|line| {
                    let line = line.trim();
                    let line = line.strip_prefix("pub(crate) ").unwrap_or(line);
                    let value = line.strip_prefix("const ")?.strip_prefix(name)?;
                    value
                        .split('=')
                        .nth(1)
                        .map(|v| v.trim().trim_end_matches(';'))
                })
                .unwrap_or_else(|| panic!("{name} is not declared in windows/mod.rs"))
        }

        assert_ne!(
            timer_id("MODAL_LOOP_TIMER_ID"),
            timer_id("THREAD_POLL_TIMER_ID"),
            "the modal pump and the thread poll cannot share a Win32 timer id"
        );
    }

    /// Ensures new macOS windows start transparent and become visible only after their first frame draws.
    #[test]
    fn a_new_macos_window_stays_invisible_until_its_first_frame_is_drawn() {
        let ctor = MACOS_MOD_RS
            .find("    fn new_with_options_internal(")
            .expect("the macOS window constructor");
        let ctor_end = ctor
            + MACOS_MOD_RS[ctor..]
                .find("\n    }\n")
                .expect("the constructor's closing brace");
        let ctor_body = &MACOS_MOD_RS[ctor..ctor_end];
        let first_order_in = ctor_body
            .find("OrderFront(")
            .or_else(|| ctor_body.find(".orderFront("))
            .expect("the constructor orders a visible window in");
        let hidden = ctor_body
            .find("setAlphaValue(0.0)")
            .expect("the constructor orders the window in fully transparent");
        assert!(hidden < first_order_in, "made transparent before it is ordered in");

        let mut draw_rects = 0;
        let mut rest = MACOS_MOD_RS;
        while let Some(start) = rest.find("fn draw_rect(") {
            let body = &rest[start..];
            let end = body.find("\n        }\n").expect("drawRect's closing brace");
            assert!(
                body[..end].contains("reveal_after_first_frame("),
                "a view's drawRect does not reveal the window it drew"
            );
            draw_rects += 1;
            rest = &body[end..];
        }
        assert_eq!(draw_rects, 2, "the GL view and the CPU view");
    }
}

#[cfg(test)]
mod pointer_source_tests {
    use azul_core::events::PointerSource;

    use super::win32_pointer_source_from_extra_info;

    /// Pins X11 XI2 slave device name classification against libinput/evdev naming.
    #[test]
    fn real_x11_device_names_classify_correctly() {
        use super::pointer_source_from_device_name as f;
        for (name, want) in [
            ("SynPS/2 Synaptics TouchPad", PointerSource::Touchpad),
            ("ELAN1200:00 04F3:3090 Touchpad", PointerSource::Touchpad),
            ("Apple Inc. Magic Trackpad 2", PointerSource::Touchpad),
            ("TPPS/2 IBM TrackPoint", PointerSource::Trackpoint),
            ("Logitech USB Trackball", PointerSource::Trackball),
            ("Wacom Intuos Pen stylus", PointerSource::Pen),
            ("Wacom Intuos Pen eraser", PointerSource::Eraser),
            ("ELAN Touchscreen", PointerSource::Touchscreen),
            ("Logitech USB Optical Mouse", PointerSource::Mouse),
        ] {
            assert_eq!(f(name), want, "{name:?}");
        }
    }

    /// Matching is case-insensitive: driver capitalisation is not stable
    /// ("TouchPad", "Touchpad", "touchpad" all occur in the wild).
    #[test]
    fn device_name_matching_ignores_case() {
        use super::pointer_source_from_device_name as f;
        for n in ["TOUCHPAD", "touchpad", "TouchPad", "Synaptics TOUCHPAD"] {
            assert_eq!(f(n), PointerSource::Touchpad, "{n:?}");
        }
    }

    /// Unrecognized X11 device names map to `PointerSource::Unknown` rather than guessing `Mouse`.
    #[test]
    fn an_unrecognised_device_name_is_unknown_not_mouse() {
        use super::pointer_source_from_device_name as f;
        for n in ["", "Virtual core XTEST pointer", "SomeVendor HID Device"] {
            assert_eq!(f(n), PointerSource::Unknown, "{n:?}");
        }
    }

    /// "pen" is a substring of ordinary words, so the Wacom suffixes are what
    /// is matched. A device merely containing those letters must not become a
    /// stylus.
    #[test]
    fn a_bare_pen_substring_does_not_make_a_stylus() {
        use super::pointer_source_from_device_name as f;
        assert_eq!(f("OpenMoko Input Device"), PointerSource::Unknown);
        assert_eq!(f("Pentax Remote"), PointerSource::Unknown);
        // ...but the real tool names still resolve.
        assert_eq!(f("Wacom Bamboo Pen stylus"), PointerSource::Pen);
    }

    /// Masks off the low-byte per-contact ID when matching Win32 touch extra-info signatures.
    #[test]
    fn every_contact_id_is_still_recognised_as_touch() {
        for contact in 0u8..=0x7F {
            let extra = 0xFF51_5700 | 0x80 | usize::from(contact);
            assert_eq!(
                win32_pointer_source_from_extra_info(extra),
                PointerSource::Touchscreen,
                "contact {contact:#04X} must classify as touch",
            );
        }
    }

    /// Signed extra-info without the touch flag classifies as pen regardless of contact ID.
    #[test]
    fn the_touch_bit_is_what_separates_pen_from_finger() {
        for contact in 0u8..=0x7F {
            let extra = 0xFF51_5700 | usize::from(contact);
            assert_eq!(
                win32_pointer_source_from_extra_info(extra),
                PointerSource::Pen,
                "contact {contact:#04X} without the touch bit must classify as pen",
            );
        }
        // And the bit genuinely flips the answer for one concrete value.
        assert_eq!(
            win32_pointer_source_from_extra_info(0xFF51_5700),
            PointerSource::Pen,
        );
        assert_eq!(
            win32_pointer_source_from_extra_info(0xFF51_5780),
            PointerSource::Touchscreen,
        );
    }

    /// Unsigned extra-info values classify as a real mouse.
    #[test]
    fn an_unsigned_message_is_a_real_mouse() {
        for extra in [0usize, 1, 0x80, 0xFF51_5600, 0xFF51_5800, 0xDEAD_BE00] {
            assert_eq!(
                win32_pointer_source_from_extra_info(extra),
                PointerSource::Mouse,
                "{extra:#X} carries no pen/touch signature",
            );
        }
    }
}

#[cfg(test)]
mod initial_window_theme_tests {
    //! Tests for initial window theme precedence.
    use azul_core::window::{DarkLightMode, OptionDarkLightMode};

    use super::initial_window_theme;

    fn pinned() -> bool {
        azul_css::dynamic_selector::mode_pinned_by_env().is_some()
    }

    #[test]
    fn the_probe_seeds_the_window_when_nothing_is_requested() {
        if pinned() {
            return;
        }
        assert_eq!(
            initial_window_theme(OptionDarkLightMode::None, OptionDarkLightMode::None, DarkLightMode::Dark),
            DarkLightMode::Dark,
            "a dark desktop must not start a light window"
        );
        assert_eq!(
            initial_window_theme(OptionDarkLightMode::None, OptionDarkLightMode::None, DarkLightMode::Light),
            DarkLightMode::Light
        );
    }

    #[test]
    fn an_explicit_request_beats_the_probe() {
        if pinned() {
            return;
        }
        assert_eq!(
            initial_window_theme(
                OptionDarkLightMode::None,
                OptionDarkLightMode::Some(DarkLightMode::Light),
                DarkLightMode::Dark
            ),
            DarkLightMode::Light
        );
        assert_eq!(
            initial_window_theme(
                OptionDarkLightMode::None,
                OptionDarkLightMode::Some(DarkLightMode::Dark),
                DarkLightMode::Light
            ),
            DarkLightMode::Dark
        );
    }

    #[test]
    fn the_env_pin_beats_both() {
        let Some(pin) = azul_css::dynamic_selector::mode_pinned_by_env() else {
            return; // only meaningful under AZ_MODE
        };
        let expected = match pin {
            azul_css::system::DarkLightMode::Dark => DarkLightMode::Dark,
            _ => DarkLightMode::Light,
        };
        for requested in [
            OptionDarkLightMode::None,
            OptionDarkLightMode::Some(DarkLightMode::Light),
            OptionDarkLightMode::Some(DarkLightMode::Dark),
        ] {
            for probed in [DarkLightMode::Light, DarkLightMode::Dark] {
                assert_eq!(
                    initial_window_theme(OptionDarkLightMode::None, requested, probed),
                    expected
                );
            }
        }
    }

    /// App mode (`AppConfig::mode` / `CallbackInfo::set_mode`) overrides window requests and OS probes.
    #[test]
    fn the_apps_pin_beats_the_windows_request_and_the_probe() {
        if pinned() {
            return;
        }
        for requested in [
            OptionDarkLightMode::None,
            OptionDarkLightMode::Some(DarkLightMode::Light),
            OptionDarkLightMode::Some(DarkLightMode::Dark),
        ] {
            for probed in [DarkLightMode::Light, DarkLightMode::Dark] {
                for pin in [DarkLightMode::Light, DarkLightMode::Dark] {
                    assert_eq!(
                        initial_window_theme(OptionDarkLightMode::Some(pin), requested, probed),
                        pin,
                        "app pin {pin:?} vs request {requested:?} on a {probed:?} desktop"
                    );
                }
            }
        }
        assert_eq!(
            initial_window_theme(
                OptionDarkLightMode::None,
                OptionDarkLightMode::Some(DarkLightMode::Light),
                DarkLightMode::Dark
            ),
            DarkLightMode::Light,
            "following the desktop, the window's own request still seeds it"
        );
        assert_eq!(
            initial_window_theme(OptionDarkLightMode::None, OptionDarkLightMode::None, DarkLightMode::Dark),
            DarkLightMode::Dark
        );
    }
}

#[cfg(test)]
mod auto_scroll_tests {
    //! Tests for drag-autoscroll edge band sizing and frame-rate-independent speed.
    use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};

    use super::{
        auto_scroll_delta, auto_scroll_edge_band, AUTO_SCROLL_EDGE_THRESHOLD,
        AUTO_SCROLL_MAX_SPEED_PX_PER_SEC, AUTO_SCROLL_MAX_TICK_SECS,
    };

    const FRAME: f32 = 1.0 / 60.0;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition::new(x, y),
            size: LogicalSize::new(w, h),
        }
    }

    #[test]
    fn the_band_is_never_deeper_than_a_third_of_the_box() {
        // A roomy page keeps the flat band.
        assert!((auto_scroll_edge_band(600.0) - AUTO_SCROLL_EDGE_THRESHOLD).abs() < 0.001);
        // A single-line TextInput does not: at 30px its top and bottom bands
        // would cover it twice over.
        assert!((auto_scroll_edge_band(24.0) - 8.0).abs() < 0.001);
        // Degenerate boxes have no band at all rather than a NaN one.
        for extent in [0.0, -10.0, f32::NAN] {
            assert_eq!(auto_scroll_edge_band(extent), 0.0, "extent {extent}");
        }
    }

    #[test]
    fn a_pointer_resting_in_a_single_line_field_does_not_scroll_it() {
        // 24px tall, pointer in the middle of it: there IS a middle now.
        let d = auto_scroll_delta(
            rect(0.0, 0.0, 200.0, 24.0),
            LogicalPosition::new(100.0, 12.0),
            FRAME,
        );
        assert_eq!((d.x, d.y), (0.0, 0.0));
    }

    #[test]
    fn a_pointer_in_the_middle_of_a_page_does_not_scroll_it() {
        let d = auto_scroll_delta(
            rect(0.0, 0.0, 800.0, 600.0),
            LogicalPosition::new(400.0, 300.0),
            FRAME,
        );
        assert_eq!((d.x, d.y), (0.0, 0.0));
    }

    #[test]
    fn the_pointer_drags_the_content_towards_the_edge_it_is_past() {
        let page = rect(100.0, 50.0, 400.0, 300.0);
        let up = auto_scroll_delta(page, LogicalPosition::new(300.0, 40.0), FRAME);
        let down = auto_scroll_delta(page, LogicalPosition::new(300.0, 360.0), FRAME);
        let left = auto_scroll_delta(page, LogicalPosition::new(90.0, 200.0), FRAME);
        let right = auto_scroll_delta(page, LogicalPosition::new(510.0, 200.0), FRAME);
        assert!(up.y < 0.0 && up.x == 0.0, "{up:?}");
        assert!(down.y > 0.0 && down.x == 0.0, "{down:?}");
        assert!(left.x < 0.0 && left.y == 0.0, "{left:?}");
        assert!(right.x > 0.0 && right.y == 0.0, "{right:?}");
    }

    #[test]
    fn the_speed_is_per_second_not_per_tick() {
        let page = rect(0.0, 0.0, 800.0, 600.0);
        let far_below = LogicalPosition::new(400.0, 1000.0);
        let at_60 = auto_scroll_delta(page, far_below, FRAME).y;
        let at_120 = auto_scroll_delta(page, far_below, FRAME / 2.0).y;
        assert!(
            (at_60 - at_120 * 2.0).abs() < 0.001,
            "two 120Hz ticks travel one 60Hz tick: {at_60} vs {at_120}"
        );
        assert!(
            (at_60 - AUTO_SCROLL_MAX_SPEED_PX_PER_SEC * FRAME).abs() < 0.001,
            "and one 60Hz tick is the speed for a sixtieth of a second: {at_60}"
        );
    }

    #[test]
    fn a_stalled_frame_does_not_arrive_as_one_long_jump() {
        let page = rect(0.0, 0.0, 800.0, 600.0);
        let far_below = LogicalPosition::new(400.0, 1000.0);
        let stalled = auto_scroll_delta(page, far_below, 5.0).y;
        let capped =
            auto_scroll_delta(page, far_below, AUTO_SCROLL_MAX_TICK_SECS).y;
        assert!((stalled - capped).abs() < 0.001, "{stalled} vs {capped}");
    }

    #[test]
    fn the_speed_saturates_one_band_past_the_edge() {
        let page = rect(0.0, 0.0, 800.0, 600.0);
        let one_band = auto_scroll_delta(
            page,
            LogicalPosition::new(400.0, 600.0 + AUTO_SCROLL_EDGE_THRESHOLD),
            FRAME,
        )
        .y;
        let a_screen_away =
            auto_scroll_delta(page, LogicalPosition::new(400.0, 5000.0), FRAME).y;
        assert!((one_band - a_screen_away).abs() < 0.001);
    }

    #[test]
    fn a_nonsense_tick_or_pointer_scrolls_by_nothing_rather_than_by_nan() {
        let page = rect(0.0, 0.0, 800.0, 600.0);
        let nan_tick = auto_scroll_delta(page, LogicalPosition::new(400.0, 1000.0), f32::NAN);
        assert_eq!((nan_tick.x, nan_tick.y), (0.0, 0.0));
        let nan_pointer =
            auto_scroll_delta(page, LogicalPosition::new(f32::NAN, f32::NAN), FRAME);
        assert_eq!((nan_pointer.x, nan_pointer.y), (0.0, 0.0));
    }
}

#[cfg(all(test, feature = "a11y"))]
mod a11y_regeneration_tests {
    use std::{cell::RefCell, sync::Arc};

    use azul_core::{
        callbacks::{LayoutCallback, LayoutCallbackInfo},
        dom::Dom,
        geom::LogicalSize,
        icon::{IconProviderHandle, SharedIconProvider},
        refany::{OptionRefAny, RefAny},
        resources::AppConfig,
    };
    use azul_layout::window_state::WindowCreateOptions;
    use rust_fontconfig::FcFontCache;

    use super::{PlatformWindow, SharedUndoManager};
    use crate::desktop::shell2::headless::HeadlessWindow;

    extern "C" fn page(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body().with_child(
            Dom::create_div()
                .with_accessibility_name("Save")
                .with_child(Dom::create_span_with_text("Save")),
        )
    }

    /// Verifies `regenerate_layout` builds the accessibility tree only once when the layout pass already updated it.
    #[test]
    fn regenerate_layout_builds_the_a11y_tree_once() {
        let mut opts = WindowCreateOptions::default();
        opts.window_state.layout_callback = LayoutCallback {
            cb: page,
            ctx: OptionRefAny::None,
        };
        opts.window_state.size.dimensions = LogicalSize::new(200.0, 100.0);
        let mut window = HeadlessWindow::new(
            opts,
            Arc::new(RefCell::new(RefAny::new(()))),
            SharedUndoManager::new(),
            AppConfig::default(),
            SharedIconProvider::from_handle(IconProviderHandle::default()),
            Arc::new(FcFontCache::default()),
            None,
        )
        .expect("a headless window");
        window.regenerate_layout().expect("the first layout");
        let updates = |w: &HeadlessWindow| {
            w.common
                .layout_window
                .as_ref()
                .map(|lw| lw.a11y_tree_updates)
                .expect("a layout window")
        };
        let before = updates(&window);
        window.regenerate_layout().expect("the regeneration");
        assert_eq!(
            updates(&window) - before,
            1,
            "one layout pass, one accessibility pass"
        );
    }
}

/// Tests verifying that paint-only restyles rebuild or patch only the touched DOM's display
/// list rather than rebuilding the root display list or re-running layout.
#[cfg(test)]
mod paint_restyle_tests {
    use std::{collections::BTreeMap, sync::Arc};

    use azul_core::{
        callbacks::{VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
        dom::{Dom, DomId, DomNodeId, NodeId},
        events::ProcessEventResult,
        geom::{LogicalPosition, LogicalRect, LogicalSize},
        refany::RefAny,
        resources::{RendererResources, SystemAnimations},
        styled_dom::{HoverChange, NodeHierarchyItemId, StyledDom},
    };
    use azul_css::props::basic::color::ColorU;
    use azul_layout::{
        callbacks::ExternalSystemCallbacks,
        solver3::display_list::{DisplayList, DisplayListItem},
        window::LayoutWindow,
        window_state::FullWindowState,
    };

    use super::{
        apply_active_restyle, apply_focus_restyle, apply_hover_restyle, apply_seat_focus_restyle,
    };

    /// What every state of a label paints: `rgba(66, 134, 244, 0.35)`.
    const STATE: ColorU = ColorU {
        r: 66,
        g: 134,
        b: 244,
        a: 89,
    };

    /// The child DOM's nodes: div 0, then a span and its text for each label.
    const HOVER_LABEL: usize = 1;
    const HOVER_TEXT: usize = 2;
    const ACTIVE_TEXT: usize = 4;
    const SEAT_LABEL: usize = 5;
    const FOCUS_LABEL: usize = 7;

    /// Four labels, one for each state that restyles paint: `:hover`, `:active`,
    /// `:seat-focus` and `:focus`, each a background.
    extern "C" fn labels(_data: RefAny, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
        let base = "position: absolute; top: 20px; font-size: 12px; line-height: 1; \
                    white-space: pre;";
        let state = "{ background: rgba(66, 134, 244, 0.35); }";
        let mut focus_label = Dom::create_span_with_text("Focus")
            .with_css(&format!("{base} left: 310px; :focus {state}"));
        focus_label.set_tab_index(azul_core::dom::TabIndex::Auto);
        let page = Dom::create_div().with_children(
            vec![
                Dom::create_span_with_text("Hover")
                    .with_css(&format!("{base} left: 10px; :hover {state}")),
                Dom::create_span_with_text("Active")
                    .with_css(&format!("{base} left: 110px; :active {state}")),
                Dom::create_span_with_text("Seat")
                    .with_css(&format!("{base} left: 210px; :seat-focus {state}")),
                focus_label,
            ]
            .into(),
        );
        let rect = LogicalRect::new(LogicalPosition::zero(), info.bounds.logical_size);
        VirtualViewReturn::with_dom(page, rect, rect)
    }

    /// The window: a sidebar of a thousand rows beside the view of the labels.
    struct Page {
        lw: LayoutWindow,
        child: DomId,
    }

    fn page() -> Page {
        page_under(azul_layout::window::WindowSwitches::default())
    }

    /// Builds a [`page`] configured for lazy state-color binding (at paint time rather than build time).
    fn page_bound_when_painted() -> Page {
        let mut switches = azul_layout::window::WindowSwitches::default();
        switches.set_state_colors_from_the_build(Some(false));
        page_under(switches)
    }

    /// [`page`] with the window's switches chosen before its first layout.
    fn page_under(switches: azul_layout::window::WindowSwitches) -> Page {
        let mut sidebar = Dom::create_div().with_css("width: 100px; height: 300px; overflow: hidden;");
        for i in 0..1_000 {
            sidebar = sidebar.with_child(Dom::create_div().with_css(if i % 2 == 0 {
                "height: 3px; background: #dde6f5; border-bottom: 1px solid #888888;"
            } else {
                "height: 3px; background: #f5e6dd; border-bottom: 1px solid #888888;"
            }));
        }
        let dom = Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(sidebar)
            .with_child(
                Dom::create_virtual_view(RefAny::new(()), VirtualViewCallback::create(labels))
                    .with_css("position: absolute; left: 100px; top: 0px; width: 400px; height: 300px;"),
            );
        let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::build()).unwrap();
        lw.system_animations_override = Some(SystemAnimations::default());
        lw.switches = switches;
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(500.0, 300.0);
        lw.layout_and_generate_display_list(
            StyledDom::create_from_dom(dom),
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
        let child = *lw
            .layout_results
            .keys()
            .find(|dom| **dom != DomId::ROOT_ID)
            .expect("the view's DOM");
        assert!(
            lw.layout_results[&DomId::ROOT_ID].display_list.items.len() >= 2_000,
            "harness: the window's list holds thousands of items"
        );
        assert!(
            states_painted(&lw.layout_results[&child].display_list) == 0,
            "harness: nothing shows a state yet"
        );
        lw.frame_report.reset_counters();
        Page { lw, child }
    }

    /// Counts rectangles in `list` painted with the state color.
    fn states_painted(list: &DisplayList) -> usize {
        list.items
            .iter()
            .filter(|item| matches!(item, DisplayListItem::Rect { color, .. } if *color == STATE))
            .count()
    }

    fn list_of(page: &Page, dom: DomId) -> *const DisplayList {
        Arc::as_ptr(&page.lw.layout_results[&dom].display_list)
    }

    /// Counts rectangles in `dom`'s display list painted with the state color (including bound color keys).
    fn painted(page: &Page, dom: DomId) -> usize {
        let list = &page.lw.layout_results[&dom].display_list;
        let mut values: BTreeMap<usize, azul_css::props::basic::color::ColorU> = BTreeMap::new();
        if let Some(cache) = page.lw.gpu_state_manager.caches.get(&dom) {
            cache.for_each_bound_color(|key, color| {
                values.insert(key, color);
            });
        }
        list.items
            .iter()
            .enumerate()
            .filter(|(index, item)| {
                let DisplayListItem::Rect { color, .. } = item else {
                    return false;
                };
                let shown = list
                    .color_binding(*index)
                    .and_then(|key| values.get(&key.id).copied())
                    .unwrap_or(*color);
                shown == STATE
            })
            .count()
    }

    /// What the restyle of a state costs, as the pass sees it: the tier, the DOMs whose list
    /// was rebuilt (as the pointers of their lists), and the layout passes it ran.
    fn assert_a_repaint_of_the_views_list_alone(
        page: &Page,
        tier: ProcessEventResult,
        (root_before, child_before): (*const DisplayList, *const DisplayList),
        what: &str,
    ) {
        assert_a_repaint_of_the_views_list(page, tier, (root_before, child_before), what, 1);
    }

    /// Asserts that only the child view's display list rebuilt (`rebuilds` times: 1 for focus, 0 for patched hover/active).
    fn assert_a_repaint_of_the_views_list(
        page: &Page,
        tier: ProcessEventResult,
        (root_before, child_before): (*const DisplayList, *const DisplayList),
        what: &str,
        rebuilds: u32,
    ) {
        assert_a_repaint_of_the_view(page, tier, (root_before, child_before), what, rebuilds, 1);
    }

    /// Asserts a view-only repaint with `patches` in-place decoration patches (1 when binding lazily, 0 when key-bound).
    fn assert_a_repaint_of_the_view(
        page: &Page,
        tier: ProcessEventResult,
        (root_before, child_before): (*const DisplayList, *const DisplayList),
        what: &str,
        rebuilds: u32,
        patches: u32,
    ) {
        assert_eq!(
            tier,
            ProcessEventResult::ShouldReRenderCurrentWindow,
            "{what}: the list is rebuilt in the pass and the frame is a repaint - not a \
             display-list tier, which macOS answers by rebuilding the ROOT's list again"
        );
        assert_eq!(
            list_of(page, DomId::ROOT_ID),
            root_before,
            "{what}: the window's list of thousands of items was not touched"
        );
        if rebuilds > 0 {
            assert_ne!(
                list_of(page, page.child),
                child_before,
                "{what}: the list that holds the label was rebuilt"
            );
        } else {
            // In-place patching preserves the list pointer, so check `dl_node_patches`.
            assert_eq!(
                page.lw.frame_report.dl_node_patches, patches,
                "{what}: the label's run was painted into the list"
            );
            if patches == 0 {
                assert_eq!(
                    list_of(page, page.child),
                    child_before,
                    "{what}: a value leaves the list the allocation it was"
                );
            }
        }
        assert_eq!(
            page.lw.frame_report.dl_rebuilds, rebuilds,
            "{what}: {rebuilds} list(s) rebuilt"
        );
        assert_eq!(page.lw.frame_report.layout_passes, 0, "{what}: no layout");
        assert!(
            page.lw.pending_css_dirty.is_none(),
            "{what}: the CSS diff of a paint-only restyle is served by the rebuild (it is \
             not a layout owed - the headless frame laid the window out for it)"
        );
    }

    /// Updating a drag pseudo-state re-cascades immediately when a stylesheet uses it left of a subject.
    #[test]
    fn a_drag_state_is_cascaded_where_a_rule_reads_it_left_of_its_subject() {
        use azul_css::dynamic_selector::PseudoStateType;

        let window_of = |sheet: &str| {
            let dom = Dom::create_body()
                .with_css("margin: 0px;")
                .with_component_css(azul_css::css::Css::from_string(sheet.to_string().into()))
                .with_child(
                    Dom::create_div()
                        .with_class("card".into())
                        .with_child(Dom::create_div().with_class("grip".into())),
                );
            let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::build()).unwrap();
            let mut ws = FullWindowState::default();
            ws.size.dimensions = LogicalSize::new(300.0, 200.0);
            lw.layout_and_generate_display_list(
                StyledDom::create_from_dom(dom),
                &ws,
                &RendererResources::default(),
                &ExternalSystemCallbacks::rust_internal(),
                &mut None,
            )
            .expect("the page lays out");
            lw
        };
        let (card, grip) = (NodeId::new(1), NodeId::new(2));
        let grip_colour = |lw: &LayoutWindow| {
            let styled_dom = &lw.layout_results[&DomId::ROOT_ID].styled_dom;
            let state = styled_dom.styled_nodes.as_container()[grip].styled_node_state;
            azul_layout::solver3::getters::get_background_color(styled_dom, grip, &state)
        };
        let drag = |lw: &mut LayoutWindow, on: bool| {
            let result = lw.layout_results.get_mut(&DomId::ROOT_ID).expect("the window's DOM");
            result.styled_dom.styled_nodes.as_container_mut()[card]
                .styled_node_state
                .dragging = on;
            super::recascade_for_a_drag_state(lw, DomId::ROOT_ID, PseudoStateType::Dragging)
        };
        let base = ".card { width: 120px; height: 60px; } .grip { width: 20px; height: 20px; \
                    background: #00ff00; }";

        let mut lw = window_of(&format!("{base} .card:dragging .grip {{ background: #ff0000; }}"));
        let at_rest = grip_colour(&lw);
        assert!(drag(&mut lw, true), "the sheet reads `:dragging` left of a subject");
        let dragged = grip_colour(&lw);
        assert_ne!(dragged, at_rest, "the grip of the dragged card takes the rule's colour");
        assert!(drag(&mut lw, false), "and the state that goes is cascaded too");
        assert_eq!(grip_colour(&lw), at_rest, "the grip is as at rest");

        let mut plain = window_of(base);
        let tables = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
        assert!(!drag(&mut plain, true), "no rule reads the state: nothing to cascade");
        assert_eq!(
            azul_core::styled_dom::compact_cache_rebuilds_on_this_thread(),
            tables,
            "and no table of the cascade is built"
        );
    }

    /// The decoration patch (A3-window-07), with the binding of A3-window-50: the first
    /// enter paints the label's run into the view's list, the leave is the key's value.
    #[test]
    fn a_hover_over_a_label_paints_its_run_into_the_views_list_and_asks_for_a_repaint() {
        a_hover_over_a_label(page_bound_when_painted(), 1);
    }

    /// With eager state-color binding, initial hover updates the color key without rebuilding or patching the display list.
    #[test]
    fn a_hover_over_a_label_is_the_value_of_a_colour_key_from_its_first_enter() {
        a_hover_over_a_label(page(), 0);
    }

    /// The pointer enters and leaves the label; the enter paints `patches_of_the_enter` runs
    /// into the view's list.
    fn a_hover_over_a_label(mut page: Page, patches_of_the_enter: u32) {
        let before = (
            list_of(&page, DomId::ROOT_ID),
            list_of(&page, page.child),
        );

        // The pointer enters the label's text: the hover manager enters the text and the
        // span around it.
        let enter = BTreeMap::from([(
            page.child,
            HoverChange {
                left_nodes: Vec::new(),
                entered_nodes: vec![NodeId::new(HOVER_TEXT), NodeId::new(HOVER_LABEL)],
            },
        )]);
        let tier = apply_hover_restyle(&mut page.lw, enter);
        assert_a_repaint_of_the_view(&page, tier, before, "enter", 0, patches_of_the_enter);
        assert_eq!(painted(&page, page.child), 1, "the label is painted in its hover colour");

        // And leaves it.
        let before = (
            list_of(&page, DomId::ROOT_ID),
            list_of(&page, page.child),
        );
        page.lw.frame_report.reset_counters();
        let leave = BTreeMap::from([(
            page.child,
            HoverChange {
                left_nodes: vec![NodeId::new(HOVER_TEXT), NodeId::new(HOVER_LABEL)],
                entered_nodes: Vec::new(),
            },
        )]);
        let tier = apply_hover_restyle(&mut page.lw, leave);
        assert_a_repaint_of_the_view(&page, tier, before, "leave", 0, 0);
        assert_eq!(painted(&page, page.child), 0, "and loses it");
    }

    /// The decoration patch for `:active`, with the binding of A3-window-50.
    #[test]
    fn a_press_on_a_label_paints_its_run_into_the_views_list_and_asks_for_a_repaint() {
        a_press_on_a_label(page_bound_when_painted(), 1);
    }

    /// The eager binding for `:active` (A3-window-55): the press is a value already.
    #[test]
    fn a_press_on_a_label_is_the_value_of_a_colour_key_from_the_first_press() {
        a_press_on_a_label(page(), 0);
    }

    /// The label is pressed and released; the press paints `patches_of_the_press` runs into
    /// the view's list.
    fn a_press_on_a_label(mut page: Page, patches_of_the_press: u32) {
        let before = (
            list_of(&page, DomId::ROOT_ID),
            list_of(&page, page.child),
        );
        // The press lands on the deepest node, the text; its span is active with it.
        let press = BTreeMap::from([(page.child, vec![NodeId::new(ACTIVE_TEXT)])]);
        let tier = apply_active_restyle(&mut page.lw, press, false);
        assert_a_repaint_of_the_view(&page, tier, before, "press", 0, patches_of_the_press);
        assert_eq!(painted(&page, page.child), 1, "the pressed label is painted active");

        let before = (
            list_of(&page, DomId::ROOT_ID),
            list_of(&page, page.child),
        );
        page.lw.frame_report.reset_counters();
        let tier = apply_active_restyle(&mut page.lw, BTreeMap::new(), true);
        assert_a_repaint_of_the_view(&page, tier, before, "release", 0, 0);
        assert_eq!(painted(&page, page.child), 0, "and is not after the release");
    }

    #[test]
    fn a_seat_focus_on_a_label_rebuilds_the_views_list_and_not_the_hosts() {
        let mut page = page();
        let before = (
            list_of(&page, DomId::ROOT_ID),
            list_of(&page, page.child),
        );
        let label = DomNodeId {
            dom: page.child,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(SEAT_LABEL))),
        };
        // `:focus-within` propagates to the host DOM, which has no matching rule and needs no rebuild.
        let tier = apply_seat_focus_restyle(&mut page.lw, None, Some(label));
        assert_a_repaint_of_the_views_list_alone(&page, tier, before, "seat focus");
        assert_eq!(painted(&page, page.child), 1, "the label is painted in its seat colour");
    }

    #[test]
    fn a_focus_on_a_label_rebuilds_the_views_list_and_not_the_hosts() {
        let mut page = page();
        let before = (
            list_of(&page, DomId::ROOT_ID),
            list_of(&page, page.child),
        );
        let label = DomNodeId {
            dom: page.child,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(FOCUS_LABEL))),
        };
        page.lw
            .focus_manager
            .set_focused_node_with_visibility(Some(label), false);
        let tier = apply_focus_restyle(&mut page.lw, None, Some(label));
        assert_a_repaint_of_the_views_list_alone(&page, tier, before, "focus");
        assert_eq!(painted(&page, page.child), 1, "the focused label is painted in its colour");
    }

    /// Staged layout dirt for one DOM is preserved in `held_css_dirt` when another DOM stages dirt in the same pass.
    #[test]
    fn the_layout_dirt_of_one_dom_waits_while_another_doms_is_staged() {
        use azul_core::styled_dom::{ChangedCssProperty, RestyleResult, StyledNodeState};
        use azul_css::props::{
            basic::PixelValue,
            layout::dimensions::LayoutWidth,
            property::{CssProperty, RelayoutScope},
        };

        use super::stage_css_dirty;

        let width = |px: f32| CssProperty::width(LayoutWidth::Px(PixelValue::px(px)));
        let restyle_of = |node: usize, from: f32, to: f32| {
            let mut result = RestyleResult::default();
            result.changed_nodes.insert(
                NodeId::new(node),
                vec![ChangedCssProperty {
                    previous_state: StyledNodeState::default(),
                    previous_prop: width(from),
                    current_state: StyledNodeState::default(),
                    current_prop: width(to),
                }],
            );
            result
        };

        let mut page = page();
        stage_css_dirty(&mut page.lw, DomId::ROOT_ID, &restyle_of(1, 100.0, 120.0));
        stage_css_dirty(&mut page.lw, DomId::ROOT_ID, &restyle_of(1, 120.0, 100.0));
        stage_css_dirty(&mut page.lw, page.child, &restyle_of(HOVER_LABEL, 50.0, 60.0));

        assert_eq!(
            page.lw.pending_css_dirty.as_ref().map(|(dom, _)| *dom),
            Some(page.child),
            "the slot holds the view's dirt"
        );
        let held = page
            .lw
            .css_dirty_waiting
            .get(&DomId::ROOT_ID)
            .expect("the window's dirt waits for the window's pass");
        assert_eq!(held.len(), 1, "one entry for the node, however often it was restyled");
        assert_eq!(held[0].0, NodeId::new(1));
        assert!(held[0].1 > RelayoutScope::None, "a width is laid out again");
    }
}

#[cfg(test)]
#[path = "event_autoscroll_test.rs"]
mod event_autoscroll_test;
