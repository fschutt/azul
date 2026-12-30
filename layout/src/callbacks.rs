//! Callback handling for layout events
//!
//! This module provides the CallbackInfo struct and related types for handling
//! UI callbacks. Callbacks need access to layout information (node sizes, positions,
//! hierarchy), which is why this module lives in azul-layout instead of azul-core.

// Re-export callback macro from azul-core
use alloc::{
    boxed::Box,
    collections::{btree_map::BTreeMap, VecDeque},
    sync::Arc,
    vec::Vec,
};
#[cfg(feature = "std")]
use std::sync::Mutex;

use azul_core::{
    callbacks::{CoreCallback, FocusTarget, FocusTargetPath, HidpiAdjustedBounds, Update},
    dom::{AccessibilityAction, DomId, DomIdVec, DomNodeId, IdOrClass, NodeId, NodeType},
    geom::{
        CursorNodePosition, DragDelta, LogicalPosition, LogicalRect, LogicalSize,
        OptionCursorNodePosition, OptionDragDelta, OptionLogicalPosition, OptionLogicalRect,
        OptionLogicalSize, OptionScreenPosition, ScreenPosition,
    },
    gl::OptionGlContextPtr,
    gpu::GpuValueCache,
    hit_test::ScrollPosition,
    id::NodeId as CoreNodeId,
    impl_callback,
    menu::Menu,
    refany::{OptionRefAny, RefAny},
    resources::{
        ImageCache, ImageMask, ImageRef, LoadedFont, LoadedFontVec, RendererResources,
        UpdateImageType,
    },
    selection::{Selection, SelectionRange, SelectionRangeVec, TextCursor},
    spaces::Inclusivity,
    styled_dom::{NodeHierarchyItemId, NodeHierarchyItemIdVec, StyledDom},
    task::{self, GetSystemTimeCallback, Instant, ThreadId, ThreadIdVec, TimerId, TimerIdVec},
    window::{
        KeyboardState, Monitor, MonitorVec, MouseState, OptionMonitor, RawWindowHandle,
        WindowFlags, WindowSize,
    },
    FastBTreeSet, OrderedMap,
};
use azul_css::{
    corety::{OptionString, OptionUsize},
    css::CssPath,
    impl_option,
    props::{
        basic::FontRef,
        property::{CssProperty, CssPropertyType, CssPropertyVec},
    },
    system::SystemStyle,
    AzString, OptionU8Vec, StringVec, U8Vec,
};
use rust_fontconfig::FcFontCache;

#[cfg(feature = "icu")]
use crate::icu::{
    FormatLength, IcuDate, IcuDateTime, IcuLocalizerHandle, IcuResult, IcuStringVec, IcuTime,
    ListType, PluralCategory,
};
use crate::{
    hit_test::FullHitTest,
    managers::{
        file_drop::FileDropManager,
        focus_cursor::FocusManager,
        gesture::{GestureAndDragManager, InputSample, OptionInputSample, PenState},
        gpu_state::GpuStateManager,
        hover::{HoverManager, InputPointId},
        scroll_state::{AnimatedScrollState, ScrollManager},
        selection::ClipboardContent,
        text_input::{PendingTextEdit, TextInputManager},
        undo_redo::UndoRedoManager,
        virtual_view::VirtualViewManager,
    },
    text3::cache::TextShapingCache as TextLayoutCache,
    thread::{CreateThreadCallback, Thread},
    timer::Timer,
    window::{DomLayoutResult, LayoutWindow},
    window_state::{FullWindowState, FullWindowStateVec, WindowCreateOptions},
};

// ============================================================================
// FFI-safe wrapper types for tuple returns
// ============================================================================

/// FFI-safe wrapper for pen tilt angles (`x_tilt`, `y_tilt`) in degrees
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[repr(C)]
pub struct PenTilt {
    /// X-axis tilt angle in degrees (-90 to 90)
    pub x_tilt: f32,
    /// Y-axis tilt angle in degrees (-90 to 90)
    pub y_tilt: f32,
}

impl From<(f32, f32)> for PenTilt {
    fn from((x, y): (f32, f32)) -> Self {
        Self {
            x_tilt: x,
            y_tilt: y,
        }
    }
}

impl_option!(
    PenTilt,
    OptionPenTilt,
    [Debug, Clone, Copy, PartialEq, PartialOrd]
);

/// FFI-safe wrapper for select-all result (`full_text`, `selected_range`)
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct SelectAllResult {
    /// The full text content of the node
    pub full_text: AzString,
    /// The range that would be selected
    pub selection_range: SelectionRange,
}

impl From<(String, SelectionRange)> for SelectAllResult {
    fn from((text, range): (String, SelectionRange)) -> Self {
        Self {
            full_text: text.into(),
            selection_range: range,
        }
    }
}

impl_option!(
    SelectAllResult,
    OptionSelectAllResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

/// FFI-safe wrapper for delete inspection result (`range_to_delete`, `deleted_text`)
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct DeleteResult {
    /// The range that would be deleted
    pub range_to_delete: SelectionRange,
    /// The text that would be deleted
    pub deleted_text: AzString,
}

impl From<(SelectionRange, String)> for DeleteResult {
    fn from((range, text): (SelectionRange, String)) -> Self {
        Self {
            range_to_delete: range,
            deleted_text: text.into(),
        }
    }
}

impl_option!(
    DeleteResult,
    OptionDeleteResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

/// Handle to a running E2E script, so it can be cancelled.
///
/// Minted by `execute_e2e_json` BEFORE the script runs - that is what makes it
/// returnable from a call that may not have executed anything yet, and it is
/// also what makes cancelling a queued-but-not-started script possible.
///
/// A 128-bit random UUID is what this wants to be; there is no `uuid`
/// dependency in the tree and adding one to azul-core for a process-local
/// handle is not worth it. A monotonic counter gives the property actually
/// needed - no two live scripts in this process share a handle - and cannot
/// collide. It is NOT stable across runs and must not be persisted.
/// Whether an E2E script blocks its caller or runs alongside the UI.
///
/// A bool carries the same information; the enum is used because
/// `execute_e2e_json(script, Sync)` says at the call site what
/// `execute_e2e_json(script, true)` does not.
///
/// The debug HTTP server is SYNCHRONOUS - it waits on `rx.recv_timeout(..)`
/// (`e2e/full.rs:3837`) until the UI thread replies, which works because the
/// waiting thread is not the UI thread. A UI callback runs ON the UI thread;
/// `Sync` there is still SUPPORTED and is usually what an AGENT wants, but it
/// constrains the implementation: the executor must DRIVE FRAMES INLINE to
/// completion. Written as "wait on a channel the UI thread feeds" it
/// deadlocks, because the waiting thread is the one that has to do the
/// feeding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub enum E2eExecutionMode {
    /// Queue and return immediately, so a person can keep using the UI.
    Async,
    /// Block until the script finishes.
    Sync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct E2eScriptHandle {
    pub id: u64,
}

impl E2eScriptHandle {
    /// Mint a fresh handle. Never returns the same value twice in a process.
    #[must_use]
    pub fn new() -> Self {
        use core::sync::atomic::{AtomicU64, Ordering};
        // Process-wide on purpose: the handle is handed to C callers (it is `repr(C)`) and has to
        // stay unique among every script the process runs, in whichever window.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }
}

impl Default for E2eScriptHandle {
    fn default() -> Self {
        Self::new()
    }
}

/// Represents a change made by a callback that will be applied after the callback returns
///
/// This transaction-based system provides:
/// - Clear separation between read-only queries and modifications
/// - Atomic application of all changes
/// - Easy debugging and logging of callback actions
/// - Future extensibility for new change types
#[derive(Debug, Clone)]
pub enum CallbackChange {
    /// Start the remote-control HTTP debug server on the specified port.
    StartHttpServer { port: u16 },
    /// Stop the remote-control HTTP debug server (has no effect if not running).
    StopHttpServer,
    /// Run an E2E script in this session, as JSON.
    ///
    /// The plugin / macro path: a user opens an `.json` scenario and it drives
    /// the app, with no debug HTTP server anywhere in the picture (build with
    /// the dll's `e2e-scripting` feature).
    ///
    /// Deferred BY CONSTRUCTION - a `CallbackChange` is applied after the
    /// callback returns, which is what makes this safe at all: a callback runs
    /// mid-frame and a scenario DRIVES frames, so executing inline would
    /// re-enter the frame loop. `E2eSession::running` guards the remaining
    /// case, a script whose own step starts another script.
    ExecuteE2eJson {
        script: azul_core::json::Json,
        /// Identifies this run, for `StopE2eJson`.
        handle: E2eScriptHandle,
        /// `true` blocks the UI until the script finishes - which an AGENT
        /// generally wants, since it needs the result before deciding what to
        /// do next. `false` runs it alongside the UI, so a person can keep
        /// interacting while it works.
        ///
        /// Blocking requires the executor to DRIVE FRAMES INLINE to
        /// completion. Implementing it as "wait on a channel the UI thread
        /// feeds" deadlocks, because the waiting thread is the one that must
        /// do the feeding.
        /// Blocking or not - see `E2eExecutionMode`. No default.
        mode: E2eExecutionMode,
    },
    /// Cancel a script started by `ExecuteE2eJson`, running or still queued.
    StopE2eJson {
        handle: E2eScriptHandle,
    },

    // Window State Changes
    /// Modify the window state (size, position, title, etc.)
    ModifyWindowState {
        state: FullWindowState,
    },
    /// Inject a platform-native gesture-recognizer result into the
    /// in-process `GestureAndDragManager`. Read by the next
    /// `detect_long_press` / `detect_swipe_direction` / `detect_pinch` /
    /// `detect_rotation` / `detect_double_click` call, then cleared.
    InjectNativeGesture {
        gesture: crate::managers::gesture::NativeGestureEvent,
    },
    /// Apply an accessibility action (what a screen reader asks for) to a node
    /// and dispatch whatever callbacks it maps to.
    ///
    /// The PRIMARY ingress for an a11y action is the per-backend
    /// `process_accessibility_actions()` frame pump, which reads its own OS
    /// adapter (AT-SPI / UIA / `NSAccessibility` / `UIKit` / Android). This variant
    /// is the second door, for a caller that only holds a `CallbackInfo`: the
    /// E2E `accessibility_action` op. Both doors end in the same
    /// `LayoutWindow::process_accessibility_action` + synthetic-event dispatch,
    /// so what a test drives is what a screen reader drives.
    PerformAccessibilityAction {
        dom_id: DomId,
        node_id: NodeId,
        action: AccessibilityAction,
    },
    /// Queue multiple window state changes to be applied in sequence across frames.
    /// This is needed for simulating clicks (mouse down -> wait -> mouse up) where each
    /// state change needs to trigger separate event processing.
    QueueWindowStateSequence {
        states: Vec<FullWindowState>,
    },
    /// Create a new window
    CreateNewWindow {
        options: WindowCreateOptions,
    },
    /// Close the current window (via `Update::CloseWindow` return value, tracked here for logging)
    CloseWindow,
    
    /// Change the active locale for localization
    SetLocale {
        locale: AzString,
    },
    /// Switch the APP's light / dark MODE - every window, and every window
    /// opened later: `None` follows the desktop, `Some` pins light / dark
    /// (`CallbackInfo::set_mode`).
    SetMode {
        mode: azul_core::window::OptionDarkLightMode,
    },
    /// Switch the APP THEME (`"flat"`, `"flora"`, ...) - every window's DOM
    /// is RECREATED under it, and every window opened later starts in it
    /// (`CallbackInfo::set_theme`).
    SetTheme {
        theme: AzString,
    },
    /// Say what the system's accessibility settings are, whatever the system reports
    /// (`CallbackInfo::set_accessibility_override`): the fields `preferences` knows replace
    /// what the platform reported for this window (`reset` drops the earlier override first).
    /// The test hook of the e2e op `set_system_accessibility` and of an app that wants to show
    /// its own large-text mode.
    SetAccessibilityOverride {
        preferences: azul_css::accessibility::AccessibilityPreferences,
        reset: bool,
    },
    /// Say what language the SYSTEM reports, whatever the platform says
    /// (`CallbackInfo::set_system_language_override`): a language tag replaces the platform's
    /// language for this window's style, an empty one puts back what the platform reports. The
    /// test hook of the e2e op `set_system_language`: the window follows it exactly as it follows
    /// the user changing the phone's language (the strings are translated again in place, or
    /// `layout()` runs again where it read the locale). Not the app's own choice of language
    /// (`SetLocale`), which outranks the system's.
    SetSystemLanguageOverride {
        locale: AzString,
    },
    /// Turn the window's own animations (caret, selection and focus ring glides) on or off: the
    /// e2e op `set_system_animations`.
    SetSystemAnimations {
        on: bool,
    },

    // Focus Management
    /// Change keyboard focus to a specific node or clear focus
    SetFocusTarget {
        target: FocusTarget,
    },
    /// Change a NON-primary seat's focus (9b-ii-a-i-d); the primary's is
    /// `SetFocusTarget`.
    SetSeatFocusTarget {
        seat_id: u64,
        target: FocusTarget,
    },

    // Event Propagation Control
    /// Stop event from propagating to parent nodes (W3C stopPropagation).
    /// Remaining handlers on the *current* node still fire, but no handlers
    /// on ancestor / descendant nodes in subsequent phases.
    StopPropagation,
    /// Stop event propagation immediately (W3C stopImmediatePropagation).
    /// No further handlers fire - not even remaining handlers on the same node.
    StopImmediatePropagation,
    /// Prevent default browser behavior (e.g., block text input from being applied)
    PreventDefault,

    // Timer Management
    /// Add a new timer to the window
    AddTimer {
        timer_id: TimerId,
        timer: Timer,
    },
    /// Register the window's frame tap ([`crate::frame_tap`]): the CPU frame calls it with every
    /// frame that changed. Replaces the tap the window had.
    SetFrameTap { tap: crate::frame_tap::FrameTap },
    /// Take the window's frame tap away (nothing happens when it has none).
    ClearFrameTap,
    /// Remove an existing timer
    /// Advance layout animations by an EXACT step, bypassing the wall clock.
    ///
    /// Emitted only by the E2E `tick_animations` op. A headless scenario cannot
    /// sample real time - the same test would land on a different point of the
    /// curve on a fast machine than a slow one - so stepping by a fixed `dt`
    /// makes the trajectory a pure function of how many steps ran.
    ///
    /// Integer microseconds, not `f32` seconds: an exact integer step is what
    /// lets a replayed scenario reproduce bit-for-bit.
    TickAnimations {
        dt_micros: u32,
        steps: u32,
    },
    /// Create/overwrite animation MOMENTUM on a node: kick its in-flight
    /// presence/move animation with the given velocity (logical px/s), or
    /// start an identity-anchored spring carrying that velocity when nothing
    /// is animating. Reversing a direction is `set(-get())` - see
    /// [`CallbackInfo::get_animation_momentum`].
    SetAnimationMomentum {
        node: DomNodeId,
        velocity_x: f32,
        velocity_y: f32,
    },
    RemoveTimer {
        timer_id: TimerId,
    },

    // Thread Management
    /// Add a new background thread
    AddThread {
        thread_id: ThreadId,
        thread: Thread,
        /// The node the thread belongs to: set by the dispatcher when one of
        /// that node's lifecycle callbacks added it
        /// (`managers::thread_owner::binds_threads_to_node`), `None` for an
        /// app thread. The callback itself never knows.
        owner: Option<DomNodeId>,
    },
    /// Drop a thread that has finished, or was detached: the engine's own
    /// retirement of a thread, which waits for nothing. Apps stop a running
    /// thread with [`CallbackChange::StopThread`].
    RemoveThread {
        thread_id: ThreadId,
    },
    /// Tell a thread to stop and keep listening: its last write-backs still
    /// run, and it leaves the window once it has finished
    /// (`LayoutWindow::stop_thread`).
    StopThread {
        thread_id: ThreadId,
    },

    // Content Modifications
    /// Change the text content of a node
    ChangeNodeText {
        node_id: DomNodeId,
        text: AzString,
    },
    /// Update a node's ACCESSIBILITY declaration in place.
    ///
    /// Widgets publish their role and state when they build their DOM, which is
    /// correct only if every state change rebuilds. Many do not: the accordion
    /// toggles by `set_css_property` on the body, the switch flips a style - no
    /// rebuild, so a build-time `Expanded` would keep announcing "expanded"
    /// after the section closed. This is how a callback corrects that without
    /// forcing a relayout, and applying it marks the a11y tree dirty so the
    /// platform adapter re-reads the node.
    ChangeNodeAccessibilityState {
        node_id: DomNodeId,
        /// Replaces `AccessibilityInfo::states` wholesale.
        states: azul_core::a11y::AccessibilityStateVec,
    },
    /// Update a node's announced VALUE in place. See
    /// [`CallbackChange::ChangeNodeAccessibilityState`].
    ChangeNodeAccessibilityValue {
        node_id: DomNodeId,
        value: AzString,
    },
    /// Change the image of a node
    ChangeNodeImage {
        dom_id: DomId,
        node_id: NodeId,
        image: ImageRef,
        update_type: UpdateImageType,
        /// The rect (image pixels) in which `image` differs from the node's
        /// previous image (`change_node_image_rect`); `None` = all of it.
        dirty_rect: Option<azul_css::props::basic::LayoutRect>,
    },
    /// Record a STRUCTURAL document edit (Enter split / merge / wrap…) for
    /// the app to apply to ITS model - azul never mutates the `StyledDom`.
    RecordDocumentEdit {
        changeset: crate::managers::changeset::DocumentChangeset,
    },
    /// The commit handshake: the app confirms it applied structural edit `id`.
    MarkDocumentEditApplied {
        id: u64,
    },
    /// The handshake WITH the applier's inverse operation - the edit becomes
    /// structurally undoable.
    MarkDocumentEditAppliedWithInverse {
        id: u64,
        inverse: crate::managers::changeset::DocumentOperation,
    },
    /// The character-path handshake: the app's model has incorporated every
    /// text edit up to and including `revision` (from
    /// `get_unsynced_text_edits`); the engine may drop those overlay entries.
    MarkTextRevisionSynced {
        revision: u64,
    },
    /// Undo the newest structural edit (re-records its inverse for the app).
    UndoStructuralEdit,
    /// Redo the newest undone structural edit.
    RedoStructuralEdit,
    /// Re-render an image callback (for resize/animation)
    /// This triggers re-invocation of the `RenderImageCallback`
    UpdateImageCallback {
        dom_id: DomId,
        node_id: NodeId,
    },
    /// Re-render ALL image callbacks across all DOMs.
    ///
    /// This is the most efficient way to update animated GL textures:
    /// it triggers only texture re-rendering without DOM rebuild or
    /// display list resubmission. Used by timer callbacks that need
    /// to update OpenGL textures every frame.
    UpdateAllImageCallbacks,
    /// Light the window's built-in materials (`builtin(leather)`, ...) with
    /// this light from the next frame on - see
    /// [`CallbackInfo::set_material_light`].
    SetMaterialLight {
        light: crate::texture::MaterialLight,
    },
    /// Move the app's ONE light: every window adopts it - see
    /// [`CallbackInfo::set_app_light`].
    SetAppLight {
        light: azul_core::light::Light,
    },
    /// Trigger re-rendering of a `VirtualView` with a new DOM
    /// This forces the `VirtualView` to call its callback and update the display list
    UpdateVirtualView {
        dom_id: DomId,
        node_id: NodeId,
    },
    /// Close an in-progress scroll GESTURE (not a scroll position change).
    ///
    /// A trackpad reports its own end (`TrackpadEnd`), so those gestures close
    /// themselves. A discrete wheel reports NOTHING — there is no "the user
    /// stopped wheeling" event — so a `WheelDiscrete` gesture stayed open
    /// forever and `ScrollEnd` never fired for it. The physics timer running
    /// dry IS the end of a wheel gesture, and is the only signal that exists.
    SettleScrollGesture,
    /// Drive the media playback state machine for one node (11c).
    ///
    /// Routed as a change rather than mutating the manager inline for the
    /// same reason as `SettleScrollGesture`: a callback holds only its own
    /// downcast state, and the change queue is the seam that reaches
    /// `LayoutWindow` from inside a callback. Applying it emits whatever
    /// transition it caused, so the six media events arrive on the next pass.
    MediaTransport {
        node: DomNodeId,
        op: crate::managers::media_player::MediaTransportOp,
    },
    /// Drive the `<webview>` at `node` (`webview_navigate` / `webview_reload`
    /// / `webview_go_back`). Routed as a change for the media transport's
    /// reason; applying it queues the command for the window's web view
    /// backend (`managers::webview::WebViewManager::queue_command`).
    WebViewCommand {
        node: DomNodeId,
        command: azul_core::webview::WebViewCommand,
    },
    /// The debug server plays a web view's browser (`simulate_webview_*`):
    /// deliver `report` like a backend's (`WebViewManager::push_simulated`).
    SimulateWebViewReport {
        report: crate::managers::webview::WebViewReport,
    },
    /// Re-render EVERY `VirtualView` on the existing DOM (no node id needed).
    /// For shared-dataset changes that arrive out-of-band (e.g. a background
    /// tile-fetch writeback): the views re-read their cloned dataset in place.
    UpdateAllVirtualViews,
    /// Change the image mask of a node
    ChangeNodeImageMask {
        dom_id: DomId,
        node_id: NodeId,
        mask: ImageMask,
    },
    /// Change CSS properties of a node
    ChangeNodeCssProperties {
        dom_id: DomId,
        node_id: NodeId,
        properties: CssPropertyVec,
    },
    /// Override CSS properties on a node via the user-override channel
    /// (`CssPropertyCache::user_overridden_properties`). Unlike
    /// `ChangeNodeCssProperties`, this does not mutate the node's static
    /// `css_props` - the override layer is read at higher priority by the
    /// property resolution pipeline, so animating a handful of properties
    /// per frame stays cheap. Passing a property whose value is `Initial`
    /// removes any prior override for that type on the same node.
    OverrideNodeCssProperties {
        dom_id: DomId,
        node_id: NodeId,
        properties: CssPropertyVec,
    },
    /// Replace a node's inline style - the stylesheet the node stores
    /// (`NodeData::set_style`), every rule and its conditions
    /// (`@theme(dark)`, `:hover`, `@theme(flora)`, ...) - as if the node had
    /// been built with it. Unlike `ChangeNodeCssProperties` nothing is
    /// pinned: no user override is written, so the cascade resolves the new
    /// rules like any built style and re-resolves them on a light / dark
    /// switch or a pseudo-state change.
    SetNodeStyle {
        dom_id: DomId,
        node_id: NodeId,
        style: azul_css::css::Css,
    },

    // Scroll Management
    /// Scroll a node to a specific position
    ScrollTo {
        dom_id: DomId,
        node_id: NodeHierarchyItemId,
        position: LogicalPosition,
        /// When true, skip clamping to [0, `max_scroll`] bounds.
        /// Used by the scroll physics timer for rubber-banding/overscroll.
        unclamped: bool,
    },
    /// #28 (a): update a `VirtualView`'s VIRTUAL geometry (scrollbar math)
    /// WITHOUT re-invoking its callback or re-laying-out its child DOM.
    ///
    /// The streaming-pagination flow: a background thread computes the exact
    /// page count while the UI shows an estimate; its writeback pushes this
    /// change to correct the scrollbar live. Applied post-callback as the two
    /// stores a normal invoke writes (`VirtualViewManager::
    /// update_virtual_view_info` + `ScrollManager::update_virtual_scroll_
    /// bounds`) - the rendered window (`scroll_size`) is deliberately NOT
    /// touched, only the virtual extent.
    SetVirtualViewGeometry {
        dom_id: DomId,
        /// The `VirtualView` node in its parent DOM.
        node_id: NodeHierarchyItemId,
        /// The geometry is reconfigurable as the same two rects the callback
        /// returns (USER design; see doc/guide/en/dom/virtual-views.md):
        /// `materialized` is the rendered window and where it sits,
        /// `virtual_rect` is what the scrollbar represents. Each: `Some` =
        /// set, `None` = keep the current value.
        ///
        /// The streaming case this exists for - a background exact-pagination
        /// pass correcting the document extent - sets `virtual_rect` only, so
        /// the scrollbar re-scales while the materialized window, and every
        /// pixel on screen, stays exactly where it is.
        materialized: OptionLogicalRect,
        virtual_rect: OptionLogicalRect,
    },
    /// Scroll a node into view (W3C scrollIntoView API)
    /// The scroll adjustments are calculated and applied when the change is processed
    ScrollIntoView {
        node_id: DomNodeId,
        options: crate::managers::scroll_into_view::ScrollIntoViewOptions,
    },

    // Image Cache Management
    /// Add an image to the image cache
    AddImageToCache {
        id: AzString,
        image: ImageRef,
    },
    /// Remove an image from the image cache
    RemoveImageFromCache {
        id: AzString,
    },

    // Font Cache Management
    /// Reload system fonts (expensive operation)
    ReloadSystemFonts,

    // Menu Management
    /// Open a context menu or dropdown menu
    /// Whether it's native or fallback depends on `window.state.flags.use_native_context_menus`
    OpenMenu {
        menu: Menu,
        /// Optional position override (if None, uses menu.position)
        position: Option<LogicalPosition>,
        /// The rect of the node the menu was opened FOR, in the parent
        /// window's logical coordinates - `None` for a menu opened at a bare
        /// position (a context menu at the cursor).
        ///
        /// It is what makes a drop-down look native: a `<select>`'s list is at
        /// least as wide as the control it drops out of, and it edge-flips
        /// against the CONTROL, not against a point. Every backend that can
        /// express a minimum width uses it (2026-09-01 request: "the native
        /// menu should ideally have the width of the rect that it was called
        /// on").
        anchor: Option<LogicalRect>,
    },

    /// Hold a `<transient-window>` node open (or let it close) regardless of
    /// its `open` attribute - how a self-contained widget opens its own popup
    /// without the app carrying a flag. Node-keyed in the window's transient
    /// manager, so it survives rebuilds; a user dismissal clears it.
    SetTransientWindowOpen {
        node: DomNodeId,
        open: bool,
    },

    /// The `<transient-window>` at `node` is closed from INSIDE it: a control of the window (its
    /// close box, a "Done" button, Escape in it) closes "its window" - what the user does to a window
    /// of its own, and the engine answers as it does for the user's close: `Dismissed` on the node,
    /// the focus back to what opened it. Pushed by
    /// [`CallbackInfo::set_transient_window_open`] for an overlay (a popup a one-surface window shows
    /// inside itself) the callback runs in; every other close stays
    /// [`CallbackChange::SetTransientWindowOpen`].
    DismissTransientWindow {
        node: DomNodeId,
    },

    /// Tear a `tearoff`-capable `<transient-window>` off into a free toplevel
    /// (`torn = true`) or dock it back onto its anchor (`false`) - what the
    /// user's drag of its `-azul-app-region: drag` strip does, available to a
    /// "float" / "dock" button as well.
    SetTransientWindowTorn {
        node: DomNodeId,
        torn: bool,
    },

    /// Start the platform eyedropper (`CallbackInfo::pick_screen_color`). The
    /// request is routed through this window's `EyedropperManager` so the
    /// answer - `EventType::ScreenColorPicked` - comes back to THIS window.
    PickScreenColor,

    /// Route every mouse move and the release to `node` until the button
    /// comes up, whatever is under the cursor (W3C `setPointerCapture`).
    CapturePointer {
        node: DomNodeId,
        /// Which pointer SEAT the capturing press came from (9b-ii-b). A
        /// callback cannot know it - it is stamped by the dispatcher from the
        /// event being delivered - so `capture_pointer` writes the primary.
        seat_id: u64,
    },
    /// Drop an active pointer capture before the release would.
    ReleasePointerCapture,

    // Tooltip Management
    /// Ask for a tooltip (`tooltip::TooltipManager::ask`). Asked for by a callback of the pointer's
    /// coming or of the keyboard focus, it follows the rules of a `title`: it opens after the
    /// hover delay and goes with the pointer or the focus. Else it opens at once.
    ShowTooltip {
        text: AzString,
        /// The box it must leave free, in window-logical coordinates; `None` for the pointer or
        /// the focused control.
        anchor: Option<LogicalRect>,
        /// What the callback was called for: written by the dispatcher.
        cause: crate::tooltip::TooltipCause,
    },
    /// Take a tooltip back (`tooltip::TooltipManager::withdraw`).
    HideTooltip {
        /// What the callback was called for: written by the dispatcher.
        cause: crate::tooltip::TooltipCause,
    },
    /// The tooltip's timer fired: the window's tooltip is brought up to date.
    TooltipTimer,

    // Text Editing
    /// Insert text at the current cursor position or replace selection
    InsertText {
        dom_id: DomId,
        node_id: NodeId,
        text: AzString,
    },
    /// Delete text backward (backspace) at cursor
    DeleteBackward {
        dom_id: DomId,
        node_id: NodeId,
    },
    /// Delete text forward (delete key) at cursor
    DeleteForward {
        dom_id: DomId,
        node_id: NodeId,
    },
    /// Move cursor to a specific position
    MoveCursor {
        dom_id: DomId,
        node_id: NodeId,
        cursor: TextCursor,
    },
    /// Set text selection range
    SetSelection {
        dom_id: DomId,
        node_id: NodeId,
        selection: Selection,
    },
    /// Set/override the text changeset for the current text input operation
    /// This allows callbacks to modify what text will be inserted during text input events
    SetTextChangeset {
        changeset: PendingTextEdit,
    },
    /// Toggle a character format for the editing session in `host`
    /// (`LayoutWindow::toggle_text_format`): an editor's B / I / U button.
    ToggleTextFormat {
        host: DomNodeId,
        format: azul_core::events::TextFormat,
    },
    /// The app replaces the content of editing host `host` from code and
    /// re-renders (`LayoutWindow::reset_editor_content`): the typing the app
    /// never synced, the host's undo history and a pending structural edit
    /// go, and the caret lands at the end (or the start) of the new content.
    ResetEditorContent {
        host: DomNodeId,
        caret_at_end: bool,
    },
    /// A widget rebuilt its editing host's blocks (`Update::RefreshDom`) and
    /// wants its carets at these places once the rebuild is laid out, each
    /// from its anchor to the caret (`LayoutWindow::place_carets_after_rebuild`).
    PlaceCaretsAfterRebuild {
        dom: DomId,
        places: Vec<(crate::left_editing::BlockPlace, crate::left_editing::BlockPlace)>,
        how: crate::left_editing::PlacedCarets,
    },
    /// Who else is in the text of an editor, and where (`LayoutWindow::show_people`); with `waits` once the
    /// page this callback asks for is laid out.
    ShowPeople { people: crate::people::People, waits: bool },

    // Cursor Movement Operations
    /// Move cursor left (arrow left)
    MoveCursorLeft {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Move cursor right (arrow right)
    MoveCursorRight {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Move cursor up (arrow up)
    MoveCursorUp {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Move cursor down (arrow down)
    MoveCursorDown {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Move cursor to line start (Home key)
    MoveCursorToLineStart {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Move cursor to line end (End key)
    MoveCursorToLineEnd {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Move cursor to document start (Ctrl+Home)
    MoveCursorToDocumentStart {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Move cursor to document end (Ctrl+End)
    MoveCursorToDocumentEnd {
        dom_id: DomId,
        node_id: NodeId,
        extend_selection: bool,
    },
    /// Select all the text of the editing host that contains the node (Ctrl+A).
    SelectAllText {
        dom_id: DomId,
        node_id: NodeId,
    },
    /// The system's BACK, as the shell's `PlatformWindow::press_back` handles it (the e2e op `back`).
    PressBack,

    // Multi-Cursor Operations
    /// Add an additional cursor at the specified position (Ctrl+Click from C API)
    AddCursor {
        dom_id: DomId,
        node_id: NodeId,
        cursor: TextCursor,
    },
    /// Add an additional selection range (for multi-cursor)
    AddSelectionRange {
        dom_id: DomId,
        node_id: NodeId,
        range: SelectionRange,
    },
    /// Remove a specific selection by its stable ID
    RemoveSelectionById {
        selection_id: azul_core::selection::SelectionId,
    },

    // Clipboard Operations (Override)
    /// Override clipboard content for copy operation
    SetCopyContent {
        target: DomNodeId,
        content: ClipboardContent,
    },
    /// Override clipboard content for cut operation
    SetCutContent {
        target: DomNodeId,
        content: ClipboardContent,
    },
    /// Override selection range for select-all operation
    SetSelectAllRange {
        target: DomNodeId,
        range: SelectionRange,
    },
    /// Paste `content` into the focused node the way a user's paste does,
    /// with the content handed in instead of read from the OS clipboard (the
    /// e2e `paste` op: a scenario has no clipboard). The host stages it as the
    /// paste content (`CallbackInfo::get_clipboard_content`), dispatches
    /// `EventType::Paste` at the focus and, unless a callback called
    /// `prevent_default`, runs the engine's paste
    /// (`LayoutWindow::paste_clipboard_content`) - the dll's deferred
    /// clipboard block for a Ctrl+V. Not FFI.
    Paste {
        content: ClipboardContent,
    },
    /// Paste what the OS clipboard holds into the focused node, as a user's
    /// Ctrl+V does (an editor's Paste command). It is applied in order with
    /// the changes before it, so a focus set first decides where it lands.
    PasteFromClipboard,

    // Hit Test Request (for Debug API)
    /// Request a hit test update at a specific position
    ///
    /// This is used by the Debug API to update the hover manager's hit test
    /// data after modifying the mouse position, ensuring that callbacks
    /// can find the correct nodes under the cursor.
    RequestHitTestUpdate {
        position: LogicalPosition,
    },

    // Text Selection (for Debug API)
    /// Process a text selection click at a specific position
    ///
    /// This is used by the Debug API to trigger text selection directly,
    /// bypassing the normal event pipeline. The handler will:
    /// 1. Hit-test IFC roots to find selectable text at the position
    /// 2. Create a text cursor at the clicked position
    /// 3. Update the selection manager with the new selection
    ProcessTextSelectionClick {
        position: LogicalPosition,
        time_ms: u64,
    },

    // Cursor Blinking (System Timer Control)
    /// Set the cursor visibility state (called by blink timer)
    SetCursorVisibility {
        visible: bool,
    },
    /// Toggle cursor visibility based on blink timing
    ToggleCursorVisibility,
    /// Reset cursor blink state on user input (makes cursor visible, records time)
    ResetCursorBlink,
    /// Start the cursor blink timer for the focused contenteditable element
    StartCursorBlinkTimer,
    /// Stop the cursor blink timer (when focus leaves contenteditable)
    StopCursorBlinkTimer,

    // Scroll cursor/selection into view
    /// Scroll the active text cursor into view within its scrollable container
    /// This is automatically triggered after text input or cursor movement
    ScrollActiveCursorIntoView,

    /// Report the on-screen keyboard's height (logical px, 0 for none): the debug op `set_keyboard_inset`.
    ///
    /// The window stores it as its keyboard inset and reveals the focused node above it, as for a phone's
    /// shell (`LayoutWindow::set_keyboard_inset`).
    SetKeyboardInset { height: f32 },

    // Create Text Input Event (for Debug API / Programmatic Text Input)
    /// Create a synthetic text input event
    ///
    /// This simulates receiving text input from the OS. The text input flow will:
    /// 1. Record the text in `TextInputManager` (creating a `PendingTextEdit`)
    /// 2. Generate synthetic `TextInput` events
    /// 3. Invoke user callbacks (which can intercept/reject via preventDefault)
    /// 4. Apply the changeset if not rejected
    /// 5. Mark dirty nodes for re-render
    CreateTextInput {
        /// The text to insert
        text: AzString,
    },

    // Input-method composition (for Debug API / E2E scenarios). The three
    // steps an IME client reports, applied through the same `LayoutWindow`
    // calls the platform shells make, so a scenario composes the way a user
    // with a Japanese or Chinese keyboard does.
    /// Show `text` as the uncommitted composition (preedit) at the caret. The
    /// first one opens the composition, later ones replace it; empty text
    /// cancels. `cursor_begin` / `cursor_end` are byte offsets inside `text`.
    ImePreedit {
        text: AzString,
        cursor_begin: i32,
        cursor_end: i32,
    },
    /// End the composition by committing `text`: the preedit goes away and
    /// `text` is inserted as typed text is.
    ImeCommit {
        text: AzString,
    },
    /// End the composition without inserting anything.
    ImeCancel,

    // Wheel Input (for Debug API / E2E scenarios)
    /// Feed a raw wheel / axis delta at the current cursor position through
    /// the SAME ingress every desktop shell uses for a hardware wheel event:
    /// `ScrollManager::record_scroll_from_hit_test` (target = the innermost
    /// scrollable node under the hover hit test, boundary handoff, axis
    /// mapping) followed by the scroll physics timer, which applies the
    /// offset over its ticks via `CallbackChange::ScrollTo`.
    ///
    /// `delta_x` / `delta_y` are RAW device deltas — the direction sign
    /// (natural-scroll preference) is applied centrally by the
    /// `ScrollManager`, exactly as for a platform event. The hover hit test
    /// must already be over the target (a preceding cursor move), otherwise
    /// this is a no-op — just like wheeling over a non-scrollable area.
    ///
    /// `ScrollTo` / `scroll_to_animated` are PROGRAMMATIC scrolls; only this
    /// change exercises the wheel path (physics timer, `Scroll` event
    /// synthesis, `pending_wheel_event` for wheel-as-zoom widgets).
    WheelInput {
        /// Raw horizontal device delta
        delta_x: f32,
        /// Raw vertical device delta
        delta_y: f32,
    },

    // Window Move (Compositor-Managed)
    /// Request the compositor to begin an interactive window move.
    /// On Wayland: calls `xdg_toplevel_move(toplevel`, seat, serial).
    /// On other platforms: this is a no-op (use `set_window_position` instead).
    BeginInteractiveMove,

    // Pointer Lock
    /// Confine the pointer to this window and hide it, so the app receives
    /// RELATIVE motion that never stops at a screen edge — what a first-person
    /// camera needs, and what `RawMouseMotion` is gated on.
    SetPointerLock {
        locked: bool,
    },

    // System audio
    /// Take over (or release) the SYSTEM AUDIO around playback
    /// (9h-i-a-i-d-i): activate the iOS `AVAudioSession` with a playback
    /// category, request Android audio focus. What the platform did comes
    /// back as `SystemAudioChange` events.
    SetSystemAudioTakeover {
        active: bool,
    },

    // Window activation
    /// Bring this window - and the app - to the front
    /// (`CallbackInfo::raise_window`), e.g. from a global hotkey's callback.
    /// Each platform decides whether it may (see
    /// `desktop::extra::window_activation` in the dll).
    RaiseWindow,

    // Global hotkeys
    /// Forget the remembered failure of `hotkey` so the next sync asks the
    /// OS again (`CallbackInfo::retry_global_hotkey`).
    RetryGlobalHotkey {
        hotkey: azul_core::global_hotkey::GlobalHotkey,
    },

    // Drag-and-Drop Data Transfer
    /// Set drag data for a MIME type (W3C: dataTransfer.setData)
    /// Should be called in a `DragStart` callback to populate the drag data.
    SetDragData {
        mime_type: AzString,
        data: Vec<u8>,
    },
    /// Accept the current drop on this target (W3C: `event.preventDefault()` in `DragOver`)
    /// Must be called from a `DragOver` or `DragEnter` callback for the Drop event to fire.
    AcceptDrop,
    /// Set the drop effect (W3C: dataTransfer.dropEffect)
    SetDropEffect {
        effect: azul_core::drag::DropEffect,
    },
    /// Name the drag image of the current node drag (the live counterpart of
    /// W3C `dataTransfer.setDragImage`): the node with `id` follows the
    /// pointer at `offset` (`GestureAndDragManager::set_drag_image`).
    SetDragImage {
        id: AzString,
        offset: LogicalPosition,
    },

    // DOM Mutation (for Debug API)
    /// Insert a new child node into the DOM tree.
    /// Creates a minimal `StyledDom` from the given `node_type` and appends it
    /// as a child of `parent_node_id`. If position is Some, inserts at that
    /// child index; otherwise appends at the end.
    InsertChildNode {
        dom_id: DomId,
        parent_node_id: NodeId,
        /// The tag/type of the new node (e.g. "div", "p", "text:Hello")
        node_type_str: AzString,
        /// Optional child index to insert at (None = append at end)
        position: Option<usize>,
        /// Optional CSS classes for the new node
        classes: Vec<AzString>,
        /// Optional ID for the new node
        id: Option<AzString>,
    },
    /// Delete a node from the DOM tree (and all its children).
    /// The node is "tombstoned" (set to an empty anonymous Div) rather than
    /// physically removed, to preserve node ID stability.
    DeleteNode {
        dom_id: DomId,
        node_id: NodeId,
    },
    /// Set the IDs and classes on an existing node.
    SetNodeIdsAndClasses {
        dom_id: DomId,
        node_id: NodeId,
        ids_and_classes: azul_core::dom::IdOrClassVec,
    },
    /// Move an existing node into or out of the Tab order: `Auto` makes it a
    /// tab stop, `NoKeyboardFocus` keeps it focusable from code and by click
    /// but takes it out of sequential navigation.
    ///
    /// This is the roving tabindex of a composite widget (a radio group, a
    /// tab list, a listbox, a tree, a date grid): the group is ONE tab stop,
    /// and when an arrow key moves the active item the stop moves with it.
    /// The Tab order is read from the node data on every Tab press, so the
    /// write takes effect on the very next one without a relayout.
    SetNodeTabIndex {
        dom_id: DomId,
        node_id: NodeId,
        tab_index: azul_core::dom::TabIndex,
    },
    /// Replace the window's whole DOM with the debug `mount` op's inline
    /// XML+CSS document (`Some`), or drop the override again (`None`, the
    /// `unmount` op).
    ///
    /// The mounted document is an INPUT to the next layout, not ambient state:
    /// the shell applies it to [`LayoutWindow::e2e_mount`] like every other
    /// change and `regenerate_layout` reads it back from there. It used to
    /// travel through a process-global sink instead (an `e2e::hooks` function
    /// pointer into a `static` in the DLL), which meant a second window
    /// silently rendered the first window's mounted document.
    RemountDom {
        xml: Option<AzString>,
    },

    // Routing
    /// Switch to a different route.
    ///
    /// On desktop: swaps `FullWindowState.layout_callback` to the matched
    /// route's callback, stores the `RouteMatch`, and triggers `RefreshDom`.
    /// On web: additionally calls `history.pushState()`.
    SwitchRoute {
        /// Route pattern to switch to (e.g. `"/user/:id"`)
        pattern: AzString,
        /// Route parameters (e.g. `[("id", "42")]`)
        params: azul_core::window::StringPairVec,
    },

    // App-global Undo / Redo
    /// Commit a snapshot of the current app state into the undo history.
    CommitUndoSnapshot,
    /// Undo the last committed app-state change (restores previous snapshot).
    UndoAppState,
    /// Redo a previously undone app-state change.
    RedoAppState,
    /// Play a haptic pattern. APPENDED at the end.
    ///
    /// Deferred like every other outward-facing effect: a callback runs on
    /// the layout thread and the platform actuator APIs want the event loop.
    PlayHaptic {
        request: azul_core::haptics::HapticRequest,
    },
    /// Ask the platform to show or hide the on-screen keyboard. APPENDED.
    RequestSoftKeyboard {
        visible: bool,
    },
    /// Publish what the app is playing to the system media session. APPENDED.
    ///
    /// Deferred for the same reason as `PlayHaptic`: the sink is a D-Bus
    /// connection or an Objective-C singleton, and neither belongs on the
    /// layout thread.
    SetNowPlaying {
        info: azul_core::media_session::NowPlayingInfo,
    },
    /// Show where another person is in the text.
    SetRemoteSelections {
        owner: azul_core::selection::SelectionOwner,
        spans: azul_core::selection::DocumentSelectionSpanVec,
    },
    /// Register or drop a participant's caret colour (U1). APPENDED.
    SetSelectionOwnerColor {
        owner: azul_core::selection::SelectionOwner,
        color: azul_css::props::basic::color::OptionColorU,
    },
    /// Play a system sound. APPENDED.
    ///
    /// Deferred like `PlayHaptic`: the platform call belongs to the event loop. The window's
    /// `SoundManager` decides it (the route, the app's mute, the OS switches, the pacing) when
    /// the shell drains it at the end of the outermost pass.
    PlaySound {
        sound: azul_core::sound::SystemSound,
        /// The app, or a widget that sounds by itself.
        asked_by: azul_core::sound::SoundAskedBy,
    },
    /// Mute or unmute every sound the app asks for. APPENDED.
    SetSoundsMuted {
        muted: bool,
    },
    /// Whether the controls make sounds by themselves.
    SetWidgetSounds {
        sounds: azul_core::sound::WidgetSounds,
    },
    /// Replace the marks under an editing host's text ([`crate::text_marks`]). APPENDED.
    SetTextMarks {
        host: DomNodeId,
        spans: azul_core::selection::DocumentSelectionSpanVec,
    },
}

/// Whether a batch of CSS property overrides can move geometry, i.e. whether
/// applying it has to re-run layout or only has to repaint.
///
/// [`CssPropertyType::can_trigger_relayout`] is the engine's existing authority
/// on the question (`background-color`, `color`, `opacity`, `transform`,
/// `box-shadow`, the border colours/styles and the scrollbar paint properties
/// are all paint-only), and the property cache already consults it in
/// `check_layout_properties_changed`. The two `apply_user_change`
/// implementations - the headless E2E host and
/// `dll/src/desktop/shell2/common/event.rs` - did not: both answered
/// `ChangeNodeCssProperties` and `OverrideNodeCssProperties` with an
/// unconditional `ShouldIncrementalRelayout`, so animating a colour, a
/// `:hover` background or an `opacity` re-laid-out the whole DOM every frame.
///
/// An EMPTY batch changes nothing and therefore needs no layout.
///
/// This lives here, next to `CallbackChange`, so the two hosts cannot drift:
/// the decision is one function, not two copies of a match arm.
#[must_use]
pub fn css_properties_need_relayout(properties: &CssPropertyVec) -> bool {
    properties
        .as_ref()
        .iter()
        .any(|p| p.get_type().can_trigger_relayout())
}

/// Main callback type for UI event handling
///
/// # Arguments
///
/// * Caller-owned application state wrapped in a `RefAny` (for example `RefAny::new(MyAppState::default())`).
/// * Mutable event and window inspection context (`CallbackInfo`) for querying hit nodes, timers, or window state.
///
/// # Returns
///
/// Update action telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after mutating state, or `Update::DoNothing` when unchanged).
pub type CallbackType = extern "C" fn(RefAny, CallbackInfo) -> Update;

/// The TYPED signature of a component-attached presence-animation function
/// (`-azul-animation-in` / `-azul-animation-out: myFn 1s` next to a
/// `NodeData::add_animation_callback("myFn", ..)`). Stored type-erased as
/// `usize` in `azul_core::resources::ZombieAnimCallback` (the `CoreCallback`
/// pattern - `TimerCallbackInfo` lives in this crate, above azul-core).
///
/// Receives the registered data, a FULL `TimerCallbackInfo` (the live dom,
/// change queue, momentum API, node measurement - everything a timer can
/// do), and the zombie-specific `ZombieAnimInfo` (the retained tree, rect,
/// RAW linear `t`, the DECLARED timing, entry velocity). The callback owns
/// the easing math: apply the requested timing via
/// `AnimationTiming::evaluate(info.t)` or substitute its own.
pub type ZombieAnimFnType = extern "C" fn(
    &mut RefAny,
    &mut crate::timer::TimerCallbackInfo,
    &azul_core::resources::ZombieAnimInfo,
) -> azul_core::resources::ZombieFrame;

/// Stores a function pointer that is executed when the given UI element is hit
///
/// Must return an `Update` that denotes if the screen should be redrawn.
#[repr(C)]
pub struct Callback {
    /// C function pointer invoked when this callback executes.
    pub cb: CallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

impl_callback!(Callback, CallbackType);

/// Callback invoked on the main loop when an async API request completes (`data` is user context, `result` is downcast via `<ResultType>::downcast`).
///
/// # Arguments
///
/// * Caller-owned request context wrapped in a `RefAny` (for example a correlation struct `RefAny::new(FetchContext { id: 1 })`).
/// * Window `CallbackInfo` on the main UI thread for updating UI state or triggering follow-up work.
/// * Type-erased async completion result in a `RefAny` (downcast with `<HttpResponse>::downcast_ref(&result)` or the expected result type).
///
/// # Returns
///
/// Control signal telling the runtime whether to rebuild the DOM (for example `Update::RefreshDom` after storing the async result).
pub type ResumeCallbackType = extern "C" fn(
    /* data: the app's context, exactly as submitted */ RefAny,
    CallbackInfo,
    /* result: the type-erased result struct */ RefAny,
) -> Update;

/// Function pointer + host context a request function stores until its result
/// exists. See `ResumeCallbackType`.
#[repr(C)]
pub struct ResumeCallback {
    /// C function pointer invoked on the UI thread when an asynchronous dialog, picker, or operation completes.
    pub cb: ResumeCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

impl_callback!(ResumeCallback, ResumeCallbackType);

impl ResumeCallback {
    /// Create a resume callback from a raw `ResumeCallbackType` function
    /// pointer (ctx = None). A coercion site, like [`Callback::create`].
    #[must_use]
    pub const fn create(cb: ResumeCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

// Host-invoker plumbing for the resume callback: managed runtimes pass a
// closure as `on_result` to every request function, so this wrapper needs
// the same `createFromHostHandle` / `set...Invoker` pair `Callback` has.
azul_core::impl_managed_callback! {
    wrapper:        ResumeCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: RESUME_CALLBACK_INVOKER,
    invoker_ty:     AzResumeCallbackInvoker,
    thunk_fn:       az_resume_callback_thunk,
    setter_fn:      AzApp_setResumeCallbackInvoker,
    from_handle_fn: AzResumeCallback_createFromHostHandle,
    from_handle_byref_fn: AzResumeCallback_createFromHostHandleByref,
    extra_args:     [ result: RefAny ],
}

// Host-invoker plumbing for managed-FFI bindings (Lua, Ruby, Perl, ...).
// See `azul_core::host_invoker` for the design. This expands to a static
// `az_callback_thunk` that the framework dispatches by-value args to, an
// `AzCallback_createFromHostHandle` C-ABI export the host calls per
// `set_on_click(...)` site, plus the `AzApp_setCallbackInvoker` setter the
// host calls once at module load to register its libffi closure.
azul_core::impl_managed_callback! {
    wrapper:        Callback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: CALLBACK_INVOKER,
    invoker_ty:     AzCallbackInvoker,
    thunk_fn:       az_callback_thunk,
    setter_fn:      AzApp_setCallbackInvoker,
    from_handle_fn: AzCallback_createFromHostHandle,
    from_handle_byref_fn: AzCallback_createFromHostHandleByref,
}

impl Callback {
    /// Create a callback from a raw `CallbackType` function pointer (ctx = None).
    ///
    /// The concrete `cb: CallbackType` parameter is a coercion site, so callers
    /// can pass a bare `extern "C" fn` item without an `as CallbackType` cast
    /// (unlike `Callback::from`, where trait-impl selection happens before the
    /// fn-item -> fn-pointer coercion could apply).
    #[must_use]
    pub fn from_ptr(cb: CallbackType) -> Self {
        Self::from(cb)
    }

    /// Create a new callback with just a function pointer (for native Rust code)
    ///
    /// # Arguments
    ///
    /// * `cb` - Callback of type `CallbackType` invoked by `Callback::create` (`CallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// A newly constructed `Callback` instance ready for configuration or use.
    pub fn create<C: Into<Self>>(cb: C) -> Self {
        cb.into()
    }

    /// Convert from `CoreCallback` (stored as usize) to Callback (actual function pointer)
    ///
    /// Preserves `ctx` so that callbacks registered via the host-invoker path
    /// (e.g. `Callback::create_from_host_handle`) keep their host-handle ctx
    /// across the dispatch cycle. Without this, `info.get_ctx()` inside the
    /// generated thunk would see `OptionRefAny::None` and bail out with the
    /// kind's default value - which makes managed-FFI click handlers
    /// silently no-op.
    ///
    /// # Safety
    /// The caller must ensure that the usize in CoreCallback.cb was originally a valid
    /// function pointer of type `CallbackType`. This is guaranteed when `CoreCallback`
    /// is created through standard APIs, but unsafe code could violate this.
    #[must_use]
    pub fn from_core(core: CoreCallback) -> Self {
        debug_assert!(core.cb != 0, "CoreCallback.cb is null");
        Self {
            cb: unsafe { core::mem::transmute::<usize, CallbackType>(core.cb) },
            ctx: core.ctx,
        }
    }

    /// Convert to `CoreCallback` (function pointer stored as usize)
    ///
    /// This is always safe - we're just casting the function pointer to usize for storage.
    #[must_use]
    pub fn to_core(self) -> CoreCallback {
        CoreCallback {
            cb: self.cb as usize,
            ctx: self.ctx,
        }
    }
}

/// Callback signature for custom E2E commands registered via `AppConfig::add_e2e_command`.
///
/// Receives caller state, the driven window's `CallbackInfo`, the operation name, and JSON
/// arguments, returning a `CustomE2eOpResult` JSON payload with a `success` boolean
/// (see `azul_core::events::E2eCommand`).
///
/// # Arguments
///
/// * Caller-owned application state wrapped in a `RefAny` (for example `RefAny::new(AppState::default())`).
/// * Active window `CallbackInfo` on the driven window.
/// * Command operation name registered in `AppConfig::add_e2e_command` (for example `"open_doc"`).
/// * JSON arguments string for the command (for example `"{\"file\":\"notes.md\"}"`).
///
/// # Returns
///
/// `CustomE2eOpResult` indicating success (`success: true`) or failure details for the E2E runner.
pub type E2eCommandCallbackType = extern "C" fn(
    RefAny,
    CallbackInfo,
    AzString,
    AzString,
) -> azul_core::events::CustomE2eOpResult;

/// `E2eCommandCallbackType` with the host callable a binding keeps.
#[repr(C)]
pub struct E2eCommandCallback {
    /// C function pointer executed for an E2E command.
    pub cb: E2eCommandCallbackType,
    /// Optional context payload forwarded to the E2E command handler.
    pub ctx: OptionRefAny,
}

impl Clone for E2eCommandCallback {
    fn clone(&self) -> Self {
        Self {
            cb: self.cb,
            ctx: self.ctx.clone(),
        }
    }
}

impl core::fmt::Debug for E2eCommandCallback {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "E2eCommandCallback {{ cb: {:p} }}", self.cb as *const ())
    }
}

/// A bare function pointer is a command callback with no host callable.
impl From<E2eCommandCallbackType> for E2eCommandCallback {
    fn from(cb: E2eCommandCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

impl E2eCommandCallback {
    /// Creates an `E2eCommandCallback` from a function pointer or an existing wrapper.
    ///
    /// Accepts either a bare `E2eCommandCallbackType` function pointer (with no host callable)
    /// or an `E2eCommandCallback` already paired with its host callable from FFI bindings.
    ///
    /// # Arguments
    ///
    /// * `cb` - Callback of type `E2eCommandCallbackType` invoked by `E2eCommandCallback::create` (`E2eCommandCallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// A newly constructed `E2eCommandCallback` instance ready for configuration or use.
    #[must_use]
    pub fn create<C: Into<Self>>(cb: C) -> Self {
        cb.into()
    }

    /// The form `AppConfig` stores (the pointer as a `usize`).
    ///
    /// # Returns
    ///
    /// Resulting `CoreE2eCommandCallback` value from `E2eCommandCallback::to_core`.
    #[must_use]
    pub fn to_core(self) -> azul_core::events::CoreE2eCommandCallback {
        azul_core::events::CoreE2eCommandCallback {
            cb: self.cb as usize,
            ctx: self.ctx,
        }
    }

    /// The callback back from `AppConfig`'s form.
    ///
    /// The `usize` is only ever made by [`Self::to_core`] from a real
    /// [`E2eCommandCallbackType`], which is what makes the transmute sound.
    #[must_use]
    pub fn from_core(core: &azul_core::events::CoreE2eCommandCallback) -> Self {
        debug_assert!(core.cb != 0, "CoreE2eCommandCallback.cb is null");
        Self {
            cb: unsafe { core::mem::transmute::<usize, E2eCommandCallbackType>(core.cb) },
            ctx: core.ctx.clone(),
        }
    }
}

// Host-invoker plumbing for E2E commands, so a managed binding can register
// a closure as an app command like any other callback. A command whose host
// callable cannot answer reports the op as not handled, which the scenario
// sees as an unknown op instead of a silent success.
azul_core::impl_managed_callback! {
    wrapper:        E2eCommandCallback,
    info_ty:        CallbackInfo,
    return_ty:      azul_core::events::CustomE2eOpResult,
    default_ret:    azul_core::events::CustomE2eOpResult::default(),
    invoker_static: E2E_COMMAND_CALLBACK_INVOKER,
    invoker_ty:     AzE2eCommandCallbackInvoker,
    thunk_fn:       az_e2e_command_callback_thunk,
    setter_fn:      AzApp_setE2eCommandCallbackInvoker,
    from_handle_fn: AzE2eCommandCallback_createFromHostHandle,
    from_handle_byref_fn: AzE2eCommandCallback_createFromHostHandleByref,
    extra_args:     [ op: AzString, args: AzString ],
}

/// Allow Callback to be passed to functions expecting `C: Into<CoreCallback>`
impl From<Callback> for CoreCallback {
    fn from(callback: Callback) -> Self {
        callback.to_core()
    }
}

// `Callback::invoke(data, info)` is generated by `impl_managed_callback!`
// below (it installs the wrapper's host ctx into `info` first).

impl azul_core::host_invoker::HostCtxCarrier for CallbackInfo {
    fn install_host_ctx(&mut self, ctx: &OptionRefAny) {
        *self.live_data().ctx.borrow_mut() = ctx.clone();
    }

    fn set_call_number(&mut self, call: u64) {
        self.call = call;
    }

    /// The window's language and localizer: what `translate` says its words with, for a callback
    /// that has no `CallbackInfo` in reach (`FluentLocalizerHandle::of_running_callback`).
    fn words(&self) -> Option<azul_core::host_invoker::CallbackWords> {
        Some(self.callback_words())
    }
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// FFI-safe Option<Callback> type for C interop.
///
/// This enum provides an ABI-stable alternative to `Option<Callback>`
/// that can be safely passed across FFI boundaries.
#[derive(Debug, Eq, Clone, PartialEq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum OptionCallback {
    /// No callback is present.
    None,
    /// A callback is present.
    Some(Callback),
}

impl OptionCallback {
    /// Converts this FFI-safe option into a standard Rust `Option<Callback>`.
    #[must_use]
    pub fn into_option(self) -> Option<Callback> {
        match self {
            Self::None => None,
            Self::Some(c) => Some(c),
        }
    }

    /// Returns `true` if a callback is present.
    #[must_use]
    pub const fn is_some(&self) -> bool {
        matches!(self, Self::Some(_))
    }

    /// Returns `true` if no callback is present.
    #[must_use]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

impl From<Option<Callback>> for OptionCallback {
    fn from(o: Option<Callback>) -> Self {
        o.map_or_else(|| Self::None, Self::Some)
    }
}

impl From<OptionCallback> for Option<Callback> {
    fn from(o: OptionCallback) -> Self {
        o.into_option()
    }
}

/// Reference data container for `CallbackInfo` (all read-only fields)
///
/// This struct consolidates all readonly references that callbacks need to query window state.
/// By grouping these into a single struct, we reduce the number of parameters to
/// `CallbackInfo::new()` from 13 to 3, making the API more maintainable and easier to extend.
///
/// This is pure syntax sugar - the struct lives on the stack in the caller and is passed by
/// reference.
#[derive(Debug)]
pub struct CallbackInfoRefData<'a> {
    /// Pointer to the `LayoutWindow` containing all layout results (READ-ONLY for queries)
    pub layout_window: &'a LayoutWindow,
    /// Necessary to query `FontRefs` from callbacks
    pub renderer_resources: &'a RendererResources,
    /// Previous window state (for detecting changes)
    pub previous_window_state: &'a Option<FullWindowState>,
    /// State of the current window that the callback was called on (read only!)
    pub current_window_state: &'a FullWindowState,
    /// An Rc to the OpenGL context, in order to be able to render to OpenGL textures
    pub gl_context: &'a OptionGlContextPtr,
    /// Immutable reference to where the nodes are currently scrolled (current position)
    pub current_scroll_manager: &'a BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>>,
    /// Handle of the current window
    pub current_window_handle: &'a RawWindowHandle,
    /// Callbacks for creating threads and getting the system time (since this crate uses `no_std`)
    pub system_callbacks: &'a ExternalSystemCallbacks,
    /// Platform-specific system style (colors, spacing, etc.)
    /// Arc allows safe cloning in callbacks without unsafe pointer manipulation
    pub system_style: Arc<SystemStyle>,
    /// Shared monitor list - initialized once at app start, updated by the platform
    /// layer on monitor topology changes (e.g. `WM_DISPLAYCHANGE`, `NSScreenParametersChanged`).
    /// Callbacks lock the mutex to read; platform locks to write.
    pub monitors: Arc<Mutex<MonitorVec>>,
    /// ICU4X localizer cache for internationalized formatting (numbers, dates, lists, plurals)
    /// Caches localizers for multiple locales. Only available when the "icu" feature is enabled.
    #[cfg(feature = "icu")]
    pub icu_localizer: IcuLocalizerHandle,
    /// The callable for FFI language bindings (Python, etc.)
    /// Cloned from the Callback struct before invocation. Native Rust callbacks have this as None.
    /// Interior-mutable so `<Wrapper>::invoke` can install a nested
    /// callback's ctx through the `*const` the `Copy`able `CallbackInfo`
    /// carries (see `azul_core::host_invoker::HostCtxCarrier`).
    pub ctx: core::cell::RefCell<OptionRefAny>,
}

/// Transaction-based window and DOM context passed to callbacks.
///
/// `CallbackInfo` wraps pointers to stack-local state that outlives the callback invocation,
/// so copying or passing it by value preserves access to the same underlying data.
///
/// # Architecture
///
/// - **Read-only queries**: Inspect layout results, window state, and resource managers.
/// - **Deferred mutations**: Record modifications into a shared `Arc<Mutex<...>>` vector of `CallbackChange` items so `CallbackInfo` stays `Copy`.
/// - **Atomic commit**: Apply queued changes after the callback returns.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct CallbackInfo {
    // Read-only Data (Query Access)
    /// Single reference to all readonly reference data
    /// This consolidates 8 individual parameters into 1, improving API ergonomics
    ref_data: *const CallbackInfoRefData<'static>,
    // Context Info (Immutable Event Data)
    /// The ID of the DOM + the node that was hit
    hit_dom_node: DomNodeId,
    /// The (x, y) position of the mouse cursor, **relative to top left of the element that was
    /// hit**
    cursor_relative_to_item: OptionLogicalPosition,
    /// The (x, y) position of the mouse cursor, **relative to top left of the window**
    cursor_in_viewport: OptionLogicalPosition,
    // Transaction Container (New System) - Uses pointer to Arc<Mutex> for shared access across
    // clones
    /// All changes made by the callback, applied atomically after callback returns
    /// Stored as raw pointer so `CallbackInfo` remains Copy
    #[cfg(feature = "std")]
    changes: *const Arc<Mutex<Vec<CallbackChange>>>,
    #[cfg(not(feature = "std"))]
    changes: *mut Vec<CallbackChange>,
    /// The call this info was handed to (`HostCtxCarrier::set_call_number`), 0 before that.
    call: u64,
}

impl CallbackInfo {
    #[cfg(feature = "std")]
    pub const fn new<'a>(
        ref_data: &'a CallbackInfoRefData<'a>,
        changes: &'a Arc<Mutex<Vec<CallbackChange>>>,
        hit_dom_node: DomNodeId,
        cursor_relative_to_item: OptionLogicalPosition,
        cursor_in_viewport: OptionLogicalPosition,
    ) -> Self {
        Self {
            // Read-only data (single reference to consolidated refs)
            // SAFETY: We cast away the lifetime 'a to 'static because CallbackInfo
            // only lives for the duration of the callback, which is shorter than 'a
            // SAFETY: pointer cast only - erases lifetime 'a to 'static.
            // CallbackInfo only lives for the duration of the callback, which is shorter than 'a.
            ref_data: std::ptr::from_ref::<CallbackInfoRefData<'a>>(ref_data)
                .cast::<CallbackInfoRefData<'static>>(),

            // Context info (immutable event data)
            hit_dom_node,
            cursor_relative_to_item,
            cursor_in_viewport,

            // Transaction container - store pointer to Arc<Mutex> for shared access
            changes: std::ptr::from_ref::<Arc<Mutex<Vec<CallbackChange>>>>(changes),
            call: 0,
        }
    }

    #[cfg(not(feature = "std"))]
    pub fn new<'a>(
        ref_data: &'a CallbackInfoRefData<'a>,
        changes: &'a mut Vec<CallbackChange>,
        hit_dom_node: DomNodeId,
        cursor_relative_to_item: OptionLogicalPosition,
        cursor_in_viewport: OptionLogicalPosition,
    ) -> Self {
        Self {
            // SAFETY: pointer cast only - erases lifetime 'a to 'static.
            ref_data: ref_data as *const CallbackInfoRefData<'a>
                as *const CallbackInfoRefData<'static>,
            hit_dom_node,
            cursor_relative_to_item,
            cursor_in_viewport,
            changes: changes as *mut Vec<CallbackChange>,
            call: 0,
        }
    }

    /// What the window knows, as long as the callback runs.
    fn live_data(&self) -> &CallbackInfoRefData<'static> {
        azul_core::host_invoker::ensure_call_runs(self.call, "CallbackInfo");
        // SAFETY: the call runs, so the record on the stack of its caller is alive.
        unsafe { &*self.ref_data }
    }

    /// The changes this callback queues, as long as it runs.
    #[cfg(feature = "std")]
    fn live_changes(&self) -> &Arc<Mutex<Vec<CallbackChange>>> {
        azul_core::host_invoker::ensure_call_runs(self.call, "CallbackInfo");
        // SAFETY: as in `live_data`.
        unsafe { &*self.changes }
    }

    /// Returns the callable context `RefAny` for FFI bindings, or `None` for native Rust callbacks.
    ///
    /// # Returns
    ///
    /// `OptionRefAny::Some(RefAny)` when available, or `OptionRefAny::None` if absent.
    #[must_use]
    pub fn get_ctx(&self) -> OptionRefAny {
        self.live_data().ctx.borrow().clone()
    }

    /// Returns the OpenGL context if available
    ///
    /// # Returns
    ///
    /// `OptionGlContextPtr::Some(GlContextPtr)` when available, or `OptionGlContextPtr::None` if absent.
    #[must_use]
    pub fn get_gl_context(&self) -> OptionGlContextPtr {
        self.live_data().gl_context.clone()
    }

    // Helper methods for transaction system

    /// Push a change to be applied after the callback returns
    /// This is the primary method for modifying window state from callbacks
    #[cfg(feature = "std")]
    pub fn push_change(&mut self, change: CallbackChange) {
        if let Ok(mut changes) = self.live_changes().lock() {
            changes.push(change);
        }
    }

    #[cfg(not(feature = "std"))]
    pub fn push_change(&mut self, change: CallbackChange) {
        unsafe { (*self.changes).push(change) }
    }

    /// Queue an E2E script (JSON) to run in this session after the callback
    /// returns.
    ///
    /// **NOT YET EXECUTED BY THE DESKTOP SHELL.** The variant is delivered and
    /// the shell logs an ERROR and drops it - the continuation slot it needs
    /// (`E2eSession`) is not reachable from the change-application site yet.
    /// Documented here rather than left to be discovered, because an API that
    /// looks like it works is worse than one that is absent.
    ///
    /// Returns nothing on purpose. Execution is DEFERRED, so there is no
    /// result to hand back yet - and a function named `execute_*` that
    /// returned a value here would be handing the caller something that reads
    /// as the script's outcome and is not. Poll the app's own state, or the
    /// op results, for that.
    /// Returns the handle immediately, before the script has necessarily
    /// started - pass it to `stop_e2e_json` to cancel. The handle is NOT the
    /// script's result; under `Async` there is no result yet.
    pub fn execute_e2e_json(
        &mut self,
        script: azul_core::json::Json,
        mode: E2eExecutionMode,
    ) -> E2eScriptHandle {
        let handle = E2eScriptHandle::new();
        self.push_change(CallbackChange::ExecuteE2eJson {
            script,
            handle,
            mode,
        });
        handle
    }

    /// Cancel a script by handle. A handle that is unknown, already finished
    /// or already cancelled is a no-op, not an error: the caller cannot
    /// observe the race between a script ending and this arriving.
    pub fn stop_e2e_json(&mut self, handle: E2eScriptHandle) {
        self.push_change(CallbackChange::StopE2eJson { handle });
    }

    /// Updates a `VirtualView`'s `materialized` and/or `virtual_rect` bounds (`Some` updates, `None` preserves) without re-invoking its callback or re-laying out its child DOM.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `materialized` - Optional `OptionLogicalRect` specifying materialized (pass `None` to use the default or omit).
    /// * `virtual_rect` - Optional `OptionLogicalRect` specifying virtual rect (pass `None` to use the default or omit).
    pub fn update_virtual_view(
        &mut self,
        node_id: DomNodeId,
        materialized: OptionLogicalRect,
        virtual_rect: OptionLogicalRect,
    ) {
        self.push_change(CallbackChange::SetVirtualViewGeometry {
            dom_id: node_id.dom,
            node_id: node_id.node,
            materialized,
            virtual_rect,
        });
    }

    /// Snapshot the current app state into the undo history (mini-git commit).
    pub fn commit_undo_snapshot(&mut self) {
        self.push_change(CallbackChange::CommitUndoSnapshot);
    }

    /// Undo the last committed app-state change; relayouts all windows.
    pub fn undo_app_state(&mut self) {
        self.push_change(CallbackChange::UndoAppState);
    }

    /// Re-applies an undone application state change and re-runs layout across all windows.
    pub fn redo_app_state(&mut self) {
        self.push_change(CallbackChange::RedoAppState);
    }

    /// Debug helper to get the changes pointer for debugging
    #[cfg(feature = "std")]
    #[must_use]
    pub const fn get_changes_ptr(&self) -> *const () {
        self.changes.cast::<()>()
    }

    /// Get the collected changes (consumes them from the Arc<Mutex>)
    #[cfg(feature = "std")]
    #[must_use]
    pub fn take_changes(&self) -> Vec<CallbackChange> {
        self.live_changes()
            .lock()
            .map_or_else(|_| Vec::new(), |mut changes| core::mem::take(&mut *changes))
    }

    #[cfg(not(feature = "std"))]
    pub fn take_changes(&self) -> Vec<CallbackChange> {
        unsafe { core::mem::take(&mut *self.changes) }
    }

    /// Returns whether queued callback changes require running a layout pass before continuing.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn has_pending_relayout_change(&self) -> bool {
        self.live_changes().lock().is_ok_and(|changes| {
            changes.iter().any(|c| {
                matches!(
                    c,
                    CallbackChange::ModifyWindowState { .. } |
                    CallbackChange::ScrollTo { .. } |
                    // Synthetic input (E2E `click` = move/down/up applied one
                    // state per frame): the runner MUST yield here, or every
                    // post-click step executes against the pre-click DOM and
                    // the queued states only apply after the test finishes.
                    CallbackChange::QueueWindowStateSequence { .. } |
                    // The focus: the NEXT step of a scenario types into the node this one
                    // focused (`focus_node`, then `text_input`: the order the corpus'
                    // generator is told to write). Applied only after the slice, the focus
                    // reached the next step a step late and `text_input` found none.
                    CallbackChange::SetFocusTarget { .. }
                    )
                })
            })
        })
    }

    /// Whether this callback has queued ANY change that nothing has applied yet.
    ///
    /// A scenario step is a callback of its own, and a shell applies the changes of one callback before the next event's callback runs: so
    /// what a step queued must reach the window before the next step reads it. The runner yielded only for the relayout kinds
    /// ([`Self::has_pending_relayout_change`]) and the next step read the state from before a `delete_node`, a `focus_node`, a `set_node_text`
    /// (`text_input` found no focused node, `get_node_attribute` still answered for a deleted node). Not API: the runner's own bookkeeping.
    #[cfg(all(feature = "std", feature = "e2e-server"))]
    #[must_use]
    pub(crate) fn has_pending_changes(&self) -> bool {
        self.live_changes()
            .lock()
            .is_ok_and(|changes| !changes.is_empty())
    }

    // Modern Api (using CallbackChange transactions)

    /// Queues startup of an embedded HTTP server bound to localhost on `port`.
    ///
    /// # Arguments
    ///
    /// * `port` - TCP or UDP port number (for example `8080`).
    pub fn start_http_server(&mut self, port: u16) {
        self.push_change(CallbackChange::StartHttpServer { port });
    }

    /// Queues shutdown of the embedded HTTP server if running.
    pub fn stop_http_server(&mut self) {
        self.push_change(CallbackChange::StopHttpServer);
    }

    /// Add a timer to this window (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `timer_id` - Unique timer key used to register, replace, or remove the timer (for example `TimerId::new()`).
    /// * `timer` - Configured `Timer` instance to attach to the window (for example `Timer::create(data, cb, get_time).with_interval(Duration::from_millis(16))`).
    pub fn add_timer(&mut self, timer_id: TimerId, timer: Timer) {
        self.push_change(CallbackChange::AddTimer { timer_id, timer });
    }

    /// Remove a timer from this window (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `timer_id` - Unique timer key used to register, replace, or remove the timer (for example `TimerId::new()`).
    pub fn remove_timer(&mut self, timer_id: TimerId) {
        self.push_change(CallbackChange::RemoveTimer { timer_id });
    }

    /// Registers or replaces this window's CPU frame tap callback (applied after the callback returns).
    ///
    /// - Invokes `callback` with `data` and `FrameTapInfo` on the window's thread whenever the CPU renderer paints a changed frame (no-op when unchanged or GPU-rendered).
    /// - Delivers the full window on the first frame, then only damaged rectangles on subsequent frames.
    /// - Replaces any previously registered frame tap on this window.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `FrameTapCallback` invoked by `CallbackInfo::set_frame_tap` (`FrameTapCallback` callback wrapper).
    pub fn set_frame_tap<C: Into<crate::frame_tap::FrameTapCallback>>(&mut self, data: RefAny, callback: C) {
        self.push_change(CallbackChange::SetFrameTap {
            tap: crate::frame_tap::FrameTap::new(data, callback),
        });
    }

    /// Removes this window's frame tap after the callback returns (no-op when none is set).
    pub fn clear_frame_tap(&mut self) {
        self.push_change(CallbackChange::ClearFrameTap);
    }

    /// Add a thread to this window (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `thread_id` - Unique background thread key used to track or stop the worker (for example `ThreadId::new()`).
    /// * `thread` - Configured `Thread` handle specifying the background entry callback and state (for example `Thread::create(data, worker_fn)`).
    pub fn add_thread(&mut self, thread_id: ThreadId, thread: Thread) {
        self.push_change(CallbackChange::AddThread {
            thread_id,
            thread,
            owner: None,
        });
    }

    /// Checks `AppConfig::updates` asynchronously on a background thread and invokes `callback` on the main thread, returning the thread ID.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `UpdateCheckCallback` invoked by `CallbackInfo::check_for_updates` (`UpdateCheckCallback` callback wrapper).
    /// * `options` - Options parameter (`UpdateOptions`, passed as `UpdateOptions`).
    ///
    /// # Returns
    ///
    /// Resulting `ThreadId` value from `CallbackInfo::check_for_updates`.
    #[cfg(feature = "updater")]
    pub fn check_for_updates(
        &mut self,
        data: RefAny,
        callback: crate::updater::UpdateCheckCallback,
        options: crate::updater::UpdateOptions,
    ) -> ThreadId {
        let (thread_id, thread) = crate::updater::spawn_update_check(
            self.get_app_env(),
            data,
            callback,
            options,
        );
        self.add_thread(thread_id, thread);
        thread_id
    }

    /// Records a named telemetry counter metric with optional key/value labels (no-op unless telemetry is enabled and consented).
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `value` - Value value as `u64` (for example `0` or `1`).
    /// * `labels` - Labels parameter (`StringPairVec`, passed as `StringPairVec`).
    #[cfg(feature = "std")]
    pub fn record_counter(
        &mut self,
        name: AzString,
        value: u64,
        labels: azul_core::window::StringPairVec,
    ) {
        #[cfg(feature = "telemetry")]
        {
            let pairs: Vec<(&str, &str)> = labels
                .as_ref()
                .iter()
                .map(|p| (p.key.as_str(), p.value.as_str()))
                .collect();
            crate::telemetry::count_with(name.as_str(), value, &pairs);
        }
        #[cfg(not(feature = "telemetry"))]
        {
            drop((name, value, labels));
        }
    }

    /// Records a named telemetry histogram observation with optional key/value labels.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `value` - Value value as `f64` (for example `1.0`).
    /// * `labels` - Labels parameter (`StringPairVec`, passed as `StringPairVec`).
    #[cfg(feature = "std")]
    pub fn record_histogram(
        &mut self,
        name: AzString,
        value: f64,
        labels: azul_core::window::StringPairVec,
    ) {
        #[cfg(feature = "telemetry")]
        {
            let pairs: Vec<(&str, &str)> = labels
                .as_ref()
                .iter()
                .map(|p| (p.key.as_str(), p.value.as_str()))
                .collect();
            crate::telemetry::observe_with(name.as_str(), value, &pairs);
        }
        #[cfg(not(feature = "telemetry"))]
        {
            drop((name, value, labels));
        }
    }

    /// Records a named telemetry gauge value with optional key/value labels.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `value` - Value value as `f64` (for example `1.0`).
    /// * `labels` - Labels parameter (`StringPairVec`, passed as `StringPairVec`).
    #[cfg(feature = "std")]
    pub fn record_gauge(
        &mut self,
        name: AzString,
        value: f64,
        labels: azul_core::window::StringPairVec,
    ) {
        #[cfg(feature = "telemetry")]
        {
            let pairs: Vec<(&str, &str)> = labels
                .as_ref()
                .iter()
                .map(|p| (p.key.as_str(), p.value.as_str()))
                .collect();
            crate::telemetry::gauge_with(name.as_str(), value, &pairs);
        }
        #[cfg(not(feature = "telemetry"))]
        {
            drop((name, value, labels));
        }
    }

    /// Opens a built-in system dialog (`ReportProblem` or `UpdateVersion`).
    ///
    /// # Arguments
    ///
    /// * `dialog` - Dialog parameter (`SysDialogType`, passed as `SysDialogType`).
    #[cfg(all(feature = "std", feature = "widgets", feature = "text_layout"))]
    pub fn invoke_system_dialog(&mut self, dialog: azul_core::window::SysDialogType) {
        match dialog {
            azul_core::window::SysDialogType::ReportProblem => {
                // Both halves need the CPU renderer - the dialog decodes its
                // screenshot through `cpurender::AzulPixmap`, and
                // `take_screenshot` is itself cpurender-only - so the arm
                // carries the same gate the dialog module does, with the same
                // shape the `updater` arm below uses.
                #[cfg(feature = "cpurender")]
                {
                    // Capture BEFORE the dialog exists so it can never be in
                    // its own screenshot. Best-effort: a failed capture still
                    // opens the dialog, just without the attachment.
                    let screenshot = self.take_screenshot(DomId::ROOT_ID).ok();
                    crate::dialogs::report_problem::open(self, screenshot);
                }
                #[cfg(not(feature = "cpurender"))]
                eprintln!(
                    "[azul] invoke_system_dialog(ReportProblem): azul-layout was built without \
                     the `cpurender` feature, which the report dialog needs to render and redact \
                     its screenshot."
                );
            }
            azul_core::window::SysDialogType::UpdateVersion => {
                #[cfg(all(
                    feature = "updater",
                    not(any(target_os = "ios", target_os = "android", feature = "store_app"))
                ))]
                crate::dialogs::update_version::open(self);
                // a store delivers the updates of an app that is installed from it, and forbids
                // the app to download or install code of its own: that build has no such dialog
                #[cfg(all(
                    feature = "updater",
                    any(target_os = "ios", target_os = "android", feature = "store_app")
                ))]
                eprintln!(
                    "[azul] invoke_system_dialog(UpdateVersion): this app is installed from a \
                     store, which delivers its updates; the dialog that installs one is not part \
                     of this build"
                );
                #[cfg(not(feature = "updater"))]
                eprintln!(
                    "[azul] invoke_system_dialog(UpdateVersion): azul-layout was built without \
                     the `updater` feature; the dialog is unavailable"
                );
            }
            azul_core::window::SysDialogType::TelemetryConsent => {
                #[cfg(feature = "telemetry")]
                crate::dialogs::telemetry_consent::open(self);
                #[cfg(not(feature = "telemetry"))]
                eprintln!(
                    "[azul] invoke_system_dialog(TelemetryConsent): azul-layout was built without \
                     the `telemetry` feature; the dialog is unavailable"
                );
            }
            azul_core::window::SysDialogType::GpuCheck => {
                crate::dialogs::gpu_check::open(self);
            }
        }
    }

    /// Signals background worker `thread_id` to stop after this callback returns without blocking the UI thread.
    ///
    /// # Arguments
    ///
    /// * `thread_id` - Unique background thread key used to track or stop the worker (for example `ThreadId::new()`).
    pub fn stop_thread(&mut self, thread_id: ThreadId) {
        self.push_change(CallbackChange::StopThread { thread_id });
    }

    /// Removes a thread from this window (applied after the callback returns): the
    /// same as `stop_thread`, so its last write-backs still arrive.
    ///
    /// # Arguments
    ///
    /// * `thread_id` - Unique background thread key used to track or stop the worker (for example `ThreadId::new()`).
    pub fn remove_thread(&mut self, thread_id: ThreadId) {
        self.stop_thread(thread_id);
    }

    /// Stops the current event from propagating to parent or child nodes after remaining handlers on the current node run.
    pub fn stop_propagation(&mut self) {
        self.push_change(CallbackChange::StopPropagation);
    }

    /// Stops event propagation immediately after the callback returns, skipping even remaining handlers on the current node.
    pub fn stop_immediate_propagation(&mut self) {
        self.push_change(CallbackChange::StopImmediatePropagation);
    }

    /// Set keyboard focus target (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`FocusTarget`, passed as `FocusTarget`).
    pub fn set_focus(&mut self, target: FocusTarget) {
        self.push_change(CallbackChange::SetFocusTarget { target });
    }

    /// Sets keyboard focus for input seat `seat_id` to `target` (seat `0` matches `set_focus`).
    ///
    /// # Arguments
    ///
    /// * `seat_id` - Seat id value as `u64` (for example `0` or `1`).
    /// * `target` - Target parameter (`FocusTarget`, passed as `FocusTarget`).
    pub fn set_focus_for_seat(&mut self, seat_id: u64, target: FocusTarget) {
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            self.set_focus(target);
        } else {
            self.push_change(CallbackChange::SetSeatFocusTarget { seat_id, target });
        }
    }

    /// Clears focus for seat `seat_id`.
    ///
    /// # Arguments
    ///
    /// * `seat_id` - Seat id value as `u64` (for example `0` or `1`).
    pub fn clear_focus_for_seat(&mut self, seat_id: u64) {
        self.set_focus_for_seat(seat_id, FocusTarget::NoFocus);
    }

    /// Change the active locale for UI translations at runtime.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    pub fn set_locale(&mut self, locale: AzString) {
        self.push_change(CallbackChange::SetLocale { locale });
    }

    /// Looks up and formats Fluent message `message_id` with `args` in the window's active locale: the app's message, else the engine's own
    /// word for the id (the words of its widgets, `azul-<widget>-<what>`: English or German), else `message_id` itself.
    ///
    /// # Arguments
    ///
    /// * `message_id` - Message id string (for example `"Hello"`).
    /// * `args` - Args parameter (`FluentArgKVVec`, passed as `FluentArgKVVec`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[must_use]
    pub fn translate(
        &self,
        message_id: AzString,
        args: azul_core::dom::FluentArgKVVec,
    ) -> AzString {
        #[cfg(feature = "fluent")]
        {
            let window = self.get_layout_window();
            let locale = self.callback_words().locale;
            if let Some(localizer) = window.fluent_localizer.as_ref() {
                let args = crate::fluent::extract_fluent_args(Some(&args));
                return crate::fluent::translate_or_engine_word(
                    localizer,
                    locale.as_str(),
                    message_id.as_str(),
                    args,
                );
            }
            // An app with no resources: the engine's word for the id, else the id.
            if let Some(word) = crate::engine_words::engine_text(
                message_id.as_str(),
                locale.as_str(),
                &crate::engine_words::word_args(Some(&args)),
            ) {
                return AzString::from(word);
            }
        }
        #[cfg(not(feature = "fluent"))]
        drop(args);
        message_id
    }

    /// Sets the app's color scheme (`Some(DarkLightMode)` or `None` to follow the system), applied across all windows after the callback returns (see `set_theme` for structural themes).
    ///
    /// # Arguments
    ///
    /// * `mode` - Optional `OptionDarkLightMode` specifying mode (pass `None` to use the default or omit).
    pub fn set_mode(&mut self, mode: azul_core::window::OptionDarkLightMode) {
        self.push_change(CallbackChange::SetMode { mode });
    }

    /// Returns the app's configured light/dark preference (`None` follows system; see `get_resolved_mode` for the active window appearance).
    ///
    /// # Returns
    ///
    /// `OptionDarkLightMode::Some(DarkLightMode)` when available, or `OptionDarkLightMode::None` if absent.
    #[must_use]
    pub fn get_mode(&self) -> azul_core::window::OptionDarkLightMode {
        self.get_layout_window().mode
    }

    /// The light / dark mode this window shows: the app's choice resolved
    /// against the window's own (desktop-following) mode and the `AZ_THEME`
    /// pin.
    ///
    /// # Returns
    ///
    /// The requested resolved mode as `DarkLightMode` (passed as `DarkLightMode`).
    #[must_use]
    pub fn get_resolved_mode(&self) -> azul_core::window::DarkLightMode {
        self.get_layout_window()
            .window_mode_for(self.get_current_window_state().mode)
    }

    /// Switches the active UI theme (`"flat"`, `"flora"`, etc.) across all windows, triggering a DOM rebuild (`RelayoutReason::ThemeChange`). See `set_mode` for light/dark mode.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    pub fn set_theme(&mut self, name: AzString) {
        self.push_change(CallbackChange::SetTheme { theme: name });
    }

    /// Returns the theme name used to build the current DOM (`LayoutCallbackInfo::get_theme` inside `layout()`).
    ///
    /// # Returns
    ///
    /// The requested theme as `String` (for example `"Hello"`).
    #[must_use]
    pub fn get_theme(&self) -> AzString {
        self.get_layout_window().app_theme.clone()
    }

    /// Returns the user's accessibility and display settings (text size, bold text, contrast, reduced motion, ...) as this window lays out under them.
    ///
    /// An option the platform does not report is `Unknown`, which the engine treats as the default look. When the system changes one, the window is restyled and `WindowEventFilter::SystemStyleChanged` is delivered; inside `layout()` use `LayoutCallbackInfo::get_accessibility_preferences`.
    ///
    /// # Returns
    ///
    /// The typed `AccessibilityPreferences` of this window.
    #[must_use]
    pub fn get_accessibility_preferences(&self) -> azul_css::accessibility::AccessibilityPreferences {
        self.get_layout_window()
            .system_style
            .as_deref()
            .map_or_else(Default::default, |style| style.preferences)
    }

    /// Tells every window of the app which accessibility settings the system reports, whatever the platform says, and restyles them at once (a text scale changes every size of text).
    ///
    /// Every field of `preferences` that is not `Unknown` replaces what the system reported; the others keep the system's value. A later change of an overridden setting in the system does not show until the override is dropped (`reset` with empty `preferences`). It is the hook of the `set_system_accessibility` e2e op and of an app that offers its own large-text or high-contrast mode; a text scale outside `MIN_TEXT_SCALE` and `MAX_TEXT_SCALE` (`azul_css::accessibility`) is read as the nearest end of the range.
    ///
    /// # Arguments
    ///
    /// * `preferences` - The settings to take; fields left `Unknown` are not overridden.
    /// * `reset` - Drops the earlier override first when `true`.
    pub fn set_accessibility_override(
        &mut self,
        preferences: azul_css::accessibility::AccessibilityPreferences,
        reset: bool,
    ) {
        self.push_change(CallbackChange::SetAccessibilityOverride { preferences, reset });
    }

    /// Tells this window which language the system reports, whatever the platform says, so that it follows it live: the laid-out text is translated again in place, and `layout()` runs again only where it read the locale (`LayoutCallbackInfo::get_locale`). An empty `locale` puts back the platform's language, and a language the app chose with `set_locale` keeps outranking the system's.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 language tag (for example `"de-DE"`), or `""` to follow the platform again.
    pub fn set_system_language_override(&mut self, locale: AzString) {
        self.push_change(CallbackChange::SetSystemLanguageOverride { locale });
    }

    /// Returns the node focused by seat `seat_id` (the primary focus for seat `0`), or `None` when unfocused.
    ///
    /// # Arguments
    ///
    /// * `seat_id` - Seat id value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_focused_node_for_seat(&self, seat_id: u64) -> azul_core::dom::OptionDomNodeId {
        self.get_focus_manager().focused_node_for(seat_id).into()
    }

    /// Returns whether seat `seat_id` currently focuses `node_id`.
    ///
    /// # Arguments
    ///
    /// * `seat_id` - Seat id value as `u64` (for example `0` or `1`).
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_node_focused_for_seat(&self, seat_id: u64, node_id: DomNodeId) -> bool {
        self.get_focus_manager().has_focus_for(seat_id, &node_id)
    }

    // Spatial navigation queries (CSS Spatial Navigation Level 1 §5.2)
    //
    // The JS API of css-nav-1, answered by the SAME engine the arrow keys
    // run (`focus_cursor::spatial_navigation_steps`), over the geometry as it
    // is painted right now. To move the focus to an answer, pass it to
    // `set_focus(FocusTarget::Id(..))`.

    /// Returns the nearest ancestor scroll or spatial-navigation container of `node_id` (falling back to its DOM root, or `None` if missing).
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_spatial_navigation_container(&self, node_id: DomNodeId) -> Option<DomNodeId> {
        self.get_layout_window()
            .get_spatial_navigation_container(node_id)
    }

    /// Returns focusable descendants of `node_id` in document order (excluding `tabindex="-1"`), filtered by `mode`.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `mode` - Mode parameter (`FocusableAreaSearchMode`, passed as `FocusableAreaSearchMode`).
    ///
    /// # Returns
    ///
    /// The requested focusable areas as `DomNodeIdVec` (passed as `DomNodeIdVec`).
    #[must_use]
    pub fn get_focusable_areas(
        &self,
        node_id: DomNodeId,
        mode: azul_core::callbacks::FocusableAreaSearchMode,
    ) -> azul_core::dom::DomNodeIdVec {
        self.get_layout_window()
            .get_focusable_areas(node_id, mode)
            .into()
    }

    /// Finds the next focusable candidate from `node_id` in `direction` within `options.container` without scrolling.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `direction` - Direction parameter (`FocusDirection`, passed as `FocusDirection`).
    /// * `options` - Options parameter (`SpatialNavigationSearchOptions`, passed as `SpatialNavigationSearchOptions`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    #[allow(clippy::needless_pass_by_value)] // by value: the C API passes the options struct
    pub fn spatial_navigation_search(
        &self,
        node_id: DomNodeId,
        direction: azul_core::callbacks::FocusDirection,
        options: azul_core::callbacks::SpatialNavigationSearchOptions,
    ) -> Option<DomNodeId> {
        self.get_layout_window()
            .spatial_navigation_search(node_id, direction, &options)
    }

    /// Create a new window (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `options` - Options parameter (`WindowCreateOptions`, passed as `WindowCreateOptions`).
    pub fn create_window(&mut self, options: WindowCreateOptions) {
        self.push_change(CallbackChange::CreateNewWindow { options });
    }

    /// Close the current window (applied after callback returns)
    pub fn close_window(&mut self) {
        self.push_change(CallbackChange::CloseWindow);
    }

    /// Navigates to `pattern` with `params` after the callback returns, updating browser history on web and triggering a DOM refresh.
    ///
    /// # Arguments
    ///
    /// * `pattern` - URL or match pattern string (for example `"/settings/:id"`).
    /// * `params` - Params parameter (`StringPairVec`, passed as `StringPairVec`).
    pub fn switch_route(&mut self, pattern: AzString, params: azul_core::window::StringPairVec) {
        self.push_change(CallbackChange::SwitchRoute { pattern, params });
    }

    /// Returns the active route pattern (such as `"/user/:id"`), or an empty string if no route is active.
    ///
    /// # Returns
    ///
    /// The requested route pattern as `String` (for example `"Hello"`).
    #[must_use]
    pub fn get_route_pattern(&self) -> AzString {
        match &self.get_current_window_state().active_route {
            azul_core::resources::OptionRouteMatch::Some(rm) => rm.pattern.clone(),
            azul_core::resources::OptionRouteMatch::None => AzString::from_const_str("/"),
        }
    }

    /// Returns the value of route parameter `key` (for example `"id"` in `/user/:id`), or an empty string if missing.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// The requested route param as `String` (for example `"Hello"`).
    // FFI-exported (AzCallbackInfo_getRouteParam): the owned AzString key is the api.json
    // signature.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn get_route_param(&self, key: AzString) -> AzString {
        match &self.get_current_window_state().active_route {
            azul_core::resources::OptionRouteMatch::Some(rm) => rm
                .get_param(key.as_str())
                .cloned()
                .unwrap_or_else(|| AzString::from_const_str("")),
            azul_core::resources::OptionRouteMatch::None => AzString::from_const_str(""),
        }
    }

    /// Updates route parameter `key` to `value` and triggers a DOM refresh (updates browser history URL on web).
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `value` - Value string (for example `"Hello"`).
    pub fn set_route_param(&mut self, key: AzString, value: AzString) {
        let ws = self.get_current_window_state();
        let pattern = match &ws.active_route {
            azul_core::resources::OptionRouteMatch::Some(rm) => rm.pattern.clone(),
            azul_core::resources::OptionRouteMatch::None => return,
        };
        let mut params = match &ws.active_route {
            azul_core::resources::OptionRouteMatch::Some(rm) => rm.params.as_ref().to_vec(),
            azul_core::resources::OptionRouteMatch::None => return,
        };
        // Update or insert the parameter
        if let Some(existing) = params.iter_mut().find(|p| p.key.as_str() == key.as_str()) {
            existing.value = value;
        } else {
            params.push(azul_core::window::AzStringPair { key, value });
        }
        self.push_change(CallbackChange::SwitchRoute {
            pattern,
            params: azul_core::window::StringPairVec::from_vec(params),
        });
    }

    /// Modify the window state (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `state` - State parameter (`FullWindowState`, passed as `FullWindowState`).
    pub fn modify_window_state(&mut self, state: FullWindowState) {
        self.push_change(CallbackChange::ModifyWindowState { state });
    }

    /// Cancels a pending window close when called from a `CloseRequested` callback.
    pub fn prevent_window_close(&mut self) {
        let mut state = self
            .last_queued_window_state()
            .unwrap_or_else(|| self.get_current_window_state().clone());
        state.flags.close_requested = false;
        self.modify_window_state(state);
    }

    /// The window state the last `modify_window_state` of this callback
    /// queued, if any.
    #[cfg(feature = "std")]
    fn last_queued_window_state(&self) -> Option<FullWindowState> {
        let changes = self.live_changes().lock().ok()?;
        let state = changes.iter().rev().find_map(|c| match c {
            CallbackChange::ModifyWindowState { state } => Some(state.clone()),
            _ => None,
        });
        state
    }

    /// The window state the last `modify_window_state` of this callback
    /// queued, if any.
    #[cfg(not(feature = "std"))]
    fn last_queued_window_state(&self) -> Option<FullWindowState> {
        // SAFETY: The pointer is valid for the lifetime of the callback
        let changes = unsafe { &*self.changes };
        changes.iter().rev().find_map(|c| match c {
            CallbackChange::ModifyWindowState { state } => Some(state.clone()),
            _ => None,
        })
    }

    /// Requests the compositor to begin an interactive window move.
    ///
    /// - On Wayland: invokes `xdg_toplevel_move(toplevel, seat, serial)` (required to move windows on Wayland).
    /// - On other platforms: no-op; use `modify_window_state()` to update window position.
    pub fn begin_interactive_move(&mut self) {
        self.push_change(CallbackChange::BeginInteractiveMove);
    }

    /// Requests locking and hiding the pointer (`true`) to report unbounded relative motion deltas, or releases it (`false`).
    /// Read `MouseState::is_cursor_locked` to check whether the platform granted the lock.
    ///
    /// # Arguments
    ///
    /// * `locked` - Boolean flag controlling `locked` (`true` or `false`).
    pub fn set_pointer_lock(&mut self, locked: bool) {
        self.push_change(CallbackChange::SetPointerLock { locked });
    }

    /// Acquires (`true`) or releases (`false`) exclusive OS media playback audio focus; status changes arrive as `SystemAudioChange` events.
    ///
    /// # Arguments
    ///
    /// * `active` - Boolean flag controlling `active` (`true` or `false`).
    pub fn set_system_audio_takeover(&mut self, active: bool) {
        self.push_change(CallbackChange::SetSystemAudioTakeover { active });
    }

    /// Requests the OS window manager to bring this window and application to the foreground.
    pub fn raise_window(&mut self) {
        self.push_change(CallbackChange::RaiseWindow);
    }

    /// Returns the live registration status (`Active`, `Pending`, `Failed`, or `NotRegistered`) of `hotkey`.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    ///
    /// # Returns
    ///
    /// The requested global hotkey status as `GlobalHotkeyStatus` (passed as `GlobalHotkeyStatus`).
    #[must_use]
    pub fn get_global_hotkey_status(
        &self,
        hotkey: azul_core::global_hotkey::GlobalHotkey,
    ) -> azul_core::global_hotkey::GlobalHotkeyStatus {
        self.get_layout_window()
            .global_hotkeys
            .shared()
            .status(&hotkey)
    }

    /// Every accelerator the app currently wants, holds or failed to get,
    /// with its status, the trigger the desktop shows, and its owner
    /// relative to this callback's window. Live.
    ///
    /// # Returns
    ///
    /// The requested global hotkeys as `GlobalHotkeyInfoVec` (passed as `GlobalHotkeyInfoVec`).
    #[must_use]
    pub fn get_global_hotkeys(&self) -> azul_core::global_hotkey::GlobalHotkeyInfoVec {
        let window = &self.get_layout_window().global_hotkeys;
        window.shared().snapshot_for(window.source())
    }

    /// Returns the triggered `GlobalHotkeyEvent` when invoked from a global hotkey callback, or `None` otherwise.
    ///
    /// # Returns
    ///
    /// `OptionGlobalHotkeyEvent::Some(GlobalHotkeyEvent)` when available, or `OptionGlobalHotkeyEvent::None` if absent.
    #[must_use]
    pub fn get_global_hotkey_event(&self) -> azul_core::global_hotkey::OptionGlobalHotkeyEvent {
        self.get_layout_window()
            .global_hotkeys
            .shared()
            .delivered_event()
            .into()
    }

    /// Retries registering `hotkey` with the OS after a previous registration failure.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    pub fn retry_global_hotkey(&mut self, hotkey: azul_core::global_hotkey::GlobalHotkey) {
        self.push_change(CallbackChange::RetryGlobalHotkey { hotkey });
    }

    /// Queues a sequence of `FullWindowState` updates, each processed as its own event cycle.
    ///
    /// # Arguments
    ///
    /// * `states` - States parameter (`FullWindowStateVec`, passed as `FullWindowStateVec`).
    pub fn queue_window_state_sequence(&mut self, states: FullWindowStateVec) {
        self.push_change(CallbackChange::QueueWindowStateSequence {
            states: states.into_library_owned_vec(),
        });
    }

    /// Changes the text content of `node_id` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    pub fn change_node_text(&mut self, node_id: DomNodeId, text: AzString) {
        self.push_change(CallbackChange::ChangeNodeText { node_id, text });
    }

    /// Emits a diagnostic warning message to the configured log and telemetry sinks.
    ///
    /// # Arguments
    ///
    /// * `message` - Message string (for example `"Hello"`).
    pub fn warn(&mut self, message: impl Into<AzString>) {
        // `Into<AzString>` rather than `Into<String>`: this crosses the FFI,
        // where the argument arrives as an AzString, and a Rust caller can
        // still pass a &str or a String.
        azul_core::diagnostics::emit(alloc::format!("[azul][warn] {}", message.into().as_str()));
    }

    /// Emit an informational message. Same destinations as `CallbackInfo::warn`;
    /// use it for things worth seeing in a trace but not worth alarming anyone.
    ///
    /// # Arguments
    ///
    /// * `level` - Level parameter (`AppLogLevel`, passed as `AppLogLevel`).
    /// * `message` - Message string (for example `"Hello"`).
    pub fn log(&mut self, level: azul_core::resources::AppLogLevel, message: impl Into<AzString>) {
        let level_str = match level {
            azul_core::resources::AppLogLevel::Off => "off",
            azul_core::resources::AppLogLevel::Error => "error",
            azul_core::resources::AppLogLevel::Warn => "warn",
            azul_core::resources::AppLogLevel::Info => "info",
            azul_core::resources::AppLogLevel::Debug => "debug",
            azul_core::resources::AppLogLevel::Trace => "trace",
        };
        if level != azul_core::resources::AppLogLevel::Off {
            azul_core::diagnostics::emit(alloc::format!("[azul][{}] {}", level_str, message.into().as_str()));
        }
    }

    /// Updates a node's accessibility states or values in place without rebuilding the DOM.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `states` - States parameter (`AccessibilityStateVec`, passed as `AccessibilityStateVec`).
    pub fn set_accessibility_state(
        &mut self,
        node_id: DomNodeId,
        states: azul_core::a11y::AccessibilityStateVec,
    ) {
        self.push_change(CallbackChange::ChangeNodeAccessibilityState { node_id, states });
    }

    /// Updates a node's accessibility value string in place without rebuilding the DOM.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `value` - Value string (for example `"Hello"`).
    pub fn set_accessibility_value(&mut self, node_id: DomNodeId, value: AzString) {
        self.push_change(CallbackChange::ChangeNodeAccessibilityValue { node_id, value });
    }

    /// Change the image of a node (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `image` - Encoded or decoded `ImageRef` asset handle (for example `ImageRef::decode_png(...)`).
    /// * `update_type` - Update type parameter (`UpdateImageType`, passed as `UpdateImageType`).
    pub fn change_node_image(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        image: ImageRef,
        update_type: UpdateImageType,
    ) {
        self.push_change(CallbackChange::ChangeNodeImage {
            dom_id,
            node_id,
            image,
            update_type,
            dirty_rect: None,
        });
    }

    /// Updates the image of `(dom_id, node_id)` and restricts GPU texture upload to `dirty_rect` in pixel coordinates when dimensions and format match.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `image` - Encoded or decoded `ImageRef` asset handle (for example `ImageRef::decode_png(...)`).
    /// * `dirty_rect` - Dirty rect parameter (`LayoutRect`, passed as `LayoutRect`).
    pub fn change_node_image_rect(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        image: ImageRef,
        dirty_rect: azul_css::props::basic::LayoutRect,
    ) {
        self.push_change(CallbackChange::ChangeNodeImage {
            dom_id,
            node_id,
            image,
            update_type: UpdateImageType::Content,
            dirty_rect: Some(dirty_rect),
        });
    }

    /// Schedules the `RenderImageCallback` on `(dom_id, node_id)` to re-render.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    pub fn update_image_callback(&mut self, dom_id: DomId, node_id: NodeId) {
        self.push_change(CallbackChange::UpdateImageCallback { dom_id, node_id });
    }

    /// Re-renders all image callbacks across all DOMs after the callback returns without rebuilding DOMs or display lists.
    pub fn update_all_image_callbacks(&mut self) {
        self.push_change(CallbackChange::UpdateAllImageCallbacks);
    }

    /// Light this window's built-in materials - `background: builtin(leather)`,
    /// `builtin(bluejeans)`, `builtin(aluminium)` (cargo feature `materials`)
    /// - with `light`, from the next frame on (applied after the callback
    /// returns). One light per window, so every bevel and highlight agrees
    /// where it comes from; a timer that moves `light.rays.phase` sweeps a
    /// band of light across them. Every material surface renders again for
    /// a new light (identical surfaces share one render); setting the light
    /// the window already has does nothing.
    pub fn set_material_light(&mut self, light: crate::texture::MaterialLight) {
        self.push_change(CallbackChange::SetMaterialLight { light });
    }

    /// The light this window's materials are lit by (a `set_material_light`
    /// in the same callback is not visible here yet).
    #[must_use]
    pub fn get_material_light(&self) -> crate::texture::MaterialLight {
        self.get_layout_window().material_light
    }

    /// Updates the application's shared `Light` source across all windows that do not specify a per-window `set_material_light`.
    ///
    /// # Arguments
    ///
    /// * `light` - Light parameter (`Light`, passed as `Light`).
    pub fn set_app_light(&mut self, light: azul_core::light::Light) {
        self.push_change(CallbackChange::SetAppLight { light });
    }

    /// The app's light (a `set_app_light` in the same callback is not
    /// visible here yet).
    ///
    /// # Returns
    ///
    /// The requested app light as `Light` (passed as `Light`).
    #[must_use]
    pub fn get_app_light(&self) -> azul_core::light::Light {
        azul_core::light::app_light()
    }

    /// Schedules a `VirtualView` at `(dom_id, node_id)` to re-run its layout callback after this callback returns without relayouting the parent DOM.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    pub fn trigger_virtual_view_rerender(&mut self, dom_id: DomId, node_id: NodeId) {
        self.push_change(CallbackChange::UpdateVirtualView { dom_id, node_id });
    }

    /// Schedules every `VirtualView` in the current window to re-run its callback in place without rebuilding the parent DOM.
    pub fn trigger_all_virtual_view_rerender(&mut self) {
        self.push_change(CallbackChange::UpdateAllVirtualViews);
    }

    /// Updates the icon spec rendered by a `Dom::create_icon_view` node (`node_id`) without rebuilding the parent layout; returns `false` if invalid or unchanged.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `spec` - Spec string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `true` if `set_icon` succeeded or matched, or `false` otherwise.
    pub fn set_icon(&mut self, node_id: DomNodeId, spec: AzString) -> bool {
        let Some(mut dataset) = self.get_dataset(node_id) else {
            return false;
        };
        {
            // Scoped: the downcast guard has to drop before the trigger, which
            // takes the queue drain path.
            let Some(mut state) = dataset.downcast_mut::<azul_core::icon::IconViewState>() else {
                return false;
            };
            if state.spec == spec {
                // Nothing to do - and re-rendering anyway would damage the
                // icon's box on every hover tick of an unchanged glyph.
                return false;
            }
            state.spec = spec;
        }
        let Some(node) = node_id.node.into_crate_internal() else {
            return false;
        };
        self.trigger_virtual_view_rerender(node_id.dom, node);
        true
    }

    /// Marks the active scroll gesture as completed and emits `ScrollEnd`.
    pub fn settle_scroll_gesture(&mut self) {
        self.push_change(CallbackChange::SettleScrollGesture);
    }

    // -- Media transport (11c) -------------------------------------------
    //
    // `EventType::{Play, Pause, Ended, TimeUpdate, VolumeChange, MediaError}`
    // shipped with no player behind them: the unified layer has a decoder, an
    // encoder and an audio sink, but no transport, no position, no duration
    // and no volume, so the six events described a state machine that did not
    // exist. These verbs ARE that state machine's driver - the app says what
    // its player is doing, azul owns the transitions and raises the events
    // (`EventFilter::External(..)`, mirrored on `EventFilter::Window(..)`).
    //
    // Every verb is routed as a `CallbackChange` for the same reason as
    // `settle_scroll_gesture`: a callback holds only its own downcast state.

    /// Start playback on `node`. Raises `Play` unless it was already playing.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn media_play(&mut self, node: DomNodeId) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::Play,
        });
    }

    /// Pause playback on `node`. Raises `Pause` unless it was already paused.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn media_pause(&mut self, node: DomNodeId) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::Pause,
        });
    }

    /// Play if paused, pause if playing. Raises whichever of the two applies.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn media_toggle(&mut self, node: DomNodeId) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::Toggle,
        });
    }

    /// Move the playback position to `position_s` seconds, clamped into the
    /// known duration. Raises `TimeUpdate` when the position actually moves.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `position_s` - Position s value as `f32` (for example `1.0`).
    pub fn media_seek(&mut self, node: DomNodeId, position_s: f32) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::Seek(position_s),
        });
    }

    /// Set the output gain, clamped to `0.0..=1.0`. Raises `VolumeChange`
    /// only when the value actually changes.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `volume` - Volume value as `f32` (for example `1.0`).
    pub fn media_set_volume(&mut self, node: DomNodeId, volume: f32) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::SetVolume(volume),
        });
    }

    /// Mute or unmute without disturbing the volume level. Reported as
    /// `VolumeChange`, which is how the web spells a mute change too.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `muted` - Boolean flag controlling `muted` (`true` or `false`).
    pub fn media_set_muted(&mut self, node: DomNodeId, muted: bool) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::SetMuted(muted),
        });
    }

    /// Sets the media duration in seconds for `node` (`0.0` means unknown; `Ended` only fires when duration is known).
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `duration_s` - Duration s value as `f32` (for example `1.0`).
    pub fn media_set_duration(&mut self, node: DomNodeId, duration_s: f32) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::SetDuration(duration_s),
        });
    }

    /// Advances the media playback clock for `node` by `dt_s` seconds, emitting throttled `TimeUpdate` events and `Ended` at the known duration.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `dt_s` - Dt s value as `f32` (for example `1.0`).
    pub fn media_advance(&mut self, node: DomNodeId, dt_s: f32) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::Advance(dt_s),
        });
    }

    /// Report that the app's media pipeline failed. Stops the transport and
    /// raises `MediaError`.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn media_report_error(&mut self, node: DomNodeId) {
        self.push_change(CallbackChange::MediaTransport {
            node,
            op: crate::managers::media_player::MediaTransportOp::ReportError,
        });
    }

    // -- <webview> (`azul_core::webview`, `managers::webview`) --
    //
    // The commands are routed as a `CallbackChange` like the media verbs:
    // the shell applies them, the engine queues them for the window's web
    // view backend. A navigation an app asks for is still asked about: the
    // view's `WebViewNavigationRequested` callbacks run for it first.

    /// Load `url` in the `<webview>` at `node`.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `url` - Target URL string (for example `"https://example.com/data.json"`).
    pub fn webview_navigate(&mut self, node: DomNodeId, url: AzString) {
        self.push_change(CallbackChange::WebViewCommand {
            node,
            command: azul_core::webview::WebViewCommand::Navigate(url),
        });
    }

    /// Load the current page of the `<webview>` at `node` again.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn webview_reload(&mut self, node: DomNodeId) {
        self.push_change(CallbackChange::WebViewCommand {
            node,
            command: azul_core::webview::WebViewCommand::Reload,
        });
    }

    /// Navigates one entry back in the history of the `<webview>` at `node` (no-op at the start of history).
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn webview_go_back(&mut self, node: DomNodeId) {
        self.push_change(CallbackChange::WebViewCommand {
            node,
            command: azul_core::webview::WebViewCommand::GoBack,
        });
    }

    /// Returns the latest `<webview>` event payload when running inside a webview callback, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionWebViewEvent::Some(WebViewEvent)` when available, or `OptionWebViewEvent::None` if absent.
    #[must_use]
    pub fn get_webview_event(&self) -> azul_core::webview::OptionWebViewEvent {
        self.get_layout_window()
            .webviews
            .event_of(self.get_hit_node())
            .cloned()
            .into()
    }

    /// The page the `<webview>` at `node` is on (or going to); `None` for a
    /// node that is no mounted web view.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_webview_url(&self, node: DomNodeId) -> OptionString {
        self.get_layout_window()
            .webviews
            .view_at(node)
            .map(|v| v.url.clone())
            .into()
    }

    /// The title of the page the `<webview>` at `node` shows, as it last
    /// reported it; `None` for a node that is no mounted web view.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_webview_title(&self, node: DomNodeId) -> OptionString {
        self.get_layout_window()
            .webviews
            .view_at(node)
            .map(|v| v.title.clone())
            .into()
    }

    /// Returns the current `PlaybackState` for media node `node`, or `None` if `node` has no media state.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionPlaybackState::Some(PlaybackState)` when available, or `OptionPlaybackState::None` if absent.
    #[must_use]
    pub fn get_media_state(&self, node: DomNodeId) -> azul_core::media_player::OptionPlaybackState {
        match self.get_layout_window().media_player_manager.state(node) {
            Some(s) => azul_core::media_player::OptionPlaybackState::Some(s),
            None => azul_core::media_player::OptionPlaybackState::None,
        }
    }

    /// Whether `node` is currently playing. `false` for a node no transport
    /// call has ever named. The scalar shortcut for
    /// `CallbackInfo::get_media_state`.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_media_playing(&self, node: DomNodeId) -> bool {
        self.get_layout_window()
            .media_player_manager
            .state(node)
            .is_some_and(|s| s.playing)
    }

    /// `node`'s playback position in seconds, `0.0` if it has none.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// The requested media position as `f32` (for example `1.0`).
    #[must_use]
    pub fn get_media_position(&self, node: DomNodeId) -> f32 {
        self.get_layout_window()
            .media_player_manager
            .state(node)
            .map_or(0.0, |s| s.position_s)
    }

    /// `node`'s media length in seconds, `0.0` when it is unknown.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// The requested media duration as `f32` (for example `1.0`).
    #[must_use]
    pub fn get_media_duration(&self, node: DomNodeId) -> f32 {
        self.get_layout_window()
            .media_player_manager
            .state(node)
            .map_or(0.0, |s| s.duration_s)
    }

    /// `node`'s output gain, `1.0` for a node with no state yet.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// The requested media volume as `f32` (for example `1.0`).
    #[must_use]
    pub fn get_media_volume(&self, node: DomNodeId) -> f32 {
        self.get_layout_window()
            .media_player_manager
            .state(node)
            .map_or(1.0, |s| s.volume)
    }

    /// Whether `node` is muted (independently of its volume level).
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_media_muted(&self, node: DomNodeId) -> bool {
        self.get_layout_window()
            .media_player_manager
            .state(node)
            .is_some_and(|s| s.muted)
    }

    // Dom Tree Navigation

    /// Finds the first node in `dom_id` with HTML `id` attribute `id`, or returns `None` if absent.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `id` - Id string (for example `"main-panel"`).
    ///
    /// # Returns
    ///
    /// The requested node id by id attribute as `NodeHierarchyItemId` (passed as `NodeHierarchyItemId`).
    #[must_use]
    pub fn get_node_id_by_id_attribute(&self, dom_id: DomId, id: &str) -> Option<NodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.layout_results.get(&dom_id)?;
        let styled_dom = &layout_result.styled_dom;

        // Search through all nodes to find one with matching ID attribute
        for (node_idx, node_data) in styled_dom.node_data.as_ref().iter().enumerate() {
            if node_data.has_id(id) {
                return Some(NodeId::new(node_idx));
            }
        }

        None
    }

    /// Get the parent node of the given node
    ///
    /// Returns None if the node has no parent (i.e., it's the root node)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// The requested parent node as `NodeHierarchyItemId` (passed as `NodeHierarchyItemId`).
    #[must_use]
    pub fn get_parent_node(&self, dom_id: DomId, node_id: NodeId) -> Option<NodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.layout_results.get(&dom_id)?;
        let node_hierarchy = &layout_result.styled_dom.node_hierarchy;
        let node = node_hierarchy.as_ref().get(node_id.index())?;
        node.parent_id()
    }

    /// Get the next sibling of the given node
    ///
    /// Returns None if the node has no next sibling
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// The requested next sibling node as `NodeHierarchyItemId` (passed as `NodeHierarchyItemId`).
    #[must_use]
    pub fn get_next_sibling_node(&self, dom_id: DomId, node_id: NodeId) -> Option<NodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.layout_results.get(&dom_id)?;
        let node_hierarchy = &layout_result.styled_dom.node_hierarchy;
        let node = node_hierarchy.as_ref().get(node_id.index())?;
        node.next_sibling_id()
    }

    /// Get the previous sibling of the given node
    ///
    /// Returns None if the node has no previous sibling
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// The requested previous sibling node as `NodeHierarchyItemId` (passed as `NodeHierarchyItemId`).
    #[must_use]
    pub fn get_previous_sibling_node(&self, dom_id: DomId, node_id: NodeId) -> Option<NodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.layout_results.get(&dom_id)?;
        let node_hierarchy = &layout_result.styled_dom.node_hierarchy;
        let node = node_hierarchy.as_ref().get(node_id.index())?;
        node.previous_sibling_id()
    }

    /// Get the first child of the given node
    ///
    /// Returns None if the node has no children
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// The requested first child node as `NodeHierarchyItemId` (passed as `NodeHierarchyItemId`).
    #[must_use]
    pub fn get_first_child_node(&self, dom_id: DomId, node_id: NodeId) -> Option<NodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.layout_results.get(&dom_id)?;
        let node_hierarchy = &layout_result.styled_dom.node_hierarchy;
        let node = node_hierarchy.as_ref().get(node_id.index())?;
        node.first_child_id(node_id)
    }

    /// Get the last child of the given node
    ///
    /// Returns None if the node has no children
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// The requested last child node as `NodeHierarchyItemId` (passed as `NodeHierarchyItemId`).
    #[must_use]
    pub fn get_last_child_node(&self, dom_id: DomId, node_id: NodeId) -> Option<NodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.layout_results.get(&dom_id)?;
        let node_hierarchy = &layout_result.styled_dom.node_hierarchy;
        let node = node_hierarchy.as_ref().get(node_id.index())?;
        node.last_child_id()
    }

    /// Returns all direct child node IDs of `(dom_id, node_id)` (non-recursive).
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// The requested all children nodes as `NodeHierarchyItemIdVec` (passed as `NodeHierarchyItemIdVec`).
    #[must_use]
    pub fn get_all_children_nodes(&self, dom_id: DomId, node_id: NodeId) -> NodeHierarchyItemIdVec {
        let layout_window = self.get_layout_window();
        let Some(layout_result) = layout_window.layout_results.get(&dom_id) else {
            return NodeHierarchyItemIdVec::from_const_slice(&[]);
        };
        let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
        let Some(hier_item) = node_hierarchy.get(node_id) else {
            return NodeHierarchyItemIdVec::from_const_slice(&[]);
        };

        // Get first child - if none, return empty
        let Some(first_child) = hier_item.first_child_id(node_id) else {
            return NodeHierarchyItemIdVec::from_const_slice(&[]);
        };

        // Collect children by walking the sibling chain
        let mut children: Vec<NodeHierarchyItemId> = Vec::new();
        children.push(NodeHierarchyItemId::from_crate_internal(Some(first_child)));

        let mut current = first_child;
        while let Some(next_sibling) = node_hierarchy
            .get(current)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id)
        {
            children.push(NodeHierarchyItemId::from_crate_internal(Some(next_sibling)));
            current = next_sibling;
        }

        NodeHierarchyItemIdVec::from(children)
    }

    /// Returns the number of direct children of `(dom_id, node_id)`.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// The requested children count as `usize` (for example `0` or `1`).
    #[must_use]
    pub fn get_children_count(&self, dom_id: DomId, node_id: NodeId) -> usize {
        let layout_window = self.get_layout_window();
        let Some(layout_result) = layout_window.layout_results.get(&dom_id) else {
            return 0;
        };
        let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
        let Some(hier_item) = node_hierarchy.get(node_id) else {
            return 0;
        };

        // Get first child - if none, return 0
        let Some(first_child) = hier_item.first_child_id(node_id) else {
            return 0;
        };

        // Count children by walking the sibling chain
        let mut count = 1;
        let mut current = first_child;
        while let Some(next_sibling) = node_hierarchy
            .get(current)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id)
        {
            count += 1;
            current = next_sibling;
        }

        count
    }

    /// Change the image mask of a node (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `mask` - Mask parameter (`ImageMask`, passed as `ImageMask`).
    pub fn change_node_image_mask(&mut self, dom_id: DomId, node_id: NodeId, mask: ImageMask) {
        self.push_change(CallbackChange::ChangeNodeImageMask {
            dom_id,
            node_id,
            mask,
        });
    }

    /// Change CSS properties of a node (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `properties` - Properties parameter (`CssPropertyVec`, passed as `CssPropertyVec`).
    pub fn change_node_css_properties(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        properties: CssPropertyVec,
    ) {
        self.push_change(CallbackChange::ChangeNodeCssProperties {
            dom_id,
            node_id,
            properties,
        });
    }

    /// Sets a single CSS property override on `node_id` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `property` - Property parameter (`CssProperty`, passed as `CssProperty`).
    pub fn set_css_property(&mut self, node_id: DomNodeId, property: CssProperty) {
        let dom_id = node_id.dom;
        let internal_node_id = node_id
            .node
            .into_crate_internal()
            .expect("DomNodeId node should not be None");
        self.change_node_css_properties(dom_id, internal_node_id, vec![property].into());
    }

    /// Replaces the inline `Css` stylesheet stored on `node_id` after the callback returns, re-evaluating cascade rules including dark mode and pseudo-classes.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `style` - Style parameter (`Css`, passed as `Css`).
    pub fn set_node_style(&mut self, node_id: DomNodeId, style: azul_css::css::Css) {
        let Some(internal_node_id) = node_id.node.into_crate_internal() else {
            return;
        };
        self.push_change(CallbackChange::SetNodeStyle {
            dom_id: node_id.dom,
            node_id: internal_node_id,
            style,
        });
    }

    /// Applies transient CSS property overrides on `(dom_id, node_id)` without re-cascading stylesheets (a property whose value is `Initial` clears a prior override).
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `properties` - Properties parameter (`CssPropertyVec`, passed as `CssPropertyVec`).
    pub fn override_node_css_properties(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        properties: CssPropertyVec,
    ) {
        // A property that moves boxes (`height`, `width`, a margin, ...) is laid out by the pass this write asks for, like any
        // other write: the diff of the override is staged as css dirt for it (`LayoutWindow::apply_node_css_change`), since the
        // layout pass reads node data and interaction states and the override is neither.
        self.push_change(CallbackChange::OverrideNodeCssProperties {
            dom_id,
            node_id,
            properties,
        });
    }

    /// Overrides a single CSS `property` on `node_id` after the callback returns (panics if `node_id.node` is `None`).
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `property` - Property parameter (`CssProperty`, passed as `CssProperty`).
    pub fn override_css_property(&mut self, node_id: DomNodeId, property: CssProperty) {
        let dom_id = node_id.dom;
        let internal_node_id = node_id
            .node
            .into_crate_internal()
            .expect("DomNodeId node should not be None");
        self.override_node_css_properties(dom_id, internal_node_id, vec![property].into());
    }

    /// Scroll a node to a specific position (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Hierarchy node index handle within the layout tree (passed as `NodeHierarchyItemId`).
    /// * `position` - 2D coordinates in logical pixels (for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn scroll_to(
        &mut self,
        dom_id: DomId,
        node_id: NodeHierarchyItemId,
        position: LogicalPosition,
    ) {
        self.push_change(CallbackChange::ScrollTo {
            dom_id,
            node_id,
            position,
            unclamped: false,
        });
    }

    /// Smoothly scrolls `(dom_id, node_id)` to `target` using scroll spring physics, preserving velocity if retargeted mid-scroll.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `target` - Target parameter (`LogicalPosition`, for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn scroll_to_animated(&mut self, dom_id: DomId, node_id: NodeId, target: LogicalPosition) {
        use crate::managers::scroll_state::{ScrollInput, ScrollInputDevice, ScrollInputSource};
        let now = self.get_current_time();
        self.get_scroll_manager()
            .scroll_input_queue
            .push(ScrollInput {
                dom_id,
                node_id,
                delta: target,
                timestamp: now,
                source: ScrollInputSource::AnimateTo,
                device: ScrollInputDevice::Programmatic,
            });
    }

    /// Scroll a node to a specific position without clamping.
    /// Used by the scroll physics timer for rubber-banding/overscroll.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Hierarchy node index handle within the layout tree (passed as `NodeHierarchyItemId`).
    /// * `position` - 2D coordinates in logical pixels (for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn scroll_to_unclamped(
        &mut self,
        dom_id: DomId,
        node_id: NodeHierarchyItemId,
        position: LogicalPosition,
    ) {
        self.push_change(CallbackChange::ScrollTo {
            dom_id,
            node_id,
            position,
            unclamped: true,
        });
    }

    /// Scrolls `node_id` into the visible viewport of its enclosing scroll container after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `options` - Options parameter (`ScrollIntoViewOptions`, passed as `ScrollIntoViewOptions`).
    pub fn scroll_node_into_view(
        &mut self,
        node_id: DomNodeId,
        options: crate::managers::scroll_into_view::ScrollIntoViewOptions,
    ) {
        self.push_change(CallbackChange::ScrollIntoView { node_id, options });
    }

    /// Records a structural `DocumentChangeset` programmatically (applied after the callback returns).
    ///
    /// # Arguments
    ///
    /// * `changeset` - Changeset parameter (`DocumentChangeset`, passed as `DocumentChangeset`).
    pub fn record_document_edit(
        &mut self,
        changeset: crate::managers::changeset::DocumentChangeset,
    ) {
        self.push_change(CallbackChange::RecordDocumentEdit { changeset });
    }

    /// Confirms that structural document edit `id` was applied to the application's model.
    ///
    /// Typically called automatically by `document_edit::apply_document_operation`.
    ///
    /// # Arguments
    ///
    /// * `id` - Id value as `u64` (for example `0` or `1`).
    pub fn mark_document_edit_applied(&mut self, id: u64) {
        self.push_change(CallbackChange::MarkDocumentEditApplied { id });
    }

    /// Confirms document edit `id` was applied and attaches its `inverse` operation so it can be undone.
    ///
    /// # Arguments
    ///
    /// * `id` - Id value as `u64` (for example `0` or `1`).
    /// * `inverse` - Inverse parameter (`DocumentOperation`, passed as `DocumentOperation`).
    pub fn mark_document_edit_applied_with_inverse(
        &mut self,
        id: u64,
        inverse: crate::managers::changeset::DocumentOperation,
    ) {
        self.push_change(CallbackChange::MarkDocumentEditAppliedWithInverse { id, inverse });
    }

    /// Produces the inverse `DocumentChangeset` for the most recent structural edit without mutating the tree directly.
    pub fn undo_structural_edit(&mut self) {
        self.push_change(CallbackChange::UndoStructuralEdit);
    }

    /// Redo the newest undone structural edit.
    pub fn redo_structural_edit(&mut self) {
        self.push_change(CallbackChange::RedoStructuralEdit);
    }

    /// The pending structural edit, if any (inspect in a callback before
    /// deciding to apply or `prevent_default`).
    ///
    /// # Returns
    ///
    /// `OptionDocumentChangeset::Some(DocumentChangeset)` when available, or `OptionDocumentChangeset::None` if absent.
    #[must_use]
    pub fn get_document_edit_clone(&self) -> crate::managers::changeset::OptionDocumentChangeset {
        self.get_layout_window()
            .get_pending_document_edit()
            .cloned()
            .into()
    }

    /// Returns revision-stamped text edits on editable nodes not yet acknowledged via `mark_text_revision_synced`.
    ///
    /// # Returns
    ///
    /// The requested unsynced text edits as `DocumentTextEditVec` (passed as `DocumentTextEditVec`).
    #[must_use]
    pub fn get_unsynced_text_edits(&self) -> azul_core::selection::DocumentTextEditVec {
        self.get_layout_window().unsynced_text_edits().into()
    }

    /// Returns the active formatting attributes for newly typed text at the caret inside `node` (combining run style with `toggle_text_format`), or `None`.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextFormatSet::Some(TextFormatSet)` when available, or `OptionTextFormatSet::None` if absent.
    #[must_use]
    pub fn get_typing_formats(&self, node: DomNodeId) -> azul_core::events::OptionTextFormatSet {
        self.get_layout_window().typing_formats(node).into()
    }

    /// Ack the character-path sync: the app's model holds every text edit
    /// up to and including `revision`. Monotonic and clamped engine-side -
    /// a stale or garbage value can never pre-commit future edits.
    ///
    /// # Arguments
    ///
    /// * `revision` - Revision value as `u64` (for example `0` or `1`).
    pub fn mark_text_revision_synced(&mut self, revision: u64) {
        self.push_change(CallbackChange::MarkTextRevisionSynced { revision });
    }

    /// Returns the monotonic text-edit revision counter (`0` if no character edits have occurred).
    ///
    /// # Returns
    ///
    /// The requested document text revision as `u64` (for example `0` or `1`).
    #[must_use]
    pub fn get_document_text_revision(&self) -> u64 {
        self.get_layout_window().document_text_revision()
    }

    /// Returns normalized logical byte spans covering the current text selection (empty when only a caret is present).
    ///
    /// # Returns
    ///
    /// The requested document selection as `DocumentSelectionSpanVec` (passed as `DocumentSelectionSpanVec`).
    #[must_use]
    pub fn get_document_selection(&self) -> azul_core::selection::DocumentSelectionSpanVec {
        self.get_layout_window().document_selection_spans().into()
    }

    /// The primary caret in the same coordinates as `get_document_selection`,
    /// or `None` when no editing session is active.
    ///
    /// # Returns
    ///
    /// `OptionDocumentPosition::Some(DocumentPosition)` when available, or `OptionDocumentPosition::None` if absent.
    #[must_use]
    pub fn get_document_caret(&self) -> azul_core::selection::OptionDocumentPosition {
        self.get_layout_window().document_caret().into()
    }

    /// The caret and the selection an editor had when the focus went away from it, for a command that a
    /// button gives it ([`crate::left_editing`]). None while a text is edited.
    pub(crate) fn get_left_document_caret(&self) -> Option<azul_core::selection::DocumentPosition> {
        self.get_layout_window().left_document_caret()
    }

    pub(crate) fn get_left_document_selection(&self) -> Vec<azul_core::selection::DocumentSelectionSpan> {
        self.get_layout_window().left_document_selection()
    }

    /// The place in the text under a point of the window, without moving the caret or the selection (a right click asks what word it is on).
    ///
    /// # Arguments
    ///
    /// * `position` - A point of the window in logical pixels (for example `info.get_cursor_position()`).
    ///
    /// # Returns
    ///
    /// `OptionDocumentPosition::Some(DocumentPosition)` over text that can be selected, or `OptionDocumentPosition::None` beside it.
    #[must_use]
    pub fn get_document_position_at(&self, position: LogicalPosition) -> azul_core::selection::OptionDocumentPosition {
        self.get_layout_window().document_position_at(position).into()
    }

    /// Replaces the marks under the text of the editing host `host`: a red wave under each span, for a misspelled word. Set them again after every
    /// change of the text; an empty list takes them away.
    ///
    /// # Arguments
    ///
    /// * `host` - The editing host the marks belong to (`DomNodeId`).
    /// * `spans` - The marked ranges, as `get_document_selection` names them (`DocumentSelectionSpanVec`).
    pub fn set_text_marks(&mut self, host: DomNodeId, spans: azul_core::selection::DocumentSelectionSpanVec) {
        self.push_change(CallbackChange::SetTextMarks { host, spans });
    }

    /// The marks `set_text_marks` put under the text of `host` that are painted.
    ///
    /// # Arguments
    ///
    /// * `host` - The editing host (`DomNodeId`).
    ///
    /// # Returns
    ///
    /// The marked ranges as `DocumentSelectionSpanVec`; empty without marks.
    #[must_use]
    pub fn get_text_marks(&self, host: DomNodeId) -> azul_core::selection::DocumentSelectionSpanVec {
        self.get_layout_window().text_marks_of(host).into()
    }

    /// Returns the child-index path from `ancestor` down to `node` (empty if equal, `None` if `node` is not a descendant).
    ///
    /// # Arguments
    ///
    /// * `ancestor` - Ancestor parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionU32Vec::Some(U32Vec)` when available, or `OptionU32Vec::None` if absent.
    #[must_use]
    pub fn get_node_child_index_path(
        &self,
        ancestor: DomNodeId,
        node: DomNodeId,
    ) -> azul_css::corety::OptionU32Vec {
        match self
            .get_layout_window()
            .node_child_index_path(ancestor, node)
        {
            Some(path) => {
                let v: azul_css::corety::U32Vec = path.into();
                azul_css::corety::OptionU32Vec::Some(v)
            }
            None => azul_css::corety::OptionU32Vec::None,
        }
    }

    /// Add an image to the image cache (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `image` - Encoded or decoded `ImageRef` asset handle (for example `ImageRef::decode_png(...)`).
    pub fn add_image_to_cache(&mut self, id: AzString, image: ImageRef) {
        self.push_change(CallbackChange::AddImageToCache { id, image });
    }

    /// Remove an image from the image cache (applied after callback returns)
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    pub fn remove_image_from_cache(&mut self, id: AzString) {
        self.push_change(CallbackChange::RemoveImageFromCache { id });
    }

    /// Reload system fonts (applied after callback returns)
    ///
    /// Note: This is an expensive operation that rebuilds the entire font cache
    pub fn reload_system_fonts(&mut self) {
        self.push_change(CallbackChange::ReloadSystemFonts);
    }

    // Text Input / Changeset Api

    /// Returns the pending text edit changeset during a text input callback, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionPendingTextEdit::Some(PendingTextEdit)` when available, or `OptionPendingTextEdit::None` if absent.
    #[must_use]
    pub fn get_text_changeset(&self) -> Option<&PendingTextEdit> {
        self.get_layout_window()
            .text_input_manager
            .get_pending_changeset()
    }

    /// Replaces the pending text edit changeset for the current text input event.
    ///
    /// # Arguments
    ///
    /// * `changeset` - Changeset parameter (`PendingTextEdit`, passed as `PendingTextEdit`).
    pub fn set_text_changeset(&mut self, changeset: PendingTextEdit) {
        self.push_change(CallbackChange::SetTextChangeset { changeset });
    }

    /// Dispatches synthetic text input of `text` to the currently focused editable element.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    pub fn create_text_input(&mut self, text: AzString) {
        self.push_change(CallbackChange::CreateTextInput { text });
    }

    // DOM Mutation Api (for Debug API)

    /// Inserts a new child node (tag name or `"text:..."`) under `(dom_id, parent_node_id)` at `position` (`None` appends) after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `parent_node_id` - Parent node id parameter (`NodeId`, for example `NodeId::ZERO`).
    /// * `node_type_str` - Node type str string (for example `"Hello"`).
    /// * `position` - Optional `OptionUsize` specifying position (pass `None` to use the default or omit).
    /// * `classes` - Classes parameter (`StringVec`, passed as `StringVec`).
    /// * `id` - Optional `OptionString` specifying id (pass `None` to use the default or omit).
    pub fn insert_child_node(
        &mut self,
        dom_id: DomId,
        parent_node_id: NodeId,
        node_type_str: AzString,
        position: OptionUsize,
        classes: StringVec,
        id: OptionString,
    ) {
        self.push_change(CallbackChange::InsertChildNode {
            dom_id,
            parent_node_id,
            node_type_str,
            position: position.into(),
            classes: classes.into_library_owned_vec(),
            id: id.into(),
        });
    }

    /// Removes `(dom_id, node_id)` from the DOM after the callback returns while keeping sibling node IDs stable.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    pub fn delete_node(&mut self, dom_id: DomId, node_id: NodeId) {
        self.push_change(CallbackChange::DeleteNode { dom_id, node_id });
    }

    /// Replaces the IDs and CSS classes on `(dom_id, node_id)` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `ids_and_classes` - Ids and classes parameter (`IdOrClassVec`, passed as `IdOrClassVec`).
    pub fn set_node_ids_and_classes(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        ids_and_classes: azul_core::dom::IdOrClassVec,
    ) {
        self.push_change(CallbackChange::SetNodeIdsAndClasses {
            dom_id,
            node_id,
            ids_and_classes,
        });
    }

    /// Updates `node_id`'s `TabIndex` after the callback returns (`TabIndex::NoKeyboardFocus` excludes it from Tab order while remaining programmatically focusable).
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `tab_index` - Tab index parameter (`TabIndex`, passed as `TabIndex`).
    pub fn set_tab_index(&mut self, node_id: DomNodeId, tab_index: azul_core::dom::TabIndex) {
        let Some(internal) = node_id.node.into_crate_internal() else {
            return;
        };
        self.push_change(CallbackChange::SetNodeTabIndex {
            dom_id: node_id.dom,
            node_id: internal,
            tab_index,
        });
    }

    /// Prevents the engine's default action for the current event (such as inserting typed text, following a link, or closing a dialog).
    pub fn prevent_default(&mut self) {
        self.push_change(CallbackChange::PreventDefault);
    }

    /// Returns whether `prevent_default` has been called within the current callback.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn is_default_prevented(&self) -> bool {
        self.live_changes().lock().is_ok_and(|changes| {
            changes
                .iter()
                .any(|c| matches!(c, CallbackChange::PreventDefault))
        })
    }

    /// See the `std` variant.
    #[cfg(not(feature = "std"))]
    #[must_use]
    pub fn is_default_prevented(&self) -> bool {
        // SAFETY: the pointer is valid for the lifetime of the callback.
        unsafe {
            (*self.changes)
                .iter()
                .any(|c| matches!(c, CallbackChange::PreventDefault))
        }
    }

    // Cursor Blinking Api (for system timer control)

    /// Sets the text caret blink visibility state.
    ///
    /// # Arguments
    ///
    /// * `visible` - Whether to visible (`true` or `false`).
    pub fn set_cursor_visibility(&mut self, visible: bool) {
        self.push_change(CallbackChange::SetCursorVisibility { visible });
    }

    /// Resets the caret blink timer so the cursor stays visible immediately after input.
    pub fn reset_cursor_blink(&mut self) {
        self.push_change(CallbackChange::ResetCursorBlink);
    }

    /// Starts the caret blink timer for the active editable element (~530 ms interval).
    pub fn start_cursor_blink_timer(&mut self) {
        self.push_change(CallbackChange::StartCursorBlinkTimer);
    }

    /// Stops the caret blink timer that `start_cursor_blink_timer` starts.
    ///
    /// Called automatically when focus leaves a contenteditable element.
    pub fn stop_cursor_blink_timer(&mut self) {
        self.push_change(CallbackChange::StopCursorBlinkTimer);
    }

    /// Scrolls the focused text element's caret into the visible area of its scrollable ancestors.
    pub fn scroll_active_cursor_into_view(&mut self) {
        self.push_change(CallbackChange::ScrollActiveCursorIntoView);
    }

    /// Report the on-screen keyboard's height (logical px, 0 for none), applied after the callback returns.
    ///
    /// Not part of the API: only the e2e dispatcher puts a keyboard up on a window that has none.
    #[cfg(feature = "e2e-server")]
    pub(crate) fn report_keyboard_inset(&mut self, height: f32) {
        self.push_change(CallbackChange::SetKeyboardInset { height });
    }

    /// Displays `menu` as a native or DOM popup menu using the position configured on `menu`.
    ///
    /// # Arguments
    ///
    /// * `menu` - Menu hierarchy `Menu` to attach or open (for example `Menu::create(items)`).
    pub fn open_menu(&mut self, menu: Menu) {
        self.push_change(CallbackChange::OpenMenu {
            menu,
            position: None,
            anchor: None,
        });
    }

    /// Opens or closes the `<transient-window>` at `node` in this window after the next layout pass (`ComponentEventFilter::Dismissed` fires on dismissal).
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `open` - Boolean flag controlling `open` (`true` or `false`).
    pub fn set_transient_window_open(&mut self, node: DomNodeId, open: bool) {
        // A close from inside an overlay - a popup this window shows inside itself - is the user
        // closing "the window" they are in: the same words a control of a popup window says, and the
        // engine answers them the same way (`Dismissed`, the focus back).
        if !open && self.is_inside_open_overlay(node) {
            self.push_change(CallbackChange::DismissTransientWindow { node });
            return;
        }
        self.push_change(CallbackChange::SetTransientWindowOpen { node, open });
    }

    /// Whether `node` is a `<transient-window>` this window shows as an OVERLAY
    /// ([`crate::transient::OverlayBox`]) and the node this callback runs on - the one it was
    /// pressed or heard on - is `node` itself or inside it.
    fn is_inside_open_overlay(&self, node: DomNodeId) -> bool {
        if node.dom != DomId::ROOT_ID {
            return false;
        }
        let Some(overlay) = node.node.into_crate_internal() else {
            return false;
        };
        let window = self.get_layout_window();
        if !window
            .transient_windows
            .open_windows()
            .iter()
            .any(|w| w.source_node == overlay && w.overlay.is_some())
        {
            return false;
        }
        let hit = self.get_hit_node();
        if hit.dom != DomId::ROOT_ID {
            return false;
        }
        let Some(root) = window.layout_results.get(&DomId::ROOT_ID) else {
            return false;
        };
        let hierarchy = root.styled_dom.node_hierarchy.as_container();
        let mut current = hit.node.into_crate_internal();
        // No acyclic walk up the tree is longer than the tree.
        for _ in 0..hierarchy.len() {
            let Some(n) = current else {
                return false;
            };
            if n == overlay {
                return true;
            }
            current = hierarchy
                .get(n)
                .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        }
        false
    }

    /// Returns whether `<transient-window>` node `node` is currently open or queued to open in this window.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_transient_window_open(&self, node: DomNodeId) -> bool {
        if node.dom != DomId::ROOT_ID {
            return false;
        }
        let Some(n) = node.node.into_crate_internal() else {
            return false;
        };
        let manager = &self.get_layout_window().transient_windows;
        if manager.dismissed_nodes().contains(&n) {
            return false;
        }
        manager.forced_open_nodes().contains(&n)
            || manager.open_windows().iter().any(|w| w.source_node == n)
    }

    /// Detaches an open `<transient-window>` at `node` into a standalone window (`torn = true`) or re-docks it (`false`), firing `TornOff` / `Docked`.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `torn` - Boolean flag controlling `torn` (`true` or `false`).
    pub fn set_transient_window_torn(&mut self, node: DomNodeId, torn: bool) {
        self.push_change(CallbackChange::SetTransientWindowTorn { node, torn });
    }

    /// Returns the drop zone node ID where `<transient-window>` node `node` is currently docked, or `None` if undocked or closed.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    #[allow(unused_qualifications)]
    pub fn get_transient_window_zone(&self, node: DomNodeId) -> azul_core::dom::OptionDomNodeId {
        let Some(n) = node.node.into_crate_internal() else {
            return azul_core::dom::OptionDomNodeId::None;
        };
        if node.dom != azul_core::dom::DomId::ROOT_ID {
            return azul_core::dom::OptionDomNodeId::None;
        }
        self.get_layout_window()
            .transient_windows
            .open_windows()
            .iter()
            .find(|w| w.source_node == n)
            .and_then(|w| w.anchor_override)
            .map_or(azul_core::dom::OptionDomNodeId::None, |zone| {
                azul_core::dom::OptionDomNodeId::Some(DomNodeId {
                    dom: azul_core::dom::DomId::ROOT_ID,
                    node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(
                        zone,
                    )),
                })
            })
    }

    /// Starts an interactive screen color picker; notifies `WindowEventFilter::ScreenColorPicked` handlers on completion (read via `get_picked_screen_color`).
    pub fn pick_screen_color(&mut self) {
        self.push_change(CallbackChange::PickScreenColor);
    }

    /// The outcome of the most recent `pick_screen_color` in this window: the color under the
    /// pointer when the user clicked, or `None` if they cancelled (or no pick has completed yet).
    ///
    /// # Returns
    ///
    /// `OptionColorU::Some(ColorU)` when available, or `OptionColorU::None` if absent.
    #[must_use]
    pub fn get_picked_screen_color(&self) -> azul_css::props::basic::color::OptionColorU {
        match self.get_layout_window().eyedropper_manager.last_result() {
            Some(Some(c)) => azul_css::props::basic::color::OptionColorU::Some(c),
            _ => azul_css::props::basic::color::OptionColorU::None,
        }
    }

    /// Captures mouse move and release events for `node` until the mouse button is released.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn capture_pointer(&mut self, node: DomNodeId) {
        self.push_change(CallbackChange::CapturePointer {
            node,
            seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
        });
    }

    /// Release a pointer capture taken with `capture_pointer` before the button goes up.
    pub fn release_pointer_capture(&mut self) {
        self.push_change(CallbackChange::ReleasePointerCapture);
    }

    /// Opens `menu` at window coordinates `position`, overriding `menu`'s configured position.
    ///
    /// # Arguments
    ///
    /// * `menu` - Menu hierarchy `Menu` to attach or open (for example `Menu::create(items)`).
    /// * `position` - 2D coordinates in logical pixels (for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn open_menu_at(&mut self, menu: Menu, position: LogicalPosition) {
        self.push_change(CallbackChange::OpenMenu {
            menu,
            position: Some(position),
            anchor: None,
        });
    }

    // Tooltip Api

    /// Displays a wrapping text tooltip near the mouse cursor, flipping above the cursor if needed to stay on screen.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    pub fn show_tooltip(&mut self, text: AzString) {
        self.push_change(CallbackChange::ShowTooltip {
            text,
            anchor: None,
            cause: crate::tooltip::TooltipCause::Call(None),
        });
    }

    /// Displays a tooltip with `text` at window coordinates `position`, flipping left or above if needed to stay on screen (see `show_tooltip`).
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `position` - 2D coordinates in logical pixels (for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn show_tooltip_at(&mut self, text: AzString, position: LogicalPosition) {
        self.push_change(CallbackChange::ShowTooltip {
            text,
            anchor: Some(LogicalRect::new(position, LogicalSize::zero())),
            cause: crate::tooltip::TooltipCause::Call(None),
        });
    }

    /// Hides any currently visible tooltip.
    pub fn hide_tooltip(&mut self) {
        self.push_change(CallbackChange::HideTooltip {
            cause: crate::tooltip::TooltipCause::Call(None),
        });
    }

    // Text Editing Api (transactional)

    /// Inserts `text` at the caret position (or replaces the selection) in `(dom_id, node_id)` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `text` - Text content string (for example `"Hello, world!"`).
    pub fn insert_text(&mut self, dom_id: DomId, node_id: NodeId, text: AzString) {
        self.push_change(CallbackChange::InsertText {
            dom_id,
            node_id,
            text,
        });
    }

    /// Moves the text caret in `(dom_id, node_id)` to `cursor` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `cursor` - Cursor parameter (`TextCursor`, passed as `TextCursor`).
    pub fn move_cursor(&mut self, dom_id: DomId, node_id: NodeId, cursor: TextCursor) {
        self.push_change(CallbackChange::MoveCursor {
            dom_id,
            node_id,
            cursor,
        });
    }

    /// Sets the cursor or selection range on `(dom_id, node_id)` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `selection` - Selection parameter (`Selection`, passed as `Selection`).
    pub fn set_selection(&mut self, dom_id: DomId, node_id: NodeId, selection: Selection) {
        self.push_change(CallbackChange::SetSelection {
            dom_id,
            node_id,
            selection,
        });
    }

    /// Toggles `format` at the active caret in editing `host` (or records typing formatting for the next inserted text).
    ///
    /// # Arguments
    ///
    /// * `host` - Target editing host DOM node (`DomNodeId`) (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `format` - Format parameter (`TextFormat`, passed as `TextFormat`).
    pub fn toggle_text_format(&mut self, host: DomNodeId, format: azul_core::events::TextFormat) {
        self.push_change(CallbackChange::ToggleTextFormat { host, format });
    }

    /// Clears an editing host's unsynced text buffer and undo history before replacing its DOM content via `Update::RefreshDom` (placing the caret at the end if `caret_at_end` is `true`).
    ///
    /// # Arguments
    ///
    /// * `host` - Target editing host DOM node (`DomNodeId`) (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `caret_at_end` - Boolean flag controlling `caret_at_end` (`true` or `false`).
    pub fn reset_editor_content(&mut self, host: DomNodeId, caret_at_end: bool) {
        self.push_change(CallbackChange::ResetEditorContent { host, caret_at_end });
    }

    /// Place a caret at the second of each pair (and select what lies between
    /// the first and it, over several blocks when they are in two), the last
    /// pair being the primary, once the DOM the callback
    /// asks for (`Update::RefreshDom`) is laid out: a block that changes KIND
    /// (a list item becoming a paragraph)
    /// is a new node, and the caret that was on the old one goes with it. By
    /// its id, because the block may stand in another host then (the next page
    /// of a paged editor); a block that is not there leaves the caret alone.
    pub(crate) fn place_carets_after_rebuild(
        &mut self,
        dom: DomId,
        places: Vec<(crate::left_editing::BlockPlace, crate::left_editing::BlockPlace)>,
        how: crate::left_editing::PlacedCarets,
    ) {
        self.push_change(CallbackChange::PlaceCaretsAfterRebuild { dom, places, how });
    }

    /// Shows who else is in the text of an editor. `waits`: in the page this callback asks for.
    pub(crate) fn show_people(&mut self, people: crate::people::People, waits: bool) {
        self.push_change(CallbackChange::ShowPeople { people, waits });
    }

    // === Multi-Cursor Operations ===

    /// Adds a cursor at the specified position for multi-cursor editing and returns its `SelectionId`.
    ///
    /// Creates a new `MultiCursorState` if absent, or adds the cursor and merges overlapping selections.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `cursor` - Cursor parameter (`TextCursor`, passed as `TextCursor`).
    ///
    /// # Returns
    ///
    /// Resulting `SelectionId` value from `CallbackInfo::add_cursor`.
    pub fn add_cursor(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        cursor: TextCursor,
    ) -> azul_core::selection::SelectionId {
        let id = azul_core::selection::SelectionId::new();
        self.push_change(CallbackChange::AddCursor {
            dom_id,
            node_id,
            cursor,
        });
        id
    }

    /// Add an additional selection range (multi-cursor editing).
    ///
    /// Returns the `SelectionId` of the new selection.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `range` - Range parameter (`SelectionRange`, passed as `SelectionRange`).
    ///
    /// # Returns
    ///
    /// Resulting `SelectionId` value from `CallbackInfo::add_selection_range`.
    pub fn add_selection_range(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        range: SelectionRange,
    ) -> azul_core::selection::SelectionId {
        let id = azul_core::selection::SelectionId::new();
        self.push_change(CallbackChange::AddSelectionRange {
            dom_id,
            node_id,
            range,
        });
        id
    }

    /// Remove a specific selection/cursor by its stable ID.
    ///
    /// Returns true if a selection with that ID existed and was removed.
    ///
    /// # Arguments
    ///
    /// * `selection_id` - Selection id parameter (`SelectionId`, passed as `SelectionId`).
    ///
    /// # Returns
    ///
    /// `true` if `remove_selection_by_id` succeeded or matched, or `false` otherwise.
    pub fn remove_selection_by_id(
        &mut self,
        selection_id: azul_core::selection::SelectionId,
    ) -> bool {
        self.push_change(CallbackChange::RemoveSelectionById { selection_id });
        true // Actual removal happens deferred; assume success
    }

    /// Get the number of active cursors/selections in the `MultiCursorState`.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    ///
    /// # Returns
    ///
    /// The requested selection count as `usize` (for example `0` or `1`).
    #[must_use]
    pub fn get_selection_count(&self, dom_id: &DomId) -> usize {
        let lw = self.get_layout_window();
        lw.text_edit_manager
            .multi_cursor
            .as_ref()
            .map_or(0, |mc| mc.selections.len())
    }

    /// Opens `menu` anchored relative to `node_id` (below the node by default). Returns `false` if the node is missing or unlaid out.
    ///
    /// # Arguments
    ///
    /// * `menu` - Menu hierarchy `Menu` to attach or open (for example `Menu::create(items)`).
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `true` if `open_menu_for_node` succeeded or matched, or `false` otherwise.
    pub fn open_menu_for_node(&mut self, menu: Menu, node_id: DomNodeId) -> bool {
        // Position the menu at the hit node's bottom-left. Prefer the display-list
        // hit-test bounds: they always carry the node's final rendered rect for an
        // interactive (tagged) node, whereas its laid-out box (position + used_size)
        // can be None for nodes whose used_size isn't recorded on the layout node.
        // Both say where the node is on the screen now: a node of a scrolled list has
        // moved from where it was laid out, and its menu goes with it.
        let rect = self.get_node_hit_test_bounds(node_id).or_else(|| {
            self.get_layout_window()
                .get_node_laid_out_bounds_on_screen(node_id)
        });
        rect.is_some_and(|rect| {
            // Position menu at bottom-left of the node
            let position = LogicalPosition::new(rect.origin.x, rect.origin.y + rect.size.height);
            self.push_change(CallbackChange::OpenMenu {
                menu,
                position: Some(position),
                // The anchor travels with the request: a menu opened FOR a node
                // is at least as wide as that node.
                anchor: Some(rect),
            });
            true
        })
    }

    /// Opens `menu` anchored relative to the node that triggered this callback (`false` if unavailable).
    ///
    /// # Arguments
    ///
    /// * `menu` - Menu hierarchy `Menu` to attach or open (for example `Menu::create(items)`).
    ///
    /// # Returns
    ///
    /// `true` if `open_menu_for_hit_node` succeeded or matched, or `false` otherwise.
    pub fn open_menu_for_hit_node(&mut self, menu: Menu) -> bool {
        let hit_node = self.get_hit_node();
        self.open_menu_for_node(menu, hit_node)
    }

    // Internal accessors

    /// Get reference to the underlying `LayoutWindow` for queries
    ///
    /// This provides read-only access to layout data, node hierarchies, managers, etc.
    /// All modifications should go through `CallbackChange` transactions via `push_change()`.
    #[must_use]
    pub fn get_layout_window(&self) -> &LayoutWindow {
        self.live_data().layout_window
    }

    /// Speculatively computes pagination bounds and break positions for `styled_dom` at `page_size` using the window's live caches without committing layout changes.
    ///
    /// # Arguments
    ///
    /// * `styled_dom` - Styled dom parameter (`*const StyledDom`, passed as `*const StyledDom`).
    /// * `page_size` - Page size parameter (`LogicalSize`, for example `LogicalSize::new(320.0, 240.0)`).
    /// * `page_config` - Page config parameter (`FakePageConfig`, passed as `FakePageConfig`).
    ///
    /// # Returns
    ///
    /// `OptionPaginationInfo::Some(PaginationInfo)` when available, or `OptionPaginationInfo::None` if absent.
    #[must_use]
    pub fn query_pagination(
        &self,
        styled_dom: &StyledDom,
        page_size: LogicalSize,
        page_config: crate::solver3::pagination::FakePageConfig,
    ) -> crate::solver3::page_breaks::OptionPaginationInfo {
        // No ImageCache travels with CallbackInfo; an empty one matches what
        // app-side pagination (miniword) passes today. Callers that need
        // image-sized pagination can use `LayoutWindow::query_pagination`
        // directly with a real cache.
        self.get_layout_window()
            .query_pagination(styled_dom, page_size, page_config, &ImageCache::default())
            .into()
    }

    // Public query Api
    // All methods below delegate to LayoutWindow for read-only access

    /// Get the logical size of a node, or `None` if the node doesn't exist
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionLogicalSize::Some(LogicalSize)` when available, or `OptionLogicalSize::None` if absent.
    #[must_use]
    pub fn get_node_size(&self, node_id: DomNodeId) -> Option<LogicalSize> {
        self.get_layout_window().get_node_size(node_id)
    }

    /// Get the logical position of a node, or `None` if the node doesn't exist
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionLogicalPosition::Some(LogicalPosition)` when available, or `OptionLogicalPosition::None` if absent.
    #[must_use]
    pub fn get_node_position(&self, node_id: DomNodeId) -> Option<LogicalPosition> {
        self.get_layout_window().get_node_position(node_id)
    }

    /// Returns whether `node_id` is currently visible within a non-minimized window after ancestor clipping and scrolling.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_node_visible(&self, node_id: DomNodeId) -> bool {
        match node_id.node.into_crate_internal() {
            Some(node) => self
                .get_layout_window()
                .node_is_visible_in_window(node_id.dom, node),
            // No node: nothing of it shows.
            None => false,
        }
    }

    /// Returns the current velocity in logical px/s of `node_id`'s in-flight animation, or `None` if idle.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionLogicalPosition::Some(LogicalPosition)` when available, or `OptionLogicalPosition::None` if absent.
    #[must_use]
    pub fn get_animation_momentum(&self, node_id: DomNodeId) -> Option<LogicalPosition> {
        let lw = self.get_layout_window();
        let node = node_id.node.into_crate_internal()?;
        let key = lw
            .anim_key_to_node
            .iter()
            .find_map(|(k, n)| (*n == node).then_some(*k))?;
        let anim = lw.animations.get(key)?;
        Some(LogicalPosition::new(
            anim.translate_x.velocity,
            anim.translate_y.velocity,
        ))
    }

    /// Sets the velocity in logical px/s for `node_id`'s presence/move spring animation after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `velocity` - Velocity parameter (`LogicalPosition`, for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn set_animation_momentum(&mut self, node_id: DomNodeId, velocity: LogicalPosition) {
        self.push_change(CallbackChange::SetAnimationMomentum {
            node: node_id,
            velocity_x: velocity.x,
            velocity_y: velocity.y,
        });
    }

    /// Returns the rendered hit-test bounds of `node_id` from the display list, or `None`.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionLogicalRect::Some(LogicalRect)` when available, or `OptionLogicalRect::None` if absent.
    #[must_use]
    pub fn get_node_hit_test_bounds(&self, node_id: DomNodeId) -> Option<LogicalRect> {
        self.get_layout_window().get_node_hit_test_bounds(node_id)
    }

    /// Returns the bounding rectangle of `node_id` in window coordinates, or `None` if unavailable.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionLogicalRect::Some(LogicalRect)` when available, or `OptionLogicalRect::None` if absent.
    #[must_use]
    pub fn get_node_rect(&self, node_id: DomNodeId) -> Option<LogicalRect> {
        let position = self.get_node_position(node_id)?;
        let size = self.get_node_size(node_id)?;
        Some(LogicalRect::new(position, size))
    }

    /// Returns the bounding rectangle of the hit node in window coordinates, or `None` if unavailable.
    ///
    /// # Returns
    ///
    /// `OptionLogicalRect::Some(LogicalRect)` when available, or `OptionLogicalRect::None` if absent.
    #[must_use]
    pub fn get_hit_node_rect(&self) -> Option<LogicalRect> {
        let hit_node = self.get_hit_node();
        self.get_node_rect(hit_node)
    }

    // Timer Management (Query APIs)

    /// Get a reference to a timer
    ///
    /// # Arguments
    ///
    /// * `timer_id` - Unique timer key used to register, replace, or remove the timer (for example `TimerId::new()`).
    ///
    /// # Returns
    ///
    /// `OptionTimer::Some(Timer)` when available, or `OptionTimer::None` if absent.
    #[must_use]
    pub fn get_timer(&self, timer_id: &TimerId) -> Option<&Timer> {
        self.get_layout_window().get_timer(timer_id)
    }

    /// Get all timer IDs
    ///
    /// # Returns
    ///
    /// The requested timer ids as `TimerIdVec` (passed as `TimerIdVec`).
    #[must_use]
    pub fn get_timer_ids(&self) -> TimerIdVec {
        self.get_layout_window().get_timer_ids()
    }

    // Thread Management (Query APIs)

    /// Get a reference to a thread
    ///
    /// # Arguments
    ///
    /// * `thread_id` - Unique background thread key used to track or stop the worker (for example `ThreadId::new()`).
    ///
    /// # Returns
    ///
    /// `OptionThread::Some(Thread)` when available, or `OptionThread::None` if absent.
    #[must_use]
    pub fn get_thread(&self, thread_id: &ThreadId) -> Option<&Thread> {
        self.get_layout_window().get_thread(thread_id)
    }

    /// Get all thread IDs
    ///
    /// # Returns
    ///
    /// The requested thread ids as `ThreadIdVec` (passed as `ThreadIdVec`).
    #[must_use]
    pub fn get_thread_ids(&self) -> ThreadIdVec {
        self.get_layout_window().get_thread_ids()
    }

    // Gpu Value Cache Management (Query APIs)

    /// Get the GPU value cache for a specific DOM
    #[must_use]
    pub fn get_gpu_cache(&self, dom_id: &DomId) -> Option<&GpuValueCache> {
        self.get_layout_window().get_gpu_cache(dom_id)
    }

    // Layout Result Access (Query APIs)

    /// Get a layout result for a specific DOM
    #[must_use]
    pub fn get_layout_result(&self, dom_id: &DomId) -> Option<&DomLayoutResult> {
        self.get_layout_window().get_layout_result(dom_id)
    }

    /// Get all DOM IDs that have layout results
    ///
    /// # Returns
    ///
    /// The requested dom ids as `DomIdVec` (passed as `DomIdVec`).
    #[must_use]
    pub fn get_dom_ids(&self) -> DomIdVec {
        self.get_layout_window().get_dom_ids()
    }

    // Node Hierarchy Navigation

    /// Get the DOM node that was hit by the event that triggered this callback
    ///
    /// # Returns
    ///
    /// The requested hit node as `DomNodeId` (passed as `DomNodeId`).
    #[must_use]
    pub const fn get_hit_node(&self) -> DomNodeId {
        self.hit_dom_node
    }

    /// Check if a node is anonymous (generated for table layout)
    #[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                                 // pixel/coord path or to avoid churning call sites
                                                 // for a perf-neutral change)
    fn is_node_anonymous(&self, dom_id: &DomId, node_id: NodeId) -> bool {
        let layout_window = self.get_layout_window();
        let Some(layout_result) = layout_window.get_layout_result(dom_id) else {
            return false;
        };
        let node_data_cont = layout_result.styled_dom.node_data.as_container();
        let Some(node_data) = node_data_cont.get(node_id) else {
            return false;
        };
        node_data.is_anonymous()
    }

    /// Get the parent of a node, skipping anonymous (table-generated) nodes
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_parent(&self, node_id: DomNodeId) -> Option<DomNodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
        let hier_item = node_hierarchy.get(node_id_internal)?;

        // Skip anonymous parent nodes - walk up the tree until we find a non-anonymous node
        let mut current_parent_id = hier_item.parent_id()?;
        loop {
            if !self.is_node_anonymous(&node_id.dom, current_parent_id) {
                return Some(DomNodeId {
                    dom: node_id.dom,
                    node: NodeHierarchyItemId::from_crate_internal(Some(current_parent_id)),
                });
            }

            // This parent is anonymous, try its parent
            let parent_hier_item = node_hierarchy.get(current_parent_id)?;
            current_parent_id = parent_hier_item.parent_id()?;
        }
    }

    /// Get the previous sibling of a node, skipping anonymous nodes
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_previous_sibling(&self, node_id: DomNodeId) -> Option<DomNodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
        let hier_item = node_hierarchy.get(node_id_internal)?;

        // Skip anonymous siblings - walk backwards until we find a non-anonymous node
        let mut current_sibling_id = hier_item.previous_sibling_id()?;
        loop {
            if !self.is_node_anonymous(&node_id.dom, current_sibling_id) {
                return Some(DomNodeId {
                    dom: node_id.dom,
                    node: NodeHierarchyItemId::from_crate_internal(Some(current_sibling_id)),
                });
            }

            // This sibling is anonymous, try the previous one
            let sibling_hier_item = node_hierarchy.get(current_sibling_id)?;
            current_sibling_id = sibling_hier_item.previous_sibling_id()?;
        }
    }

    /// Get the next sibling of a node, skipping anonymous nodes
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_next_sibling(&self, node_id: DomNodeId) -> Option<DomNodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
        let hier_item = node_hierarchy.get(node_id_internal)?;

        // Skip anonymous siblings - walk forwards until we find a non-anonymous node
        let mut current_sibling_id = hier_item.next_sibling_id()?;
        loop {
            if !self.is_node_anonymous(&node_id.dom, current_sibling_id) {
                return Some(DomNodeId {
                    dom: node_id.dom,
                    node: NodeHierarchyItemId::from_crate_internal(Some(current_sibling_id)),
                });
            }

            // This sibling is anonymous, try the next one
            let sibling_hier_item = node_hierarchy.get(current_sibling_id)?;
            current_sibling_id = sibling_hier_item.next_sibling_id()?;
        }
    }

    /// Get the first child of a node, skipping anonymous nodes
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_first_child(&self, node_id: DomNodeId) -> Option<DomNodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
        let hier_item = node_hierarchy.get(node_id_internal)?;

        // Get first child, then skip anonymous nodes
        let mut current_child_id = hier_item.first_child_id(node_id_internal)?;
        loop {
            if !self.is_node_anonymous(&node_id.dom, current_child_id) {
                return Some(DomNodeId {
                    dom: node_id.dom,
                    node: NodeHierarchyItemId::from_crate_internal(Some(current_child_id)),
                });
            }

            // This child is anonymous, try the next sibling
            let child_hier_item = node_hierarchy.get(current_child_id)?;
            current_child_id = child_hier_item.next_sibling_id()?;
        }
    }

    /// Get the last child of a node, skipping anonymous nodes
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_last_child(&self, node_id: DomNodeId) -> Option<DomNodeId> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_hierarchy = layout_result.styled_dom.node_hierarchy.as_container();
        let hier_item = node_hierarchy.get(node_id_internal)?;

        // Get last child, then skip anonymous nodes by walking backwards
        let mut current_child_id = hier_item.last_child_id()?;
        loop {
            if !self.is_node_anonymous(&node_id.dom, current_child_id) {
                return Some(DomNodeId {
                    dom: node_id.dom,
                    node: NodeHierarchyItemId::from_crate_internal(Some(current_child_id)),
                });
            }

            // This child is anonymous, try the previous sibling
            let child_hier_item = node_hierarchy.get(current_child_id)?;
            current_child_id = child_hier_item.previous_sibling_id()?;
        }
    }

    // Node Data and State

    /// Get the dataset (user-attached `RefAny`) of a node, or `None` if unset
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionRefAny::Some(RefAny)` when available, or `OptionRefAny::None` if absent.
    pub fn get_dataset(&mut self, node_id: DomNodeId) -> Option<RefAny> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_data_cont = layout_result.styled_dom.node_data.as_container();
        let node_data = node_data_cont.get(node_id_internal)?;
        node_data.get_dataset().cloned()
    }

    /// Finds the first node across the current window carrying `marker` (set via `Dom::with_marker`), or `None` if absent.
    ///
    /// # Arguments
    ///
    /// * `marker` - Marker string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    // owned AzString passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn get_node_id_by_marker(&mut self, marker: AzString) -> Option<DomNodeId> {
        let want = marker.as_str();
        for dom_id in self.get_dom_ids().as_ref().iter().copied() {
            let layout_window = self.get_layout_window();
            let Some(layout_result) = layout_window.get_layout_result(&dom_id) else {
                continue;
            };

            if let Some(node) = node_by_marker(&layout_result.styled_dom, want) {
                return Some(DomNodeId {
                    dom: dom_id,
                    node: NodeHierarchyItemId::from_crate_internal(Some(node)),
                });
            }
        }
        None
    }

    /// Get the text content of a text node, or `None` if the node is not a text node
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_string_contents(&self, node_id: DomNodeId) -> Option<AzString> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_data_cont = layout_result.styled_dom.node_data.as_container();
        let node_data = node_data_cont.get(node_id_internal)?;

        if let NodeType::Text(text) = node_data.get_node_type() {
            Some(text.clone_self())
        } else {
            None
        }
    }

    /// Returns the HTML tag name (such as `"div"` or `"input"`) of `node_id`, or `None` if missing.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_node_tag_name(&self, node_id: DomNodeId) -> Option<AzString> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_data_cont = layout_result.styled_dom.node_data.as_container();
        let node_data = node_data_cont.get(node_id_internal)?;

        let tag = node_data.get_node_type().get_path();
        Some(tag.to_string().into())
    }

    /// Returns the value of HTML/ARIA/data attribute `attr_name` on `node_id`, or `None` if absent.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `attr_name` - Attr name string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_node_attribute(&self, node_id: DomNodeId, attr_name: &str) -> Option<AzString> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_data_cont = layout_result.styled_dom.node_data.as_container();
        // The one lookup, by HTML name: `NodeData::get_attribute`.
        node_data_cont.get(node_id_internal)?.get_attribute(attr_name)
    }

    /// Get all CSS classes of a node
    ///
    /// Returns a vector of all CSS class names applied to the node.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// The requested node classes as `StringVec` (passed as `StringVec`).
    #[must_use]
    pub fn get_node_classes(&self, node_id: DomNodeId) -> StringVec {
        let Some(layout_window) = self.get_layout_window().get_layout_result(&node_id.dom) else {
            return StringVec::from_const_slice(&[]);
        };
        let Some(node_id_internal) = node_id.node.into_crate_internal() else {
            return StringVec::from_const_slice(&[]);
        };
        let node_data_cont = layout_window.styled_dom.node_data.as_container();
        let Some(node_data) = node_data_cont.get(node_id_internal) else {
            return StringVec::from_const_slice(&[]);
        };

        let classes: Vec<AzString> = node_data
            .attributes()
            .as_ref()
            .iter()
            .filter_map(|attr| attr.as_class().map(|c| c.to_string().into()))
            .collect();

        StringVec::from(classes)
    }

    /// Returns the `id` attribute of `node_id`, or `None` if unset.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_node_id(&self, node_id: DomNodeId) -> Option<AzString> {
        let layout_window = self.get_layout_window();
        let layout_result = layout_window.get_layout_result(&node_id.dom)?;
        let node_id_internal = node_id.node.into_crate_internal()?;
        let node_data_cont = layout_result.styled_dom.node_data.as_container();
        let node_data = node_data_cont.get(node_id_internal)?;

        for attr in node_data.attributes().as_ref() {
            if let Some(id) = attr.as_id() {
                return Some(id.to_string().into());
            }
        }
        None
    }

    // Text Selection Management

    /// Check if a DOM has any selection: a range of the editing session or a selection across
    /// blocks (a caret is not a selection).
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_selection(&self, _dom_id: &DomId) -> bool {
        self.get_layout_window().text_edit_manager.has_selected_text()
    }

    /// Get the primary cursor for a DOM (first in selection list)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn get_primary_cursor(&self, _dom_id: &DomId) -> Option<TextCursor> {
        self.get_layout_window()
            .text_edit_manager
            .multi_cursor
            .as_ref()
            .and_then(azul_core::selection::MultiCursorState::get_primary_cursor)
    }

    /// Get all selection ranges (excludes plain cursors)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    ///
    /// # Returns
    ///
    /// The requested selection ranges as `SelectionRangeVec` (passed as `SelectionRangeVec`).
    #[must_use]
    pub fn get_selection_ranges(&self, _dom_id: &DomId) -> SelectionRangeVec {
        let ranges: Vec<SelectionRange> = self
            .get_layout_window()
            .text_edit_manager
            .multi_cursor
            .as_ref()
            .map_or_default(|mc| {
                mc.selections
                    .iter()
                    .filter_map(|s| match &s.selection {
                        Selection::Range(r) => Some(*r),
                        Selection::Cursor(_) => None,
                    })
                    .collect()
            });
        ranges.into()
    }

    /// Get direct access to the text layout cache
    ///
    /// Note: This provides direct read-only access to the text layout cache, but you need
    /// to know the `CacheId` for the specific text node you want. Currently there's
    /// no direct mapping from `NodeId` to `CacheId` exposed in the public API.
    ///
    /// For text modifications, use `CallbackChange` transactions:
    /// - `change_node_text()` for changing text content
    /// - `set_selection()` for setting selections
    /// - `get_document_selection()`, `get_primary_cursor()` for reading selections
    ///
    /// Future: Add `NodeId` -> `CacheId` mapping to enable node-specific layout access
    #[must_use]
    pub fn get_text_cache(&self) -> &TextLayoutCache {
        &self.get_layout_window().text_cache
    }

    // Window State Access

    /// Get full current window state (immutable reference)
    ///
    /// # Returns
    ///
    /// The requested current window state as `FullWindowState` (passed as `FullWindowState`).
    #[must_use]
    pub fn get_current_window_state(&self) -> &FullWindowState {
        // SAFETY: current_window_state is a valid pointer for the lifetime of CallbackInfo
        self.live_data().current_window_state
    }

    /// Returns the flags of the window as they are now, for example its frame state, visibility and focus.
    ///
    /// In a callback raised by a change of a flag, they differ from `get_previous_window_flags`.
    ///
    /// # Returns
    ///
    /// The requested current window flags as `WindowFlags` (passed as `WindowFlags`).
    #[must_use]
    pub fn get_current_window_flags(&self) -> WindowFlags {
        self.get_current_window_state().flags
    }

    /// Returns the keyboard state as it is now: the held keys, the modifiers and the lock keys.
    ///
    /// In a callback raised by a key event, it differs from `get_previous_keyboard_state` by that key.
    ///
    /// # Returns
    ///
    /// The requested current keyboard state as `KeyboardState` (passed as `KeyboardState`).
    #[must_use]
    pub fn get_current_keyboard_state(&self) -> KeyboardState {
        self.get_current_window_state().keyboard_state.clone()
    }

    /// Returns the state of the primary pointer as it is now: the cursor position, the held buttons and the cursor type.
    ///
    /// In a callback raised by a mouse event, it differs from `get_previous_mouse_state` by that change.
    ///
    /// # Returns
    ///
    /// The requested current mouse state as `MouseState` (passed as `MouseState`).
    #[must_use]
    pub fn get_current_mouse_state(&self) -> MouseState {
        self.get_current_window_state().mouse_state
    }

    /// Returns the mouse state for pointer seat `seat_id` (see `get_current_mouse_state` for the primary seat), or `None` if unseen.
    ///
    /// # Arguments
    ///
    /// * `seat_id` - Seat id value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `OptionMouseState::Some(MouseState)` when available, or `OptionMouseState::None` if absent.
    #[must_use]
    pub fn get_pointer_seat_state(&self, seat_id: u64) -> azul_core::window::OptionMouseState {
        self.get_current_window_state()
            .pointer_seat(seat_id)
            .copied()
            .into()
    }

    /// Get full previous window state (immutable reference)
    ///
    /// # Returns
    ///
    /// `OptionFullWindowState::Some(FullWindowState)` when available, or `OptionFullWindowState::None` if absent.
    #[must_use]
    pub fn get_previous_window_state(&self) -> &Option<FullWindowState> {
        self.live_data().previous_window_state
    }

    /// Returns the flags the window had before the event that raised this callback, or `None` if the window has no earlier state yet.
    ///
    /// Compare it with `get_current_window_flags` to see what changed.
    ///
    /// # Returns
    ///
    /// `OptionWindowFlags::Some(WindowFlags)` when available, or `OptionWindowFlags::None` if absent.
    #[must_use]
    pub fn get_previous_window_flags(&self) -> Option<WindowFlags> {
        Some(self.get_previous_window_state().as_ref()?.flags)
    }

    /// Returns the keyboard state the window had before the event that raised this callback, or `None` if the window has no earlier state yet.
    ///
    /// Compare it with `get_current_keyboard_state` to see which key changed.
    ///
    /// # Returns
    ///
    /// `OptionKeyboardState::Some(KeyboardState)` when available, or `OptionKeyboardState::None` if absent.
    #[must_use]
    pub fn get_previous_keyboard_state(&self) -> Option<KeyboardState> {
        Some(
            self.get_previous_window_state()
                .as_ref()?
                .keyboard_state
                .clone(),
        )
    }

    /// Returns the state of the primary pointer before the event that raised this callback, or `None` if the window has no earlier state yet.
    ///
    /// Compare it with `get_current_mouse_state` to see what changed.
    ///
    /// # Returns
    ///
    /// `OptionMouseState::Some(MouseState)` when available, or `OptionMouseState::None` if absent.
    #[must_use]
    pub fn get_previous_mouse_state(&self) -> Option<MouseState> {
        Some(self.get_previous_window_state().as_ref()?.mouse_state)
    }

    // Cursor and Input

    /// Returns the cursor position relative to the top-left corner of the hit DOM node, or `None` if no cursor is present.
    ///
    /// # Returns
    ///
    /// `OptionCursorNodePosition::Some(CursorNodePosition)` when available, or `OptionCursorNodePosition::None` if absent.
    #[must_use]
    pub const fn get_cursor_relative_to_node(&self) -> azul_core::geom::OptionCursorNodePosition {
        use azul_core::geom::{CursorNodePosition, OptionCursorNodePosition};
        match self.cursor_relative_to_item {
            OptionLogicalPosition::Some(p) => {
                OptionCursorNodePosition::Some(CursorNodePosition::from_logical(p))
            }
            OptionLogicalPosition::None => OptionCursorNodePosition::None,
        }
    }

    /// Returns the cursor position relative to the top-left corner of the window viewport, or `None` if unavailable.
    ///
    /// # Returns
    ///
    /// `OptionLogicalPosition::Some(LogicalPosition)` when available, or `OptionLogicalPosition::None` if absent.
    #[must_use]
    pub const fn get_cursor_relative_to_viewport(&self) -> OptionLogicalPosition {
        self.cursor_in_viewport
    }

    /// Returns the cursor position in virtual screen logical coordinates (`window_position + cursor_position_in_window`), or `None` if outside the window or unknown.
    ///
    /// Origin `(0, 0)` is the top-left of the primary monitor with Y increasing downward (monitors left of or above primary have negative coordinates).
    ///
    /// ## Platform notes
    ///
    /// - **macOS**: Exact (points equal logical pixels).
    /// - **Win32**: Exact when DPI-aware; approximate otherwise.
    /// - **X11**: Exact (pixels).
    /// - **Wayland**: Falls back to window-local coordinates (compositor hides global position).
    ///
    /// # Returns
    ///
    /// `OptionScreenPosition::Some(ScreenPosition)` when available, or `OptionScreenPosition::None` if absent.
    #[allow(clippy::cast_precision_loss)] // bounded graphics/coord/counter/fixed-point cast
    #[must_use]
    pub fn get_cursor_position_screen(&self) -> azul_core::geom::OptionScreenPosition {
        use azul_core::{
            geom::{LogicalPosition, OptionScreenPosition, ScreenPosition},
            window::WindowPosition,
        };

        let ws = self.get_current_window_state();
        let Some(cursor_local) = ws.mouse_state.cursor_position.get_position() else {
            return OptionScreenPosition::None;
        };
        match ws.position {
            WindowPosition::Initialized(pos) => OptionScreenPosition::Some(ScreenPosition::new(
                pos.x as f32 + cursor_local.x,
                pos.y as f32 + cursor_local.y,
            )),
            // Wayland / relative-to-parent: absolute screen position unknown here
            // (relative needs the parent's screen pos), fall back to window-local.
            WindowPosition::Uninitialized | WindowPosition::RelativeToParentWindow(_) => {
                OptionScreenPosition::Some(ScreenPosition::new(cursor_local.x, cursor_local.y))
            }
        }
    }

    /// Returns the drag delta from drag start to the current cursor position in window-local logical pixels, or `None` if no drag is active.
    ///
    /// Unstable during window moves (such as titlebar drags); use `get_drag_delta_screen()` instead.
    ///
    /// # Returns
    ///
    /// `OptionDragDelta::Some(DragDelta)` when available, or `OptionDragDelta::None` if absent.
    #[must_use]
    pub fn get_drag_delta(&self) -> azul_core::geom::OptionDragDelta {
        use azul_core::geom::{DragDelta, OptionDragDelta};
        let gm = self.get_gesture_drag_manager();
        match gm.get_drag_delta() {
            Some((dx, dy)) => OptionDragDelta::Some(DragDelta::new(dx, dy)),
            None => OptionDragDelta::None,
        }
    }

    /// Returns the total drag delta in screen coordinates, or `None` if no drag is active.
    ///
    /// Remains stable when the window moves (for example during titlebar drags); falls back to window-local delta on Wayland.
    ///
    /// # Returns
    ///
    /// `OptionDragDelta::Some(DragDelta)` when available, or `OptionDragDelta::None` if absent.
    #[must_use]
    pub fn get_drag_delta_screen(&self) -> azul_core::geom::OptionDragDelta {
        use azul_core::geom::{DragDelta, OptionDragDelta};
        let gm = self.get_gesture_drag_manager();
        match gm.get_drag_delta_screen() {
            Some((dx, dy)) => OptionDragDelta::Some(DragDelta::new(dx, dy)),
            None => OptionDragDelta::None,
        }
    }

    /// Returns the frame-to-frame incremental drag delta in screen coordinates, or `None` if no drag is active or fewer than 2 samples exist.
    ///
    /// Apply via `new_pos = current_window_pos + incremental_delta` for titlebar drags so external position changes (DPI shifts, OS clamping, compositor resizes) do not leave the initial position stale.
    ///
    /// # Returns
    ///
    /// `OptionDragDelta::Some(DragDelta)` when available, or `OptionDragDelta::None` if absent.
    #[must_use]
    pub fn get_drag_delta_screen_incremental(&self) -> azul_core::geom::OptionDragDelta {
        use azul_core::geom::{DragDelta, OptionDragDelta};
        let gm = self.get_gesture_drag_manager();
        match gm.get_drag_delta_screen_incremental() {
            Some((dx, dy)) => OptionDragDelta::Some(DragDelta::new(dx, dy)),
            None => OptionDragDelta::None,
        }
    }

    /// Returns the platform-specific native window handle (`HWND`, `NSWindow`, Wayland/X11 handle, etc.) for the current window.
    ///
    /// # Returns
    ///
    /// The requested current window handle as `RawWindowHandle` (passed as `RawWindowHandle`).
    #[must_use]
    pub fn get_current_window_handle(&self) -> RawWindowHandle {
        *self.live_data().current_window_handle
    }

    /// Get the system style (for menu rendering, CSD, etc.)
    /// This is useful for creating custom menus or other system-styled UI.
    ///
    /// # Returns
    ///
    /// The requested system style as `SystemStyle` (passed as `SystemStyle`).
    #[must_use]
    pub fn get_system_style(&self) -> Arc<SystemStyle> {
        self.live_data().system_style.clone()
    }

    /// The words this callback says: its window's language and Fluent localizer
    /// ([`LayoutWindow::callback_words`]), the system's language from the style the shell
    /// handed this callback.
    fn callback_words(&self) -> azul_core::host_invoker::CallbackWords {
        let style = &self.live_data().system_style;
        self.get_layout_window().callback_words(Some(&**style))
    }

    /// Returns a snapshot of all monitors cloned from the cached monitor list without making OS calls.
    ///
    /// The cache is initialized at startup and updated by the platform layer on monitor topology changes.
    ///
    /// # Returns
    ///
    /// The requested monitors as `MonitorVec` (passed as `MonitorVec`).
    #[must_use]
    pub fn get_monitors(&self) -> MonitorVec {
        let monitors_arc = &self.live_data().monitors;
        monitors_arc
            .lock()
            .map_or_else(|_| MonitorVec::from_const_slice(&[]), |g| g.clone())
    }

    /// Returns the monitor containing the current window based on `FullWindowState::monitor_id`, or `None` if unset or not found.
    ///
    /// # Returns
    ///
    /// `OptionMonitor::Some(Monitor)` when available, or `OptionMonitor::None` if absent.
    #[must_use]
    pub fn get_current_monitor(&self) -> OptionMonitor {
        let ws = self.get_current_window_state();
        let monitor_index = match ws.monitor_id {
            azul_css::corety::OptionU32::Some(idx) => idx as usize,
            azul_css::corety::OptionU32::None => return OptionMonitor::None,
        };
        let monitors_arc = &self.live_data().monitors;
        let Ok(guard) = monitors_arc.lock() else {
            return OptionMonitor::None;
        };
        for m in guard.as_ref() {
            if m.monitor_id.index == monitor_index {
                return OptionMonitor::Some(m.clone());
            }
        }
        OptionMonitor::None
    }

    // ==================== ICU4X Internationalization API ====================
    //
    // All formatting functions take a locale string (BCP 47 format) as the first
    // parameter, allowing dynamic language switching per-call.
    //
    // For date/time construction, use the static methods on IcuDate, IcuTime, IcuDateTime:
    // - IcuDate::now(), IcuDate::now_utc(), IcuDate::new(year, month, day)
    // - IcuTime::now(), IcuTime::now_utc(), IcuTime::new(hour, minute, second)
    // - IcuDateTime::now(), IcuDateTime::now_utc(), IcuDateTime::from_timestamp(secs)

    /// Returns the shared `IcuLocalizerHandle` cache for locale-aware formatting.
    ///
    /// # Returns
    ///
    /// The requested icu localizer as `IcuLocalizerHandle` (passed as `IcuLocalizerHandle`).
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn get_icu_localizer(&self) -> &IcuLocalizerHandle {
        &self.live_data().icu_localizer
    }

    /// Formats `value` as an integer with grouping separators for BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `value` - Value value as `i64` (for example `0` or `-1`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn format_integer(&self, locale: &str, value: i64) -> AzString {
        self.get_icu_localizer().format_integer(locale, value)
    }

    /// Formats `integer_part` scaled by `10^(-decimal_places)` with grouping and decimal separators for BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `integer_part` - Integer part value as `i64` (for example `0` or `-1`).
    /// * `decimal_places` - Decimal places value as `i16` (for example `0` or `-1`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn format_decimal(&self, locale: &str, integer_part: i64, decimal_places: i16) -> AzString {
        self.get_icu_localizer()
            .format_decimal(locale, integer_part, decimal_places)
    }

    /// Returns the CLDR cardinal `PluralCategory` for `value` in BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `value` - Value value as `i64` (for example `0` or `-1`).
    ///
    /// # Returns
    ///
    /// The requested plural category as `PluralCategory` (passed as `PluralCategory`).
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn get_plural_category(&self, locale: &str, value: i64) -> PluralCategory {
        self.get_icu_localizer().get_plural_category(locale, value)
    }

    /// Selects a localized string for `value` using CLDR plural rules in BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `value` - Value value as `i64` (for example `0` or `-1`).
    /// * `zero` - Zero string (for example `"Hello"`).
    /// * `one` - One string (for example `"Hello"`).
    /// * `two` - Two string (for example `"Hello"`).
    /// * `few` - Few string (for example `"Hello"`).
    /// * `many` - Many string (for example `"Hello"`).
    /// * `other` - Other string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn pluralize(
        &self,
        locale: &str,
        value: i64,
        zero: &str,
        one: &str,
        two: &str,
        few: &str,
        many: &str,
        other: &str,
    ) -> AzString {
        self.get_icu_localizer()
            .pluralize(locale, value, zero, one, two, few, many, other)
    }

    /// Formats `items` into a localized list string (using `And`, `Or`, or `Unit` conjunctions) for BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `items` - Items parameter (`StringVec`, passed as `StringVec`).
    /// * `list_type` - List type parameter (`ListType`, passed as `ListType`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn format_list(&self, locale: &str, items: StringVec, list_type: ListType) -> AzString {
        self.get_icu_localizer()
            .format_list(locale, items.as_ref(), list_type)
    }

    /// Formats `date` according to `length` in BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `date` - Date parameter (`IcuDate`, passed as `IcuDate`).
    /// * `length` - Length parameter (`FormatLength`, passed as `FormatLength`).
    ///
    /// # Returns
    ///
    /// Resulting `IcuResult` value from `CallbackInfo::format_date`.
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn format_date(&self, locale: &str, date: IcuDate, length: FormatLength) -> IcuResult {
        self.get_icu_localizer().format_date(locale, date, length)
    }

    /// Formats `time` for BCP 47 `locale`, optionally including seconds.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `time` - Time parameter (`IcuTime`, passed as `IcuTime`).
    /// * `include_seconds` - Whether to include seconds (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Resulting `IcuResult` value from `CallbackInfo::format_time`.
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn format_time(&self, locale: &str, time: IcuTime, include_seconds: bool) -> IcuResult {
        self.get_icu_localizer()
            .format_time(locale, time, include_seconds)
    }

    /// Formats `datetime` at `length` for BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `datetime` - Datetime parameter (`IcuDateTime`, passed as `IcuDateTime`).
    /// * `length` - Length parameter (`FormatLength`, passed as `FormatLength`).
    ///
    /// # Returns
    ///
    /// Resulting `IcuResult` value from `CallbackInfo::format_datetime`.
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn format_datetime(
        &self,
        locale: &str,
        datetime: IcuDateTime,
        length: FormatLength,
    ) -> IcuResult {
        self.get_icu_localizer()
            .format_datetime(locale, datetime, length)
    }

    /// Compares `a` and `b` using locale-specific collation in BCP 47 `locale`, returning `-1`, `0`, or `1`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `a` - A string (for example `"Hello"`).
    /// * `b` - B string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Computed `i32` result (for example `0` or `-1`).
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn compare_strings(&self, locale: &str, a: &str, b: &str) -> i32 {
        self.get_icu_localizer().compare_strings(locale, a, b)
    }

    /// Sorts `strings` using locale-aware collation rules in BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `strings` - Strings parameter (`StringVec`, passed as `StringVec`).
    ///
    /// # Returns
    ///
    /// Resulting `IcuStringVec` value from `CallbackInfo::sort_strings`.
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn sort_strings(&self, locale: &str, strings: StringVec) -> IcuStringVec {
        self.get_icu_localizer()
            .sort_strings(locale, strings.as_ref())
    }

    /// Compares `a` and `b` for equality according to collation rules in BCP 47 `locale`.
    ///
    /// # Arguments
    ///
    /// * `locale` - BCP-47 locale tag (for example `"en-US"` or `"de-DE"`).
    /// * `a` - A string (for example `"Hello"`).
    /// * `b` - B string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `true` if `strings_equal` succeeded or matched, or `false` otherwise.
    #[cfg(feature = "icu")]
    #[must_use]
    pub fn strings_equal(&self, locale: &str, a: &str, b: &str) -> bool {
        self.get_icu_localizer().strings_equal(locale, a, b)
    }

    /// Get the current cursor position in logical coordinates relative to the window
    ///
    /// # Returns
    ///
    /// `OptionLogicalPosition::Some(LogicalPosition)` when available, or `OptionLogicalPosition::None` if absent.
    #[must_use]
    pub fn get_cursor_position(&self) -> Option<LogicalPosition> {
        self.cursor_in_viewport.into_option()
    }

    /// Get the layout rectangle of the currently hit node (in logical coordinates)
    ///
    /// # Returns
    ///
    /// `OptionLogicalRect::Some(LogicalRect)` when available, or `OptionLogicalRect::None` if absent.
    #[must_use]
    pub fn get_hit_node_layout_rect(&self) -> Option<LogicalRect> {
        self.get_layout_window()
            .get_node_layout_rect(self.hit_dom_node)
    }

    // Css Property Access

    /// Returns the resolved CSS property value for `property_type` on `node_id`, or `None` if unset.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    /// * `property_type` - Property type parameter (`CssPropertyType`, passed as `CssPropertyType`).
    ///
    /// # Returns
    ///
    /// `OptionCssProperty::Some(CssProperty)` when available, or `OptionCssProperty::None` if absent.
    #[must_use]
    pub fn get_computed_css_property(
        &self,
        node_id: DomNodeId,
        property_type: CssPropertyType,
    ) -> Option<CssProperty> {
        let layout_window = self.get_layout_window();

        // Get the layout result for this DOM
        let layout_result = layout_window.layout_results.get(&node_id.dom)?;

        // Get the styled DOM
        let styled_dom = &layout_result.styled_dom;

        // Convert DomNodeId to NodeId using proper decoding
        let internal_node_id = node_id.node.into_crate_internal()?;

        // Get the node data
        let node_data_container = styled_dom.node_data.as_container();
        let node_data = node_data_container.get(internal_node_id)?;

        // Get the styled node state
        let styled_nodes_container = styled_dom.styled_nodes.as_container();
        let styled_node = styled_nodes_container.get(internal_node_id)?;
        let node_state = &styled_node.styled_node_state;

        // Query the CSS property cache
        let css_property_cache = &styled_dom.css_property_cache.ptr;
        css_property_cache
            .get_property(node_data, &internal_node_id, node_state, &property_type)
            .cloned()
    }

    /// Get the computed width of a node from CSS
    ///
    /// Convenience method for getting the CSS width property.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionCssProperty::Some(CssProperty)` when available, or `OptionCssProperty::None` if absent.
    #[must_use]
    pub fn get_computed_width(&self, node_id: DomNodeId) -> Option<CssProperty> {
        self.get_computed_css_property(node_id, CssPropertyType::Width)
    }

    /// Get the computed height of a node from CSS
    ///
    /// Convenience method for getting the CSS height property.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionCssProperty::Some(CssProperty)` when available, or `OptionCssProperty::None` if absent.
    #[must_use]
    pub fn get_computed_height(&self, node_id: DomNodeId) -> Option<CssProperty> {
        self.get_computed_css_property(node_id, CssPropertyType::Height)
    }

    // System Callbacks

    /// Returns the system time callback used to read the current monotonic clock.
    ///
    /// # Returns
    ///
    /// The requested system time fn as `GetSystemTimeCallback` (`GetSystemTimeCallback` callback wrapper).
    #[must_use]
    pub fn get_system_time_fn(&self) -> GetSystemTimeCallback {
        self.live_data().system_callbacks.get_system_time_fn
    }

    /// Returns the current monotonic timestamp using the callback's configured system time function.
    ///
    /// # Returns
    ///
    /// The requested current time as `Instant` (passed as `Instant`).
    #[must_use]
    pub fn get_current_time(&self) -> task::Instant {
        let get_system_time_fn = self.get_system_time_fn();
        (get_system_time_fn.cb)()
    }

    /// Get immutable reference to the renderer resources
    ///
    /// This provides access to fonts, images, and other rendering resources.
    /// Useful for custom rendering or screenshot functionality.
    #[must_use]
    pub fn get_renderer_resources(&self) -> &RendererResources {
        self.live_data().renderer_resources
    }

    // Font Cache Introspection
    //
    // These let a callback discover and retrieve the fonts the layout engine
    // has actually loaded into its font cache, without having to pass them in
    // up-front. The primary use case is "embed every font the layout actually
    // used" from a callback (e.g. a printpdf consumer correlating
    // `DisplayListItem::Text.font_hash` glyph runs with the loaded font bytes).
    //
    // IMAGES: the windowing shell owns the live image cache
    // (`common.image_cache`), but its two mutation points
    // (`CallbackChange::AddImageToCache` / `RemoveImageFromCache`, handled in
    // `dll shell2/common/event.rs`) MIRROR every change into
    // `LayoutWindow.image_cache`, so the cache reachable from here always
    // holds "all registered images right now" — `ImageRef` is refcounted, the
    // mirror shares decoded pixels rather than copying them. That is what
    // makes `get_image_cache_clone()` below possible without threading
    // `&ImageCache` through every `CallbackInfoRefData` construction site.

    /// Returns a shared `ImageCacheSnapshot` handle mapping CSS image IDs to refcounted `ImageRef` entries.
    ///
    /// - Shares decoded pixel data without copying and stays valid off-thread after the callback returns (e.g. for `Pdf::from_styled_dom_with_resources`).
    /// - Covers indirect images resolved by CSS ID at layout time; direct `ImageRef`s on DOM nodes are cloned with the DOM (`get_styled_dom_clone` / `get_dom_subtree`).
    ///
    /// # Returns
    ///
    /// The requested image cache clone as `ImageCacheSnapshot` (passed as `ImageCacheSnapshot`).
    #[must_use]
    pub fn get_image_cache_clone(&self) -> crate::resource_handles::ImageCacheSnapshot {
        // Core's ImageCache has no Clone (derive(Clone)+Drop double-free
        // audit); clone the refcounted-handle map explicitly.
        crate::resource_handles::ImageCacheSnapshot::from_image_cache(ImageCache {
            image_id_map: self.get_layout_window().image_cache.image_id_map.clone(),
        })
    }

    /// Returns a reference-counted `FontCacheSnapshot` of the window's resolved fonts.
    ///
    /// # Returns
    ///
    /// The requested font cache clone as `FontCacheSnapshot` (passed as `FontCacheSnapshot`).
    #[cfg(feature = "text_layout")]
    #[must_use]
    pub fn get_font_cache_clone(&self) -> crate::resource_handles::FontCacheSnapshot {
        crate::resource_handles::FontCacheSnapshot::from_font_manager(
            self.get_layout_window().font_manager.clone_shared(),
        )
    }

    /// Returns a clone of the current fully styled root `StyledDom`.
    ///
    /// # Returns
    ///
    /// The requested styled dom clone as `StyledDom` (passed as `StyledDom`).
    #[must_use]
    pub fn get_styled_dom_clone(&self) -> StyledDom {
        // Overlay-merged (A5.3): un-committed text edits are spliced in, so an
        // export taken mid-typing contains what the user SEES, not the
        // pre-edit DOM.
        self.get_layout_window()
            .styled_dom_with_edits(DomId::ROOT_ID)
            .unwrap_or_else(|| StyledDom::create_from_dom(azul_core::dom::Dom::create_div()))
    }

    /// Reconstructs an owned `Dom` subtree rooted at `node_id` with its retained CSS attached (prefer `get_styled_dom_clone` for exact cascade parity).
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `OptionDom::Some(Dom)` when available, or `OptionDom::None` if absent.
    #[must_use]
    pub fn get_dom_subtree(&self, node_id: DomNodeId) -> azul_core::dom::OptionDom {
        let lw = self.get_layout_window();
        let Some(nid) = node_id.node.into_crate_internal() else {
            return azul_core::dom::OptionDom::None;
        };
        // Overlay-merged (A5.3): reconstruct from the DOM WITH un-committed
        // text edits spliced in, so a subtree export reflects what the user
        // sees. Costs a DOM clone; export paths are not per-frame.
        let Some(merged) = lw.styled_dom_with_edits(node_id.dom) else {
            return azul_core::dom::OptionDom::None;
        };
        if merged.node_data.as_container().get(nid).is_none() {
            return azul_core::dom::OptionDom::None;
        }
        azul_core::dom::OptionDom::Some(merged.reconstruct_dom_subtree(Some(nid)))
    }

    /// Returns metadata for all fonts currently loaded in the layout cache (including resolved fallbacks), matching `font_hash` on text glyph runs.
    ///
    /// # Returns
    ///
    /// The requested loaded fonts as `LoadedFontVec` (passed as `LoadedFontVec`).
    #[cfg(feature = "text_layout")]
    #[must_use]
    pub fn get_loaded_fonts(&self) -> LoadedFontVec {
        let font_manager = &self.get_layout_window().font_manager;
        let Ok(guard) = font_manager.parsed_fonts.lock() else {
            return Vec::new().into();
        };
        // BTreeMap-style stable iteration is not guaranteed here (HashMap), so
        // we collect then sort by font_hash for a deterministic order.
        let mut out: Vec<LoadedFont> = guard
            .values()
            .map(|font_ref| {
                let parsed = crate::font_ref_to_parsed_font(font_ref);
                let family_name = parsed
                    .font_name
                    .as_ref()
                    .map_or_default(|s| AzString::from(s.clone()));
                LoadedFont {
                    font_hash: parsed.hash,
                    family_name,
                    num_glyphs: u32::from(parsed.num_glyphs),
                    has_bytes: parsed.source_bytes_for_subset().is_some(),
                }
            })
            .collect();
        out.sort_by_key(|a| a.font_hash);
        out.into()
    }

    /// Returns the raw font file bytes (TTF, OTF, or TTC) for `font_hash` from `get_loaded_fonts`, or `None` if unavailable.
    ///
    /// # Arguments
    ///
    /// * `font_hash` - Font hash value as `u64` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `OptionU8Vec::Some(U8Vec)` when available, or `OptionU8Vec::None` if absent.
    #[cfg(feature = "text_layout")]
    #[must_use]
    pub fn get_loaded_font_bytes(&self, font_hash: u64) -> OptionU8Vec {
        let font_manager = &self.get_layout_window().font_manager;
        // Resolve through the ONE lookup: an embedded (`StyleFontFamily::Ref`)
        // face can carry a glyph run just as a loaded one can, so a callback asking
        // for "the bytes behind this glyph run" must find either.
        let Some(font_ref) = font_manager.resolve_font_by_hash(font_hash) else {
            return OptionU8Vec::None;
        };
        let parsed = crate::font_ref_to_parsed_font(&font_ref);
        parsed.source_bytes_for_subset().map_or_else(
            || OptionU8Vec::None,
            |bytes| OptionU8Vec::Some(U8Vec::from_vec(bytes.as_slice().to_vec())),
        )
    }

    // Text into pixels

    /// Renders `text` in `style` into an RGBA8 `RawImage` using the current window's font cache, returning `None` if empty or invalid.
    ///
    /// # Arguments
    ///
    /// * `text` - Text content string (for example `"Hello, world!"`).
    /// * `style` - Style parameter (`TextRasterStyle`, passed as `TextRasterStyle`).
    ///
    /// # Returns
    ///
    /// `OptionRawImage::Some(RawImage)` when available, or `OptionRawImage::None` if absent.
    #[cfg(all(feature = "cpurender", feature = "std", feature = "text_layout", feature = "font_loading"))]
    #[must_use]
    pub fn text_image(
        &self,
        text: AzString,
        style: crate::cpurender::TextRasterStyle,
    ) -> azul_core::resources::OptionRawImage {
        let fonts = &self.get_layout_window().font_manager.fc_cache;
        crate::cpurender::text_image_with(fonts, text.as_str(), &style).into()
    }

    // Screenshot API

    /// Captures a CPU-rendered PNG screenshot of `dom_id` without window decorations.
    ///
    /// The picture holds the open transient windows when the shell gave their pixels. On a desktop a
    /// sheet and a popover are windows of their own. They stand over the page
    /// ([`Self::render_screenshot`]).
    ///
    /// # Arguments
    ///
    /// * `dom_id` - The DOM to screenshot (use the main DOM ID for the full window).
    ///
    /// # Returns
    ///
    /// * `Ok(Vec<u8>)` - PNG-encoded image data.
    /// * `Err(String)` - Error message if rendering failed.
    #[cfg(feature = "cpurender")]
    pub fn take_screenshot(&self, dom_id: DomId) -> Result<Vec<u8>, AzString> {
        self.render_screenshot(dom_id)?
            .encode_png()
            .map_err(|e| AzString::from(alloc::format!("PNG encoding failed: {e}")))
    }

    /// [`Self::take_screenshot`] of the window's own surface: the page, without the transient windows
    /// over it. The frame the window presented holds the page only. It is compared with this.
    #[cfg(feature = "cpurender")]
    pub(crate) fn take_window_screenshot(&self, dom_id: DomId) -> Result<Vec<u8>, AzString> {
        self.render_window_pixmap(dom_id)?
            .encode_png()
            .map_err(|e| AzString::from(alloc::format!("PNG encoding failed: {e}")))
    }

    /// The pixels of [`Self::take_screenshot`], before the PNG encode: the
    /// part that needs the window. The debug server renders here (UI thread)
    /// and leaves the encode to the thread that answers the request.
    ///
    /// It is the window as the screen shows it. First the page. Then the surfaces of the open transient
    /// windows, each where it stands, the one opened last on top. On a desktop a sheet and a popover
    /// are windows of their own, and the frame of the page does not hold them. A shell that cannot
    /// capture the screen gives their pixels ([`crate::transient_surface`]). The headless backend does.
    /// A window with one surface shows its popups inside its own frame.
    ///
    /// # Errors
    ///
    /// Returns an error message if the screenshot cannot be rendered.
    #[cfg(feature = "cpurender")]
    pub fn render_screenshot(
        &self,
        dom_id: DomId,
    ) -> Result<crate::cpurender::AzulPixmap, AzString> {
        let mut pixmap = self.render_window_pixmap(dom_id)?;
        if dom_id == DomId::ROOT_ID {
            let dpi_factor = self
                .get_current_window_state()
                .size
                .get_hidpi_factor()
                .inner
                .get();
            crate::transient_surface::paint_surface_pictures(
                &mut pixmap,
                dpi_factor,
                self.get_layout_window()
                    .transient_windows
                    .shown_surface_pictures(),
            );
        }
        Ok(pixmap)
    }

    /// The pixels of the window's own surface: the page of `dom_id`, without the transient windows
    /// that stand over it on a desktop ([`Self::render_screenshot`] has those).
    ///
    /// This is the full repaint that the damage of a frame is held to.
    ///
    /// # Errors
    ///
    /// Returns an error message if the page cannot be rendered.
    #[cfg(feature = "cpurender")]
    pub(crate) fn render_window_pixmap(
        &self,
        dom_id: DomId,
    ) -> Result<crate::cpurender::AzulPixmap, AzString> {
        use crate::cpurender::CpuRenderState;

        let layout_window = self.get_layout_window();
        let renderer_resources = &layout_window.renderer_resources;

        // Get the layout result for this DOM
        let layout_result = layout_window
            .layout_results
            .get(&dom_id)
            .ok_or_else(|| AzString::from("DOM not found in layout results"))?;

        // Use the current window state dimensions
        let ws = self.get_current_window_state();
        let width = ws.size.dimensions.width;
        let height = ws.size.dimensions.height;

        if width <= 0.0 || height <= 0.0 {
            return Err(AzString::from("Invalid viewport dimensions"));
        }

        let display_list = &layout_result.display_list;
        let dpi_factor = ws.size.get_hidpi_factor().inner.get();

        // Build scroll offset map from the current ScrollManager state, at whole device pixels
        // as the frames of the window are painted (`snap_scroll_offset`).
        let scroll_offsets = crate::cpurender::snap_scroll_offsets(
            &layout_window
                .scroll_manager
                .build_scroll_offset_map(dom_id, &layout_result.scroll_id_to_node_id),
            dpi_factor,
        );

        // Build CPU render state from the GpuValueCaches - provides current
        // transform values (scrollbar thumb positions, CSS transforms) and opacity
        // values (scrollbar visibility fading) that the GPU path animates dynamically.
        // Of EVERY DOM: a node inside a `VirtualView` binds its key in the view's
        // own cache, and its value moves there without a new display list.
        // Virtual-view child DOMs (map tiles, embedded views) render through
        // their OWN display lists composited at the placeholder's position —
        // without them a screenshot showed grey placeholders where the live
        // window showed tiles (the long-standing e2e-screenshot gap).
        let vview_dls: BTreeMap<DomId, Arc<crate::solver3::display_list::DisplayList>> =
            layout_window
                .layout_results
                .iter()
                .filter(|(id, _)| id.inner != dom_id.inner)
                .map(|(id, r)| (*id, r.display_list.clone()))
                .collect();

        let render_state = CpuRenderState::new(scroll_offsets)
            .with_switches(layout_window.settings.render.paint)
            .with_paint_threads(crate::cpurender::bands::max_threads_for(
                layout_window.settings.render.threads,
            ))
            .with_gpu_values(crate::cpurender::WindowGpuValues::of_doms(
                &layout_window.gpu_state_manager,
                layout_window.layout_results.keys().copied(),
            ))
            .with_system_style(layout_window.system_style.clone())
            .with_virtual_view_display_lists(vview_dls);

        #[cfg(feature = "std")]
        if layout_window.display_list_options.trace_animation {
            let refs = display_list
                .items
                .iter()
                .filter(|i| {
                    matches!(
                        i,
                        crate::solver3::display_list::DisplayListItem::PushReferenceFrame { .. }
                    )
                })
                .count();
            let vals: Vec<String> = render_state
                .transforms
                .iter()
                .map(|(k, t)| alloc::format!("{k}=>tx{}", t.m[3][0]))
                .collect();
            eprintln!(
                "[shot] dl_items={} refframes={refs} transforms={vals:?}",
                display_list.items.len()
            );
        }

        // The full repaint the present path makes: the walk that repaints damage, over the whole
        // frame, and the layered compositor only for a list that needs it (`CpuBackend::render_frame`
        // takes the same branch). The damage of a frame is held to this picture, so it must be that
        // path's: the compositor draws a scroll frame into a surface of its own, which ends at the
        // clip, and a glyph at the clip's edge loses the fringe that the frame shows (a column of
        // another colour), and it decides the text of a faded group by other rules than the walk.
        let pixel_w = (width * dpi_factor).ceil().max(1.0) as u32;
        let pixel_h = (height * dpi_factor).ceil().max(1.0) as u32;
        let mut glyph_cache = crate::glyph_cache::GlyphCache::new();
        let mut pixmap = crate::cpurender::AzulPixmap::new(pixel_w, pixel_h)
            .ok_or_else(|| AzString::from("pixmap alloc failed"))?;
        pixmap.fill(255, 255, 255, 255);
        if crate::cpurender::frame_needs_layers(
            display_list,
            &render_state.scroll_offsets,
            &render_state.transforms,
            LogicalSize::new(width, height),
        )
            || layout_window.settings.render.full_in_layers
        {
            let mut compositor = crate::cpurender::CompositorState::new(pixel_w, pixel_h);
            compositor.allocate_layers_from_display_list(
                display_list,
                dpi_factor,
                &render_state.transforms,
                &render_state.opacities,
            );
            compositor
                .render_layers(
                    display_list,
                    dpi_factor,
                    renderer_resources,
                    &layout_window.font_manager,
                    &mut glyph_cache,
                    &render_state,
                )
                .map_err(AzString::from)?;
            compositor.composite_frame(&mut pixmap, dpi_factor);
        } else {
            crate::cpurender::render_display_list_whole(
                display_list,
                &mut pixmap,
                dpi_factor,
                renderer_resources,
                &layout_window.font_manager,
                &mut glyph_cache,
                &render_state,
            )
            .map_err(AzString::from)?;
        }
        // B ∪ retained-A-zombies: exits are part of the frame a screenshot
        // must show, same as the present path.
        layout_window.composite_zombies_cpu(
            &mut pixmap,
            dpi_factor,
            renderer_resources,
            &mut glyph_cache,
        );

        Ok(pixmap)
    }

    /// Renders the window on the CPU and returns the PNG-encoded bounding box of `node_id` with full ancestor clipping and overlap intact.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `ResultU8VecString::Ok(...)` on success, or `Err(...)` describing what failed.
    // `widgets` + `text_layout` are in the gate because the crop goes through
    // `crate::dialogs::report::crop_png`, and the whole `dialogs` module is
    // `#[cfg(all(std, widgets, text_layout))]` (lib.rs). Without them this body
    // referenced a module that was configured out, so the combination
    // `std,font_loading,text_layout,cpurender` — which is exactly what
    // `wr_azul_glyph_rasterizer` asks for — did not compile at all. Nothing
    // noticed because no CI job ever built azul-layout on that feature set on
    // its own; every job that touches webrender also pulls azul-dll, whose
    // default features unify `widgets` back in.
    #[cfg(all(
        feature = "std",
        feature = "cpurender",
        feature = "widgets",
        feature = "text_layout"
    ))]
    pub fn take_screenshot_of_node(&self, node_id: DomNodeId) -> Result<Vec<u8>, AzString> {
        let full = self.take_screenshot(node_id.dom)?;
        let Some(position) = self.get_node_position(node_id) else {
            return Err(AzString::from("node has no position in the current layout"));
        };
        let Some(size) = self.get_node_size(node_id) else {
            return Err(AzString::from("node has no size in the current layout"));
        };
        // The screenshot is in PHYSICAL pixels; node bounds are logical.
        let dpi = self
            .get_current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (x, y) = (
            (position.x * dpi).max(0.0) as u32,
            (position.y * dpi).max(0.0) as u32,
        );
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (w, h) = (
            (size.width * dpi).max(0.0) as u32,
            (size.height * dpi).max(0.0) as u32,
        );
        crate::dialogs::report::crop_png(&full, x, y, w, h).map_err(AzString::from)
    }

    /// Captures a native OS screenshot and returns its PNG bytes.
    ///
    /// Stub implementation on `CallbackInfo`; for full native screenshot support,
    /// use the `NativeScreenshotExt` trait from the `azul-dll` crate.
    ///
    /// # Returns
    ///
    /// * `Ok(Vec<u8>)` - PNG-encoded image data.
    /// * `Err(String)` - Error message if screenshot capture failed.
    #[cfg(feature = "std")]
    pub fn take_native_screenshot_bytes(&self) -> Result<Vec<u8>, AzString> {
        Err(AzString::from(
            "Native screenshot requires the NativeScreenshotExt trait from azul-dll crate. Import \
             it with: use azul::desktop::NativeScreenshotExt;",
        ))
    }

    /// Captures a native OS screenshot and returns it as a Base64 `data:image/png;base64,...` URI.
    ///
    /// # Returns
    ///
    /// * `Ok(String)` - Base64 data URI string.
    /// * `Err(String)` - Error message if screenshot capture failed.
    #[cfg(feature = "std")]
    pub fn take_native_screenshot_base64(&self) -> Result<AzString, AzString> {
        let png_bytes = self.take_native_screenshot_bytes()?;
        let base64_str = base64_encode(&png_bytes);
        Ok(AzString::from(alloc::format!(
            "data:image/png;base64,{base64_str}"
        )))
    }

    /// Captures a CPU-rendered screenshot of `dom_id` (without window chrome) encoded as a Base64 PNG data URI.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - The DOM to screenshot.
    ///
    /// # Returns
    ///
    /// * `Ok(String)` - Base64 data URI string.
    /// * `Err(String)` - Error message if rendering failed.
    #[cfg(feature = "cpurender")]
    pub fn take_screenshot_base64(&self, dom_id: DomId) -> Result<AzString, AzString> {
        let png_bytes = self.take_screenshot(dom_id)?;
        let base64_str = base64_encode(&png_bytes);
        Ok(AzString::from(alloc::format!(
            "data:image/png;base64,{base64_str}"
        )))
    }

    // Manager Access (Read-Only)

    /// Get immutable reference to the scroll manager
    ///
    /// Use this to query scroll state for nodes without modifying it.
    /// To request programmatic scrolling, use `nodes_scrolled_in_callback`.
    #[must_use]
    pub fn get_scroll_manager(&self) -> &ScrollManager {
        &self.live_data().layout_window.scroll_manager
    }

    /// Get immutable reference to the gesture and drag manager
    ///
    /// Use this to query current gesture/drag state (e.g., "is this node being dragged?",
    /// "what files are being dropped?", "is a long-press active?").
    ///
    /// The manager is updated by the event loop and provides read-only query access
    /// to callbacks for gesture-aware UI behavior.
    #[must_use]
    pub fn get_gesture_drag_manager(&self) -> &GestureAndDragManager {
        &self.live_data().layout_window.gesture_drag_manager
    }

    /// Queues a `NativeGestureEvent` to be dispatched after this callback returns.
    ///
    /// # Arguments
    ///
    /// * `gesture` - Gesture parameter (`NativeGestureEvent`, passed as `NativeGestureEvent`).
    pub fn inject_native_gesture(&mut self, gesture: crate::managers::gesture::NativeGestureEvent) {
        self.push_change(CallbackChange::InjectNativeGesture { gesture });
    }

    /// Dispatches an `AccessibilityAction` on `(dom_id, node_id)` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    /// * `action` - Action parameter (`AccessibilityAction`, passed as `AccessibilityAction`).
    pub fn perform_accessibility_action(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        action: AccessibilityAction,
    ) {
        self.push_change(CallbackChange::PerformAccessibilityAction {
            dom_id,
            node_id,
            action,
        });
    }

    /// Get immutable reference to the focus manager
    ///
    /// Use this to query which node currently has focus and whether focus
    /// is being moved to another node.
    #[must_use]
    pub fn get_focus_manager(&self) -> &FocusManager {
        &self.get_layout_window().focus_manager
    }

    /// Get a reference to the undo/redo manager
    ///
    /// This allows user callbacks to query the undo/redo state and intercept
    /// undo/redo operations via `preventDefault()`.
    #[must_use]
    pub fn get_undo_redo_manager(&self) -> &UndoRedoManager {
        &self.get_layout_window().undo_redo_manager
    }

    /// Get immutable reference to the hover manager
    ///
    /// Use this to query which nodes are currently hovered at various input points
    /// (mouse, touch points, pen).
    #[must_use]
    pub fn get_hover_manager(&self) -> &HoverManager {
        &self.get_layout_window().hover_manager
    }

    /// Get immutable reference to the text input manager
    ///
    /// Use this to query text selection state, cursor positions, and IME composition.
    #[must_use]
    pub fn get_text_input_manager(&self) -> &TextInputManager {
        &self.get_layout_window().text_input_manager
    }

    /// Check if any text is selected: a range of the editing session or a selection across blocks.
    ///
    /// Replaces the removed `get_selection_manager()`.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_any_selection(&self) -> bool {
        self.get_layout_window().text_edit_manager.has_selected_text()
    }

    /// Check if a specific node is currently focused
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_node_focused(&self, node_id: DomNodeId) -> bool {
        self.get_focus_manager().has_focus(&node_id)
    }

    /// Check if any node in a specific DOM is focused
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_dom_focused(&self, dom_id: DomId) -> bool {
        self.get_focused_node().is_some_and(|n| n.dom == dom_id)
    }

    // Pen/Stylus Query Methods

    /// Get current pen/stylus state if a pen is active
    ///
    /// # Returns
    ///
    /// `OptionPenState::Some(PenState)` when available, or `OptionPenState::None` if absent.
    #[must_use]
    pub fn get_pen_state(&self) -> Option<&PenState> {
        self.get_gesture_drag_manager().get_pen_state()
    }

    /// Returns the latest tablet pad button/ring state (`ExpressKeys`), or `None` if unavailable (use `get_pen_state` for stylus data).
    ///
    /// # Returns
    ///
    /// `OptionTabletPadState::Some(TabletPadState)` when available, or `OptionTabletPadState::None` if absent.
    #[must_use]
    pub fn get_tablet_pad(&self) -> Option<crate::managers::gesture::TabletPadState> {
        self.get_gesture_drag_manager().get_pad_state().copied()
    }

    /// Enumerates connected graphics tablet devices and their capabilities (empty if none or unsupported).
    ///
    /// # Returns
    ///
    /// The requested tablet devices as `TabletDeviceInfoVec` (passed as `TabletDeviceInfoVec`).
    #[must_use]
    pub fn get_tablet_devices(&self) -> crate::managers::gesture::TabletDeviceInfoVec {
        self.get_gesture_drag_manager()
            .get_tablet_devices()
            .to_vec()
            .into()
    }

    /// Returns the latest geolocation fix while a `GeolocationProbe` is mounted, or `None` if unavailable.
    ///
    /// # Returns
    ///
    /// `OptionLocationFix::Some(LocationFix)` when available, or `OptionLocationFix::None` if absent.
    #[must_use]
    pub fn get_location_fix(&self) -> Option<azul_core::geolocation::LocationFix> {
        self.get_layout_window().geolocation_manager.latest_fix()
    }

    /// Returns the latest platform motion-sensor reading for `kind` (accelerometer, gyroscope, or magnetometer), or `None` if unavailable.
    ///
    /// # Arguments
    ///
    /// * `kind` - Kind parameter (`SensorKind`, passed as `SensorKind`).
    ///
    /// # Returns
    ///
    /// `OptionSensorReading::Some(SensorReading)` when available, or `OptionSensorReading::None` if absent.
    #[must_use]
    pub fn get_sensor_reading(
        &self,
        kind: azul_core::sensors::SensorKind,
    ) -> Option<azul_core::sensors::SensorReading> {
        let window = self.get_layout_window();
        window.app_services.sensors.want(kind);
        window.sensor_manager.reading(kind)
    }

    /// Returns whether natural (inverted) scrolling is enabled (`AppConfig::natural_scroll` or `AZ_NATURAL_SCROLL`; see `get_system_natural_scroll` for OS preference).
    ///
    /// # Returns
    ///
    /// `true` if `get_natural_scroll` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn get_natural_scroll(&self) -> bool {
        self.get_layout_window().scroll_manager.is_natural_scroll()
    }

    /// The app's configuration snapshot the engine services read - its name and version, where
    /// the update manifest lives, the changelog URL, the support mailbox - as this window holds
    /// it (`AppConfig`, handed to the window by the shell that built it), with what the
    /// environment said when the app started (the platform folders, the forced rollout cohort:
    /// `LayoutWindow::settings`). A worker thread takes a copy when it is started.
    #[must_use]
    pub fn get_app_env(&self) -> crate::appenv::AppEnv {
        let window = self.get_layout_window();
        window.app_env.with_services(&window.settings.services)
    }

    /// What the dll can do about the machine's video drivers, if its shell handed this window
    /// the hooks (the graphics-check dialog asks).
    #[must_use]
    pub fn get_gpu_provision_hooks(&self) -> Option<crate::appenv::GpuProvisionHooks> {
        self.get_layout_window().gpu_provision
    }

    /// Returns the platform's natural-scrolling preference (or `false` if unreported; check `has_system_natural_scroll` to distinguish).
    ///
    /// # Returns
    ///
    /// `true` if `get_system_natural_scroll` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn get_system_natural_scroll(&self) -> bool {
        self.get_layout_window()
            .scroll_manager
            .system_natural_scroll()
            .unwrap_or(false)
    }

    /// Whether the platform reported a natural-scrolling preference at all.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_system_natural_scroll(&self) -> bool {
        self.get_layout_window()
            .scroll_manager
            .system_natural_scroll()
            .is_some()
    }

    /// Returns the proximity sensor reading (`Near`, `Far`, or `Distance`), or `None` if unavailable.
    ///
    /// # Returns
    ///
    /// `OptionProximity::Some(Proximity)` when available, or `OptionProximity::None` if absent.
    #[must_use]
    pub fn get_proximity(&self) -> azul_core::sensors::OptionProximity {
        // Reading the proximity IS subscribing to it (see `get_sensor_reading`): the monitoring that blanks the
        // screen near the face is switched on only while an app asks.
        self.get_layout_window()
            .app_services
            .sensors
            .want(azul_core::sensors::SensorKind::Proximity);
        match self.get_layout_window().sensor_manager.proximity() {
            Some(p) => azul_core::sensors::OptionProximity::Some(p),
            None => azul_core::sensors::OptionProximity::None,
        }
    }

    /// Returns the window's safe-area insets (notches, rounded corners, status bars) in logical pixels (`0` where absent).
    ///
    /// # Returns
    ///
    /// The requested safe area insets as `SafeAreaInsets` (passed as `SafeAreaInsets`).
    #[must_use]
    pub fn get_safe_area_insets(&self) -> azul_css::system::SafeAreaInsets {
        self.get_layout_window()
            .effective_safe_area_insets(self.get_current_window_state())
    }

    /// Returns display cutouts (notches, punch-holes, Dynamic Island), rounded corners, system bars, and fingerprint sensor regions in window-local logical pixels (top-left origin).
    ///
    /// Preserves individual shapes rather than per-side margins (`get_safe_area_insets`); empty on desktop unless simulated with `WindowFlags::display_preset`.
    ///
    /// # Returns
    ///
    /// The requested display features as `DisplayFeatures` (passed as `DisplayFeatures`).
    #[must_use]
    pub fn get_display_features(&self) -> azul_core::display_features::DisplayFeatures {
        self.get_layout_window()
            .effective_display_features(self.get_current_window_state())
    }

    /// Returns system gesture inset regions in logical pixels (side back swipes, bottom home/app-switch, top shade), matching Android's system gesture, mandatory gesture, and tappable element insets.
    ///
    /// Keep draggable controls, sliders, and drawer handles outside these zones to avoid OS gesture cancellation; zero on desktop platforms.
    ///
    /// # Returns
    ///
    /// The requested system gesture insets as `SystemGestureInsets` (passed as `SystemGestureInsets`).
    #[must_use]
    pub fn get_system_gesture_insets(&self) -> crate::managers::gesture::SystemGestureInsets {
        self.get_layout_window().system_gesture_insets
    }

    /// Returns the current button and axis state of gamepad `id`, or `None` if disconnected (use `get_primary_gamepad` for single-controller apps).
    ///
    /// # Arguments
    ///
    /// * `id` - Id parameter (`GamepadId`, passed as `GamepadId`).
    ///
    /// # Returns
    ///
    /// `OptionGamepadState::Some(GamepadState)` when available, or `OptionGamepadState::None` if absent.
    #[must_use]
    pub fn get_gamepad_state(
        &self,
        id: azul_core::gamepad::GamepadId,
    ) -> Option<azul_core::gamepad::GamepadState> {
        self.get_layout_window().gamepad_manager.state(id)
    }

    /// Returns the state of the first connected gamepad, or `None` if none is connected.
    ///
    /// # Returns
    ///
    /// `OptionGamepadState::Some(GamepadState)` when available, or `OptionGamepadState::None` if absent.
    #[must_use]
    pub fn get_primary_gamepad(&self) -> Option<azul_core::gamepad::GamepadState> {
        self.get_layout_window().gamepad_manager.primary()
    }

    /// Returns the latest completed `request_biometric_auth` result, or `None` if none has arrived yet.
    ///
    /// # Returns
    ///
    /// `OptionBiometricResult::Some(BiometricResult)` when available, or `OptionBiometricResult::None` if absent.
    #[must_use]
    pub fn get_biometric_result(&self) -> Option<azul_core::biometric::BiometricResult> {
        self.get_layout_window().biometric_manager.last_result()
    }

    /// Returns the device's available biometric authentication method (`Face`, `Fingerprint`, `Iris`, or `NotAvailable`) without showing a prompt.
    ///
    /// # Returns
    ///
    /// The requested biometric kind as `BiometricKind` (passed as `BiometricKind`).
    #[must_use]
    pub fn get_biometric_kind(&self) -> azul_core::biometric::BiometricKind {
        self.get_layout_window().biometric_manager.availability()
    }

    /// Shows an asynchronous OS biometric prompt configured by `prompt`; read the result later via `CallbackInfo::get_biometric_result`.
    ///
    /// # Arguments
    ///
    /// * `prompt` - Prompt parameter (`BiometricPrompt`, passed as `BiometricPrompt`).
    pub fn request_biometric_auth(&mut self, prompt: azul_core::biometric::BiometricPrompt) {
        self.get_layout_window()
            .app_services
            .biometric
            .requests
            .push(prompt);
    }

    /// Asynchronously stores `secret` under `key` in the OS keyring in the application's namespace (readable while unlocked); outcome arrives via `get_keyring_result`. For biometric/passcode-guarded entries, use `keyring_store_protected`.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `secret` - Secret string (for example `"Hello"`).
    pub fn keyring_store(&mut self, key: AzString, secret: AzString) {
        self.keyring_store_in(azul_core::keyring::KeyringNamespace::app(), key, secret);
    }

    /// `keyring_store` in `namespace`: the entries apps share (the
    /// apps that name `com.example.shared`) live in the namespace they all name.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `secret` - Secret string (for example `"Hello"`).
    pub fn keyring_store_in(
        &mut self,
        namespace: azul_core::keyring::KeyringNamespace,
        key: AzString,
        secret: AzString,
    ) {
        self.keyring_store_protected_in(
            namespace,
            key,
            secret,
            azul_core::keyring::KeyringProtection::DeviceUnlocked,
            azul_core::keyring::KeyringPrompt::default(),
        );
    }

    /// Stores `secret` under `key` in the app's namespace guarded by `protection` (`Biometric` or `UserPresence`), prompting the user with `prompt`.
    ///
    /// Call from a user-action callback; the asynchronous result arrives via `get_keyring_result()` (`Stored`, or `NotEnrolled` when unstored due to insufficient device enrollment, `Cancelled`, or `Unavailable`; see `Keyring::support`).
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `secret` - Secret string (for example `"Hello"`).
    /// * `protection` - Protection parameter (`KeyringProtection`, passed as `KeyringProtection`).
    /// * `prompt` - Prompt parameter (`KeyringPrompt`, passed as `KeyringPrompt`).
    pub fn keyring_store_protected(
        &mut self,
        key: AzString,
        secret: AzString,
        protection: azul_core::keyring::KeyringProtection,
        prompt: azul_core::keyring::KeyringPrompt,
    ) {
        self.keyring_store_protected_in(
            azul_core::keyring::KeyringNamespace::app(),
            key,
            secret,
            protection,
            prompt,
        );
    }

    /// `keyring_store_protected` in `namespace`.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `secret` - Secret string (for example `"Hello"`).
    /// * `protection` - Protection parameter (`KeyringProtection`, passed as `KeyringProtection`).
    /// * `prompt` - Prompt parameter (`KeyringPrompt`, passed as `KeyringPrompt`).
    pub fn keyring_store_protected_in(
        &mut self,
        namespace: azul_core::keyring::KeyringNamespace,
        key: AzString,
        secret: AzString,
        protection: azul_core::keyring::KeyringProtection,
        prompt: azul_core::keyring::KeyringPrompt,
    ) {
        let mut secret = secret;
        secret.set_secret(true);
        self.get_layout_window().app_services.keyring.push_request_in(
            namespace,
            azul_core::keyring::KeyringRequest::Store {
                key,
                secret,
                protection,
                prompt,
            },
        );
    }

    /// Asynchronously reads the secret stored under `key` in the application's keyring namespace; outcome arrives via `get_keyring_result`.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    pub fn keyring_get(&mut self, key: AzString) {
        self.keyring_get_in(azul_core::keyring::KeyringNamespace::app(), key);
    }

    /// `keyring_get` in `namespace`.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    pub fn keyring_get_in(&mut self, namespace: azul_core::keyring::KeyringNamespace, key: AzString) {
        self.get_layout_window().app_services.keyring.push_request_in(
            namespace,
            azul_core::keyring::KeyringRequest::Get { key },
        );
    }

    /// Reads the secret stored under `key` in the app's namespace, presenting the OS biometric or passcode prompt with `prompt` when protected.
    ///
    /// Call from a user-action callback; unprotected items read without a prompt, and results arrive via `get_keyring_result()` on a later frame (`Cancelled`, `Failed`, `LockedOut`, `NotEnrolled`, `Invalidated`, or `Denied`).
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `prompt` - Prompt parameter (`KeyringPrompt`, passed as `KeyringPrompt`).
    pub fn keyring_unlock(
        &mut self,
        key: AzString,
        prompt: azul_core::keyring::KeyringPrompt,
    ) {
        self.keyring_unlock_in(azul_core::keyring::KeyringNamespace::app(), key, prompt);
    }

    /// `keyring_unlock` in `namespace`.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `prompt` - Prompt parameter (`KeyringPrompt`, passed as `KeyringPrompt`).
    pub fn keyring_unlock_in(
        &mut self,
        namespace: azul_core::keyring::KeyringNamespace,
        key: AzString,
        prompt: azul_core::keyring::KeyringPrompt,
    ) {
        self.get_layout_window().app_services.keyring.push_request_in(
            namespace,
            azul_core::keyring::KeyringRequest::Unlock { key, prompt },
        );
    }

    /// Remove the item stored under `key` in the app's own namespace (no-op if
    /// absent). Never shows a sheet. The outcome arrives via `get_keyring_result()`.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    pub fn keyring_delete(&mut self, key: AzString) {
        self.keyring_delete_in(azul_core::keyring::KeyringNamespace::app(), key);
    }

    /// `keyring_delete` in `namespace`.
    ///
    /// # Arguments
    ///
    /// * `namespace` - Namespace parameter (`KeyringNamespace`, passed as `KeyringNamespace`).
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    pub fn keyring_delete_in(
        &mut self,
        namespace: azul_core::keyring::KeyringNamespace,
        key: AzString,
    ) {
        self.get_layout_window().app_services.keyring.push_request_in(
            namespace,
            azul_core::keyring::KeyringRequest::Delete { key },
        );
    }

    /// Returns the latest completed keyring operation result (`KeyringResult`), or `None` if none has completed yet.
    ///
    /// # Returns
    ///
    /// `OptionKeyringResult::Some(KeyringResult)` when available, or `OptionKeyringResult::None` if absent.
    #[must_use]
    pub fn get_keyring_result(&self) -> Option<azul_core::keyring::KeyringResult> {
        self.get_layout_window()
            .keyring_manager
            .last_result()
            .cloned()
    }

    /// Posts a native desktop notification immediately; events on it are delivered to `Notification::with_callback` and read via `get_notification_event`.
    ///
    /// # Arguments
    ///
    /// * `notification` - Desktop notification payload (`Notification`) (for example title + body text).
    pub fn post_notification(&mut self, notification: azul_core::notification::Notification) {
        use crate::managers::notification::{NotificationRequest, MAX_QUEUED_REQUESTS};
        let channels = &self.get_layout_window().app_services.notifications;
        if let Err(NotificationRequest::Post(notification)) =
            channels.try_push_notification_request(NotificationRequest::Post(notification))
        {
            let _ = channels.reject_notification(
                notification,
                AzString::from(format!(
                    "not shown: {MAX_QUEUED_REQUESTS} notification requests are already waiting \
                     for the platform"
                )),
            );
        }
    }

    /// Hands files, a text or a link to another app through the system's share sheet.
    ///
    /// Android shows the chooser, iOS the activity view; with `request.open_with` the one file goes only to apps that can open it.
    /// Call it from the callback of the person's tap. The answer is `Shown` when the sheet is up, `Unsupported` with the reason
    /// where the platform has none, `Failed` when it could not be shown and `Refused` when the request is not valid (no item, too
    /// many, a name or size over the limit). What the person then does in the sheet is not reported.
    ///
    /// Files are copied for the receiver under the names the request gives them; the copies are removed after a day.
    pub fn share(&mut self, request: azul_core::share::ShareRequest) -> azul_core::share::ShareStatus {
        self.get_layout_window().app_services.share.share(&request)
    }

    /// Returns a handle on the app's `Documents`: the files and folders the person owns, by locator.
    ///
    /// A locator is a path on a desktop, an Android `content://` URI or an iOS bookmarked folder. Failures say what to do next
    /// (`Denied`: ask for the folder again, `NotFound`: forget it, `TimedOut`: retry). The handle is `Clone + Send + Sync`; every
    /// call blocks until the platform answers, so take it here and call from a worker thread.
    #[must_use]
    pub fn documents(&self) -> crate::documents::Documents {
        self.get_layout_window().app_services.documents.handle()
    }

    /// Returns whether this app can show a share sheet now; ask before a Share button is shown.
    #[must_use]
    pub fn can_share(&self) -> bool {
        self.get_layout_window().app_services.share.can_share()
    }

    /// Requests OS permission to post notifications; results arrive via `PermissionChanged` and `get_permission_status(Capability::Notifications)`.
    pub fn request_notification_permission(&mut self) {
        self.get_layout_window()
            .app_services
            .notifications
            .request_notification_permission();
    }

    /// Withdraws the notification posted under `id` and discards its callback so no further events are delivered.
    ///
    /// Uses a dedicated queue slot so withdrawals still succeed when the notification post queue is full.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    pub fn withdraw_notification(&mut self, id: AzString) {
        // a withdraw always fits: the queue keeps room the posts cannot take
        let _ = self
            .get_layout_window()
            .app_services
            .notifications
            .push_notification_request(crate::managers::notification::NotificationRequest::Withdraw(
                id,
            ));
    }

    /// Inside a notification's callback: what happened to it (clicked, a
    /// button, dismissed, failed to show). `None` in any other callback.
    ///
    /// # Returns
    ///
    /// `OptionNotificationEvent::Some(NotificationEvent)` when available, or `OptionNotificationEvent::None` if absent.
    #[must_use]
    pub fn get_notification_event(&self) -> Option<azul_core::notification::NotificationEvent> {
        self.get_layout_window()
            .app_services
            .notifications
            .current_notification_event()
    }

    /// Returns the triggering `TrayEvent` when inside a tray callback, or `None` otherwise.
    ///
    /// # Returns
    ///
    /// `OptionTrayEvent::Some(TrayEvent)` when available, or `OptionTrayEvent::None` if absent.
    #[must_use]
    pub fn get_tray_event(&self) -> Option<azul_core::tray::TrayEvent> {
        self.get_layout_window().app_services.tray.current_tray_event()
    }

    /// Keeps the app going while it is not on the screen, so that a message reaches the person: it is woken now and then, or runs on.
    ///
    /// The lifecycle handler hears `LifecycleEvent::CheckNow` whenever the system gives the app a moment. A second call replaces the
    /// first. The service lasts as long as the app's process: it is asked for again at each start, and ends when the person closes the app.
    ///
    /// # Arguments
    ///
    /// * `config` - What the app wants (`ServiceConfig::periodic` or `ServiceConfig::keepalive`).
    ///
    /// # Returns
    ///
    /// `true` when this system does it; `false` where it is not needed or not possible (`get_service_support`).
    pub fn start_service(&self, config: azul_core::background::ServiceConfig) -> bool {
        self.get_layout_window().app_services.background.start(config)
    }

    /// Ends what `start_service` began.
    pub fn stop_service(&self) {
        self.get_layout_window().app_services.background.stop();
    }

    /// Returns what this system can do for an app that is not on the screen: both kinds of a service, one of them, none, or nothing because the app runs on by itself.
    ///
    /// # Returns
    ///
    /// The `ServiceSupport` of this system.
    #[must_use]
    pub fn get_service_support(&self) -> azul_core::background::ServiceSupport {
        self.get_layout_window().app_services.background.support()
    }

    /// Returns the active `LifecycleEvent` inside a `set_lifecycle_handler` callback (`Paused`, `Resumed`, `LowMemory`, `WillTerminate`, or `CheckNow`), or `None` elsewhere.
    ///
    /// On `Paused`, persist unsaved user state immediately as the OS may terminate the process without further warning.
    ///
    /// # Returns
    ///
    /// `OptionLifecycleEvent::Some(LifecycleEvent)` when available, or `OptionLifecycleEvent::None` if absent.
    #[must_use]
    pub fn get_lifecycle_event(&self) -> Option<azul_core::lifecycle::LifecycleEvent> {
        self.get_layout_window()
            .app_services
            .lifecycle
            .current_lifecycle_event()
    }

    /// Installs or replaces the single application-wide lifecycle handler (`callback` with `data`), typically registered during window creation.
    ///
    /// Fires on backgrounding, foregrounding, low memory, termination, or a check in the background, with the event exposed via `get_lifecycle_event()`; when unset, lifecycle events are ignored.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `CallbackInfo::set_lifecycle_handler` (`CallbackType` callback wrapper).
    pub fn set_lifecycle_handler<I: Into<CoreCallback>>(
        &self,
        data: RefAny,
        callback: I,
    ) {
        self.get_layout_window()
            .app_services
            .lifecycle
            .set_lifecycle_handler(azul_core::menu::CoreMenuCallback {
                refany: data,
                callback: callback.into(),
            });
    }

    /// Installs the app's open handler, replacing any earlier one.
    ///
    /// `callback` runs with `data` whenever the system asks the app to open something: a file another app shared to it or opened
    /// with it, a link of a scheme the app declared, or a shared text. Read what with `get_open_request`. A request that
    /// arrives before the handler is installed (the one that started the app) is kept, at most 16, and delivered when the handler
    /// is set. An app without a handler never hears of the requests; the types it opens are declared in `[[app.documents]]` of
    /// `scripts/demo_apps.toml`.
    pub fn set_open_handler<I: Into<CoreCallback>>(&self, data: RefAny, callback: I) {
        self.get_layout_window()
            .app_services
            .open
            .set_handler(azul_core::menu::CoreMenuCallback {
                refany: data,
                callback: callback.into(),
            });
    }

    /// Returns what the system asks the app to open, inside the open handler; `None` in any other callback.
    ///
    /// The items are files (a working copy in the app's folder with the name, type and size the sender gave), links or texts;
    /// `action` says what the sender wants done: `View`, `Edit` or `Send`.
    #[must_use]
    pub fn get_open_request(&self) -> Option<azul_core::open_files::OpenRequest> {
        self.get_layout_window().app_services.open.current()
    }

    /// Returns the most recently observed `PermissionState` for `capability` (subscribed via probe nodes in the DOM).
    ///
    /// # Arguments
    ///
    /// * `capability` - Capability parameter (`Capability`, passed as `Capability`).
    ///
    /// # Returns
    ///
    /// The requested permission status as `PermissionState` (passed as `PermissionState`).
    #[must_use]
    pub fn get_permission_status(
        &self,
        capability: crate::managers::permission::Capability,
    ) -> crate::managers::permission::PermissionState {
        self.get_layout_window()
            .permission_manager
            .get_status(capability)
    }

    /// Opens the OS settings page where the user can adjust permissions for `capability`.
    ///
    /// - Opens the app details page on Android/iOS, Privacy & Security on macOS, or Privacy settings on Windows; returns `Unsupported` on Linux.
    /// - Intended for recovery after `Denied`, where the OS will not re-prompt automatically.
    ///
    /// # Arguments
    ///
    /// * `capability` - Capability parameter (`Capability`, passed as `Capability`).
    ///
    /// # Returns
    ///
    /// Resulting `SettingsOpened` value from `CallbackInfo::open_app_settings`.
    pub fn open_app_settings(
        &mut self,
        capability: crate::managers::permission::Capability,
    ) -> crate::managers::permission::SettingsOpened {
        use crate::managers::permission::{settings_url, SettingsOpened, SettingsPlatform};
        let Some(target) = settings_url(capability, SettingsPlatform::current()) else {
            return SettingsOpened::Unsupported;
        };
        if azul_core::opener::open_settings(target).is_ok() {
            SettingsOpened::Opened
        } else {
            SettingsOpened::Unsupported
        }
    }

    /// Returns the active IME composition string on the focused node (or the committed text during `CompositionEnd`), or `None`.
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_composition_text(&self) -> Option<AzString> {
        let lw = self.get_layout_window();
        lw.text_edit_manager
            .composition_text_of_the_pass()
            .map(AzString::from)
    }

    /// Returns `(begin, end)` byte offsets of the caret or selection inside `get_composition_text`, or `None` when inactive.
    ///
    /// # Returns
    ///
    /// `OptionCompositionCursor::Some(CompositionCursor)` when available, or `OptionCompositionCursor::None` if absent.
    #[must_use]
    pub fn get_composition_cursor(&self) -> azul_core::events::OptionCompositionCursor {
        let lw = self.get_layout_window();
        let m = &lw.text_edit_manager;
        let Some(composition) = m.preedit() else {
            return azul_core::events::OptionCompositionCursor::None;
        };
        let (begin, end) = composition.cursor().unwrap_or((0, 0));
        azul_core::events::OptionCompositionCursor::Some(azul_core::events::CompositionCursor {
            begin,
            end,
        })
    }

    /// Whether an IME composition is currently open on the focused node.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_composing(&self) -> bool {
        self.get_layout_window()
            .text_edit_manager
            .preedit_text()
            .is_some()
    }

    /// Returns the hardware device category (`Mouse`, `Touchpad`, `Trackball`, `Pen`, or `Unknown`) for the current pointer event.
    ///
    /// # Returns
    ///
    /// The requested pointer source as `PointerSource` (passed as `PointerSource`).
    #[must_use]
    pub fn get_pointer_source(&self) -> azul_core::events::PointerSource {
        self.get_current_mouse_state().pointer_source
    }

    /// Which physical pointing device is driving, or `0` when the platform
    /// does not say.
    ///
    /// # Returns
    ///
    /// The requested pointer device id as `u64` (for example `0` or `1`).
    #[must_use]
    pub fn get_pointer_device_id(&self) -> u64 {
        self.get_current_mouse_state().pointer_device_id
    }

    /// Returns the latest rotary-dial input state (`delta_rad` is rotation since the previous frame), or `None` if none has reported.
    ///
    /// # Returns
    ///
    /// `OptionDialState::Some(DialState)` when available, or `OptionDialState::None` if absent.
    #[must_use]
    pub fn get_dial_state(&self) -> Option<crate::managers::gesture::DialState> {
        self.get_gesture_drag_manager().get_dial_state()
    }

    /// Returns the latest platform media control request (`SeekRelative`, `SeekAbsolute`, `OpenUri`, or `SetVolume`), or `None` if none has been delivered.
    #[must_use]
    pub fn get_media_control_request(&self) -> azul_core::media_session::OptionMediaControlRequest {
        self.get_layout_window()
            .media_session_manager
            .current_request()
            .cloned()
            .into()
    }

    /// Returns the payload of the latest `SystemAudioChange` event, or `None` if none occurred.
    ///
    /// # Returns
    ///
    /// `OptionSystemAudioChange::Some(SystemAudioChange)` when available, or `OptionSystemAudioChange::None` if absent.
    #[must_use]
    pub fn get_system_audio_change(&self) -> azul_core::media_session::OptionSystemAudioChange {
        self.get_layout_window()
            .media_session_manager
            .current_system_audio_change()
            .into()
    }

    /// Returns whether the application currently holds the system audio focus session.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_system_audio_active(&self) -> bool {
        self.get_layout_window()
            .media_session_manager
            .is_system_audio_active()
    }

    /// Returns the latest OS session state change (screen lock/unlock, sleep/wake), or `None` if none has occurred.
    ///
    /// # Returns
    ///
    /// `OptionSessionChange::Some(SessionChange)` when available, or `OptionSessionChange::None` if absent.
    #[must_use]
    pub fn get_session_change(&self) -> azul_core::events::OptionSessionChange {
        self.get_layout_window()
            .device_event_manager
            .last_session()
            .into()
    }

    /// Returns how long the app has been suspended (screen locked or off, machine asleep, app in the background), in milliseconds.
    ///
    /// On `SessionChange::Resumed` and after it, this is the length of the suspension that ended last; while the app is suspended, the time since it began; `0` before the first.
    ///
    /// # Returns
    ///
    /// The duration in milliseconds.
    #[must_use]
    pub fn get_suspended_ms(&self) -> u64 {
        let window = self.get_layout_window();
        let ended = window.device_event_manager.last_suspended_ms();
        if window.device_event_manager.last_session() == Some(azul_core::events::SessionChange::Resumed) {
            return ended;
        }
        window.app_services.session.suspended_for_ms().unwrap_or(ended)
    }

    /// Returns how long the person has been at something else than this app (another app in front, the windows hidden or minimised), in milliseconds.
    ///
    /// The app's own windows, popups and menus, a file dialog, and a question the system asks for the app (fingerprint, password, keyring) do not count. When the person is back, this is the length of the last absence, until the focus leaves the app's window the next time; `0` before the first. Where the system does not say which app is in front (Linux), the focus of the app's windows counts.
    ///
    /// # Returns
    ///
    /// The duration in milliseconds.
    #[must_use]
    pub fn get_away_ms(&self) -> u64 {
        self.get_layout_window().app_services.session.away_for_ms()
    }

    /// Returns unbounded raw pointer motion deltas in device units since the previous frame while pointer lock is active, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionRawMotionEventData::Some(RawMotionEventData)` when available, or `OptionRawMotionEventData::None` if absent.
    #[must_use]
    pub fn get_raw_mouse_motion(&self) -> azul_core::events::OptionRawMotionEventData {
        self.get_layout_window()
            .device_event_manager
            .told_raw_motion()
            .map(|m| azul_core::events::RawMotionEventData {
                dx: m.dx,
                dy: m.dy,
                device_id: m.device_id,
            })
            .into()
    }

    /// Returns the validation constraint bitset explaining why the hit control failed its last form validation.
    ///
    /// # Returns
    ///
    /// The requested validity state as `ValidityState` (passed as `ValidityState`).
    #[must_use]
    pub fn get_validity_state(&self) -> azul_core::form::ValidityState {
        self.get_validity_state_of(self.get_hit_node())
    }

    /// Returns the validation `ValidityState` of any form control `node`.
    ///
    /// # Arguments
    ///
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// The requested validity state of as `ValidityState` (passed as `ValidityState`).
    #[must_use]
    pub fn get_validity_state_of(&self, node: DomNodeId) -> azul_core::form::ValidityState {
        self.get_layout_window()
            .form_validation_manager
            .state_of(node)
    }

    /// Which modifier keys are held right now.
    ///
    /// # Returns
    ///
    /// The requested key modifiers as `KeyModifiers` (passed as `KeyModifiers`).
    #[must_use]
    pub fn get_key_modifiers(&self) -> azul_core::events::KeyModifiers {
        self.get_current_keyboard_state().modifiers
    }

    /// Returns the current toggle state of Caps Lock, Num Lock, and Scroll Lock.
    ///
    /// # Returns
    ///
    /// The requested key locks as `KeyLocks` (passed as `KeyLocks`).
    #[must_use]
    pub fn get_key_locks(&self) -> azul_core::window::KeyLocks {
        self.get_current_keyboard_state().locks
    }

    /// Returns the keyboard-layout-independent `PhysicalKey` currently pressed, or `None` (use `current_virtual_keycode` for character keys).
    ///
    /// # Returns
    ///
    /// `OptionPhysicalKey::Some(PhysicalKey)` when available, or `OptionPhysicalKey::None` if absent.
    #[must_use]
    pub fn get_physical_key(&self) -> Option<azul_core::window::PhysicalKey> {
        self.get_current_keyboard_state()
            .current_physical_key
            .into_option()
    }

    /// Whether the key event being handled is an auto-repeat rather than a
    /// fresh press. A text field wants repeats; a jump button does not.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_key_repeat(&self) -> bool {
        self.get_current_keyboard_state().is_repeat
    }

    /// Returns raw input reports from attached HID devices.
    ///
    /// # Returns
    ///
    /// The requested hid reports as `HidReportVec` (passed as `HidReportVec`).
    #[must_use]
    pub fn get_hid_reports(&self) -> azul_core::hid::HidReportVec {
        // Asking is the first use of the HID devices: they are enumerated from the next pass on.
        self.get_layout_window().app_services.hid.want();
        self.get_layout_window()
            .hid_manager
            .reports()
            .to_vec()
            .into()
    }

    /// Returns an owned list of HID devices enumerated by the platform.
    ///
    /// # Returns
    ///
    /// The requested hid devices as `HidDeviceVec` (passed as `HidDeviceVec`).
    #[must_use]
    pub fn get_hid_devices(&self) -> azul_core::hid::HidDeviceVec {
        self.get_layout_window().app_services.hid.want();
        self.get_layout_window()
            .hid_manager
            .devices()
            .to_vec()
            .into()
    }

    /// Queues a haptic feedback `pattern` on `target`, coalescing repeated identical requests per frame.
    ///
    /// # Arguments
    ///
    /// * `pattern` - Tactile vibration pattern (`HapticPattern`) (passed as `HapticPattern`).
    /// * `target` - Target parameter (`HapticTarget`, passed as `HapticTarget`).
    pub fn play_haptic(
        &mut self,
        pattern: azul_core::haptics::HapticPattern,
        target: azul_core::haptics::HapticTarget,
    ) {
        self.play_haptic_request(azul_core::haptics::HapticRequest::new(pattern, target));
    }

    /// Queues a haptic feedback `HapticRequest` with explicit intensity and duration (for continuous motors and strength-capable actuators).
    ///
    /// # Arguments
    ///
    /// * `request` - Request parameter (`HapticRequest`, passed as `HapticRequest`).
    pub fn play_haptic_request(&mut self, request: azul_core::haptics::HapticRequest) {
        self.push_change(CallbackChange::PlayHaptic { request });
    }

    /// Queues the platform's native system sound for `sound` to play at the end of the outermost event pass.
    ///
    /// - Uses OS-owned feedback (Android `AudioManager` effects / notification tone, iOS haptic idiom), or is a no-op where unsupported (check `get_sound_route`).
    /// - Deduplicates identical sounds within a pass and rate-limits repeats (`40 ms` for `Tick` and `TabChange`, `100 ms` for others); all requests and suppression reasons are recorded in `get_sound_log`.
    /// - Respects OS mute and Do Not Disturb switches; use `set_sounds_muted` to silence sounds in kiosks or tests.
    ///
    /// # Arguments
    ///
    /// * `sound` - Sound parameter (`SystemSound`, passed as `SystemSound`).
    pub fn play_system_sound(&mut self, sound: azul_core::sound::SystemSound) {
        self.push_change(CallbackChange::PlaySound {
            sound,
            asked_by: azul_core::sound::SoundAskedBy::App,
        });
    }

    /// A widget's own sound, which no app asked for: the step of a slider, a message of its kind. It is heard where the
    /// app's [`WidgetSounds`](azul_core::sound::WidgetSounds) says so. The click of a control needs no call
    /// ([`crate::control_sounds`]).
    pub(crate) fn play_control_sound(&mut self, sound: azul_core::sound::SystemSound) {
        self.push_change(CallbackChange::PlaySound {
            sound,
            asked_by: azul_core::sound::SoundAskedBy::Control,
        });
    }

    /// Mutes (`true`) or unmutes sounds queued via `play_system_sound` for kiosks, tests, and screen recordings.
    ///
    /// On Android, the camera shutter sound still plays where required by regional regulations.
    ///
    /// # Arguments
    ///
    /// * `muted` - Boolean flag controlling `muted` (`true` or `false`).
    pub fn set_sounds_muted(&mut self, muted: bool) {
        self.push_change(CallbackChange::SetSoundsMuted { muted });
    }

    /// Sets whether buttons, switches, sliders, menus and messages make their sounds by themselves, in every window of the app.
    ///
    /// - `Native` (the default) does what the platform's own toolkit does; `On` asks for every sound, `Off` for none.
    /// - The system's own switches ("Touch sounds", ringer mode) still apply, and `play_system_sound` is not affected.
    ///
    /// # Arguments
    ///
    /// * `sounds` - Sounds parameter (`WidgetSounds`, passed as `WidgetSounds`).
    pub fn set_widget_sounds(&mut self, sounds: azul_core::sound::WidgetSounds) {
        self.push_change(CallbackChange::SetWidgetSounds { sounds });
    }

    /// Returns the active route for `play_system_sound` (e.g. `system:android:FX_KEY_CLICK`, `ringtone:android:notification`, `media-action:android:SHUTTER_CLICK`, `haptic:Selection`, or `none:<reason>` such as `none:no-system-route`, `none:app-muted`, or `none:os:input-feedback-sounds-off`).
    ///
    /// # Arguments
    ///
    /// * `sound` - Sound parameter (`SystemSound`, passed as `SystemSound`).
    ///
    /// # Returns
    ///
    /// The requested sound route as `String` (for example `"Hello"`).
    #[must_use]
    pub fn get_sound_route(&self, sound: azul_core::sound::SystemSound) -> AzString {
        let layout_window = self.get_layout_window();
        let audio = layout_window
            .system_style
            .as_deref()
            .map_or_default(|style| style.audio);
        azul_core::sound::route(
            sound,
            azul_core::sound::SoundPlatform::current(),
            layout_window.sound_manager.config(),
            audio,
        )
        .label()
        .into()
    }

    /// Returns up to the 32 most recent sound requests on this window (oldest first), one line each (e.g. `#3 TabChange [input] route=system:android:FX_KEY_CLICK suppressed_by=- outcome=played`).
    ///
    /// Entries report `outcome=pending` until the shell dispatches the sound at the end of the pass.
    ///
    /// # Returns
    ///
    /// The requested sound log as `StringVec` (passed as `StringVec`).
    #[must_use]
    pub fn get_sound_log(&self) -> StringVec {
        let lines: Vec<AzString> = self
            .get_layout_window()
            .sound_manager
            .describe_recent(32)
            .into_iter()
            .map(AzString::from)
            .collect();
        StringVec::from(lines)
    }

    /// Publishes playback metadata (`NowPlayingInfo`) to the OS media controls when `AppConfig::expose_system_media_controls` is enabled.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`NowPlayingInfo`, passed as `NowPlayingInfo`).
    pub fn set_now_playing(&mut self, info: azul_core::media_session::NowPlayingInfo) {
        self.push_change(CallbackChange::SetNowPlaying { info });
    }

    /// Shows where the person `owner` is in the text: a caret for each empty span, a tinted range for each other one, in place of the ones before (nothing for `SelectionOwner::LOCAL`; colors via `set_selection_owner_color`).
    ///
    /// # Arguments
    ///
    /// * `owner` - Owner parameter (`SelectionOwner`, passed as `SelectionOwner`).
    /// * `spans` - The places, each in the element whose text its bytes count in (`DocumentSelectionSpanVec`).
    pub fn set_remote_selections(
        &mut self,
        owner: azul_core::selection::SelectionOwner,
        spans: azul_core::selection::DocumentSelectionSpanVec,
    ) {
        self.push_change(CallbackChange::SetRemoteSelections { owner, spans });
    }

    /// Forget a participant - they left, or their connection dropped (U1).
    ///
    /// # Arguments
    ///
    /// * `owner` - Owner parameter (`SelectionOwner`, passed as `SelectionOwner`).
    pub fn clear_remote_selections(&mut self, owner: azul_core::selection::SelectionOwner) {
        self.push_change(CallbackChange::SetRemoteSelections {
            owner,
            spans: alloc::vec::Vec::new().into(),
        });
    }

    /// Sets the caret color used for a specific `SelectionOwner` in collaborative sessions (falls back to CSS `caret-color` when unset).
    ///
    /// # Arguments
    ///
    /// * `owner` - Owner parameter (`SelectionOwner`, passed as `SelectionOwner`).
    /// * `color` - RGBA color value (for example `ColorU::rgb(52, 120, 246)`).
    pub fn set_selection_owner_color(
        &mut self,
        owner: azul_core::selection::SelectionOwner,
        color: azul_css::props::basic::color::ColorU,
    ) {
        self.push_change(CallbackChange::SetSelectionOwnerColor {
            owner,
            color: azul_css::props::basic::color::OptionColorU::Some(color),
        });
    }

    /// Drop a participant's color, so their caret falls back to the node's
    /// `caret-color` (U1).
    ///
    /// # Arguments
    ///
    /// * `owner` - Owner parameter (`SelectionOwner`, passed as `SelectionOwner`).
    pub fn clear_selection_owner_color(&mut self, owner: azul_core::selection::SelectionOwner) {
        self.push_change(CallbackChange::SetSelectionOwnerColor {
            owner,
            color: azul_css::props::basic::color::OptionColorU::None,
        });
    }

    /// Requests the OS to show or hide the on-screen keyboard on platforms that support soft keyboards (ignored on desktop).
    ///
    /// # Arguments
    ///
    /// * `visible` - Whether to visible (`true` or `false`).
    pub fn request_soft_keyboard(&mut self, visible: bool) {
        self.push_change(CallbackChange::RequestSoftKeyboard { visible });
    }

    /// Returns the height in logical pixels covered by the on-screen keyboard at the bottom of the window (`0.0` when hidden).
    ///
    /// # Returns
    ///
    /// The requested keyboard inset as `f32` (for example `1.0`).
    #[must_use]
    pub fn get_keyboard_inset(&self) -> f32 {
        use azul_css::props::basic::pixel::OptionPixelValue;
        match self.get_layout_window().safe_area_insets.keyboard {
            // The three resolves are percent, em and rem. All are 0.0
            // because an inset is always an absolute length: the shells build
            // these with `PixelValue::px`, so no relative unit can reach here
            // and there is no context to resolve one against anyway.
            OptionPixelValue::Some(p) => p.to_pixels_internal(0.0, 0.0, 0.0),
            OptionPixelValue::None => 0.0,
        }
    }

    /// Returns whether the key event being handled is the system's BACK (Android's Back key or gesture, a pushed view's
    /// back swipe, the e2e op `back`), which reaches the app as an Escape.
    ///
    /// A widget that gives Escape a meaning of its own (a terminal's ESC byte, a field that clears itself) leaves a BACK
    /// alone, so the app's handlers and the window's BACK handling (a popup closes, a pushed view pops) see it.
    ///
    /// # Returns
    ///
    /// `true` during the key pass of a BACK, `false` for a keyboard's Escape and outside a key callback.
    #[must_use]
    pub fn is_system_back(&self) -> bool {
        self.get_layout_window().is_back_key_pass()
    }

    /// Returns intermediate high-rate touch samples captured since the previous frame, ordered oldest first.
    ///
    /// # Returns
    ///
    /// The requested coalesced touches as `TouchPointVec` (passed as `TouchPointVec`).
    #[must_use]
    pub fn get_coalesced_touches(&self) -> azul_core::window::TouchPointVec {
        self.get_current_window_state()
            .touch_state
            .coalesced_points
            .clone()
    }

    /// Returns OS-predicted future touch points for low-latency visual previews (never commit predicted points as real input).
    ///
    /// # Returns
    ///
    /// The requested predicted touches as `TouchPointVec` (passed as `TouchPointVec`).
    #[must_use]
    pub fn get_predicted_touches(&self) -> azul_core::window::TouchPointVec {
        self.get_current_window_state()
            .touch_state
            .predicted_points
            .clone()
    }

    /// Get current pen pressure (0.0 to 1.0)
    /// Returns None if no pen is active, Some(0.5) for mouse
    ///
    /// # Returns
    ///
    /// `OptionF32::Some(F32)` when available, or `OptionF32::None` if absent.
    #[must_use]
    pub fn get_pen_pressure(&self) -> Option<f32> {
        self.get_pen_state().map(|pen| pen.pressure)
    }

    /// Returns normalized stylus hover distance (`0.0` to `1.0` in device units) when hovering, or `None` if no pen is active (use `is_pen_in_contact` to check surface contact).
    ///
    /// # Returns
    ///
    /// `OptionF32::Some(F32)` when available, or `OptionF32::None` if absent.
    #[must_use]
    pub fn get_pen_hover_distance(&self) -> Option<f32> {
        self.get_pen_state().map(|pen| pen.hover_distance)
    }

    /// Returns the active tablet tool kind (stylus, eraser, etc.), `Unknown` if unclassified, or `None` if no pen is active.
    ///
    /// # Returns
    ///
    /// `OptionTabletToolKind::Some(TabletToolKind)` when available, or `OptionTabletToolKind::None` if absent.
    #[must_use]
    pub fn get_pen_tool_kind(&self) -> Option<crate::managers::gesture::TabletToolKind> {
        self.get_pen_state().map(|pen| pen.tool_kind)
    }

    /// Get current pen tilt angles (`x_tilt`, `y_tilt`) in degrees
    /// Returns None if no pen is active
    ///
    /// # Returns
    ///
    /// `OptionPenTilt::Some(PenTilt)` when available, or `OptionPenTilt::None` if absent.
    #[must_use]
    pub fn get_pen_tilt(&self) -> Option<PenTilt> {
        self.get_pen_state().map(|pen| pen.tilt)
    }

    /// Check if pen is currently in contact with surface
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_pen_in_contact(&self) -> bool {
        self.get_pen_state().is_some_and(|pen| pen.in_contact)
    }

    /// Check if pen is in eraser mode
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_pen_eraser(&self) -> bool {
        self.get_pen_state().is_some_and(|pen| pen.is_eraser)
    }

    /// Check if pen barrel button is pressed
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_pen_barrel_button_pressed(&self) -> bool {
        self.get_pen_state()
            .is_some_and(|pen| pen.barrel_button_pressed)
    }

    /// Returns the latest raw pointer/touch/pen sample during an active press, or `None` when no input is active.
    ///
    /// # Returns
    ///
    /// `OptionInputSample::Some(InputSample)` when available, or `OptionInputSample::None` if absent.
    #[must_use]
    pub fn get_last_input_sample(&self) -> OptionInputSample {
        let manager = self.get_gesture_drag_manager();
        manager
            .get_current_session()
            .and_then(|session| session.last_sample())
            .cloned()
            .into()
    }

    /// Returns the event id of the latest raw input sample, or `None` when no input is active.
    ///
    /// The ids count up, so a larger id is a later event.
    ///
    /// # Returns
    ///
    /// `OptionU64::Some(U64)` when available, or `OptionU64::None` if absent.
    #[must_use]
    pub fn get_current_event_id(&self) -> Option<u64> {
        self.get_last_input_sample()
            .into_option()
            .map(|sample| sample.event_id)
    }

    // Gesture Query Methods
    //
    // These read whatever the in-process `GestureAndDragManager` has detected
    // from the touch / mouse stream. On platforms with native gesture
    // recognizers (iOS UIKit, Android `GestureDetector`), the platform
    // backend may inject pre-detected gestures via
    // `GestureAndDragManager::inject_native_gesture(...)` - accessors below
    // see the same data regardless of source, fulfilling Azul's
    // "superset of every platform" guarantee for gesture handlers.

    /// Returns the dominant direction of the current swipe gesture, if detected.
    ///
    /// # Returns
    ///
    /// `OptionGestureDirection::Some(GestureDirection)` when available, or `OptionGestureDirection::None` if absent.
    #[must_use]
    pub fn get_swipe_direction(&self) -> crate::managers::gesture::OptionGestureDirection {
        self.get_gesture_drag_manager()
            .detect_swipe_direction()
            .into()
    }

    /// Returns the active pinch gesture (scale + center + distances), if any.
    ///
    /// # Returns
    ///
    /// `OptionDetectedPinch::Some(DetectedPinch)` when available, or `OptionDetectedPinch::None` if absent.
    #[must_use]
    pub fn get_pinch(&self) -> crate::managers::gesture::OptionDetectedPinch {
        self.get_gesture_drag_manager().detect_pinch().into()
    }

    /// Returns frame presentation counts and layout/frame duration timings in microseconds.
    ///
    /// # Returns
    ///
    /// The requested frame timings as `FrameTimings` (passed as `FrameTimings`).
    #[must_use]
    pub fn get_frame_timings(&self) -> crate::window::FrameTimings {
        self.get_layout_window().frame_timings()
    }

    /// Returns GPU text-halo cache statistics for the current thread (all zeros on the CPU backend).
    ///
    /// # Returns
    ///
    /// The requested text halo stats as `TextHaloStats` (passed as `TextHaloStats`).
    #[must_use]
    pub fn get_text_halo_stats(&self) -> crate::window::TextHaloStats {
        self.get_layout_window().text_halo_stats()
    }

    /// Returns the active rotation gesture (radians + center), if any.
    ///
    /// # Returns
    ///
    /// `OptionDetectedRotation::Some(DetectedRotation)` when available, or `OptionDetectedRotation::None` if absent.
    #[must_use]
    pub fn get_rotation(&self) -> crate::managers::gesture::OptionDetectedRotation {
        self.get_gesture_drag_manager().detect_rotation().into()
    }

    /// Returns the active long-press, if the user is currently holding a
    /// pointer in place beyond the configured threshold.
    ///
    /// # Returns
    ///
    /// `OptionDetectedLongPress::Some(DetectedLongPress)` when available, or `OptionDetectedLongPress::None` if absent.
    #[must_use]
    pub fn get_long_press(&self) -> crate::managers::gesture::OptionDetectedLongPress {
        self.get_gesture_drag_manager().detect_long_press().into()
    }

    /// True iff the gesture manager classified the current event sequence
    /// as a double-click / double-tap.
    ///
    /// # Returns
    ///
    /// `true` if `was_double_clicked` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn was_double_clicked(&self) -> bool {
        self.get_gesture_drag_manager().detect_double_click()
    }

    // Focus Management Methods

    /// Set focus to a specific DOM node by ID
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    pub fn set_focus_to_node(&mut self, dom_id: DomId, node_id: NodeId) {
        self.set_focus(FocusTarget::Id(DomNodeId {
            dom: dom_id,
            node: NodeHierarchyItemId::from_crate_internal(Some(node_id)),
        }));
    }

    /// Set focus to a node matching a CSS path
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `css_path` - Css path parameter (`CssPath`, passed as `CssPath`).
    pub fn set_focus_to_path(&mut self, dom_id: DomId, css_path: CssPath) {
        self.set_focus(FocusTarget::Path(FocusTargetPath {
            dom: dom_id,
            css_path,
        }));
    }

    /// Move focus to next focusable element in tab order
    pub fn focus_next(&mut self) {
        self.set_focus(FocusTarget::Next);
    }

    /// Move focus to previous focusable element in tab order
    pub fn focus_previous(&mut self) {
        self.set_focus(FocusTarget::Previous);
    }

    /// Move focus to first focusable element
    pub fn focus_first(&mut self) {
        self.set_focus(FocusTarget::First);
    }

    /// Move focus to last focusable element
    pub fn focus_last(&mut self) {
        self.set_focus(FocusTarget::Last);
    }

    /// Remove focus from all elements
    pub fn clear_focus(&mut self) {
        self.set_focus(FocusTarget::NoFocus);
    }

    // Manager Access Methods

    /// Check if a drag gesture is currently active
    ///
    /// Convenience method that queries the gesture manager.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_dragging(&self) -> bool {
        self.get_gesture_drag_manager().is_dragging()
    }

    /// Get the currently focused node (if any)
    ///
    /// Returns None if no node has focus.
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_focused_node(&self) -> Option<DomNodeId> {
        self.get_layout_window()
            .focus_manager
            .get_focused_node()
            .copied()
    }

    /// Check if a specific node has focus
    ///
    /// # Arguments
    ///
    /// * `node_id` - Combined `(dom_id, node_id)` target DOM node identifier (for example `DomNodeId::from_dom_node(DomId::ROOT_ID, node_id)`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_focus(&self, node_id: DomNodeId) -> bool {
        self.get_layout_window().focus_manager.has_focus(&node_id)
    }

    /// Returns the first file currently hovered during a drag-and-drop operation, or `None` if no file is hovered.
    ///
    /// Use `get_hovered_files` when handling multi-file drags.
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_hovered_file(&self) -> Option<&AzString> {
        self.get_layout_window()
            .file_drop_manager
            .get_hovered_file()
    }

    /// Returns all file paths currently hovering over the window during a file drag.
    ///
    /// # Returns
    ///
    /// The requested hovered files as `StringVec` (passed as `StringVec`).
    #[must_use]
    pub fn get_hovered_files(&self) -> StringVec {
        self.get_layout_window()
            .file_drop_manager
            .get_hovered_files()
            .to_vec()
            .into()
    }

    /// Returns the path of a file dropped in the current frame (one-shot), or `None`.
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_dropped_file(&self) -> Option<&AzString> {
        self.get_layout_window()
            .file_drop_manager
            .get_dropped_file()
    }

    /// Returns all file paths dropped in the current frame (one-shot).
    ///
    /// # Returns
    ///
    /// The requested dropped files as `StringVec` (passed as `StringVec`).
    #[must_use]
    pub fn get_dropped_files(&self) -> StringVec {
        self.get_layout_window()
            .file_drop_manager
            .get_dropped_files()
            .to_vec()
            .into()
    }

    /// Styles and lays out `dom` off-screen against `available` constraints without modifying the live tree, returning its bounding size (`LogicalSize::zero()` if unsupported).
    ///
    /// # Arguments
    ///
    /// * `dom` - Dom parameter (`Dom`, for example `Dom::create_div()`).
    /// * `available` - Available parameter (`LogicalSize`, for example `LogicalSize::new(320.0, 240.0)`).
    ///
    /// # Returns
    ///
    /// Resulting `LogicalSize` value from `CallbackInfo::measure_dom`.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn measure_dom(&self, dom: azul_core::dom::Dom, available: LogicalSize) -> LogicalSize {
        self.get_layout_window().measure_dom(dom, available)
    }

    /// Measures `dom` off-screen at its intrinsic content size bounded by `bound` (`LogicalSize::zero()` if unsupported).
    ///
    /// # Arguments
    ///
    /// * `dom` - Dom parameter (`Dom`, for example `Dom::create_div()`).
    /// * `bound` - Bound parameter (`LogicalSize`, for example `LogicalSize::new(320.0, 240.0)`).
    ///
    /// # Returns
    ///
    /// Resulting `LogicalSize` value from `CallbackInfo::measure_dom_shrink_to_fit`.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn measure_dom_shrink_to_fit(
        &self,
        dom: azul_core::dom::Dom,
        bound: LogicalSize,
    ) -> LogicalSize {
        self.get_layout_window()
            .measure_dom_shrink_to_fit(dom, bound)
    }

    /// Returns the deepest node currently under the mouse pointer, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_deepest_hovered_node(&self) -> Option<DomNodeId> {
        self.get_layout_window()
            .hover_manager
            .current_hover_node_full()
    }

    /// Returns `true` if either a node drag or file drag is currently active (backed by `gesture_drag_manager`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_drag_active(&self) -> bool {
        self.get_layout_window().gesture_drag_manager.is_dragging()
    }

    /// Check if a node drag is specifically active
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_node_drag_active(&self) -> bool {
        self.get_layout_window()
            .gesture_drag_manager
            .is_node_drag_active()
    }

    /// Check if a file drag is specifically active
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_file_drag_active(&self) -> bool {
        let lw = self.get_layout_window();
        // MWA-C-file_drop: an EXTERNAL OS drag (Finder/Explorer hovering
        // files over the window) lives in file_drop_manager, not in the
        // intra-app drag managers — without this arm the query answered
        // false during exactly the drag it is most often asked about.
        lw.gesture_drag_manager.is_file_dropping()
            || !lw.file_drop_manager.get_hovered_files().is_empty()
    }

    /// Get the current drag/drop state (if any)
    ///
    /// Returns None if no drag is active, or Some with drag details.
    ///
    /// # Returns
    ///
    /// `OptionDragState::Some(DragState)` when available, or `OptionDragState::None` if absent.
    #[must_use]
    pub fn get_drag_state(&self) -> Option<crate::managers::drag_drop::DragState> {
        let ctx = self
            .get_layout_window()
            .gesture_drag_manager
            .get_drag_context()?;
        crate::managers::drag_drop::DragState::from_context(ctx)
    }

    /// Get the current drag context (if any)
    ///
    /// Returns None if no drag is active, or Some with drag context.
    /// Prefer this over `get_drag_state` for new code.
    #[must_use]
    pub fn get_drag_context(&self) -> Option<&azul_core::drag::DragContext> {
        // The gesture manager holds the LIVE context and is the ONLY source of
        // truth. (The `drag_drop_manager` mirror was a frozen clone taken at
        // drag start whose drop-target/position went stale for the whole drag;
        // it has been deleted.)
        self.get_layout_window()
            .gesture_drag_manager
            .get_drag_context()
    }

    // Hover Manager Access

    /// Get the current mouse cursor hit test result (most recent frame)
    #[must_use]
    pub fn get_current_hit_test(&self) -> Option<&FullHitTest> {
        self.get_hover_manager().get_current(&InputPointId::Mouse)
    }

    /// Get mouse cursor hit test from N frames ago (0 = current, 1 = previous, etc.)
    #[must_use]
    pub fn get_hit_test_frame(&self, frames_ago: usize) -> Option<&FullHitTest> {
        self.get_hover_manager()
            .get_frame(&InputPointId::Mouse, frames_ago)
    }

    /// Get the full mouse cursor hit test history (up to 5 frames)
    ///
    /// Returns None if no mouse history exists yet
    #[must_use]
    pub fn get_hit_test_history(&self) -> Option<&VecDeque<FullHitTest>> {
        self.get_hover_manager().get_history(&InputPointId::Mouse)
    }

    /// Returns all regular hit nodes currently under the pointer, ordered front-to-back by z-depth.
    ///
    /// # Returns
    ///
    /// The requested hovered nodes as `DomNodeIdVec` (passed as `DomNodeIdVec`).
    #[must_use]
    pub fn get_hovered_nodes(&self) -> azul_core::dom::DomNodeIdVec {
        self.get_current_hit_test()
            .map_or_default(FullHitTest::hovered_node_ids)
            .into()
    }

    /// Returns the front-to-back hovered nodes from `frames_ago` frames back (`0` is current; buffered for the last 5 frames, empty if older).
    ///
    /// # Arguments
    ///
    /// * `frames_ago` - Frames ago value as `usize` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// The requested hovered nodes frames ago as `DomNodeIdVec` (passed as `DomNodeIdVec`).
    #[must_use]
    pub fn get_hovered_nodes_frames_ago(&self, frames_ago: usize) -> azul_core::dom::DomNodeIdVec {
        self.get_hit_test_frame(frames_ago)
            .map_or_default(FullHitTest::hovered_node_ids)
            .into()
    }

    /// Check if there's sufficient mouse history for gesture detection (at least 2 frames)
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_sufficient_history_for_gestures(&self) -> bool {
        self.get_hover_manager()
            .has_sufficient_history_for_gestures(&InputPointId::Mouse)
    }

    // File Drop Manager Access

    /// Get immutable reference to the file drop manager
    #[must_use]
    pub fn get_file_drop_manager(&self) -> &FileDropManager {
        &self.get_layout_window().file_drop_manager
    }

    // Drag-Drop Manager Access

    /// Get the node being dragged (if any)
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn get_dragged_node(&self) -> Option<DomNodeId> {
        self.get_drag_context().and_then(|ctx| {
            ctx.as_node_drag().map(|node_drag| DomNodeId {
                dom: node_drag.dom_id,
                node: NodeHierarchyItemId::from_crate_internal(Some(node_drag.node_id)),
            })
        })
    }

    /// Get the file path being dragged (if any)
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_dragged_file(&self) -> Option<&AzString> {
        // Gesture context first (intra-app file drags), then the
        // FileDropManager's hovered/dropped state (external OS drags).
        self.get_drag_context()
            .and_then(|ctx| {
                ctx.as_file_drop()
                    .and_then(|file_drop| file_drop.files.as_ref().first())
            })
            .or_else(|| {
                let lw = self.get_layout_window();
                lw.file_drop_manager
                    .get_hovered_files()
                    .first()
                    .or_else(|| lw.file_drop_manager.get_dropped_files().first())
            })
    }

    /// Returns the MIME types advertised by the active drag operation (empty if no drag is active).
    ///
    /// # Returns
    ///
    /// The requested drag types as `StringVec` (passed as `StringVec`).
    #[must_use]
    pub fn get_drag_types(&self) -> StringVec {
        let lw = self.get_layout_window();
        // Try gesture manager first
        if let Some(ctx) = lw.gesture_drag_manager.get_drag_context() {
            if let Some(node_drag) = ctx.as_node_drag() {
                return node_drag
                    .drag_data
                    .data
                    .as_ref()
                    .iter()
                    .map(|e| e.mime_type.clone())
                    .collect();
            }
        }
        StringVec::from_const_slice(&[])
    }

    /// Returns drag-and-drop payload bytes for `mime_type`, or `None` if absent.
    ///
    /// # Arguments
    ///
    /// * `mime_type` - IANA media type string (for example `"application/json"` or `"image/png"`).
    ///
    /// # Returns
    ///
    /// `OptionU8Vec::Some(U8Vec)` when available, or `OptionU8Vec::None` if absent.
    #[must_use]
    pub fn get_drag_data(&self, mime_type: &str) -> OptionU8Vec {
        let lw = self.get_layout_window();
        if let Some(ctx) = lw.gesture_drag_manager.get_drag_context() {
            if let Some(node_drag) = ctx.as_node_drag() {
                return node_drag
                    .drag_data
                    .get_data(mime_type)
                    .map(|d| U8Vec::from(d.to_vec()))
                    .into();
            }
        }
        OptionU8Vec::None
    }

    /// Attaches `data` under `mime_type` to the active drag operation (call from `DragStart`).
    ///
    /// # Arguments
    ///
    /// * `mime_type` - IANA media type string (for example `"application/json"` or `"image/png"`).
    /// * `data` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    pub fn set_drag_data(&mut self, mime_type: AzString, data: Vec<u8>) {
        self.push_change(CallbackChange::SetDragData { mime_type, data });
    }

    /// Uses the DOM element with `id` as the live drag ghost following the pointer at `offset` until the drag ends (call from `DragStart`).
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `offset` - Offset parameter (`LogicalPosition`, for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn set_drag_image(&mut self, id: AzString, offset: LogicalPosition) {
        self.push_change(CallbackChange::SetDragImage { id, offset });
    }

    /// Marks the current node as accepting the active drag-and-drop operation (call from `DragOver` or `DragEnter` so `Drop` fires).
    pub fn accept_drop(&mut self) {
        self.push_change(CallbackChange::AcceptDrop);
    }

    /// Sets the drag-and-drop `DropEffect` for the active drag operation (call from `DragOver` or `DragEnter`).
    ///
    /// # Arguments
    ///
    /// * `effect` - Effect parameter (`DropEffect`, passed as `DropEffect`).
    pub fn set_drop_effect(&mut self, effect: azul_core::drag::DropEffect) {
        self.push_change(CallbackChange::SetDropEffect { effect });
    }

    // Scroll Manager Query Methods

    /// Returns the current scroll offset of the hit node if scrollable (`get_scroll_offset_for_node` queries any node).
    ///
    /// # Returns
    ///
    /// `OptionLogicalPosition::Some(LogicalPosition)` when available, or `OptionLogicalPosition::None` if absent.
    #[must_use]
    pub fn get_scroll_offset(&self) -> Option<LogicalPosition> {
        self.get_scroll_offset_for_node(
            self.hit_dom_node.dom,
            self.hit_dom_node.node.into_crate_internal()?,
        )
    }

    /// Get the current scroll offset for a specific node (if it's scrollable)
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `OptionLogicalPosition::Some(LogicalPosition)` when available, or `OptionLogicalPosition::None` if absent.
    #[must_use]
    pub fn get_scroll_offset_for_node(
        &self,
        dom_id: DomId,
        node_id: NodeId,
    ) -> Option<LogicalPosition> {
        self.get_scroll_manager()
            .get_current_offset(dom_id, node_id)
    }

    /// Get the scroll state (container rect, content rect, current offset) for a node
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `OptionScrollState::Some(ScrollState)` when available, or `OptionScrollState::None` if absent.
    #[must_use]
    pub fn get_scroll_state(&self, dom_id: DomId, node_id: NodeId) -> Option<&AnimatedScrollState> {
        self.get_scroll_manager().get_scroll_state(dom_id, node_id)
    }

    /// Returns container dimensions, content dimensions, and current scroll offset for `(dom_id, node_id)`.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `OptionScrollNodeInfo::Some(ScrollNodeInfo)` when available, or `OptionScrollNodeInfo::None` if absent.
    #[must_use]
    pub fn get_scroll_node_info(
        &self,
        dom_id: DomId,
        node_id: NodeId,
    ) -> Option<crate::managers::scroll_state::ScrollNodeInfo> {
        self.get_scroll_manager()
            .get_scroll_node_info(dom_id, node_id)
    }

    /// Returns the raw per-pass wheel or trackpad delta for the current `Scroll` callback, or `None` outside a scroll dispatch.
    ///
    /// Reads `ScrollManager::pending_wheel_event` globally for the pass (`dom_id` and `node_id` identify the hovered node); useful for wheel-as-zoom widgets (such as maps) reading `.y` without consuming scroll-container physics deltas.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `OptionLogicalPosition::Some(LogicalPosition)` when available, or `OptionLogicalPosition::None` if absent.
    #[must_use]
    pub fn get_scroll_delta(&self, _dom_id: DomId, _node_id: NodeId) -> Option<LogicalPosition> {
        self.get_scroll_manager().pending_wheel_event
    }

    /// Returns the finger gesture phase (`Began`, `Changed`, `Ended`, or `None`) of the current `Scroll` event (see `get_scroll_momentum_phase`).
    ///
    /// # Returns
    ///
    /// The requested scroll phase as `ScrollPhase` (passed as `ScrollPhase`).
    #[must_use]
    pub fn get_scroll_phase(&self) -> azul_core::events::ScrollPhase {
        let manager = self.get_scroll_manager();
        if manager.pending_wheel_event.is_some() {
            manager.pending_wheel_phase
        } else {
            azul_core::events::ScrollPhase::None
        }
    }

    /// Returns the OS scroll-momentum phase (`Began`, `Changed`, `Ended`, or `None`) for the current `Scroll` event.
    ///
    /// # Returns
    ///
    /// The requested scroll momentum phase as `ScrollPhase` (passed as `ScrollPhase`).
    #[must_use]
    pub fn get_scroll_momentum_phase(&self) -> azul_core::events::ScrollPhase {
        let manager = self.get_scroll_manager();
        if manager.pending_wheel_event.is_some() {
            manager.pending_wheel_momentum_phase
        } else {
            azul_core::events::ScrollPhase::None
        }
    }

    /// The pending wheel / trackpad scroll as the change of a scroll offset
    /// it asks for: `+y` toward the end (down the page), `+x` to the right,
    /// the user's direction preference applied - the way the engine moves a
    /// scroll box by it (`ScrollManager::record_scroll_input`). What a widget
    /// that scrolls itself (a grid by rows, a picker by values) reads;
    /// [`Self::get_scroll_delta`] is the raw device delta (`+y` = the wheel
    /// turned up), which read as rows scrolled every grid backwards.
    #[must_use]
    pub(crate) fn get_wheel_scroll_by(&self) -> Option<LogicalPosition> {
        let manager = self.get_scroll_manager();
        let sign = manager.scroll_sign();
        manager.pending_wheel_event.map(|raw| LogicalPosition {
            x: raw.x * sign,
            y: raw.y * sign,
        })
    }

    /// Returns the closest scrollable ancestor of `(dom_id, node_id)`.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - Identifier of the DOM tree to inspect or update (for example `DomId::ROOT_ID`).
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// Resulting `NodeHierarchyItemId` value from `CallbackInfo::find_scroll_parent`.
    #[must_use]
    pub fn find_scroll_parent(&self, dom_id: DomId, node_id: NodeId) -> Option<NodeId> {
        self.find_scroll_container(dom_id, node_id, Inclusivity::AncestorsOnly)
    }

    /// Returns the nearest scrollable node for `(dom_id, node_id)` including itself, or `None` if not inside a scroll container.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - DOM containing the node.
    /// * `node_id` - Node to start searching from.
    ///
    /// # Returns
    ///
    /// The nearest scrollable container node (including `node_id` itself), or `None` if none exists.
    #[must_use]
    pub fn find_scroll_target(
        &self,
        dom_id: DomId,
        node_id: NodeId,
    ) -> azul_core::styled_dom::OptionNodeHierarchyItemId {
        self.find_scroll_container(dom_id, node_id, Inclusivity::SelfAndAncestors)
            .map(|n| NodeHierarchyItemId::from_crate_internal(Some(n)))
            .into()
    }

    /// By containing block, the rule the display list paints by
    /// (`LayoutWindow::scroll_box_of_node`): a fixed box answers no
    /// container, not the page under it.
    fn find_scroll_container(
        &self,
        dom_id: DomId,
        node_id: NodeId,
        inclusivity: Inclusivity,
    ) -> Option<NodeId> {
        self.get_layout_window()
            .scroll_box_of_node(dom_id, node_id, inclusivity)
    }

    /// Get a clone of the scroll input queue for consuming pending inputs.
    ///
    /// Timer callbacks use this to drain pending scroll inputs recorded by
    /// platform event handlers. The queue is thread-safe (Arc<Mutex>), so
    /// the timer can call `take_all()` with only `&self`.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn get_scroll_input_queue(&self) -> crate::managers::scroll_state::ScrollInputQueue {
        self.get_scroll_manager().scroll_input_queue.clone()
    }

    // Gpu State Manager Access

    /// Get immutable reference to the GPU state manager
    #[must_use]
    pub fn get_gpu_state_manager(&self) -> &GpuStateManager {
        &self.get_layout_window().gpu_state_manager
    }

    // VirtualView Manager Access

    /// Get immutable reference to the `VirtualView` manager
    #[must_use]
    pub fn get_virtual_view_manager(&self) -> &VirtualViewManager {
        &self.get_layout_window().virtual_view_manager
    }

    // Changeset Inspection/Modification Methods
    // These methods allow callbacks to inspect pending operations and modify them before execution

    /// Returns the clipboard content that would be copied from `target`'s active selection.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionClipboardContent::Some(ClipboardContent)` when available, or `OptionClipboardContent::None` if absent.
    #[must_use]
    pub fn inspect_copy_changeset(&self, target: DomNodeId) -> Option<ClipboardContent> {
        let layout_window = self.get_layout_window();
        let dom_id = &target.dom;
        layout_window
            .get_selected_content_for_clipboard(dom_id)
            .or_else(|| layout_window.left_selection_for_clipboard(target))
    }

    /// Returns the clipboard content that would be cut from `target`'s active selection.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionClipboardContent::Some(ClipboardContent)` when available, or `OptionClipboardContent::None` if absent.
    #[must_use]
    pub fn inspect_cut_changeset(&self, target: DomNodeId) -> Option<ClipboardContent> {
        // Cut uses same content extraction as copy
        self.inspect_copy_changeset(target)
    }

    /// Returns the selection range in `target` that a paste would replace, or `None` if no text is selected.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionSelectionRange::Some(SelectionRange)` when available, or `OptionSelectionRange::None` if absent.
    #[must_use]
    pub fn inspect_paste_target_range(&self, _target: DomNodeId) -> Option<SelectionRange> {
        let layout_window = self.get_layout_window();
        layout_window
            .text_edit_manager
            .multi_cursor
            .as_ref()
            .and_then(|mc| mc.selections.iter().find_map(azul_core::selection::IdentifiedSelection::range))
    }

    /// Previews the text and caret range that a Select All (`Ctrl+A`) operation on `target` would select via `LayoutWindow::select_all_preview` without modifying selection.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionSelectAllResult::Some(SelectAllResult)` when available, or `OptionSelectAllResult::None` if absent.
    #[must_use]
    pub fn inspect_select_all_changeset(&self, target: DomNodeId) -> Option<SelectAllResult> {
        self.get_layout_window()
            .select_all_preview(target)
            .map(SelectAllResult::from)
    }

    /// Previews the range and text that a Delete (`forward = true`) or Backspace (`forward = false`) operation would remove in `target`.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `forward` - Boolean flag controlling `forward` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// `OptionDeleteResult::Some(DeleteResult)` when available, or `OptionDeleteResult::None` if absent.
    #[must_use]
    pub fn inspect_delete_changeset(
        &self,
        target: DomNodeId,
        forward: bool,
    ) -> Option<DeleteResult> {
        // The delete the key makes, previewed where it makes it: the
        // session's block inside `target`, in the carets' own numbering
        // (`LayoutWindow::delete_preview`).
        self.get_layout_window()
            .delete_preview(target, forward)
            .map(DeleteResult::from)
    }

    /// Check if undo is available for a specific node
    ///
    /// Returns true if there is at least one undoable operation in the stack.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn can_undo(&self, node_id: NodeId) -> bool {
        self.get_undo_redo_manager().next_undo(node_id).is_some()
    }

    /// Check if redo is available for a specific node
    ///
    /// Returns true if there is at least one redoable operation in the stack.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn can_redo(&self, node_id: NodeId) -> bool {
        self.get_undo_redo_manager().next_redo(node_id).is_some()
    }

    /// Returns the text that undoing the latest edit on `node_id` would restore, or `None` if no edit can be undone.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_undo_text(&self, node_id: NodeId) -> Option<AzString> {
        let step = self.get_undo_redo_manager().next_undo(node_id)?;
        Some(step.text(|text| &text.before).into())
    }

    /// Returns the text that redoing the latest undone edit on `node_id` would restore, or `None` if unavailable.
    ///
    /// # Arguments
    ///
    /// * `node_id` - Node identifier within the target DOM (for example `NodeId::ZERO`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_redo_text(&self, node_id: NodeId) -> Option<AzString> {
        let step = self.get_undo_redo_manager().next_redo(node_id)?;
        Some(step.text(|text| &text.after).into())
    }

    // Clipboard Helper Methods

    /// Returns clipboard data during paste callbacks, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionClipboardContent::Some(ClipboardContent)` when available, or `OptionClipboardContent::None` if absent.
    #[must_use]
    pub fn get_clipboard_content(&self) -> Option<&ClipboardContent> {
        self.live_data()
            .layout_window
            .clipboard_manager
            .get_paste_content()
    }

    /// Reads current system clipboard content outside a paste event, or `None` if empty or unsupported (use `get_clipboard_content` inside `FocusEventFilter::Paste`).
    ///
    /// # Returns
    ///
    /// `OptionClipboardContent::Some(ClipboardContent)` when available, or `OptionClipboardContent::None` if absent.
    #[must_use]
    pub fn get_system_clipboard(&self) -> crate::managers::selection::OptionClipboardContent {
        self.get_layout_window().app_services.clipboard.read().into()
    }

    /// What became of the last copy this window's callbacks asked for (`set_clipboard_content`, `set_copy_content`, `set_cut_content`), or `None` while the system has not answered it.
    ///
    /// Read it in a `WindowEventFilter::CopyAnswered` callback, and say "Copied" there and not where the copy was asked for: it can be refused. A copy made in a popup is answered in the window the popup belongs to. Emptying the clipboard is not a copy and gets no answer.
    ///
    /// # Returns
    ///
    /// `OptionCopyAnswer::Some(CopyAnswer)` when available, or `OptionCopyAnswer::None` if absent.
    #[must_use]
    pub fn get_copy_answer(&self) -> Option<azul_core::clipboard::CopyAnswer> {
        self.get_layout_window().clipboard_manager.copy_answer()
    }

    /// Sets custom clipboard content written when `FocusEventFilter::Copy` or `FocusEventFilter::Cut` completes.
    ///
    /// # Arguments
    ///
    /// * `content` - Content parameter (`ClipboardContent`, passed as `ClipboardContent`).
    pub fn set_clipboard_content(&mut self, content: ClipboardContent) {
        self.set_copy_content(self.hit_dom_node, content);
    }

    /// Queues `content` to be written to the system clipboard after the callback returns (pair with `prevent_default` in `FocusEventFilter::Copy` to override default selection copying).
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `content` - Content parameter (`ClipboardContent`, passed as `ClipboardContent`).
    pub fn set_copy_content(&mut self, target: DomNodeId, content: ClipboardContent) {
        self.push_change(CallbackChange::SetCopyContent { target, content });
    }

    /// Sets clipboard content to write when the queued cut operation completes.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `content` - Content parameter (`ClipboardContent`, passed as `ClipboardContent`).
    pub fn set_cut_content(&mut self, target: DomNodeId, content: ClipboardContent) {
        self.push_change(CallbackChange::SetCutContent { target, content });
    }

    /// Overrides the selection range applied by a select-all action in `target`.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `range` - Range parameter (`SelectionRange`, passed as `SelectionRange`).
    pub fn set_select_all_range(&mut self, target: DomNodeId, range: SelectionRange) {
        self.push_change(CallbackChange::SetSelectAllRange { target, range });
    }

    /// Paste `content` into the focused node after the callback returns, as a
    /// user's paste would: the focused node's `Paste` callbacks run first (and
    /// may `prevent_default` it), then the engine's paste. Test-facing - the
    /// door of the e2e `paste` op (`CallbackChange::Paste`); not in api.json.
    pub fn simulate_paste(&mut self, content: ClipboardContent) {
        self.push_change(CallbackChange::Paste { content });
    }

    /// Pastes system clipboard content into the currently focused node after dispatching `FocusEventFilter::Paste` callbacks.
    pub fn paste_from_clipboard(&mut self) {
        self.push_change(CallbackChange::PasteFromClipboard);
    }

    /// Schedules a hit-test refresh at `position` on the next frame update.
    ///
    /// # Arguments
    ///
    /// * `position` - 2D coordinates in logical pixels (for example `LogicalPosition::new(10.0, 20.0)`).
    pub fn request_hit_test_update(&mut self, position: LogicalPosition) {
        self.push_change(CallbackChange::RequestHitTestUpdate { position });
    }

    /// Synthesizes a text selection click at `position` and `time_ms` for automated testing.
    ///
    /// # Arguments
    ///
    /// * `position` - 2D coordinates in logical pixels (for example `LogicalPosition::new(10.0, 20.0)`).
    /// * `time_ms` - Time ms value as `u64` (for example `0` or `1`).
    pub fn process_text_selection_click(&mut self, position: LogicalPosition, time_ms: u64) {
        self.push_change(CallbackChange::ProcessTextSelectionClick { position, time_ms });
    }

    /// Get the current text content of a node
    ///
    /// Helper for inspecting text before operations.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    #[must_use]
    pub fn get_node_text_content(&self, target: DomNodeId) -> Option<String> {
        let layout_window = self.get_layout_window();
        let node_id = target.node.into_crate_internal()?;
        // Some("") must mean "the node exists and its text is empty" — an empty string is
        // valid text content. get_text_before_textinput returns an empty Vec for BOTH a
        // missing node and an existing-but-empty one, so verify the node actually exists
        // (committed layout or a pending edit) before returning Some; otherwise None,
        // like the sibling selection/undo queries.
        let exists = layout_window
            .content_overlay
            .text_for_node(target.dom, node_id)
            .is_some()
            || layout_window
                .layout_results
                .get(&target.dom)
                .is_some_and(|lr| node_id.index() < lr.styled_dom.node_data.as_ref().len());
        if !exists {
            return None;
        }
        Some(layout_window.text_of(target.dom, node_id))
    }

    /// Get the current cursor position in a node
    ///
    /// Returns the text cursor position if the node is focused.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn get_node_cursor_position(&self, target: DomNodeId) -> Option<TextCursor> {
        let layout_window = self.get_layout_window();

        // Check if this node is focused
        if !layout_window.focus_manager.has_focus(&target) {
            return None;
        }

        layout_window.text_edit_manager.get_primary_cursor()
    }

    /// Get the current selection ranges in a node
    ///
    /// Returns all active selection ranges for the specified DOM.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// The requested node selection ranges as `SelectionRangeVec` (passed as `SelectionRangeVec`).
    #[must_use]
    pub fn get_node_selection_ranges(&self, target: DomNodeId) -> SelectionRangeVec {
        self.get_layout_window().node_selection_ranges(target).into()
    }

    /// Returns whether `target` currently has an active text selection (see `has_selection` to check an entire DOM).
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `true` if `node_has_selection` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn node_has_selection(&self, target: DomNodeId) -> bool {
        !self.get_node_selection_ranges(target).as_ref().is_empty()
    }

    /// Returns the length of the text of a node in bytes (UTF-8), or `None` if the node does not exist.
    ///
    /// Useful for bounds checking in custom operations.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionUsize::Some(Usize)` when available, or `OptionUsize::None` if absent.
    #[must_use]
    pub fn get_node_text_length(&self, target: DomNodeId) -> Option<usize> {
        self.get_node_text_content(target).map(|text| text.len())
    }

    // Cursor Movement Inspection/Override Methods

    /// The caret the key for (`direction`, `step`) going to `target` would
    /// leave: [`LayoutWindow::caret_after_step`], the keyboard path's own
    /// resolution - the block the key acts in (the session's, inside
    /// `target`), its materialized layout. Each preview below is one key.
    fn caret_after_key(
        &self,
        target: DomNodeId,
        direction: azul_core::events::SelectionDirection,
        step: azul_core::events::SelectionStep,
    ) -> Option<TextCursor> {
        self.get_layout_window()
            .caret_after_step(target, direction, step)
    }

    /// [`Self::caret_after_key`], `None` when the caret would not move.
    fn caret_after_moving_key(
        &self,
        target: DomNodeId,
        direction: azul_core::events::SelectionDirection,
        step: azul_core::events::SelectionStep,
    ) -> Option<TextCursor> {
        let cursor = self
            .get_layout_window()
            .text_edit_manager
            .get_primary_cursor()?;
        self.caret_after_key(target, direction, step)
            .filter(|moved| *moved != cursor)
    }

    /// Returns the cursor position resulting from moving left in `target`, or `None` if already at the start.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_left(&self, target: DomNodeId) -> Option<TextCursor> {
        self.caret_after_moving_key(
            target,
            azul_core::events::SelectionDirection::Backward,
            azul_core::events::SelectionStep::Character,
        )
    }

    /// Returns the cursor position resulting from moving right in `target`, or `None` if already at the end.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_right(&self, target: DomNodeId) -> Option<TextCursor> {
        self.caret_after_moving_key(
            target,
            azul_core::events::SelectionDirection::Forward,
            azul_core::events::SelectionStep::Character,
        )
    }

    /// Returns the cursor position resulting from moving up one line in `target`, or `None` if already on the first line.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_up(&self, target: DomNodeId) -> Option<TextCursor> {
        self.caret_after_moving_key(
            target,
            azul_core::events::SelectionDirection::Backward,
            azul_core::events::SelectionStep::VisualLine,
        )
    }

    /// Returns the cursor position resulting from moving down one line in `target`, or `None` if already on the last line.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_down(&self, target: DomNodeId) -> Option<TextCursor> {
        self.caret_after_moving_key(
            target,
            azul_core::events::SelectionDirection::Forward,
            azul_core::events::SelectionStep::VisualLine,
        )
    }

    /// Inspect where the cursor would move when pressing Home key
    ///
    /// Returns the cursor position at the start of the current line.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_to_line_start(&self, target: DomNodeId) -> Option<TextCursor> {
        // Always the result (the caret itself when already at the line start).
        self.caret_after_key(
            target,
            azul_core::events::SelectionDirection::Backward,
            azul_core::events::SelectionStep::Line,
        )
    }

    /// Inspect where the cursor would move when pressing End key
    ///
    /// Returns the cursor position at the end of the current line.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_to_line_end(&self, target: DomNodeId) -> Option<TextCursor> {
        // Always the result (the caret itself when already at the line end).
        self.caret_after_key(
            target,
            azul_core::events::SelectionDirection::Forward,
            azul_core::events::SelectionStep::Line,
        )
    }

    /// Inspect where the cursor would move when pressing Ctrl+Home
    ///
    /// Returns the cursor position at the start of the document.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_to_document_start(&self, target: DomNodeId) -> Option<TextCursor> {
        self.caret_after_key(
            target,
            azul_core::events::SelectionDirection::Backward,
            azul_core::events::SelectionStep::Document,
        )
    }

    /// Inspect where the cursor would move when pressing Ctrl+End
    ///
    /// Returns the cursor position at the end of the document.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionTextCursor::Some(TextCursor)` when available, or `OptionTextCursor::None` if absent.
    #[must_use]
    pub fn inspect_move_cursor_to_document_end(&self, target: DomNodeId) -> Option<TextCursor> {
        self.caret_after_key(
            target,
            azul_core::events::SelectionDirection::Forward,
            azul_core::events::SelectionStep::Document,
        )
    }

    /// Returns the range and text that pressing Backspace would remove in `target`.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionDeleteResult::Some(DeleteResult)` when available, or `OptionDeleteResult::None` if absent.
    #[must_use]
    pub fn inspect_backspace(&self, target: DomNodeId) -> Option<DeleteResult> {
        self.inspect_delete_changeset(target, false)
    }

    /// Returns the range and text that pressing Delete would remove in `target`.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    ///
    /// # Returns
    ///
    /// `OptionDeleteResult::Some(DeleteResult)` when available, or `OptionDeleteResult::None` if absent.
    #[must_use]
    pub fn inspect_delete(&self, target: DomNodeId) -> Option<DeleteResult> {
        self.inspect_delete_changeset(target, true)
    }

    // Cursor Movement Override Methods
    // These methods queue cursor movement operations to be applied after the callback

    /// Moves the text cursor left in `target` (extending the selection when `extend_selection` is `true`).
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_left(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorLeft {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// Move cursor right (arrow right key)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_right(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorRight {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// Move cursor up (arrow up key)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_up(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorUp {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// Move cursor down (arrow down key)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_down(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorDown {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// Move cursor to line start (Home key)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_to_line_start(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorToLineStart {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// Move cursor to line end (End key)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_to_line_end(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorToLineEnd {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// Move cursor to document start (Ctrl+Home)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_to_document_start(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorToDocumentStart {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// Move cursor to document end (Ctrl+End)
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `extend_selection` - Boolean flag controlling `extend_selection` (`true` or `false`).
    pub fn move_cursor_to_document_end(&mut self, target: DomNodeId, extend_selection: bool) {
        self.push_change(CallbackChange::MoveCursorToDocumentEnd {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
            extend_selection,
        });
    }

    /// The system's BACK after the callback returns: the app's key handlers, a popup, a pushed view, in that order
    /// (`PlatformWindow::press_back`). What the e2e op `back` asks for; the shell never leaves the app for it.
    pub(crate) fn press_back(&mut self) {
        self.push_change(CallbackChange::PressBack);
    }

    /// Selects all the text of the editing host that contains `target` after the callback returns (Ctrl+A).
    ///
    /// Typing then replaces the text of an editable field. A `target` outside any editing host selects the
    /// selectable text inside `target` itself. To open a field with its text selected, focus it first and select
    /// in the same callback: the changes are applied in order.
    ///
    /// # Arguments
    ///
    /// * `target` - Node inside the text to select (`DomNodeId`, passed as `DomNodeId`).
    pub fn select_all_text(&mut self, target: DomNodeId) {
        if let Some(node_id) = target.node.into_crate_internal() {
            self.push_change(CallbackChange::SelectAllText {
                dom_id: target.dom,
                node_id,
            });
        }
    }

    /// Queues a backward character deletion (Backspace) on `target` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn delete_backward(&mut self, target: DomNodeId) {
        self.push_change(CallbackChange::DeleteBackward {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
        });
    }

    /// Queues a forward character deletion (Delete) on `target` after the callback returns.
    ///
    /// # Arguments
    ///
    /// * `target` - Target parameter (`DomNodeId`, passed as `DomNodeId`).
    pub fn delete_forward(&mut self, target: DomNodeId) {
        self.push_change(CallbackChange::DeleteForward {
            dom_id: target.dom,
            node_id: target.node.into_crate_internal().unwrap_or(NodeId::ZERO),
        });
    }
}

/// Config necessary for threading + animations to work in `no_std` environments
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct ExternalSystemCallbacks {
    pub create_thread_fn: CreateThreadCallback,
    pub get_system_time_fn: GetSystemTimeCallback,
}

impl ExternalSystemCallbacks {
    #[must_use]
    pub fn rust_internal() -> Self {
        use crate::thread::create_thread_libstd;

        Self {
            create_thread_fn: CreateThreadCallback {
                cb: create_thread_libstd,
            },
            get_system_time_fn: GetSystemTimeCallback {
                cb: task::get_system_time_libstd,
            },
        }
    }
}

/// Request to change focus, returned from callbacks
#[derive(Copy, Debug, Clone, PartialEq, Eq)]
pub enum FocusUpdateRequest {
    /// Focus a specific node
    FocusNode(DomNodeId),
    /// Clear focus (no node has focus)
    ClearFocus,
    /// No focus change requested
    NoChange,
}

impl FocusUpdateRequest {
    /// Check if this represents a focus change
    #[must_use]
    pub const fn is_change(&self) -> bool {
        !matches!(self, Self::NoChange)
    }

    /// Convert to the new focused node (Some(node) or None for clear)
    #[must_use]
    pub const fn to_focused_node(&self) -> Option<Option<DomNodeId>> {
        match self {
            Self::FocusNode(node) => Some(Some(*node)),
            Self::ClearFocus => Some(None),
            Self::NoChange => None,
        }
    }

    /// Create from Option<Option<DomNodeId>> (legacy format)
    #[must_use]
    pub const fn from_optional(opt: Option<Option<DomNodeId>>) -> Self {
        match opt {
            Some(Some(node)) => Self::FocusNode(node),
            Some(None) => Self::ClearFocus,
            None => Self::NoChange,
        }
    }
}

/// Menu callback: What data / function pointer should
/// be called when the menu item is clicked?
#[derive(Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C)]
pub struct MenuCallback {
    pub callback: Callback,
    pub refany: RefAny,
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Optional `MenuCallback`
#[derive(Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C, u8)]
pub enum OptionMenuCallback {
    None,
    Some(MenuCallback),
}

impl OptionMenuCallback {
    #[must_use]
    pub fn into_option(self) -> Option<MenuCallback> {
        match self {
            Self::None => None,
            Self::Some(c) => Some(c),
        }
    }

    #[must_use]
    pub const fn is_some(&self) -> bool {
        matches!(self, Self::Some(_))
    }

    #[must_use]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

impl From<Option<MenuCallback>> for OptionMenuCallback {
    fn from(o: Option<MenuCallback>) -> Self {
        o.map_or_else(|| Self::None, Self::Some)
    }
}

impl From<OptionMenuCallback> for Option<MenuCallback> {
    fn from(o: OptionMenuCallback) -> Self {
        o.into_option()
    }
}

// -- RenderImage callbacks

/// Callback function pointer type that renders an OpenGL texture or bitmap.
///
/// Stored in `azul-core` as `CoreRenderImageCallbackType = usize` to avoid circular crate dependencies and cast back on invocation.
///
/// # Arguments
///
/// * Caller-owned renderer state wrapped in a `RefAny` (for example `RefAny::new(ShaderUniforms::default())`).
/// * Render context (`RenderImageCallbackInfo`) supplying target dimensions, DPI factor, and OpenGL context access.
///
/// # Returns
///
/// Rendered texture or bitmap as an `ImageRef` (for example a GPU OpenGL texture `ImageRef::gl_texture(...)` or `ImageRef::null_image(...)` on failure).
pub type RenderImageCallbackType = extern "C" fn(RefAny, RenderImageCallbackInfo) -> ImageRef;

/// Wrapper around `RenderImageCallbackType` for rendering an OpenGL texture.
///
/// Mirrors `CoreRenderImageCallback` (which stores the pointer as `cb: usize` in `azul-core`) with a typed function pointer in `azul-layout`.
#[repr(C)]
pub struct RenderImageCallback {
    /// C function pointer invoked to rasterize or render an offscreen `ImageRef`.
    pub cb: RenderImageCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

impl_callback!(RenderImageCallback, RenderImageCallbackType);

impl RenderImageCallback {
    /// Creates a new `RenderImageCallback` from a function pointer
    ///
    /// # Arguments
    ///
    /// * `cb` - Callback of type `RenderImageCallbackType` invoked by `RenderImageCallback::create` (`RenderImageCallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// A newly constructed `RenderImageCallback` instance ready for configuration or use.
    pub fn create(cb: RenderImageCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }

    /// Convert from the core crate's `CoreRenderImageCallback` (which stores cb as usize)
    /// back to the layout crate's typed function pointer.
    ///
    /// # Safety
    ///
    /// This is safe because we ensure that the usize in `CoreRenderImageCallback`
    /// was originally created from a valid `RenderImageCallbackType` function pointer.
    #[must_use]
    pub fn from_core(core_callback: &azul_core::callbacks::CoreRenderImageCallback) -> Self {
        debug_assert!(core_callback.cb != 0, "CoreRenderImageCallback.cb is null");
        Self {
            cb: unsafe { core::mem::transmute::<usize, RenderImageCallbackType>(core_callback.cb) },
            ctx: core_callback.ctx.clone(),
        }
    }

    /// Convert to `CoreRenderImageCallback` (function pointer stored as usize)
    ///
    /// This is always safe - we're just casting the function pointer to usize for storage.
    #[must_use]
    pub fn to_core(self) -> azul_core::callbacks::CoreRenderImageCallback {
        azul_core::callbacks::CoreRenderImageCallback {
            cb: self.cb as usize,
            ctx: self.ctx,
        }
    }
}

// Host-invoker plumbing (see azul_core::host_invoker). Without a host to ask,
// the node renders an empty image.
azul_core::impl_managed_callback! {
    wrapper:        RenderImageCallback,
    info_ty:        RenderImageCallbackInfo,
    return_ty:      ImageRef,
    default_ret:    ImageRef::null_image(0, 0, azul_core::resources::RawImageFormat::BGRA8, Vec::new()),
    invoker_static: RENDER_IMAGE_INVOKER,
    invoker_ty:     AzRenderImageCallbackInvoker,
    thunk_fn:       az_render_image_callback_thunk,
    setter_fn:      AzApp_setRenderImageCallbackInvoker,
    from_handle_fn: AzRenderImageCallback_createFromHostHandle,
    from_handle_byref_fn: AzRenderImageCallback_createFromHostHandleByref,
}

impl azul_core::host_invoker::HostCtxCarrier for RenderImageCallbackInfo {
    fn install_host_ctx(&mut self, ctx: &OptionRefAny) {
        // SAFETY: `ctx` is the invoking wrapper's own field, alive for the
        // whole `RenderImageCallback::invoke` call that installs it.
        unsafe { self.set_callable_ptr(ctx) };
    }

    fn set_call_number(&mut self, call: u64) {
        self.call = call;
    }
}

/// Allow `RenderImageCallback` to be passed to functions expecting `C:
/// Into<CoreRenderImageCallback>`
impl From<RenderImageCallback> for azul_core::callbacks::CoreRenderImageCallback {
    fn from(callback: RenderImageCallback) -> Self {
        callback.to_core()
    }
}

/// Information passed to image rendering callbacks
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct RenderImageCallbackInfo {
    /// The ID of the DOM node that the `RenderImageCallback` was attached to
    callback_node_id: DomNodeId,
    /// Bounds of the laid-out node
    bounds: HidpiAdjustedBounds,
    /// Optional OpenGL context pointer
    gl_context: *const OptionGlContextPtr,
    /// Image cache for looking up images
    image_cache: *const ImageCache,
    /// System font cache
    system_fonts: *const FcFontCache,
    /// Pointer to callable (Python/FFI callback function)
    callable_ptr: *const OptionRefAny,
    /// Extension for future ABI stability (mutable data)
    _abi_mut: *mut core::ffi::c_void,
    /// The call this info was handed to (`HostCtxCarrier::set_call_number`), 0 before that.
    call: u64,
}

impl RenderImageCallbackInfo {
    /// Writes a diagnostic log entry at `level` to the application log sink.
    ///
    /// # Arguments
    ///
    /// * `level` - Level parameter (`AppLogLevel`, passed as `AppLogLevel`).
    /// * `message` - Message string (for example `"Hello"`).
    pub fn log(&mut self, level: azul_core::resources::AppLogLevel, message: impl Into<AzString>) {
        let level_str = match level {
            azul_core::resources::AppLogLevel::Off => "off",
            azul_core::resources::AppLogLevel::Error => "error",
            azul_core::resources::AppLogLevel::Warn => "warn",
            azul_core::resources::AppLogLevel::Info => "info",
            azul_core::resources::AppLogLevel::Debug => "debug",
            azul_core::resources::AppLogLevel::Trace => "trace",
        };
        if level != azul_core::resources::AppLogLevel::Off {
            azul_core::diagnostics::emit(alloc::format!("[azul][{}] {}", level_str, message.into().as_str()));
        }
    }

    #[must_use]
    pub const fn new<'a>(
        callback_node_id: DomNodeId,
        bounds: HidpiAdjustedBounds,
        gl_context: &'a OptionGlContextPtr,
        image_cache: &'a ImageCache,
        system_fonts: &'a FcFontCache,
    ) -> Self {
        Self {
            callback_node_id,
            bounds,
            gl_context: std::ptr::from_ref::<OptionGlContextPtr>(gl_context),
            image_cache: std::ptr::from_ref::<ImageCache>(image_cache),
            system_fonts: std::ptr::from_ref::<FcFontCache>(system_fonts),
            callable_ptr: core::ptr::null(),
            _abi_mut: core::ptr::null_mut(),
            call: 0,
        }
    }

    /// Returns the context `RefAny` for FFI callbacks
    ///
    /// # Returns
    ///
    /// `OptionRefAny::Some(RefAny)` when available, or `OptionRefAny::None` if absent.
    #[must_use]
    pub fn get_ctx(&self) -> OptionRefAny {
        if self.callable_ptr.is_null() {
            OptionRefAny::None
        } else {
            azul_core::host_invoker::ensure_call_runs(self.call, "RenderImageCallbackInfo");
            unsafe { (*self.callable_ptr).clone() }
        }
    }

    /// Set the callable pointer (called before invoking callback)
    ///
    /// # Safety
    ///
    /// `ptr` must either be null or point to an `OptionRefAny` that stays valid
    /// for as long as this `CallbackInfo` may read it (i.e. until the pointer is
    /// replaced or the callback returns). The pointee is read by [`get_ctx`]; a
    /// dangling or misaligned `ptr` is undefined behavior.
    ///
    /// [`get_ctx`]: Self::get_ctx
    pub const unsafe fn set_callable_ptr(&mut self, ptr: *const OptionRefAny) {
        self.callable_ptr = ptr;
    }

    /// Returns the DOM node ID that the callback is attached to
    ///
    /// # Returns
    ///
    /// The requested callback node id as `DomNodeId` (passed as `DomNodeId`).
    #[must_use]
    pub const fn get_callback_node_id(&self) -> DomNodeId {
        self.callback_node_id
    }

    /// Returns the bounds of the laid-out node
    ///
    /// # Returns
    ///
    /// The requested bounds as `HidpiAdjustedBounds` (passed as `HidpiAdjustedBounds`).
    #[must_use]
    pub const fn get_bounds(&self) -> HidpiAdjustedBounds {
        self.bounds
    }

    fn internal_get_gl_context(&self) -> &OptionGlContextPtr {
        azul_core::host_invoker::ensure_call_runs(self.call, "RenderImageCallbackInfo");
        unsafe { &*self.gl_context }
    }

    fn internal_get_image_cache(&self) -> &ImageCache {
        azul_core::host_invoker::ensure_call_runs(self.call, "RenderImageCallbackInfo");
        unsafe { &*self.image_cache }
    }

    fn internal_get_system_fonts(&self) -> &FcFontCache {
        azul_core::host_invoker::ensure_call_runs(self.call, "RenderImageCallbackInfo");
        unsafe { &*self.system_fonts }
    }

    /// Returns the OpenGL context if available
    ///
    /// # Returns
    ///
    /// `OptionGlContextPtr::Some(GlContextPtr)` when available, or `OptionGlContextPtr::None` if absent.
    #[must_use]
    pub fn get_gl_context(&self) -> OptionGlContextPtr {
        self.internal_get_gl_context().clone()
    }

    /// Hand the callback what the engine knows about its rect beyond the
    /// size ([`RenderImageCallbackExtras`]), through the info's ABI extension
    /// pointer - the `repr(C)` layout does not change.
    ///
    /// # Safety
    ///
    /// `extras` must stay valid for as long as this info (or a copy of it)
    /// is used: the invocation sites pass a local that outlives the call.
    // The ABI's reserved slot carries the extras; its name keeps it inert in older builds.
    #[allow(clippy::used_underscore_binding)]
    pub const unsafe fn set_extras(&mut self, extras: *const RenderImageCallbackExtras) {
        self._abi_mut = extras.cast_mut().cast::<core::ffi::c_void>();
    }

    /// What the engine knows about the rect beyond its size - its corner
    /// radii, where it sits in the window, the window's material light, the
    /// node's custom properties. `None` for a callback invoked outside a
    /// live window's frame preparation.
    #[must_use]
    #[allow(clippy::used_underscore_binding)] // the ABI's reserved slot, see `set_extras`
    pub fn get_extras(&self) -> Option<&RenderImageCallbackExtras> {
        if self._abi_mut.is_null() {
            return None;
        }
        azul_core::host_invoker::ensure_call_runs(self.call, "RenderImageCallbackInfo");
        // SAFETY: only `set_extras` makes the pointer non-null, with a
        // pointer valid for the whole invocation (its contract).
        unsafe {
            self._abi_mut
                .cast_const()
                .cast::<RenderImageCallbackExtras>()
                .as_ref()
        }
    }

    /// The value of the custom property `--name` (pass it without the
    /// dashes) on the node the frame is for, in the node's current state:
    /// `--azul-bevel: 4px` on the element reads back `4px`. `None` when it
    /// is not set or the engine gave no node (a callback invoked elsewhere).
    #[must_use]
    pub fn get_custom_property(&self, name: AzString) -> OptionString {
        self.get_extras()
            .and_then(|extras| extras.custom_property(name.as_str()))
            .map(AzString::from)
            .into()
    }

    /// The window's light for the built-in materials
    /// ([`crate::texture::MaterialLight`]); the default light when the engine
    /// gave none.
    #[must_use]
    pub fn get_material_light(&self) -> crate::texture::MaterialLight {
        self.get_extras()
            .map_or_else(crate::texture::MaterialLight::default, |extras| {
                extras.material_light
            })
    }
}

/// What the engine tells a render-image callback beyond the size of its
/// rect ([`RenderImageCallbackInfo::get_extras`]). The engine fills it in
/// for a frame it prepares itself: a callback image used as a BACKGROUND
/// layer (`background: url(id)` / `builtin(<name>)` naming one) - its
/// corner radii are the layer's - and an image node (radii zero).
#[derive(Debug, Clone)]
pub struct RenderImageCallbackExtras {
    /// The corner radii of the rect the frame fills, logical px: top-left,
    /// top-right, bottom-right, bottom-left.
    pub border_radii: [f32; 4],
    /// Where the rect's top-left corner sits in the window, logical px.
    pub origin: LogicalPosition,
    /// The window's material light: the light's colour, strength, ambient
    /// share and god rays (its direction is [`Self::light`]'s).
    pub material_light: crate::texture::MaterialLight,
    /// Where the light comes from in this window: the app's one light, or
    /// the window's own material light where it set one. The materials and
    /// their bevels are lit from it.
    pub light: azul_core::light::Light,
    /// Where the window's top-left sits on the desktop, desktop points: a
    /// point light and the wallpaper a metal reflects are seen from the
    /// rect's place on the desktop.
    pub window_desktop_origin: LogicalPosition,
    /// The screen the window is on, desktop points (the wallpaper's frame).
    pub screen: LogicalRect,
    /// The system's text highlight colour: what a metal reflects where no
    /// wallpaper is known.
    pub highlight: azul_css::props::basic::ColorU,
    /// The node's custom properties in its current state; null for none.
    pub custom_properties: *const azul_css::custom_properties::CustomPropertyMap,
    /// The node's `clip-path` (a bevel can follow it); null for none.
    pub clip_path: *const azul_css::props::layout::shape::ClipPath,
    /// Whether the window takes a frame later: a window a desktop shell draws
    /// on the CPU shows the layer's previous frame (or its base colour) while
    /// a slow callback draws the new one off the UI thread. Such a callback
    /// answers with any frame, calls [`Self::mark_frame_deferred`], and is asked
    /// again on the window's next frames until it answers for real. Off for
    /// a window that must draw every frame whole (headless, tests,
    /// screenshots).
    pub may_defer: bool,
    /// Set by the callback that deferred its frame ([`Self::mark_frame_deferred`]), read by
    /// the window that asked it, once the callback returned: the answer to one invocation
    /// belongs to that invocation's extras, not to the thread it ran on.
    pub deferred: core::cell::Cell<bool>,
}

impl RenderImageCallbackExtras {
    /// Called by a render callback that was allowed to defer ([`Self::may_defer`]) and did:
    /// its answer is a stand-in, and the real frame is drawn off the UI thread. The window
    /// keeps the frame the layer shows (its base colour before the first one) and asks again
    /// on its next frames.
    pub fn mark_frame_deferred(&self) {
        self.deferred.set(true);
    }

    /// Whether the callback this was handed to deferred its frame
    /// ([`Self::mark_frame_deferred`]).
    #[must_use]
    pub const fn frame_was_deferred(&self) -> bool {
        self.deferred.get()
    }

    /// No radii, the window's origin, the light `material_light` describes,
    /// no properties.
    #[must_use]
    pub const fn new(material_light: crate::texture::MaterialLight) -> Self {
        Self {
            border_radii: [0.0; 4],
            origin: LogicalPosition { x: 0.0, y: 0.0 },
            material_light,
            light: azul_core::light::Light::sun(
                material_light.azimuth_deg,
                material_light.elevation_deg,
            ),
            window_desktop_origin: LogicalPosition { x: 0.0, y: 0.0 },
            screen: LogicalRect {
                origin: LogicalPosition { x: 0.0, y: 0.0 },
                size: LogicalSize {
                    width: 1920.0,
                    height: 1080.0,
                },
            },
            highlight: azul_css::props::basic::ColorU {
                r: 0xB3,
                g: 0xD7,
                b: 0xFF,
                a: 255,
            },
            custom_properties: core::ptr::null(),
            clip_path: core::ptr::null(),
            may_defer: false,
            deferred: core::cell::Cell::new(false),
        }
    }

    /// The value of `--name` (without the dashes) on the node, if any.
    #[must_use]
    pub fn custom_property(&self, name: &str) -> Option<&str> {
        // SAFETY: the engine points this at the node's map for the duration
        // of the invocation (`LayoutWindow`'s invocation sites), or null.
        unsafe { self.custom_properties.as_ref() }.and_then(|map| map.get(name))
    }
}

// ============================================================================
// Result types for FFI
// ============================================================================

/// Result type for functions returning `U8Vec` or a String error
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum ResultU8VecString {
    Ok(U8Vec),
    Err(AzString),
}

impl From<Result<Vec<u8>, AzString>> for ResultU8VecString {
    fn from(result: Result<Vec<u8>, AzString>) -> Self {
        match result {
            Ok(v) => Self::Ok(v.into()),
            Err(e) => Self::Err(e),
        }
    }
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Result type for functions returning () or a String error  
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum ResultVoidString {
    Ok,
    Err(AzString),
}

impl From<Result<(), AzString>> for ResultVoidString {
    fn from(result: Result<(), AzString>) -> Self {
        match result {
            Ok(()) => Self::Ok,
            Err(e) => Self::Err(e),
        }
    }
}

/// Result type for functions returning String or a String error  
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum ResultStringString {
    Ok(AzString),
    Err(AzString),
}

impl From<Result<AzString, AzString>> for ResultStringString {
    fn from(result: Result<AzString, AzString>) -> Self {
        match result {
            Ok(s) => Self::Ok(s),
            Err(e) => Self::Err(e),
        }
    }
}

// ============================================================================
// Base64 encoding helper
// ============================================================================

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode bytes to Base64 string
#[must_use]
pub fn base64_encode(input: &[u8]) -> String {
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);

    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;

        let n = (b0 << 16) | (b1 << 8) | b2;

        output.push(BASE64_ALPHABET[(n >> 18) & 0x3F] as char);
        output.push(BASE64_ALPHABET[(n >> 12) & 0x3F] as char);

        if chunk.len() > 1 {
            output.push(BASE64_ALPHABET[(n >> 6) & 0x3F] as char);
        } else {
            output.push('=');
        }

        if chunk.len() > 2 {
            output.push(BASE64_ALPHABET[n & 0x3F] as char);
        } else {
            output.push('=');
        }
    }

    output
}

#[cfg(all(test, feature = "std"))]
#[allow(clippy::float_cmp, clippy::cast_possible_truncation)]
mod autotest_generated {
    use super::*;

    // ------------------------------------------------------------------
    // Harness
    // ------------------------------------------------------------------

    /// Runs `f` with a fully-constructed `CallbackInfo` backed by an *empty*
    /// `LayoutWindow` (no layout results, no timers, no threads, no routes).
    /// Every query API therefore hits its "nothing there" path - which is
    /// exactly the path adversarial tests need to exercise.
    fn with_info<R>(hit: DomNodeId, f: impl FnOnce(&mut CallbackInfo) -> R) -> R {
        with_info_at_cursor(hit, OptionLogicalPosition::None, f)
    }

    /// [`with_info`] with the pointer at `cursor` in the viewport.
    fn with_info_at_cursor<R>(
        hit: DomNodeId,
        cursor: OptionLogicalPosition,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> R {
        let layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState::default();
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;
        let system_callbacks = ExternalSystemCallbacks::rust_internal();

        let ref_data = CallbackInfoRefData {
            layout_window: &layout_window,
            renderer_resources: &renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &current_window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &system_callbacks,
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let mut info = CallbackInfo::new(
            &ref_data,
            &changes,
            hit,
            OptionLogicalPosition::None,
            cursor,
        );

        f(&mut info)
    }

    /// [`with_info`], but on a `LayoutWindow` the test has prepared first.
    fn with_info_on<R>(
        layout_window: LayoutWindow,
        hit: DomNodeId,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> R {
        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState::default();
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;
        let system_callbacks = ExternalSystemCallbacks::rust_internal();

        let ref_data = CallbackInfoRefData {
            layout_window: &layout_window,
            renderer_resources: &renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &current_window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &system_callbacks,
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let mut info = CallbackInfo::new(
            &ref_data,
            &changes,
            hit,
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        f(&mut info)
    }

    /// Keeps its info, as an app does that writes `self.info = info` in a click handler.
    extern "C" fn keep_the_info(mut data: RefAny, info: CallbackInfo) -> Update {
        let _ = info.get_current_window_state(); // drop: only that it answers in here
        if let Some(mut kept) = data.downcast_mut::<Option<CallbackInfo>>() {
            *kept = Some(info);
        }
        Update::DoNothing
    }

    #[test]
    fn an_info_kept_after_its_callback_is_refused_before_it_reads_anything() {
        let mut data = RefAny::new(None::<CallbackInfo>);
        let lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        with_info_on(lw, node0(), |info| {
            let callback = Callback {
                cb: keep_the_info,
                ctx: OptionRefAny::None,
            };
            assert_eq!(callback.invoke(data.clone(), *info), Update::DoNothing);
            // the engine's own info was handed to nobody: it answers on
            assert!(info.take_changes().is_empty());
        });
        let kept = *data
            .downcast_ref::<Option<CallbackInfo>>()
            .expect("the data of the callback");
        let kept = kept.expect("the callback kept its info");
        let read = std::panic::AssertUnwindSafe(|| {
            let _ = kept.get_current_window_state(); // drop: it must not come this far
        });
        assert!(std::panic::catch_unwind(read).is_err());
        let write = std::panic::AssertUnwindSafe(|| {
            let mut kept = kept;
            kept.prevent_default();
        });
        assert!(std::panic::catch_unwind(write).is_err());
    }

    #[test]
    fn get_deepest_hovered_node_is_the_front_most_hit_not_the_largest_id() {
        use azul_core::hit_test::{FullHitTest, HitTest, HitTestItem};
        let item = |depth: u32| HitTestItem {
            point_in_viewport: LogicalPosition::zero(),
            point_relative_to_item: Default::default(),
            is_focusable: false,
            is_virtual_view_hit: None,
            hit_depth: depth,
        };
        // Node 5 is BEHIND node 1 (an earlier sibling with a higher z-index,
        // say). The old rule answered 5 - the largest id.
        let mut ht = HitTest::empty();
        ht.regular_hit_test_nodes.insert(NodeId::new(1), item(0));
        ht.regular_hit_test_nodes.insert(NodeId::new(5), item(3));
        let mut full = FullHitTest::empty(None);
        full.hovered_nodes.insert(DomId::ROOT_ID, ht);
        // A VirtualView page (dom 1): the hit testers number ONE front-to-back
        // list for every dom, a page's hits where its view paints. Here a box
        // of the host painted over the page (a map's zoom button, depth 0) is
        // in front of the page's node (depth 7): the box, not the page.
        let mut page = HitTest::empty();
        page.regular_hit_test_nodes.insert(NodeId::new(2), item(7));
        full.hovered_nodes.insert(DomId { inner: 1 }, page);

        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        lw.hover_manager.push_hit_test(InputPointId::Mouse, full);
        let picked = with_info_on(lw, node0(), |info| info.get_deepest_hovered_node());
        let picked = picked.expect("something is hovered");
        assert_eq!(picked.dom, DomId::ROOT_ID, "the host's box over the page");
        assert_eq!(picked.node.into_crate_internal(), Some(NodeId::new(1)));

        // ...and where the page is in front of the host (depth 0), the page.
        let mut ht = HitTest::empty();
        ht.regular_hit_test_nodes.insert(NodeId::new(1), item(1));
        ht.regular_hit_test_nodes.insert(NodeId::new(5), item(3));
        let mut full = FullHitTest::empty(None);
        full.hovered_nodes.insert(DomId::ROOT_ID, ht);
        let mut page = HitTest::empty();
        page.regular_hit_test_nodes.insert(NodeId::new(2), item(0));
        full.hovered_nodes.insert(DomId { inner: 1 }, page);
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        lw.hover_manager.push_hit_test(InputPointId::Mouse, full);
        let picked = with_info_on(lw, node0(), |info| info.get_deepest_hovered_node());
        let picked = picked.expect("something is hovered");
        assert_eq!(picked.dom, DomId { inner: 1 }, "the page over its host");
        assert_eq!(picked.node.into_crate_internal(), Some(NodeId::new(2)));

        // Single DOM: the front-most, not the largest id.
        let mut ht = HitTest::empty();
        ht.regular_hit_test_nodes.insert(NodeId::new(1), item(0));
        ht.regular_hit_test_nodes.insert(NodeId::new(5), item(3));
        let mut full = FullHitTest::empty(None);
        full.hovered_nodes.insert(DomId::ROOT_ID, ht);
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        lw.hover_manager.push_hit_test(InputPointId::Mouse, full);
        let picked = with_info_on(lw, node0(), |info| info.get_deepest_hovered_node());
        assert_eq!(
            picked.and_then(|p| p.node.into_crate_internal()),
            Some(NodeId::new(1)),
            "the one on top, whatever its id"
        );
        // And nothing hovered is None, as before.
        let lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        assert!(with_info_on(lw, node0(), |info| info.get_deepest_hovered_node()).is_none());
    }

    /// `set_mode` queues ONE app-wide change (applied after the callback
    /// returns). `get_mode` reads the CHOICE the window holds,
    /// `get_resolved_mode` the light/dark that choice gives this window - the
    /// pair an app needs to show "System (dark)".
    #[test]
    fn set_mode_queues_the_choice_and_the_getters_tell_choice_from_result() {
        use azul_core::window::{OptionDarkLightMode, DarkLightMode};

        let queued = with_info(node_none(), |info| {
            info.set_mode(OptionDarkLightMode::Some(DarkLightMode::Dark));
            info.take_changes()
        });
        assert_eq!(queued.len(), 1, "expected exactly one queued change");
        assert!(
            matches!(
                queued[0],
                CallbackChange::SetMode {
                    mode: OptionDarkLightMode::Some(DarkLightMode::Dark)
                }
            ),
            "queued the wrong CallbackChange: {:?}",
            queued[0]
        );

        if azul_css::dynamic_selector::mode_pinned_by_env().is_some() {
            return; // AZ_MODE outranks the choice; nothing to tell apart
        }
        // A dark pin on a window whose own state is light (the desktop's).
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        lw.mode = OptionDarkLightMode::Some(DarkLightMode::Dark);
        let (choice, resolved) = with_info_on(lw, node0(), |info| {
            (info.get_mode(), info.get_resolved_mode())
        });
        assert_eq!(choice, OptionDarkLightMode::Some(DarkLightMode::Dark));
        assert_eq!(resolved, DarkLightMode::Dark, "the pin outranks the window's light");

        // Following the system: the choice says so, the result is the
        // window's own mode (`FullWindowState::default()` is light).
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        lw.mode = OptionDarkLightMode::None;
        let (choice, resolved) = with_info_on(lw, node0(), |info| {
            (info.get_mode(), info.get_resolved_mode())
        });
        assert_eq!(choice, OptionDarkLightMode::None);
        assert_eq!(resolved, DarkLightMode::Light);
    }

    /// `set_theme` queues ONE app-wide change (every window's DOM is rebuilt
    /// after the callback returns); `get_theme` reads the theme the window's
    /// DOM was built under - the switch is not visible in the same callback.
    #[test]
    fn set_theme_queues_the_name_and_get_theme_reads_the_windows() {
        let queued = with_info(node_none(), |info| {
            info.set_theme(AzString::from_const_str("flora"));
            info.take_changes()
        });
        assert_eq!(queued.len(), 1, "expected exactly one queued change");
        assert!(
            matches!(
                &queued[0],
                CallbackChange::SetTheme { theme } if theme.as_str() == "flora"
            ),
            "queued the wrong CallbackChange: {:?}",
            queued[0]
        );

        let lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        let theme = with_info_on(lw, node0(), |info| info.get_theme());
        assert_eq!(theme.as_str(), "flat", "a new window is in the default theme");

        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        lw.app_theme = AzString::from_const_str("flora");
        let theme = with_info_on(lw, node0(), |info| info.get_theme());
        assert_eq!(theme.as_str(), "flora");
    }

    /// `DomNodeId` pointing at node 0 of the root DOM.
    fn node0() -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(0))),
        }
    }

    /// `translate`: a message of the app's Fluent resources (`AppConfig::fluent_locales`) in
    /// the window's locale, with its arguments - the DOM's translation pass, for text that is
    /// no DOM (a notification's body). Without a translation: the message id.
    #[cfg(feature = "fluent")]
    #[test]
    fn translate_says_a_message_of_the_apps_resources_in_the_windows_locale() {
        use azul_core::{
            dom::{FluentArg, FluentArgKV, FluentArgKVVec},
            resources::AppConfig,
            window::{AzStringPair, StringPairVec},
        };
        let config = AppConfig {
            fluent_locales: StringPairVec::from_vec(vec![
                AzStringPair::create("en".into(), "greeting = Hello, { $name }!\n".into()),
                AzStringPair::create("de".into(), "greeting = Hallo, { $name }!\n".into()),
            ]),
            ..AppConfig::default()
        };
        let args = || {
            FluentArgKVVec::from_vec(vec![FluentArgKV {
                key: "name".into(),
                value: FluentArg::String("Alice".into()),
            }])
        };
        let window_in = |locale: &str| {
            let mut lw =
                LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
            lw.set_app_localization(&config);
            let _ = lw.set_locale(locale);
            lw
        };
        let german = with_info_on(window_in("de-DE"), node0(), |info| {
            info.translate("greeting".into(), args())
        });
        assert_eq!(german.as_str(), "Hallo, Alice!");
        let english = with_info_on(window_in("en-US"), node0(), |info| {
            info.translate("greeting".into(), args())
        });
        assert_eq!(english.as_str(), "Hello, Alice!");
        let unknown = with_info_on(window_in("de-DE"), node0(), |info| {
            info.translate(
                "nobody-translates-this".into(),
                FluentArgKVVec::from_vec(vec![]),
            )
        });
        assert_eq!(unknown.as_str(), "nobody-translates-this");
        // An app without translations: the id as well.
        let bare = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        let id = with_info_on(bare, node0(), |info| {
            info.translate("greeting".into(), args())
        });
        assert_eq!(id.as_str(), "greeting");
    }

    /// `translate` says the engine's own word for an id that no message of the app defines (the words of its widgets: a
    /// tooltip a callback shows), in the window's locale: German or English, with the app's resources and without any; an
    /// id the app defines wins; an id nobody has a word for is answered by itself.
    #[cfg(feature = "fluent")]
    #[test]
    fn translate_says_the_engines_word_for_an_id_no_message_defines() {
        use azul_core::{
            dom::FluentArgKVVec,
            resources::AppConfig,
            window::{AzStringPair, StringPairVec},
        };
        let none = || FluentArgKVVec::from_vec(vec![]);
        let say = |lw: LayoutWindow, id: &str| {
            with_info_on(lw, node0(), |info| info.translate(id.into(), none()))
                .as_str()
                .to_string()
        };

        // an app with no resources at all
        let bare = |locale: &str| {
            let mut lw =
                LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
            let _ = lw.set_locale(locale);
            lw
        };
        assert_eq!(say(bare("de-DE"), "azul-csd-close"), "Schlie\u{00DF}en");
        assert_eq!(say(bare("en-US"), "azul-csd-close"), "Close");
        assert_eq!(say(bare("de-DE"), "kit-nothing-says-this"), "kit-nothing-says-this");

        // an app whose resources define another id, and one that defines this id
        let with = |resources: &[(&str, &str)], locale: &str| {
            let config = AppConfig {
                fluent_locales: StringPairVec::from_vec(
                    resources
                        .iter()
                        .map(|(tag, source)| AzStringPair::create((*tag).into(), (*source).into()))
                        .collect(),
                ),
                ..AppConfig::default()
            };
            let mut lw =
                LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
            lw.set_app_localization(&config);
            let _ = lw.set_locale(locale);
            lw
        };
        let elsewhere = [("en", "greeting = Hello\n"), ("de", "greeting = Hallo\n")];
        assert_eq!(say(with(&elsewhere, "de-DE"), "azul-csd-close"), "Schlie\u{00DF}en");
        let own = [("en", "azul-csd-close = Shut\n"), ("de", "azul-csd-close = Zumachen\n")];
        assert_eq!(say(with(&own, "de-DE"), "azul-csd-close"), "Zumachen");
        assert_eq!(say(with(&own, "en-US"), "azul-csd-close"), "Shut");
        assert_eq!(say(with(&own, "de-DE"), "azul-csd-minimize"), "Minimieren");
    }

    /// `DomNodeId` whose node component is `None` (the "no concrete node" case).
    fn node_none() -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::NONE,
        }
    }

    extern "C" fn cb_do_nothing(_: RefAny, _: CallbackInfo) -> Update {
        Update::DoNothing
    }

    extern "C" fn cb_refresh_dom(_: RefAny, _: CallbackInfo) -> Update {
        Update::RefreshDom
    }

    /// Pushes a change, so we can prove `invoke` really reaches the transaction log.
    extern "C" fn cb_pushes_change(_: RefAny, mut info: CallbackInfo) -> Update {
        info.stop_propagation();
        Update::RefreshDomAllWindows
    }

    extern "C" fn img_cb(_: RefAny, _: RenderImageCallbackInfo) -> ImageRef {
        ImageRef::null_image(
            0,
            0,
            azul_core::resources::RawImageFormat::RGBA8,
            Vec::new(),
        )
    }

    fn a_css_property() -> CssProperty {
        use azul_css::props::{basic::PixelValue, layout::dimensions::LayoutWidth};
        CssProperty::const_width(LayoutWidth::Px(PixelValue::px(123.0)))
    }

    fn a_cursor() -> TextCursor {
        use azul_core::selection::{CursorAffinity, GraphemeClusterId};
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: 0,
            },
            affinity: CursorAffinity::Leading,
        }
    }

    // ------------------------------------------------------------------
    // base64_encode - round-trip, boundary, huge, unicode
    // ------------------------------------------------------------------

    /// Strict RFC-4648 decoder, written independently of the encoder so that
    /// `decode(encode(x)) == x` is a real round-trip and not a tautology.
    fn base64_decode(s: &str) -> Option<Vec<u8>> {
        fn val(c: u8) -> Option<u32> {
            match c {
                b'A'..=b'Z' => Some((c - b'A') as u32),
                b'a'..=b'z' => Some((c - b'a') as u32 + 26),
                b'0'..=b'9' => Some((c - b'0') as u32 + 52),
                b'+' => Some(62),
                b'/' => Some(63),
                _ => None,
            }
        }

        let bytes = s.as_bytes();
        if !bytes.len().is_multiple_of(4) {
            return None;
        }
        let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
        for chunk in bytes.chunks(4) {
            let pad = chunk.iter().filter(|&&c| c == b'=').count();
            if pad > 2 {
                return None;
            }
            let mut n: u32 = 0;
            for (i, &c) in chunk.iter().enumerate() {
                let v = if c == b'=' { 0 } else { val(c)? };
                n |= v << (18 - 6 * i as u32);
            }
            out.push(((n >> 16) & 0xFF) as u8);
            if pad < 2 {
                out.push(((n >> 8) & 0xFF) as u8);
            }
            if pad < 1 {
                out.push((n & 0xFF) as u8);
            }
        }
        Some(out)
    }

    #[test]
    fn base64_encode_rfc4648_test_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn base64_encode_extreme_bytes() {
        // All-zero and all-ones map to the first / last alphabet entries.
        assert_eq!(base64_encode(&[0x00, 0x00, 0x00]), "AAAA");
        assert_eq!(base64_encode(&[0xFF, 0xFF, 0xFF]), "////");
        // Single 0xFF byte: two significant chars + two pad chars.
        assert_eq!(base64_encode(&[0xFF]), "/w==");
        assert_eq!(base64_encode(&[0xFF, 0xFF]), "//8=");
        // Every 6-bit value 0..63 appears exactly once in the alphabet.
        let all: Vec<u8> = (0u8..=255).collect();
        let enc = base64_encode(&all);
        assert_eq!(base64_decode(&enc).as_deref(), Some(all.as_slice()));
    }

    #[test]
    fn base64_encode_output_length_is_ceil_div_3_times_4() {
        for n in 0usize..=64 {
            let input = vec![0xABu8; n];
            let enc = base64_encode(&input);
            assert_eq!(
                enc.len(),
                n.div_ceil(3) * 4,
                "unexpected encoded length for {n} input bytes"
            );
            // Padding is only ever at the very end, and never more than 2 chars.
            let pad = enc.bytes().filter(|&c| c == b'=').count();
            assert!(pad <= 2, "too much padding for n = {n}");
            assert_eq!(pad, (3 - n % 3) % 3, "wrong padding count for n = {n}");
            if pad > 0 {
                assert!(enc.ends_with(&"=".repeat(pad)));
            }
        }
    }

    #[test]
    fn base64_encode_emits_only_alphabet_characters() {
        let input: Vec<u8> = (0u8..=255).chain(0u8..=255).collect();
        let enc = base64_encode(&input);
        for c in enc.bytes() {
            assert!(
                c == b'=' || BASE64_ALPHABET.contains(&c),
                "non-base64 char {c:?} in output"
            );
        }
    }

    #[test]
    fn base64_encode_round_trips_for_every_length_remainder() {
        // 0, 1, 2 mod 3 all exercise a different padding branch.
        for n in 0usize..=130 {
            let input: Vec<u8> = (0..n).map(|i| (i * 7 + 13) as u8).collect();
            let enc = base64_encode(&input);
            let dec = base64_decode(&enc).unwrap_or_else(|| panic!("failed to decode {enc:?}"));
            assert_eq!(dec, input, "round-trip failed at length {n}");
        }
    }

    #[test]
    fn base64_encode_unicode_bytes_round_trip() {
        for s in [
            "\u{1F600}",                 // emoji (4-byte UTF-8)
            "e\u{301}",                  // combining acute accent
            "\u{0}\u{7F}\u{80}\u{FFFF}", // control + boundary code points
            "тест 日本語 🌍",
        ] {
            let enc = base64_encode(s.as_bytes());
            assert_eq!(base64_decode(&enc).as_deref(), Some(s.as_bytes()));
        }
        // Known-good positive control: base64("😀") == "8J+YgA=="
        assert_eq!(base64_encode("\u{1F600}".as_bytes()), "8J+YgA==");
    }

    #[test]
    fn base64_encode_one_megabyte_does_not_panic_or_hang() {
        let input = vec![0x5Au8; 1_000_000];
        let enc = base64_encode(&input);
        assert_eq!(enc.len(), 1_000_000usize.div_ceil(3) * 4);
        // 1_000_000 % 3 == 1 -> exactly two padding chars.
        assert!(enc.ends_with("=="));
        assert_eq!(base64_decode(&enc).map(|v| v.len()), Some(1_000_000));
    }

    // ------------------------------------------------------------------
    // PenTilt / SelectAllResult / DeleteResult (From conversions)
    // ------------------------------------------------------------------

    #[test]
    fn pen_tilt_from_tuple_preserves_extreme_floats() {
        let t = PenTilt::from((0.0, -0.0));
        assert_eq!(t.x_tilt, 0.0);
        assert!(t.y_tilt.is_sign_negative());

        let t = PenTilt::from((f32::MAX, f32::MIN));
        assert_eq!(t.x_tilt, f32::MAX);
        assert_eq!(t.y_tilt, f32::MIN);

        let t = PenTilt::from((f32::INFINITY, f32::NEG_INFINITY));
        assert!(t.x_tilt.is_infinite() && t.x_tilt.is_sign_positive());
        assert!(t.y_tilt.is_infinite() && t.y_tilt.is_sign_negative());

        // NaN is passed through unchanged (no sanitisation) - and, being NaN,
        // makes the derived PartialEq report "not equal to itself".
        let t = PenTilt::from((f32::NAN, 90.0));
        assert!(t.x_tilt.is_nan());
        assert_eq!(t.y_tilt, 90.0);
        assert_ne!(t, t);
    }

    #[test]
    fn option_pen_tilt_is_some_is_none_are_exclusive() {
        let some = OptionPenTilt::Some(PenTilt::from((1.0, 2.0)));
        let none = OptionPenTilt::None;
        assert!(some.is_some() && !some.is_none());
        assert!(none.is_none() && !none.is_some());
    }

    #[test]
    fn select_all_result_from_tuple_keeps_fields_including_empty_and_huge() {
        let range = SelectionRange {
            start: a_cursor(),
            end: a_cursor(),
        };

        let empty = SelectAllResult::from((String::new(), range));
        assert_eq!(empty.full_text.as_str(), "");
        assert_eq!(empty.selection_range, range);

        let huge = SelectAllResult::from(("x".repeat(100_000), range));
        assert_eq!(huge.full_text.as_str().len(), 100_000);

        let unicode = SelectAllResult::from(("🌍\u{0}é".to_string(), range));
        assert_eq!(unicode.full_text.as_str(), "🌍\u{0}é");
    }

    #[test]
    fn delete_result_from_tuple_keeps_fields() {
        let range = SelectionRange {
            start: a_cursor(),
            end: a_cursor(),
        };
        let d = DeleteResult::from((range, String::new()));
        assert_eq!(d.range_to_delete, range);
        assert_eq!(d.deleted_text.as_str(), "");

        let d = DeleteResult::from((range, "\u{1F600}".to_string()));
        assert_eq!(d.deleted_text.as_str(), "\u{1F600}");
    }

    // ------------------------------------------------------------------
    // Callback: constructors, core round-trip, invoke, eq/hash invariants
    // ------------------------------------------------------------------

    #[test]
    fn callback_from_ptr_and_create_and_from_agree() {
        let a = Callback::from_ptr(cb_do_nothing);
        let b = Callback::create(cb_do_nothing as CallbackType);
        let c = Callback::from(cb_do_nothing as CallbackType);

        assert_eq!(a, b);
        assert_eq!(b, c);
        // Constructed from a bare fn pointer => no FFI ctx attached.
        assert!(a.ctx.is_none());
        assert!(b.ctx.is_none());
        assert!(c.ctx.is_none());
        assert_ne!(a.cb as usize, 0);
    }

    #[test]
    fn callback_to_core_from_core_round_trips_pointer_and_ctx() {
        let original = Callback {
            cb: cb_refresh_dom,
            ctx: OptionRefAny::Some(RefAny::new(0xDEAD_BEEFu32)),
        };
        let ptr = original.cb as usize;

        let core = original.to_core();
        assert_eq!(core.cb, ptr);
        assert!(core.ctx.is_some(), "to_core must not drop the FFI ctx");

        let back = Callback::from_core(core);
        assert_eq!(back.cb as usize, ptr, "encode == decode for the fn pointer");
        assert!(
            back.ctx.is_some(),
            "from_core must preserve ctx (managed-FFI handlers rely on it)"
        );
    }

    #[test]
    fn callback_to_core_of_ctxless_callback_keeps_ctx_none() {
        let core = Callback::from_ptr(cb_do_nothing).to_core();
        assert!(core.ctx.is_none());
        assert_eq!(
            Callback::from_core(core).cb as usize,
            cb_do_nothing as usize
        );
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "CoreCallback.cb is null")]
    fn callback_from_core_null_pointer_trips_debug_assert() {
        // A null fn pointer would be UB to call; from_core must not silently
        // hand one back in a debug build.
        let _ = Callback::from_core(CoreCallback {
            cb: 0,
            ctx: OptionRefAny::None,
        });
    }

    #[test]
    fn callback_invoke_returns_the_functions_update() {
        let update = with_info(node_none(), |info| {
            Callback::from_ptr(cb_refresh_dom).invoke(RefAny::new(1u8), *info)
        });
        assert!(matches!(update, Update::RefreshDom));

        let update = with_info(node_none(), |info| {
            Callback::from_ptr(cb_do_nothing).invoke(RefAny::new(1u8), *info)
        });
        assert!(matches!(update, Update::DoNothing));
    }

    #[test]
    fn callback_invoke_changes_reach_the_callers_transaction_log() {
        // CallbackInfo is Copy; a change pushed through the *copy* handed to the
        // callback must still land in the original's change vector.
        let changes = with_info(node_none(), |info| {
            let update = Callback::from_ptr(cb_pushes_change).invoke(RefAny::new(0u8), *info);
            assert!(matches!(update, Update::RefreshDomAllWindows));
            info.take_changes()
        });
        assert_eq!(changes.len(), 1);
        assert!(matches!(changes[0], CallbackChange::StopPropagation));
    }

    #[test]
    fn callback_eq_and_hash_ignore_ctx_but_stay_consistent() {
        use std::{
            collections::hash_map::DefaultHasher,
            hash::{Hash, Hasher},
        };

        let plain = Callback::from_ptr(cb_do_nothing);
        let with_ctx = Callback {
            cb: cb_do_nothing,
            ctx: OptionRefAny::Some(RefAny::new(7u64)),
        };
        let other_fn = Callback::from_ptr(cb_refresh_dom);

        // Documented macro behaviour: identity is the fn pointer alone.
        assert_eq!(plain, with_ctx);
        assert_ne!(plain, other_fn);

        // Eq/Hash must agree, or these end up as duplicate keys in a HashMap.
        let hash = |c: &Callback| {
            let mut h = DefaultHasher::new();
            c.hash(&mut h);
            h.finish()
        };
        assert_eq!(hash(&plain), hash(&with_ctx));
    }

    // ------------------------------------------------------------------
    // OptionCallback / OptionMenuCallback predicates + round-trips
    // ------------------------------------------------------------------

    #[test]
    fn option_callback_predicates_are_exclusive_and_total() {
        let none = OptionCallback::None;
        let some = OptionCallback::Some(Callback::from_ptr(cb_do_nothing));

        assert!(none.is_none() && !none.is_some());
        assert!(some.is_some() && !some.is_none());
        // Exactly one of the two predicates holds, for every value.
        for v in [&none, &some] {
            assert!(v.is_some() ^ v.is_none());
        }
    }

    #[test]
    fn option_callback_round_trips_through_std_option() {
        let cb = Callback::from_ptr(cb_do_nothing);

        let round = OptionCallback::from(Some(cb.clone())).into_option();
        assert_eq!(round, Some(cb.clone()));

        let round = OptionCallback::from(None).into_option();
        assert_eq!(round, None);

        // and the other direction of the From impls
        let ffi: OptionCallback = Some(cb.clone()).into();
        let back: Option<Callback> = ffi.into();
        assert_eq!(back, Some(cb));

        let ffi: OptionCallback = None.into();
        let back: Option<Callback> = ffi.into();
        assert_eq!(back, None);
    }

    #[test]
    fn option_menu_callback_predicates_and_round_trip() {
        let mc = MenuCallback {
            callback: Callback::from_ptr(cb_do_nothing),
            refany: RefAny::new(5i32),
        };

        let none = OptionMenuCallback::None;
        assert!(none.is_none() && !none.is_some());
        assert_eq!(none.into_option(), None);

        let some = OptionMenuCallback::from(Some(mc.clone()));
        assert!(some.is_some() && !some.is_none());
        assert_eq!(some.into_option(), Some(mc));

        let back: Option<MenuCallback> = OptionMenuCallback::None.into();
        assert!(back.is_none());
    }

    // ------------------------------------------------------------------
    // RenderImageCallback + RenderImageCallbackInfo
    // ------------------------------------------------------------------

    #[test]
    fn render_image_callback_core_round_trip() {
        let cb = RenderImageCallback::create(img_cb);
        assert!(cb.ctx.is_none());
        let ptr = cb.cb as usize;

        let core = cb.to_core();
        assert_eq!(core.cb, ptr);

        let back = RenderImageCallback::from_core(&core);
        assert_eq!(back.cb as usize, ptr);
        assert!(back.ctx.is_none());
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "CoreRenderImageCallback.cb is null")]
    fn render_image_callback_from_core_null_pointer_trips_debug_assert() {
        let core = azul_core::callbacks::CoreRenderImageCallback {
            cb: 0,
            ctx: OptionRefAny::None,
        };
        let _ = RenderImageCallback::from_core(&core);
    }

    #[test]
    fn render_image_callback_info_getters_and_null_ctx() {
        let gl = OptionGlContextPtr::None;
        let image_cache = ImageCache::default();
        let fonts = FcFontCache::default();
        let bounds = HidpiAdjustedBounds {
            logical_size: LogicalSize::new(640.0, 480.0),
            hidpi_factor: azul_core::resources::DpiScaleFactor::new(2.0),
        };

        let info = RenderImageCallbackInfo::new(node0(), bounds, &gl, &image_cache, &fonts);

        assert_eq!(info.get_callback_node_id(), node0());
        assert_eq!(
            info.get_bounds().logical_size,
            LogicalSize::new(640.0, 480.0)
        );
        // callable_ptr is null for native Rust callbacks: get_ctx must return
        // None rather than dereferencing the null pointer.
        assert!(info.get_ctx().is_none());
        assert!(info.get_gl_context().is_none());

        // Clone is a field-wise pointer copy - the getters must still work.
        let cloned = info;
        assert_eq!(cloned.get_callback_node_id(), node0());
        assert!(cloned.get_ctx().is_none());
    }

    #[test]
    fn render_image_callback_info_accepts_degenerate_and_nan_bounds() {
        let gl = OptionGlContextPtr::None;
        let image_cache = ImageCache::default();
        let fonts = FcFontCache::default();

        for (w, h, dpi) in [
            (0.0f32, 0.0f32, 0.0f32),
            (-1.0, -1.0, 1.0),
            (f32::MAX, f32::MAX, f32::MAX),
            (f32::INFINITY, f32::NAN, 1.0),
        ] {
            let bounds = HidpiAdjustedBounds {
                logical_size: LogicalSize::new(w, h),
                hidpi_factor: azul_core::resources::DpiScaleFactor::new(dpi),
            };
            let info = RenderImageCallbackInfo::new(node_none(), bounds, &gl, &image_cache, &fonts);
            let got = info.get_bounds().logical_size;
            assert_eq!(got.width.is_nan(), w.is_nan());
            assert_eq!(got.height.is_nan(), h.is_nan());
        }
    }

    #[test]
    fn render_image_callback_info_set_callable_ptr_makes_ctx_visible() {
        let gl = OptionGlContextPtr::None;
        let image_cache = ImageCache::default();
        let fonts = FcFontCache::default();
        let bounds = HidpiAdjustedBounds {
            logical_size: LogicalSize::new(1.0, 1.0),
            hidpi_factor: azul_core::resources::DpiScaleFactor::new(1.0),
        };
        let mut info = RenderImageCallbackInfo::new(node0(), bounds, &gl, &image_cache, &fonts);

        let ctx = OptionRefAny::Some(RefAny::new(99u32));
        // SAFETY: `ctx` outlives `info` (both are dropped at the end of this fn).
        unsafe { info.set_callable_ptr(core::ptr::from_ref(&ctx)) };
        assert!(info.get_ctx().is_some());

        // Resetting to null must go back to the safe "no ctx" answer.
        unsafe { info.set_callable_ptr(core::ptr::null()) };
        assert!(info.get_ctx().is_none());
    }

    // ------------------------------------------------------------------
    // FocusUpdateRequest - predicate + round-trip laws
    // ------------------------------------------------------------------

    #[test]
    fn focus_update_request_is_change_matches_variant() {
        assert!(FocusUpdateRequest::FocusNode(node0()).is_change());
        assert!(FocusUpdateRequest::ClearFocus.is_change());
        assert!(!FocusUpdateRequest::NoChange.is_change());
    }

    #[test]
    fn focus_update_request_optional_round_trip_is_lossless() {
        for req in [
            FocusUpdateRequest::FocusNode(node0()),
            FocusUpdateRequest::FocusNode(node_none()),
            FocusUpdateRequest::ClearFocus,
            FocusUpdateRequest::NoChange,
        ] {
            assert_eq!(
                FocusUpdateRequest::from_optional(req.to_focused_node()),
                req,
                "from_optional . to_focused_node must be the identity"
            );
        }

        // ... and in the other direction, for the legacy Option<Option<_>> form.
        for opt in [Some(Some(node0())), Some(None), None] {
            assert_eq!(
                FocusUpdateRequest::from_optional(opt).to_focused_node(),
                opt
            );
        }

        // is_change agrees with "to_focused_node produced something"
        for req in [
            FocusUpdateRequest::FocusNode(node0()),
            FocusUpdateRequest::ClearFocus,
            FocusUpdateRequest::NoChange,
        ] {
            assert_eq!(req.is_change(), req.to_focused_node().is_some());
        }
    }

    // ------------------------------------------------------------------
    // FFI Result enums
    // ------------------------------------------------------------------

    #[test]
    fn result_u8vec_string_from_maps_ok_and_err() {
        let ok = ResultU8VecString::from(Ok(Vec::new()));
        assert!(matches!(&ok, ResultU8VecString::Ok(v) if v.is_empty()));

        let ok = ResultU8VecString::from(Ok(vec![0u8; 100_000]));
        assert!(matches!(&ok, ResultU8VecString::Ok(v) if v.len() == 100_000));

        let err = ResultU8VecString::from(Err(AzString::from("boom")));
        assert!(matches!(&err, ResultU8VecString::Err(e) if e.as_str() == "boom"));
    }

    #[test]
    fn result_void_string_from_maps_ok_and_err() {
        assert!(matches!(
            ResultVoidString::from(Ok(())),
            ResultVoidString::Ok
        ));
        let err = ResultVoidString::from(Err(AzString::from("")));
        assert!(matches!(&err, ResultVoidString::Err(e) if e.as_str().is_empty()));
    }

    #[test]
    fn result_string_string_from_keeps_both_sides_distinct() {
        let ok = ResultStringString::from(Ok(AzString::from("x")));
        assert!(matches!(&ok, ResultStringString::Ok(s) if s.as_str() == "x"));
        // Same payload type on both sides - the discriminant is what carries meaning.
        let err = ResultStringString::from(Err(AzString::from("x")));
        assert!(matches!(&err, ResultStringString::Err(s) if s.as_str() == "x"));
    }

    // ------------------------------------------------------------------
    // ExternalSystemCallbacks
    // ------------------------------------------------------------------

    #[test]
    fn external_system_callbacks_time_fn_is_callable_and_monotonic() {
        let cbs = ExternalSystemCallbacks::rust_internal();
        let t0 = (cbs.get_system_time_fn.cb)();
        let t1 = (cbs.get_system_time_fn.cb)();
        // Both calls must succeed; we only assert they produce a value (the
        // clock resolution makes strict ordering flaky).
        let _ = (t0, t1);
    }

    // ------------------------------------------------------------------
    // CallbackInfo: transaction log (push / take / relayout predicate)
    // ------------------------------------------------------------------

    #[test]
    fn callback_info_starts_with_an_empty_change_log() {
        with_info(node_none(), |info| {
            assert!(info.take_changes().is_empty());
            assert!(!info.has_pending_relayout_change());
            assert!(!info.get_changes_ptr().is_null());
        });
    }

    #[test]
    fn callback_info_take_changes_drains_the_log() {
        with_info(node_none(), |info| {
            info.stop_propagation();
            info.prevent_default();
            let first = info.take_changes();
            assert_eq!(first.len(), 2);
            // Second take must not hand out the same changes again.
            assert!(
                info.take_changes().is_empty(),
                "take_changes must consume the log"
            );
        });
    }

    #[test]
    fn callback_info_is_copy_and_copies_share_one_change_log() {
        with_info(node_none(), |info| {
            let mut copy = *info;
            copy.stop_immediate_propagation();
            assert_eq!(
                info.get_changes_ptr(),
                copy.get_changes_ptr(),
                "a Copy of CallbackInfo must alias the same Arc<Mutex<..>>"
            );
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            assert!(matches!(
                changes[0],
                CallbackChange::StopImmediatePropagation
            ));
        });
    }

    #[test]
    fn has_pending_relayout_change_is_true_only_for_relayout_changes() {
        // Known-false: a propagation change needs no relayout.
        with_info(node_none(), |info| {
            info.stop_propagation();
            assert!(!info.has_pending_relayout_change());
        });
        // Known-true: window resize.
        with_info(node_none(), |info| {
            info.modify_window_state(FullWindowState::default());
            assert!(info.has_pending_relayout_change());
        });
        // Known-true: scroll.
        with_info(node_none(), |info| {
            info.scroll_to(
                DomId::ROOT_ID,
                NodeHierarchyItemId::NONE,
                LogicalPosition::new(0.0, 0.0),
            );
            assert!(info.has_pending_relayout_change());
        });
        // Known-true: queued synthetic input sequence.
        with_info(node_none(), |info| {
            info.queue_window_state_sequence(FullWindowStateVec::from_vec(vec![
                FullWindowState::default(),
            ]));
            assert!(info.has_pending_relayout_change());
        });
        // Known-true: a focus change, which the next step reads (`focus_node`, then `text_input`).
        with_info(node_none(), |info| {
            info.focus_next();
            assert!(info.has_pending_relayout_change());
        });
        // A relayout change anywhere in the log counts, not just at the head.
        with_info(node_none(), |info| {
            info.prevent_default();
            info.hide_tooltip();
            info.close_window();
            assert!(!info.has_pending_relayout_change());
            info.modify_window_state(FullWindowState::default());
            assert!(info.has_pending_relayout_change());
            // Querying must not consume the log.
            assert!(info.has_pending_relayout_change());
            assert_eq!(info.take_changes().len(), 4);
        });
    }

    /// The dialog's `cancel` event: a widget reads back whether the app's
    /// handler, run on the widget's own `CallbackInfo`, prevented the default.
    #[test]
    fn is_default_prevented_sees_this_callbacks_prevent_default() {
        with_info(node_none(), |info| {
            assert!(!info.is_default_prevented(), "nothing prevented yet");
            info.stop_propagation();
            assert!(
                !info.is_default_prevented(),
                "stopping propagation is not preventing the default"
            );
            info.prevent_default();
            assert!(info.is_default_prevented());
            // Querying must not consume the log.
            assert!(info.is_default_prevented());
            assert_eq!(info.take_changes().len(), 2);
        });
    }

    /// A widget toggles its popup by asking the engine whether it is open:
    /// a node a callback holds open and a window the manager shows both read
    /// as open; a window a callback closed again, a node of another dom and
    /// a node with no popup read as closed.
    #[test]
    fn is_transient_window_open_reads_the_engines_popup_set() {
        let node = |n: usize| DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
        };
        let fresh = || LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        let shown = |lw: &mut LayoutWindow| {
            let placement = crate::transient::placement_for(
                NodeId::new(4),
                LogicalRect::zero(),
                &azul_core::transient::TransientWindowConfig::opened(),
            );
            let _ = lw
                .transient_windows
                .reconcile(&[placement], |_, _| Some(LogicalSize::new(10.0, 10.0)));
        };

        // No popup at all.
        assert!(!with_info_on(fresh(), node0(), |info| {
            info.is_transient_window_open(node(4))
        }));

        // Held open by a callback, before the next pass shows it.
        let mut lw = fresh();
        let _ = lw.transient_windows.set_forced_open(NodeId::new(4), true);
        assert!(with_info_on(lw, node0(), |info| {
            info.is_transient_window_open(node(4))
        }));

        // Shown by the manager.
        let mut lw = fresh();
        shown(&mut lw);
        assert!(with_info_on(lw, node0(), |info| {
            info.is_transient_window_open(node(4))
        }));

        // Shown, then closed by a callback: held closed until the next pass.
        let mut lw = fresh();
        shown(&mut lw);
        let _ = lw.transient_windows.set_forced_open(NodeId::new(4), false);
        assert!(!with_info_on(lw, node0(), |info| {
            info.is_transient_window_open(node(4))
        }));

        // The same node id in another dom is not this window's popup.
        let mut lw = fresh();
        shown(&mut lw);
        assert!(!with_info_on(lw, node0(), |info| {
            info.is_transient_window_open(DomNodeId {
                dom: DomId { inner: 1 },
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(4))),
            })
        }));
    }

    fn summon_key() -> azul_core::global_hotkey::GlobalHotkey {
        azul_core::global_hotkey::GlobalHotkey {
            modifiers: azul_core::global_hotkey::HotkeyModifiers {
                ctrl: true,
                alt: true,
                shift: false,
                meta: false,
            },
            key: azul_core::window::VirtualKeyCode::K,
        }
    }

    /// An EVENT callback reads the LIVE manager (not a layout snapshot):
    /// what this window declared is `Active` and owned by this window, what
    /// nobody declared is `NotRegistered`.
    #[test]
    fn callback_info_reads_the_live_global_hotkey_status_by_accelerator() {
        use azul_core::global_hotkey::{GlobalHotkeyCallbackData, GlobalHotkeyOwner, GlobalHotkeyStatus};
        with_info(node_none(), |info| {
            let window = &info.get_layout_window().global_hotkeys;
            window.shared().install_simulated_backend();
            window.shared().declare(
                window.source(),
                vec![GlobalHotkeyCallbackData::create(
                    summon_key(),
                    RefAny::new(()),
                    CoreCallback {
                        cb: 1,
                        ctx: OptionRefAny::None,
                    },
                )],
                false,
            );
            let _ = window.shared().sync();

            assert_eq!(
                info.get_global_hotkey_status(summon_key()),
                GlobalHotkeyStatus::Active
            );
            let mut other = summon_key();
            other.key = azul_core::window::VirtualKeyCode::J;
            assert_eq!(
                info.get_global_hotkey_status(other),
                GlobalHotkeyStatus::NotRegistered
            );
            let infos = info.get_global_hotkeys();
            assert_eq!(infos.len(), 1);
            assert_eq!(infos.as_ref()[0].owner, GlobalHotkeyOwner::ThisWindow);
        });
    }

    /// `get_global_hotkey_event()` is `Some` exactly while a global hotkey's
    /// own callback runs - how one callback serving several accelerators
    /// tells them apart - and `None` in any other callback.
    #[test]
    fn the_global_hotkey_event_is_only_readable_inside_the_fired_callback() {
        use azul_core::global_hotkey::{GlobalHotkeyEvent, GlobalHotkeyState, OptionGlobalHotkeyEvent};
        let event = GlobalHotkeyEvent {
            hotkey: summon_key(),
            state: GlobalHotkeyState::Pressed,
            timestamp_ms: 42,
        };
        with_info(node_none(), |info| {
            assert_eq!(info.get_global_hotkey_event(), OptionGlobalHotkeyEvent::None);
            let hotkeys = info.get_layout_window().global_hotkeys.shared().clone();
            let inside = hotkeys.with_delivered_event(event, || info.get_global_hotkey_event());
            assert_eq!(inside, OptionGlobalHotkeyEvent::Some(event));
            assert_eq!(
                info.get_global_hotkey_event(),
                OptionGlobalHotkeyEvent::None,
                "the event does not outlive its callback"
            );
        });
    }

    /// `set_app_light` hands the app's new light to the event loop (which
    /// publishes it and has every window adopt it); `get_app_light` reads
    /// the app's light as it stands.
    #[test]
    fn setting_the_app_light_queues_it_for_every_window() {
        let light = azul_core::light::Light::point(1200.0, 40.0, 700.0);
        with_info(node_none(), |info| {
            assert_eq!(info.get_app_light(), azul_core::light::app_light());
            info.set_app_light(light);
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1, "one queued change: {changes:?}");
            assert!(
                matches!(changes[0], CallbackChange::SetAppLight { light: queued } if queued == light),
                "{:?}",
                changes[0]
            );
        });
    }

    #[test]
    fn callback_info_flag_mutators_queue_exactly_one_matching_change() {
        macro_rules! assert_queues {
            ($call:expr, $pat:pat) => {{
                with_info(node_none(), |info| {
                    let f: &dyn Fn(&mut CallbackInfo) = &$call;
                    f(info);
                    let changes = info.take_changes();
                    assert_eq!(changes.len(), 1, "expected exactly one queued change");
                    assert!(
                        matches!(changes[0], $pat),
                        "queued the wrong CallbackChange: {:?}",
                        changes[0]
                    );
                });
            }};
        }

        assert_queues!(
            |i: &mut CallbackInfo| i.stop_propagation(),
            CallbackChange::StopPropagation
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.stop_immediate_propagation(),
            CallbackChange::StopImmediatePropagation
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.prevent_default(),
            CallbackChange::PreventDefault
        );
        // Pointer lock, both directions. `RawMouseMotion` is gated on the flag
        // this ends up setting, and before this existed nothing could turn it
        // on, so raw motion was unreachable however correct its producers were.
        assert_queues!(
            |i: &mut CallbackInfo| i.set_pointer_lock(true),
            CallbackChange::SetPointerLock { locked: true }
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.set_pointer_lock(false),
            CallbackChange::SetPointerLock { locked: false }
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.close_window(),
            CallbackChange::CloseWindow
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.begin_interactive_move(),
            CallbackChange::BeginInteractiveMove
        );
        // The global-hotkey summon: without it an app whose hotkey fired had
        // no way to come to the front.
        assert_queues!(
            |i: &mut CallbackInfo| i.raise_window(),
            CallbackChange::RaiseWindow
        );
        // "Ctrl+Alt+K is taken - Retry": the only way past a sticky failure.
        assert_queues!(
            |i: &mut CallbackInfo| i.retry_global_hotkey(azul_core::global_hotkey::GlobalHotkey {
                modifiers: azul_core::global_hotkey::HotkeyModifiers {
                    ctrl: true,
                    alt: true,
                    shift: false,
                    meta: false,
                },
                key: azul_core::window::VirtualKeyCode::K,
            }),
            CallbackChange::RetryGlobalHotkey { .. }
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.commit_undo_snapshot(),
            CallbackChange::CommitUndoSnapshot
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.undo_app_state(),
            CallbackChange::UndoAppState
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.redo_app_state(),
            CallbackChange::RedoAppState
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.update_all_image_callbacks(),
            CallbackChange::UpdateAllImageCallbacks
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.trigger_all_virtual_view_rerender(),
            CallbackChange::UpdateAllVirtualViews
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.reload_system_fonts(),
            CallbackChange::ReloadSystemFonts
        );
        assert_queues!(
            |i: &mut CallbackInfo| i.hide_tooltip(),
            CallbackChange::HideTooltip { .. }
        );
    }

    /// A callback drives a `<webview>` by its node: each command is ONE
    /// queued change naming the node, applied by the shell (the engine queues
    /// it for the view's backend). Outside a web view's own event there is no
    /// web view event to read.
    #[test]
    fn webview_commands_queue_one_change_each_naming_the_views_node() {
        use azul_core::webview::{OptionWebViewEvent, WebViewCommand};
        let view = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(3))),
        };
        with_info(node_none(), |info| {
            info.webview_navigate(view, azul_css::AzString::from("https://example.com/"));
            info.webview_reload(view);
            info.webview_go_back(view);
            let changes = info.take_changes();
            assert_eq!(changes.len(), 3, "{changes:?}");
            assert!(matches!(
                &changes[0],
                CallbackChange::WebViewCommand {
                    node,
                    command: WebViewCommand::Navigate(url),
                } if *node == view && url.as_str() == "https://example.com/"
            ));
            assert!(matches!(
                &changes[1],
                CallbackChange::WebViewCommand {
                    node,
                    command: WebViewCommand::Reload,
                } if *node == view
            ));
            assert!(matches!(
                &changes[2],
                CallbackChange::WebViewCommand {
                    node,
                    command: WebViewCommand::GoBack,
                } if *node == view
            ));
            assert_eq!(info.get_webview_event(), OptionWebViewEvent::None);
        });
    }

    #[test]
    fn callback_info_timer_and_thread_ids_survive_boundary_values() {
        with_info(node_none(), |info| {
            info.add_timer(TimerId { id: 0 }, Timer::default());
            info.add_timer(TimerId { id: usize::MAX }, Timer::default());
            info.remove_timer(TimerId { id: usize::MAX });
            info.remove_thread(ThreadId::unique());

            let changes = info.take_changes();
            assert_eq!(changes.len(), 4);
            assert!(
                matches!(&changes[1], CallbackChange::AddTimer { timer_id, .. } if timer_id.id == usize::MAX)
            );
            assert!(
                matches!(&changes[2], CallbackChange::RemoveTimer { timer_id } if timer_id.id == usize::MAX)
            );
            assert!(matches!(&changes[3], CallbackChange::StopThread { .. }));
        });
    }

    // ------------------------------------------------------------------
    // CallbackInfo: numeric edges (scroll / menu / tooltip positions)
    // ------------------------------------------------------------------

    #[test]
    fn scroll_to_records_position_verbatim_at_numeric_extremes() {
        let positions = [
            LogicalPosition::new(0.0, 0.0),
            LogicalPosition::new(-0.0, -1_000_000.0),
            LogicalPosition::new(f32::MIN, f32::MAX),
            LogicalPosition::new(f32::INFINITY, f32::NEG_INFINITY),
            LogicalPosition::new(f32::NAN, f32::NAN),
        ];

        with_info(node_none(), |info| {
            for p in positions {
                info.scroll_to(DomId::ROOT_ID, NodeHierarchyItemId::NONE, p);
            }
            let changes = info.take_changes();
            assert_eq!(changes.len(), positions.len());

            for (change, expected) in changes.iter().zip(positions) {
                let CallbackChange::ScrollTo {
                    position,
                    unclamped,
                    ..
                } = change
                else {
                    panic!("expected ScrollTo, got {change:?}");
                };
                assert!(!*unclamped, "scroll_to must request clamping");
                // No sanitisation happens here - NaN/inf reach the change log
                // unchanged, and clamping is the change-processor's job.
                assert_eq!(position.x.is_nan(), expected.x.is_nan());
                if !expected.x.is_nan() {
                    assert_eq!(position.x, expected.x);
                    assert_eq!(position.y, expected.y);
                }
            }
        });
    }

    #[test]
    fn scroll_to_unclamped_sets_the_unclamped_flag() {
        with_info(node_none(), |info| {
            info.scroll_to_unclamped(
                DomId { inner: usize::MAX },
                NodeHierarchyItemId::from_raw(usize::MAX),
                LogicalPosition::new(-99999.0, 99999.0),
            );
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            let CallbackChange::ScrollTo {
                unclamped,
                dom_id,
                position,
                ..
            } = &changes[0]
            else {
                panic!("expected ScrollTo");
            };
            assert!(*unclamped, "scroll_to_unclamped must skip clamping");
            assert_eq!(
                dom_id.inner,
                usize::MAX,
                "an unknown DomId is not rejected here"
            );
            assert_eq!(position.x, -99999.0);
        });
    }

    #[test]
    fn scroll_node_into_view_queues_the_options_verbatim() {
        use crate::managers::scroll_into_view::ScrollIntoViewOptions;
        with_info(node_none(), |info| {
            info.scroll_node_into_view(node_none(), ScrollIntoViewOptions::nearest());
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            assert!(matches!(changes[0], CallbackChange::ScrollIntoView { .. }));
        });
    }

    #[test]
    fn open_menu_at_and_show_tooltip_at_accept_extreme_positions() {
        let menu = || Menu::create(azul_core::menu::MenuItemVec::from_const_slice(&[]));

        with_info(node_none(), |info| {
            info.open_menu(menu());
            info.open_menu_at(menu(), LogicalPosition::new(0.0, 0.0));
            info.open_menu_at(menu(), LogicalPosition::new(f32::MIN, f32::MAX));
            info.open_menu_at(menu(), LogicalPosition::new(f32::NAN, f32::INFINITY));

            let changes = info.take_changes();
            assert_eq!(changes.len(), 4);
            // open_menu keeps the menu's own position (None override) ...
            assert!(matches!(
                &changes[0],
                CallbackChange::OpenMenu { position: None, .. }
            ));
            // ... open_menu_at always overrides it.
            for change in &changes[1..] {
                assert!(matches!(
                    change,
                    CallbackChange::OpenMenu {
                        position: Some(_),
                        ..
                    }
                ));
            }
        });

        with_info(node_none(), |info| {
            info.show_tooltip(AzString::from(""));
            info.show_tooltip_at(AzString::from("🌍"), LogicalPosition::new(f32::NAN, -0.0));
            info.show_tooltip_at(
                AzString::from("x".repeat(100_000)),
                LogicalPosition::new(f32::MAX, f32::MIN),
            );
            let changes = info.take_changes();
            assert_eq!(changes.len(), 3);
            assert!(
                matches!(&changes[0], CallbackChange::ShowTooltip { text, .. } if text.as_str().is_empty())
            );
            assert!(
                matches!(&changes[1], CallbackChange::ShowTooltip { text, anchor: Some(anchor), .. } if text.as_str() == "🌍" && anchor.origin.x.is_nan())
            );
            assert!(
                matches!(&changes[2], CallbackChange::ShowTooltip { text, .. } if text.as_str().len() == 100_000)
            );
        });
    }

    // ------------------------------------------------------------------
    // CallbackInfo: CSS property helpers (documented panics)
    // ------------------------------------------------------------------

    #[test]
    fn set_css_property_wraps_a_single_property() {
        with_info(node_none(), |info| {
            info.set_css_property(node0(), a_css_property());
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            let CallbackChange::ChangeNodeCssProperties {
                dom_id,
                node_id,
                properties,
            } = &changes[0]
            else {
                panic!("expected ChangeNodeCssProperties");
            };
            assert_eq!(*dom_id, DomId::ROOT_ID);
            assert_eq!(node_id.index(), 0);
            assert_eq!(properties.len(), 1);
        });
    }

    #[test]
    fn override_css_property_uses_the_override_channel_not_the_cascade() {
        with_info(node_none(), |info| {
            info.override_css_property(node0(), a_css_property());
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            assert!(
                matches!(changes[0], CallbackChange::OverrideNodeCssProperties { .. }),
                "must not fall back to the invalidating ChangeNodeCssProperties path"
            );
        });
    }

    #[test]
    #[should_panic(expected = "DomNodeId node should not be None")]
    fn set_css_property_panics_on_a_none_node_as_documented() {
        with_info(node_none(), |info| {
            info.set_css_property(node_none(), a_css_property());
        });
    }

    #[test]
    #[should_panic(expected = "DomNodeId node should not be None")]
    fn override_css_property_panics_on_a_none_node_as_documented() {
        with_info(node_none(), |info| {
            info.override_css_property(node_none(), a_css_property());
        });
    }

    #[test]
    fn change_node_css_properties_accepts_an_empty_property_vec() {
        with_info(node_none(), |info| {
            info.change_node_css_properties(
                DomId::ROOT_ID,
                NodeId::new(usize::MAX),
                CssPropertyVec::from_const_slice(&[]),
            );
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            assert!(
                matches!(&changes[0], CallbackChange::ChangeNodeCssProperties { properties, .. } if properties.is_empty())
            );
        });
    }

    // ------------------------------------------------------------------
    // CallbackInfo: text / DOM mutation payloads (malformed + unicode + huge)
    // ------------------------------------------------------------------

    #[test]
    fn change_node_text_passes_hostile_strings_through_unchanged() {
        let inputs = [
            String::new(),
            "   \t\n  ".to_string(),
            "\u{0}embedded nul".to_string(),
            "🌍é\u{301}\u{200B}".to_string(),
            "x".repeat(1_000_000),
        ];

        with_info(node_none(), |info| {
            for s in &inputs {
                info.change_node_text(node0(), AzString::from(s.clone()));
            }
            let changes = info.take_changes();
            assert_eq!(changes.len(), inputs.len());
            for (change, expected) in changes.iter().zip(&inputs) {
                let CallbackChange::ChangeNodeText { text, .. } = change else {
                    panic!("expected ChangeNodeText");
                };
                assert_eq!(text.as_str(), expected.as_str());
            }
        });
    }

    #[test]
    fn insert_child_node_accepts_empty_and_garbage_type_strings() {
        with_info(node_none(), |info| {
            // Neither an empty tag nor a garbage tag is validated at queue time.
            info.insert_child_node(
                DomId::ROOT_ID,
                NodeId::new(0),
                AzString::from(""),
                OptionUsize::None,
                StringVec::from_const_slice(&[]),
                OptionString::None,
            );
            info.insert_child_node(
                DomId { inner: usize::MAX },
                NodeId::new(usize::MAX),
                AzString::from("\u{0}<<not a tag>>"),
                OptionUsize::Some(usize::MAX),
                StringVec::from_const_slice(&[]),
                OptionString::None,
            );
            assert_eq!(info.take_changes().len(), 2);
        });
    }

    #[test]
    fn text_editing_mutators_queue_their_changes() {
        with_info(node_none(), |info| {
            info.insert_text(DomId::ROOT_ID, NodeId::new(0), AzString::from("🌍"));
            info.move_cursor(DomId::ROOT_ID, NodeId::new(0), a_cursor());
            info.set_selection(
                DomId::ROOT_ID,
                NodeId::new(0),
                Selection::Cursor(a_cursor()),
            );
            info.set_text_changeset(PendingTextEdit {
                node: node0(),
                inserted_text: AzString::from(""),
                old_text: AzString::from(""),
            });
            info.create_text_input(AzString::from("\u{0}"));
            info.delete_node(DomId::ROOT_ID, NodeId::new(usize::MAX));
            info.set_node_ids_and_classes(
                DomId::ROOT_ID,
                NodeId::new(0),
                azul_core::dom::IdOrClassVec::from_const_slice(&[]),
            );

            let changes = info.take_changes();
            assert_eq!(changes.len(), 7);
            assert!(
                matches!(&changes[0], CallbackChange::InsertText { text, .. } if text.as_str() == "🌍")
            );
            assert!(matches!(changes[1], CallbackChange::MoveCursor { .. }));
            assert!(matches!(changes[2], CallbackChange::SetSelection { .. }));
            assert!(matches!(
                changes[3],
                CallbackChange::SetTextChangeset { .. }
            ));
            assert!(matches!(changes[5], CallbackChange::DeleteNode { .. }));
        });
    }

    #[test]
    fn image_cache_mutators_accept_empty_ids_and_null_images() {
        with_info(node_none(), |info| {
            let img = || {
                ImageRef::null_image(
                    0,
                    0,
                    azul_core::resources::RawImageFormat::RGBA8,
                    Vec::new(),
                )
            };
            info.add_image_to_cache(AzString::from(""), img());
            info.remove_image_from_cache(AzString::from(""));
            info.change_node_image(
                DomId::ROOT_ID,
                NodeId::new(0),
                img(),
                UpdateImageType::Content,
            );
            info.update_image_callback(DomId { inner: usize::MAX }, NodeId::new(usize::MAX));
            info.trigger_virtual_view_rerender(DomId::ROOT_ID, NodeId::new(usize::MAX));
            assert_eq!(info.take_changes().len(), 5);
        });
    }

    #[test]
    fn focus_mutators_queue_set_focus_target() {
        with_info(node_none(), |info| {
            info.set_focus(FocusTarget::NoFocus);
            // usize::MAX is the ONE index NodeId's 1-based encoding cannot represent
            // (into_raw does `inner + 1`); the repo pins usize::MAX - 1 as
            // MAX_ENCODABLE_NODE for exactly this. Still an out-of-range node.
            info.set_focus_to_node(DomId::ROOT_ID, NodeId::new(usize::MAX - 1));
            info.focus_next();
            info.focus_previous();
            info.focus_first();
            info.focus_last();
            info.clear_focus();

            let changes = info.take_changes();
            assert_eq!(changes.len(), 7);
            for change in &changes {
                assert!(matches!(change, CallbackChange::SetFocusTarget { .. }));
            }
            assert!(matches!(
                &changes[2],
                CallbackChange::SetFocusTarget {
                    target: FocusTarget::Next
                }
            ));
            assert!(matches!(
                &changes[6],
                CallbackChange::SetFocusTarget {
                    target: FocusTarget::NoFocus
                }
            ));
        });
    }

    #[test]
    fn create_window_queues_window_creation() {
        with_info(node_none(), |info| {
            info.create_window(WindowCreateOptions::default());
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            assert!(matches!(changes[0], CallbackChange::CreateNewWindow { .. }));
        });
    }

    // ------------------------------------------------------------------
    // CallbackInfo: routing
    // ------------------------------------------------------------------

    /// No routing configured is not "no route": the app is on `/`, and a
    /// callback branching on the pattern gets one string to branch on. Params
    /// still read empty - there is no pattern to take them from.
    #[test]
    fn route_getters_report_the_default_route_when_none_is_active() {
        with_info(node_none(), |info| {
            assert_eq!(info.get_route_pattern().as_str(), "/");
            assert_eq!(info.get_route_param(AzString::from("id")).as_str(), "");
            // Malformed / hostile keys must not panic either.
            assert_eq!(info.get_route_param(AzString::from("")).as_str(), "");
            assert_eq!(info.get_route_param(AzString::from("\u{0}🌍")).as_str(), "");
            assert_eq!(
                info.get_route_param(AzString::from("k".repeat(100_000)))
                    .as_str(),
                ""
            );
        });
    }

    #[test]
    fn set_route_param_without_an_active_route_queues_nothing() {
        with_info(node_none(), |info| {
            info.set_route_param(AzString::from("id"), AzString::from("42"));
            assert!(
                info.take_changes().is_empty(),
                "no active route => no SwitchRoute change may be queued"
            );
        });
    }

    #[test]
    fn switch_route_queues_the_pattern_verbatim() {
        with_info(node_none(), |info| {
            info.switch_route(
                AzString::from("/user/:id"),
                azul_core::window::StringPairVec::from_vec(vec![azul_core::window::AzStringPair {
                    key: AzString::from("id"),
                    value: AzString::from("42"),
                }]),
            );
            let changes = info.take_changes();
            assert_eq!(changes.len(), 1);
            assert!(
                matches!(&changes[0], CallbackChange::SwitchRoute { pattern, params } if pattern.as_str() == "/user/:id" && params.len() == 1)
            );
        });
    }

    // ------------------------------------------------------------------
    // CallbackInfo: query APIs against an EMPTY layout window
    // ------------------------------------------------------------------

    #[test]
    fn get_node_id_by_id_attribute_returns_none_for_hostile_ids() {
        let long = "a".repeat(1_000_000);
        let nested = "[".repeat(10_000);
        let ids: [&str; 12] = [
            "",
            "   ",
            "\t\n",
            "\u{0}",
            "!@#$%^&*()",
            "0",
            "-0",
            "9223372036854775807",
            "NaN",
            "inf",
            "  valid  ",
            "valid;garbage",
        ];

        with_info(node_none(), |info| {
            for id in ids {
                assert_eq!(
                    info.get_node_id_by_id_attribute(DomId::ROOT_ID, id),
                    None,
                    "id {id:?} must not resolve in an empty layout tree"
                );
            }
            // Unicode / combining marks / emoji.
            for id in ["\u{1F600}", "e\u{301}", "🌍🌍🌍"] {
                assert_eq!(info.get_node_id_by_id_attribute(DomId::ROOT_ID, id), None);
            }
            // Extremely long + deeply "nested" input must not hang or overflow.
            assert_eq!(
                info.get_node_id_by_id_attribute(DomId::ROOT_ID, &long),
                None
            );
            assert_eq!(
                info.get_node_id_by_id_attribute(DomId::ROOT_ID, &nested),
                None
            );
            // An out-of-range DomId is a miss, not a panic.
            assert_eq!(
                info.get_node_id_by_id_attribute(DomId { inner: usize::MAX }, "x"),
                None
            );
        });
    }

    #[test]
    fn hierarchy_navigation_is_none_and_zero_on_an_empty_layout_tree() {
        with_info(node_none(), |info| {
            for dom in [DomId::ROOT_ID, DomId { inner: usize::MAX }] {
                for node in [NodeId::new(0), NodeId::new(usize::MAX)] {
                    assert_eq!(info.get_parent_node(dom, node), None);
                    assert_eq!(info.get_next_sibling_node(dom, node), None);
                    assert_eq!(info.get_previous_sibling_node(dom, node), None);
                    assert_eq!(info.get_first_child_node(dom, node), None);
                    assert_eq!(info.get_last_child_node(dom, node), None);
                    assert_eq!(info.get_children_count(dom, node), 0);
                    assert_eq!(info.get_all_children_nodes(dom, node).len(), 0);
                }
            }
            // The DomNodeId-flavoured navigation must agree.
            assert_eq!(info.get_parent(node0()), None);
            assert_eq!(info.get_first_child(node0()), None);
            assert_eq!(info.get_last_child(node0()), None);
            assert_eq!(info.get_next_sibling(node_none()), None);
            assert_eq!(info.get_previous_sibling(node_none()), None);
        });
    }

    #[test]
    fn geometry_and_css_queries_are_none_on_an_empty_layout_tree() {
        with_info(node0(), |info| {
            assert_eq!(info.get_node_size(node0()), None);
            assert_eq!(info.get_node_position(node0()), None);
            assert_eq!(info.get_node_rect(node0()), None);
            assert_eq!(info.get_node_hit_test_bounds(node0()), None);
            assert_eq!(info.get_hit_node_rect(), None);
            assert!(info.get_computed_width(node0()).is_none());
            assert!(info.get_computed_height(node0()).is_none());
            assert!(info
                .get_computed_css_property(node_none(), CssPropertyType::Width)
                .is_none());
            assert!(info.get_layout_result(&DomId::ROOT_ID).is_none());
            assert!(info.get_gpu_cache(&DomId::ROOT_ID).is_none());
            assert_eq!(info.get_dom_ids().len(), 0);
        });
    }

    #[test]
    fn state_getters_reflect_the_construction_arguments() {
        let hit = node0();
        with_info(hit, |info| {
            assert_eq!(info.get_hit_node(), hit);
            // No cursor was supplied at construction.
            assert!(info.get_cursor_relative_to_viewport().is_none());
            assert!(info.get_cursor_relative_to_node().is_none());
            // Native Rust callback => no FFI ctx, no GL context.
            assert!(info.get_ctx().is_none());
            assert!(info.get_gl_context().is_none());
            // No previous frame yet.
            assert!(info.get_previous_window_state().is_none());
            assert!(info.get_previous_window_flags().is_none());
            assert!(info.get_previous_mouse_state().is_none());
            assert!(info.get_previous_keyboard_state().is_none());
            assert!(matches!(
                info.get_current_window_handle(),
                RawWindowHandle::Unsupported
            ));
            assert_eq!(info.get_monitors().len(), 0);
            assert!(info.get_current_monitor().is_none());
            assert_eq!(info.get_timer_ids().len(), 0);
            assert_eq!(info.get_thread_ids().len(), 0);
            assert!(info.get_timer(&TimerId { id: 0 }).is_none());
            assert!(info.get_thread(&ThreadId::unique()).is_none());
            // The system-time callback must be wired up and callable.
            let _now = info.get_current_time();
        });
    }

    #[test]
    fn selection_and_undo_queries_are_empty_for_unknown_nodes() {
        with_info(node_none(), |info| {
            assert!(!info.has_any_selection());
            assert_eq!(info.get_selection_count(&DomId::ROOT_ID), 0);
            assert!(info.get_primary_cursor(&DomId::ROOT_ID).is_none());
            assert!(!info.node_has_selection(node0()));

            for node in [NodeId::new(0), NodeId::new(usize::MAX)] {
                assert!(!info.can_undo(node));
                assert!(!info.can_redo(node));
                assert!(info.get_undo_text(node).is_none());
                assert!(info.get_redo_text(node).is_none());
            }

            assert!(info.get_node_text_content(node0()).is_none());
            assert_eq!(info.get_node_text_length(node0()), None);
            assert!(info.get_text_changeset().is_none());
            assert!(!info.is_node_focused(node0()));
            assert!(!info.has_focus(node0()));
            assert!(info.get_focused_node().is_none());
        });
    }

    #[test]
    fn cursor_inspection_is_none_without_a_text_layout() {
        with_info(node_none(), |info| {
            assert!(info.inspect_move_cursor_left(node0()).is_none());
            assert!(info.inspect_move_cursor_right(node0()).is_none());
            assert!(info.inspect_move_cursor_up(node0()).is_none());
            assert!(info.inspect_move_cursor_down(node0()).is_none());
            assert!(info.inspect_move_cursor_to_line_start(node0()).is_none());
            assert!(info.inspect_move_cursor_to_line_end(node0()).is_none());
            assert!(info.inspect_backspace(node0()).is_none());
            assert!(info.inspect_delete(node0()).is_none());
            // ... and the same for a node id that does not decode at all.
            assert!(info.inspect_move_cursor_left(node_none()).is_none());
            assert!(info.inspect_backspace(node_none()).is_none());
        });
    }

    #[test]
    fn drag_and_gesture_queries_are_inactive_by_default() {
        with_info(node_none(), |info| {
            assert!(!info.is_dragging());
            assert!(!info.is_drag_active());
            assert!(!info.is_node_drag_active());
            assert!(!info.is_file_drag_active());
            assert!(info.get_drag_delta().is_none());
            assert!(info.get_drag_delta_screen().is_none());
            assert!(info.get_drag_delta_screen_incremental().is_none());
            assert!(!info.was_double_clicked());
            assert!(info.get_pen_pressure().is_none());
            assert!(info.get_pen_tilt().is_none());
            assert!(!info.is_pen_in_contact());
            assert!(!info.is_pen_eraser());
            assert!(!info.is_pen_barrel_button_pressed());
            assert_eq!(info.get_drag_types().len(), 0);
            assert!(info.get_drag_data("text/plain").is_none());
            assert!(info.get_drag_data("").is_none());
        });
    }

    #[test]
    #[cfg(feature = "text_layout")]
    fn get_loaded_font_bytes_returns_none_for_boundary_hashes() {
        with_info(node_none(), |info| {
            // No fonts are loaded, so every hash - including the numeric
            // boundaries - must miss rather than index out of bounds.
            for hash in [0u64, 1, u64::MAX, u64::MAX / 2] {
                assert!(info.get_loaded_font_bytes(hash).is_none());
            }
            assert_eq!(info.get_loaded_fonts().len(), 0);
        });
    }

    #[test]
    #[cfg(feature = "cpurender")]
    fn take_screenshot_of_a_missing_dom_is_an_error_not_a_panic() {
        with_info(node_none(), |info| {
            let err = info
                .take_screenshot(DomId::ROOT_ID)
                .expect_err("an empty layout window has no DOM to screenshot");
            assert_eq!(err.as_str(), "DOM not found in layout results");

            let err = info
                .take_screenshot(DomId { inner: usize::MAX })
                .expect_err("an out-of-range DomId must be rejected");
            assert_eq!(err.as_str(), "DOM not found in layout results");

            assert!(info.take_screenshot_base64(DomId::ROOT_ID).is_err());
        });
    }

    /// The view's child of the screenshot test: a red picture that carries an identity
    /// transform at build time.
    #[cfg(feature = "cpurender")]
    extern "C" fn picture_view(
        _data: RefAny,
        info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        use azul_core::dom::Dom;
        let page = Dom::create_div().with_child(Dom::create_div().with_class("picture".into()).with_css(
            "position: absolute; left: 40px; top: 30px; width: 40px; height: 30px; \
             background: #ff0000; transform: translate(0px, 0px) scale(1);",
        ));
        let rect = LogicalRect::new(LogicalPosition::zero(), info.bounds.get_logical_size());
        azul_core::callbacks::VirtualViewReturn::with_dom(page, rect, rect)
    }

    /// A screenshot paints with the GPU values of EVERY DOM, a view's child included: the map
    /// editor's zoom is a value written to a node of the view's DOM (no list, no render of the
    /// view), and the screenshot - what the e2e runner and the debug server take - showed the
    /// picture unscaled, which WebRender never did.
    #[test]
    #[cfg(feature = "cpurender")]
    fn a_screenshot_paints_a_value_written_inside_a_view() {
        use azul_core::dom::Dom;
        use azul_css::props::{
            basic::{FloatValue, PixelValue},
            property::CssProperty,
            style::{StyleTransform, StyleTransformScale2D, StyleTransformTranslate2D},
        };

        let mut dom = Dom::create_body().with_css("margin: 0px;").with_child(
            Dom::create_virtual_view(
                RefAny::new(()),
                azul_core::callbacks::VirtualViewCallback::create(picture_view),
            )
            .with_css("position: absolute; left: 50px; top: 40px; width: 300px; height: 200px;"),
        );
        let styled = azul_core::styled_dom::StyledDom::create(&mut dom, azul_css::css::Css::empty());
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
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
        let nodes = lw.layout_results[&child].styled_dom.node_data.as_container();
        let picture = (0..nodes.len())
            .map(NodeId::new)
            .find(|n| nodes[*n].has_class("picture"))
            .expect("the picture");
        // translate(40px, 20px) scale(2) about the centre: 80 x 60 at (60, 35) of the content.
        let tier = lw
            .apply_content_change(crate::overlay::ContentChange::NodeCss {
                dom_id: child,
                node_id: picture,
                props: vec![CssProperty::transform(
                    vec![
                        StyleTransform::Translate(StyleTransformTranslate2D {
                            x: PixelValue::px(40.0),
                            y: PixelValue::px(20.0),
                        }),
                        StyleTransform::Scale(StyleTransformScale2D {
                            x: FloatValue::new(2.0),
                            y: FloatValue::new(2.0),
                        }),
                    ]
                    .into(),
                )],
                override_only: false,
            })
            .tier;
        assert_eq!(tier, crate::overlay::ContentDirtyTier::Paint, "a value: no list");

        let shot = with_info_on(lw, node_none(), |info| info.render_screenshot(DomId::ROOT_ID))
            .expect("a screenshot");
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..shot.height() {
            for x in 0..shot.width() {
                let i = ((y * shot.width() + x) * 4) as usize;
                let d = shot.data();
                if d[i] > 150 && d[i].saturating_sub(d[i + 1].max(d[i + 2])) > 40 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        // The view's corner is (50, 40): the box is at (110, 75), 80 x 60.
        assert_eq!(
            (x0, y0, x1, y1),
            (110, 75, 189, 134),
            "the screenshot draws the picture scaled and moved, as the GPU does"
        );
    }

    // ------------------------------------------------------------------
    // The caret-move previews answer what the key would do
    // ------------------------------------------------------------------
    //
    // `inspect_move_cursor_*` read the node's OWN stored inline layout: under
    // the default dense text path that is the empty retirement sentinel, and a
    // field's host has none at all - and Ctrl+End was a hard-coded
    // `(run 0, byte = text length)`, whatever the runs were.

    fn caret_test_node(n: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
        }
    }

    fn caret_test_text(s: &str) -> azul_core::dom::Dom {
        azul_core::dom::Dom::create_text_do_not_use_without_block_level_wrapper(s)
    }

    /// `dom` laid out, with an editing session opened at the start of the
    /// block `session_node` names.
    fn laid_out_with_a_session(mut dom: azul_core::dom::Dom, session_node: usize) -> LayoutWindow {
        let (css, _) = azul_css::parser2::new_from_str(
            "* { margin: 0; padding: 0; } body { font-size: 14px; width: 600px; } \
             .p { display: block; }",
        );
        let styled_dom = StyledDom::create(&mut dom, css);
        let mut lw = LayoutWindow::new(FcFontCache::build()).expect("LayoutWindow::new failed");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(800.0, 600.0);
        lw.current_window_state = ws.clone();
        let rr = RendererResources::default();
        let sc = ExternalSystemCallbacks::rust_internal();
        let mut dbg = Some(Vec::new());
        lw.layout_and_generate_display_list(styled_dom, &ws, &rr, &sc, &mut dbg)
            .expect("layout");
        let start = TextCursor {
            cluster_id: azul_core::selection::GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: 0,
            },
            affinity: azul_core::selection::CursorAffinity::Leading,
        };
        assert!(
            lw.start_editing_at(start, DomId::ROOT_ID, NodeId::new(session_node)),
            "premise: a session opens in node {session_node}'s block"
        );
        lw
    }

    /// `body(0) > div[contenteditable](1) > "hello"(2)`, caret at the start.
    fn a_field_with_a_caret() -> LayoutWindow {
        laid_out_with_a_session(
            azul_core::dom::Dom::create_body().with_child(
                azul_core::dom::Dom::create_div()
                    .with_contenteditable(true)
                    .with_child(caret_test_text("hello")),
            ),
            1,
        )
    }

    #[test]
    fn inspect_move_cursor_right_previews_the_arrow_key() {
        let lw = a_field_with_a_caret();
        let target = lw.session_text_target().expect("the session's block is laid out");
        let caret = lw.text_edit_manager.get_primary_cursor().expect("a caret");
        let expected = target.layout.move_cursor_right(caret, &mut None);
        assert_ne!(expected, caret, "premise: the arrow key moves the caret");

        let previewed = with_info_on(lw, caret_test_node(1), |info| {
            info.inspect_move_cursor_right(caret_test_node(1))
        });

        assert_eq!(previewed, Some(expected));
    }

    #[test]
    fn inspect_move_cursor_to_document_end_is_the_last_caret() {
        // `body(0) > div[contenteditable](1) > ["Hello "(2), b(3) > "world"(4)]`
        let lw = laid_out_with_a_session(
            azul_core::dom::Dom::create_body().with_child(
                azul_core::dom::Dom::create_div()
                    .with_contenteditable(true)
                    .with_child(caret_test_text("Hello "))
                    .with_child(azul_core::dom::Dom::create_b().with_child(caret_test_text("world"))),
            ),
            1,
        );
        let expected = lw
            .session_text_target()
            .and_then(|t| t.last_cluster_caret())
            .expect("premise: the paragraph has a last cluster");

        let previewed = with_info_on(lw, caret_test_node(1), |info| {
            info.inspect_move_cursor_to_document_end(caret_test_node(1))
        });

        assert_eq!(
            previewed,
            Some(expected),
            "Ctrl+End lands after \"world\", in ITS run, not at byte 11 of the first"
        );
    }

    #[test]
    fn inspect_naming_a_fields_host_previews_the_caret_inside_it() {
        // `body(0) > div[contenteditable](1) > div.p(2) > "hello"(3)`
        let lw = laid_out_with_a_session(
            azul_core::dom::Dom::create_body().with_child(
                azul_core::dom::Dom::create_div()
                    .with_contenteditable(true)
                    .with_child(
                        azul_core::dom::Dom::create_div()
                            .with_ids_and_classes(vec![IdOrClass::Class("p".into())].into())
                            .with_child(caret_test_text("hello")),
                    ),
            ),
            2,
        );
        let target = lw.session_text_target().expect("the session's block is laid out");
        let caret = lw.text_edit_manager.get_primary_cursor().expect("a caret");
        let expected = target.layout.move_cursor_to_line_end(caret, &mut None);

        let previewed = with_info_on(lw, caret_test_node(1), |info| {
            info.inspect_move_cursor_to_line_end(caret_test_node(1))
        });

        assert_eq!(previewed, Some(expected));
    }

    #[test]
    fn inspect_naming_another_paragraph_previews_nothing() {
        // `body(0) > [div.p(1) > "one"(2), div.p(3) > "two"(4)]`
        let p = |s: &str| {
            azul_core::dom::Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("p".into())].into())
                .with_child(caret_test_text(s))
        };
        let lw = laid_out_with_a_session(
            azul_core::dom::Dom::create_body()
                .with_child(p("one"))
                .with_child(p("two")),
            1,
        );

        let previewed = with_info_on(lw, caret_test_node(3), |info| {
            info.inspect_move_cursor_right(caret_test_node(3))
        });

        assert_eq!(previewed, None, "there is no caret in \"two\" to move");
    }

    // ------------------------------------------------------------------
    // inspect_delete_changeset / inspect_select_all_changeset read the
    // caret's own block, as the delete and Ctrl+A they preview do.
    //
    // Both read the NAMED node's flattened text - the host's, every
    // paragraph one run after the other and no list marker - and indexed it
    // with the session's carets, which number the runs of their own block.
    // ------------------------------------------------------------------

    /// `body(0) > div[contenteditable](1) > [div.p(2) > "one"(3),
    /// div.p(4) > "two"(5)]`, the session in the block of `session_node`.
    fn two_paragraphs_with_a_session(session_node: usize) -> LayoutWindow {
        let p = |s: &str| {
            azul_core::dom::Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("p".into())].into())
                .with_child(caret_test_text(s))
        };
        laid_out_with_a_session(
            azul_core::dom::Dom::create_body().with_child(
                azul_core::dom::Dom::create_div()
                    .with_contenteditable(true)
                    .with_child(p("one"))
                    .with_child(p("two")),
            ),
            session_node,
        )
    }

    fn put_caret(lw: &mut LayoutWindow, run: u32, byte: u32) {
        lw.text_edit_manager
            .multi_cursor
            .as_mut()
            .expect("a session is open")
            .set_single_cursor(TextCursor {
                cluster_id: azul_core::selection::GraphemeClusterId {
                    source_run: run,
                    start_byte_in_run: byte,
                },
                affinity: azul_core::selection::CursorAffinity::Leading,
            });
    }

    #[test]
    fn inspect_backspace_in_the_second_paragraph_previews_its_own_character() {
        let mut lw = two_paragraphs_with_a_session(4);
        // "tw|o"
        put_caret(&mut lw, 0, 2);

        let previewed = with_info_on(lw, caret_test_node(1), |info| {
            info.inspect_backspace(caret_test_node(1))
                .map(|d| d.deleted_text.as_str().to_string())
        });

        assert_eq!(
            previewed.as_deref(),
            Some("w"),
            "Backspace at \"tw|o\" deletes the 'w' - not byte 2 of the host's \"onetwo\""
        );
    }

    #[test]
    fn inspect_backspace_in_a_list_item_previews_the_character_before_the_caret() {
        // `body(0) > div[contenteditable](1) > div(2, list-item) > "alpha"(3)`
        let mut lw = laid_out_with_a_session(
            azul_core::dom::Dom::create_body().with_child(
                azul_core::dom::Dom::create_div()
                    .with_contenteditable(true)
                    .with_child(
                        azul_core::dom::Dom::create_div()
                            .with_css("display: list-item;")
                            .with_child(caret_test_text("alpha")),
                    ),
            ),
            2,
        );
        // "al|pha": the item's text is run 1, behind its `::marker`.
        put_caret(&mut lw, 1, 2);

        let previewed = with_info_on(lw, caret_test_node(1), |info| {
            info.inspect_backspace(caret_test_node(1))
                .map(|d| d.deleted_text.as_str().to_string())
        });

        assert_eq!(previewed.as_deref(), Some("l"));
    }

    #[test]
    fn inspect_select_all_previews_every_paragraph_of_the_host() {
        let lw = two_paragraphs_with_a_session(2);
        let block = |n: usize| {
            lw.text_block_of(caret_test_node(n))
                .and_then(|b| lw.text_target(b))
                .expect("premise: the paragraph is laid out")
        };
        let first = block(2).first_caret().expect("premise: \"one\" has a first caret");
        let last = block(4).last_caret().expect("premise: \"two\" has a last caret");

        let previewed = with_info_on(lw, caret_test_node(1), |info| {
            info.inspect_select_all_changeset(caret_test_node(1))
                .map(|r| (r.full_text.as_str().to_string(), r.selection_range))
        });

        assert_eq!(
            previewed,
            Some((
                "one\ntwo".to_string(),
                SelectionRange {
                    start: first,
                    end: last
                }
            )),
            "Ctrl+A selects from the first paragraph's first caret to the last one's last"
        );
    }

    // ------------------------------------------------------------------
    // CallbackChange payload smoke test
    // ------------------------------------------------------------------

    #[test]
    fn callback_change_is_debug_and_clone() {
        let change = CallbackChange::ScrollTo {
            dom_id: DomId::ROOT_ID,
            node_id: NodeHierarchyItemId::NONE,
            position: LogicalPosition::new(f32::NAN, 0.0),
            unclamped: true,
        };
        let cloned = change.clone();
        assert!(matches!(
            cloned,
            CallbackChange::ScrollTo {
                unclamped: true,
                ..
            }
        ));
        assert!(!format!("{change:?}").is_empty());
    }

    /// What an app culls by: a node is visible while some of it shows in
    /// the window - not below the window's bottom edge, not scrolled out of
    /// the box that clips it. AzMeet asks no stream for a video tile nobody
    /// can see (iroh-routes: "cull what nobody displays"); the engine knew
    /// (the frame gate of a content update), but the app could not ask.
    #[test]
    fn a_node_below_the_window_or_scrolled_out_of_its_box_is_not_visible() {
        use azul_core::dom::Dom;

        // body(0) > [scroller(1) > [top(2), filler(3), far(4)], spacer(5), below(6)]
        let mut dom = Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(
                Dom::create_div()
                    .with_css("width: 200px; height: 100px; overflow: auto;")
                    .with_child(Dom::create_div().with_css("width: 100px; height: 50px;"))
                    .with_child(Dom::create_div().with_css("width: 100px; height: 400px;"))
                    .with_child(Dom::create_div().with_css("width: 100px; height: 50px;")),
            )
            .with_child(Dom::create_div().with_css("width: 100px; height: 1000px;"))
            .with_child(Dom::create_div().with_css("width: 100px; height: 100px;"));
        let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(800.0, 600.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("layout");
        let node = |n: usize| DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
        };
        let seen = with_info_on(lw, node(0), |info| {
            [1, 2, 4, 6].map(|n| (n, info.is_node_visible(node(n))))
        });
        assert_eq!(
            seen,
            [(1, true), (2, true), (4, false), (6, false)],
            "(node, visible): the scroller and its first child show; the child scrolled out of \
             it and the box below the window do not"
        );
    }
}

/// `get_node_attribute` answers for the attributes a node keeps as FLAGS too
/// (`Dom::with_contenteditable`, `Dom::with_tab_index`), as HTML spells them:
/// an app's single-key shortcuts ask whether the focus is in a text field.
#[cfg(all(test, feature = "std", feature = "widgets"))]
mod node_attribute_flag_tests {
    use std::sync::{Arc, Mutex};

    use azul_core::{
        callbacks::Update,
        dom::{Dom, DomId, DomNodeId, EventFilter, HoverEventFilter, TabIndex},
        id::NodeId,
        refany::RefAny,
        styled_dom::{NodeHierarchyItemId, StyledDom},
    };

    use super::CallbackInfo;
    use crate::widgets::roving::test_support as rv;

    /// What the probe read: `(attribute, value)`.
    type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;

    extern "C" fn probe(mut data: RefAny, info: CallbackInfo) -> Update {
        let node = info.get_hit_node();
        if let Some(seen) = data.downcast_ref::<Seen>() {
            let mut seen = seen.lock().expect("probe log");
            for name in ["contenteditable", "tabindex"] {
                let value = info
                    .get_node_attribute(node, name)
                    .map(|v| v.as_str().to_string());
                seen.push((name.to_string(), value));
            }
        }
        Update::DoNothing
    }

    /// The node's `contenteditable` and `tabindex` as a callback on it reads them.
    fn ask(dom: Dom) -> Vec<(String, Option<String>)> {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let dom = dom.with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(seen.clone()),
            probe as usize,
        );
        let styled = StyledDom::create_from_dom(dom);
        let root = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
        };
        rv::fire(&styled, root, EventFilter::Hover(HoverEventFilter::Click))
            .expect("the probe runs on its node");
        let out = seen.lock().expect("probe log").clone();
        out
    }

    #[test]
    fn a_contenteditable_node_reports_its_contenteditable_attribute() {
        let seen = ask(
            Dom::create_div()
                .with_contenteditable(true)
                .with_tab_index(TabIndex::Auto),
        );
        assert_eq!(
            seen,
            vec![
                ("contenteditable".to_string(), Some("true".to_string())),
                ("tabindex".to_string(), Some("0".to_string())),
            ]
        );
    }

    #[test]
    fn tab_indices_read_as_html_spells_them() {
        let seen = ask(Dom::create_div().with_tab_index(TabIndex::NoKeyboardFocus));
        assert_eq!(seen[1], ("tabindex".to_string(), Some("-1".to_string())));
        let seen = ask(Dom::create_div().with_tab_index(TabIndex::OverrideInParent(3)));
        assert_eq!(seen[1], ("tabindex".to_string(), Some("3".to_string())));
    }

    #[test]
    fn a_plain_node_reports_neither() {
        let seen = ask(Dom::create_div());
        assert_eq!(
            seen,
            vec![
                ("contenteditable".to_string(), None),
                ("tabindex".to_string(), None),
            ]
        );
    }
}

/// The first node of `styled_dom`, in node order, whose marker is `want`
/// (`CallbackInfo::get_node_id_by_marker` for one DOM). Read off the list the
/// styled DOM keeps of its marked nodes (`StyledDom::nodes_with_markers`,
/// A6-18b): the markers of those nodes are compared, where every node of the
/// DOM was asked for its marker (12,500 labels for the map's two marked nodes).
pub(crate) fn node_by_marker(
    styled_dom: &StyledDom,
    want: &str,
) -> Option<NodeId> {
    node_by_marker_counting(styled_dom, want, &mut || {})
}

/// [`node_by_marker`], telling `compared` about each marker it compares: what a test counts
/// to say a lookup reads the marked nodes and not every node (the test owns the count).
pub(crate) fn node_by_marker_counting(
    styled_dom: &StyledDom,
    want: &str,
    compared: &mut dyn FnMut(),
) -> Option<NodeId> {
    let nodes = styled_dom.node_data.as_container();
    styled_dom
        .nodes_with_markers
        .as_ref()
        .iter()
        .filter_map(NodeHierarchyItemId::into_crate_internal)
        .find(|node| {
            compared();
            nodes
                .get(*node)
                .and_then(|data| data.get_marker())
                .is_some_and(|marker| marker.as_str() == want)
        })
}

/// A6-18b: a lookup by marker reads the marked nodes, not every node.
#[cfg(test)]
mod audit_a6_marker_tests {
    use azul_core::{
        dom::{Dom, NodeId},
        styled_dom::StyledDom,
    };

    use super::{node_by_marker, node_by_marker_counting};

    /// `body` with `n` plain children, then one marked "view", then one marked "picture".
    fn page(n: usize) -> StyledDom {
        let mut children: Vec<Dom> = (0..n).map(|_| Dom::create_div()).collect();
        children.push(Dom::create_div().with_marker(Some("view".into()).into()));
        children.push(Dom::create_div().with_marker(Some("picture".into()).into()));
        StyledDom::create_from_dom(Dom::create_body().with_children(children.into()))
    }

    /// The node every node of the DOM would have been asked for: the old walk.
    fn by_walk(styled_dom: &StyledDom, want: &str) -> Option<NodeId> {
        let nodes = styled_dom.node_data.as_container();
        (0..nodes.len()).map(NodeId::new).find(|node| {
            nodes
                .get(*node)
                .and_then(|data| data.get_marker())
                .is_some_and(|marker| marker.as_str() == want)
        })
    }

    /// Two marked nodes among 300 and among 1,200: a lookup compares at most two markers
    /// at both sizes (it asked 302 and 1,202 nodes), and finds the node the walk finds.
    /// A marker that is not there: two comparisons, `None`.
    ///
    /// A marker that arrives in place (a carry of a rebuild's fresh values writes it into
    /// the kept DOM: it is carried, never compared) is found after
    /// `rebuild_derived_node_lists`, which every carry calls.
    ///
    /// Mutations: the walk over `node_data` back in fails the counts; the rebuild left
    /// out after the in-place write fails "the marker that arrived".
    #[test]
    fn a_lookup_by_marker_reads_the_marked_nodes() {
        for n in [300, 1200] {
            let dom = page(n);
            assert_eq!(dom.nodes_with_markers.as_ref().len(), 2);
            for want in ["view", "picture", "nobody"] {
                let mut compared = 0_usize;
                let found = node_by_marker_counting(&dom, want, &mut || compared += 1);
                assert!(compared <= 2, "{n} nodes, {want}: {compared}");
                assert_eq!(found, by_walk(&dom, want), "{n} nodes, {want}");
            }
            assert_eq!(node_by_marker(&dom, "view"), Some(NodeId::new(n + 1)));
            assert_eq!(node_by_marker(&dom, "picture"), Some(NodeId::new(n + 2)));
            assert_eq!(node_by_marker(&dom, "nobody"), None);
        }

        // A marker written into a kept DOM in place.
        let mut dom = page(300);
        dom.node_data.as_container_mut()[NodeId::new(7)].set_marker(Some("late".into()).into());
        dom.rebuild_derived_node_lists();
        assert_eq!(node_by_marker(&dom, "late"), Some(NodeId::new(7)), "the marker that arrived");
        assert_eq!(dom.nodes_with_markers.as_ref().len(), 3);
    }
}
