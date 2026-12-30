//! Headless backend for testing and CPU-only rendering (`AZ_BACKEND=headless`).
//!
//! Implements `PlatformWindow` without a GPU or OpenGL context: DOM layout, callbacks,
//! and timers run identically to native desktop shells, while rendering uses `CpuBackend`
//! (`cpurender`) for E2E tests and small ancillary windows (menus and tooltips).
//!
//! `HeadlessWindow::run()` parks on a `Condvar` (zero CPU when idle) woken by injected
//! events, timer deadlines, background thread polling, or debug-server requests; if no
//! wake source is active, it warns on stderr and blocks indefinitely.
//!
//! Core state lives in `CommonWindowState`, `CpuBackend`, `event_queue`, and
//! `pending_window_creates`.

use crate::desktop::shell2::common::window_top::WindowMove;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use azul_core::{
    geom::LogicalPosition,
    gl::OptionGlContextPtr,
    hit_test::DocumentId,
    icon::SharedIconProvider,
    refany::RefAny,
    resources::{AppConfig, AppTerminationBehavior, IdNamespace, ImageCache, RendererResources},
    window::{
        AcceleratorKey, FullScreenMode, RawWindowHandle, ScrollResult, TouchPoint, VirtualKeyCode,
        WindowFrame,
    },
};
use azul_layout::{
    window::{LayoutWindow, ScrollbarDragState},
    window_state::{FullWindowState, WindowCreateOptions},
};
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use crate::{
    desktop::{
        shell2::common::{
            accessibility::A11yActionQueue,
            app_shared::AppShared,
            clipboard::{ClipboardCopy, ClipboardPayload, Published},
            debug_server::{self, LogCategory},
            event::{self, CommonWindowState, HitTestNode, PlatformWindow},
            finger_pan::EventTime,
            first_finger::{self, Contact, MouseAfter, TouchPhase, Toucher},
            WindowError,
        },
        wr_translate2::{AsyncHitTester, WrRenderApi},
    },
    impl_platform_window_getters, log_debug, log_error, log_info, log_trace, log_warn,
};

/// What the clipboard of a window that nobody sees says about a copy: it takes every one, at once. A test lets it answer as
/// another system does.
#[derive(Debug, Clone, Copy)]
struct ClipboardSays {
    /// The answer to the copy.
    at_once: Published,
    /// The answer to the question what became of it, for a system that answers late.
    later: Published,
}

impl Default for ClipboardSays {
    fn default() -> Self {
        Self {
            at_once: Published::Done,
            later: Published::Done,
        }
    }
}

/// Events that can be injected into a HeadlessWindow for testing or
/// via the debug server.
#[derive(Debug, Clone)]
pub enum HeadlessEvent {
    /// Simulate window close
    Close,
    /// Simulate mouse move to position
    MouseMove { x: f32, y: f32 },
    /// Simulate mouse button press
    MouseDown {
        button: azul_core::events::MouseButton,
    },
    /// Simulate mouse button release
    MouseUp {
        button: azul_core::events::MouseButton,
    },
    /// Simulate key press
    KeyDown { virtual_keycode: VirtualKeyCode },
    /// Simulate key release
    KeyUp { virtual_keycode: VirtualKeyCode },
    /// Simulate text input
    TextInput { text: String },
    /// Simulate window resize
    Resize { width: f32, height: f32 },
    /// Simulate scroll wheel
    Scroll { delta_x: f32, delta_y: f32 },
    /// Simulate an OS file drag hovering the window at (x, y) (mirrors XdndPosition /
    /// draggingUpdated / DragOver / wl_data_device.motion).
    FileHover { x: f32, y: f32, paths: Vec<String> },
    /// Simulate an OS file drop at (x, y) (mirrors XdndDrop / performDragOperation / Drop /
    /// wl_data_device.drop).
    FileDrop { x: f32, y: f32, paths: Vec<String> },
    /// Simulate an OS file drag leaving the window without dropping (mirrors XdndLeave /
    /// draggingExited / DragLeave).
    FileHoverCancel,

    // Device-level, gesture, and IME input variants for headless E2E coverage.
    /// Scroll with an explicit input source so gesture phases (`ScrollStart` / `ScrollEnd`) are
    /// observable; plain `Scroll` is always `WheelDiscrete`.
    ScrollPhased {
        delta_x: f32,
        delta_y: f32,
        source: azul_layout::managers::scroll_state::ScrollInputSource,
    },
    /// Pen input sample; `in_contact` is tracked separately from `pressure` so hovering and
    /// zero-pressure contact remain distinct.
    Pen {
        x: f32,
        y: f32,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        in_contact: bool,
        is_eraser: bool,
    },
    /// A pen barrel gesture (Apple Pencil squeeze / double-tap).
    PenBarrel { squeeze: bool },
    /// Native platform gesture (pinch, rotation, swipe, long-press), bypassing the in-process
    /// detector so touchpad pinches and OS gestures can be injected directly.
    Gesture {
        gesture: azul_layout::managers::gesture::NativeGestureEvent,
    },
    /// A gamepad state snapshot.
    Gamepad {
        state: azul_core::gamepad::GamepadState,
    },
    /// A sensor reading.
    Sensor {
        reading: azul_core::sensors::SensorReading,
    },
    /// IME composition update: `commit: true` commits `text` and ends composition; `false` updates
    /// the active preedit.
    Composition { text: String, commit: bool },
    /// A device or monitor was attached or detached.
    Hotplug { is_monitor: bool, connected: bool },
    /// Raw, pre-acceleration pointer motion; only delivered while the pointer is locked, matching
    /// desktop backends.
    RawMotion { dx: f64, dy: f64 },
    /// A rotary control turned.
    Dial { delta_rad: f32 },
    /// A modifier or lock key changed.
    Modifiers {
        shift: bool,
        ctrl: bool,
        alt: bool,
        meta: bool,
        caps_lock: bool,
        num_lock: bool,
    },
}

/// Feeds the gesture manager's input sessions from headless mouse state, matching desktop pointer
/// handlers.
fn record_headless_input(window: &mut HeadlessWindow, is_button_down: bool, is_button_up: bool) {
    use crate::desktop::shell2::common::event::{
        BUTTON_STATE_LEFT, BUTTON_STATE_MIDDLE, BUTTON_STATE_NONE, BUTTON_STATE_RIGHT,
    };
    let ms = &window.common.current_window_state().mouse_state;
    let mut button_state = BUTTON_STATE_NONE;
    if ms.left_down {
        button_state |= BUTTON_STATE_LEFT;
    }
    if ms.right_down {
        button_state |= BUTTON_STATE_RIGHT;
    }
    if ms.middle_down {
        button_state |= BUTTON_STATE_MIDDLE;
    }
    let pos = ms
        .cursor_position
        .get_position()
        .unwrap_or(LogicalPosition { x: 0.0, y: 0.0 });
    window.record_input_sample(pos, button_state, is_button_down, is_button_up, None);
}

/// Outcome of a single `CpuBackend::render_frame` call (re-exported from `azul_layout::window`).
pub use azul_layout::window::{FrameDamage, FrameReport};

// The CPU frame lives in `azul_layout::cpu_backend`: one implementation for the headless window,
// the E2E runner and every shell.
pub use azul_layout::cpu_backend::{frame_may_reuse_previous_pixels, CpuBackend};

/// In-place R<->B channel swizzle over `rects` (x, y, w, h in buffer pixels) of a tightly packed
/// 4-bpp buffer via `cpurender::swap_rb_in_rects`.
///
/// Desktop shells share `AZ_NATIVE_BACKBUFFER=0` to force owned-pixmap copy presentation; in
/// native-backbuffer mode `CpuBackend.last_frame` stays `None`.
pub(crate) fn swizzle_rb_in_rects(
    buf: &mut [u8],
    stride_bytes: usize,
    buf_height: usize,
    rects: &[(i32, i32, i32, i32)],
) {
    azul_layout::cpurender::swap_rb_in_rects(buf, stride_bytes, buf_height, rects);
}

/// Copy `rects` (x, y, w, h in buffer pixels) from an RGBA source (`src`, `src_pitch`) into `dst`
/// (`dst_pitch`), clipping to `width` x `height` and both buffers. When `swap_rb` is true, converts
/// to BGRA; returns bytes written.
pub(crate) fn copy_rgba_rects_into(
    dst: &mut [u8],
    dst_pitch: usize,
    src: &[u8],
    src_pitch: usize,
    width: usize,
    height: usize,
    rects: &[(u32, u32, u32, u32)],
    swap_rb: bool,
) -> usize {
    let mut written = 0usize;
    // Rows that fit BOTH buffers (a configure race can leave either short).
    let rows_dst = if dst_pitch == 0 { 0 } else { dst.len() / dst_pitch };
    let rows_src = if src_pitch == 0 { 0 } else { src.len() / src_pitch };
    let h = height.min(rows_dst).min(rows_src);
    let w = width.min(dst_pitch / 4).min(src_pitch / 4);
    for &(rx, ry, rw, rh) in rects {
        let x0 = (rx as usize).min(w);
        let y0 = (ry as usize).min(h);
        let x1 = (rx as usize).saturating_add(rw as usize).min(w);
        let y1 = (ry as usize).saturating_add(rh as usize).min(h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let n = (x1 - x0) * 4;
        for y in y0..y1 {
            let s = &src[y * src_pitch + x0 * 4..y * src_pitch + x0 * 4 + n];
            let d = &mut dst[y * dst_pitch + x0 * 4..y * dst_pitch + x0 * 4 + n];
            if swap_rb {
                for (sp, dp) in s.chunks_exact(4).zip(d.chunks_exact_mut(4)) {
                    dp[0] = sp[2];
                    dp[1] = sp[1];
                    dp[2] = sp[0];
                    dp[3] = sp[3];
                }
            } else {
                d.copy_from_slice(s);
            }
            written += n;
        }
    }
    written
}

pub fn native_backbuffer_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AZ_NATIVE_BACKBUFFER")
            .map(|v| v != "0")
            .unwrap_or(true)
    })
}

// HeadlessWindow

/// Shared wake-up state for the condvar loop, signaled when events, timers, or thread completions
/// arrive.
struct WakeState {
    /// `true` when the loop should re-check for work.
    woken: bool,
}

/// Next [`HeadlessWindow::serial`], starting at 1 because `owner_window_id == 0` means no owner.
static NEXT_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Names `creator` (a [`HeadlessWindow::serial`]) as the owner of an owned window that
/// names none yet.
fn stamp_owner(options: &mut WindowCreateOptions, creator: u64) {
    if options.owned && options.parent_window_id == 0 {
        options.parent_window_id = creator;
    }
}

pub struct HeadlessWindow {
    /// Common window state (layout, resources, etc.), shared with all platforms.
    pub common: CommonWindowState,
    /// CPU rendering backend (replaces WebRender).
    pub cpu_backend: CpuBackend,
    /// Whether the window is "open".
    is_open: bool,
    /// Event queue for programmatic event injection.
    event_queue: VecDeque<HeadlessEvent>,
    /// Thread poll timer running flag.
    thread_poll_timer_running: bool,
    /// Pending window creation requests (for popup menus, dialogs, etc.).
    pub pending_window_creates: Vec<WindowCreateOptions>,
    /// The windows opened from this one's callbacks (`CallbackInfo::create_window`: menus,
    /// dialogs, an app's second window), pumped by this window's loop
    /// ([`Self::pump_children`]).
    pub children: Vec<HeadlessWindow>,
    /// This window's id among the headless windows. Headless windows have no platform id,
    /// so an owned window records this number as its owner (`owner_window_id`).
    serial: u64,
    /// Shared root/child generation counter incremented by `request_regeneration_all_windows`, plus
    /// the last generation this window rebuilt for.
    regenerate_all: Arc<std::sync::atomic::AtomicU64>,
    regenerate_all_seen: u64,
    /// What was copied or cut in one of the app's windows. The clipboard of the computer is its user's: a window that nobody sees
    /// reads nothing from it and writes nothing to it.
    clipboard: Arc<Mutex<Option<ClipboardPayload>>>,
    /// What that clipboard says about a copy.
    clipboard_says: ClipboardSays,
    /// Config snapshot (needed for spawning sub-windows).
    config: AppConfig,
    /// Icon provider (shared across all windows).
    icon_provider: SharedIconProvider,
    /// Font registry (needed for spawning sub-windows).
    font_registry: Option<Arc<FcFontRegistry>>,
    /// Deferred `WindowCreateOptions::create_callback`, invoked in `run()` after window creation
    /// and before the first layout.
    create_callback: azul_layout::callbacks::OptionCallback,
    /// Condvar + mutex used to block the event loop until work arrives.
    wake_condvar: Arc<Condvar>,
    wake_mutex: Arc<Mutex<WakeState>>,
    /// Queue of pending accessibility actions, matching the desktop backends'
    /// `accessibility_adapter` slot; fed by [`HeadlessWindow::inject_accessibility_action`] and
    /// drained by [`HeadlessWindow::process_accessibility_actions`].
    pub accessibility_adapter: A11yActionQueue,
    /// Publishes each frame's damage-driven framebuffer to `LayoutWindow`
    /// (`debug_server::e2e_set_presented_frame`) for E2E pixel-identity checks when the debug
    /// server or `AZ_E2E` is active.
    pub publish_presented_frame: bool,
    /// The `<webview>` backend: the shared recorder, no browser
    /// (`common::webview::HeadlessWebViews`).
    pub webviews: crate::desktop::shell2::common::webview::HeadlessWebViews,
    /// The last orders for the window's tooltip, oldest first: `show <text>`, `hide`.
    pub tooltip_log: VecDeque<String>,
}

impl HeadlessWindow {
    /// What the web view backend was told - its views, their placements
    /// and the pages each went to (`managers::webview::WebViewRecorder`).
    #[must_use]
    pub const fn webview_recorder(&self) -> &azul_layout::managers::webview::WebViewRecorder {
        self.webviews.recorder()
    }

    /// One more order for the tooltip; of a long run only the last ones are kept.
    fn note_tooltip(&mut self, order: String) {
        const KEPT: usize = 64;
        if self.tooltip_log.len() == KEPT {
            self.tooltip_log.pop_front();
        }
        self.tooltip_log.push_back(order);
    }

    /// Creates a standalone headless window with `LayoutWindow`, `CommonWindowState`, and
    /// `CpuBackend` initialized (allocating no OS handle or GL context).
    ///
    /// Windows created via `new()` isolate their mode and language state; use
    /// [`Self::with_app_shared`] to share app state across windows.
    pub fn new(
        options: WindowCreateOptions,
        app_data: Arc<RefCell<RefAny>>,
        undo_manager: event::SharedUndoManager,
        config: AppConfig,
        icon_provider: SharedIconProvider,
        fc_cache: Arc<FcFontCache>,
        font_registry: Option<Arc<FcFontRegistry>>,
    ) -> Result<Self, WindowError> {
        let app_shared = Arc::new(AppShared::new(&config));
        Self::with_app_shared(
            options,
            app_data,
            undo_manager,
            app_shared,
            config,
            icon_provider,
            fc_cache,
            font_registry,
        )
    }

    /// [`Self::new`] for a window of the app that owns `app_shared`: the run loop hands its
    /// app's choices (the mode, the language, ...) to the windows it builds, and a window opens
    /// in what the app chose last.
    pub fn with_app_shared(
        options: WindowCreateOptions,
        app_data: Arc<RefCell<RefAny>>,
        undo_manager: event::SharedUndoManager,
        app_shared: Arc<AppShared>,
        config: AppConfig,
        icon_provider: SharedIconProvider,
        fc_cache: Arc<FcFontCache>,
        font_registry: Option<Arc<FcFontRegistry>>,
    ) -> Result<Self, WindowError> {
        // Extract create_callback before consuming options (same as every
        // platform shell) — invoked in run() ahead of the initial layout.
        let create_callback = options.create_callback.clone();
        let bg_light = options.background_color_light;
        let bg_dark = options.background_color_dark;
        let full_window_state = options.window_state;

        // Create layout window — same as real platforms
        let mut layout_window = LayoutWindow::new(fc_cache.as_ref().clone())
            .map_err(|e| WindowError::PlatformError(format!("Layout init failed: {:?}", e)))?;
        layout_window.current_window_state = full_window_state.clone();
        layout_window.routes = config.routes.clone();
        app_shared.seed_window(&mut layout_window, &config);
        // Headless = the e2e test driver: deterministic, no caret / selection
        // tween (a screenshot must never catch geometry mid-glide). After the seed, which
        // takes the config's animations: this window never runs them.
        layout_window.system_animations_override =
            Some(azul_core::resources::SystemAnimations::disabled());
        // A recording web view backend (`HeadlessWebViews`): `<webview>`s are
        // created and placed through it, and their pages played by the test.
        layout_window
            .webviews
            .set_platform(azul_layout::managers::webview::WebViewPlatform::Backend);

        let wake_condvar = Arc::new(Condvar::new());
        let wake_mutex = Arc::new(Mutex::new(WakeState { woken: false }));

        // Reuse the system style already discovered by AppConfig::create() so headless tests stay
        // hermetic and avoid spawning desktop settings queries per window.
        let mut common = CommonWindowState::new(
            full_window_state,
            options.mode,
            bg_light,
            bg_dark,
            fc_cache,
            Arc::new(config.system_style.clone()),
            app_data,
            undo_manager,
            app_shared,
        );
        common.set_layout_window(layout_window);
        common.cpu_hit_tester = Some(azul_layout::headless::CpuHitTester::new());

        Ok(Self {
            common,
            cpu_backend: CpuBackend {
                // Offscreen output must be reproducible, so it keeps the plain white canvas rather
                // than the host desktop's color.
                follow_system_background: false,
                ..CpuBackend::for_config(&config)
            },
            is_open: true,
            event_queue: VecDeque::new(),
            thread_poll_timer_running: false,
            pending_window_creates: Vec::new(),
            children: Vec::new(),
            serial: NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            regenerate_all: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            regenerate_all_seen: 0,
            clipboard: Arc::default(),
            clipboard_says: ClipboardSays::default(),
            config,
            icon_provider,
            font_registry,
            create_callback,
            wake_condvar,
            wake_mutex,
            accessibility_adapter: A11yActionQueue::new(),
            publish_presented_frame: debug_server::is_debug_enabled(),
            webviews: crate::desktop::shell2::common::webview::HeadlessWebViews::default(),
            tooltip_log: VecDeque::new(),
        })
    }

    /// Attaches `registered_fonts` so this window shares the app's or opener's registered font
    /// faces instead of keeping an isolated registry.
    pub fn share_registered_fonts(
        &mut self,
        registered_fonts: &Arc<azul_layout::text3::fontreg::RegisteredFonts>,
    ) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .font_manager
                .set_registered_fonts(Arc::clone(registered_fonts));
        }
    }

    // Lifecycle

    /// Runs one loop turn: injected events, virtual views, accessibility actions, notifications and
    /// hotkeys (root only), timers/threads, close requests, and any pending regeneration frame.
    pub fn pump_once(&mut self, is_root: bool) {
        // Phase 0: handle cross-window regeneration requests
        let generation = self
            .regenerate_all
            .load(std::sync::atomic::Ordering::SeqCst);
        if generation != self.regenerate_all_seen {
            self.regenerate_all_seen = generation;
            self.common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            self.service_frame(azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow);
        }

        // What happened to the app's session comes before the input that follows it.
        let heard = self.hear_session_changes();

        // Phase 1: process injected events
        let mut events_need_redraw = heard != azul_core::events::ProcessEventResult::DoNothing;
        // The strongest ProcessEventResult of this drain — decides whether
        // the frame below may rebuild the DOM or must keep it (see
        // service_frame).
        let mut events_result = heard;
        while let Some(event) = self.poll_event() {
            match event {
                HeadlessEvent::Close => {
                    // Titlebar/WM close runs the close protocol so CloseRequested callbacks can
                    // veto it.
                    let outcome = self.run_close_protocol("headless.close");
                    if outcome.confirmed {
                        self.close();
                    } else {
                        events_result = events_result.max(outcome.result);
                        if !matches!(
                            outcome.result,
                            azul_core::events::ProcessEventResult::DoNothing
                        ) {
                            events_need_redraw = true;
                        }
                    }
                }
                HeadlessEvent::FileHover { x, y, paths } => {
                    // Update cursor position, hit-test, and hovered files in file_drop_manager,
                    // then dispatch HoveredFile.
                    use azul_core::window::CursorPosition;
                    self.snapshot_window_state_baseline("headless.run.file_hover");
                    let pos = LogicalPosition { x, y };
                    self.common.mouse_state_mut().cursor_position =
                        CursorPosition::InWindow(pos);
                    self.update_hit_test_at(pos);
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        // Forward the full multi-file list, matching desktop shells.
                        lw.file_drop_manager
                            .set_hovered_files(paths.into_iter().map(Into::into).collect());
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                }
                HeadlessEvent::FileDrop { x, y, paths } => {
                    use azul_core::window::CursorPosition;
                    self.snapshot_window_state_baseline("headless.run.file_drop");
                    let pos = LogicalPosition { x, y };
                    self.common.mouse_state_mut().cursor_position =
                        CursorPosition::InWindow(pos);
                    self.update_hit_test_at(pos);
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.file_drop_manager
                            .set_dropped_files(paths.into_iter().map(Into::into).collect());
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                    // Post-pass cleanup, as the OS backends do it: the drop
                    // is a one-shot (the drop itself ended the hover).
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.file_drop_manager.set_dropped_file(None);
                    }
                }
                HeadlessEvent::FileHoverCancel => {
                    self.snapshot_window_state_baseline("headless.run.file_hover_cancel");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        // Some→None flags the cancel; the pass dispatches
                        // HoveredFileCancelled, then we clear the flag.
                        lw.file_drop_manager.set_hovered_file(None);
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.file_drop_manager.clear_hover_cancelled();
                    }
                }
                HeadlessEvent::ScrollPhased {
                    delta_x,
                    delta_y,
                    source,
                } => {
                    self.snapshot_window_state_baseline("headless.run.scroll_phased");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.scroll_manager.note_scroll_phase(source);
                        lw.scroll_manager.pending_wheel_event = Some(LogicalPosition {
                            x: delta_x,
                            y: delta_y,
                        });
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    events_need_redraw = true;
                }
                HeadlessEvent::Pen {
                    x,
                    y,
                    pressure,
                    tilt_x,
                    tilt_y,
                    in_contact,
                    is_eraser,
                } => {
                    self.snapshot_window_state_baseline("headless.run.pen");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.gesture_drag_manager.update_pen_state_full(
                            LogicalPosition { x, y },
                            pressure,
                            (tilt_x, tilt_y),
                            in_contact,
                            is_eraser,
                            false,
                            1,
                            0.0,
                            0.0,
                            0,
                        );
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    events_need_redraw = true;
                }
                HeadlessEvent::PenBarrel { squeeze } => {
                    self.snapshot_window_state_baseline("headless.run.pen_barrel");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.gesture_drag_manager.note_pen_barrel_gesture(squeeze);
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                }
                HeadlessEvent::Gesture { gesture } => {
                    self.snapshot_window_state_baseline("headless.run.gesture");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.gesture_drag_manager.inject_native_gesture(gesture);
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    events_need_redraw = true;
                }
                HeadlessEvent::Gamepad { state } => {
                    self.snapshot_window_state_baseline("headless.run.gamepad");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.gamepad_manager.set_state(state);
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                }
                HeadlessEvent::Sensor { reading } => {
                    self.snapshot_window_state_baseline("headless.run.sensor");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.sensor_manager.set_reading(reading);
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                }
                HeadlessEvent::Composition { text, commit } => {
                    let r = self.process_input_method_step("headless.run.composition", |lw| {
                        if commit {
                            let _has_text = lw.ime_commit(&text);
                        } else {
                            let caret = i32::try_from(text.len()).unwrap_or(i32::MAX);
                            lw.ime_set_preedit(text, caret, caret);
                        }
                    });
                    events_result = events_result.max(r);
                    events_need_redraw = true;
                }
                HeadlessEvent::Hotplug {
                    is_monitor,
                    connected,
                } => {
                    self.snapshot_window_state_baseline("headless.run.hotplug");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        if is_monitor {
                            lw.device_event_manager.note_monitor(connected);
                        } else {
                            lw.device_event_manager.note_device(connected);
                        }
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                }
                HeadlessEvent::RawMotion { dx, dy } => {
                    self.snapshot_window_state_baseline("headless.run.raw_motion");
                    // Gate raw pointer motion on pointer lock, matching desktop backends.
                    let locked = self
                        .common
                        .current_window_state()
                        .mouse_state
                        .is_cursor_locked;
                    if locked {
                        if let Some(lw) = self.common.layout_window.as_mut() {
                            lw.device_event_manager.note_raw_motion(dx, dy, 1);
                        }
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                }
                HeadlessEvent::Dial { delta_rad } => {
                    self.snapshot_window_state_baseline("headless.run.dial");
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.gesture_drag_manager.update_dial_state(
                            azul_layout::managers::gesture::DialState {
                                device_id: 1,
                                delta_rad,
                                detent_count: 0.0,
                                pressed: false,
                                contact_position: azul_core::geom::OptionLogicalPosition::None,
                            },
                        );
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                }
                HeadlessEvent::Modifiers {
                    shift,
                    ctrl,
                    alt,
                    meta,
                    caps_lock,
                    num_lock,
                } => {
                    self.snapshot_window_state_baseline("headless.run.modifiers");
                    {
                        let ks = self.common.keyboard_state_mut();
                        ks.modifiers = azul_core::events::KeyModifiers {
                            shift,
                            ctrl,
                            alt,
                            meta,
                        };
                        ks.locks = azul_core::window::KeyLocks {
                            caps_lock,
                            num_lock,
                            scroll_lock: false,
                        };
                    }
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                }
                HeadlessEvent::MouseMove { x, y } => {
                    use azul_core::window::CursorPosition;
                    self.snapshot_window_state_baseline("headless.run.mouse_move");
                    let pos = LogicalPosition { x, y };
                    self.common.mouse_state_mut().cursor_position =
                        CursorPosition::InWindow(pos);
                    // Let an active scrollbar thumb drag consume pointer motion before dispatching
                    // MouseMove.
                    let thumb_drag = PlatformWindow::route_pointer_move(
                        self,
                        pos,
                        "headless.mouse_move.scrollbar_drag",
                    );
                    if let Some(r) = thumb_drag {
                        events_result = events_result.max(r);
                        if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                            events_need_redraw = true;
                        }
                    } else {
                        self.update_hit_test_at(pos);
                        record_headless_input(self, false, false);
                        let r = self.process_window_events(0);
                        events_result = events_result.max(r);
                        if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                            events_need_redraw = true;
                        }
                    }
                }
                HeadlessEvent::MouseDown { button } => {
                    self.snapshot_window_state_baseline("headless.run.mouse_down");
                    // Route presses through scrollbars first so a scrollbar hit consumes the press
                    // before MouseDown dispatch.
                    let press_at = self
                        .common
                        .current_window_state()
                        .mouse_state
                        .cursor_position
                        .get_position();
                    let routed = match press_at {
                        Some(p) => PlatformWindow::route_pointer_press(
                            self,
                            p,
                            button,
                            "headless.mouse_down.scrollbar_click",
                        ),
                        None => None,
                    };
                    if let Some(r) = routed {
                        events_result = events_result.max(r);
                        if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                            events_need_redraw = true;
                        }
                    } else {
                        match button {
                            azul_core::events::MouseButton::Left => {
                                self.common.mouse_state_mut().left_down = true;
                            }
                            azul_core::events::MouseButton::Right => {
                                self.common.mouse_state_mut().right_down = true;
                            }
                            azul_core::events::MouseButton::Middle => {
                                self.common.mouse_state_mut().middle_down = true;
                            }
                            _ => {}
                        }
                        record_headless_input(self, true, false);
                        let r = self.process_window_events(0);
                        events_result = events_result.max(r);
                        if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                            events_need_redraw = true;
                        }
                    }
                }
                HeadlessEvent::MouseUp { button } => {
                    self.snapshot_window_state_baseline("headless.run.mouse_up");
                    // Release any held scrollbar thumb; the event pass still runs so content sees
                    // no spurious MouseUp delta.
                    let release_at = self
                        .common
                        .current_window_state()
                        .mouse_state
                        .cursor_position
                        .get_position();
                    if let Some(p) = release_at {
                        if PlatformWindow::end_scrollbar_drag(
                            self,
                            p,
                            button,
                            "headless.mouse_up.scrollbar_drag",
                        )
                        .is_some()
                        {
                            events_need_redraw = true;
                        }
                    }
                    match button {
                        azul_core::events::MouseButton::Left => {
                            self.common.mouse_state_mut().left_down = false;
                        }
                        azul_core::events::MouseButton::Right => {
                            self.common.mouse_state_mut().right_down = false;
                        }
                        azul_core::events::MouseButton::Middle => {
                            self.common.mouse_state_mut().middle_down = false;
                        }
                        _ => {}
                    }
                    record_headless_input(self, false, true);
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                }
                HeadlessEvent::KeyDown { virtual_keycode } => {
                    self.snapshot_window_state_baseline("headless.run.key_down");
                    self.common.keyboard_state_mut().current_virtual_keycode =
                        azul_core::window::OptionVirtualKeyCode::Some(virtual_keycode);
                    self.common
                        .keyboard_state_mut()
                        .pressed_virtual_keycodes
                        .insert_hm_item(virtual_keycode);
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                }
                HeadlessEvent::KeyUp { virtual_keycode } => {
                    self.snapshot_window_state_baseline("headless.run.key_up");
                    self.common.keyboard_state_mut().current_virtual_keycode =
                        azul_core::window::OptionVirtualKeyCode::None;
                    self.common
                        .keyboard_state_mut()
                        .pressed_virtual_keycodes
                        .remove_hm_item(&virtual_keycode);
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                }
                HeadlessEvent::TextInput { text } => {
                    // Apply injected text through the canonical text-input pipeline.
                    self.snapshot_window_state_baseline("headless.run.text_input");
                    let r = self.apply_text_input_event(&text);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                }
                HeadlessEvent::Resize { width, height } => {
                    self.snapshot_window_state_baseline("headless.run.resize");
                    self.common
                        .update_window_state(event::WindowStateSource::Os, |ws| {
                            ws.size.dimensions.width = width;
                            ws.size.dimensions.height = height;
                        });
                    // Tag the upcoming layout regeneration with RelayoutReason::Resize, matching
                    // simulate_resize().
                    self.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
                    // Run the event pass so the size delta dispatches WindowResize and advances the
                    // validation baseline.
                    let r = self.process_window_events(0);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                    events_need_redraw = true;
                }
                HeadlessEvent::Scroll { delta_x, delta_y } => {
                    let r = self.apply_wheel_scroll_event(delta_x, delta_y);
                    events_result = events_result.max(r);
                    if !matches!(r, azul_core::events::ProcessEventResult::DoNothing) {
                        events_need_redraw = true;
                    }
                }
            }
        }
        if events_result == azul_core::events::ProcessEventResult::ShouldRegenerateDomAllWindows {
            self.request_regeneration_all_windows();
        }
        // Drain queued VirtualView re-invocations before full regeneration so queue-time reasons
        // (EdgeScrolled/DomRecreated) reach callbacks; a non-empty queue still requests a frame.
        let had_virtual_view_updates = self
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| !lw.pending_virtual_view_updates.is_empty());
        self.common.drain_virtual_view_updates();
        if had_virtual_view_updates {
            events_need_redraw = true;
        }

        if events_need_redraw {
            self.service_frame(events_result);
        }

        // Phase 1b: drain queued accessibility actions after input and before timers.
        #[cfg(feature = "a11y")]
        self.process_accessibility_actions();

        // Phase 1b': update virtual web views and run simulated callbacks.
        let webview_result = self.pump_webviews();
        if !matches!(
            webview_result,
            azul_core::events::ProcessEventResult::DoNothing
        ) {
            self.service_frame(webview_result);
        }

        // The notification mailbox and the global hotkeys belong to the process: the root
        // window pumps them, a child window must not take its parent's deliveries.
        if is_root {
            // Phase 1c: drain recorded native notification actions and invoke their callbacks.
            let deliveries = crate::desktop::notifications::pump_notifications();
            if !deliveries.is_empty()
                && crate::desktop::notifications::invoke_deliveries(self, deliveries)
            {
                self.service_frame(
                    azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow,
                );
            }

            // Phase 1c: dispatch simulated global hotkey presses and request a pass if state
            // changed.
            let hotkey_result = crate::desktop::global_hotkey::pump_headless(self);
            if !matches!(
                hotkey_result,
                azul_core::events::ProcessEventResult::DoNothing
            ) {
                self.service_frame(hotkey_result);
            }

            // Phase 1c: what the system asked the app to open (a link, a file or a text sent to it:
            // `simulate_open` of the e2e scripting, a phone's shell): the app's open handler runs
            // here, as the phone shells' loops run it (`extra::open_files::pump`). Without this
            // turn a request waited in the queue for ever in a headless window.
            let open_result = crate::desktop::extra::open_files::pump(self);
            if !matches!(open_result, azul_core::events::ProcessEventResult::DoNothing) {
                self.service_frame(open_result);
            }
        }

        // Phase 2: tick timers and threads
        // Use the shared PlatformWindow trait method to invoke
        // expired timer callbacks and poll background threads.
        let mut needs_redraw = self.process_timers_and_threads();

        // A scroll easing that runs owes the frame that moves it, as a shell asks for redraws while one runs. The
        // frame ([`Self::paint_cpu_frame`]) takes the step.
        needs_redraw |= self.scroll_easing_is_running();

        // CPU rendering has no GPU compositor, so every visual change triggers a render. In-place
        // DOM mutations must lay out the existing StyledDom rather than calling full
        // regenerate_layout(), which skips layout when old and new DOMs compare equivalent.
        if needs_redraw {
            // service_frame inspects pending flags (regeneration vs relayout-only) to choose the
            // pass.
            self.service_frame(
                azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow,
            );
        }

        // Phase 2b: honor flags.close_requested set by callbacks/timers after Phases 1, 1b, and 2,
        // running the close protocol against the current DOM so CloseRequested can veto.
        if let Some(outcome) = self.confirm_app_close("headless.app_close") {
            if !outcome.confirmed
                && !matches!(
                    outcome.result,
                    azul_core::events::ProcessEventResult::DoNothing
                )
            {
                self.service_frame(outcome.result);
            }
        }
        if self.common.current_window_state().flags.close_requested {
            log_info!(
                LogCategory::EventLoop,
                "[Headless] close_requested by callback — closing window"
            );
            self.close();
        }

        // Phase 2c: service any pending regeneration or resize-relayout flags left by earlier
        // phases while the window stays open.
        if self.is_open()
            && (self.common.regeneration_pending() || self.common.resize_relayout_pending())
        {
            self.service_frame(azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow);
        }
    }

    /// Spawns a window for every pending create request and pumps the open child windows
    /// (one turn of each), dropping the closed ones.
    pub fn pump_children(&mut self) {
        while let Some(mut pending_create) = self.pending_window_creates.pop() {
            // An owned window this window opened has it as its owner. The creates its
            // children opened came up below with their owner already set.
            stamp_owner(&mut pending_create, self.serial);
            let owner = crate::desktop::shell2::common::owned_window::owner_of(&pending_create);
            // Assign unique menu window IDs (azul-menu, azul-menu-2, ...) so concurrent menus and
            // submenus remain addressable by the debug server.
            if pending_create.window_state.flags.window_type
                == azul_core::window::WindowType::Menu
            {
                let free = crate::desktop::shell2::common::free_window_id(
                    pending_create.window_state.window_id.as_str(),
                    |id| {
                        self.children
                            .iter()
                            .any(|c| c.common.current_window_state().window_id.as_str() == id)
                    },
                );
                pending_create.window_state.window_id = free.into();
            }
            // A window with one surface shows a second window of the app as a view that fills
            // the surface: its size, its density and the display it is on are the surface's,
            // whatever the app asked for a window of its own.
            let is_view = PlatformWindow::has_one_surface(self)
                && matches!(
                    pending_create.window_state.flags.window_type,
                    azul_core::window::WindowType::Normal | azul_core::window::WindowType::Dialog
                );
            if is_view {
                let surface = self.common.current_window_state();
                pending_create.window_state.size = surface.size;
                pending_create.window_state.monitor_id = surface.monitor_id;
                pending_create.window_state.flags.display_preset = surface.flags.display_preset;
            }
            log_debug!(
                LogCategory::Window,
                "[Headless] Spawning sub-HeadlessWindow (type: {:?})",
                pending_create.window_state.flags.window_type
            );
            // The window that opens it shares its registered fonts with it.
            let registered_fonts = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| Arc::clone(&lw.font_manager.registered_fonts));
            match HeadlessWindow::with_app_shared(
                pending_create,
                self.common.app_data.clone(),
                self.common.undo_manager.clone(),
                // The child is a window of the same app: it opens in the mode and the
                // language the app chose last.
                self.common.app.clone(),
                self.config.clone(),
                self.icon_provider.clone(),
                self.common.fc_cache.clone(),
                self.font_registry.clone(),
            ) {
                Ok(mut child) => {
                    if let Some(registered_fonts) = &registered_fonts {
                        child.share_registered_fonts(registered_fonts);
                    }
                    // A view over a window with one surface: the engine draws its app bar when its
                    // window decorations ask for one (`azul_layout::view_bar`).
                    if is_view {
                        if let Some(layout_window) = child.common.layout_window.as_mut() {
                            layout_window.transient_windows.set_pushed_view(true);
                        }
                    }
                    child.common.owner_window_id = owner;
                    child.regenerate_all = self.regenerate_all.clone();
                    child.clipboard = self.clipboard.clone();
                    child.clipboard_says = self.clipboard_says;
                    child.regenerate_all_seen = self
                        .regenerate_all
                        .load(std::sync::atomic::Ordering::SeqCst);
                    child.start_as_child();
                    debug_server::register_debug_timer_on_new_window(&mut child);
                    self.children.push(child);
                }
                Err(e) => {
                    log_error!(
                        LogCategory::Window,
                        "[Headless] Failed to create sub-HeadlessWindow: {:?}",
                        e
                    );
                }
            }
        }
        // A popup is on the display of the window that opened it, and a headless window has no display to ask.
        // When the density of this window changes (a script's `dpi_changed`), its popups change with it.
        let dpi = self.common.current_window_state().size.dpi;
        for child in &mut self.children {
            child.follow_density_of_owner(dpi);
        }
        let mut opened_by_children = Vec::new();
        let mut a_menu_closed = false;
        // The threads of a child that closed go on (or wind down) in this window, as every
        // shell hands them to a window that stays open (`common::thread_handover`).
        let mut inherited = Vec::new();
        let mut inherited_prompts = Vec::new();
        let mut closed = Vec::new();
        // With the root closed, its first open child pumps what belongs to the process (the
        // notifications, the global hotkeys), as the root did.
        let mut heir_pending = !self.is_open();
        self.children.retain_mut(|child| {
            let as_root = heir_pending && child.can_be_heir();
            heir_pending &= !as_root;
            child.pump_once(as_root);
            let child_serial = child.serial;
            for mut create in child.pending_window_creates.drain(..) {
                stamp_owner(&mut create, child_serial);
                opened_by_children.push(create);
            }
            let open = child.is_open();
            a_menu_closed |= !open && child.is_menu_window();
            if !open {
                closed.push(child.serial);
                if let Some(lw) = child.common.layout_window.as_mut() {
                    inherited.append(&mut lw.take_threads_for_heir());
                    inherited_prompts.push(lw.take_prompts_for_heir());
                }
            }
            open
        });
        let poll_was_needed = PlatformWindow::thread_poll_needed(self);
        let mut prompts_open = false;
        let adopted = self.common.layout_window.as_mut().is_some_and(|lw| {
            for prompts in inherited_prompts {
                prompts_open |= lw.adopt_prompts(prompts);
            }
            lw.adopt_handed_over_threads(inherited)
        });
        if adopted {
            PlatformWindow::sync_thread_poll_timer(self, poll_was_needed);
        }
        if prompts_open {
            PlatformWindow::sync_capability_pump_timer(self);
        }
        // Dismissing one menu window closes the entire open menu chain, including submenus.
        if a_menu_closed {
            let _ = self.dismiss_menu_windows();
        }
        // Execute picked menu callbacks in the opening window (this window or a popup child), not
        // the closed menu; resulting frames are serviced on the next turn.
        let mut picked = false;
        for child in &mut self.children {
            if !child.common.menu_picks.is_empty() {
                let _ = PlatformWindow::run_menu_picks(child);
                picked = true;
            }
        }
        if !self.common.menu_picks.is_empty() {
            let _ = PlatformWindow::run_menu_picks(self);
            picked = true;
        }
        if picked {
            self.wake();
        }
        self.pending_window_creates.extend(opened_by_children);
        self.close_owned_by(&closed);
        // The pictures of this turn, deepest window first. A window nested in a popup is in the
        // picture of the popup before that picture is in the picture of this window.
        for child in self.children.iter_mut().rev() {
            child.refresh_surface_pictures();
        }
        self.refresh_surface_pictures();
    }

    /// A popup takes the density of the window that holds it open. It keeps its logical size and paints again.
    /// Only a popup of a transient window does it: a window of the app's own is on a display of its own.
    fn follow_density_of_owner(&mut self, dpi: u32) {
        if self.common.current_window_state().size.dpi == dpi
            || crate::desktop::shell2::common::transient::mailbox_of(self.common.current_window_state())
                .is_none()
        {
            return;
        }
        self.common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dpi = dpi;
            });
        self.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
        self.wake();
    }

    /// The pictures of the surfaces of the transient windows this window holds open, for the
    /// screenshot of this window (`common::transient::collect_pictures`). Their popups published them.
    /// A popup that holds windows open itself hands what it collected on to the window it hangs from.
    /// An example is a list that hangs off a sheet.
    ///
    /// Only a window a script can ask about does it. It costs a copy of every popup frame.
    #[cfg(all(
        feature = "cpurender",
        any(feature = "debug-server", feature = "e2e-scripting")
    ))]
    fn refresh_surface_pictures(&mut self) {
        use crate::desktop::shell2::common::transient;

        if !self.publish_presented_frame {
            return;
        }
        let Some(lw) = self.common.layout_window.as_mut() else {
            return;
        };
        transient::collect_pictures(lw);
        let nested = lw.transient_windows.surface_pictures().to_vec();
        transient::publish_nested(self.common.current_window_state(), &nested);
    }

    #[cfg(not(all(
        feature = "cpurender",
        any(feature = "debug-server", feature = "e2e-scripting")
    )))]
    fn refresh_surface_pictures(&mut self) {}

    /// Requests close (via each window's close protocol) for every open child window owned by an ID
    /// in `closed`.
    fn close_owned_by(&mut self, closed: &[u64]) {
        if closed.is_empty() {
            return;
        }
        let mut asked = false;
        for child in &mut self.children {
            if child.is_open() && closed.contains(&child.common.owner_window_id) {
                PlatformWindow::request_close_by_app(child);
                asked = true;
            }
        }
        if asked {
            self.wake();
        }
    }

    /// Transfers app lifetime work (threads and open prompts) from the closed root window to the
    /// first remaining non-menu window after closing the root's menus and owned windows; returns
    /// whether any window remains.
    fn hand_over_from_closed_root(&mut self) -> bool {
        let _ = self.dismiss_menu_windows();
        self.close_owned_by(&[self.serial]);
        let Some(heir) = self.children.iter_mut().find(|c| c.can_be_heir()) else {
            return false;
        };
        if let Some(lw) = self.common.layout_window.as_mut() {
            let threads = lw.take_threads_for_heir();
            let prompts = lw.take_prompts_for_heir();
            let mut prompts_open = false;
            let poll_was_needed = PlatformWindow::thread_poll_needed(heir);
            if let Some(heir_lw) = heir.common.layout_window.as_mut() {
                prompts_open = heir_lw.adopt_prompts(prompts);
                if heir_lw.adopt_handed_over_threads(threads) {
                    PlatformWindow::sync_thread_poll_timer(heir, poll_was_needed);
                }
            }
            if prompts_open {
                PlatformWindow::sync_capability_pump_timer(heir);
            }
        }
        true
    }

    /// Returns whether this is a window-based menu (`WindowType::Menu` without a transient popup
    /// mailbox); transient popups close via their own node-owned policy.
    fn is_menu_window(&self) -> bool {
        let state = self.common.current_window_state();
        state.flags.window_type == azul_core::window::WindowType::Menu
            && crate::desktop::shell2::common::transient::mailbox_of(state).is_none()
    }

    /// Whether this window can take over the closed root's process-wide work: an open window
    /// of the app's own, not a menu or a popup (a `Menu`-type window, which closes with the
    /// window it hangs off).
    fn can_be_heir(&self) -> bool {
        self.is_open()
            && self.common.current_window_state().flags.window_type
                != azul_core::window::WindowType::Menu
    }

    /// Whether this window's loop must poll (it has timers or threads in flight): the
    /// parent's wait polls while one of its children does.
    fn wants_polling(&self) -> bool {
        self.thread_poll_timer_running
            || self
                .common
                .layout_window
                .as_ref()
                .is_some_and(|lw| !lw.timers.is_empty() || !lw.threads.is_empty())
    }

    /// A child window's start, as `run()` starts the root: its create callback, then its
    /// first layout.
    fn start_as_child(&mut self) {
        self.invoke_create_callback();
        // Retires the request the window is born with, as `run()`'s initial
        // layout does (see there).
        let initial = self.common.regen_epoch();
        if let Err(e) = self.regenerate_layout() {
            log_warn!(
                LogCategory::Layout,
                "[Headless] WARNING: a child window's initial layout failed: {}",
                e
            );
        }
        self.common.clear_regeneration_unless_reraised(initial);
    }

    /// Poll the next event from the queue.
    pub fn poll_event(&mut self) -> Option<HeadlessEvent> {
        self.event_queue.pop_front()
    }

    /// Check if the window is still "open".
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Close the window.
    pub fn close(&mut self) {
        // Close transient popups opened by this window (nested popups are hoisted into the root's
        // children).
        PlatformWindow::close_transient_windows(self);
        // WebRender's Renderer must be deinit()'d, not dropped — texture
        // deletion has to happen inside a frame. Never doing so crashed debug
        // builds on close and leaked GPU resources in release.
        self.common.deinit_renderer();
        self.is_open = false;
    }

    /// Tells all live worker threads of this window to stop together (`StoppingWorkers::stop_all`: the
    /// join handles move to the app's list). `exit_from_ui_thread` waits for them on one grace period
    /// before `std::process::exit`.
    fn shutdown_threads(&mut self) {
        let Some(lw) = self.get_layout_window_mut() else {
            return;
        };
        if lw.threads.is_empty() {
            return;
        }
        log_info!(
            LogCategory::EventLoop,
            "[Headless] terminating {} background thread(s) before exit",
            lw.threads.len(),
        );
        lw.app_services.stopping_workers.stop_all(&mut lw.threads);
        lw.thread_owners = azul_layout::managers::thread_owner::ThreadOwnerManager::default();
    }

    /// [`Self::shutdown_threads`] for this window and every child window it
    /// pumps: the threads a callback of a dialog started are joined too.
    fn shutdown_all_threads(&mut self) {
        for child in &mut self.children {
            child.shutdown_all_threads();
        }
        self.shutdown_threads();
        // The font registry's scout / builder threads (one registry for the
        // app, shared by every window) are told to stop too; the registry
        // hands out no handles to join, so this is a signal, not a join.
        if let Some(registry) = self.font_registry.as_ref() {
            registry.shutdown();
        }
    }

    // Layout

    /// Regenerate layout via `common::layout::regenerate_layout()` and rebuild
    /// `common.cpu_hit_tester` from the new layout.
    pub fn regenerate_layout_inner(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // Consume the reason tag before borrowing the layout window (see
        // CommonWindowState::request_regeneration).
        let relayout_reason = self.common.take_relayout_reason();

        let borrows = self.common.layout_borrows();
        let layout_window = borrows.layout_window.ok_or("No layout window")?;

        // Collect debug messages if debug server is enabled
        let debug_enabled = debug_server::layout_trace_enabled(&borrows.settings.shell);
        let mut debug_messages = if debug_enabled {
            Some(Vec::new())
        } else {
            None
        };

        // Call unified regenerate_layout from common module
        let result = crate::desktop::shell2::common::layout::regenerate_layout(
            layout_window,
            borrows.app_data,
            borrows.current_window_state,
            borrows.renderer_resources,
            borrows.gl_context_ptr,
            borrows.fc_cache,
            &self.font_registry,
            borrows.system_style,
            &self.icon_provider,
            &mut debug_messages,
            relayout_reason,
            borrows.settings,
            borrows.startup,
        )?;

        // Forward layout debug messages to the debug server's log queue
        if let Some(msgs) = debug_messages {
            for msg in msgs {
                debug_server::log(
                    debug_server::LogLevel::Debug,
                    LogCategory::Layout,
                    msg.message.as_str().to_string(),
                    None,
                );
            }
        }

        // Rebuild common.cpu_hit_tester so pointer and synthetic click events resolve targets;
        // cpu_backend.hit_tester is unused here.
        self.common.rebuild_cpu_hit_tester_after(&result);

        // Drain and dispatch reconciliation lifecycle events (Mount/Unmount/Update/Resize) inside
        // regenerate_layout so callers do not need a separate pump.

        // CPU-render the frame (retained compositor handles efficient resize)
        self.paint_cpu_frame();

        // Do not call request_regeneration here: frames are responses to requests (events, timers,
        // repaints), and re-requesting every frame would discard runtime CSS patches on the next
        // tick.

        Ok(result)
    }

    /// Services one owed frame from the pass result and pending flags, checking relayout-only
    /// before full `regenerate_layout()` so runtime CSS patches survive.
    fn service_frame(&mut self, tier: azul_core::events::ProcessEventResult) {
        use azul_core::events::ProcessEventResult as R;

        let tier = tier.max(self.hear_session_changes());

        // Map regenerate-tier results to a DOM rebuild request; run incremental restyle layout
        // immediately and mark relayout-only so the frame pass paints without re-laying out.
        if tier >= R::ShouldRegenerateDomCurrentWindow {
            self.common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        } else if tier == R::ShouldIncrementalRelayout {
            let mut debug_messages = None;
            match self.incremental_relayout_dispatching(
                event::IncrementalRelayout::Restyle,
                &mut debug_messages,
            ) {
                Ok(()) => self.common.request_relayout_only(),
                Err(e) => {
                    log_warn!(
                        LogCategory::Layout,
                        "[Headless] incremental relayout failed: {} - falling back to a full \
                         regeneration",
                        e
                    );
                    self.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                }
            }
        }

        let relayout_only = self.common.take_relayout_only();
        // Handle latched resize fast paths (IncrementalRelayout::Resize) on the existing StyledDom
        // rather than folding them into a restyle relayout.
        let resize_relayout = self.common.take_resize_relayout();
        let regen_requested = self.common.take_regeneration();
        let content_repaint = core::mem::take(&mut self.common.content_repaint_pending);
        // Track dirty display lists (e.g. newly registered css-id images or caret blinks) so
        // repaint_only rebuilds them.
        let display_list_dirty = self.common.display_list_dirty;

        let (res, what) = if relayout_only {
            // Layout already ran and patched the display list; clear the dirty flag rather than
            // rebuilding over the patch.
            self.common.display_list_dirty = false;
            (self.paint_laid_out(), "relayout")
        } else if regen_requested {
            let result = self.regenerate_layout();
            // An unchanged DOM reuses its layout and its display list - the
            // dirty list still owes its rebuild (macOS: "layout unchanged but
            // display_list_dirty").
            if display_list_dirty
                && matches!(
                    result,
                    Ok(crate::desktop::shell2::common::layout::LayoutRegenerateResult::LayoutUnchanged)
                )
            {
                (self.repaint_only(), "regeneration + display-list rebuild")
            } else {
                // A changed DOM built its list fresh: the flag is spent (as
                // macOS clears it after this branch).
                self.common.display_list_dirty = false;
                (result.map(|_| ()), "regeneration")
            }
        } else if resize_relayout {
            (
                self.relayout_existing_dom(event::IncrementalRelayout::Resize),
                "resize",
            )
        } else if (content_repaint || display_list_dirty)
            && !resize_relayout
            && tier <= R::ShouldUpdateDisplayListCurrentWindow
        {
            // Paint a content-only update (or dirty display list) without re-running layout; the
            // display-list diff damages changed items.
            (self.repaint_only(), "content repaint")
        } else if self
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.pending_css_dirty.is_some())
        {
            // A restyle staged CSS dirt for a layout pass: re-lay-out the existing StyledDom and
            // render without re-invoking layout().
            (self.relayout_only(), "repaint")
        } else {
            // Repaint the existing layout (e.g. transform tweens, request_repaint, or pointer moves
            // without layout impact).
            (self.paint_laid_out(), "repaint")
        };
        if let Err(e) = res {
            log_error!(
                LogCategory::Layout,
                "[Headless] Frame service ({}) failed: {}",
                what,
                e
            );
        }
    }

    /// Re-runs layout on the existing mutated `StyledDom` and renders (`ShouldIncrementalRelayout`
    /// path), avoiding `regenerate_layout()`'s equivalence short-circuit after in-place DOM
    /// mutations.
    pub fn relayout_only(&mut self) -> Result<(), String> {
        self.relayout_existing_dom(event::IncrementalRelayout::Restyle)
    }

    /// Runs [`Self::relayout_only`] with `IncrementalRelayout::Restyle` or `Resize` on the existing
    /// `StyledDom` and renders.
    fn relayout_existing_dom(&mut self, kind: event::IncrementalRelayout) -> Result<(), String> {
        let debug_enabled =
            debug_server::layout_trace_enabled(&self.common.app.settings().shell);
        let mut debug_messages = if debug_enabled {
            Some(Vec::new())
        } else {
            None
        };

        // The common method owns the finalize tail (the CPU hit-tester
        // rebuild) and the trait wrapper delivers the lifecycle events the
        // pass produced — see `PlatformWindow::incremental_relayout_dispatching`.
        self.incremental_relayout_dispatching(kind, &mut debug_messages)?;

        if let Some(msgs) = debug_messages {
            for msg in msgs {
                debug_server::log(
                    debug_server::LogLevel::Debug,
                    LogCategory::Layout,
                    msg.message.as_str().to_string(),
                    None,
                );
            }
        }

        // Same finalize tail as regenerate_layout: the CPU frame and its
        // damage (the shared hit tester was rebuilt inside
        // `incremental_relayout`).
        self.paint_cpu_frame();

        // Same as regenerate_layout_inner above: a completed frame must not
        // re-arm regeneration (see the comment there).
        Ok(())
    }

    /// Paints one frame from the current layout without running a layout pass, rebuilding a dirty
    /// display list first if needed.
    fn paint_laid_out(&mut self) -> Result<(), String> {
        self.paint_cpu_frame();
        Ok(())
    }

    /// Whether a scroll easing is running: the window owes the frame that moves it.
    fn scroll_easing_is_running(&self) -> bool {
        self.common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.scroll_manager.has_active_animations())
    }

    fn repaint_only(&mut self) -> Result<(), String> {
        if core::mem::take(&mut self.common.display_list_dirty) {
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.regenerate_display_list_for_dom(azul_core::dom::DomId { inner: 0 });
            }
        }
        self.paint_cpu_frame();
        Ok(())
    }

    /// CPU-render the frame and publish its damage: the tail every headless
    /// frame path shares (full regeneration, relayout, repaint).
    fn paint_cpu_frame(&mut self) {
        // The scroll easings (a smooth `scroll_into_view`, the glide of a key that scrolls a box) move one step before
        // the frame is painted, as in every shell. The headless window was the one frame driver that never moved
        // them: a scripted `wait` or `wait_settled` waited for a box that stayed where it began.
        let _ = self.advance_scroll_easings();
        #[cfg(feature = "cpurender")]
        {
            let ws = self.common.current_window_state();
            let width = ws.size.dimensions.width;
            let height = ws.size.dimensions.height;
            let dpi = ws.size.dpi as f32 / 96.0;
            // Skip per-frame scrollbar fade updates here so wall-clock animation does not break
            // pixel-identity comparisons between fast-scroll and full-render frames. Prepare frame
            // content (image callbacks) and refresh scrollbar thumb transforms, which are pure
            // functions of layout and scroll offsets.
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.prepare_frame_content();
                lw.refresh_scrollbar_transforms();
            }
            if let Some(lw) = self.common.layout_window.as_ref() {
                self.cpu_backend.sync_window_flags(&lw.current_window_state);
                self.cpu_backend.render_frame(
                    lw,
                    &self.common.renderer_resources,
                    width,
                    height,
                    dpi,
                );
            }
            // Publish frame and present damage onto LayoutWindow so
            // CallbackInfo::get_layout_window() exposes it to E2E assertions.
            let paint = self.cpu_backend.last_frame_damage.clone();
            let present = self.cpu_backend.last_present_damage.clone();
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.record_frame(paint, present);
            }
            // And the damage-driven framebuffer itself, for the E2E
            // `assert_damage_sound` `pixel_identity` check - as the in-process
            // runner publishes it, so a scenario green there is answerable here.
            #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
            if self.publish_presented_frame {
                if let (Some(lw), Some(frame)) = (
                    self.common.layout_window.as_ref(),
                    self.cpu_backend.last_frame.as_ref(),
                ) {
                    debug_server::e2e_set_presented_frame(lw, frame);
                }
                // A popup is a window of its own, and the frame of its parent does not hold it.
                // The screenshot of the parent paints this frame over its page
                // (`common::transient::collect_pictures`).
                if let Some(frame) = self.cpu_backend.last_frame.as_ref() {
                    let state = self.common.current_window_state();
                    if crate::desktop::shell2::common::transient::mailbox_of(state).is_some() {
                        crate::desktop::shell2::common::transient::publish_frame(
                            state,
                            frame.width(),
                            frame.height(),
                            Arc::new(frame.data().to_vec()),
                        );
                    }
                }
                // Mirror virtual renderer resource counters into debug_server for
                // assert_resource_counts.
                if let Some(lw) = self.common.layout_window.as_ref() {
                    debug_server::e2e_set_virtual_renderer(lw);
                }
            }
        }
    }

    // Event injection (for tests and debug server)

    /// Inject an event into the queue for the next poll cycle.
    ///
    /// Wakes the blocking event loop if it is sleeping on the condvar.
    pub fn inject_event(&mut self, event: HeadlessEvent) {
        self.event_queue.push_back(event);
        self.wake();
    }

    /// Inject multiple events at once.
    pub fn inject_events(&mut self, events: impl IntoIterator<Item = HeadlessEvent>) {
        self.event_queue.extend(events);
        self.wake();
    }

    /// Queues an accessibility action as if requested by a screen reader (substituting for
    /// AT-SPI/UIA/NSAccessibility buses). Applied on the next loop turn or
    /// `process_accessibility_actions()` call, not synchronously.
    pub fn inject_accessibility_action(
        &mut self,
        dom_id: azul_core::dom::DomId,
        node_id: azul_core::dom::NodeId,
        action: azul_core::dom::AccessibilityAction,
    ) {
        self.accessibility_adapter.push(dom_id, node_id, action);
        self.wake();
    }

    /// Simulates a system light/dark mode change and triggers a `RelayoutReason::ModeChange`
    /// regeneration when the window's effective theme changes. Returns `false` without dispatching
    /// or requesting a frame if the desktop theme is unchanged or the app pins its mode.
    pub fn set_system_theme(&mut self, theme: azul_core::window::DarkLightMode) -> bool {
        let Some(theme) = self.common.adopt_desktop_theme(theme) else {
            return false;
        };

        // previous_window_state is what the diff pipeline compares against to
        // decide that a ThemeChanged event fired; without this snapshot the
        // event is never determined and the callbacks never run.
        self.snapshot_window_state_baseline("headless.set_system_theme");
        self.common.write_shown_mode(theme);

        // Same shape as the HeadlessEvent arms in `run()`: pump the events the
        // state change implies and let the result speak; there is no window
        // handle here to route a result to.
        let _ = self.process_window_events(0);

        self.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::ModeChange);
        self.wake();
        true
    }

    /// Drains queued accessibility actions, routes them through
    /// `LayoutWindow::process_accessibility_action`, and dispatches mapped callbacks via
    /// `PlatformWindow::dispatch_accessibility_actions`.
    #[cfg(feature = "a11y")]
    pub fn process_accessibility_actions(&mut self) {
        let mut actions = Vec::new();
        while let Some(action) = self.accessibility_adapter.poll_action() {
            actions.push(action);
        }
        if actions.is_empty() {
            return;
        }
        self.dispatch_accessibility_actions(actions);
        // Request a redraw unconditionally: manager-only actions (focus, blur, scroll, selection)
        // return an empty affected-node map and still require a repaint.
        self.request_redraw();
    }

    /// Simulates a window resize, updating `current_window_state.size` and tagging the next
    /// `regenerate_layout()` call with `RelayoutReason::Resize`.
    pub fn simulate_resize(&mut self, width: f32, height: f32) {
        use azul_core::geom::LogicalSize;
        // Contract shape (snapshot → mutate → pass): the size diff dispatches
        // `WindowResize` exactly as a native configure does, and no live delta
        // is left behind for the validation check to flag.
        self.snapshot_window_state_baseline("headless.simulate_resize");
        self.common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions = LogicalSize { width, height };
            });
        self.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
        let _ = self.process_window_events(0);
    }

    /// Simulates the window system overriding the requested decoration mode (e.g. server-side ->
    /// client-side), updating window flags/baseline and requesting a `RefreshDom` regeneration.
    pub fn simulate_decoration_change(
        &mut self,
        decorations: azul_core::window::WindowDecorations,
        has_decorations: bool,
    ) {
        self.common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.flags.decorations = decorations;
                ws.flags.has_decorations = has_decorations;
            });
        self.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        self.wake();
    }

    /// Read the queued reason for the next `regenerate_layout()` call.
    /// Useful for asserting in tests that an event handler tagged the
    /// upcoming relayout correctly.
    pub fn pending_relayout_reason(&self) -> azul_core::callbacks::RelayoutReason {
        self.common.regeneration_reason()
    }

    /// Applies a `TextInput` event through the canonical text-input pipeline
    /// (`CallbackChange::CreateTextInput`) shared by `run()` and tests.
    fn apply_text_input_event(&mut self, text: &str) -> azul_core::events::ProcessEventResult {
        let result = self.apply_user_change(&azul_layout::callbacks::CallbackChange::CreateTextInput {
            text: text.to_string().into(),
        });
        self.finish_text_input(result)
    }

    /// A wheel `Scroll` event, as `run()` and the tests' `step()` both take it:
    /// record the delta, arm the momentum timer, then run the event pass.
    fn apply_wheel_scroll_event(
        &mut self,
        delta_x: f32,
        delta_y: f32,
    ) -> azul_core::events::ProcessEventResult {
        // Drive the physics-timer scroll path: record raw deltas against the scroll node under the
        // cursor (hover hit-test required) and let SCROLL_MOMENTUM_TIMER apply natural scrolling
        // centrally.
        let queue = if let Some(lw) = self.common.layout_window.as_mut() {
            let now = azul_core::task::Instant::from(Instant::now());
            match lw.scroll_manager.record_scroll_from_hit_test(
                delta_x,
                delta_y,
                azul_layout::managers::scroll_state::ScrollInputSource::WheelDiscrete,
                // e2e harness scrolls must stay deterministic
                // (velocity model, no wall-clock glide).
                azul_layout::managers::scroll_state::ScrollInputDevice::TestDriver,
                &lw.hover_manager,
                &azul_layout::managers::hover::InputPointId::Mouse,
                now,
            ) {
                Some((_, _, true)) => Some(lw.scroll_manager.get_input_queue()),
                _ => None,
            }
        } else {
            None
        };

        // Start the momentum timer only on the first pending
        // input (subsequent deltas are picked up by the running
        // timer via the shared ScrollInputQueue).
        if let Some(queue) = queue {
            let timer = azul_layout::scroll_timer::create_scroll_physics_timer(
                queue,
                self.common.system_style.scroll_physics.clone(),
                self.common.frame_interval_nanos(),
            );
            self.start_timer(azul_core::task::SCROLL_MOMENTUM_TIMER_ID.id, timer);
        }

        // Run the event pass immediately after queuing a wheel step so Scroll events and post-pass
        // effects match native shells.
        self.snapshot_window_state_baseline("headless.run.scroll");
        self.process_window_events(0)
    }

    /// Converts a `KeyDown` virtual keycode into its locale-independent character fallback via
    /// `VirtualKeyCode::get_lowercase` and queues a synthetic `TextInput` event.
    pub fn synthesize_character_input(&mut self, vk: VirtualKeyCode) -> Option<char> {
        let c = vk.get_lowercase()?;
        self.inject_event(HeadlessEvent::TextInput {
            text: c.to_string(),
        });
        Some(c)
    }

    /// The fingers that are on the screen now. What is different from before is told as a real screen tells it, one finger at a
    /// time (`first_finger::contact`): those that are gone lift, then the others move or land.
    pub fn inject_touch_points(&mut self, points: impl IntoIterator<Item = TouchPoint>) {
        let now_down: Vec<TouchPoint> = points.into_iter().collect();
        let were_down: Vec<TouchPoint> = self
            .common
            .current_window_state()
            .touch_state
            .touch_points
            .as_ref()
            .to_vec();
        let same = |a: &TouchPoint, b: &TouchPoint| a.seat_id == b.seat_id && a.id == b.id;
        let mut told: Vec<(TouchPhase, TouchPoint)> = were_down
            .iter()
            .filter(|was| !now_down.iter().any(|is| same(was, is)))
            .map(|was| (TouchPhase::Ended, *was))
            .collect();
        for point in now_down {
            match were_down.iter().find(|was| same(was, &point)) {
                Some(was) if *was == point => {}
                Some(_) => told.push((TouchPhase::Moved, point)),
                None => told.push((TouchPhase::Began, point)),
            }
        }
        for (phase, point) in told {
            self.touch(phase, point, MouseAfter::IsGone);
        }
        self.wake();
    }

    /// One finger, as a system that tells one at a time hands it over; the frame it owes follows at once.
    fn touch(&mut self, phase: TouchPhase, point: TouchPoint, mouse_after: MouseAfter) {
        first_finger::contact(
            self,
            &Contact {
                phase,
                point,
                on_screen: point.position,
                is: Toucher::from(point.tool_type),
                mouse_after,
                time: EventTime::Now,
            },
            "headless.touch",
            &mut |window, result| {
                if result > azul_core::events::ProcessEventResult::DoNothing {
                    window.service_frame(result);
                }
            },
        );
    }

    /// Sets the desired fullscreen transition style (slow vs. fast on macOS) on window state flags.
    pub fn set_fullscreen_mode(&mut self, mode: FullScreenMode) {
        self.common
            .update_window_state(event::WindowStateSource::App, |ws| {
                let flags = &mut ws.flags;
                flags.fullscreen_mode = mode;
                // Fold the request into the current frame state so headless callers
                // can observe the transition without a real OS event loop.
                flags.frame = match mode {
                    FullScreenMode::SlowFullScreen | FullScreenMode::FastFullScreen => {
                        WindowFrame::Fullscreen
                    }
                    FullScreenMode::SlowWindowed | FullScreenMode::FastWindowed => {
                        WindowFrame::Normal
                    }
                };
            });
    }

    /// Returns `true` if every entry of `chord` is currently active in the
    /// window's keyboard state. Use to evaluate registered accelerator
    /// shortcuts (e.g. `[Ctrl, Key(VirtualKeyCode::S)]`) on each key event.
    pub fn matches_accelerator(&self, chord: &[AcceleratorKey]) -> bool {
        self.common
            .current_window_state()
            .keyboard_state
            .matches_accelerator(chord)
    }

    /// Drive a synthetic scroll delta through [`process_system_scroll`] and
    /// return the [`ScrollResult`] for assertion in tests.
    pub fn process_system_scroll(
        &mut self,
        delta: LogicalPosition,
        hit_scrollbar: bool,
    ) -> ScrollResult {
        azul_core::window::process_system_scroll(delta, hit_scrollbar)
    }

    /// Requests a frame regeneration and wakes the loop; headless CPU rendering has no compositor
    /// repaint-only path.
    pub fn request_redraw(&mut self) {
        self.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        self.wake();
    }

    /// Signal the condvar so the blocking loop wakes up.
    fn wake(&self) {
        if let Ok(mut guard) = self.wake_mutex.lock() {
            guard.woken = true;
            self.wake_condvar.notify_one();
        }
    }

    /// Check if any timers are currently active.
    pub fn has_active_timers(&self) -> bool {
        self.common
            .layout_window
            .as_ref()
            .map_or(false, |lw| !lw.timers.is_empty())
    }

    /// Get the number of pending window creation requests.
    pub fn pending_window_count(&self) -> usize {
        self.pending_window_creates.len()
    }

    /// Invokes `WindowCreateOptions::create_callback` once after window creation and before the
    /// first layout (public so manual E2E harnesses can call it at the same lifecycle point).
    pub fn invoke_create_callback(&mut self) {
        // take, not clone: fires exactly once per window lifetime.
        let taken = core::mem::replace(
            &mut self.create_callback,
            azul_layout::callbacks::OptionCallback::None,
        );
        let Some(mut callback) = taken.into_option() else {
            return;
        };

        let app_data = self.common.app_data.clone();
        let borrows = self.prepare_callback_invocation();
        let mut app_data_ref = app_data.borrow_mut();

        let (changes, _update) = borrows.layout_window.invoke_single_callback(
            &mut callback,
            &mut *app_data_ref,
            &borrows.window_handle,
            borrows.gl_context_ptr,
            borrows.system_style.clone(),
            &azul_layout::callbacks::ExternalSystemCallbacks::rust_internal(),
            borrows.previous_window_state,
            borrows.current_window_state,
            borrows.renderer_resources,
        );

        drop(app_data_ref);
        use crate::desktop::shell2::common::event::PlatformWindow;
        for change in &changes {
            let r = self.apply_user_change(change);
            if r != azul_core::events::ProcessEventResult::DoNothing {
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            }
        }
    }

    // Blocking event loop

    /// Runs the headless event loop and blocks on a `Condvar` until the window closes:
    ///
    /// - With active timers, waits at most one frame interval (`wait_timeout`) to tick them.
    /// - Without timers, blocks indefinitely until `inject_event()`, `start_timer()`, or `wake()`
    /// signals.
    /// - If no wake source is active (no timers, threads, or debug server), logs a stderr warning
    /// once.
    pub fn run(mut self) -> Result<(), WindowError> {
        let debug_enabled = debug_server::is_debug_enabled();
        let start = Instant::now();

        log_info!(
            LogCategory::EventLoop,
            "[Headless] Entering condvar-based blocking event loop (debug={})",
            debug_enabled,
        );

        // Invoke create_callback (matching desktop shells)
        self.invoke_create_callback();

        // Initial layout satisfies the window's initial pending request after create_callback;
        // clear that initial epoch unless lifecycle callbacks re-raised it.
        log_debug!(LogCategory::Layout, "[Headless] Performing initial layout");
        let initial = self.common.regen_epoch();
        if let Err(e) = self.regenerate_layout() {
            log_warn!(
                LogCategory::Layout,
                "[Headless] WARNING: Initial layout failed: {}",
                e
            );
        }
        self.common.clear_regeneration_unless_reraised(initial);

        // Optional one-shot PNG snapshot (AZ_HEADLESS_SNAPSHOT_PATH): write the first rendered
        // frame and close the window.
        #[cfg(feature = "cpurender")]
        if let Some(path) = self
            .common
            .app
            .settings()
            .shell
            .headless_snapshot_path
            .clone()
        {
            if let Some(ref pixmap) = self.cpu_backend.last_frame {
                match pixmap.encode_png() {
                    Ok(bytes) => match std::fs::write(&path, &bytes) {
                        Ok(()) => log_info!(
                            LogCategory::Rendering,
                            "[Headless] AZ_HEADLESS_SNAPSHOT_PATH: wrote {} bytes to {}",
                            bytes.len(),
                            path,
                        ),
                        Err(e) => {
                            log_error!(LogCategory::Rendering, "[Headless] write({}): {}", path, e)
                        }
                    },
                    Err(e) => log_error!(LogCategory::Rendering, "[Headless] encode_png: {}", e),
                }
            } else {
                log_warn!(
                    LogCategory::Rendering,
                    "[Headless] AZ_HEADLESS_SNAPSHOT_PATH set but no last_frame after initial \
                     layout — ensure the app's layout callback returns a non-empty DOM",
                );
            }
            // Exit cleanly so CI/test scripts get a deterministic
            // process termination after the snapshot is written.
            self.close();
        }

        // If AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER is set, close once a frame has rendered so callers
        // can distinguish a rendered frame from a hang. Runs after the snapshot block so both flags
        // compose.
        if self.common.app.settings().shell.exit_after_first_frame {
            #[cfg(feature = "cpurender")]
            let rendered = self.cpu_backend.last_frame.is_some();
            #[cfg(not(feature = "cpurender"))]
            let rendered = false;

            if rendered {
                log_info!(
                    LogCategory::Rendering,
                    "[Headless] AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER: a frame rendered, exiting 0",
                );
                self.close();
            } else {
                // Do not close: keep the loop running so the caller's timeout signals that no frame
                // rendered.
                log_warn!(
                    LogCategory::Rendering,
                    "[Headless] AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER set but NO frame has rendered \
                     — not exiting, so the caller's timeout reports this as the failure it is",
                );
            }
        }

        let mut warned_no_wake_sources = false;

        // A global-hotkey press simulated from another thread (a test, the
        // e2e runner) signals this loop's condvar instead of waiting for the
        // 60 Hz poll: with the waker attached, `needs_loop_polling` is false.
        if let Some(hotkeys) = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.global_hotkeys.shared().clone())
        {
            let condvar = self.wake_condvar.clone();
            let mutex = self.wake_mutex.clone();
            hotkeys.attach_loop_waker(
                Arc::new(move || {
                    if let Ok(mut guard) = mutex.lock() {
                        guard.woken = true;
                        condvar.notify_one();
                    }
                }),
                false,
            );
        }
        // Attach wake callbacks for queued debug-server requests and worker exit requests (AZ_E2E).
        #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
        {
            let condvar = self.wake_condvar.clone();
            let mutex = self.wake_mutex.clone();
            azul_layout::e2e::add_debug_request_waker(Arc::new(move || {
                if let Ok(mut guard) = mutex.lock() {
                    guard.woken = true;
                    condvar.notify_one();
                }
            }));
        }

        // End the process on this UI thread after joining window threads when a worker requests
        // exit.
        let exit_request = &crate::desktop::shell2::common::process_exit::EXIT_REQUEST;
        exit_request.loop_takes_requests();

        // Keep the app alive until its last unowned window closes (unowned secondary windows
        // outlive the root).
        let mut root_handed_over = false;
        loop {
            if exit_request.requested().is_some() {
                break;
            }
            if self.is_open() {
                self.pump_once(true);
            }

            // Phase 3 + 4: spawn and pump child windows
            self.pump_children();

            // Once the root closes, hand off shared work to a remaining window or exit if none
            // remain.
            if !self.is_open() {
                if !root_handed_over {
                    root_handed_over = true;
                    if !self.hand_over_from_closed_root() {
                        break;
                    }
                    // The owned windows asked to close run their close protocol now.
                    continue;
                }
                if self.children.is_empty() && self.pending_window_creates.is_empty() {
                    break;
                }
            }
            let root_open = self.is_open();

            // Phase 5: condvar-based wait
            let has_timers = root_open
                && self
                    .common
                    .layout_window
                    .as_ref()
                    .map_or(false, |lw| !lw.timers.is_empty());
            let root_threads = root_open && self.thread_poll_timer_running;
            // A registered global hotkey on the simulation: a press parked from
            // outside a callback (a test thread) has no way to signal the
            // condvar, so the wait below polls while one is registered.
            let has_hotkeys = crate::desktop::global_hotkey::needs_loop_polling();
            // A scroll easing moves with the frames: the loop wakes once per frame while one runs.
            let easing = root_open && self.scroll_easing_is_running();
            let has_wake_sources = has_timers
                || root_threads
                || has_hotkeys
                || easing
                || debug_enabled
                || !self.children.is_empty();

            if !has_wake_sources && !warned_no_wake_sources {
                warned_no_wake_sources = true;
                eprintln!(
                    "[azul] HeadlessWindow: no timers, threads, or debug server active. The event \
                     loop will block indefinitely on a condvar (same as a desktop window nobody \
                     interacts with). Set AZ_DEBUG=1 to enable the debug server, or inject events \
                     via inject_event()."
                );
            }

            // How often the loop re-checks while timers or threads are
            // active: once per frame of this window (its monitor's refresh
            // rate, 60 Hz when there is no monitor - the headless default).
            let poll_interval = self.common.frame_interval();

            // Lock, then wait — but only if no wake is already pending.
            let mut guard = self.wake_mutex.lock().unwrap();

            // Poll periodically while background threads are running because workers cannot signal
            // this condvar directly.
            if guard.woken {
                // If a wake arrived during this turn's processing (e.g. a timer callback injected
                // an event or requested a redraw), clear the flag and loop again without waiting.
                guard.woken = false;
            } else if has_timers
                || root_threads
                || has_hotkeys
                || easing
                || self.children.iter().any(HeadlessWindow::wants_polling)
            {
                // Poll once per frame when threads, simulated hotkeys, or polling child windows are
                // active; otherwise wait until the next timer deadline (at least one frame
                // interval) so idle debug polls do not wake at 60 Hz.
                let children_poll = self.children.iter().any(HeadlessWindow::wants_polling);
                let wait = if root_threads || has_hotkeys || easing || children_poll {
                    poll_interval
                } else {
                    let get_time = azul_layout::callbacks::ExternalSystemCallbacks::rust_internal()
                        .get_system_time_fn;
                    self.common
                        .layout_window
                        .as_ref()
                        .and_then(|lw| lw.time_until_next_timer_ms(&get_time))
                        .map_or(poll_interval, |ms| {
                            poll_interval.max(std::time::Duration::from_millis(ms))
                        })
                };
                let _r = self
                    .wake_condvar
                    .wait_timeout_while(guard, wait, |ws| !ws.woken);
            } else {
                // No timers → block indefinitely until woken
                let _r = self.wake_condvar.wait_while(guard, |ws| !ws.woken);
            }
        }

        log_info!(
            LogCategory::EventLoop,
            "[Headless] Event loop finished (elapsed: {:.1}s)",
            start.elapsed().as_secs_f64()
        );

        // Honor worker exit requests (e.g. AZ_E2E verdicts) on the UI thread after joining all
        // window threads.
        if let Some(code) = exit_request.requested() {
            self.shutdown_all_threads();
            crate::desktop::shell2::run::exit_from_ui_thread(
                code,
                &self.common.undo_manager.services().stopping_workers,
            );
        }

        // Handle termination behavior (same as every platform run()).
        match self.config.termination_behavior {
            AppTerminationBehavior::EndProcess => {
                // Tell every worker to stop; exit_from_ui_thread() waits for them (up to the
                // exit grace) before process::exit, which would otherwise run the destructors of
                // the libraries a worker is still inside (and trigger ThreadSanitizer leak
                // reports).
                self.shutdown_all_threads();
                // Through the run module's exit: the debug server's thread
                // stops first and an instrumented build's profile is written.
                crate::desktop::shell2::run::exit_from_ui_thread(
                    0,
                    &self.common.undo_manager.services().stopping_workers,
                );
            }
            AppTerminationBehavior::ReturnToMain => { /* return normally */ }
            AppTerminationBehavior::RunForever => { /* all windows closed */ }
        }

        Ok(())
    }
}

// PlatformWindow trait implementation

impl PlatformWindow for HeadlessWindow {
    /// Nobody sees a headless window. It answers as a desktop does, so that a scene goes on as it would there.
    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        WindowMove::BySystem
    }

    /// A headless window plays no sound and no haptic: the `SoundManager` records the requests
    /// (`assert_sound`) and the drain marks them `skipped:headless`.
    fn plays_system_sounds(&self) -> bool {
        false
    }

    fn write_clipboard_copy(&mut self, copy: &ClipboardCopy) -> Published {
        let says = self.clipboard_says.at_once;
        match says {
            Published::Refused => return Published::Refused,
            Published::Done | Published::Unmarked | Published::NotKnown | Published::NotYet(_) => {}
        }
        self.clipboard
            .lock()
            .map_or(Published::Refused, |mut held| {
                *held = Some(copy.payload().clone());
                says
            })
    }

    fn copy_outcome(
        &self,
        _receipt: azul_layout::managers::clipboard::CopyReceipt,
    ) -> Published {
        self.clipboard_says.later
    }

    fn read_clipboard_payload(&mut self) -> Option<ClipboardPayload> {
        self.clipboard.lock().ok()?.clone()
    }

    /// Marks all other windows sharing this app's generation counter to rebuild on their next
    /// `HeadlessWindow::pump_once` turn.
    fn request_regeneration_all_windows(&mut self) {
        self.regenerate_all_seen = self
            .regenerate_all
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
    }

    fn regenerate_layout_once(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // The single pass. The bounded lifecycle loop lives in the trait
        // default `regenerate_layout`, which is what frame paths call.
        self.regenerate_layout_inner()
    }

    /// The recording backend (`common::webview::HeadlessWebViews`): no
    /// browser - a test or a scenario plays the page's part.
    fn webview_backend(
        &mut self,
    ) -> Option<&mut dyn crate::desktop::shell2::common::webview::WebViewBackend> {
        Some(&mut self.webviews)
    }

    // 28 getter/setter methods generated by macro — identical to all other platforms
    impl_platform_window_getters!(common);

    fn get_raw_window_handle(&self) -> RawWindowHandle {
        RawWindowHandle::Unsupported
    }

    fn prepare_callback_invocation(&mut self) -> event::InvokeSingleCallbackBorrows<'_> {
        let borrows = self.common.layout_borrows();

        event::InvokeSingleCallbackBorrows {
            layout_window: borrows
                .layout_window
                .expect("Layout window must exist for callback invocation"),
            window_handle: RawWindowHandle::Unsupported,
            gl_context_ptr: borrows.gl_context_ptr,
            fc_cache_clone: (**borrows.fc_cache).clone(),
            system_style: borrows.system_style.clone(),
            previous_window_state: borrows.previous_window_state,
            current_window_state: borrows.current_window_state,
            renderer_resources: borrows.renderer_resources,
        }
    }

    // Timer Management — condvar wakes the loop when timers change

    fn start_timer(&mut self, timer_id: usize, timer: azul_layout::timer::Timer) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .insert(azul_core::task::TimerId { id: timer_id }, timer);
        }
        self.wake(); // transition condvar from indefinite to timed wait
    }

    fn stop_timer(&mut self, timer_id: usize) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .remove(&azul_core::task::TimerId { id: timer_id });
        }
    }

    fn start_thread_poll_timer(&mut self) {
        self.thread_poll_timer_running = true;
    }

    fn stop_thread_poll_timer(&mut self) {
        self.thread_poll_timer_running = false;
    }

    fn add_threads(
        &mut self,
        threads: BTreeMap<azul_core::task::ThreadId, azul_layout::thread::Thread>,
    ) {
        if let Some(lw) = self.common.layout_window.as_mut() {
            for (id, thread) in threads {
                lw.threads.insert(id, thread);
            }
        }
        if !self.thread_poll_timer_running {
            self.start_thread_poll_timer();
        }
    }

    fn remove_threads(&mut self, thread_ids: &BTreeSet<azul_core::task::ThreadId>) {
        if let Some(lw) = self.common.layout_window.as_mut() {
            for id in thread_ids {
                drop(lw.remove_thread(id));
            }
            if lw.threads.is_empty() {
                self.stop_thread_poll_timer();
            }
        }
    }

    fn queue_window_create(&mut self, options: WindowCreateOptions) {
        self.pending_window_creates.push(options);
    }

    /// Spawns a menu as a child `HeadlessWindow` (`azul-menu`) pumped by `pump_children` at origin
    /// (0, 0); picked items execute in the opening window via `menu_picks`.
    fn show_menu_from_callback(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        let options = crate::desktop::menu::show_menu(
            menu.clone(),
            self.common.system_style.clone(),
            Some(azul_layout::placement::WindowToScreen::new(
                azul_layout::placement::ScreenPoint::new(0.0, 0.0),
                1.0,
            )),
            anchor,
            Some(position),
            None,
            self.common.menu_picks.clone(),
        );
        self.pending_window_creates.push(options);
        self.wake();
    }

    /// Dismisses all open child menu windows in this window's menu chain (including submenus).
    fn dismiss_menu_windows(&mut self) -> bool {
        let mut any = false;
        for child in &mut self.children {
            if child.is_open() && child.is_menu_window() {
                child.close();
                any = true;
            }
        }
        self.children.retain(HeadlessWindow::is_open);
        any
    }

    /// Immediately runs event passes for child popups that received forwarded keys from this owner
    /// window.
    fn deliver_forwarded_keys(&mut self) {
        use azul_core::events::ProcessEventResult as R;
        for child in &mut self.children {
            if !child.is_open()
                || !crate::desktop::shell2::common::transient::has_forwarded_keys(
                    child.common.current_window_state(),
                )
            {
                continue;
            }
            let r = child.process_window_events(0);
            if r == R::ShouldRegenerateDomAllWindows {
                child.request_regeneration_all_windows();
            }
            if r != R::DoNothing {
                child.service_frame(r);
            }
        }
    }

    fn show_tooltip_window(&mut self, tip: &azul_layout::tooltip::TooltipView) {
        // No surface to show it on: what a scenario asks for is in the layout window's manager.
        self.note_tooltip(format!("show {}", tip.text.as_str()));
    }

    fn fade_tooltip_window(&mut self, _opacity: f32) {}

    fn hide_tooltip_window(&mut self) {
        self.note_tooltip("hide".to_string());
    }

    fn window_follows_position_changes(&self) -> bool {
        // Headless windows have no platform position; tear-off drags track the pointer
        // arithmetically like a Wayland popup.
        false
    }

    fn sync_window_state(&mut self) {
        // No native window to synchronise, so there is no OS-sync baseline to
        // diff either (`os_synced_state` stays `None`).
    }
}

// Tests

#[cfg(test)]
mod tests {
    use super::*;

    fn make_stub() -> HeadlessWindow {
        use azul_core::icon::{IconProviderHandle, SharedIconProvider};
        let fc_cache = Arc::new(FcFontCache::default());
        let app_data = Arc::new(RefCell::new(RefAny::new(())));
        let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());
        HeadlessWindow::new(
            WindowCreateOptions::default(),
            app_data,
            event::SharedUndoManager::new(),
            AppConfig::default(),
            icon_provider,
            fc_cache,
            None,
        )
        .unwrap()
    }

    #[test]
    fn test_stub_window_creation() {
        let window = make_stub();
        assert!(window.is_open());
    }

    // Pure-Rust damage harness driving HeadlessWindow state changes and checking FrameDamage and
    // display-list output (`cargo test -p azul-dll damage_ -- --nocapture`).

    use azul_core::{
        callbacks::{LayoutCallback, LayoutCallbackInfo},
        dom::Dom,
        geom::LogicalSize,
        refany::OptionRefAny,
    };
    use azul_layout::solver3::display_list::DisplayListItem;

    /// Minimal app state the harness layout callback reads.
    #[derive(Debug, Clone)]
    struct UiState {
        label: String,
    }

    /// Minimal layout callback (`<body><div>{label}</div></body>`) for stable-position text-change
    /// tests.
    extern "C" fn harness_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let label = data
            .downcast_ref::<UiState>()
            .map(|s| s.label.clone())
            .unwrap_or_default();
        Dom::create_body().with_child(Dom::create_div().with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper(label.as_str()),
        ))
    }

    /// Embedded test font avoiding system fontconfig scans so glyph metrics stay deterministic with
    /// zero disk access.
    const HARNESS_FONT: &[u8] =
        include_bytes!("../../../../tests/fonts/InstrumentSerif-Regular.ttf");

    /// Parses [`HARNESS_FONT`] directly into the window's `FontManager` so text shapes with an
    /// empty `FcFontCache` and no system-font scan (generic family expansion and ASCII fallback
    /// skip empty caches, whereas the loaded-font glyph probe finds the font).
    fn inject_harness_font(window: &HeadlessWindow) {
        use azul_layout::text3::default::font_ref_from_bytes;
        let font_ref = match font_ref_from_bytes(HARNESS_FONT, 0, false) {
            Some(f) => f,
            None => return,
        };
        if let Some(lw) = window.common.layout_window.as_ref() {
            lw.font_manager
                .insert_font(rust_fontconfig::FontId::new(), font_ref);
        }
    }

    fn make_window_with(
        state: &Arc<RefCell<RefAny>>,
        cb: azul_core::callbacks::LayoutCallbackType,
    ) -> HeadlessWindow {
        make_window_sized(state, cb, 400.0, 300.0)
    }

    /// Builds a headless window at an explicit viewport size (avoiding the 400x300 default that
    /// triggers responsive mobile layouts).
    fn make_window_sized(
        state: &Arc<RefCell<RefAny>>,
        cb: azul_core::callbacks::LayoutCallbackType,
        width: f32,
        height: f32,
    ) -> HeadlessWindow {
        use azul_core::icon::{IconProviderHandle, SharedIconProvider};
        // Empty cache → NO system-font scan / disk access. The deterministic
        // embedded font is injected into the FontManager below (see
        // `inject_harness_font` for why the cache route doesn't work).
        let fc_cache = Arc::new(FcFontCache::default());
        let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());
        let mut opts = WindowCreateOptions::default();
        opts.window_state.layout_callback = LayoutCallback {
            cb,
            ctx: OptionRefAny::None,
        };
        opts.window_state.size.dimensions = LogicalSize::new(width, height);
        let window = HeadlessWindow::new(
            opts,
            state.clone(),
            event::SharedUndoManager::new(),
            AppConfig::default(),
            icon_provider,
            fc_cache,
            None,
        )
        .unwrap();
        inject_harness_font(&window);
        window
    }

    fn make_harness_window(state: &Arc<RefCell<RefAny>>) -> HeadlessWindow {
        make_window_with(state, harness_layout)
    }

    /// Total area of a FrameDamage (None for Full = unbounded, 0.0 for None).
    fn damage_area(d: &FrameDamage) -> Option<f32> {
        match d {
            FrameDamage::None => Some(0.0),
            FrameDamage::Full => None,
            FrameDamage::Rects(rs) => Some(rs.iter().map(|r| r.size.width * r.size.height).sum()),
        }
    }

    /// State + layout for a non-text colored box (isolates the damage system
    /// from text-shaping generation bugs).
    #[derive(Debug, Clone)]
    struct BoxState {
        red: bool,
    }

    extern "C" fn harness_layout_box(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let red = data
            .downcast_ref::<BoxState>()
            .map(|s| s.red)
            .unwrap_or(false);
        let color = if red {
            ColorU {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            }
        } else {
            ColorU {
                r: 0,
                g: 0,
                b: 255,
                a: 255,
            }
        };
        let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(color)].into();
        Dom::create_body().with_child(
            Dom::create_div().with_css_props(
                vec![
                    CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(100.0))),
                    CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(50.0))),
                    CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                ]
                .into(),
            ),
        )
    }

    /// Ribbon-like row layout with a left group, flex spacer, two right-aligned groups (moving by
    /// the full width delta), and a centered label (moving by half).
    extern "C" fn harness_layout_ribbon(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions as C,
            props::{
                basic::color::ColorU,
                layout::{
                    dimensions::{LayoutHeight, LayoutWidth},
                    flex::{LayoutFlexDirection, LayoutFlexGrow},
                },
                property::CssProperty,
                style::{
                    background::{StyleBackgroundContent, StyleBackgroundContentVec},
                    text::StyleTextAlign,
                },
            },
        };

        let label = data
            .downcast_ref::<UiState>()
            .map(|s| s.label.clone())
            .unwrap_or_default();
        let bg = |r: u8, g: u8, b: u8| -> StyleBackgroundContentVec {
            vec![StyleBackgroundContent::Color(ColorU { r, g, b, a: 255 })].into()
        };
        let group = |color: StyleBackgroundContentVec, text: &str| {
            Dom::create_div()
                .with_css_props(
                    vec![
                        C::simple(CssProperty::width(LayoutWidth::px(90.0))),
                        C::simple(CssProperty::height(LayoutHeight::px(40.0))),
                        C::simple(CssProperty::background_content(color)),
                    ]
                    .into(),
                )
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    text,
                ))
        };
        let spacer = Dom::create_div().with_css_props(
            vec![C::simple(CssProperty::flex_grow(
                LayoutFlexGrow::const_new(1),
            ))]
            .into(),
        );
        let row = Dom::create_div()
            .with_css_props(
                vec![
                    C::simple(CssProperty::flex_direction(LayoutFlexDirection::Row)),
                    C::simple(CssProperty::height(LayoutHeight::px(44.0))),
                ]
                .into(),
            )
            .with_child(group(bg(200, 60, 60), "Clip"))
            .with_child(spacer)
            .with_child(group(bg(60, 160, 60), "Font"))
            .with_child(group(bg(60, 60, 200), "Layout"));
        let centered = Dom::create_div()
            .with_css_props(vec![C::simple(CssProperty::text_align(StyleTextAlign::Center))].into())
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                label.as_str(),
            ));
        Dom::create_body().with_child(row).with_child(centered)
    }

    /// Verifies that incremental resizes of a multi-mover row stay pixel-identical to fresh full
    /// renders across odd step widths.
    #[test]
    fn ribbon_row_stays_pixel_true_across_incremental_resizes() {
        use azul_core::geom::LogicalSize;
        let state = Arc::new(RefCell::new(RefAny::new(UiState {
            label: "centered caption".to_string(),
        })));
        let mut window = make_window_sized(&state, harness_layout_ribbon, 800.0, 240.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let mut prev_w = 800.0f32;
        // Odd step: fractional centered deltas + non-integral mover deltas.
        for w in [793.0f32, 786.0, 779.0, 772.0, 765.0] {
            let full = window.common.request_regeneration_for_resize(
                LogicalSize::new(prev_w, 240.0),
                LogicalSize::new(w, 240.0),
            );
            window
                .common
                .update_window_state(event::WindowStateSource::Os, |ws| {
                    ws.size.dimensions = LogicalSize::new(w, 240.0);
                });
            if full {
                window.regenerate_layout().expect("regen");
            } else {
                let _ = window.common.take_relayout_only();
                window.relayout_only().expect("relayout");
            }
            let incr = window
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("incremental frame")
                .clone_pixmap();

            // Fresh window at the same size = ground truth.
            let fresh_state = Arc::new(RefCell::new(RefAny::new(UiState {
                label: "centered caption".to_string(),
            })));
            let mut fresh = make_window_sized(&fresh_state, harness_layout_ribbon, w, 240.0);
            fresh.regenerate_layout().expect("fresh layout");
            let full_frame = fresh
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("fresh frame")
                .clone_pixmap();

            assert_eq!(incr.width(), full_frame.width(), "width at {w}");
            let (a, b) = (incr.data(), full_frame.data());
            let mut diffs = 0usize;
            let mut first: Option<(u32, u32)> = None;
            for i in (0..a.len().min(b.len())).step_by(4) {
                if a[i] != b[i] || a[i + 1] != b[i + 1] || a[i + 2] != b[i + 2] {
                    diffs += 1;
                    if first.is_none() {
                        let px = (i / 4) as u32;
                        first = Some((px % incr.width(), px / incr.width()));
                    }
                }
            }
            assert_eq!(
                diffs, 0,
                "step to {w}: incremental frame differs from fresh in {diffs} px,                  first at {first:?} — stale band (the live flapping/merge symptom)"
            );
            prev_w = w;
        }
    }

    /// Verifies that incremental resize sweeps across the `Ribbon` widget's tiling thresholds stay
    /// bit-identical to fresh full renders at every width.
    #[test]
    fn real_ribbon_resize_sweep_matches_fresh_at_every_step() {
        use azul_core::geom::LogicalSize;
        use azul_layout::widgets::ribbon::{
            Ribbon, RibbonButton, RibbonColumn, RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec,
        };

        fn tabs() -> RibbonTabVec {
            let col = |a: (&str, &str), b: (&str, &str)| {
                RibbonItem::Column(
                    RibbonColumn::new()
                        .with_item(RibbonItem::SmallButton(RibbonButton::new(
                            a.0.into(),
                            a.1.into(),
                        )))
                        .with_item(RibbonItem::SmallButton(RibbonButton::new(
                            b.0.into(),
                            b.1.into(),
                        ))),
                )
            };
            let home =
                RibbonTab::new("HOME".into())
                    .with_group(
                        RibbonGroup::new("Clipboard".into())
                            .with_item(RibbonItem::LargeButton(RibbonButton::new(
                                "content_paste".into(),
                                "Paste".into(),
                            )))
                            .with_item(col(("content_cut", "Cut"), ("content_copy", "Copy"))),
                    )
                    .with_group(
                        RibbonGroup::new("Font".into())
                            .with_item(col(("format_bold", "Bold"), ("format_italic", "Italic")))
                            .with_item(col(
                                ("format_underlined", "Underline"),
                                ("format_color_text", "Color"),
                            )),
                    )
                    .with_group(RibbonGroup::new("Styles".into()).with_item(
                        RibbonItem::LargeButton(RibbonButton::new("style".into(), "Styles".into())),
                    ));
            RibbonTabVec::from_vec(vec![
                home,
                RibbonTab::new("INSERT".into()).with_group(
                    RibbonGroup::new("Preview".into()).with_item(RibbonItem::LargeButton(
                        RibbonButton::new("layers".into(), "Insert".into()),
                    )),
                ),
                RibbonTab::new("LAYOUT".into()).with_group(
                    RibbonGroup::new("Preview".into()).with_item(RibbonItem::LargeButton(
                        RibbonButton::new("layers".into(), "Layout".into()),
                    )),
                ),
            ])
        }
        extern "C" fn layout_real_ribbon(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
            Dom::create_body().with_child(tabs_dom())
        }
        fn tabs_dom() -> Dom {
            Ribbon::new(tabs()).with_active_tab(0).dom()
        }

        let state = Arc::new(RefCell::new(RefAny::new(0usize)));
        let mut window = make_window_sized(&state, layout_real_ribbon, 900.0, 260.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let mut prev_w = 900.0f32;
        // Odd 13px steps: fractional group re-tiling + label re-centering at
        // every step, crossing the widths where groups compress.
        let mut w = 887.0f32;
        while w >= 614.0 {
            let full = window.common.request_regeneration_for_resize(
                LogicalSize::new(prev_w, 260.0),
                LogicalSize::new(w, 260.0),
            );
            window
                .common
                .update_window_state(event::WindowStateSource::Os, |ws| {
                    ws.size.dimensions = LogicalSize::new(w, 260.0);
                });
            if full {
                window.regenerate_layout().expect("regen");
            } else {
                let _ = window.common.take_relayout_only();
                window.relayout_only().expect("relayout");
            }
            let incr = window
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("incremental frame")
                .clone_pixmap();

            let fresh_state = Arc::new(RefCell::new(RefAny::new(0usize)));
            let mut fresh = make_window_sized(&fresh_state, layout_real_ribbon, w, 260.0);
            fresh.regenerate_layout().expect("fresh layout");
            let full_frame = fresh
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("fresh frame")
                .clone_pixmap();

            assert_eq!(incr.width(), full_frame.width(), "width at {w}");
            let (a, b) = (incr.data(), full_frame.data());
            let mut diffs = 0usize;
            let mut first: Option<(u32, u32)> = None;
            for i in (0..a.len().min(b.len())).step_by(4) {
                if a[i] != b[i] || a[i + 1] != b[i + 1] || a[i + 2] != b[i + 2] {
                    diffs += 1;
                    if first.is_none() {
                        let px = (i / 4) as u32;
                        first = Some((px % incr.width(), px / incr.width()));
                    }
                }
            }
            assert_eq!(
                diffs, 0,
                "REAL ribbon diverges from fresh render at width {w}: {diffs} px, first {first:?} \
                 — the live 'merge' class (patched-DL under-damage)"
            );
            prev_w = w;
            w -= 13.0;
        }
    }

    /// Like [`make_window_sized`], but keeps the system font cache for tests reproducing live font
    /// metrics (e.g. Liberation Sans).
    fn make_window_sized_real_fonts(
        state: &Arc<RefCell<RefAny>>,
        cb: azul_core::callbacks::LayoutCallbackType,
        width: f32,
        height: f32,
    ) -> HeadlessWindow {
        use azul_core::icon::{IconProviderHandle, SharedIconProvider};
        let fc_cache = Arc::new(FcFontCache::build());
        let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());
        let mut opts = WindowCreateOptions::default();
        opts.window_state.layout_callback = LayoutCallback {
            cb,
            ctx: OptionRefAny::None,
        };
        opts.window_state.size.dimensions = LogicalSize::new(width, height);
        HeadlessWindow::new(
            opts,
            state.clone(),
            event::SharedUndoManager::new(),
            AppConfig::default(),
            icon_provider,
            fc_cache,
            None,
        )
        .unwrap()
    }

    /// Verifies that 1px and half-pixel incremental resize sweeps across a 9-tab ribbon with
    /// Liberation Sans keep multi-word tab labels ("PAGE LAYOUT") on one line, and show no group
    /// caption.
    #[test]
    fn azwriter_ribbon_resize_sweep_keeps_tabs_one_line_and_shows_no_group_caption() {
        use azul_core::{
            dom::{DomId, DomNodeId, NodeId, NodeType},
            geom::LogicalSize,
        };
        use azul_layout::widgets::ribbon::{
            Ribbon, RibbonAppButton, RibbonButton, RibbonColumn, RibbonGroup, RibbonItem,
            RibbonTab, RibbonTabVec,
        };

        const TAB_LABELS: &[&str] = &[
            "HOME",
            "INSERT",
            "DESIGN",
            "PAGE LAYOUT",
            "REFERENCES",
            "MAILINGS",
            "REVIEW",
            "VIEW",
        ];
        const GROUP_NAMES: &[&str] = &["Clipboard", "Font", "Paragraph"];

        extern "C" fn layout_azwriter_ribbon(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
            use azul_css::{
                dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
                props::{
                    basic::font::{StyleFontFamily, StyleFontFamilyVec},
                    property::CssProperty,
                },
            };
            let col = |labels: [&str; 3]| {
                RibbonItem::Column(labels.into_iter().fold(RibbonColumn::new(), |c, l| {
                    c.with_item(RibbonItem::SmallButton(RibbonButton::new(
                        "content_cut".into(),
                        l.into(),
                    )))
                }))
            };
            let home =
                RibbonTab::new("HOME".into())
                    .with_group(RibbonGroup::new("Clipboard".into()).with_item(col([
                        "Cut",
                        "Copy",
                        "Format Painter",
                    ])))
                    .with_group(
                        RibbonGroup::new("Font".into()).with_item(col(["Grow", "Shrink", "Clear"])),
                    )
                    .with_group(RibbonGroup::new("Paragraph".into()).with_item(col([
                        "Bullets",
                        "Numbering",
                        "Sort",
                    ])))
                    .with_group(RibbonGroup::new("Styles".into()).with_item(
                        RibbonItem::LargeButton(RibbonButton::new("style".into(), "Styles".into())),
                    ));
            let mut tabs = vec![home];
            for label in [
                "INSERT",
                "DESIGN",
                "PAGE LAYOUT",
                "REFERENCES",
                "MAILINGS",
                "REVIEW",
                "VIEW",
            ] {
                tabs.push(RibbonTab::new(label.into()).with_group(
                    RibbonGroup::new("Preview".into()).with_item(RibbonItem::LargeButton(
                        RibbonButton::new("layers".into(), label.into()),
                    )),
                ));
            }
            let mut ribbon = Ribbon::new(RibbonTabVec::from_vec(tabs))
                .with_app_button(RibbonAppButton::new("FILE".into()));
            // Append the pinned font family onto the resolved theme container style.
            let mut v = ribbon.style.resolved_container_style().as_slice().to_vec();
            v.push(CssPropertyWithConditions::simple(
                CssProperty::const_font_family(StyleFontFamilyVec::from_vec(vec![
                    StyleFontFamily::System("Liberation Sans".into()),
                ])),
            ));
            ribbon.style.container_style =
                azul_css::dynamic_selector::OptionCssPropertyWithConditionsVec::Some(
                    CssPropertyWithConditionsVec::from_vec(v),
                );
            Dom::create_body().with_child(ribbon.dom_desktop())
        }

        fn lw_of(window: &HeadlessWindow) -> &azul_layout::window::LayoutWindow {
            window.common.layout_window.as_ref().expect("layout window")
        }
        // Labels are `<p>`-wrapped text: the text node has no rect of its
        // own; wrap + centering are read off the text3 UnifiedLayout of the
        // wrapping `<p>` and its box rect.
        fn find_text_node(window: &HeadlessWindow, needle: &str) -> Option<usize> {
            let lw = lw_of(window);
            let result = lw.layout_results.get(&DomId::ROOT_ID)?;
            let node_data = result.styled_dom.node_data.as_container();
            (0..node_data.len()).find(|i| {
                matches!(
                    node_data[NodeId::new(*i)].get_node_type(),
                    NodeType::Text(s) if s.as_ref().as_str() == needle
                )
            })
        }
        fn parent_of(window: &HeadlessWindow, child: usize) -> Option<NodeId> {
            let lw = lw_of(window);
            let result = lw.layout_results.get(&DomId::ROOT_ID)?;
            let hier = result.styled_dom.node_hierarchy.as_container();
            hier[NodeId::new(child)].parent_id()
        }
        fn rect_of(window: &HeadlessWindow, i: NodeId) -> Option<azul_core::geom::LogicalRect> {
            let id = DomNodeId {
                dom: DomId::ROOT_ID,
                node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(i)),
            };
            lw_of(window).get_node_layout_rect(id)
        }

        let state = Arc::new(RefCell::new(RefAny::new(0usize)));
        let mut window =
            make_window_sized_real_fonts(&state, layout_azwriter_ribbon, 1000.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        // Box-level checks: a wrapped tab label doubles its <p> height, and a de-centered caption
        // fails to span its footer.
        let base_h: Vec<f32> = TAB_LABELS
            .iter()
            .map(|l| {
                let i = find_text_node(&window, l).unwrap_or_else(|| panic!("tab {l} @1000"));
                let p = parent_of(&window, i).expect("tab <p>");
                rect_of(&window, p).expect("tab <p> rect").size.height
            })
            .collect();

        let check = |window: &HeadlessWindow, w: f32| {
            for (k, l) in TAB_LABELS.iter().enumerate() {
                let i = find_text_node(window, l)
                    .unwrap_or_else(|| panic!("tab '{l}' vanished at w={w}"));
                let p = parent_of(window, i).expect("tab <p>");
                let r =
                    rect_of(window, p).unwrap_or_else(|| panic!("tab '{l}' has no box at w={w}"));
                assert!(
                    r.size.height <= base_h[k] * 1.5,
                    "tab '{l}' WRAPPED at w={w}: <p> height {:.2} vs one-line {:.2} — the live \
                     PAGE-LAYOUT symptom (resize-path line break diverges from fresh layout)",
                    r.size.height,
                    base_h[k]
                );
            }
            // a group has no caption row (owner mark, bc25671d8e): the names of the groups are no text of the ribbon
            for l in GROUP_NAMES {
                assert!(
                    find_text_node(window, l).is_none(),
                    "group name '{l}' is on the ribbon at w={w}: a group has no caption"
                );
            }
        };
        check(&window, 1000.0);

        // Four lattices: integer down/up, half-pixel down/up. ~1600 resize
        // steps total, every one through the production resize decision.
        let phases: [(f32, f32, f32); 4] = [
            (999.0, 600.0, -1.0),
            (601.0, 1000.0, 1.0),
            (999.5, 600.5, -1.0),
            (601.5, 999.5, 1.0),
        ];
        let mut prev_w = 1000.0f32;
        for (start, end, step) in phases {
            let mut w = start;
            loop {
                if (step < 0.0 && w < end) || (step > 0.0 && w > end) {
                    break;
                }
                let full = window.common.request_regeneration_for_resize(
                    LogicalSize::new(prev_w, 300.0),
                    LogicalSize::new(w, 300.0),
                );
                window
                    .common
                    .update_window_state(event::WindowStateSource::Os, |ws| {
                        ws.size.dimensions = LogicalSize::new(w, 300.0);
                    });
                if full {
                    window.regenerate_layout().expect("regen");
                } else {
                    let _ = window.common.take_relayout_only();
                    window.relayout_only().expect("relayout");
                }
                check(&window, w);
                prev_w = w;
                w += step;
            }
        }
    }

    /// Verifies that overlapping rects in `swizzle_rb_in_rects` still convert each pixel once
    /// instead of toggling R<->B back.
    #[test]
    fn overlapping_swizzle_rects_convert_each_pixel_exactly_once() {
        let (w, h) = (10usize, 6usize);
        let stride = w * 4;
        let mut buf = vec![0u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                let o = y * stride + x * 4;
                buf[o] = (10 + x) as u8;
                buf[o + 1] = (100 + y) as u8;
                buf[o + 2] = (200 - x) as u8;
                buf[o + 3] = 255;
            }
        }
        let orig = buf.clone();
        // A big clip, a strip fully inside it, and a rect that half-overlaps.
        let rects = [(0, 0, 6, 4), (1, 1, 3, 1), (4, 2, 5, 3)];
        swizzle_rb_in_rects(&mut buf, stride, h, &rects);
        for y in 0..h {
            for x in 0..w {
                let o = y * stride + x * 4;
                let inside = rects.iter().any(|&(rx, ry, rw, rh)| {
                    (x as i32) >= rx
                        && (x as i32) < rx + rw
                        && (y as i32) >= ry
                        && (y as i32) < ry + rh
                });
                if inside {
                    assert_eq!(buf[o], orig[o + 2], "swapped exactly once at {x},{y}");
                } else {
                    assert_eq!(buf[o], orig[o], "untouched at {x},{y}");
                }
            }
        }
    }

    /// Verifies that `swizzle_rb_in_rects` converts R<->B only inside `rects` and leaves every
    /// outside pixel untouched.
    #[test]
    fn commit_swizzle_converts_rects_exactly_and_nothing_else() {
        let (w, h) = (8usize, 6usize);
        let stride = w * 4;
        let mut buf = vec![0u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                let o = y * stride + x * 4;
                buf[o] = (10 + x) as u8; // R
                buf[o + 1] = (100 + y) as u8; // G
                buf[o + 2] = (200 - x) as u8; // B (never equals R)
                buf[o + 3] = 255;
            }
        }
        let orig = buf.clone();
        // Two interior rects + one deliberately out-of-bounds rect (clamped).
        let rects = [(1, 1, 3, 2), (5, 0, 2, 4), (-2, 4, 4, 50)];
        swizzle_rb_in_rects(&mut buf, stride, h, &rects);
        let inside = |x: usize, y: usize| {
            rects.iter().any(|&(rx, ry, rw, rh)| {
                (x as i32) >= rx && (x as i32) < rx + rw && (y as i32) >= ry && (y as i32) < ry + rh
            })
        };
        for y in 0..h {
            for x in 0..w {
                let o = y * stride + x * 4;
                if inside(x, y) {
                    assert_eq!(buf[o], orig[o + 2], "R<-B at {x},{y}");
                    assert_eq!(buf[o + 2], orig[o], "B<-R at {x},{y}");
                } else {
                    assert_eq!(
                        &buf[o..o + 4],
                        &orig[o..o + 4],
                        "untouched outside at {x},{y}"
                    );
                }
                assert_eq!(buf[o + 1], orig[o + 1], "G untouched at {x},{y}");
                assert_eq!(buf[o + 3], orig[o + 3], "A untouched at {x},{y}");
            }
        }
    }

    /// The family of the face the app ships in
    /// `a_layout_callbacks_snapshot_resolves_the_family_of_the_apps_shipped_face`.
    const SHIPPED_FAMILY: &str = "Azul Snapshot Shipped Face";

    /// What a layout callback saw of the font cache snapshot it made from its info.
    #[derive(Debug, Clone)]
    struct SnapshotSeen {
        /// The registered fonts of the app (its shipped face among them).
        app: Arc<azul_layout::text3::fontreg::RegisteredFonts>,
        /// Whether the snapshot's font manager draws with the registered fonts of the app.
        has_the_apps_fonts: bool,
        /// The ids the family of the shipped face is indexed under in the snapshot's font manager.
        family_ids: Vec<rust_fontconfig::FontId>,
    }

    /// A layout callback that makes a font cache snapshot of its info, as an app that paginates a
    /// document in its callback does (`FontCacheSnapshot::from_layout_info`).
    extern "C" fn layout_with_a_snapshot(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
        let snapshot = azul_layout::resource_handles::FontCacheSnapshot::from_layout_info(&info);
        if let (Some(mut seen), Some(manager)) =
            (data.downcast_mut::<SnapshotSeen>(), snapshot.as_font_manager())
        {
            let has_the_apps_fonts = Arc::ptr_eq(&manager.registered_fonts, &seen.app);
            let norm = rust_fontconfig::utils::normalize_family_name(SHIPPED_FAMILY);
            let family_ids: Vec<rust_fontconfig::FontId> = manager
                .memory_families
                .get(&norm)
                .map(|faces| faces.iter().map(|face| face.font_match.id).collect())
                .unwrap_or_default();
            seen.has_the_apps_fonts = has_the_apps_fonts;
            seen.family_ids = family_ids;
        }
        Dom::create_body()
    }

    /// Verifies that a layout callback's font cache snapshot resolves a shipped
    /// `AppConfig::add_font` family to the window's registered font ID, and omits it when
    /// unregistered.
    #[test]
    fn a_layout_callbacks_snapshot_resolves_the_family_of_the_apps_shipped_face() {
        use azul_layout::text3::fontreg::RegisteredFonts;

        let norm = rust_fontconfig::utils::normalize_family_name(SHIPPED_FAMILY);
        // The app's registered fonts, with the face it ships.
        let app = Arc::new(RegisteredFonts::default());
        let face = azul_layout::text3::ui_fonts::bundled_ui_fonts()[0].bytes.clone();
        app.set_app_fonts(&[azul_core::resources::NamedFont::new(
            SHIPPED_FAMILY.into(),
            face.into(),
        )]);

        // One layout of a window, given the app's registered fonts or not: the ids the window
        // itself has the family under, and what its callback saw.
        let layout = |given: Option<&Arc<RegisteredFonts>>| {
            let state = Arc::new(RefCell::new(RefAny::new(SnapshotSeen {
                app: Arc::clone(&app),
                has_the_apps_fonts: false,
                family_ids: Vec::new(),
            })));
            let mut window = make_window_with(&state, layout_with_a_snapshot);
            if let Some(fonts) = given {
                window.share_registered_fonts(fonts);
            }
            window.regenerate_layout().expect("the layout runs");
            let on_screen: Vec<rust_fontconfig::FontId> = window
                .common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.font_manager.memory_families.get(&norm))
                .map(|faces| faces.iter().map(|face| face.font_match.id).collect())
                .unwrap_or_default();
            let (has_the_apps_fonts, in_the_snapshot) = state
                .borrow_mut()
                .downcast_ref::<SnapshotSeen>()
                .map(|seen| (seen.has_the_apps_fonts, seen.family_ids.clone()))
                .expect("the layout callback ran");
            (on_screen, has_the_apps_fonts, in_the_snapshot)
        };

        let (on_screen, has_the_apps_fonts, in_the_snapshot) = layout(Some(&app));
        assert!(!on_screen.is_empty(), "premise: the window draws the family with the shipped face");
        assert!(has_the_apps_fonts, "the snapshot draws with the registered fonts of the app");
        assert_eq!(
            in_the_snapshot, on_screen,
            "the family resolves to the face the window draws with"
        );

        let (on_screen, has_the_apps_fonts, in_the_snapshot) = layout(None);
        assert!(on_screen.is_empty(), "a window that has no fonts of the app has no shipped face");
        assert!(
            !has_the_apps_fonts && in_the_snapshot.is_empty(),
            "and the snapshot of its callback has none either"
        );
    }

    /// State for the harvested-breakpoint pin: counts `layout()` invocations.
    #[derive(Debug, Clone)]
    struct BreakpointState {
        layouts: usize,
    }

    /// Ribbon-style conditional box layout flipping color at viewport width <= 720px.
    extern "C" fn harness_layout_breakpoint(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::{CssPropertyWithConditions, DynamicSelector, MinMaxRange},
            props::{
                basic::color::ColorU,
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        if let Some(mut st) = data.downcast_mut::<BreakpointState>() {
            st.layouts += 1;
        }
        let blue: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(ColorU {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        })]
        .into();
        let red: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        })]
        .into();
        let cond_mobile: azul_css::dynamic_selector::DynamicSelectorVec =
            vec![DynamicSelector::ViewportWidth(MinMaxRange {
                min: f32::NAN,
                max: 720.0,
            })]
            .into();
        Dom::create_body().with_child(
            Dom::create_div().with_css_props(
                vec![
                    CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(100.0))),
                    CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(50.0))),
                    CssPropertyWithConditions::simple(CssProperty::background_content(blue)),
                    CssPropertyWithConditions::with_conditions(
                        CssProperty::background_content(red),
                        cond_mobile,
                    ),
                ]
                .into(),
            ),
        )
    }

    /// The first non-white Rect color in DOM 0's display list.
    fn first_box_color(window: &HeadlessWindow) -> Option<(u8, u8, u8)> {
        use azul_core::dom::DomId;
        let lw = window.common.layout_window.as_ref()?;
        let dl = &lw.layout_results.get(&DomId { inner: 0 })?.display_list;
        dl.items.iter().find_map(|it| match it {
            DisplayListItem::Rect { color, .. }
                if !(color.r > 240 && color.g > 240 && color.b > 240) =>
            {
                Some((color.r, color.g, color.b))
            }
            _ => None,
        })
    }

    /// Verifies that window resizes trigger full regeneration only when crossing harvested inline
    /// breakpoints (720px), not unreferenced widths (768px).
    #[test]
    fn resize_regenerates_exactly_at_harvested_breakpoints() {
        use azul_core::geom::LogicalSize;
        let state = Arc::new(RefCell::new(RefAny::new(BreakpointState { layouts: 0 })));
        let mut window = make_window_sized(&state, harness_layout_breakpoint, 800.0, 600.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let base = state
            .borrow_mut()
            .downcast_ref::<BreakpointState>()
            .map(|s| s.layouts)
            .unwrap_or(0);
        assert!(base > 0, "the layout callback must have run");
        assert_eq!(
            first_box_color(&window),
            Some((0, 0, 255)),
            "desktop = blue"
        );

        // 800 -> 750 crosses 768px, which is not a breakpoint in this DOM, so layout stays
        // incremental.
        let full = window.common.request_regeneration_for_resize(
            LogicalSize::new(800.0, 600.0),
            LogicalSize::new(750.0, 600.0),
        );
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions = LogicalSize::new(750.0, 600.0);
            });
        assert!(
            !full,
            "768 is not a threshold of this DOM — the hardcoded guess list must not fire"
        );
        // Mirror desktop shells: non-full resizes dispatch through relayout_only().
        let _ = window.common.take_relayout_only();
        window.relayout_only().expect("relayout at 750");
        let after_750 = state
            .borrow_mut()
            .downcast_ref::<BreakpointState>()
            .map(|s| s.layouts)
            .unwrap_or(0);
        assert_eq!(
            after_750, base,
            "no layout() re-invoke for a non-crossing resize"
        );
        assert_eq!(
            first_box_color(&window),
            Some((0, 0, 255)),
            "still blue at 750"
        );

        // 750 -> 600 crosses the harvested 720: full regeneration + flip.
        let full = window.common.request_regeneration_for_resize(
            LogicalSize::new(750.0, 600.0),
            LogicalSize::new(600.0, 600.0),
        );
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions = LogicalSize::new(600.0, 600.0);
            });
        window.regenerate_layout().expect("regen at 600");
        assert!(
            full,
            "crossing the harvested 720 must regenerate (shrink side!)"
        );
        let after_600 = state
            .borrow_mut()
            .downcast_ref::<BreakpointState>()
            .map(|s| s.layouts)
            .unwrap_or(0);
        assert!(
            after_600 > after_750,
            "layout() must re-run across the breakpoint"
        );
        assert_eq!(
            first_box_color(&window),
            Some((255, 0, 0)),
            "mobile style must apply after shrinking across 720"
        );

        // And back up: 600 -> 800 crosses 720 the other way.
        let full = window.common.request_regeneration_for_resize(
            LogicalSize::new(600.0, 600.0),
            LogicalSize::new(800.0, 600.0),
        );
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions = LogicalSize::new(800.0, 600.0);
            });
        window.regenerate_layout().expect("regen back at 800");
        assert!(full, "growing back across 720 regenerates too");
        assert_eq!(first_box_color(&window), Some((0, 0, 255)), "desktop again");
    }

    fn set_box_red(state: &Arc<RefCell<RefAny>>, red: bool) {
        let mut g = state.borrow_mut();
        let r: &mut RefAny = &mut g;
        let mut opt = r.downcast_mut::<BoxState>();
        if let Some(s) = opt.as_mut() {
            s.red = red;
        }
    }

    /// Glyph count of every Text item in the current display list (DOM 0).
    fn text_glyph_counts(window: &HeadlessWindow) -> Vec<usize> {
        use azul_core::dom::DomId;
        let lw = match window.common.layout_window.as_ref() {
            Some(lw) => lw,
            None => return Vec::new(),
        };
        let dl = match lw.layout_results.get(&DomId { inner: 0 }) {
            Some(r) => &r.display_list,
            None => return Vec::new(),
        };
        dl.items
            .iter()
            .filter_map(|it| match it {
                DisplayListItem::Text { glyphs, .. } => Some(glyphs.len()),
                _ => None,
            })
            .collect()
    }

    fn set_label(state: &Arc<RefCell<RefAny>>, new_label: &str) {
        let mut g = state.borrow_mut();
        let r: &mut RefAny = &mut g;
        let mut opt = r.downcast_mut::<UiState>();
        if let Some(s) = opt.as_mut() {
            s.label = new_label.to_string();
        }
    }

    /// Verifies that incremental damage matches a full repaint across box-moving layout cases:
    ///
    /// - `box-shadow`: visual bounds exceed the box (offset + blur + spread).
    /// - Shrinking: vacated area lies outside the new bounds, requiring old bounds in damage.
    /// - Anonymous layout boxes: inline text boxes lack DOM identities and shift on resize.
    ///
    /// Item count is held constant (varying size only) so frames stay on the incremental path.
    #[test]
    fn damage_survives_shadow_shrink_and_anonymous_boxes() {
        #[derive(Debug, Clone)]
        struct ShapeState {
            variant: usize,
        }

        extern "C" fn layout_shapes(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
            use azul_css::{
                dynamic_selector::CssPropertyWithConditions as P,
                props::{
                    basic::{color::ColorU, PixelValue, PixelValueNoPercent},
                    layout::dimensions::{LayoutHeight, LayoutWidth},
                    property::CssProperty,
                    style::{
                        background::{StyleBackgroundContent, StyleBackgroundContentVec},
                        box_shadow::{BoxShadowClipMode, StyleBoxShadow},
                    },
                },
            };

            let v = data
                .downcast_ref::<ShapeState>()
                .map(|s| s.variant)
                .unwrap_or(0);
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(ColorU {
                r: 0,
                g: 0,
                b: 200,
                a: 255,
            })]
            .into();

            // Variant drives size, shadow presence and child count together,
            // so consecutive steps exercise several shapes at once.
            let (w, h) = match v % 4 {
                0 => (180.0, 90.0),
                1 => (60.0, 30.0),   // shrink: vacates a large area
                2 => (200.0, 100.0), // grow back
                _ => (120.0, 60.0),
            };
            let mut props = vec![
                P::simple(CssProperty::width(LayoutWidth::px(w))),
                P::simple(CssProperty::height(LayoutHeight::px(h))),
                P::simple(CssProperty::background_content(bg)),
            ];
            {
                let shadow = StyleBoxShadow {
                    offset_x: PixelValueNoPercent {
                        inner: PixelValue::const_px(6),
                    },
                    offset_y: PixelValueNoPercent {
                        inner: PixelValue::const_px(6),
                    },
                    blur_radius: PixelValueNoPercent {
                        inner: PixelValue::const_px(8),
                    },
                    spread_radius: PixelValueNoPercent {
                        inner: PixelValue::const_px(4),
                    },
                    clip_mode: BoxShadowClipMode::default(),
                    color: ColorU {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 200,
                    },
                };
                props.push(P::simple(CssProperty::box_shadow_left(shadow.clone())));
                props.push(P::simple(CssProperty::box_shadow_right(shadow.clone())));
                props.push(P::simple(CssProperty::box_shadow_top(shadow.clone())));
                props.push(P::simple(CssProperty::box_shadow_bottom(shadow)));
            }

            // Keep a constant inline text child to force anonymous layout boxes while holding the
            // display-list item count stable.
            let div = Dom::create_div().with_css_props(props.into()).with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper("one two three"),
            );
            Dom::create_body().with_child(div)
        }

        let state = Arc::new(RefCell::new(RefAny::new(ShapeState { variant: 0 })));
        let mut window = make_window_with(&state, layout_shapes);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        for step in 1..12usize {
            if let Ok(mut b) = state.try_borrow_mut() {
                if let Some(mut s) = b.downcast_mut::<ShapeState>() {
                    s.variant = step;
                }
            }
            window.regenerate_layout().expect("incremental relayout");
            let incremental = window
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("frame")
                .clone_pixmap();
            let damage = window.cpu_backend.last_frame_damage.clone();

            let mut fresh = make_window_with(&state, layout_shapes);
            fresh.regenerate_layout().expect("fresh layout");
            let full = fresh
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("fresh")
                .clone_pixmap();

            let (a, b) = (incremental.data(), full.data());
            let mut diffs = 0usize;
            let mut first: Option<(u32, u32)> = None;
            let w = incremental.width();
            for i in (0..a.len().min(b.len())).step_by(4) {
                if a[i] != b[i] || a[i + 1] != b[i + 1] || a[i + 2] != b[i + 2] {
                    diffs += 1;
                    if first.is_none() {
                        let px = (i / 4) as u32;
                        first = Some((px % w, px / w));
                    }
                }
            }
            assert_eq!(
                diffs, 0,
                "variant {step} left {diffs} stale pixels, first at {first:?}. Damage did not \
                 cover a shadow fringe, a vacated area, or an anonymous-box change. damage = \
                 {damage:?}"
            );
        }
    }

    /// Verifies that `render_frame` with `native_target` writes exact owned-path pixels (full and
    /// incremental) into the external buffer while leaving `last_frame` as `None`.
    #[test]
    fn native_target_render_matches_owned_and_retains_nothing() {
        #[derive(Debug, Clone)]
        struct NbState {
            variant: usize,
        }

        extern "C" fn layout_nb(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
            use azul_css::{
                dynamic_selector::CssPropertyWithConditions as P,
                props::{
                    basic::color::ColorU,
                    layout::dimensions::{LayoutHeight, LayoutWidth},
                    property::CssProperty,
                    style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
                },
            };

            let v = data
                .downcast_ref::<NbState>()
                .map(|s| s.variant)
                .unwrap_or(0);
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(ColorU {
                r: 200,
                g: 30,
                b: 30,
                a: 255,
            })]
            .into();
            // Vary sizes with a constant item count so frames after the first take the incremental
            // path.
            let (w, h) = match v % 3 {
                0 => (180.0, 90.0),
                1 => (70.0, 40.0),
                _ => (220.0, 120.0),
            };
            let div = Dom::create_div()
                .with_css_props(
                    vec![
                        P::simple(CssProperty::width(LayoutWidth::px(w))),
                        P::simple(CssProperty::height(LayoutHeight::px(h))),
                        P::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                )
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    "native backbuffer",
                ));
            Dom::create_body().with_child(div)
        }

        let state = Arc::new(RefCell::new(RefAny::new(NbState { variant: 0 })));
        let mut nat = make_window_with(&state, layout_nb);
        let mut own = make_window_with(&state, layout_nb);
        nat.regenerate_layout().expect("nat initial");
        own.regenerate_layout().expect("own initial");

        // The "slot": a heap buffer standing in for the shm mapping, seeded
        // with frame 1 so it starts caught-up.
        let seed = nat
            .cpu_backend
            .last_frame
            .as_ref()
            .expect("frame 1")
            .clone_pixmap();
        let (pw, ph) = (seed.width(), seed.height());
        let mut slot = seed.data().to_vec();
        drop(seed);

        let mut saw_incremental = false;
        for step in 1..6usize {
            if let Ok(mut b) = state.try_borrow_mut() {
                if let Some(mut s) = b.downcast_mut::<NbState>() {
                    s.variant = step;
                }
            }
            // Render directly into the external buffer holding the previous frame so incremental
            // rendering is valid.
            nat.cpu_backend.native_target_holds_previous_frame = step > 1;
            nat.cpu_backend.native_target = unsafe {
                azul_layout::cpurender::AzulPixmap::from_external(slot.as_mut_ptr(), pw, ph)
            };
            nat.regenerate_layout().expect("native incremental");
            assert!(
                nat.cpu_backend.rendered_native,
                "step {step}: armed target was not rendered into"
            );
            assert!(
                nat.cpu_backend.last_frame.is_none(),
                "step {step}: native mode retained an owned frame"
            );
            assert!(
                nat.cpu_backend.native_target.is_none(),
                "step {step}: target not consumed"
            );
            let native_damage = nat.cpu_backend.last_frame_damage.clone();
            if matches!(native_damage, FrameDamage::Rects(_)) {
                saw_incremental = true;
            }

            own.regenerate_layout().expect("owned incremental");
            let reference = own
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("owned frame")
                .clone_pixmap();
            let b = reference.data();
            assert_eq!(slot.len(), b.len(), "step {step}: size mismatch");
            let mut diffs = 0usize;
            let mut first: Option<(u32, u32)> = None;
            for i in (0..slot.len()).step_by(4) {
                if slot[i] != b[i] || slot[i + 1] != b[i + 1] || slot[i + 2] != b[i + 2] {
                    diffs += 1;
                    if first.is_none() {
                        let px = (i / 4) as u32;
                        first = Some((px % pw, px / pw));
                    }
                }
            }
            assert_eq!(
                diffs, 0,
                "step {step}: external buffer diverges from the owned render at {diffs} px, first \
                 {first:?} — native damage {native_damage:?}"
            );
        }
        assert!(
            saw_incremental,
            "every step took the full-repaint path — the external-base incremental law was never \
             exercised"
        );
    }

    /// A frame of `w` x `h` RGBA pixels whose bytes encode their position
    /// (R = x, G = y, B = x ^ y, A = 200) - any misplaced or unswapped byte
    /// shows up as a wrong value.
    fn coded_frame(w: usize, h: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                v[o] = x as u8;
                v[o + 1] = y as u8;
                v[o + 2] = (x ^ y) as u8;
                v[o + 3] = 200;
            }
        }
        v
    }

    #[test]
    fn a_damage_rect_lands_at_its_place_in_a_padded_buffer_and_nothing_else_is_touched() {
        let (w, h) = (10usize, 6usize);
        let src = coded_frame(w, h);
        let pitch = 64; // 16 px rows for a 10 px frame
        let mut dst = vec![0xEEu8; pitch * h];
        let n = copy_rgba_rects_into(&mut dst, pitch, &src, w * 4, w, h, &[(2, 1, 3, 2)], false);
        assert_eq!(n, 3 * 2 * 4);
        for y in 0..h {
            for x in 0..pitch / 4 {
                let d = &dst[y * pitch + x * 4..y * pitch + x * 4 + 4];
                if (2..5).contains(&x) && (1..3).contains(&y) {
                    let s = &src[(y * w + x) * 4..(y * w + x) * 4 + 4];
                    assert_eq!(d, s, "({x},{y}) not copied verbatim");
                } else {
                    assert_eq!(d, [0xEE; 4], "({x},{y}) outside the rect was written");
                }
            }
        }
    }

    #[test]
    fn a_swapped_copy_writes_b_g_r_a_and_overlapping_rects_do_not_toggle_it_back() {
        let (w, h) = (8usize, 4usize);
        let src = coded_frame(w, h);
        let pitch = w * 4;
        let mut dst = vec![0u8; pitch * h];
        copy_rgba_rects_into(
            &mut dst,
            pitch,
            &src,
            w * 4,
            w,
            h,
            &[(0, 0, 8, 4), (2, 1, 4, 2)],
            true,
        );
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                assert_eq!(
                    [dst[o], dst[o + 1], dst[o + 2], dst[o + 3]],
                    [src[o + 2], src[o + 1], src[o], src[o + 3]],
                    "({x},{y})"
                );
            }
        }
    }

    #[test]
    fn rects_reaching_past_the_frame_or_either_buffer_are_clipped_not_a_panic() {
        let (w, h) = (6usize, 5usize);
        let src = coded_frame(w, h);
        let pitch = 32;
        let mut dst = vec![0u8; pitch * h];
        // Past the right edge, past the bottom, fully outside, empty.
        let n = copy_rgba_rects_into(
            &mut dst,
            pitch,
            &src,
            w * 4,
            w,
            h,
            &[(4, 3, 50, 50), (99, 0, 3, 3), (0, 0, 0, 4)],
            false,
        );
        assert_eq!(n, 2 * 2 * 4, "only the 2x2 corner inside the frame is copied");
        // A destination shorter than the frame (a configure race) is clipped
        // by its own size.
        let mut short = vec![0u8; pitch * 2];
        let n = copy_rgba_rects_into(&mut short, pitch, &src, w * 4, w, h, &[(0, 0, 6, 5)], false);
        assert_eq!(n, 6 * 2 * 4);
    }

    /// Verifies that `render_frame` handles row-padded `native_target` pixmaps (e.g.
    /// 256-byte-aligned `wl_shm` strides) on both full and incremental frames.
    #[test]
    fn a_row_padded_native_target_holds_the_owned_frame_in_every_row() {
        #[derive(Debug, Clone)]
        struct PadState {
            variant: usize,
        }

        extern "C" fn layout_pad(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
            use azul_css::{
                dynamic_selector::CssPropertyWithConditions as P,
                props::{
                    basic::color::ColorU,
                    layout::dimensions::{LayoutHeight, LayoutWidth},
                    property::CssProperty,
                    style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
                },
            };

            let v = data
                .downcast_ref::<PadState>()
                .map(|s| s.variant)
                .unwrap_or(0);
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(ColorU {
                r: 30,
                g: 120,
                b: 200,
                a: 255,
            })]
            .into();
            let (w, h) = match v % 3 {
                0 => (160.0, 80.0),
                1 => (60.0, 30.0),
                _ => (210.0, 110.0),
            };
            let div = Dom::create_div()
                .with_css_props(
                    vec![
                        P::simple(CssProperty::width(LayoutWidth::px(w))),
                        P::simple(CssProperty::height(LayoutHeight::px(h))),
                        P::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                )
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    "padded rows",
                ));
            Dom::create_body().with_child(div)
        }

        // Any padding works; 13 px is deliberately not a "nice" number.
        const PAD: u32 = 13;

        let state = Arc::new(RefCell::new(RefAny::new(PadState { variant: 0 })));
        let mut nat = make_window_with(&state, layout_pad);
        let mut own = make_window_with(&state, layout_pad);
        nat.regenerate_layout().expect("nat initial");
        own.regenerate_layout().expect("own initial");

        // The "slot": frame 1 copied row by row into a buffer whose rows are
        // PAD pixels longer than the frame's.
        let seed = nat
            .cpu_backend
            .last_frame
            .as_ref()
            .expect("frame 1")
            .clone_pixmap();
        let (pw, ph) = (seed.width(), seed.height());
        let pitch = pw + PAD;
        let (row, prow) = (pw as usize * 4, pitch as usize * 4);
        let mut slot = vec![0u8; prow * ph as usize];
        for y in 0..ph as usize {
            slot[y * prow..y * prow + row].copy_from_slice(&seed.data()[y * row..(y + 1) * row]);
        }
        drop(seed);

        let mut saw_incremental = false;
        for step in 1..6usize {
            if let Ok(mut b) = state.try_borrow_mut() {
                if let Some(mut s) = b.downcast_mut::<PadState>() {
                    s.variant = step;
                }
            }
            nat.cpu_backend.native_target_holds_previous_frame = step > 1;
            nat.cpu_backend.native_target_row_padding_px = PAD;
            nat.cpu_backend.native_target = unsafe {
                azul_layout::cpurender::AzulPixmap::from_external(slot.as_mut_ptr(), pitch, ph)
            };
            nat.regenerate_layout().expect("native padded");
            assert!(
                nat.cpu_backend.rendered_native,
                "step {step}: the padded target was refused (owned-path fallback)"
            );
            assert!(
                nat.cpu_backend.native_target.is_none(),
                "step {step}: target not consumed"
            );
            let native_damage = nat.cpu_backend.last_frame_damage.clone();
            if matches!(native_damage, FrameDamage::Rects(_)) {
                saw_incremental = true;
            }

            own.regenerate_layout().expect("owned");
            let reference = own
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("owned frame")
                .clone_pixmap();
            assert_eq!((reference.width(), reference.height()), (pw, ph));
            let b = reference.data();
            let mut diffs = 0usize;
            let mut first: Option<(usize, usize)> = None;
            for y in 0..ph as usize {
                for x in 0..pw as usize {
                    let s = y * prow + x * 4;
                    let r = y * row + x * 4;
                    if slot[s..s + 3] != b[r..r + 3] {
                        diffs += 1;
                        if first.is_none() {
                            first = Some((x, y));
                        }
                    }
                }
            }
            assert_eq!(
                diffs, 0,
                "step {step}: the padded slot diverges from the owned render at {diffs} px, \
                 first {first:?} - native damage {native_damage:?}"
            );
        }
        assert!(
            saw_incremental,
            "every step took the full-repaint path - the padded incremental law was never \
             exercised"
        );
    }

    /// Verifies that `LayoutWindow::query_pagination` shares shaped-text entries by pointer (`Arc`)
    /// and matches fresh-cache pagination results.
    #[test]
    fn query_pagination_matches_fresh_and_shares_shaping() {
        fn doc_dom() -> Dom {
            let mut body = Dom::create_body();
            for i in 0..14usize {
                body = body.with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    match i % 3 {
                        0 => "alpha beta gamma delta epsilon zeta eta theta iota kappa",
                        1 => "the quick brown fox jumps over the lazy dog again and again",
                        _ => "lorem ipsum dolor sit amet consectetur adipiscing elit sed do",
                    },
                ));
            }
            body
        }
        extern "C" fn layout_doc(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
            doc_dom()
        }

        let state = Arc::new(RefCell::new(RefAny::new(0usize)));
        let mut window = make_window_with(&state, layout_doc);
        window.regenerate_layout().expect("layout");
        let lw = window.common.layout_window.as_ref().expect("layout window");

        // (a) fork law: every shaped entry is shared, not copied.
        let keys = lw.text_cache.per_item_keys();
        assert!(
            !keys.is_empty(),
            "screen layout shaped nothing — fixture broken"
        );
        let fork = lw.text_cache.fork_shared();
        for k in &keys {
            assert!(
                lw.text_cache.per_item_entry_ptr_eq(&fork, *k),
                "shaped entry {k} was copied, not shared"
            );
        }

        // (b) equivalence with the fresh-cache ground truth.
        use azul_layout::solver3::pagination::FakePageConfig;
        let page_size = azul_core::geom::LogicalSize::new(320.0, 180.0);
        let img_resources = azul_core::resources::ImageCache::default();

        let doc = azul_core::styled_dom::StyledDom::create_from_dom(doc_dom());
        let q = lw
            .query_pagination(&doc, page_size, FakePageConfig::new(), &img_resources)
            .expect("query_pagination");

        let doc2 = azul_core::styled_dom::StyledDom::create_from_dom(doc_dom());
        let mut oracle_cache = azul_layout::Solver3LayoutCache::default();
        let mut oracle_text = azul_layout::TextLayoutCache::new();
        let mut fm = lw.font_manager.clone_shared();
        let loader = azul_layout::text3::default::PathLoader::new();
        let font_loader = |bytes, index| loader.load_font_shared(bytes, index);
        let o = azul_layout::solver3::paged_layout::compute_document_pagination(
            &mut oracle_cache,
            &mut oracle_text,
            azul_layout::paged::FragmentationContext::new_paged(page_size),
            &doc2,
            azul_core::geom::LogicalRect {
                origin: azul_core::geom::LogicalPosition::zero(),
                size: page_size,
            },
            &mut fm,
            &std::collections::BTreeMap::new(),
            &mut None,
            None,
            &azul_core::resources::RendererResources::default(),
            azul_core::resources::IdNamespace(0),
            azul_core::dom::DomId::ROOT_ID,
            font_loader,
            FakePageConfig::new(),
            &img_resources,
            azul_core::task::GetSystemTimeCallback {
                cb: azul_core::task::get_system_time_libstd,
            },
        )
        .expect("oracle pagination");

        assert!(
            o.page_count >= 2,
            "fixture fits one page (page_count {}) — the law never bites",
            o.page_count
        );
        assert_eq!(q.page_count, o.page_count, "page counts diverge");
        assert_eq!(q.breaks, o.breaks, "break positions diverge");
        assert_eq!(
            q.total_content_height.to_bits(),
            o.total_content_height.to_bits(),
            "content height diverges ({} vs {})",
            q.total_content_height,
            o.total_content_height
        );
    }

    /// Verifies that `GlyphCache::gc()` runs only on idle frames, not during edits:
    ///
    /// - Never calling GC retains cold entries indefinitely after text changes.
    /// - Calling GC on every present collapses generations and prevents promoting rotated-out
    /// glyphs.
    #[test]
    fn glyph_cache_gc_runs_on_idle_frames_only() {
        let state = Arc::new(RefCell::new(RefAny::new(UiState {
            label: "alpha beta gamma".to_string(),
        })));
        let mut window = make_harness_window(&state);
        window.regenerate_layout().expect("initial layout");

        // A changed frame must not GC so caches remain warm across edits.
        set_label(&state, "delta epsilon zeta");
        window.regenerate_layout().expect("changed frame");
        let after_change = window.cpu_backend.glyph_cache.paths_len();
        assert!(
            after_change > 0,
            "the changed frame must have populated the glyph path cache, or this test cannot tell \
             GC from an empty cache"
        );
        assert_ne!(
            window.cpu_backend.last_frame_damage,
            FrameDamage::None,
            "a text change must damage something; if it does not, the idle branch below is being \
             reached for the wrong reason"
        );

        // Force a generation rotation so the idle frame has prior entries to collect.
        for i in 0..(8192u64 + 1) {
            let _ = window
                .cpu_backend
                .glyph_cache
                .get_or_build_cells(i, 0, 16, 0.0, 0.0, 1.0, false, 1.0);
        }
        assert!(
            window.cpu_backend.glyph_cache.prev_generation_len() > 0,
            "the fixture failed to rotate a generation, so the GC assertion below would be vacuous"
        );

        // Idle frame with unchanged content.
        window.regenerate_layout().expect("idle frame");
        assert_eq!(
            window.cpu_backend.glyph_cache.prev_generation_len(),
            0,
            "an idle frame must collect the previous generation — that is the whole point of \
             doing GC here rather than on a keystroke"
        );
        assert_eq!(
            window.cpu_backend.last_frame_damage,
            FrameDamage::None,
            "an unchanged relayout must be idle, or the GC hook never runs"
        );
        // GC frees only the previous generation, leaving live entries bounded and usable.
        let after_idle = window.cpu_backend.glyph_cache.paths_len();
        assert!(
            after_idle <= after_change,
            "an idle frame must not GROW the glyph cache (was {after_change}, now {after_idle})"
        );

        // Verify a subsequent edit still reuses the remaining cache entries.
        set_label(&state, "delta epsilon zeta eta");
        window.regenerate_layout().expect("second edit");
        assert!(
            window.cpu_backend.glyph_cache.paths_len() > 0,
            "the glyph cache must survive an idle-frame GC — if it is empty here, GC threw away \
             the LIVE generation, not the cold one"
        );
    }

    /// Stress-tests display-list damage over 40 deterministic edits (append, middle insert, delete,
    /// replace, empty shrink, line-wrap growth) by comparing every incremental frame against a full
    /// repaint.
    #[test]
    fn damage_survives_a_randomised_edit_sequence() {
        const WORDS: [&str; 6] = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta"];

        let state = Arc::new(RefCell::new(RefAny::new(UiState {
            label: "alpha beta gamma".to_string(),
        })));
        let mut window = make_harness_window(&state);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        // Deterministic LCG — a fixed seed means a failure reproduces
        // exactly, and there is no rand dependency in this crate.
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };

        let mut text = String::from("alpha beta gamma");
        for step in 0..40 {
            match next() % 5 {
                0 => text.push_str(WORDS[next() % WORDS.len()]), // append
                1 => {
                    // insert in the middle
                    let at = if text.is_empty() {
                        0
                    } else {
                        next() % text.len()
                    };
                    let at = (0..=at)
                        .rev()
                        .find(|i| text.is_char_boundary(*i))
                        .unwrap_or(0);
                    text.insert_str(at, WORDS[next() % WORDS.len()]);
                }
                2 => {
                    // delete a chunk
                    if !text.is_empty() {
                        let a = next() % text.len();
                        let b = (a + 1 + next() % 5).min(text.len());
                        let a = (0..=a)
                            .rev()
                            .find(|i| text.is_char_boundary(*i))
                            .unwrap_or(0);
                        let b = (b..=text.len())
                            .find(|i| text.is_char_boundary(*i))
                            .unwrap_or(text.len());
                        text.replace_range(a..b, "");
                    }
                }
                3 => text = WORDS[next() % WORDS.len()].to_string(), // replace all
                _ => text.push(' '),                                 // whitespace only
            }

            set_label(&state, &text);
            window.regenerate_layout().expect("incremental relayout");
            let incremental = window
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("frame")
                .clone_pixmap();
            let damage = window.cpu_backend.last_frame_damage.clone();

            // Ground truth: the same content painted from scratch.
            let mut fresh = make_harness_window(&state);
            fresh.regenerate_layout().expect("fresh layout");
            let full = fresh
                .cpu_backend
                .last_frame
                .as_ref()
                .expect("fresh")
                .clone_pixmap();

            let (a, b) = (incremental.data(), full.data());
            let mut diffs = 0usize;
            let mut first: Option<(u32, u32)> = None;
            let w = incremental.width();
            for i in (0..a.len().min(b.len())).step_by(4) {
                if a[i] != b[i] || a[i + 1] != b[i + 1] || a[i + 2] != b[i + 2] {
                    diffs += 1;
                    if first.is_none() {
                        let px = (i / 4) as u32;
                        first = Some((px % w, px / w));
                    }
                }
            }
            assert_eq!(
                diffs, 0,
                "step {step} (text = {text:?}) left {diffs} stale pixels, first at {first:?}. The \
                 damage rects did not cover everything that changed. damage = {damage:?}"
            );
        }
    }

    /// Negative control for tightened text damage bounds (`visual_bounds()` ink extent and
    /// line-broken runs): edits text and verifies incremental frames match full repaints pixel for
    /// pixel.
    #[test]
    fn tight_text_damage_leaves_no_stale_pixels() {
        let long = "the quick brown fox jumps over the lazy dog and keeps on running past the end \
                    of the first line and onto a second";
        let state = Arc::new(RefCell::new(RefAny::new(UiState {
            label: long.to_string(),
        })));
        let mut window = make_harness_window(&state);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        // Edit, rendered incrementally through the damage path.
        set_label(&state, &format!("{long} tail"));
        window.regenerate_layout().expect("incremental relayout");
        let incremental = window
            .cpu_backend
            .last_frame
            .as_ref()
            .expect("frame")
            .clone_pixmap();
        let damage = window.cpu_backend.last_frame_damage.clone();

        // Same content, but painted from scratch: drop the retained frame so
        // the next render cannot reuse anything.
        let mut fresh_window = make_harness_window(&state);
        fresh_window.regenerate_layout().expect("fresh layout");
        let full = fresh_window
            .cpu_backend
            .last_frame
            .as_ref()
            .expect("fresh frame")
            .clone_pixmap();

        assert_eq!(incremental.width(), full.width());
        assert_eq!(incremental.height(), full.height());

        let (a, b) = (incremental.data(), full.data());
        let mut diffs = 0usize;
        let mut first: Option<(u32, u32)> = None;
        let w = incremental.width();
        for i in (0..a.len().min(b.len())).step_by(4) {
            // Anti-aliasing is deterministic here (same glyphs, same
            // positions, same cache), so require an exact match on RGB.
            if a[i] != b[i] || a[i + 1] != b[i + 1] || a[i + 2] != b[i + 2] {
                diffs += 1;
                if first.is_none() {
                    let px = (i / 4) as u32;
                    first = Some((px % w, px / w));
                }
            }
        }
        println!(
            "[harness] stale-pixel check: {diffs} differing px, first at {first:?}, damage = \
             {damage:?}"
        );
        assert_eq!(
            diffs, 0,
            "the incrementally-painted frame differs from a full repaint of the same content in \
             {diffs} pixels (first at {first:?}). The damage rects did not cover everything that \
             changed, so those pixels are STALE on a real screen. damage = {damage:?}"
        );
    }

    #[test]
    fn damage_one_char_edit_reports_its_granularity() {
        let long = "the quick brown fox jumps over the lazy dog and keeps on                     \
                    running past the end of the first line and onto a second";
        let state = Arc::new(RefCell::new(RefAny::new(UiState {
            label: long.to_string(),
        })));
        let mut window = make_harness_window(&state);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        // Append ONE character. Everything before it is untouched.
        set_label(&state, &format!("{long}X"));
        window.regenerate_layout().expect("relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!(
            "[harness] glyph runs after edit = {:?}",
            text_glyph_counts(&window)
        );

        let damaged_area: f32 = match &damage {
            FrameDamage::Full => 400.0 * 300.0,
            FrameDamage::None => 0.0,
            FrameDamage::Rects(rs) => rs.iter().map(|r| r.size.width * r.size.height).sum(),
        };
        // The window is 400x300; the text node spans most of its width.
        let window_area = 400.0 * 300.0;
        println!(
            "[harness] one-char edit damage = {damage:?}\n[harness]   damaged {damaged_area:.0} \
             px2 of {window_area:.0} px2 window              = {:.1}%",
            damaged_area / window_area * 100.0
        );

        assert!(
            damaged_area > 0.0,
            "a text change must damage SOMETHING, or the edit never reaches the screen"
        );
        assert!(
            !matches!(damage, FrameDamage::Full),
            "a one-character edit must not escalate to a FULL-window repaint — that is the worst \
             case and means damage tracking gave up entirely"
        );
    }

    #[test]
    fn damage_text_change_repro() {
        let state = Arc::new(RefCell::new(RefAny::new(UiState {
            label: "AAA".to_string(),
        })));
        let mut window = make_harness_window(&state);

        // Initial layout — establishes the baseline display list.
        window.regenerate_layout().expect("initial layout");
        let before = text_glyph_counts(&window);
        println!(
            "[harness] initial   : text_glyph_counts={:?} damage={:?}",
            before, window.cpu_backend.last_frame_damage
        );

        // Pure text-content change: "AAA" (3) -> "BBBBBBBB" (8).
        set_label(&state, "BBBBBBBB");
        window.regenerate_layout().expect("relayout after change");
        let after = text_glyph_counts(&window);
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!(
            "[harness] post-change: text_glyph_counts={:?} damage={:?}",
            after, damage
        );

        // Baseline sanity: text shaped at all.
        assert_eq!(
            before,
            vec![3],
            "baseline: expected an initial 3-glyph run (\"AAA\"), got {:?} (no fonts? text not \
             shaping?)",
            before
        );

        // Verify the display list reflects the updated 8-character label rather than the initial
        // 3-glyph run.
        assert_eq!(
            after,
            vec![8],
            "STALE-TEXT BUG (#11): after changing the label to \"BBBBBBBB\" (8 chars) the display \
             list should contain an 8-glyph text run, but it still has {:?} — the text change \
             never reached the display list. Damage was {:?}, so the diff/regen ran but produced \
             STALE content (display-list generation bug, not a damage bug).",
            after,
            damage
        );
    }

    /// App-side state observed by the create_callback parity test.
    #[derive(Debug, Clone)]
    struct CreateState {
        fired: usize,
    }

    extern "C" fn create_cb_installs_timer(
        mut data: RefAny,
        mut info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        use azul_core::callbacks::Update;
        if let Some(mut s) = data.downcast_mut::<CreateState>() {
            s.fired += 1;
        }
        // The miniword symptom: the startup timer installed here never
        // ticked because the callback never ran under AZ_BACKEND=headless.
        info.add_timer(
            azul_core::task::TimerId { id: 777 },
            azul_layout::timer::Timer::default(),
        );
        Update::DoNothing
    }

    #[test]
    fn create_callback_fires_once_with_app_data_and_installs_timers() {
        use azul_core::icon::{IconProviderHandle, SharedIconProvider};
        let state = Arc::new(RefCell::new(RefAny::new(CreateState { fired: 0 })));

        let fc_cache = Arc::new(FcFontCache::default());
        let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());
        let mut opts = WindowCreateOptions::default();
        opts.window_state.layout_callback = LayoutCallback {
            cb: harness_layout,
            ctx: OptionRefAny::None,
        };
        opts.window_state.size.dimensions = LogicalSize::new(400.0, 300.0);
        opts.create_callback =
            azul_layout::callbacks::OptionCallback::Some(azul_layout::callbacks::Callback {
                cb: create_cb_installs_timer,
                ctx: OptionRefAny::None,
            });
        let mut window = HeadlessWindow::new(
            opts,
            state.clone(),
            event::SharedUndoManager::new(),
            AppConfig::default(),
            icon_provider,
            fc_cache,
            None,
        )
        .unwrap();
        inject_harness_font(&window);

        // Negative control: no timer is active at construction time.
        assert!(
            !window.has_active_timers(),
            "no timer may exist before invoke_create_callback"
        );
        assert_eq!(
            state
                .borrow_mut()
                .downcast_ref::<CreateState>()
                .unwrap()
                .fired,
            0
        );

        window.invoke_create_callback();

        assert_eq!(
            state
                .borrow_mut()
                .downcast_ref::<CreateState>()
                .unwrap()
                .fired,
            1,
            "create_callback must run with the APP data (parity with OS shells)"
        );
        assert!(
            window.has_active_timers(),
            "the timer installed by create_callback must land in the layout window (AddTimer \
             change applied)"
        );

        // Exactly once per window lifetime — a second lifecycle pass must
        // not re-fire it (OS shells consume the callback at window creation).
        window.invoke_create_callback();
        assert_eq!(
            state
                .borrow_mut()
                .downcast_ref::<CreateState>()
                .unwrap()
                .fired,
            1,
            "create_callback fired more than once"
        );
    }

    /// Verifies that `common::create_callback::invoke_create_callback` runs the callback with app
    /// data, applies returned changes, and leaves missing callbacks unchanged.
    #[test]
    fn the_shared_create_callback_function_runs_the_callback_and_applies_its_changes() {
        use azul_core::icon::{IconProviderHandle, SharedIconProvider};
        let state = Arc::new(RefCell::new(RefAny::new(CreateState { fired: 0 })));

        let fc_cache = Arc::new(FcFontCache::default());
        let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());
        let mut opts = WindowCreateOptions::default();
        opts.window_state.layout_callback = LayoutCallback {
            cb: harness_layout,
            ctx: OptionRefAny::None,
        };
        opts.window_state.size.dimensions = LogicalSize::new(400.0, 300.0);
        let mut window = HeadlessWindow::new(
            opts,
            state.clone(),
            event::SharedUndoManager::new(),
            AppConfig::default(),
            icon_provider,
            fc_cache,
            None,
        )
        .unwrap();
        inject_harness_font(&window);
        assert!(!window.has_active_timers(), "no timer before the callback ran");

        let callback =
            azul_layout::callbacks::OptionCallback::Some(azul_layout::callbacks::Callback {
                cb: create_cb_installs_timer,
                ctx: OptionRefAny::None,
            });
        crate::desktop::shell2::common::create_callback::invoke_create_callback(&mut window, callback);
        assert_eq!(
            state.borrow_mut().downcast_ref::<CreateState>().unwrap().fired,
            1,
            "the callback runs with the APP's data"
        );
        assert!(
            window.has_active_timers(),
            "the timer the callback added must land in the window (the AddTimer change is applied)"
        );

        crate::desktop::shell2::common::create_callback::invoke_create_callback(
            &mut window,
            azul_layout::callbacks::OptionCallback::None,
        );
        assert_eq!(
            state.borrow_mut().downcast_ref::<CreateState>().unwrap().fired,
            1,
            "no callback: nothing runs"
        );
    }

    #[test]
    fn damage_noop_relayout_is_clean() {
        let state = Arc::new(RefCell::new(RefAny::new(UiState {
            label: "Hello world".to_string(),
        })));
        let mut window = make_harness_window(&state);

        window.regenerate_layout().expect("initial layout");
        // Relayout again with identical state (unchanged DOM).
        window.regenerate_layout().expect("no-op relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] no-op relayout: damage={:?}", damage);

        // Relaying out an unchanged DOM must produce FrameDamage::None (no false-positive glyph
        // shifts).
        assert_eq!(
            damage,
            FrameDamage::None,
            "NO-OP relayout produced {:?} — an unchanged DOM must yield FrameDamage::None; \
             false-positive damage every frame defeats incremental rendering.",
            damage
        );
    }

    #[test]
    fn damage_box_paint_change_is_local() {
        let state = Arc::new(RefCell::new(RefAny::new(BoxState { red: false })));
        let mut window = make_window_with(&state, harness_layout_box);
        window.regenerate_layout().expect("initial layout");

        // Recolor the 100x50 box blue -> red. Pure paint change, no reflow.
        set_box_red(&state, true);
        window.regenerate_layout().expect("recolor");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] box recolor: damage={:?}", damage);

        // Recoloring a 100x50 box must damage roughly that box rather than the full 400x300 window.
        let window_area = 400.0 * 300.0;
        match damage_area(&damage) {
            Some(a) if a > 0.0 => assert!(
                a < window_area * 0.5,
                "box recolor damage area {} should be ~box-sized (~5000), not near-full-window {} \
                 — damage={:?}",
                a,
                window_area,
                damage
            ),
            other => panic!(
                "box recolor should produce bounded incremental damage, got area={:?} damage={:?}",
                other, damage
            ),
        }
    }

    #[test]
    fn damage_box_noop_clean() {
        let state = Arc::new(RefCell::new(RefAny::new(BoxState { red: false })));
        let mut window = make_window_with(&state, harness_layout_box);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("no-op relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] box no-op: damage={:?}", damage);

        // Unchanged non-text colored box must report FrameDamage::None, isolating general vs
        // text-shaping false positives.
        assert_eq!(
            damage,
            FrameDamage::None,
            "no-op relayout of a static box must be FrameDamage::None, got {:?}",
            damage
        );
    }

    #[test]
    fn perf_noop_relayout_under_budget() {
        let state = Arc::new(RefCell::new(RefAny::new(BoxState { red: false })));
        let mut window = make_window_with(&state, harness_layout_box);
        window.regenerate_layout().expect("initial layout");

        // Measure batches and take the fastest batch minimum so parallel test CPU scheduling does
        // not cause flakes (~1ms isolated vs ~3ms under saturation).
        let batches: u32 = 5;
        let per_batch: u32 = 40;
        let mut best = std::time::Duration::MAX;
        for _ in 0..batches {
            let start = std::time::Instant::now();
            for _ in 0..per_batch {
                window.regenerate_layout().expect("no-op relayout");
            }
            best = best.min(start.elapsed() / per_batch);
        }
        println!(
            "[perf] {} x {} no-op relayouts: fastest batch per={:?}",
            batches, per_batch, best
        );

        // Guard against order-of-magnitude caching regressions: a no-op relayout of a trivial DOM
        // takes ~117us in release (~17x headroom) and ~2.1-2.4ms in dev (~8x headroom).
        let budget = if cfg!(debug_assertions) {
            std::time::Duration::from_millis(20)
        } else {
            std::time::Duration::from_millis(2)
        };
        assert!(
            best < budget,
            "no-op relayout too slow: {:?}/relayout (budget {:?} for this profile, best of {} \
             batches) — incremental caching is not working; this is unusable for scrolling",
            best,
            budget,
            batches
        );
    }

    // Reflow / structural tests via a stacked grid of colored boxes

    /// A vertical stack of colored boxes; each entry is (width, height). Lets
    /// tests drive size reflow, sibling shifts, and structural add/remove with
    /// one layout callback.
    #[derive(Debug, Clone)]
    struct GridState {
        boxes: Vec<(f32, f32)>,
        /// Index of a box to paint a distinct color (for local-paint tests).
        highlight: Option<usize>,
    }

    extern "C" fn harness_layout_grid(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let (boxes, highlight) = data
            .downcast_ref::<GridState>()
            .map(|s| (s.boxes.clone(), s.highlight))
            .unwrap_or_default();
        let mut body = Dom::create_body();
        for (i, (w, h)) in boxes.iter().enumerate() {
            let color = if Some(i) == highlight {
                ColorU {
                    r: 30,
                    g: 220,
                    b: 30,
                    a: 255,
                } // highlighted box
            } else if i % 2 == 0 {
                ColorU {
                    r: 220,
                    g: 30,
                    b: 30,
                    a: 255,
                }
            } else {
                ColorU {
                    r: 30,
                    g: 30,
                    b: 220,
                    a: 255,
                }
            };
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(color)].into();
            body = body.with_child(
                Dom::create_div().with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(*w))),
                        CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                            *h,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                ),
            );
        }
        body
    }

    fn set_grid(state: &Arc<RefCell<RefAny>>, boxes: Vec<(f32, f32)>) {
        let mut g = state.borrow_mut();
        let r: &mut RefAny = &mut g;
        let mut opt = r.downcast_mut::<GridState>();
        if let Some(s) = opt.as_mut() {
            s.boxes = boxes;
        }
    }

    fn set_highlight(state: &Arc<RefCell<RefAny>>, highlight: Option<usize>) {
        let mut g = state.borrow_mut();
        let r: &mut RefAny = &mut g;
        let mut opt = r.downcast_mut::<GridState>();
        if let Some(s) = opt.as_mut() {
            s.highlight = highlight;
        }
    }

    /// Max bottom-edge Y across the damage (Full = +inf, None = 0).
    fn damage_max_y(d: &FrameDamage) -> f32 {
        match d {
            FrameDamage::None => 0.0,
            FrameDamage::Full => f32::INFINITY,
            FrameDamage::Rects(rs) => rs
                .iter()
                .map(|r| r.origin.y + r.size.height)
                .fold(0.0f32, f32::max),
        }
    }

    #[test]
    fn damage_box_size_reflow() {
        let state = Arc::new(RefCell::new(RefAny::new(GridState {
            boxes: vec![(100.0, 50.0)],
            highlight: None,
        })));
        let mut window = make_window_with(&state, harness_layout_grid);
        window.regenerate_layout().expect("initial layout");

        // Widen the box 100 -> 200 (same height). Pure size reflow.
        set_grid(&state, vec![(200.0, 50.0)]);
        window.regenerate_layout().expect("reflow");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] size reflow: damage={:?}", damage);

        // Widening must damage the bounded box region (old union new covering 200x50), neither
        // empty nor the full 400x300 window.
        let window_area = 400.0 * 300.0;
        match damage_area(&damage) {
            Some(a) if a > 0.0 => assert!(
                a < window_area * 0.5,
                "size reflow damage area {} should be box-sized (~10000), not near-full-window {} \
                 — damage={:?}",
                a,
                window_area,
                damage
            ),
            other => panic!(
                "size reflow should produce bounded incremental damage, got area={:?} damage={:?}",
                other, damage
            ),
        }
    }

    /// Verifies that shrinking or mixed-resizing a window repaints only changed regions (matching a
    /// full repaint) instead of the whole window.
    #[test]
    fn a_window_that_shrinks_repaints_only_what_changed() {
        use azul_core::geom::LogicalSize;
        let state = Arc::new(RefCell::new(RefAny::new(GridState {
            boxes: vec![(100.0, 50.0), (100.0, 50.0)],
            highlight: None,
        })));
        let mut window = make_window_sized(&state, harness_layout_grid, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        for (w, h) in [(380.0f32, 300.0f32), (380.0, 280.0), (395.0, 260.0)] {
            window
                .common
                .update_window_state(event::WindowStateSource::Os, |ws| {
                    ws.size.dimensions = LogicalSize::new(w, h);
                });
            window.regenerate_layout().expect("relayout at the new size");
            let damage = window.cpu_backend.last_frame_damage.clone();
            assert!(
                !damage.is_full(),
                "a resize to {w}x{h} that exposes at most a strip repainted the whole window"
            );
            let (diffs, first) = incremental_vs_full(&mut window);
            assert_eq!(
                diffs, 0,
                "the frame at {w}x{h} differs from a full repaint in {diffs} px, first at {first:?} \
                 (damage {damage:?})"
            );
        }
    }

    #[test]
    fn damage_reflow_shifts_sibling() {
        let state = Arc::new(RefCell::new(RefAny::new(GridState {
            boxes: vec![(100.0, 50.0), (100.0, 50.0)],
            highlight: None,
        })));
        let mut window = make_window_with(&state, harness_layout_grid);
        window.regenerate_layout().expect("initial layout");

        // Grow box1 height 50 -> 100 so box2 below it shifts down by 50.
        set_grid(&state, vec![(100.0, 100.0), (100.0, 50.0)]);
        window.regenerate_layout().expect("reflow");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] sibling shift: damage={:?}", damage);

        // Present damage must cover box2's new bottom (~158) even when pixels shift via blit, and
        // the rendered frame must match a full repaint.
        let present = window.cpu_backend.last_present_damage.clone();
        let max_y = damage_max_y(&present);
        assert!(
            max_y >= 140.0,
            "reflow-shift present damage must reach the shifted sibling (bottom ~158), got \
             max_y={} present={:?} paint={:?} — box2 would ghost/not show",
            max_y,
            present,
            damage
        );
        let (diffs, first) = incremental_vs_full(&mut window);
        assert_eq!(
            diffs, 0,
            "the reflow frame differs from a full repaint in {diffs} px, first at {first:?} \
             (paint {damage:?}, present {present:?})"
        );
    }

    #[test]
    fn damage_structural_add_covers_new_node() {
        let state = Arc::new(RefCell::new(RefAny::new(GridState {
            boxes: vec![(100.0, 50.0)],
            highlight: None,
        })));
        let mut window = make_window_with(&state, harness_layout_grid);
        window.regenerate_layout().expect("initial layout");

        // Add a second box below the first (structural change).
        set_grid(&state, vec![(100.0, 50.0), (100.0, 50.0)]);
        window.regenerate_layout().expect("add box");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] structural add: damage={:?}", damage);

        // Structural changes (differing item count) expect either FrameDamage::Full or rects
        // covering the new box (~y 58..108), never None.
        match &damage {
            FrameDamage::Full => {}
            FrameDamage::Rects(_) => {
                let max_y = damage_max_y(&damage);
                assert!(
                    max_y >= 90.0,
                    "structural add must damage the new box (~y 108), got max_y={} damage={:?}",
                    max_y,
                    damage
                );
            }
            FrameDamage::None => {
                panic!("structural add produced NO damage — the new box would never paint")
            }
        }
    }

    // Event-driven test harness and regression test ensuring one physical release fires
    // Hover(MouseUp) once because previous_window_state advances after each pass.

    #[derive(Debug, Clone)]
    struct ClickCounterState {
        hits: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn count_mouse_up(
        mut refany: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(s) = refany.downcast_ref::<ClickCounterState>() {
            s.hits.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn click_counter_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            events::{EventFilter, HoverEventFilter},
        };
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
            },
        };

        let hits = data
            .downcast_ref::<ClickCounterState>()
            .map(|s| s.hits.clone())
            .unwrap_or_default();
        Dom::create_body().with_child(
            Dom::create_div()
                .with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(
                            400.0,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                            300.0,
                        ))),
                    ]
                    .into(),
                )
                .with_callbacks(
                    vec![CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::MouseUp),
                        callback: CoreCallback {
                            cb: count_mouse_up as usize,
                            ctx: azul_core::refany::OptionRefAny::None,
                        },
                        refany: RefAny::new(ClickCounterState { hits }),
                    }]
                    .into(),
                ),
        )
    }

    #[test]
    fn a_mouse_release_invokes_its_hover_callback_exactly_once() {
        use azul_core::events::MouseButton;

        let hits = Arc::new(core::sync::atomic::AtomicUsize::new(0));
        let state = Arc::new(RefCell::new(RefAny::new(ClickCounterState {
            hits: hits.clone(),
        })));
        let mut window = make_window_with(&state, click_counter_layout);
        window.regenerate_layout().expect("initial layout");

        step(&mut window, HeadlessEvent::MouseMove { x: 200.0, y: 150.0 });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );
        assert_eq!(
            hits.load(core::sync::atomic::Ordering::SeqCst),
            1,
            "one release fires the Hover(MouseUp) callback once"
        );

        // Extra passes without state changes (e.g. redraw ticks) must not re-fire the consumed
        // click delta.
        for _ in 0..3 {
            use crate::desktop::shell2::common::event::PlatformWindow;
            let _ = window.process_window_events(0);
        }
        assert_eq!(
            hits.load(core::sync::atomic::Ordering::SeqCst),
            1,
            "a pass without a state change must not re-dispatch the release"
        );

        // A genuine second click still works (the delta is consumed, not lost).
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );
        assert_eq!(
            hits.load(core::sync::atomic::Ordering::SeqCst),
            2,
            "the second click fires exactly once more"
        );
    }

    // Slider drag tests: moving thumb via set_css_property(margin-left) while on_value_change
    // triggers RefreshDom.

    #[derive(Debug, Clone)]
    struct SliderUiState {
        slider_value: f32,
        interactions: usize,
    }

    extern "C" fn slider_demo_on_change(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
        _state: azul_layout::widgets::slider::SliderState,
    ) -> azul_core::callbacks::Update {
        if let Some(mut s) = data.downcast_mut::<SliderUiState>() {
            // Exactly what apps/widgets does: count the callback,
            // do NOT store the value, refresh.
            s.interactions += 1;
        }
        azul_core::callbacks::Update::RefreshDom
    }

    extern "C" fn slider_demo_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::refany::OptionRefAny;
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions as C,
            props::{
                layout::spacing::{
                    LayoutPaddingBottom, LayoutPaddingLeft, LayoutPaddingRight, LayoutPaddingTop,
                },
                property::CssProperty,
            },
        };
        use azul_layout::widgets::slider::{Slider, SliderOnValueChangeCallback};

        let (value, interactions) = data
            .downcast_ref::<SliderUiState>()
            .map(|s| (s.slider_value, s.interactions))
            .unwrap_or((0.0, 0));
        let caption = format!("callbacks fired so far: {interactions}");
        Dom::create_body()
            .with_css_props(
                vec![
                    C::simple(CssProperty::const_padding_top(LayoutPaddingTop::const_px(
                        20,
                    ))),
                    C::simple(CssProperty::const_padding_right(
                        LayoutPaddingRight::const_px(20),
                    )),
                    C::simple(CssProperty::const_padding_bottom(
                        LayoutPaddingBottom::const_px(20),
                    )),
                    C::simple(CssProperty::const_padding_left(
                        LayoutPaddingLeft::const_px(20),
                    )),
                ]
                .into(),
            )
            .with_child(Dom::create_div().with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(caption.as_str()),
            ))
            .with_child(
                Slider::create(value, 0.0, 100.0)
                    .with_on_value_change(
                        data.clone(),
                        SliderOnValueChangeCallback {
                            cb: slider_demo_on_change,
                            ctx: OptionRefAny::None,
                        },
                    )
                    .dom(),
            )
    }

    /// Reads the slider's `dragging` flag from the current DOM's track node after `RefreshDom`, or
    /// `None` if absent.
    fn slider_dragging(window: &HeadlessWindow) -> Option<bool> {
        use azul_core::dom::{DomId, IdOrClass};
        use azul_layout::widgets::slider::SliderStateWrapper;

        let lw = window.common.layout_window.as_ref()?;
        let dom = lw.layout_results.get(&DomId { inner: 0 })?;
        for data in dom.styled_dom.node_data.as_container().internal.iter() {
            let is_track = data.get_ids_and_classes().iter().any(|c| match c {
                IdOrClass::Class(s) => s.as_str() == "__azul-native-slider",
                IdOrClass::Id(_) => false,
            });
            if !is_track {
                continue;
            }
            let mut state = data.callbacks.as_ref().first()?.refany.clone();
            let w = state.downcast_ref::<SliderStateWrapper>()?;
            return Some(w.dragging);
        }
        None
    }

    /// Renders a full repaint of the window's current display list on a fresh backend with no
    /// retained pixels.
    fn full_repaint_of(window: &mut HeadlessWindow) -> azul_layout::cpurender::AzulPixmap {
        let ws = window.common.current_window_state();
        let (w, h, dpi) = (
            ws.size.dimensions.width,
            ws.size.dimensions.height,
            ws.size.dpi as f32 / 96.0,
        );
        let mut fresh = CpuBackend {
            follow_system_background: false,
            ..CpuBackend::new()
        };
        let lw = window.common.layout_window.as_ref().expect("layout window");
        fresh.render_frame(lw, &window.common.renderer_resources, w, h, dpi);
        fresh
            .last_frame
            .as_ref()
            .expect("full frame")
            .clone_pixmap()
    }

    /// Pixel-diffs the window's incrementally presented frame against a fresh full repaint; returns
    /// `(differing_pixels, first_diff)`.
    fn incremental_vs_full(window: &mut HeadlessWindow) -> (usize, Option<(u32, u32)>) {
        let incremental = window
            .cpu_backend
            .last_frame
            .as_ref()
            .expect("incremental frame")
            .clone_pixmap();
        let full = full_repaint_of(window);
        assert_eq!(incremental.width(), full.width());
        assert_eq!(incremental.height(), full.height());
        let (a, b) = (incremental.data(), full.data());
        let mut diffs = 0usize;
        let mut first: Option<(u32, u32)> = None;
        for i in (0..a.len().min(b.len())).step_by(4) {
            if a[i] != b[i] || a[i + 1] != b[i + 1] || a[i + 2] != b[i + 2] {
                diffs += 1;
                if first.is_none() {
                    let px = (i / 4) as u32;
                    first = Some((px % incremental.width(), px / incremental.width()));
                }
            }
        }
        (diffs, first)
    }

    #[test]
    fn dragging_the_slider_leaves_no_thumb_behind() {
        use azul_core::events::MouseButton;

        let state = Arc::new(RefCell::new(RefAny::new(SliderUiState {
            slider_value: 40.0,
            interactions: 0,
        })));
        let mut window = make_window_sized(&state, slider_demo_layout, 400.0, 160.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let thumb = rects_by_class(&window, "__azul-native-slider-thumb");
        assert_eq!(thumb.len(), 1, "one thumb: {thumb:?}");
        let thumb0 = thumb[0];
        let track = rects_by_class(&window, "__azul-native-slider");
        assert_eq!(track.len(), 1, "one track: {track:?}");
        let track = track[0];
        let y = thumb0.origin.y + thumb0.size.height / 2.0;
        let x0 = thumb0.origin.x + thumb0.size.width / 2.0;
        println!("[slider] track={track:?} thumb={thumb0:?}");

        step(&mut window, HeadlessEvent::MouseMove { x: x0, y });
        let press_damage = step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        println!(
            "[slider] press: dragging={:?} damage={press_damage:?} thumb={:?}",
            slider_dragging(&window),
            rects_by_class(&window, "__azul-native-slider-thumb")
        );
        let (d, f) = incremental_vs_full(&mut window);
        assert_eq!(d, 0, "after the press: {d} stale px, first at {f:?}");

        // A drag: the cursor walks right across the rail in steps, like a
        // real pointer does, and every presented frame must match a full
        // repaint of what layout says is on screen.
        let mut prev_thumb = thumb0;
        for (i, dx) in [24.0f32, 48.0, 72.0, 96.0].iter().enumerate() {
            let x = x0 + dx;
            let damage = step(&mut window, HeadlessEvent::MouseMove { x, y });
            let now = rects_by_class(&window, "__azul-native-slider-thumb");
            let fired = state
                .borrow_mut()
                .downcast_ref::<SliderUiState>()
                .map(|s| s.interactions)
                .unwrap_or(0);
            println!(
                "[slider] move {i}: cursor x={x} thumb={now:?} (was {prev_thumb:?}) \
                 callbacks={fired} damage={damage:?} dragging={:?}",
                slider_dragging(&window)
            );
            let (diffs, first) = incremental_vs_full(&mut window);
            assert_eq!(
                diffs, 0,
                "drag step {i} (cursor x={x}): the presented frame differs from a full repaint of \
                 the same display list in {diffs} px, first at {first:?} — a thumb ghost / stale \
                 pixels on a real screen. thumb now {now:?}, before {prev_thumb:?}, damage \
                 {damage:?}"
            );
            if let Some(r) = now.first() {
                prev_thumb = *r;
            }
        }
        // Drag must continue tracking the pointer across RefreshDom rebuilds, mapping cursor
        // fraction across (track - thumb) travel.
        let last_x = x0 + 96.0;
        let fraction = ((last_x - track.origin.x) / track.size.width).clamp(0.0, 1.0);
        let expected_x =
            track.origin.x + (fraction * (track.size.width - thumb0.size.width)).round();
        assert!(
            (prev_thumb.origin.x - expected_x).abs() <= 1.0,
            "the thumb did not follow the drag: at {prev_thumb:?}, expected x≈{expected_x} for \
             cursor x={last_x} (started at {thumb0:?})"
        );
        assert_eq!(
            slider_dragging(&window),
            Some(true),
            "still dragging inside the track"
        );

        // Leaving the track ends the drag while keeping the thumb at its last in-track position and
        // preserving exact frame output.
        let outside_x = track.origin.x + track.size.width + 2.0;
        step(&mut window, HeadlessEvent::MouseMove { x: outside_x, y });
        let (diffs, first) = incremental_vs_full(&mut window);
        assert_eq!(
            diffs, 0,
            "after leaving the track: {diffs} stale px, first at {first:?}"
        );
        assert_eq!(
            slider_dragging(&window),
            Some(false),
            "leaving the track ends the drag"
        );
        let parked = rects_by_class(&window, "__azul-native-slider-thumb");
        assert_eq!(
            parked.first().map(|r| r.origin.x),
            Some(prev_thumb.origin.x)
        );

        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );
        assert_eq!(slider_dragging(&window), Some(false), "released");
    }

    // Text selection survival across relayout: layout_document must receive the active selection
    // map so resize/restyle passes do not clear SelectionRects.

    extern "C" fn selection_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body()
            .with_child(
                Dom::create_p_with_text("Azul Widget Showcase")
                    .with_ids_and_classes(vec![azul_core::dom::IdOrClass::Class("h".into())].into())
                    .with_css("font-size: 24px; margin: 10px;"),
            )
            .with_child(
                Dom::create_p_with_text("Every built-in widget (callbacks fired so far: 0)")
                    .with_ids_and_classes(
                        vec![azul_core::dom::IdOrClass::Class("sub".into())].into(),
                    )
                    .with_css("font-size: 14px; margin: 10px;"),
            )
    }

    fn selection_rect_count(window: &HeadlessWindow) -> usize {
        use azul_core::dom::DomId;
        let Some(lw) = window.common.layout_window.as_ref() else {
            return 0;
        };
        let Some(lr) = lw.layout_results.get(&DomId { inner: 0 }) else {
            return 0;
        };
        lr.display_list
            .items
            .iter()
            .filter(|it| matches!(it, DisplayListItem::SelectionRect { .. }))
            .count()
    }

    #[test]
    fn a_text_selection_survives_a_relayout() {
        use azul_core::events::MouseButton;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, selection_layout, 500.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let heading = rects_by_class(&window, "h");
        let subtitle = rects_by_class(&window, "sub");
        assert_eq!(heading.len(), 1, "{heading:?}");
        assert_eq!(subtitle.len(), 1, "{subtitle:?}");
        let (h, sub) = (heading[0], subtitle[0]);

        // Press inside the heading's first glyphs, drag into the subtitle.
        let start = (h.origin.x + 6.0, h.origin.y + h.size.height / 2.0);
        let end = (
            sub.origin.x + sub.size.width * 0.5,
            sub.origin.y + sub.size.height / 2.0,
        );
        step(
            &mut window,
            HeadlessEvent::MouseMove {
                x: start.0,
                y: start.1,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        for i in 1..=6 {
            let t = i as f32 / 6.0;
            step(
                &mut window,
                HeadlessEvent::MouseMove {
                    x: start.0 + (end.0 - start.0) * t,
                    y: start.1 + (end.1 - start.1) * t,
                },
            );
        }
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );

        let cross_block = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.text_edit_manager.get_cross_block_selection().cloned());
        assert!(
            cross_block.is_some(),
            "dragging from the heading into the subtitle must produce a cross-block selection"
        );
        let before = selection_rect_count(&window);
        assert!(before > 0, "the selection must be painted after the drag");

        // Force the layout path via a resize with the same DOM.
        window.snapshot_window_state_baseline("headless.test.selection_resize");
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions.width = 560.0;
            });
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
        let _ = window.process_window_events(0);
        window.regenerate_layout().expect("relayout after resize");

        let after = selection_rect_count(&window);
        assert!(
            after > 0,
            "the selection band vanished on relayout ({before} SelectionRect(s) before, {after} \
             after): the layout path must paint the live selection, not an empty map"
        );
        assert!(
            window
                .common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.text_edit_manager.get_cross_block_selection())
                .is_some(),
            "the selection state itself must survive the relayout"
        );
    }

    // Hit-tester synchronization on relayout-only passes: CommonWindowState::incremental_relayout
    // rebuilds the CPU hit-tester so moved nodes remain clickable.

    extern "C" fn right_aligned_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body()
            .with_css(
                "display: flex; flex-direction: row; justify-content: flex-end; width: 100%; \
                 height: 100%; margin: 0;",
            )
            .with_child(
                Dom::create_div()
                    .with_ids_and_classes(
                        vec![azul_core::dom::IdOrClass::Class("target".into())].into(),
                    )
                    .with_css(
                        "width: 40px; height: 40px; flex-grow: 0; flex-shrink: 0; background: red;",
                    ),
            )
    }

    /// Does the window's CPU hit-tester report a `.target` node at (x, y)?
    fn cpu_hit_tester_hits_class(window: &HeadlessWindow, class: &str, x: f32, y: f32) -> bool {
        use azul_core::{dom::IdOrClass, geom::LogicalPosition};

        let Some(ht) = window.common.cpu_hit_tester.as_ref() else {
            panic!("the headless window must own a CPU hit-tester");
        };
        let Some(lw) = window.common.layout_window.as_ref() else {
            return false;
        };
        ht.hit_test(LogicalPosition::new(x, y))
            .into_iter()
            .any(|(dom, node)| {
                lw.layout_results
                    .get(&dom)
                    .and_then(|lr| {
                        lr.styled_dom
                            .node_data
                            .as_container()
                            .internal
                            .get(node.index())
                            .map(|data| {
                                data.get_ids_and_classes().iter().any(|c| match c {
                                    IdOrClass::Class(s) => s.as_str() == class,
                                    IdOrClass::Id(_) => false,
                                })
                            })
                    })
                    .unwrap_or(false)
            })
    }

    #[test]
    fn a_relayout_only_pass_rebuilds_the_hit_tester() {
        use crate::desktop::shell2::common::event::{IncrementalRelayout, PlatformWindow};

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, right_aligned_layout, 300.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let before = rects_by_class(&window, "target");
        assert_eq!(before.len(), 1, "{before:?}");
        assert!(
            (before[0].origin.x - 260.0).abs() < 1.0,
            "a 40 px box right-aligned in a 300 px window starts at x = 260: {before:?}"
        );
        assert!(
            cpu_hit_tester_hits_class(&window, "target", 280.0, 20.0),
            "after the full layout the hit-tester must find the box at its position"
        );

        // Widen the window through the coalesced resize relayout-only fast path (no DOM rebuild).
        window.snapshot_window_state_baseline("headless.test.relayout_only_hit_tester");
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions.width = 500.0;
            });
        let mut debug_messages = None;
        window
            .incremental_relayout_dispatching(IncrementalRelayout::Resize, &mut debug_messages)
            .expect("resize fast path");

        let after = rects_by_class(&window, "target");
        assert_eq!(after.len(), 1, "{after:?}");
        assert!(
            (after[0].origin.x - 460.0).abs() < 1.0,
            "layout itself must have moved the box to x = 460: {after:?}"
        );
        assert!(
            cpu_hit_tester_hits_class(&window, "target", 480.0, 20.0),
            "STALE HIT-TESTER: layout moved the box to x = 460 but the hit-tester still answers \
             for the 300 px window — the relayout-only path skipped the rebuild"
        );
        assert!(
            !cpu_hit_tester_hits_class(&window, "target", 280.0, 20.0),
            "the box's OLD position must no longer hit it"
        );

        // The restyle flavour takes the same tail.
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions.width = 400.0;
            });
        window
            .incremental_relayout_dispatching(IncrementalRelayout::Restyle, &mut debug_messages)
            .expect("restyle relayout");
        assert!(
            cpu_hit_tester_hits_class(&window, "target", 380.0, 20.0),
            "the restyle relayout must rebuild the hit-tester too"
        );
    }

    /// Verifies that a resize not crossing breakpoints takes `IncrementalRelayout::Resize`
    /// (preserving per-node layout caches and patched display lists) rather than a full restyle
    /// reconcile.
    #[test]
    fn a_resize_takes_the_fast_path_the_desktop_shells_take() {
        use azul_core::geom::LogicalSize;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, right_aligned_layout, 300.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        // The rebuild a new window is born owing: the frame path consumes it,
        // the direct calls above do not, and it would win over the resize.
        let _ = window.common.take_regeneration();

        let full = window.common.request_regeneration_for_resize(
            LogicalSize::new(300.0, 100.0),
            LogicalSize::new(500.0, 100.0),
        );
        assert!(!full, "no breakpoint is crossed: the fast path is latched");
        window.snapshot_window_state_baseline("headless.test.resize_fast_path");
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions = LogicalSize::new(500.0, 100.0);
            });

        // The frame the latch asked for.
        window.service_frame(azul_core::events::ProcessEventResult::DoNothing);

        let skipped = window
            .common
            .layout_window
            .as_ref()
            .expect("the window has a layout window")
            .layout_cache
            .last_reconcile_was_skipped;
        assert!(
            skipped,
            "the resize must run the shells' fast path (`resize_only_hint`: the retained tree, \
             reconcile skipped), not the restyle relayout"
        );
        let after = rects_by_class(&window, "target");
        assert_eq!(after.len(), 1, "{after:?}");
        assert!(
            (after[0].origin.x - 460.0).abs() < 1.0,
            "the fast path laid the box out at the new width (x = 460): {after:?}"
        );
        assert!(
            cpu_hit_tester_hits_class(&window, "target", 480.0, 20.0),
            "and the frame's hit-tester follows it"
        );
    }

    // VirtualView updates on unchanged DOMs: fingerprint-identical RefreshDom exits still queue
    // views and rebuild the CPU hit-tester.

    /// What the VirtualView renders from: a model the app mutates in place.
    struct VvCounter {
        value: u32,
    }

    /// App state holding the same `RefAny` across builds so DOM fingerprints stay equal.
    struct VvAppState {
        content: RefAny,
    }

    static VV_INVOCATIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    extern "C" fn counter_view_render(
        data: RefAny,
        info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        use azul_core::geom::{LogicalPosition, LogicalRect};
        VV_INVOCATIONS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut data = data;
        let value = data
            .downcast_ref::<VvCounter>()
            .map(|c| c.value)
            .unwrap_or(u32::MAX);
        let size = info.get_bounds().get_logical_size();
        let rect = LogicalRect::new(LogicalPosition::zero(), size);
        azul_core::callbacks::VirtualViewReturn {
            dom: azul_core::dom::OptionDom::Some(
                Dom::create_div()
                    .with_child(Dom::create_p_with_text(format!("value {value}").as_str())),
            ),
            materialized: rect,
            virtual_rect: rect,
        }
    }

    extern "C" fn counter_view_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let content = data
            .downcast_ref::<VvAppState>()
            .map(|s| s.content.clone())
            .expect("app state");
        Dom::create_body().with_child(
            Dom::create_virtual_view(
                content,
                azul_core::callbacks::VirtualViewCallback::create(counter_view_render),
            )
            .with_css("width: 200px; height: 100px;"),
        )
    }

    /// Returns debug-formatted text nodes across all nested `VirtualView` DOMs.
    fn nested_dom_texts(window: &HeadlessWindow) -> Vec<String> {
        use azul_core::dom::NodeType;
        let Some(lw) = window.common.layout_window.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (dom_id, lr) in &lw.layout_results {
            if dom_id.inner == 0 {
                continue;
            }
            for nd in lr.styled_dom.node_data.as_container().internal.iter() {
                if let NodeType::Text(_) = nd.get_node_type() {
                    out.push(format!("{:?}", nd.get_node_type()));
                }
            }
        }
        out
    }

    fn pending_virtual_view_updates(window: &HeadlessWindow) -> usize {
        window.common.layout_window.as_ref().map_or(0, |lw| {
            lw.pending_virtual_view_updates
                .values()
                .map(|m| m.len())
                .sum()
        })
    }

    /// The nested DOM, node and laid-out width of the text `text` in a
    /// VirtualView's content: the width its paragraph's inline layout has.
    fn nested_text_width(
        window: &HeadlessWindow,
        text: &str,
    ) -> Option<(azul_core::dom::DomId, azul_core::id::NodeId, f32)> {
        use azul_core::{dom::NodeType, id::NodeId};
        let lw = window.common.layout_window.as_ref()?;
        for (dom_id, lr) in &lw.layout_results {
            if dom_id.inner == 0 {
                continue;
            }
            let nodes = lr.styled_dom.node_data.as_container();
            let hierarchy = lr.styled_dom.node_hierarchy.as_container();
            for (i, nd) in nodes.internal.iter().enumerate() {
                let NodeType::Text(t) = nd.get_node_type() else {
                    continue;
                };
                if t.as_ref().as_str() != text {
                    continue;
                }
                let node = NodeId::new(i);
                let parent = hierarchy[node].parent_id()?;
                let index = *lr.layout_tree.dom_to_layout.get(&parent)?.first()?;
                // The cache entry's bounds: the sparse layout is retired once the dense text
                // holds the clusters, and then has no items to measure.
                let width = lr
                    .layout_tree
                    .get_cached_inline_layout_for_node(index.index())?
                    .overflow
                    .unclipped_bounds
                    .width;
                return Some((*dom_id, node, width));
            }
        }
        None
    }

    /// A text the app changes inside a VirtualView's content
    /// (`change_node_text`) is laid out again on the relayout that follows,
    /// though the view itself is kept and its callback does not run.
    #[test]
    fn a_text_change_inside_a_virtual_view_lays_the_view_out_again() {
        use azul_core::styled_dom::NodeHierarchyItemId;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(VvAppState {
            content: RefAny::new(VvCounter { value: 0 }),
        })));
        let mut window = make_window_sized(&state, counter_view_layout, 300.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        window.common.drain_virtual_view_updates();
        let (dom, node, before) =
            nested_text_width(&window, "value 0").expect("harness: the view shows its text");

        let longer = "value 0 and then a much longer label";
        let r = window.apply_user_change(&azul_layout::callbacks::CallbackChange::ChangeNodeText {
            node_id: azul_core::dom::DomNodeId {
                dom,
                node: NodeHierarchyItemId::from_crate_internal(Some(node)),
            },
            text: longer.into(),
        });
        window.service_frame(r);

        let (_, _, after) = nested_text_width(&window, longer)
            .expect("the view's DOM holds the new text");
        assert!(
            after > before + 40.0,
            "the view's paragraph still has its old width {after} (was {before}): the kept view \
             was not laid out again"
        );
    }

    /// Verifies that `VirtualView` re-renders request a repaint rather than rebuilding the host
    /// window's display list.
    #[test]
    fn a_views_re_render_is_a_repaint_and_not_a_rebuild_of_the_hosts_display_list() {
        use azul_core::events::ProcessEventResult;
        use azul_layout::callbacks::CallbackChange;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(VvAppState {
            content: RefAny::new(VvCounter { value: 0 }),
        })));
        let mut window = make_window_sized(&state, counter_view_layout, 300.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        window.common.drain_virtual_view_updates();
        let (dom_id, node_id) = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.virtual_view_manager.all_view_keys().first().copied())
            .expect("premise: the page holds a view");

        let one = window.apply_user_change(&CallbackChange::UpdateVirtualView { dom_id, node_id });
        assert_eq!(
            one,
            ProcessEventResult::ShouldReRenderCurrentWindow,
            "the host's display list does not change: a repaint, not a rebuild"
        );
        assert_eq!(
            pending_virtual_view_updates(&window),
            1,
            "the view is queued for the frame's drain"
        );
        assert!(
            window.common.drain_virtual_view_updates(),
            "and the drain renders it"
        );

        let all = window.apply_user_change(&CallbackChange::UpdateAllVirtualViews);
        assert_eq!(all, ProcessEventResult::ShouldReRenderCurrentWindow);
        assert_eq!(pending_virtual_view_updates(&window), 1);
        assert!(window.common.drain_virtual_view_updates());
    }

    // Hovering paint-only text labels inside a VirtualView must not trigger full-window layout or
    // rebuild the root display list.

    /// What the labels of the view saw: how often the pointer entered and left one.
    #[derive(Clone)]
    struct LabelHovers {
        enters: Arc<std::sync::atomic::AtomicUsize>,
        leaves: Arc<std::sync::atomic::AtomicUsize>,
        /// What the labels' `:hover` rule declares.
        hover: &'static str,
    }

    /// Paint-only hover background style for labels.
    const LABEL_HOVER_PAINT: &str = "background: rgba(66, 134, 244, 0.35);";

    extern "C" fn label_entered(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(h) = data.downcast_ref::<LabelHovers>() {
            h.enters.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn label_left(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(h) = data.downcast_ref::<LabelHovers>() {
            h.leaves.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    /// Six rows of twelve labels, 36 px apart, 40 px between the rows: the label of row `r`,
    /// column `c` is in the view at (10 + 36 c, 20 + 40 r), 12 px high.
    extern "C" fn labels_view_render(
        mut data: RefAny,
        info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        use azul_core::{
            events::{EventFilter, HoverEventFilter},
            geom::{LogicalPosition, LogicalRect},
        };
        let hovers = data
            .downcast_ref::<LabelHovers>()
            .map(|h| h.clone())
            .expect("the view's data");
        let mut labels = Vec::new();
        for row in 0..6 {
            for col in 0..12 {
                let css = format!(
                    "position: absolute; left: {}px; top: {}px; transform-origin: 0px 9px; \
                     transform: rotate(0deg); font-size: 12px; line-height: 1; \
                     letter-spacing: 0px; color: #222222; font-family: sans-serif; \
                     white-space: pre; cursor: pointer; text-shadow: 0px 0px 0px 1px #ffffff; \
                     :hover {{ {} }}",
                    10 + col * 36,
                    20 + row * 40,
                    hovers.hover,
                );
                labels.push(
                    Dom::create_span_with_text(format!("Ab{row}{col}"))
                        .with_css(&css)
                        .with_callback(
                            EventFilter::Hover(HoverEventFilter::MouseEnter),
                            RefAny::new(hovers.clone()),
                            label_entered as usize,
                        )
                        .with_callback(
                            EventFilter::Hover(HoverEventFilter::MouseLeave),
                            RefAny::new(hovers.clone()),
                            label_left as usize,
                        ),
                );
            }
        }
        let rect = LogicalRect::new(LogicalPosition::zero(), info.get_bounds().get_logical_size());
        azul_core::callbacks::VirtualViewReturn {
            dom: azul_core::dom::OptionDom::Some(Dom::create_div().with_children(labels.into())),
            materialized: rect,
            virtual_rect: rect,
        }
    }

    /// A sidebar of fifteen hundred rows (three thousand items in the window's list), the view
    /// of the labels at (100, 0), 500 x 300.
    extern "C" fn labels_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let content = data
            .downcast_ref::<VvAppState>()
            .map(|s| s.content.clone())
            .expect("app state");
        let mut sidebar =
            Dom::create_div().with_css("width: 100px; height: 300px; overflow: hidden;");
        for i in 0..1_500 {
            sidebar = sidebar.with_child(Dom::create_div().with_css(if i % 2 == 0 {
                "height: 3px; background: #dde6f5; border-bottom: 1px solid #888888;"
            } else {
                "height: 3px; background: #f5e6dd; border-bottom: 1px solid #888888;"
            }));
        }
        Dom::create_body()
            .with_css("margin: 0px; background: #ffffff;")
            .with_child(sidebar)
            .with_child(
                Dom::create_virtual_view(
                    content,
                    azul_core::callbacks::VirtualViewCallback::create(labels_view_render),
                )
                .with_css("position: absolute; left: 100px; top: 0px; width: 500px; height: 300px;"),
            )
    }

    fn labels_window() -> (HeadlessWindow, LabelHovers) {
        labels_window_hovering(LABEL_HOVER_PAINT)
    }

    /// [`labels_window`] with the labels' `:hover` rule declaring `hover`.
    fn labels_window_hovering(hover: &'static str) -> (HeadlessWindow, LabelHovers) {
        labels_window_under(hover, azul_layout::window::WindowSwitches::default())
    }

    /// [`labels_window`] configured to bind state colors lazily when painted rather than during
    /// display-list build.
    fn labels_window_bound_when_painted() -> (HeadlessWindow, LabelHovers) {
        let mut switches = azul_layout::window::WindowSwitches::default();
        switches.set_state_colors_from_the_build(Some(false));
        labels_window_under(LABEL_HOVER_PAINT, switches)
    }

    /// [`labels_window_hovering`] with the window's switches chosen before its first layout.
    fn labels_window_under(
        hover: &'static str,
        switches: azul_layout::window::WindowSwitches,
    ) -> (HeadlessWindow, LabelHovers) {
        use std::sync::atomic::AtomicUsize;

        let hovers = LabelHovers {
            enters: Arc::new(AtomicUsize::new(0)),
            leaves: Arc::new(AtomicUsize::new(0)),
            hover,
        };
        let state = Arc::new(RefCell::new(RefAny::new(VvAppState {
            content: RefAny::new(hovers.clone()),
        })));
        let mut window = make_window_sized(&state, labels_layout, 600.0, 300.0);
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .switches = switches;
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        window.common.drain_virtual_view_updates();
        // The request the layouts above left is served by the first frame: not the pointer's.
        let _ = window.common.take_regeneration();
        (window, hovers)
    }

    /// Returns weak references to the window and view display lists to verify allocation identity
    /// across rebuilds without pinning addresses.
    fn lists_of(
        window: &HeadlessWindow,
    ) -> (
        std::sync::Weak<azul_layout::solver3::display_list::DisplayList>,
        std::sync::Weak<azul_layout::solver3::display_list::DisplayList>,
    ) {
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let weak = |dom: azul_core::dom::DomId| {
            std::sync::Arc::downgrade(&lw.layout_results[&dom].display_list)
        };
        let child = *lw
            .layout_results
            .keys()
            .find(|dom| dom.inner != 0)
            .expect("the view's DOM");
        (weak(azul_core::dom::DomId::ROOT_ID), weak(child))
    }

    /// Counts pixels matching the hover color over white (`rgba(66, 134, 244, 0.35)`) inside `(x,
    /// y, w, h)`.
    fn bluish_pixels(window: &HeadlessWindow, (x, y, w, h): (u32, u32, u32, u32)) -> usize {
        let frame = window
            .cpu_backend
            .last_frame
            .as_ref()
            .expect("the window has drawn a frame");
        let mut n = 0;
        for py in y..y + h {
            for px in x..x + w {
                let i = ((py * frame.width() + px) * 4) as usize;
                let d = frame.data();
                if d[i + 2] > d[i].saturating_add(40) {
                    n += 1;
                }
            }
        }
        n
    }

    /// Verifies that 30 pointer moves over 10 labels with lazy state-color binding run no layout,
    /// no root list rebuild, and at most one view list patch/rebuild per move.
    #[test]
    fn a_mouse_move_over_the_text_of_labels_costs_no_layout_and_no_rebuild_of_the_windows_list() {
        a_sweep_over_the_labels(false);
    }

    /// Verifies that with eager state-color key binding (`bind_state_colors`), hovering labels
    /// allocates no new view display list and emits zero `dl_node_patches`.
    #[test]
    fn a_mouse_move_over_the_text_of_labels_changes_no_list() {
        a_sweep_over_the_labels(true);
    }

    /// Runs the label hover sweep; when `by_value` is true, hover colors bind to keys eagerly so
    /// the view display list allocation stays unchanged.
    fn a_sweep_over_the_labels(by_value: bool) {
        use std::sync::atomic::Ordering;

        let (mut window, hovers) = if by_value {
            labels_window()
        } else {
            labels_window_bound_when_painted()
        };
        // The pointer arrives over empty ground; the baseline is taken from there.
        step(&mut window, HeadlessEvent::MouseMove { x: 300.0, y: 290.0 });
        let (root_before, child_before) = lists_of(&window);
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .frame_report
            .reset_counters();

        let moves = 30;
        for i in 0..moves {
            step(
                &mut window,
                HeadlessEvent::MouseMove {
                    x: 112.0 + 12.0 * i as f32,
                    y: 26.0,
                },
            );
        }

        let enters = hovers.enters.load(Ordering::SeqCst);
        let leaves = hovers.leaves.load(Ordering::SeqCst);
        assert!(
            enters >= 8 && leaves >= 8,
            "premise: the pointer went over the labels ({enters} entered, {leaves} left)"
        );
        let report = window
            .common
            .layout_window
            .as_ref()
            .expect("a layout window")
            .frame_report
            .clone();
        assert_eq!(
            report.layout_passes, 0,
            "a hover that changes a colour lays nothing out: {report:?}"
        );
        assert_eq!(report.dom_regenerations, 0, "{report:?}");
        let (root_after, child_after) = lists_of(&window);
        assert!(
            std::ptr::eq(root_after.as_ptr(), root_before.as_ptr()),
            "the window's list (thousands of items) was not rebuilt for a label's hover"
        );
        if by_value {
            assert!(
                std::ptr::eq(child_after.as_ptr(), child_before.as_ptr()),
                "the view's list is the list it was: a hover colour is the value of a key"
            );
            assert_eq!(
                (report.dl_rebuilds, report.dl_node_patches),
                (0, 0),
                "no list was built and none was patched"
            );
            return;
        }
        assert!(
            !std::ptr::eq(child_after.as_ptr(), child_before.as_ptr()),
            "the view's list is what holds the label: it is another list now"
        );
        // Hover backgrounds patch into the existing view list via patch_restyled_decorations or
        // rebuild it; at most one operation per move.
        assert!(
            (1..=moves).contains(&((report.dl_rebuilds + report.dl_node_patches) as usize)),
            "one rebuild or one patch of the view's list a move at most, got {} + {}",
            report.dl_rebuilds,
            report.dl_node_patches
        );
    }

    /// Verifies that the hovered label draws its hover color and clears it when the pointer leaves.
    #[test]
    fn the_label_under_the_pointer_is_drawn_with_its_hover_background() {
        let (mut window, _hovers) = labels_window();
        step(&mut window, HeadlessEvent::MouseMove { x: 300.0, y: 290.0 });
        // The first label of the first row: (10, 20) in the view, at (110, 20) in the window.
        let label = (110, 20, 24, 12);
        // Include glyph anti-aliasing fringes in the plain-label baseline.
        let plain = bluish_pixels(&window, label);

        step(&mut window, HeadlessEvent::MouseMove { x: 114.0, y: 26.0 });
        let hovered = bluish_pixels(&window, label);
        assert!(
            hovered > plain + 30,
            "the hovered label is drawn on its background ({hovered} bluish pixels, {plain} plain)"
        );

        step(&mut window, HeadlessEvent::MouseMove { x: 300.0, y: 290.0 });
        assert_eq!(
            bluish_pixels(&window, label),
            plain,
            "and is plain again once the pointer has left it"
        );
    }

    /// How many `SelectionRect` items the view's list holds: the highlight of a selection in it.
    fn view_selection_rects(window: &HeadlessWindow) -> usize {
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let child = *lw
            .layout_results
            .keys()
            .find(|dom| dom.inner != 0)
            .expect("the view's DOM");
        lw.layout_results[&child]
            .display_list
            .items
            .iter()
            .filter(|item| {
                matches!(item, azul_layout::solver3::display_list::DisplayListItem::SelectionRect { .. })
            })
            .count()
    }

    /// Verifies that clicking non-editable label text places a collapsed selection without
    /// rebuilding either the view or window display list.
    #[test]
    fn a_press_on_the_text_of_a_label_rebuilds_no_display_list() {
        use azul_core::{events::MouseButton, selection::Selection};

        let (mut window, _hovers) = labels_window();
        // The first label of the first row: (10, 20) in the view, at (110, 20) in the window.
        step(&mut window, HeadlessEvent::MouseMove { x: 114.0, y: 26.0 });
        let (root_before, child_before) = lists_of(&window);
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .frame_report
            .reset_counters();

        step(&mut window, HeadlessEvent::MouseDown { button: MouseButton::Left });
        step(&mut window, HeadlessEvent::MouseUp { button: MouseButton::Left });

        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let session = lw
            .text_edit_manager
            .multi_cursor
            .as_ref()
            .expect("premise: the press opened a selection session in the label's text");
        assert_ne!(session.block().expect("a caret").dom().inner, 0, "premise: in the view's DOM, not the window's");
        assert!(
            session.selections.iter().all(|s| matches!(s.selection, Selection::Cursor(_))),
            "premise: a collapsed cursor"
        );
        let report = lw.frame_report.clone();
        let (root_after, child_after) = lists_of(&window);
        assert!(
            std::ptr::eq(root_after.as_ptr(), root_before.as_ptr()),
            "the window's list was rebuilt (the shell asked for it): {report:?}"
        );
        assert!(
            std::ptr::eq(child_after.as_ptr(), child_before.as_ptr()),
            "the view's list was rebuilt (the press put its cursor there): {report:?}"
        );
        assert_eq!(
            report.dl_rebuilds, 0,
            "a cursor in text nobody can edit paints nothing: no list is rebuilt: {report:?}"
        );
        assert_eq!(report.layout_passes, 0, "{report:?}");
        assert!(!lw.text_edit_manager.display_list_dirty, "no repaint is owed");
    }

    /// Verifies that `SystemChange::TextSelectionClick` returns a repaint tier rather than a
    /// display-list rebuild tier.
    #[test]
    fn a_text_selection_press_asks_for_a_repaint_and_not_for_a_rebuild() {
        use azul_core::events::{ProcessEventResult, SystemChange};

        use crate::desktop::shell2::common::event::PlatformWindow;

        let (mut window, _hovers) = labels_window();
        step(&mut window, HeadlessEvent::MouseMove { x: 114.0, y: 26.0 });
        let pressed = window.apply_system_change(&SystemChange::TextSelectionClick {
            position: LogicalPosition { x: 114.0, y: 26.0 },
            timestamp: azul_core::task::Instant::now(),
        });
        assert_eq!(
            pressed,
            ProcessEventResult::ShouldReRenderCurrentWindow,
            "a press that placed a cursor is presented, not answered with a rebuild of the window's list"
        );
    }

    /// Verifies that dragging a selection over label text rebuilds only the view's display list,
    /// not the window's.
    #[test]
    fn a_drag_over_the_text_of_a_label_paints_its_highlight_in_the_views_list_alone() {
        use azul_core::events::MouseButton;

        let (mut window, _hovers) = labels_window();
        step(&mut window, HeadlessEvent::MouseMove { x: 112.0, y: 26.0 });
        step(&mut window, HeadlessEvent::MouseDown { button: MouseButton::Left });
        let (root_before, _) = lists_of(&window);
        assert_eq!(view_selection_rects(&window), 0, "premise: nothing is selected yet");
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .frame_report
            .reset_counters();

        for x in [118.0f32, 124.0, 130.0, 136.0] {
            step(&mut window, HeadlessEvent::MouseMove { x, y: 26.0 });
        }

        assert!(
            view_selection_rects(&window) > 0,
            "the dragged range is painted in the view's list"
        );
        let (root_after, _) = lists_of(&window);
        assert!(
            std::ptr::eq(root_after.as_ptr(), root_before.as_ptr()),
            "the window's list (the selection is in the view's DOM) was not rebuilt"
        );
        step(&mut window, HeadlessEvent::MouseUp { button: MouseButton::Left });
    }

    /// Verifies that clicking inside an editable field still paints its caret (unlike non-editable
    /// labels).
    #[test]
    fn a_press_in_an_editable_field_still_paints_its_caret() {
        use azul_core::events::MouseButton;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, filled_text_input_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let containers = rects_by_class(&window, "__azul-native-text-input-container");
        let c = containers[0];
        step(
            &mut window,
            HeadlessEvent::MouseMove {
                x: c.origin.x + c.size.width * 0.45,
                y: c.origin.y + c.size.height * 0.5,
            },
        );
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .frame_report
            .reset_counters();
        step(&mut window, HeadlessEvent::MouseDown { button: MouseButton::Left });
        step(&mut window, HeadlessEvent::MouseUp { button: MouseButton::Left });

        assert!(
            !caret_items(&window).is_empty(),
            "the press placed a caret and the list the frame shows paints it (no layout between)"
        );
    }

    /// Sweeps 30 pointer moves across 10 labels using `hover` CSS and asserts zero layout passes,
    /// display-list rebuilds, or staged CSS diffs.
    fn assert_a_hover_rebuilds_nothing(hover: &'static str) {
        let (mut window, hovers) = labels_window_hovering(hover);
        step(&mut window, HeadlessEvent::MouseMove { x: 300.0, y: 290.0 });
        let (root_before, child_before) = lists_of(&window);
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .frame_report
            .reset_counters();

        let moves = 30;
        for i in 0..moves {
            step(
                &mut window,
                HeadlessEvent::MouseMove {
                    x: 112.0 + 12.0 * i as f32,
                    y: 26.0,
                },
            );
        }
        let enters = hovers.enters.load(std::sync::atomic::Ordering::SeqCst);
        assert!(enters >= 8, "premise: the pointer went over the labels ({enters} entered)");

        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let report = lw.frame_report.clone();
        assert_eq!(report.layout_passes, 0, "`{hover}` lays nothing out: {report:?}");
        assert_eq!(report.dom_regenerations, 0, "{report:?}");
        assert_eq!(report.dl_rebuilds, 0, "`{hover}` rebuilds no list: {report:?}");
        assert!(
            lw.pending_css_dirty.is_none(),
            "the diff the restyle staged is served: {:?}",
            lw.pending_css_dirty
        );
        let (root_after, child_after) = lists_of(&window);
        assert!(std::ptr::eq(root_after.as_ptr(), root_before.as_ptr()), "the window's list");
        assert!(std::ptr::eq(child_after.as_ptr(), child_before.as_ptr()), "the view's list");
    }

    /// Verifies that hovering a key-bound `transform` or `opacity` updates GPU values without
    /// layout, list rebuilds, or leftover `pending_css_dirty` state.
    #[test]
    fn a_hover_that_moves_a_transform_costs_no_layout_and_no_rebuild() {
        assert_a_hover_rebuilds_nothing("transform: rotate(8deg);");
    }

    /// Verifies that hovering a `cursor`-only rule changes no rendered output and rebuilds no
    /// display list.
    #[test]
    fn a_hover_that_only_changes_the_pointer_shape_rebuilds_no_list() {
        assert_a_hover_rebuilds_nothing("cursor: text;");
    }

    #[test]
    fn an_unchanged_refresh_dom_still_reinvokes_virtual_views() {
        use std::sync::atomic::Ordering;

        use azul_core::geom::LogicalPosition;

        use crate::desktop::shell2::common::{
            event::PlatformWindow, layout::LayoutRegenerateResult,
        };

        let state = Arc::new(RefCell::new(RefAny::new(VvAppState {
            content: RefAny::new(VvCounter { value: 0 }),
        })));
        let mut window = make_window_sized(&state, counter_view_layout, 300.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        // Settle the queue the identical second build just raised, so the
        // count below starts from a drained state.
        window.common.drain_virtual_view_updates();
        assert!(
            nested_dom_texts(&window)
                .iter()
                .any(|t| t.contains("value 0")),
            "the view must have rendered the initial model: {:?}",
            nested_dom_texts(&window)
        );
        let invocations_before = VV_INVOCATIONS.load(Ordering::SeqCst);
        assert!(invocations_before >= 1);

        // Mutate the model in place and request RefreshDom with an identical DOM.
        {
            let mut g = state.borrow_mut();
            let r: &mut RefAny = &mut g;
            let mut app = r.downcast_mut::<VvAppState>().expect("app state");
            let mut counter = app.content.downcast_mut::<VvCounter>().expect("counter");
            counter.value = 1;
        }
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        let result = window.regenerate_layout().expect("refresh");
        assert!(
            matches!(result, LayoutRegenerateResult::LayoutUnchanged),
            "this test exercises the UNCHANGED exit — an identical rebuild must take it"
        );
        assert!(
            pending_virtual_view_updates(&window) > 0,
            "an unchanged RefreshDom must queue the VirtualViews for a re-invoke: the DOM did not \
             change, the data behind the view did"
        );

        // The frame path drains the queue before it paints.
        assert!(
            window.common.drain_virtual_view_updates(),
            "the drain must report that a view was rebuilt"
        );
        assert_eq!(
            pending_virtual_view_updates(&window),
            0,
            "the drain empties the queue"
        );
        assert!(
            VV_INVOCATIONS.load(Ordering::SeqCst) > invocations_before,
            "the view's callback must run again after the RefreshDom"
        );
        let texts = nested_dom_texts(&window);
        assert!(
            texts.iter().any(|t| t.contains("value 1")),
            "the view must now render the mutated model, not last frame's: {texts:?}"
        );

        // The hit-tester was rebuilt by the drain and still resolves the view's
        // host node (the nested content carries no hit-test tags of its own).
        let ht = window
            .common
            .cpu_hit_tester
            .as_ref()
            .expect("headless owns a CPU hit-tester");
        let hits = ht.hit_test(LogicalPosition::new(100.0, 50.0));
        assert!(
            hits.iter()
                .any(|(dom, node)| dom.inner == 0 && node.index() == 1),
            "after the drain the hit-tester must still resolve the VirtualView host: {hits:?}"
        );
    }

    // Identical DOM rebuilds must still transfer fresh VirtualView callbacks and RefAny payloads
    // onto the retained StyledDom.

    /// App state wrapping the model value in a fresh `RefAny` on each build.
    struct VvFreshState {
        value: u32,
    }

    extern "C" fn fresh_view_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let value = data
            .downcast_ref::<VvFreshState>()
            .map(|s| s.value)
            .expect("app state");
        Dom::create_body().with_child(
            Dom::create_virtual_view(
                RefAny::new(VvCounter { value }),
                azul_core::callbacks::VirtualViewCallback::create(counter_view_render),
            )
            .with_css("width: 200px; height: 100px;"),
        )
    }

    #[test]
    fn an_identical_rebuild_renders_its_virtual_views_from_the_fresh_payload() {
        use crate::desktop::shell2::common::{
            event::PlatformWindow, layout::LayoutRegenerateResult,
        };

        let state = Arc::new(RefCell::new(RefAny::new(VvFreshState { value: 0 })));
        let mut window = make_window_sized(&state, fresh_view_layout, 300.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        window.common.drain_virtual_view_updates();
        assert!(
            nested_dom_texts(&window)
                .iter()
                .any(|t| t.contains("value 0")),
            "the view must have rendered the initial model: {:?}",
            nested_dom_texts(&window)
        );

        // The model moves. The rebuilt DOM has the same shape and style: only
        // the VirtualView's refany - a fresh allocation - carries the change.
        {
            let mut g = state.borrow_mut();
            let r: &mut RefAny = &mut g;
            let mut app = r.downcast_mut::<VvFreshState>().expect("app state");
            app.value = 1;
        }
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        let result = window.regenerate_layout().expect("refresh");
        assert!(
            matches!(result, LayoutRegenerateResult::LayoutUnchanged),
            "this test exercises an UNCHANGED exit - an identical rebuild must take it"
        );
        window.common.drain_virtual_view_updates();
        let texts = nested_dom_texts(&window);
        assert!(
            texts.iter().any(|t| t.contains("value 1")),
            "the view renders the payload of the build on screen, not the one before it: {texts:?}"
        );
    }

    // Native gesture dispatch: clear live manager gesture state after dispatch so callbacks observe
    // it once without re-firing.

    #[derive(Debug, Clone)]
    struct PinchLog {
        /// Tuple of `(callbacks_invoked, callbacks_that_saw_pinch, last_scale_milli)`.
        seen: Arc<core::sync::atomic::AtomicUsize>,
        invoked: Arc<core::sync::atomic::AtomicUsize>,
        scale_milli: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn log_pinch(
        mut refany: RefAny,
        info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        use core::sync::atomic::Ordering;
        if let Some(log) = refany.downcast_ref::<PinchLog>() {
            log.invoked.fetch_add(1, Ordering::SeqCst);
            if let Some(p) = info.get_pinch().into_option() {
                log.seen.fetch_add(1, Ordering::SeqCst);
                log.scale_milli
                    .store((p.scale * 1000.0).round() as usize, Ordering::SeqCst);
            }
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn pinch_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            events::{EventFilter, HoverEventFilter},
        };
        let log = data
            .downcast_ref::<PinchLog>()
            .map(|l| l.clone())
            .expect("pinch log");
        Dom::create_body().with_child(
            Dom::create_div()
                .with_css("width: 300px; height: 200px;")
                .with_callbacks(
                    vec![
                        CoreCallbackData {
                            event: EventFilter::Hover(HoverEventFilter::PinchOut),
                            callback: CoreCallback {
                                cb: log_pinch as usize,
                                ctx: azul_core::refany::OptionRefAny::None,
                            },
                            refany: RefAny::new(log.clone()),
                        },
                        CoreCallbackData {
                            event: EventFilter::Hover(HoverEventFilter::PinchIn),
                            callback: CoreCallback {
                                cb: log_pinch as usize,
                                ctx: azul_core::refany::OptionRefAny::None,
                            },
                            refany: RefAny::new(log),
                        },
                    ]
                    .into(),
                ),
        )
    }

    #[test]
    fn a_native_pinch_is_visible_to_the_callbacks_of_its_own_pass() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        use azul_layout::managers::gesture::{DetectedPinch, NativeGestureEvent};

        use crate::desktop::shell2::common::event::PlatformWindow;

        let log = PinchLog {
            seen: Arc::new(AtomicUsize::new(0)),
            invoked: Arc::new(AtomicUsize::new(0)),
            scale_milli: Arc::new(AtomicUsize::new(0)),
        };
        let state = Arc::new(RefCell::new(RefAny::new(log.clone())));
        let mut window = make_window_sized(&state, pinch_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");

        // Hover the box (PinchIn/PinchOut target the hovered node), then inject
        // a magnify exactly like macOS's magnify handler does, and run a pass.
        step(&mut window, HeadlessEvent::MouseMove { x: 150.0, y: 100.0 });
        window
            .common
            .layout_window
            .as_mut()
            .expect("layout window")
            .gesture_drag_manager
            .inject_native_gesture(NativeGestureEvent::Pinch(DetectedPinch {
                scale: 1.5,
                center: azul_core::geom::LogicalPosition::new(150.0, 100.0),
                initial_distance: 100.0,
                current_distance: 150.0,
                duration_ms: 0,
                began: true,
                ended: false,
            }));
        window.snapshot_window_state_baseline("headless.test.magnify");
        let _ = window.process_window_events(0);

        assert_eq!(
            log.invoked.load(Ordering::SeqCst),
            1,
            "the injected magnify must dispatch exactly one PinchOut callback"
        );
        assert_eq!(
            log.seen.load(Ordering::SeqCst),
            1,
            "the callback must be able to READ the pinch it was dispatched for: clearing the \
             native gesture before dispatch hands it `None`"
        );
        assert_eq!(log.scale_milli.load(Ordering::SeqCst), 1500);

        // Gesture is consumed by its pass; subsequent idle passes must not re-fire it.
        window.snapshot_window_state_baseline("headless.test.magnify_idle");
        let _ = window.process_window_events(0);
        assert_eq!(
            log.invoked.load(Ordering::SeqCst),
            1,
            "an ended pinch must not re-fire on the next pass"
        );
    }

    // Screen reader AccessibilityAction::Default triggers the node's Click filter across all
    // backends.

    #[derive(Debug, Clone)]
    struct ClickLog {
        clicks: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn log_click(
        mut refany: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(log) = refany.downcast_ref::<ClickLog>() {
            log.clicks
                .fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn click_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            events::{EventFilter, HoverEventFilter},
        };
        let log = data
            .downcast_ref::<ClickLog>()
            .map(|l| l.clone())
            .expect("click log");
        Dom::create_body().with_child(
            Dom::create_div()
                .with_css("width: 120px; height: 40px;")
                .with_callbacks(
                    vec![CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::Click),
                        callback: CoreCallback {
                            cb: log_click as usize,
                            ctx: azul_core::refany::OptionRefAny::None,
                        },
                        refany: RefAny::new(log),
                    }]
                    .into(),
                ),
        )
    }

    #[cfg(feature = "a11y")]
    #[test]
    fn a_screen_readers_default_action_runs_the_nodes_click_callback_once() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        let log = ClickLog {
            clicks: Arc::new(AtomicUsize::new(0)),
        };
        let state = Arc::new(RefCell::new(RefAny::new(log.clone())));
        let mut window = make_window_sized(&state, click_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");

        window.inject_accessibility_action(
            azul_core::dom::DomId::ROOT_ID,
            azul_core::id::NodeId::new(1),
            azul_core::dom::AccessibilityAction::Default,
        );
        window.process_accessibility_actions();

        assert_eq!(
            log.clicks.load(Ordering::SeqCst),
            1,
            "the default action (a screen reader's press) must run the node's Click callback \
             exactly once"
        );
    }

    // NodeResized lifecycle events derive from solved layouts across fast-path resize, no-op
    // restyle, and full rebuild.

    #[derive(Debug, Clone)]
    struct ResizeLog {
        hits: Arc<core::sync::atomic::AtomicUsize>,
        last_width: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn on_node_resized(
        mut refany: RefAny,
        info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        use core::sync::atomic::Ordering;
        if let Some(log) = refany.downcast_ref::<ResizeLog>() {
            log.hits.fetch_add(1, Ordering::SeqCst);
            if let Some(size) = info.get_node_size(info.get_hit_node()) {
                log.last_width
                    .store(size.width.round() as usize, Ordering::SeqCst);
            }
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn node_resized_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            dom::{ComponentEventFilter, EventFilter},
        };
        let log = data
            .downcast_ref::<ResizeLog>()
            .map(|l| l.clone())
            .expect("resize log");
        Dom::create_body()
            .with_css("display: flex; flex-direction: row; width: 100%; height: 100%; margin: 0;")
            .with_child(
                Dom::create_div()
                    .with_css("width: 100px; height: 50px; flex-grow: 0; flex-shrink: 0;"),
            )
            .with_child(
                Dom::create_div()
                    .with_css("flex-grow: 1; height: 50px;")
                    .with_callbacks(
                        vec![CoreCallbackData {
                            event: EventFilter::Component(ComponentEventFilter::NodeResized),
                            callback: CoreCallback {
                                cb: on_node_resized as usize,
                                ctx: azul_core::refany::OptionRefAny::None,
                            },
                            refany: RefAny::new(log),
                        }]
                        .into(),
                    ),
            )
    }

    #[test]
    fn node_resized_fires_after_a_relayout() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        use crate::desktop::shell2::common::event::{IncrementalRelayout, PlatformWindow};

        let log = ResizeLog {
            hits: Arc::new(AtomicUsize::new(0)),
            last_width: Arc::new(AtomicUsize::new(0)),
        };
        let state = Arc::new(RefCell::new(RefAny::new(log.clone())));
        let mut window = make_window_sized(&state, node_resized_layout, 400.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        assert_eq!(
            log.hits.load(Ordering::SeqCst),
            0,
            "a mount is not a resize"
        );

        // Widen via the resize fast path (no DOM rebuild): 400 -> 600px grows the flex child from
        // 300 to 500px.
        window.snapshot_window_state_baseline("headless.test.node_resized");
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions.width = 600.0;
            });
        let mut debug_messages = None;
        window
            .incremental_relayout_dispatching(IncrementalRelayout::Resize, &mut debug_messages)
            .expect("resize fast path");
        assert_eq!(
            log.hits.load(Ordering::SeqCst),
            1,
            "NodeResized must fire once for the child whose box grew (and not for the fixed-width \
             sibling)"
        );
        assert_eq!(
            log.last_width.load(Ordering::SeqCst),
            500,
            "the callback sees the NEW size"
        );

        // An unchanged restyle must not emit a resize event.
        window
            .incremental_relayout_dispatching(IncrementalRelayout::Restyle, &mut debug_messages)
            .expect("restyle");
        assert_eq!(
            log.hits.load(Ordering::SeqCst),
            1,
            "an unchanged box must not re-fire"
        );

        // Full regeneration at another size also preserves node identity and updates the resize
        // baseline.
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions.width = 500.0;
            });
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
        window.regenerate_layout().expect("full regeneration");
        assert_eq!(
            log.hits.load(Ordering::SeqCst),
            2,
            "the full path delivers NodeResized as well"
        );
        assert_eq!(log.last_width.load(Ordering::SeqCst), 400);
    }

    // Capture tiles report layout size in device pixels (logical size * HiDPI factor) across mount,
    // resize, and DPI changes.

    extern "C" fn camera_tile_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::camera::CameraWidget;
        Dom::create_body()
            .with_css("display: flex; flex-direction: row; width: 100%; height: 100%;")
            .with_child(
                CameraWidget::create(azul_core::camera::CameraConfig::default())
                    .dom()
                    .with_ids_and_classes(
                        vec![azul_core::dom::IdOrClass::Class("cam".into())].into(),
                    )
                    .with_css("width: 50%; height: 90px; flex-grow: 0; flex-shrink: 0;"),
            )
    }

    /// The `(preview, has_thread)` the camera widget's state holds.
    fn camera_state_of(window: &HeadlessWindow) -> (Option<(u32, u32)>, bool) {
        use azul_core::dom::DomId;
        use azul_layout::widgets::camera::CameraWidgetState;
        let Some(lw) = window.common.layout_window.as_ref() else {
            panic!("layout window");
        };
        let Some(dom) = lw.layout_results.get(&DomId { inner: 0 }) else {
            panic!("root dom");
        };
        for data in dom.styled_dom.node_data.as_container().internal.iter() {
            // `get_dataset` hands out `Option<&RefAny>`; clone the RefAny
            // itself (not the reference) to downcast it.
            let Some(ds) = data.get_dataset() else {
                continue;
            };
            let mut ds: RefAny = RefAny::clone(ds);
            // Copy the two fields out so the `Ref` guard is dropped before
            // `ds` goes out of scope (E0597 otherwise: the guard's destructor
            // runs after the local it borrows).
            let found = ds
                .downcast_ref::<CameraWidgetState>()
                .map(|s| (s.preview, s.thread_id.is_some()));
            if let Some(found) = found {
                return found;
            }
        }
        panic!("no CameraWidgetState in the DOM");
    }

    #[test]
    fn a_capture_tile_reports_its_device_size_to_its_worker() {
        use crate::desktop::shell2::common::event::{IncrementalRelayout, PlatformWindow};

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, camera_tile_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let tile = rects_by_class(&window, "cam");
        assert_eq!(tile.len(), 1, "{tile:?}");
        assert!(
            (tile[0].size.width - 200.0).abs() < 1.0,
            "50% of 400: {tile:?}"
        );

        let (preview, has_thread) = camera_state_of(&window);
        assert!(has_thread, "AfterMount starts the capture worker");
        assert_eq!(
            preview,
            Some((200, 90)),
            "AT MOUNT the widget already knows its laid-out size (AfterMount has the hit node), \
             so the camera is opened at the tile's size, not a 1080p default"
        );

        // Widen via the resize fast path to 300px while advancing the snapshot -> mutate -> pass
        // baseline for AZ_VALIDATE.
        let mut debug_messages = None;
        window.snapshot_window_state_baseline("headless.test.capture_tile_size");
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions.width = 600.0;
            });
        let _ = window.process_window_events(0);
        window
            .incremental_relayout_dispatching(IncrementalRelayout::Resize, &mut debug_messages)
            .expect("resize fast path");
        assert_eq!(
            camera_state_of(&window).0,
            Some((300, 90)),
            "NodeResized re-targets the worker"
        );

        // At 2x DPI, a 300x90 logical tile maps to 600x180 device pixels.
        window.snapshot_window_state_baseline("headless.test.capture_tile_dpi");
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dpi = 192;
            });
        let _ = window.process_window_events(0);
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
        // A DPI change triggers full regeneration, dispatching queued NodeResized events before
        // returning.
        window.regenerate_layout().expect("full regeneration at 2x");
        assert_eq!(
            camera_state_of(&window).0,
            Some((600, 180)),
            "the worker is told DEVICE pixels: logical 300x90 at 2x is 600x180"
        );

        // Resize fast path continues working after a DPI regeneration (700px wide -> 350px tile ->
        // 700x180 device).
        window.snapshot_window_state_baseline("headless.test.capture_tile_size_2x");
        window
            .common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions.width = 700.0;
            });
        let _ = window.process_window_events(0);
        window
            .incremental_relayout_dispatching(IncrementalRelayout::Resize, &mut debug_messages)
            .expect("resize fast path at 2x");
        assert_eq!(
            camera_state_of(&window).0,
            Some((700, 180)),
            "a resize after the DPI change re-targets the worker in device pixels"
        );
    }

    // Menu accelerators dispatch in every event pass via PlatformWindow::dispatch_menu_accelerators
    // and accelerator_matches.

    struct AccelLog {
        saved: Arc<core::sync::atomic::AtomicUsize>,
        deleted: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn accel_save(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(s) = data.downcast_ref::<AccelLog>() {
            s.saved.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }
    extern "C" fn accel_delete(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(s) = data.downcast_ref::<AccelLog>() {
            s.deleted.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn accel_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::CoreCallback,
            dom::{IdOrClass, TabIndex},
            menu::{Menu, MenuItem, StringMenuItem},
            window::{VirtualKeyCode as K, VirtualKeyCodeCombo, VirtualKeyCodeVec},
        };

        let log = data.downcast_ref::<AccelLog>().map(|l| AccelLog {
            saved: l.saved.clone(),
            deleted: l.deleted.clone(),
        });
        let Some(log) = log else {
            return Dom::create_body();
        };
        let state = RefAny::new(log);
        let chord = |keys: &[K]| VirtualKeyCodeCombo {
            keys: VirtualKeyCodeVec::from_vec(keys.to_vec()),
        };
        let item = |label: &str,
                    cb: extern "C" fn(
            RefAny,
            azul_layout::callbacks::CallbackInfo,
        ) -> azul_core::callbacks::Update,
                    keys: &[K]| {
            let mut it = StringMenuItem::create(label.into()).with_callback(
                state.clone(),
                CoreCallback {
                    cb: cb as usize,
                    ctx: azul_core::refany::OptionRefAny::None,
                },
            );
            it.accelerator = Some(chord(keys)).into();
            MenuItem::String(it)
        };
        // File > Save (primary+S) in the menu bar; Delete (Del) in the focusable box's context
        // menu.
        let file = StringMenuItem::create("File".into())
            .with_children(vec![item("Save", accel_save, &[K::LWin, K::S])].into());
        let menu_bar = Menu::create(vec![MenuItem::String(file)].into());
        let context = Menu::create(vec![item("Delete", accel_delete, &[K::Delete])].into());
        Dom::create_body()
            .with_menu_bar(menu_bar)
            .with_css("width: 100%; height: 100%;")
            .with_child(
                Dom::create_div()
                    .with_ids_and_classes(vec![IdOrClass::Class("box".into())].into())
                    .with_tab_index(TabIndex::Auto)
                    .with_context_menu(context)
                    .with_css("width: 100px; height: 60px; background: #ddd;"),
            )
    }

    #[test]
    fn a_menu_accelerator_runs_the_items_callback_once_per_chord_on_the_shared_path() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        use azul_core::{events::MouseButton, window::VirtualKeyCode as K};

        let log = AccelLog {
            saved: Arc::new(AtomicUsize::new(0)),
            deleted: Arc::new(AtomicUsize::new(0)),
        };
        let (saved, deleted) = (log.saved.clone(), log.deleted.clone());
        let state = Arc::new(RefCell::new(RefAny::new(log)));
        let mut window = make_window_sized(&state, accel_layout, 300.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        // The platform's primary modifier: Cmd on macOS, Ctrl elsewhere — the
        // `[LWin, S]` combo means exactly that on each (one definition).
        let primary = if cfg!(target_os = "macos") {
            K::LWin
        } else {
            K::LControl
        };

        // Ctrl+S -> Save, once.
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: primary,
            },
        );
        assert_eq!(
            saved.load(Ordering::SeqCst),
            0,
            "a lone modifier is not a chord"
        );
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: K::S,
            },
        );
        assert_eq!(
            saved.load(Ordering::SeqCst),
            1,
            "Ctrl+S runs File > Save through the shared dispatch"
        );
        // A pass without a new key-down (a redraw, a timer tick) must not re-fire.
        window.regenerate_layout().expect("an unrelated pass");
        assert_eq!(
            saved.load(Ordering::SeqCst),
            1,
            "the chord fires on the key-down, not on every pass"
        );
        // Release + press again = a second chord.
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: K::S,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: K::S,
            },
        );
        assert_eq!(saved.load(Ordering::SeqCst), 2);
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: K::S,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: primary,
            },
        );
        // S alone is text input, not a chord; Shift+Ctrl+S is a distinct chord.
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: K::S,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: K::S,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: K::LShift,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: primary,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: K::S,
            },
        );
        assert_eq!(
            saved.load(Ordering::SeqCst),
            2,
            "exact modifiers: Ctrl+Shift+S is not Ctrl+S"
        );
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: K::S,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: primary,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: K::LShift,
            },
        );

        // The context menu's Delete fires only while its node is focused.
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: K::Delete,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: K::Delete,
            },
        );
        assert_eq!(
            deleted.load(Ordering::SeqCst),
            0,
            "nothing focused: no context menu applies"
        );
        let boxes = rects_by_class(&window, "box");
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        let (x, y) = (boxes[0].origin.x + 10.0, boxes[0].origin.y + 10.0);
        step(&mut window, HeadlessEvent::MouseMove { x, y });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyDown {
                virtual_keycode: K::Delete,
            },
        );
        step(
            &mut window,
            HeadlessEvent::KeyUp {
                virtual_keycode: K::Delete,
            },
        );
        assert_eq!(
            deleted.load(Ordering::SeqCst),
            1,
            "the focused node's context-menu accelerator runs its callback"
        );
        assert_eq!(saved.load(Ordering::SeqCst), 2, "…and nothing else fired");
    }

    // Fired menu accelerators consume the key-down event so DOM key handlers do not fire a second
    // action.

    struct ChordLog {
        saved: Arc<core::sync::atomic::AtomicUsize>,
        keys_seen: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn chord_save(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(s) = data.downcast_ref::<ChordLog>() {
            s.saved.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn chord_key_seen(
        mut data: RefAny,
        info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        let key = info
            .get_current_keyboard_state()
            .current_virtual_keycode
            .into_option();
        if key == Some(azul_core::window::VirtualKeyCode::S) {
            if let Some(s) = data.downcast_ref::<ChordLog>() {
                s.keys_seen.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
            }
        }
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn chord_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            events::{EventFilter, WindowEventFilter},
            menu::{Menu, MenuItem, StringMenuItem},
            window::{VirtualKeyCode as K, VirtualKeyCodeCombo, VirtualKeyCodeVec},
        };

        let log = data.downcast_ref::<ChordLog>().map(|l| ChordLog {
            saved: l.saved.clone(),
            keys_seen: l.keys_seen.clone(),
        });
        let Some(log) = log else {
            return Dom::create_body();
        };
        let state = RefAny::new(log);
        let mut save = StringMenuItem::create("Save".into()).with_callback(
            state.clone(),
            CoreCallback {
                cb: chord_save as usize,
                ctx: azul_core::refany::OptionRefAny::None,
            },
        );
        save.accelerator = Some(VirtualKeyCodeCombo {
            keys: VirtualKeyCodeVec::from_vec(vec![K::LWin, K::S]),
        })
        .into();
        let file = StringMenuItem::create("File".into())
            .with_children(vec![MenuItem::String(save)].into());
        Dom::create_body()
            .with_menu_bar(Menu::create(vec![MenuItem::String(file)].into()))
            .with_css("width: 100%; height: 100%;")
            .with_callbacks(
                vec![CoreCallbackData {
                    event: EventFilter::Window(WindowEventFilter::VirtualKeyDown),
                    callback: CoreCallback {
                        cb: chord_key_seen as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                    refany: state,
                }]
                .into(),
            )
    }

    #[test]
    fn a_fired_menu_chord_does_not_reach_the_windows_key_handlers() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        use azul_core::window::VirtualKeyCode as K;

        let log = ChordLog {
            saved: Arc::new(AtomicUsize::new(0)),
            keys_seen: Arc::new(AtomicUsize::new(0)),
        };
        let (saved, keys_seen) = (log.saved.clone(), log.keys_seen.clone());
        let state = Arc::new(RefCell::new(RefAny::new(log)));
        let mut window = make_window_sized(&state, chord_layout, 300.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let primary = if cfg!(target_os = "macos") {
            K::LWin
        } else {
            K::LControl
        };

        // S alone: no chord, the key handler sees it (the premise).
        step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: K::S });
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: K::S });
        assert_eq!(keys_seen.load(Ordering::SeqCst), 1, "premise: a plain S reaches the handler");

        // Mod+S: the menu's Save runs, the key handler does not see the S.
        step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: primary });
        step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: K::S });
        assert_eq!(saved.load(Ordering::SeqCst), 1, "premise: Mod+S runs File > Save");
        assert_eq!(
            keys_seen.load(Ordering::SeqCst),
            1,
            "the chord the menu took never reached the window's key handler"
        );
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: K::S });
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: primary });
    }

    // Empty focused editables paint a strut caret (content-box origin, one line tall) while keeping
    // placeholder text hidden.

    extern "C" fn empty_text_input_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::text_input::TextInput;
        Dom::create_body().with_css("padding: 20px;").with_child(
            TextInput::create()
                .with_placeholder("Type something...".into())
                .dom(),
        )
    }

    fn caret_items(window: &HeadlessWindow) -> Vec<azul_core::geom::LogicalRect> {
        use azul_core::dom::DomId;
        let Some(lw) = window.common.layout_window.as_ref() else {
            return Vec::new();
        };
        let Some(lr) = lw.layout_results.get(&DomId { inner: 0 }) else {
            return Vec::new();
        };
        lr.display_list
            .items
            .iter()
            .filter_map(|it| match it {
                DisplayListItem::CursorRect { bounds, .. } => Some(*bounds.inner()),
                _ => None,
            })
            .collect()
    }

    extern "C" fn filled_text_input_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::text_input::TextInput;
        Dom::create_body().with_css("padding: 20px;").with_child(
            TextInput::create()
                .with_text("Hello wonderful world".into())
                .dom(),
        )
    }

    /// Verifies that clicking inside text places the caret at the clicked cluster via
    /// `SystemChange::TextSelectionClick`.
    #[test]
    fn clicking_into_text_places_the_caret_at_the_click() {
        use azul_core::events::MouseButton;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, filled_text_input_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let containers = rects_by_class(&window, "__azul-native-text-input-container");
        assert_eq!(containers.len(), 1, "{containers:?}");
        let c = containers[0];

        // Well inside the text, not at its start: a caret that ignores the
        // click position lands at the content-box origin instead.
        let x = c.origin.x + c.size.width * 0.45;
        let y = c.origin.y + c.size.height * 0.5;
        step(&mut window, HeadlessEvent::MouseMove { x, y });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );
        window.regenerate_layout().expect("layout after click");

        let carets = caret_items(&window);
        assert!(!carets.is_empty(), "clicking into text must paint a caret");
        let caret = carets[carets.len() - 1];
        assert!(
            caret.origin.x > c.origin.x + 20.0,
            "the caret must land AT THE CLICK ({x}), not at the start of the field: caret \
             {caret:?} in {c:?}"
        );
        assert!(
            caret.origin.x <= x + 20.0,
            "...and not past it: caret {caret:?} for a click at {x}"
        );
    }

    extern "C" fn krug_text_input_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::text_input::TextInput;
        Dom::create_body()
            .with_css("padding: 20px;")
            .with_child(TextInput::create().with_text("krug".into()).dom())
    }

    /// Verifies that a single Shift+Left from the end of a field selects one character.
    #[test]
    fn one_shift_left_selects_one_character() {
        use azul_core::events::MouseButton;
        use VirtualKeyCode as K;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, krug_text_input_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let containers = rects_by_class(&window, "__azul-native-text-input-container");
        assert_eq!(containers.len(), 1, "{containers:?}");
        let c = containers[0];
        let (x, y) = (c.origin.x + c.size.width - 4.0, c.origin.y + c.size.height * 0.5);
        step(&mut window, HeadlessEvent::MouseMove { x, y });
        step(&mut window, HeadlessEvent::MouseDown { button: MouseButton::Left });
        step(&mut window, HeadlessEvent::MouseUp { button: MouseButton::Left });
        for key in [K::End] {
            step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: key });
            step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: key });
        }
        let caret = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.document_caret())
            .expect("premise: a caret in the field");
        assert_eq!(caret.text_byte, 4, "premise: the caret at the end of \"krug\"");

        // The chord as ONE state change, the way a script's `key_down` op (and a backend
        // that reports a modifier with its key) delivers it: Shift and Left pressed together.
        window.snapshot_window_state_baseline("test.shift_left");
        {
            let keyboard = window.common.keyboard_state_mut();
            keyboard.pressed_virtual_keycodes.insert_hm_item(K::LShift);
            keyboard.pressed_virtual_keycodes.insert_hm_item(K::Left);
            keyboard.current_virtual_keycode = azul_core::window::OptionVirtualKeyCode::Some(K::Left);
        }
        let tier = window.process_window_events(0);
        if tier > azul_core::events::ProcessEventResult::DoNothing {
            window.service_frame(tier);
        }
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: K::Left });
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: K::LShift });

        let spans = window
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.document_selection_spans())
            .unwrap_or_default();
        let selected: Vec<(u32, u32)> =
            spans.iter().map(|s| (s.start_byte, s.end_byte)).collect();
        assert_eq!(selected, vec![(3, 4)], "one Shift+Left selects \"g\" alone");
    }

    /// The debug server's `key_down` op: Shift and Left pressed in ONE window-state change,
    /// pushed from a callback (`modify_window_state`).
    extern "C" fn shift_left_timer(
        _data: RefAny,
        mut info: azul_layout::timer::TimerCallbackInfo,
    ) -> azul_core::callbacks::TimerCallbackReturn {
        use VirtualKeyCode as K;
        let mut state = info.callback_info.get_current_window_state().clone();
        state.keyboard_state.pressed_virtual_keycodes.insert_hm_item(K::LShift);
        state.keyboard_state.pressed_virtual_keycodes.insert_hm_item(K::Left);
        state.keyboard_state.current_virtual_keycode =
            azul_core::window::OptionVirtualKeyCode::Some(K::Left);
        state.keyboard_state.sync_modifiers();
        info.callback_info.modify_window_state(state);
        azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
    }

    /// [`one_shift_left_selects_one_character`] through a callback's window-state change - the
    /// route a script's `key_down {"shift": true}` takes, where the two characters were
    /// selected.
    #[test]
    fn one_shift_left_pushed_by_a_callback_selects_one_character() {
        use azul_core::events::MouseButton;
        use VirtualKeyCode as K;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, krug_text_input_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let c = rects_by_class(&window, "__azul-native-text-input-container")[0];
        let (x, y) = (c.origin.x + c.size.width - 4.0, c.origin.y + c.size.height * 0.5);
        step(&mut window, HeadlessEvent::MouseMove { x, y });
        step(&mut window, HeadlessEvent::MouseDown { button: MouseButton::Left });
        step(&mut window, HeadlessEvent::MouseUp { button: MouseButton::Left });
        step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: K::End });
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: K::End });
        assert_eq!(
            window.common.layout_window.as_ref().and_then(|lw| lw.document_caret()).map(|c| c.text_byte),
            Some(4),
            "premise: the caret at the end of \"krug\""
        );

        let get_time = azul_core::task::GetSystemTimeCallback {
            cb: azul_core::task::get_system_time_libstd,
        };
        window.start_timer(
            azul_core::task::TimerId::unique().id,
            azul_layout::timer::Timer::create(
                RefAny::new(()),
                shift_left_timer as azul_layout::timer::TimerCallbackType,
                get_time,
            ),
        );
        for _ in 0..3 {
            window.pump_once(true);
        }
        let selected: Vec<(u32, u32)> = window
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.document_selection_spans())
            .unwrap_or_default()
            .iter()
            .map(|s| (s.start_byte, s.end_byte))
            .collect();
        assert_eq!(selected, vec![(3, 4)], "one Shift+Left selects \"g\" alone");
    }

    /// AzContacts' search field: the hook keeps the query, the field is rebuilt from it.
    struct Query {
        text: String,
    }

    extern "C" fn keep_query(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
        field: azul_layout::widgets::text_input::TextInputState,
    ) -> azul_layout::widgets::text_input::OnTextInputReturn {
        if let Some(mut q) = data.downcast_mut::<Query>() {
            q.text = field.get_text();
        }
        azul_layout::widgets::text_input::OnTextInputReturn {
            update: azul_core::callbacks::Update::RefreshDom,
            valid: azul_layout::widgets::text_input::TextInputValid::Yes,
        }
    }

    extern "C" fn search_field_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::text_input::{TextInput, TextInputOnTextInputCallbackType};
        let text = data.downcast_ref::<Query>().map(|q| q.text.clone()).unwrap_or_default();
        Dom::create_body().with_css("padding: 20px;").with_child(
            TextInput::create_search()
                .with_text(text.as_str().into())
                .with_on_text_input(data.clone(), keep_query as TextInputOnTextInputCallbackType)
                .dom(),
        )
    }

    /// Like [`one_shift_left_pushed_by_a_callback_selects_one_character`], in a typed search field
    /// whose callback rebuilds from the query.
    #[test]
    fn one_shift_left_in_a_typed_search_field_selects_one_character() {
        use azul_core::events::MouseButton;
        use VirtualKeyCode as K;

        let state = Arc::new(RefCell::new(RefAny::new(Query { text: String::new() })));
        let mut window = make_window_sized(&state, search_field_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let c = rects_by_class(&window, "__azul-native-text-input-container")[0];
        let (x, y) = (c.origin.x + 10.0, c.origin.y + c.size.height * 0.5);
        step(&mut window, HeadlessEvent::MouseMove { x, y });
        step(&mut window, HeadlessEvent::MouseDown { button: MouseButton::Left });
        step(&mut window, HeadlessEvent::MouseUp { button: MouseButton::Left });
        step(&mut window, HeadlessEvent::TextInput { text: "krug".to_string() });
        for _ in 0..2 {
            if window.common.take_regeneration() {
                window.regenerate_layout().expect("the rebuild");
            }
        }
        step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: K::End });
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: K::End });
        assert_eq!(
            window.common.layout_window.as_ref().and_then(|lw| lw.document_caret()).map(|c| c.text_byte),
            Some(4),
            "premise: the caret at the end of the typed \"krug\""
        );
        let get_time = azul_core::task::GetSystemTimeCallback {
            cb: azul_core::task::get_system_time_libstd,
        };
        window.start_timer(
            azul_core::task::TimerId::unique().id,
            azul_layout::timer::Timer::create(
                RefAny::new(()),
                shift_left_timer as azul_layout::timer::TimerCallbackType,
                get_time,
            ),
        );
        for _ in 0..3 {
            window.pump_once(true);
        }
        let selected: Vec<(u32, u32)> = window
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.document_selection_spans())
            .unwrap_or_default()
            .iter()
            .map(|s| (s.start_byte, s.end_byte))
            .collect();
        assert_eq!(selected, vec![(3, 4)], "one Shift+Left selects \"g\" alone");
    }

    #[test]
    fn an_empty_focused_text_input_shows_a_caret() {
        use azul_core::events::MouseButton;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, empty_text_input_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        assert!(caret_items(&window).is_empty(), "no caret before focus");

        let containers = rects_by_class(&window, "__azul-native-text-input-container");
        assert_eq!(containers.len(), 1, "{containers:?}");
        let c = containers[0];

        // Click into the empty field.
        let (x, y) = (
            c.origin.x + c.size.width * 0.5,
            c.origin.y + c.size.height * 0.5,
        );
        step(&mut window, HeadlessEvent::MouseMove { x, y });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );

        // Focused empty TextInput retains line height via its editing-host strut box and paints its
        // caret.
        assert!(
            c.size.height > 12.0,
            "an empty field keeps a line, not just its chrome: {c:?}"
        );
        // Empty focused TextInput hides its placeholder prompt (`maybe_paint_placeholder_prompt`
        // only paints when unfocused); the strut caret marks focus.
        assert!(
            dl_texts(&window).is_empty(),
            "a focused empty field paints no prompt text (2026-08-31 ruling): {:?}",
            dl_texts(&window),
        );
        let carets = caret_items(&window);
        assert!(
            !carets.is_empty(),
            "NO CARET: a focused EMPTY editable must paint the strut caret (the empty value <p> \
             keeps a strut line box inside the editing host)"
        );
        let caret = carets[carets.len() - 1];
        assert!(
            caret.size.height >= 8.0 && caret.size.height <= 40.0,
            "the strut caret is one line tall: {caret:?} in {c:?}"
        );
        assert!(
            caret.origin.x >= c.origin.x - 0.5 && caret.origin.x <= c.origin.x + c.size.width,
            "the caret stands inside the field: {caret:?} in {c:?}"
        );
        assert!(
            caret.origin.y >= c.origin.y - 0.5
                && caret.origin.y + caret.size.height <= c.origin.y + c.size.height + 0.5,
            "…vertically too: {caret:?} in {c:?}"
        );
    }

    // Flex item sizing invariant: dirty flex items promote their container and dataset changes do
    // not trigger standalone relayout, preventing sibling overlap.

    extern "C" fn text_area_over_next_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::text_area::TextArea;
        Dom::create_body()
            .with_css("display: flex; flex-direction: column; padding: 20px;")
            .with_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: column; margin-bottom: 16px;")
                    .with_child(
                        TextArea::create()
                            .with_placeholder("Multi line text area".into())
                            .dom(),
                    ),
            )
            .with_child(
                Dom::create_div()
                    .with_ids_and_classes(
                        vec![azul_core::dom::IdOrClass::Class("next".into())].into(),
                    )
                    .with_css("height: 24px;"),
            )
    }

    fn assert_text_area_does_not_overlap_its_next_sibling(window: &HeadlessWindow, when: &str) {
        let area = rects_by_class(window, "__azul-native-text-area-container");
        let next = rects_by_class(window, "next");
        assert_eq!(area.len(), 1, "{when}: {area:?}");
        assert_eq!(next.len(), 1, "{when}: {next:?}");
        let (a, n) = (area[0], next[0]);
        assert!(
            a.size.height >= 63.5,
            "{when}: the textarea's painted box honours its min-height: {a:?}"
        );
        assert!(
            n.origin.y >= a.origin.y + a.size.height - 0.5,
            "{when}: the textarea's painted box ({a:?}) overlaps the sibling its flex container \
             placed after it ({n:?}) — the item was sized by two authorities"
        );
    }

    #[test]
    fn a_flex_items_painted_box_never_overlaps_the_sibling_its_container_placed() {
        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, text_area_over_next_layout, 400.0, 400.0);
        window.regenerate_layout().expect("initial layout");
        assert_text_area_does_not_overlap_its_next_sibling(&window, "first layout");

        // Rebuilding with a fresh dataset allocation on RefreshDom must not make the flex item a
        // standalone layout root.
        for pass in 0..3 {
            window
                .common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            window.regenerate_layout().expect("refresh");
            assert_text_area_does_not_overlap_its_next_sibling(
                &window,
                &format!("after RefreshDom #{pass}"),
            );
        }
    }

    // Caret reveal runs only when text edits occur, not on wheel, momentum, or mouse-move passes.

    extern "C" fn lone_text_area_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::text_area::TextArea;
        Dom::create_body()
            .with_css("display: flex; flex-direction: column; padding: 20px;")
            .with_child(TextArea::create().dom())
    }

    /// The scroll box the editing session's caret lives in (self-inclusive),
    /// and its vertical offset.
    fn caret_scroll_box(window: &HeadlessWindow) -> Option<(azul_core::dom::DomNodeId, f32)> {
        let lw = window.common.layout_window.as_ref()?;
        let anchor = lw
            .text_edit_manager
            .get_editing_block()?
            .container_dom_node();
        let scroller = lw.find_scrollable_ancestor(anchor)?;
        let node = scroller.node.into_crate_internal()?;
        let y = lw.scroll_manager.get_current_offset(scroller.dom, node)?.y;
        Some((scroller, y))
    }

    /// One typed line through the IME / debug-server path (`CreateTextInput`)
    /// and the frame its result asks for.
    fn type_line(window: &mut HeadlessWindow, text: &str) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        window.snapshot_window_state_baseline("headless.test.type_line");
        let r = window.apply_user_change(
            &azul_layout::callbacks::CallbackChange::CreateTextInput { text: text.into() },
        );
        window.service_frame(r);
    }

    #[test]
    fn a_pass_that_lands_no_edit_leaves_the_text_area_where_the_wheel_put_it() {
        use azul_layout::managers::scroll_state::{ScrollInputDevice, ScrollInputSource};

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, lone_text_area_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");

        let area = rects_by_class(&window, "__azul-native-text-area-container");
        assert_eq!(area.len(), 1, "harness: one TextArea in the window: {area:?}");
        let cx = area[0].origin.x + area[0].size.width / 2.0;
        let cy = area[0].origin.y + area[0].size.height / 2.0;
        click_at(&mut window, cx, cy);

        for _ in 0..15 {
            type_line(&mut window, "line\n");
        }
        let (scroller, y_typed) = caret_scroll_box(&window)
            .expect("harness: 15 typed lines overflow the 64px TextArea, which scrolls");
        assert!(
            y_typed > 30.0,
            "harness: the caret reveal followed the typing down, offset {y_typed}"
        );
        let scroller_node = scroller
            .node
            .into_crate_internal()
            .expect("the scroll box is a real node");

        // The hover hit test over the TextArea as it is NOW.
        step(&mut window, HeadlessEvent::MouseMove { x: cx, y: cy + 1.0 });

        // Apply wheel scroll input and commit a 30px upward step via the physics timer.
        let wanted = y_typed - 30.0;
        if let Some(lw) = window.common.layout_window.as_mut() {
            let now = azul_core::task::Instant::from(Instant::now());
            let _ = lw.scroll_manager.record_scroll_from_hit_test(
                0.0,
                -30.0,
                ScrollInputSource::WheelDiscrete,
                ScrollInputDevice::MouseWheel,
                &lw.hover_manager,
                &azul_layout::managers::hover::InputPointId::Mouse,
                now.clone(),
            );
            lw.scroll_manager.set_scroll_position(
                scroller.dom,
                scroller_node,
                LogicalPosition { x: 0.0, y: wanted },
                now,
            );
        }
        // The pass the macOS wheel handler runs after recording
        // (`handle_scroll_wheel` → `process_window_events(0)`), then a 1px
        // pointer move - neither lands an edit.
        window.snapshot_window_state_baseline("headless.test.wheel_pass");
        let r = window.process_window_events(0);
        if r > azul_core::events::ProcessEventResult::DoNothing {
            window.service_frame(r);
        }
        step(&mut window, HeadlessEvent::MouseMove { x: cx + 1.0, y: cy + 1.0 });

        let now_y = caret_scroll_box(&window).map_or(f32::NAN, |(_, y)| y);
        assert!(
            (now_y - wanted).abs() < 0.5,
            "THE BUG: the wheel put the TextArea at y={wanted}, and a pass that typed nothing \
             hauled it back to y={now_y} (the caret-at-bottom reveal was at y={y_typed})"
        );
        let lw = window.common.layout_window.as_ref().expect("layout window");
        assert!(
            !lw.scroll_manager.reveal_may_move_view(),
            "after the wheel no reveal may move the view until the user types or moves the caret"
        );
        let queued = lw.scroll_manager.scroll_input_queue.take_all();
        assert!(
            !queued
                .iter()
                .any(|input| input.source == ScrollInputSource::AnimateTo),
            "no caret glide may be queued against the wheel: {queued:?}"
        );

        // Control check: a subsequent keystroke lands an edit and reveals the caret again.
        type_line(&mut window, "x");
        let back_y = caret_scroll_box(&window).map_or(f32::NAN, |(_, y)| y);
        assert!(
            back_y > wanted + 10.0,
            "a keystroke after the wheel must reveal the caret again: offset {back_y}, wheel left \
             it at {wanted}"
        );
    }

    // Patched and wholesale display-list builders must agree item for item (checked on TextArea
    // with placeholder plus Slider).

    extern "C" fn text_area_and_slider_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::{slider::Slider, text_area::TextArea};
        let slider_value = data
            .downcast_ref::<SliderUiState>()
            .map_or(40.0, |s| s.slider_value);
        let labelled = |label: &str, class: &str, widget: Dom| {
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; margin-bottom: 16px;")
                .with_child(
                    Dom::create_span_with_text(label)
                        .with_ids_and_classes(
                            vec![azul_core::dom::IdOrClass::Class(class.into())].into(),
                        )
                        .with_css("font-size: 13px; margin-bottom: 4px;"),
                )
                .with_child(widget)
        };
        Dom::create_body()
            .with_css("display: flex; flex-direction: column; padding: 20px;")
            .with_child(labelled(
                "TextArea",
                "cap-ta",
                TextArea::create()
                    .with_placeholder("Multi line text area".into())
                    .dom(),
            ))
            .with_child(labelled(
                "Slider",
                "cap-slider",
                Slider::create(slider_value, 0.0, 100.0)
                    .with_on_value_change(
                        data.clone(),
                        azul_layout::widgets::slider::SliderOnValueChangeCallback {
                            cb: slider_demo_on_change,
                            ctx: azul_core::refany::OptionRefAny::None,
                        },
                    )
                    .dom(),
            ))
    }

    /// The rects the report watched: textarea box, its placeholder, the
    /// caption under it (the slider's label).
    fn watched_rects(
        window: &HeadlessWindow,
        when: &str,
    ) -> (azul_core::geom::LogicalRect, azul_core::geom::LogicalRect) {
        // Placeholder is engine-painted (no DOM node); `assert_builders_agree` checks its glyphs
        // directly across the full display list.
        let ta = rects_by_class(window, "__azul-native-text-area-container");
        let cap = rects_by_class(window, "cap-slider");
        assert_eq!(ta.len(), 1, "{when}: {ta:?}");
        assert_eq!(cap.len(), 1, "{when}: {cap:?}");
        (ta[0], cap[0])
    }

    fn assert_builders_agree(window: &mut HeadlessWindow, when: &str) {
        let lw = window.common.layout_window.as_mut().expect("layout window");
        let was_patched = lw.layout_cache.last_build_was_patched;
        let mismatches = lw.verify_patched_display_list(azul_core::dom::DomId::ROOT_ID);
        assert!(
            mismatches.is_empty(),
            "{when} (patched build = {was_patched}): the PATCHED display list differs from the \
             WHOLESALE build of the same layout results — two builders, two pictures:\n{}",
            mismatches.join("\n")
        );
    }

    #[test]
    fn the_patched_display_list_equals_the_wholesale_build_for_the_widgets_scene() {
        use azul_core::events::MouseButton;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(SliderUiState {
            slider_value: 40.0,
            interactions: 0,
        })));
        let mut window = make_window_sized(&state, text_area_and_slider_layout, 400.0, 400.0);
        window.regenerate_layout().expect("initial layout");
        let first = watched_rects(&window, "first layout");
        // Second pass is structure-preserved (patched display-list build).
        window.regenerate_layout().expect("settle");
        let second = watched_rects(&window, "settle");
        assert_eq!(
            first, second,
            "pass 1 and pass 2 must place the textarea and the caption identically"
        );
        assert_builders_agree(&mut window, "after the settle pass");

        // Hover the slider thumb (a paint-only restyle: wholesale re-emit),
        // then a RefreshDom rebuild under that hover (a patched build).
        let thumbs = rects_by_class(&window, "__azul-native-slider-thumb");
        assert_eq!(thumbs.len(), 1, "{thumbs:?}");
        let t = thumbs[0];
        step(
            &mut window,
            HeadlessEvent::MouseMove {
                x: t.origin.x + t.size.width / 2.0,
                y: t.origin.y + t.size.height / 2.0,
            },
        );
        let hovered = watched_rects(&window, "hovering the thumb");
        assert_eq!(
            second, hovered,
            "a hover on the slider must not move the textarea or the caption"
        );
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        window.regenerate_layout().expect("RefreshDom under hover");
        assert_eq!(second, watched_rects(&window, "RefreshDom under hover"));
        assert_builders_agree(&mut window, "after a RefreshDom under the thumb hover");

        // Drag the slider (the widget's own RefreshDom + dataset merge), then
        // hover the textarea itself (its :hover border) — every frame agrees.
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseMove {
                x: t.origin.x + 40.0,
                y: t.origin.y + t.size.height / 2.0,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );
        assert_eq!(second, watched_rects(&window, "after the drag"));
        assert_builders_agree(&mut window, "after the slider drag");
        let ta = second.0;
        step(
            &mut window,
            HeadlessEvent::MouseMove {
                x: ta.origin.x + 10.0,
                y: ta.origin.y + 10.0,
            },
        );
        assert_eq!(second, watched_rects(&window, "hovering the textarea"));
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        window
            .regenerate_layout()
            .expect("RefreshDom under the textarea hover");
        assert_eq!(
            second,
            watched_rects(&window, "RefreshDom under the textarea hover")
        );
        assert_builders_agree(&mut window, "after a RefreshDom under the textarea hover");
    }

    // Press-target capture delivers MouseUp to the node latched on MouseDown even if the pointer
    // moves off it, without duplicating on ancestors.

    #[derive(Debug, Clone)]
    struct PressLog {
        a_down: Arc<core::sync::atomic::AtomicUsize>,
        a_up: Arc<core::sync::atomic::AtomicUsize>,
        b_up: Arc<core::sync::atomic::AtomicUsize>,
        body_up: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn press_log_bump(
        mut refany: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(counter) = refany.downcast_ref::<Arc<core::sync::atomic::AtomicUsize>>() {
            counter.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    fn counting_callback(
        filter: azul_core::events::HoverEventFilter,
        counter: &Arc<core::sync::atomic::AtomicUsize>,
    ) -> azul_core::callbacks::CoreCallbackData {
        use azul_core::callbacks::{CoreCallback, CoreCallbackData};
        CoreCallbackData {
            event: azul_core::events::EventFilter::Hover(filter),
            callback: CoreCallback {
                cb: press_log_bump as usize,
                ctx: azul_core::refany::OptionRefAny::None,
            },
            refany: RefAny::new(counter.clone()),
        }
    }

    extern "C" fn press_capture_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::events::HoverEventFilter;
        let log = data
            .downcast_ref::<PressLog>()
            .map(|l| l.clone())
            .expect("press log");
        Dom::create_body()
            .with_css("display: flex; flex-direction: row; width: 100%; height: 100%;")
            .with_callbacks(vec![counting_callback(HoverEventFilter::MouseUp, &log.body_up)].into())
            .with_child(
                Dom::create_div()
                    .with_ids_and_classes(vec![azul_core::dom::IdOrClass::Class("a".into())].into())
                    .with_css("width: 100px; height: 100px;")
                    .with_callbacks(
                        vec![
                            counting_callback(HoverEventFilter::MouseDown, &log.a_down),
                            counting_callback(HoverEventFilter::MouseUp, &log.a_up),
                        ]
                        .into(),
                    ),
            )
            .with_child(
                Dom::create_div()
                    .with_ids_and_classes(vec![azul_core::dom::IdOrClass::Class("b".into())].into())
                    .with_css("width: 100px; height: 100px;")
                    .with_callbacks(
                        vec![counting_callback(HoverEventFilter::MouseUp, &log.b_up)].into(),
                    ),
            )
    }

    #[test]
    fn the_pressed_node_gets_its_release_wherever_the_pointer_let_go() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        use azul_core::events::MouseButton;

        let log = PressLog {
            a_down: Arc::new(AtomicUsize::new(0)),
            a_up: Arc::new(AtomicUsize::new(0)),
            b_up: Arc::new(AtomicUsize::new(0)),
            body_up: Arc::new(AtomicUsize::new(0)),
        };
        let state = Arc::new(RefCell::new(RefAny::new(log.clone())));
        let mut window = make_window_sized(&state, press_capture_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");

        // Press on A, drag onto B, release there.
        step(&mut window, HeadlessEvent::MouseMove { x: 50.0, y: 50.0 });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        assert_eq!(log.a_down.load(Ordering::SeqCst), 1);
        step(&mut window, HeadlessEvent::MouseMove { x: 150.0, y: 50.0 });
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );

        assert_eq!(
            log.a_up.load(Ordering::SeqCst),
            1,
            "the node that was PRESSED must get the release although the pointer let go over B"
        );
        assert_eq!(
            log.b_up.load(Ordering::SeqCst),
            1,
            "the hovered node's release is unchanged"
        );
        assert_eq!(
            log.body_up.load(Ordering::SeqCst),
            1,
            "the shared ancestor sees the release ONCE — the captured release is at-target-only"
        );

        // Press and release on the same node: exactly one release, as before.
        step(&mut window, HeadlessEvent::MouseMove { x: 50.0, y: 50.0 });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            &mut window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );
        assert_eq!(log.a_up.load(Ordering::SeqCst), 2);
        assert_eq!(log.body_up.load(Ordering::SeqCst), 2);
    }

    // Indicator widgets (CheckBox, RadioGroup, Switch) center their marks via their container flex
    // layout.

    extern "C" fn indicator_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::{check_box::CheckBox, radio_group::RadioGroup, switch::Switch};
        let options: azul_css::StringVec =
            vec![azul_css::AzString::from("a"), azul_css::AzString::from("b")].into();
        Dom::create_body()
            .with_child(CheckBox::create(true).dom())
            .with_child(RadioGroup::create(options).dom())
            .with_child(Switch::create(true).dom())
    }

    #[test]
    fn indicator_marks_are_centred_in_their_boxes() {
        fn centre(r: &azul_core::geom::LogicalRect) -> (f32, f32) {
            (
                r.origin.x + r.size.width / 2.0,
                r.origin.y + r.size.height / 2.0,
            )
        }
        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, indicator_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        // (widget, container class, mark class, horizontally centered); a switch knob sits at one
        // end of its track, so only vertical centering applies.
        for (widget, container, mark, both_axes) in [
            (
                "CheckBox",
                "__azul-native-checkbox-container",
                "__azul-native-checkbox-content",
                true,
            ),
            (
                "RadioGroup",
                "__azul-native-radio-group-circle",
                "__azul-native-radio-group-dot",
                true,
            ),
            (
                "Switch",
                "__azul-native-switch",
                "__azul-native-switch-knob",
                false,
            ),
        ] {
            let boxes = rects_by_class(&window, container);
            let marks = rects_by_class(&window, mark);
            assert!(
                !boxes.is_empty() && boxes.len() == marks.len(),
                "{widget}: {} boxes vs {} marks ({boxes:?} / {marks:?})",
                boxes.len(),
                marks.len()
            );
            for (b, m) in boxes.iter().zip(marks.iter()) {
                let (bx, by) = centre(b);
                let (mx, my) = centre(m);
                assert!(
                    (by - my).abs() <= 0.5,
                    "{widget}: mark {m:?} is not vertically centred in its box {b:?}"
                );
                if both_axes {
                    assert!(
                        (bx - mx).abs() <= 0.5,
                        "{widget}: mark {m:?} is not horizontally centred in its box {b:?}"
                    );
                }
            }
        }
    }

    // CSS animation driver (`CSS_ANIMATION_TIMER_ID`, 16ms) advances 150ms transitions once per
    // timer tick rather than per loop pass.

    extern "C" fn switch_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::switch::Switch;
        Dom::create_body().with_child(Switch::create(false).dom())
    }

    /// The first laid-out node carrying `class`.
    fn node_with_class(window: &HeadlessWindow, class: &str) -> Option<azul_core::dom::NodeId> {
        use azul_core::dom::{DomId, IdOrClass, NodeId};

        let lw = window.common.layout_window.as_ref()?;
        let dom = lw.layout_results.get(&DomId::ROOT_ID)?;
        dom.styled_dom
            .node_data
            .as_container()
            .internal
            .iter()
            .position(|data| {
                data.get_ids_and_classes()
                    .iter()
                    .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == class))
            })
            .map(NodeId::new)
    }

    /// Builds a toggled switch window with the animation driver armed on a frozen test clock.
    fn toggled_switch_window() -> HeadlessWindow {
        use azul_core::dom::DomId;
        use azul_css::props::{
            basic::PixelValue,
            property::CssProperty,
            style::{StyleTransform, StyleTransformVec},
        };
        use azul_layout::overlay::ContentChange;

        azul_core::task::reset_test_clock();
        azul_core::task::freeze_test_clock();
        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_with(&state, switch_layout);
        window.regenerate_layout().expect("initial layout");
        let knob =
            node_with_class(&window, "__azul-native-switch-knob").expect("the switch has a knob");
        if let Some(lw) = window.common.layout_window.as_mut() {
            let _ = lw.apply_content_change(ContentChange::NodeCss {
                dom_id: DomId::ROOT_ID,
                node_id: knob,
                props: vec![CssProperty::const_transform(StyleTransformVec::from_vec(
                    vec![StyleTransform::TranslateX(PixelValue::const_px(16))],
                ))],
                override_only: false,
            });
        }
        window.arm_animation_drivers_if_needed();
        window
    }

    /// How far the knob's glide has come, 0..=1 (`None` once it settled).
    fn knob_glide_progress(window: &HeadlessWindow) -> Option<f32> {
        use azul_css::props::property::CssPropertyType;

        window
            .common
            .layout_window
            .as_ref()?
            .css_transitions
            .iter()
            .find(|tr| tr.prop_type == CssPropertyType::Transform)
            .map(|tr| tr.t)
    }

    #[test]
    fn css_driver_steps_once_per_timer_period_not_per_pass() {
        use azul_core::task::CSS_ANIMATION_TIMER_ID;

        let mut window = toggled_switch_window();
        let armed = window
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.timers.contains_key(&CSS_ANIMATION_TIMER_ID));

        let _ = azul_core::task::advance_test_clock_ms(16);
        let first = window.process_timers_and_threads();
        let progress = knob_glide_progress(&window);
        // X11 and Wayland run the pass again in the same loop turn.
        let again = window.process_timers_and_threads();
        let progress_again = knob_glide_progress(&window);
        azul_core::task::reset_test_clock();

        assert!(
            armed,
            "harness: the toggle seeds a glide and arms the driver"
        );
        assert!(
            first,
            "harness: the driver's first frame steps the knob and owes a redraw"
        );
        assert!(
            !again,
            "a second pass in the same instant is not a frame: it must neither step the glide \
             again nor owe a relayout and a redraw (progress {progress:?} -> {progress_again:?})"
        );
    }

    /// Verifies that a late timer wake does not drop the subsequent on-time frame (matching NSTimer
    /// behavior behind slow frames).
    #[test]
    fn css_driver_steps_on_an_on_time_wake_after_a_late_one() {
        // The driver paces at the window's monitor rate: 60 Hz here, one
        // period = 16.67 ms, so its wakes are due at 16.7, 33.3 and 50 ms.
        let mut window = toggled_switch_window();
        let _ = azul_core::task::advance_test_clock_ms(17);
        let first = window.process_timers_and_threads();
        // The 33 ms wake comes 10 ms late (43 ms) ...
        let _ = azul_core::task::advance_test_clock_ms(26);
        let late = window.process_timers_and_threads();
        let progress_late = knob_glide_progress(&window);
        // ... and the 50 ms one on time, 8 ms after it: less than half a
        // period, but in a later period of the driver's schedule.
        let _ = azul_core::task::advance_test_clock_ms(8);
        let on_time = window.process_timers_and_threads();
        let progress_on_time = knob_glide_progress(&window);
        azul_core::task::reset_test_clock();

        assert!(
            first && late,
            "harness: the first wake and the late one both step the knob"
        );
        assert!(
            on_time,
            "the on-time wake after a late one is a frame of its own and must step the knob \
             (progress {progress_late:?} -> {progress_on_time:?})"
        );
    }

    /// Verifies that a DOM rebuild between two CSS animation driver frames does not count as
    /// animation elapsed time.
    #[test]
    fn a_dom_rebuild_between_two_driver_frames_is_not_animation_time() {
        let mut window = toggled_switch_window();
        let _ = azul_core::task::advance_test_clock_ms(16);
        let first = window.process_timers_and_threads();
        let after_first = knob_glide_progress(&window);
        // The toggle's rebuild runs next and takes 60 ms ...
        let _ = azul_core::task::advance_test_clock_ms(60);
        let rebuilt = window.regenerate_layout().is_ok();
        // ... and the driver's next frame follows one period later.
        let _ = azul_core::task::advance_test_clock_ms(16);
        let second = window.process_timers_and_threads();
        let after_second = knob_glide_progress(&window);
        azul_core::task::reset_test_clock();

        assert!(
            first && rebuilt && second,
            "harness: two driver frames with a rebuild between them (first {first}, rebuilt \
             {rebuilt}, second {second})"
        );
        let (Some(before), Some(after)) = (after_first, after_second) else {
            panic!(
                "harness: the glide is in flight across the rebuild ({after_first:?} -> \
                 {after_second:?})"
            );
        };
        // A frame is 1/9 of the knob's 150 ms glide. The frame after the
        // rebuild may take the rebuild's last frame and its own, 2/9 - not
        // the 76 ms that passed since the first one.
        assert!(
            after - before <= 2.0 / 9.0 + 0.01,
            "the frame after a 60 ms rebuild advanced the glide from {before} to {after}, i.e. \
             by {} of it; at most two frames' worth (0.22) may land in one step",
            after - before
        );
    }

    // Long-press wake-up timer (`LONG_PRESS_TIMER_ID`, threshold + 15 ms) must honor its initial
    // delay so early timer passes do not consume it prematurely.

    #[derive(Debug, Clone)]
    struct LongPressLog {
        hits: Arc<core::sync::atomic::AtomicUsize>,
    }

    extern "C" fn count_long_press(
        mut refany: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        if let Some(log) = refany.downcast_ref::<LongPressLog>() {
            log.hits.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
        }
        azul_core::callbacks::Update::DoNothing
    }

    /// A 300x200 box that counts the `LongPress` events it receives.
    extern "C" fn long_press_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            events::{EventFilter, HoverEventFilter},
        };
        let log = data
            .downcast_ref::<LongPressLog>()
            .map(|l| l.clone())
            .expect("long-press log");
        Dom::create_body().with_child(
            Dom::create_div()
                .with_css("width: 300px; height: 200px;")
                .with_callbacks(
                    vec![CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::LongPress),
                        callback: CoreCallback {
                            cb: count_long_press as usize,
                            ctx: azul_core::refany::OptionRefAny::None,
                        },
                        refany: RefAny::new(log),
                    }]
                    .into(),
                ),
        )
    }

    fn long_press_log() -> LongPressLog {
        LongPressLog {
            hits: Arc::new(core::sync::atomic::AtomicUsize::new(0)),
        }
    }

    fn long_press_wake_armed(window: &HeadlessWindow) -> bool {
        window
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.timers.contains_key(&azul_core::task::LONG_PRESS_TIMER_ID))
    }

    #[test]
    fn a_timer_pass_before_the_threshold_does_not_spend_the_long_press_wake() {
        use azul_core::events::MouseButton;

        // Frozen from before the press, so the wake-up's own schedule is a
        // pure function of the ticks below, whatever this machine's speed.
        azul_core::task::reset_test_clock();
        azul_core::task::freeze_test_clock();
        let state = Arc::new(RefCell::new(RefAny::new(long_press_log())));
        let mut window = make_window_sized(&state, long_press_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        step(&mut window, HeadlessEvent::MouseMove { x: 150.0, y: 100.0 });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        let armed_at_press = long_press_wake_armed(&window);

        // The pass X11 and Wayland run on the very next loop turn ...
        let _ = window.process_timers_and_threads();
        let armed_after_same_instant = long_press_wake_armed(&window);
        // ... and one a few ms later (another timer, a thread tick).
        let _ = azul_core::task::advance_test_clock_ms(5);
        let _ = window.process_timers_and_threads();
        let armed_after_5ms = long_press_wake_armed(&window);
        azul_core::task::reset_test_clock();

        assert!(
            armed_at_press,
            "harness: a press arms the long-press wake-up"
        );
        assert!(
            armed_after_same_instant && armed_after_5ms,
            "a timer pass 0 ms and 5 ms into a 500 ms press must leave the long-press wake-up \
             armed for its threshold; still armed after the same-instant pass: \
             {armed_after_same_instant}, after the +5 ms pass: {armed_after_5ms}"
        );
    }

    /// Verifies that a motionless press held past the short real-time threshold fires `LongPress`
    /// once.
    #[test]
    fn a_motionless_press_fires_long_press_once_past_its_threshold() {
        use core::sync::atomic::Ordering;

        use azul_core::events::MouseButton;

        azul_core::task::reset_test_clock();
        let log = long_press_log();
        let state = Arc::new(RefCell::new(RefAny::new(log.clone())));
        let mut window = make_window_sized(&state, long_press_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        // 30 ms, so the wake-up is due 45 ms after the press.
        if let Some(lw) = window.common.layout_window.as_mut() {
            lw.gesture_drag_manager.config.long_press_time_threshold_ms = 30;
        }
        step(&mut window, HeadlessEvent::MouseMove { x: 150.0, y: 100.0 });
        step(
            &mut window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        let at_press = log.hits.load(Ordering::SeqCst);

        // Perfectly still, past the threshold and the wake-up's margin.
        std::thread::sleep(std::time::Duration::from_millis(80));
        let _ = window.process_timers_and_threads();
        let after_wake = log.hits.load(Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let _ = window.process_timers_and_threads();
        let later = log.hits.load(Ordering::SeqCst);

        assert_eq!(at_press, 0, "harness: a fresh press is not a long press");
        assert_eq!(
            after_wake, 1,
            "a press held still for 80 ms past a 30 ms threshold must fire LongPress when the \
             wake-up runs its pass"
        );
        assert_eq!(later, 1, "a delivered long press must not fire again");
    }

    // Ribbon tab switching: clicking tabs triggers RefreshDom, replacing the content band (shifting
    // NodeIds) and swapping active/inactive tab header styles above an unchanging document block.

    #[derive(Debug, Clone)]
    struct RibbonUiState {
        active_tab: usize,
        /// Gives each tab header a distinct border color (`RibbonTab::style`) when enabled.
        bordered: bool,
    }

    /// Desktop viewport size (400x300 triggers the ribbon's mobile layout without a clickable tab
    /// strip).
    const RIBBON_W: f32 = 1000.0;
    const RIBBON_H: f32 = 600.0;

    extern "C" fn on_ribbon_tab(
        mut refany: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
        idx: usize,
    ) -> azul_core::callbacks::Update {
        if let Some(mut s) = refany.downcast_mut::<RibbonUiState>() {
            s.active_tab = idx;
        }
        azul_core::callbacks::Update::RefreshDom
    }

    extern "C" fn ribbon_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
            props::{
                basic::color::ColorU,
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
                style::{
                    background::{StyleBackgroundContent, StyleBackgroundContentVec},
                    border::{
                        BorderStyle, LayoutBorderBottomWidth, LayoutBorderLeftWidth,
                        LayoutBorderRightWidth, LayoutBorderTopWidth, StyleBorderBottomColor,
                        StyleBorderBottomStyle, StyleBorderLeftColor, StyleBorderLeftStyle,
                        StyleBorderRightColor, StyleBorderRightStyle, StyleBorderTopColor,
                        StyleBorderTopStyle,
                    },
                },
            },
            AzString,
        };
        use azul_layout::widgets::ribbon::{
            Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec,
        };

        let (active, bordered) = data
            .downcast_ref::<RibbonUiState>()
            .map(|s| (s.active_tab, s.bordered))
            .unwrap_or((0, false));

        let tab_border = |r: u8, g: u8, b: u8| {
            if !bordered {
                return CssPropertyWithConditionsVec::from_vec(Vec::new());
            }
            let c = ColorU { r, g, b, a: 255 };
            CssPropertyWithConditionsVec::from_vec(vec![
                CssPropertyWithConditions::simple(CssProperty::border_top_style(
                    StyleBorderTopStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::border_right_style(
                    StyleBorderRightStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::border_bottom_style(
                    StyleBorderBottomStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::border_left_style(
                    StyleBorderLeftStyle {
                        inner: BorderStyle::Solid,
                    },
                )),
                CssPropertyWithConditions::simple(CssProperty::border_top_width(
                    LayoutBorderTopWidth::const_px(2),
                )),
                CssPropertyWithConditions::simple(CssProperty::border_right_width(
                    LayoutBorderRightWidth::const_px(2),
                )),
                CssPropertyWithConditions::simple(CssProperty::border_bottom_width(
                    LayoutBorderBottomWidth::const_px(2),
                )),
                CssPropertyWithConditions::simple(CssProperty::border_left_width(
                    LayoutBorderLeftWidth::const_px(2),
                )),
                CssPropertyWithConditions::simple(CssProperty::border_top_color(
                    StyleBorderTopColor { inner: c },
                )),
                CssPropertyWithConditions::simple(CssProperty::border_right_color(
                    StyleBorderRightColor { inner: c },
                )),
                CssPropertyWithConditions::simple(CssProperty::border_bottom_color(
                    StyleBorderBottomColor { inner: c },
                )),
                CssPropertyWithConditions::simple(CssProperty::border_left_color(
                    StyleBorderLeftColor { inner: c },
                )),
            ])
        };

        // Different group counts and label lengths per tab, so the replaced
        // subtree differs in node count AND painted extent - a rect carried
        // over from the previous tab cannot happen to be the right size.
        let tab = |label: &str, groups: usize, btns: usize| {
            let mut t = RibbonTab::new(AzString::from(label));
            for g in 0..groups {
                let mut grp = RibbonGroup::new(AzString::from(format!("{label}-G{g}")));
                for b in 0..btns {
                    grp.add_item(RibbonItem::LargeButton(RibbonButton::new(
                        AzString::from(""),
                        AzString::from(format!("{label}{g}{b}")),
                    )));
                }
                t.add_group(grp);
            }
            t
        };

        // Give each tab a distinct border color via RibbonTab::style so misattributed damage rects
        // stand out in frame dumps.
        let ribbon = Ribbon::new(RibbonTabVec::from_vec(vec![
            tab("HOME", 3, 2).with_style(tab_border(255, 0, 0)),
            tab("INSERT", 1, 4).with_style(tab_border(0, 160, 0)),
            tab("DESIGN", 2, 1).with_style(tab_border(0, 0, 255)),
        ]))
        .with_active_tab(active)
        .with_on_tab_click(
            data.clone(),
            on_ribbon_tab as azul_layout::widgets::ribbon::RibbonOnTabClickCallbackType,
        );

        let doc = Dom::create_div().with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(RIBBON_W))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(RIBBON_H))),
                CssPropertyWithConditions::simple(CssProperty::background_content(
                    StyleBackgroundContentVec::from(vec![StyleBackgroundContent::Color(ColorU {
                        r: 0,
                        g: 128,
                        b: 0,
                        a: 255,
                    })]),
                )),
            ]
            .into(),
        );

        // The viewport's scrollbar is overlay chrome: a tab click changes the
        // page's scroll height, so its thumb would be damaged below the ribbon
        // and this test would read window chrome as document damage.
        Dom::create_body()
            .with_css("overflow: hidden;")
            .with_child(ribbon.dom())
            .with_child(doc)
    }

    /// The phone's window of [`ribbon_band_layout`].
    const BAND_W: f32 = 411.0;
    const BAND_H: f32 = 800.0;

    /// A ribbon of six tabs in the status bar's band of a Pixel 8 (`TabStyle::TouchPills`, the camera between two lanes),
    /// the tab shown from [`RibbonUiState::active_tab`]: what the showcase's "Ribbon in the band" and a phone's `AzWriter` show.
    extern "C" fn ribbon_band_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        six_tab_ribbon(data, true)
    }

    /// The same six tabs as a plain row of touch pills, with no status bar band (no camera, no lanes).
    extern "C" fn ribbon_row_layout(data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        six_tab_ribbon(data, false)
    }

    fn six_tab_ribbon(mut data: RefAny, in_the_band: bool) -> Dom {
        use azul_core::{
            display_features::{DisplayFeatures, DisplayPreset},
            geom::LogicalSize,
        };
        use azul_layout::widgets::{
            ribbon::{Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec},
            tab_strip::StatusBarBand,
            tabs::TabStyle,
            themes::UiTheme,
        };

        let active = data
            .downcast_ref::<RibbonUiState>()
            .map(|s| s.active_tab)
            .unwrap_or(0);
        let size = LogicalSize::new(BAND_W, BAND_H);
        let preset = DisplayPreset::Pixel8;
        let band = StatusBarBand::from_display(
            &DisplayFeatures::simulate(preset, size),
            &preset.safe_area(size),
            size,
        );
        let tabs: Vec<RibbonTab> = ["Home", "Insert", "Draw", "Design", "Layout", "Review"]
            .iter()
            .map(|name| {
                RibbonTab::new((*name).into()).with_group(
                    RibbonGroup::new("Clipboard".into()).with_item(RibbonItem::LargeButton(
                        RibbonButton::new("content_paste".into(), "Paste".into()),
                    )),
                )
            })
            .collect();
        let mut ribbon = Ribbon::new(RibbonTabVec::from_vec(tabs))
            .with_active_tab(active)
            .with_tab_style(TabStyle::TouchPills)
            .with_theme(UiTheme::Flora)
            .with_on_tab_click(
                data.clone(),
                on_ribbon_tab as azul_layout::widgets::ribbon::RibbonOnTabClickCallbackType,
            );
        if in_the_band {
            ribbon = ribbon.with_status_bar(band);
        }
        Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(ribbon.dom_desktop())
    }

    /// On-screen rects of every laid-out node carrying `class`, left to right.
    fn rects_by_class(window: &HeadlessWindow, class: &str) -> Vec<azul_core::geom::LogicalRect> {
        use azul_core::{
            dom::{DomId, DomNodeId, IdOrClass},
            geom::LogicalRect,
            styled_dom::NodeHierarchyItemId,
        };

        let Some(lw) = window.common.layout_window.as_ref() else {
            return Vec::new();
        };
        let Some(dom) = lw.layout_results.get(&DomId { inner: 0 }) else {
            return Vec::new();
        };
        let mut found: Vec<LogicalRect> = Vec::new();
        for (node_id, data) in dom
            .styled_dom
            .node_data
            .as_container()
            .internal
            .iter()
            .enumerate()
        {
            let matches = data.get_ids_and_classes().iter().any(|c| match c {
                IdOrClass::Class(s) => s.as_str() == class,
                IdOrClass::Id(_) => false,
            });
            if !matches {
                continue;
            }
            let dnid = DomNodeId {
                dom: DomId { inner: 0 },
                node: NodeHierarchyItemId::from_crate_internal(Some(azul_core::dom::NodeId::new(
                    node_id,
                ))),
            };
            // Tab headers expose HitTestArea bounds via their MouseUp callbacks; ribbon root falls
            // back to its layout box (mobile variants yield neither).
            let bounds = lw.get_node_hit_test_bounds(dnid).or_else(|| {
                Some(LogicalRect {
                    origin: lw.get_node_position(dnid)?,
                    size: lw.get_node_size(dnid)?,
                })
            });
            if let Some(r) = bounds {
                found.push(r);
            }
        }
        found.sort_by(|a, b| a.origin.x.total_cmp(&b.origin.x));
        found
    }

    fn tab_header_centre(window: &HeadlessWindow, idx: usize) -> Option<(f32, f32)> {
        let r = *rects_by_class(window, "__azul-native-ribbon-tab").get(idx)?;
        Some((
            r.origin.x + r.size.width / 2.0,
            r.origin.y + r.size.height / 2.0,
        ))
    }

    /// What the layout holds for the nodes of the ribbon's rows (the classes the tab rows carry), as one line: for each, its
    /// parent, whether the layout tree has a box for it and how big the box is. What a test prints when a pill has none.
    fn explain_rows(window: &HeadlessWindow) -> String {
        use azul_core::dom::{DomId, IdOrClass, NodeId};

        let Some(lw) = window.common.layout_window.as_ref() else {
            return "no layout window".to_string();
        };
        let Some(result) = lw.layout_results.get(&DomId { inner: 0 }) else {
            return "no layout result".to_string();
        };
        let nodes = result.styled_dom.node_data.as_container();
        let hierarchy = result.styled_dom.node_hierarchy.as_container();
        let mut out = format!(
            "{} dom nodes, {} layout nodes, {} dom_to_layout entries, {} positions, cache tree {:?} nodes; ",
            nodes.internal.len(),
            result.layout_tree.nodes.len(),
            result.layout_tree.dom_to_layout.len(),
            result.calculated_positions.len(),
            lw.layout_cache.tree.as_ref().map(|t| t.nodes.len()),
        );
        for (i, data) in nodes.internal.iter().enumerate() {
            let ids_and_classes = data.get_ids_and_classes();
            let classes: Vec<&str> = ids_and_classes
                .iter()
                .filter_map(|c| match c {
                    IdOrClass::Class(s)
                        if s.as_str().starts_with("__azul-native-ribbon")
                            || s.as_str().starts_with("__azul-native-tabs") =>
                    {
                        Some(s.as_str().trim_start_matches("__azul-native-"))
                    }
                    _ => None,
                })
                .collect();
            if classes.is_empty() {
                continue;
            }
            let id = NodeId::new(i);
            let boxes: Option<Vec<usize>> = result
                .layout_tree
                .dom_to_layout
                .get(&id)
                .map(|b| b.iter().map(|k| k.index()).collect());
            let size = boxes
                .as_ref()
                .and_then(|b| b.first())
                .and_then(|k| result.layout_tree.nodes.get(*k))
                .and_then(|n| n.used_size)
                .map(|s| (s.width, s.height));
            let parent = hierarchy.internal.get(i).and_then(|h| h.parent_id()).map(|p| p.index());
            // The `display` the cascade resolved for the node and every `display` its own style declares, in order
            // (priority, number of conditions, value): the tab bar hides itself on a phone-width viewport by a conditional
            // declaration that the chrome's own unconditional one comes after.
            let resolved = {
                use azul_css::props::property::CssPropertyType;
                let cache = result.styled_dom.get_css_property_cache();
                let styled_nodes = result.styled_dom.styled_nodes.as_container();
                let state = &styled_nodes[id].styled_node_state;
                cache
                    .get_property(data, &id, state, &CssPropertyType::Display)
                    .map(|p| format!("{p:?}"))
            };
            let declared: Vec<String> = data
                .style
                .rules
                .as_ref()
                .iter()
                .flat_map(|rule| {
                    rule.declarations.as_ref().iter().filter_map(move |d| match d {
                        azul_css::css::CssDeclaration::Static(p)
                            if p.get_type() == azul_css::props::property::CssPropertyType::Display =>
                        {
                            Some(format!("{:?}/{}/{p:?}", rule.priority, rule.conditions.as_ref().len()))
                        }
                        _ => None,
                    })
                })
                .collect();
            let shown = if classes.iter().any(|c| c.ends_with("tabbar") || c.ends_with("touch-band")) {
                format!(" resolved display {resolved:?} declared {declared:?}")
            } else {
                String::new()
            };
            out.push_str(&format!("[{i} parent {parent:?} {classes:?} boxes {boxes:?} size {size:?}{shown}] "));
        }
        out
    }

    /// Measures the laid-out bottom edge of the ribbon so the control surface stays strictly below
    /// it.
    fn ribbon_bottom(window: &HeadlessWindow) -> f32 {
        rects_by_class(window, "__azul-native-ribbon")
            .iter()
            .map(|r| r.origin.y + r.size.height)
            .fold(0.0_f32, f32::max)
    }

    /// The app-side tab index (`RefAny::downcast_ref` needs `&mut self`).
    fn active_tab_of(state: &Arc<RefCell<RefAny>>) -> Option<usize> {
        let mut g = state.borrow_mut();
        let r: &mut RefAny = &mut g;
        r.downcast_ref::<RibbonUiState>().map(|s| s.active_tab)
    }

    fn click_at(window: &mut HeadlessWindow, x: f32, y: f32) -> FrameDamage {
        use azul_core::events::MouseButton;
        step(window, HeadlessEvent::MouseMove { x, y });
        step(
            window,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        step(
            window,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        )
    }

    /// Text items of a window's display list, as debug strings.
    fn dl_texts(window: &HeadlessWindow) -> Vec<String> {
        let Some(lw) = window.common.layout_window.as_ref() else {
            return Vec::new();
        };
        let Some(r) = lw.layout_results.get(&azul_core::dom::DomId { inner: 0 }) else {
            return Vec::new();
        };
        r.display_list
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayListItem::Text { .. } => Some(format!("{i:?}")),
                _ => None,
            })
            .collect()
    }

    /// Lets the CSS transitions of `window` run out, a frame at a time on the layout window's own clock.
    ///
    /// A click that changes a tab's kind starts the fades of its pills (a face over 120 ms, a label that holds its old
    /// colour for the first part of that and then steps): the frame right after the click paints the held colours, a
    /// page built in the new state the final ones. The colour a text is painted in is the same in both once the
    /// transitions have run out, which is what the comparisons below are about.
    fn settle_transitions(window: &mut HeadlessWindow) {
        if let Some(lw) = window.common.layout_window.as_mut() {
            for _ in 0..180 {
                let _ = lw.tick_animations(1.0 / 60.0);
                let _ = lw.serve_animation_frame_work();
            }
            assert!(lw.css_transitions.is_empty(), "the transitions have run out: {:?}", lw.css_transitions.len());
        }
    }

    /// Builds a pair of windows at `active_tab = 1`: one reached by clicking, and one initialized
    /// directly there.
    fn switched_and_fresh() -> (HeadlessWindow, HeadlessWindow, f32, f32, FrameDamage) {
        let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 0,
            bordered: false,
        })));
        let mut window = make_window_sized(&state, ribbon_layout, RIBBON_W, RIBBON_H);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let Some((x, y)) = tab_header_centre(&window, 1) else {
            panic!("no ribbon tab headers in the layout - the harness built the wrong DOM");
        };
        let damage = click_at(&mut window, x, y);
        window.regenerate_layout().expect("post-click relayout");
        assert_eq!(
            active_tab_of(&state),
            Some(1),
            "the click at ({x}, {y}) did not reach the tab header, so every comparison below \
             would pass for the wrong reason"
        );

        // Place the cursor identically in the fresh reference window so hover styling matches the
        // clicked window.
        let fresh_state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 1,
            bordered: false,
        })));
        let mut fresh = make_window_sized(&fresh_state, ribbon_layout, RIBBON_W, RIBBON_H);
        fresh.regenerate_layout().expect("fresh layout");
        step(&mut fresh, HeadlessEvent::MouseMove { x, y });
        fresh
            .regenerate_layout()
            .expect("fresh layout under the cursor");

        (window, fresh, x, y, damage)
    }

    /// Verifies that shrinking and growing the DOM across ribbon tab switches updates `dom_node_id`
    /// on cloned layout nodes instead of leaving out-of-range IDs.
    #[test]
    fn switching_ribbon_tabs_keeps_the_layout_tree_addressing_the_live_dom() {
        let (window, _fresh, _x, _y, _damage) = switched_and_fresh();

        // Switch to a larger tab and back to exercise positional fallback in both directions.
        let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 1,
            bordered: false,
        })));
        let mut w2 = make_window_sized(&state, ribbon_layout, RIBBON_W, RIBBON_H);
        w2.regenerate_layout().expect("layout");
        for target in [0usize, 2, 1, 0] {
            let Some((x, y)) = tab_header_centre(&w2, target) else {
                panic!("tab {target} has no header");
            };
            click_at(&mut w2, x, y);
            w2.regenerate_layout().expect("relayout after tab switch");
            assert_eq!(active_tab_of(&state), Some(target));
        }

        // The frames exist and are the right size - a tree that survived the
        // assertion must still paint.
        for (name, w) in [("clicked", &window), ("cycled", &w2)] {
            let pm = w
                .cpu_backend
                .last_frame
                .as_ref()
                .unwrap_or_else(|| panic!("{name} window produced no frame"))
                .clone_pixmap();
            assert_eq!(
                (pm.width(), pm.height()),
                (RIBBON_W as u32, RIBBON_H as u32)
            );
        }
    }

    /// Verifies that switching ribbon tabs re-resolves deactivated tab label text colors from the
    /// current cascade (`CompactGlyphRun::source_node_id`) rather than keeping stale baked
    /// glyph-run colors.
    #[test]
    fn clicking_a_ribbon_tab_re_resolves_the_deactivated_tabs_text_colour() {
        let (mut window, fresh, x, y, _damage) = switched_and_fresh();
        settle_transitions(&mut window);
        let (a, b) = (dl_texts(&window), dl_texts(&fresh));
        assert_eq!(a.len(), b.len(), "same state must emit the same Text items");
        for (i, (ta, tb)) in a.iter().zip(b.iter()).enumerate() {
            assert_eq!(
                ta, tb,
                "Text[{i}] differs after a tab click at ({x}, {y}); the clicked window painted a \
                 colour it resolved before the switch"
            );
        }
    }

    /// A tab of the ribbon in the status bar's band, clicked through the shell's own rebuild (the diff-first reconciliation, the
    /// states of the click carried over, the marker's `AfterMount`): the row keeps its six pills laid out. On a phone (and on the
    /// host) both lanes of the row were EMPTY after the first click, the selected tab without a box.
    #[test]
    fn clicking_a_tab_of_the_ribbon_in_the_band_keeps_the_pills_laid_out() {
        let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 0,
            bordered: false,
        })));
        let mut window = make_window_sized(&state, ribbon_band_layout, BAND_W, BAND_H);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let check = |stage: &str, window: &HeadlessWindow| {
            let boxes = rects_by_class(window, "__azul-native-ribbon-tab");
            assert_eq!(boxes.len(), 6, "{stage}: the six tabs are laid out: {boxes:?}; {}", explain_rows(window));
            for (i, r) in boxes.iter().enumerate() {
                assert!(
                    r.size.width > 0.0 && r.size.height > 0.0 && r.origin.x.is_finite() && r.origin.x < BAND_W * 3.0,
                    "{stage}: tab {i} has the box {r:?}: {boxes:?}"
                );
            }
            boxes
        };
        check("at first", &window);
        let Some((x, y)) = tab_header_centre(&window, 1) else {
            panic!("no ribbon tab headers in the layout");
        };
        click_at(&mut window, x, y);
        window.regenerate_layout().expect("post-click relayout");
        assert_eq!(active_tab_of(&state), Some(1), "the click at ({x}, {y}) did not reach the tab");
        check("right after the click", &window);
        settle_transitions(&mut window);
        let settled = check("after the fades", &window);
        window.regenerate_layout().expect("one more layout");
        let again = check("after one more layout", &window);
        assert_eq!(settled, again, "a layout of an unchanged DOM moves nothing");
    }

    /// How the six pills of a ribbon in the band can be lost, one way at a time, each in a window of its own: a click on another
    /// tab, the state changed with no input at all, the pointer over a tab, a tab pressed and not released, a click on the tab
    /// that is shown already, two changes in a row, and the same click and change in a row of pills with no band. The pills
    /// are counted after every step, and the answer of every scenario is in the one message.
    #[test]
    fn the_pills_of_a_ribbon_in_the_band_survive_every_kind_of_rebuild() {
        use azul_core::events::MouseButton;

        type Layout = extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom;
        let fresh = |layout: Layout| {
            let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
                active_tab: 0,
                bordered: false,
            })));
            let mut window = make_window_sized(&state, layout, BAND_W, BAND_H);
            window.regenerate_layout().expect("initial layout");
            window.regenerate_layout().expect("settle");
            (state, window)
        };
        let set_tab = |state: &Arc<RefCell<RefAny>>, idx: usize| {
            let mut g = state.borrow_mut();
            let r: &mut RefAny = &mut g;
            if let Some(mut s) = r.downcast_mut::<RibbonUiState>() {
                s.active_tab = idx;
            };
        };
        let pills = |window: &HeadlessWindow| rects_by_class(window, "__azul-native-ribbon-tab").len();

        let mut report: Vec<String> = Vec::new();
        let mut lost: Vec<String> = Vec::new();
        let mut note = |name: &str, steps: Vec<(&str, usize)>, window: &HeadlessWindow| {
            let counts = steps.iter().map(|(what, n)| format!("{what} {n}")).collect::<Vec<_>>().join(", ");
            report.push(format!("{name}: {counts}"));
            if steps.iter().any(|(_, n)| *n != 6) {
                lost.push(format!("{name}: {}", explain_rows(window)));
            }
        };

        for (name, layout) in [("band", ribbon_band_layout as Layout), ("row", ribbon_row_layout as Layout)] {
            // the click on another tab
            let (state, mut window) = fresh(layout);
            let (x, y) = tab_header_centre(&window, 1).expect("the second tab");
            let at_first = pills(&window);
            click_at(&mut window, x, y);
            let after_click = pills(&window);
            window.regenerate_layout().expect("relayout");
            let after_layout = pills(&window);
            assert_eq!(active_tab_of(&state), Some(1), "{name}: the click reached the tab");
            note(
                &format!("{name}: a click on tab 1"),
                vec![("first", at_first), ("after the click", after_click), ("after a layout", after_layout)],
                &window,
            );

            // the state changed, no input at all
            let (state, mut window) = fresh(layout);
            set_tab(&state, 1);
            window.regenerate_layout().expect("relayout");
            let after_change = pills(&window);
            window.regenerate_layout().expect("relayout again");
            note(
                &format!("{name}: the state changed to tab 1, no input"),
                vec![("after the change", after_change), ("after a layout", pills(&window))],
                &window,
            );

            // two changes in a row
            let (state, mut window) = fresh(layout);
            set_tab(&state, 1);
            window.regenerate_layout().expect("relayout");
            let one = pills(&window);
            set_tab(&state, 2);
            window.regenerate_layout().expect("relayout");
            note(
                &format!("{name}: the state changed to tab 1, then to tab 2"),
                vec![("after the first", one), ("after the second", pills(&window))],
                &window,
            );

            // the pointer over a tab, nothing pressed
            let (_state, mut window) = fresh(layout);
            let (x, y) = tab_header_centre(&window, 1).expect("the second tab");
            step(&mut window, HeadlessEvent::MouseMove { x, y });
            let over = pills(&window);
            window.regenerate_layout().expect("relayout");
            note(
                &format!("{name}: the pointer over tab 1"),
                vec![("over", over), ("after a layout", pills(&window))],
                &window,
            );

            // a tab pressed, not released
            let (_state, mut window) = fresh(layout);
            let (x, y) = tab_header_centre(&window, 1).expect("the second tab");
            step(&mut window, HeadlessEvent::MouseMove { x, y });
            step(&mut window, HeadlessEvent::MouseDown { button: MouseButton::Left });
            let pressed = pills(&window);
            window.regenerate_layout().expect("relayout");
            note(
                &format!("{name}: tab 1 pressed"),
                vec![("pressed", pressed), ("after a layout", pills(&window))],
                &window,
            );

            // the click on the tab that is shown already
            let (_state, mut window) = fresh(layout);
            let (x, y) = tab_header_centre(&window, 0).expect("the first tab");
            click_at(&mut window, x, y);
            let after = pills(&window);
            window.regenerate_layout().expect("relayout");
            note(
                &format!("{name}: a click on tab 0, shown already"),
                vec![("after the click", after), ("after a layout", pills(&window))],
                &window,
            );
        }
        assert!(lost.is_empty(), "pills were lost.\n{}\n\nEvery scenario:\n{}", lost.join("\n"), report.join("\n"));
    }

    /// A ribbon of twelve tabs of 80 px (`TabStyle::Pills`: the desktop's row of buttons) with an application button and a box
    /// at the end of its row, the tab shown from [`RibbonUiState::active_tab`]: in a window narrower than its tabs the row
    /// scrolls, and the selected tab brings itself into view.
    extern "C" fn ribbon_row_scroll_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
            props::{layout::LayoutMinWidth, property::CssProperty},
        };
        use azul_layout::widgets::{
            ribbon::{Ribbon, RibbonAppButton, RibbonTab, RibbonTabVec},
            tabs::TabStyle,
            themes::UiTheme,
        };

        let active = data
            .downcast_ref::<RibbonUiState>()
            .map(|s| s.active_tab)
            .unwrap_or(0);
        let tabs: Vec<RibbonTab> = (0..12)
            .map(|i| {
                RibbonTab::new(format!("Tab {i}").into()).with_style(CssPropertyWithConditionsVec::from_vec(vec![
                    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(80))),
                ]))
            })
            .collect();
        let ribbon = Ribbon::new(RibbonTabVec::from_vec(tabs))
            .with_active_tab(active)
            .with_app_button(RibbonAppButton::new("FILE".into()))
            .with_strip_end(Dom::create_div().with_css("width: 60px; height: 22px; flex-shrink: 0;"))
            .with_tab_style(TabStyle::Pills)
            .with_theme(UiTheme::Flora)
            .with_on_tab_click(
                data.clone(),
                on_ribbon_tab as azul_layout::widgets::ribbon::RibbonOnTabClickCallbackType,
            );
        Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(ribbon.dom_desktop())
    }

    /// The scroll offset (x) of the first node carrying `class`, from the scroll manager.
    fn scroll_x_of_class(window: &HeadlessWindow, class: &str) -> Option<f32> {
        use azul_core::dom::{DomId, IdOrClass};

        let lw = window.common.layout_window.as_ref()?;
        let dom = lw.layout_results.get(&DomId { inner: 0 })?;
        let node = dom
            .styled_dom
            .node_data
            .as_container()
            .internal
            .iter()
            .position(|data| {
                data.get_ids_and_classes()
                    .iter()
                    .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == class))
            })?;
        Some(
            lw.scroll_manager
                .get_current_offset(DomId { inner: 0 }, azul_core::dom::NodeId::new(node))
                .map_or(0.0, |p| p.x),
        )
    }

    /// The desktop ribbon's row of tabs, wider than its window, is brought to the selected tab by itself - when the window shows
    /// the ribbon with its last tab selected, and when the selection moves to the first - through the marker in the selected
    /// tab (`AfterMount`), as the touch strip's is.
    #[test]
    fn the_selected_tab_of_a_desktop_ribbons_row_comes_into_view() {
        const ROW: &str = "__azul-native-ribbon-tab-scroll";
        let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 11,
            bordered: false,
        })));
        let mut window = make_window_sized(&state, ribbon_row_scroll_layout, 480.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        // Time passes on the layout window's own clock until the row has moved (or ten seconds of frames have gone by).
        let run_until = |window: &mut HeadlessWindow, done: &dyn Fn(f32) -> bool| -> f32 {
            let mut x = scroll_x_of_class(window, ROW).unwrap_or(f32::NAN);
            for _ in 0..600 {
                if done(x) {
                    break;
                }
                let _ = azul_core::task::advance_test_clock_ms(16);
                let _ = window.process_timers_and_threads();
                if let Some(lw) = window.common.layout_window.as_mut() {
                    let _ = lw.tick_animations(1.0 / 60.0);
                }
                x = scroll_x_of_class(window, ROW).unwrap_or(f32::NAN);
            }
            x
        };
        let at_the_end = run_until(&mut window, &|x| x > 1.0);
        assert!(
            at_the_end > 1.0,
            "the row of twelve tabs of 80 px in a window of 480 px is scrolled to its last, selected tab: offset {at_the_end}"
        );

        // The selection moves to the first tab: the new marker mounts in it and the row comes back.
        {
            let mut g = state.borrow_mut();
            let r: &mut RefAny = &mut g;
            if let Some(mut s) = r.downcast_mut::<RibbonUiState>() {
                s.active_tab = 0;
            };
        }
        window.regenerate_layout().expect("relayout");
        window.regenerate_layout().expect("settle");
        let back = run_until(&mut window, &|x| x < 1.0);
        azul_core::task::reset_test_clock();
        assert!(back < 1.0, "the row is back at the first, selected tab: offset {back} (it was {at_the_end})");
    }

    /// Verifies that clicking a ribbon tab does not damage the document below: the damage of the frame
    /// the click itself produced (not of the relayout after it, which changes nothing and has none).
    #[test]
    fn ribbon_tab_click_does_not_damage_the_document_below() {
        let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 0,
            bordered: false,
        })));
        let mut window = make_window_sized(&state, ribbon_layout, RIBBON_W, RIBBON_H);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let band = ribbon_bottom(&window);
        assert!(
            band > 0.0 && band < RIBBON_H,
            "the ribbon must occupy a band at the top; measured bottom = {band}"
        );

        let Some((x, y)) = tab_header_centre(&window, 1) else {
            panic!("no ribbon tab headers in the layout");
        };
        let damage = click_at(&mut window, x, y);
        window.regenerate_layout().expect("post-click relayout");
        assert_eq!(active_tab_of(&state), Some(1), "the click missed the tab");

        match &damage {
            FrameDamage::Full => panic!(
                "a ribbon tab click reported FULL damage. Only the tab strip and the group band \
                 changed."
            ),
            FrameDamage::None => panic!(
                "a ribbon tab click reported NO damage, but the visible tab changed - the new \
                 frame would never reach the screen"
            ),
            FrameDamage::Rects(rects) => {
                let intruders: Vec<_> = rects
                    .iter()
                    .filter(|r| r.origin.y + r.size.height > band)
                    .collect();
                assert!(
                    intruders.is_empty(),
                    "a tab click damaged {} rect(s) reaching below the ribbon's own bottom edge \
                     (y = {band}), into the document area that did not change: {intruders:?}",
                    intruders.len()
                );
            }
        }
    }

    /// Verifies that two nodes with identical text do not share cached `StyleProperties` colors or
    /// `source_node_index` identities.
    extern "C" fn twin_label_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{basic::color::ColorU, property::CssProperty, style::text::StyleTextColor},
        };

        let label = |r: u8, g: u8, b: u8| {
            Dom::create_div()
                .with_css_props(
                    vec![CssPropertyWithConditions::simple(CssProperty::text_color(
                        StyleTextColor {
                            inner: ColorU { r, g, b, a: 255 },
                        },
                    ))]
                    .into(),
                )
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    "Label",
                ))
        };
        Dom::create_body()
            .with_child(label(255, 0, 0))
            .with_child(label(0, 0, 255))
    }

    #[test]
    fn two_nodes_with_the_same_text_keep_their_own_colour_and_identity() {
        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, twin_label_layout, 400.0, 300.0);
        window.regenerate_layout().expect("layout");

        let texts = dl_texts(&window);
        assert_eq!(texts.len(), 2, "one Text item per label: {texts:?}");

        let red = texts
            .iter()
            .filter(|t| t.contains("r: 255, g: 0, b: 0"))
            .count();
        let blue = texts
            .iter()
            .filter(|t| t.contains("r: 0, g: 0, b: 255"))
            .count();
        assert_eq!(
            (red, blue),
            (1, 1),
            "each label keeps its own colour; the shaping cache is keyed on layout_hash, which \
             excludes colour, so a shared entry would paint both in whichever colour shaped \
             first. items = {texts:?}"
        );

        let mut sources: Vec<&str> = texts
            .iter()
            .filter_map(|t| t.split("source_node_index: ").nth(1))
            .collect();
        sources.sort_unstable();
        sources.dedup();
        assert_eq!(
            sources.len(),
            2,
            "the two labels must report DIFFERENT source nodes - damage attributes rects by \
             source_node_index, so a shared one repaints the wrong node. items = {texts:?}"
        );
    }

    /// Border items of the display list, as debug strings.
    fn dl_borders(window: &HeadlessWindow) -> Vec<String> {
        let Some(lw) = window.common.layout_window.as_ref() else {
            return Vec::new();
        };
        let Some(r) = lw.layout_results.get(&azul_core::dom::DomId { inner: 0 }) else {
            return Vec::new();
        };
        r.display_list
            .items
            .iter()
            .filter_map(|i| match i {
                DisplayListItem::Border { .. } => Some(format!("{i:?}")),
                _ => None,
            })
            .collect()
    }

    /// Verifies that `RibbonTab::style` overrides reach only that tab's header.
    #[test]
    fn a_per_tab_style_reaches_that_tabs_header_and_no_other() {
        let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 0,
            bordered: true,
        })));
        let mut window = make_window_sized(&state, ribbon_layout, RIBBON_W, RIBBON_H);
        window.regenerate_layout().expect("layout");

        let borders = dl_borders(&window);
        for (name, needle) in [
            ("HOME red", "#ff0000ff"),
            ("INSERT green", "#00a000ff"),
            ("DESIGN blue", "#0000ffff"),
        ] {
            let n = borders.iter().filter(|b| b.contains(needle)).count();
            assert_eq!(
                n, 1,
                "expected exactly one border carrying the {name} tab colour, found {n}. Per-tab \
                 style is not reaching the header (or is reaching more than one)."
            );
        }
    }

    /// Verifies that switching tabs keeps unchanged tab headers aligned (retained taffy
    /// measurements do not shift labels after measure passes); runs with `bordered: true`.
    #[test]
    fn switching_tabs_does_not_shift_the_other_tabs_text() {
        let state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 0,
            bordered: true,
        })));
        let mut window = make_window_sized(&state, ribbon_layout, RIBBON_W, RIBBON_H);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let Some((x, y)) = tab_header_centre(&window, 1) else {
            panic!("no ribbon tab headers");
        };
        click_at(&mut window, x, y);
        window.regenerate_layout().expect("post-click relayout");
        settle_transitions(&mut window);

        let fresh_state = Arc::new(RefCell::new(RefAny::new(RibbonUiState {
            active_tab: 1,
            bordered: true,
        })));
        let mut fresh = make_window_sized(&fresh_state, ribbon_layout, RIBBON_W, RIBBON_H);
        fresh.regenerate_layout().expect("fresh layout");
        step(&mut fresh, HeadlessEvent::MouseMove { x, y });
        fresh
            .regenerate_layout()
            .expect("fresh layout under the cursor");

        assert_eq!(
            dl_texts(&window),
            dl_texts(&fresh),
            "a tab switch must leave the untouched tabs where a fresh render puts them"
        );
    }

    fn step(window: &mut HeadlessWindow, event: HeadlessEvent) -> FrameDamage {
        use azul_core::{
            events::{MouseButton, ProcessEventResult},
            window::CursorPosition,
        };

        use crate::desktop::shell2::common::event::PlatformWindow;

        window.snapshot_window_state_baseline("headless.test.step");
        let mut tier = ProcessEventResult::DoNothing;
        match event {
            HeadlessEvent::MouseMove { x, y } => {
                let pos = LogicalPosition { x, y };
                window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(pos);
                // Mirror run()'s MouseMove arm: let a held scrollbar thumb consume pointer motion.
                let thumb_drag = PlatformWindow::route_pointer_move(
                    window,
                    pos,
                    "headless.test.step.scrollbar_drag",
                );
                if let Some(r) = thumb_drag {
                    tier = tier.max_self(r);
                } else {
                    window.update_hit_test_at(pos);
                    record_headless_input(window, false, false);
                    tier = tier.max_self(window.process_window_events(0));
                }
            }
            HeadlessEvent::MouseDown { button } => {
                // Mirror run()'s MouseDown arm: route pointer press through scrollbars first, then
                // content.
                let press_at = window
                    .common
                    .current_window_state()
                    .mouse_state
                    .cursor_position
                    .get_position();
                let routed = match press_at {
                    Some(p) => PlatformWindow::route_pointer_press(
                        window,
                        p,
                        button,
                        "headless.test.step.scrollbar_click",
                    ),
                    None => None,
                };
                if let Some(r) = routed {
                    tier = tier.max_self(r);
                } else {
                    match button {
                        MouseButton::Left => window.common.mouse_state_mut().left_down = true,
                        MouseButton::Right => window.common.mouse_state_mut().right_down = true,
                        MouseButton::Middle => window.common.mouse_state_mut().middle_down = true,
                        _ => {}
                    }
                    record_headless_input(window, true, false);
                    tier = tier.max_self(window.process_window_events(0));
                }
            }
            HeadlessEvent::MouseUp { button } => {
                // Mirror run()'s MouseUp arm: release any held thumb; the event pass still runs.
                let release_at = window
                    .common
                    .current_window_state()
                    .mouse_state
                    .cursor_position
                    .get_position();
                let ended_scrollbar_drag = release_at.is_some_and(|p| {
                    PlatformWindow::end_scrollbar_drag(
                        &mut *window,
                        p,
                        button,
                        "headless.test.step.scrollbar_drag_end",
                    )
                    .is_some()
                });
                if ended_scrollbar_drag {
                    tier = tier.max_self(ProcessEventResult::ShouldIncrementalRelayout);
                }
                match button {
                    MouseButton::Left => window.common.mouse_state_mut().left_down = false,
                    MouseButton::Right => window.common.mouse_state_mut().right_down = false,
                    MouseButton::Middle => window.common.mouse_state_mut().middle_down = false,
                    _ => {}
                }
                record_headless_input(window, false, true);
                tier = tier.max_self(window.process_window_events(0));
            }
            HeadlessEvent::KeyDown { virtual_keycode } => {
                window.common.keyboard_state_mut().current_virtual_keycode =
                    azul_core::window::OptionVirtualKeyCode::Some(virtual_keycode);
                window
                    .common
                    .keyboard_state_mut()
                    .pressed_virtual_keycodes
                    .insert_hm_item(virtual_keycode);
                tier = tier.max_self(window.process_window_events(0));
            }
            HeadlessEvent::KeyUp { virtual_keycode } => {
                window.common.keyboard_state_mut().current_virtual_keycode =
                    azul_core::window::OptionVirtualKeyCode::None;
                window
                    .common
                    .keyboard_state_mut()
                    .pressed_virtual_keycodes
                    .remove_hm_item(&virtual_keycode);
                tier = tier.max_self(window.process_window_events(0));
            }
            // Mirror run()'s TextInput and Scroll arms through the shared text and momentum-scroll
            // pipelines.
            HeadlessEvent::TextInput { text } => {
                tier = tier.max_self(window.apply_text_input_event(&text));
            }
            HeadlessEvent::Scroll { delta_x, delta_y } => {
                tier = tier.max_self(window.apply_wheel_scroll_event(delta_x, delta_y));
            }
            _ => {}
        }
        if tier > ProcessEventResult::DoNothing {
            window.service_frame(tier);
            window.cpu_backend.last_frame_damage.clone()
        } else {
            FrameDamage::None
        }
    }

    /// `body > div[contenteditable] > "abc"`.
    extern "C" fn harness_layout_editable(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body().with_child(
            Dom::create_div()
                .with_contenteditable(true)
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("abc")),
        )
    }

    /// Verifies that `step()` dispatches `HeadlessEvent::TextInput` through the shared
    /// `CreateTextInput` pipeline.
    #[test]
    fn a_stepped_text_input_types_into_the_focused_field() {
        use azul_core::{
            dom::{DomId, DomNodeId, NodeId},
            selection::{CursorAffinity, GraphemeClusterId, TextCursor},
            styled_dom::NodeHierarchyItemId,
        };

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_with(&state, harness_layout_editable);
        window.regenerate_layout().expect("initial layout");
        let dom = DomId { inner: 0 };
        let field = NodeId::new(1);
        {
            let lw = window
                .common
                .layout_window
                .as_mut()
                .expect("the window has a layout");
            lw.focus_manager.set_focused_node(Some(DomNodeId {
                dom,
                node: NodeHierarchyItemId::from_crate_internal(Some(field)),
            }));
            assert!(
                lw.start_editing_at(
                    TextCursor {
                        cluster_id: GraphemeClusterId {
                            source_run: 0,
                            start_byte_in_run: 0,
                        },
                        affinity: CursorAffinity::Leading,
                    },
                    dom,
                    field,
                ),
                "premise: a session opens in the field"
            );
        }

        step(
            &mut window,
            HeadlessEvent::TextInput {
                text: "x".to_string(),
            },
        );

        let text = window.common.layout_window.as_ref().map(|lw| {
            let content = lw.get_text_before_textinput(dom, field);
            lw.extract_text_from_inline_content(&content)
        });
        assert!(
            text.as_deref()
                .is_some_and(|t| t.len() == 4 && t.contains('x')),
            "the keystroke is typed into \"abc\": {text:?}"
        );
    }

    /// [`notes_editor_layout`]'s app: the editor state the change callback keeps.
    struct NotesEditor {
        editor: azul_layout::widgets::rich_text_editor::RichTextEditorState,
    }

    extern "C" fn keep_editor_state(
        mut data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
        state: azul_layout::widgets::rich_text_editor::RichTextEditorState,
    ) -> azul_core::callbacks::Update {
        if let Some(mut app) = data.downcast_mut::<NotesEditor>() {
            app.editor = state;
        }
        azul_core::callbacks::Update::RefreshDom
    }

    /// `body > RichTextEditor` over the app's editor state - AzNotes' note body.
    extern "C" fn notes_editor_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_layout::widgets::rich_text_editor::{
            RichTextEditor, RichTextEditorOnChangeCallbackType,
        };
        let state = data
            .downcast_ref::<NotesEditor>()
            .map(|app| app.editor.clone())
            .expect("the app's state");
        Dom::create_body().with_child(
            RichTextEditor::create(state)
                .with_on_change(data.clone(), keep_editor_state as RichTextEditorOnChangeCallbackType)
                .dom(),
        )
    }

    /// Verifies that pressing Enter on an empty list item converts it into a paragraph and
    /// preserves the caret there so subsequent typing lands in the new paragraph.
    #[test]
    fn typing_after_enter_on_an_empty_list_item_lands_in_the_new_paragraph() {
        use azul_core::{
            dom::{DomId, DomNodeId, NodeId},
            selection::{CursorAffinity, GraphemeClusterId, TextCursor},
            styled_dom::NodeHierarchyItemId,
        };
        use azul_layout::widgets::rich_text::{RichBlock, RichBlockKind, RichTextDoc};

        let doc = RichTextDoc::from_blocks(vec![
            RichBlock::text(RichBlockKind::Bullet(0), "milk"),
            RichBlock::text(RichBlockKind::Bullet(0), "eggs"),
            RichBlock::text(RichBlockKind::Bullet(0), ""),
        ]);
        let editor = azul_layout::widgets::rich_text_editor::RichTextEditorState::create(doc);
        let host_id = editor.host_id.as_str().to_string();
        let state = Arc::new(RefCell::new(RefAny::new(NotesEditor { editor })));
        let mut window = make_window_with(&state, notes_editor_layout);
        window.regenerate_layout().expect("the editor's first layout");
        let _ = window.common.take_regeneration();

        let dom = DomId::ROOT_ID;
        {
            let lw = window.common.layout_window.as_mut().expect("a layout window");
            let styled = &lw.layout_results[&dom].styled_dom;
            let host = styled
                .node_data
                .as_container()
                .internal
                .iter()
                .position(|n| n.has_id(&host_id))
                .map(NodeId::new)
                .expect("premise: the editing host");
            let hierarchy = styled.node_hierarchy.as_container();
            let mut block = hierarchy.get(host).and_then(|h| h.first_child_id(host));
            for _ in 0..2 {
                block = block.and_then(|b| hierarchy.get(b).and_then(|h| h.next_sibling_id()));
            }
            let empty_item = block.expect("premise: the third block");
            lw.focus_manager.set_focused_node(Some(DomNodeId {
                dom,
                node: NodeHierarchyItemId::from_crate_internal(Some(host)),
            }));
            assert!(
                lw.start_editing_at(
                    TextCursor {
                        cluster_id: GraphemeClusterId {
                            source_run: 0,
                            start_byte_in_run: 0,
                        },
                        affinity: CursorAffinity::Leading,
                    },
                    dom,
                    empty_item,
                ),
                "premise: a caret in the empty item"
            );
        }

        step(&mut window, HeadlessEvent::KeyDown { virtual_keycode: VirtualKeyCode::Return });
        step(&mut window, HeadlessEvent::KeyUp { virtual_keycode: VirtualKeyCode::Return });
        if window.common.take_regeneration() {
            window.regenerate_layout().expect("the rebuild");
        }
        let kinds = state
            .borrow_mut()
            .downcast_ref::<NotesEditor>()
            .map(|app| {
                app.editor
                    .doc
                    .blocks
                    .as_ref()
                    .iter()
                    .map(|b| b.kind.clone())
                    .collect::<Vec<_>>()
            })
            .expect("the app's state");
        assert_eq!(
            kinds.last(),
            Some(&RichBlockKind::Paragraph),
            "premise: Enter left the list: {kinds:?}"
        );

        let caret = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.document_caret())
            .expect("a caret after the rebuild");
        step(&mut window, HeadlessEvent::TextInput { text: "x".to_string() });
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let paragraph = caret.node.node.into_crate_internal().expect("the caret's block");
        let text = lw.extract_text_from_inline_content(&lw.get_text_before_textinput(dom, paragraph));
        assert_eq!(
            text, "x",
            "the keystroke typed after leaving the list is in the new paragraph"
        );
    }

    /// Verifies that `step()` queues wheel `HeadlessEvent::Scroll` deltas onto the hit-tested
    /// scroll node and runs the momentum timer.
    #[test]
    fn a_stepped_wheel_scrolls_the_box_under_the_pointer() {
        use azul_core::{dom::DomId, task::SCROLL_MOMENTUM_TIMER_ID};

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 20 })));
        let mut window = make_window_with(&state, harness_layout_scroll);
        window.regenerate_layout().expect("initial layout");
        let node = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.layout_cache.scroll_id_to_node_id.values().next().copied())
            .expect("premise: the 200x100 box is a scroll frame");

        // Over the box (body margin 8px), then a wheel notch towards the user.
        step(&mut window, HeadlessEvent::MouseMove { x: 50.0, y: 50.0 });
        step(
            &mut window,
            HeadlessEvent::Scroll {
                delta_x: 0.0,
                delta_y: -120.0,
            },
        );
        assert!(
            window
                .common
                .layout_window
                .as_ref()
                .is_some_and(|lw| lw.timers.contains_key(&SCROLL_MOMENTUM_TIMER_ID)),
            "the wheel arms the momentum timer that applies it"
        );

        let offset = |w: &HeadlessWindow| {
            w.common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.scroll_manager.get_current_offset(dom_id(), node))
                .map_or(0.0, |p| p.y)
        };
        fn dom_id() -> DomId {
            DomId { inner: 0 }
        }
        let mut moved = offset(&window) != 0.0;
        for _ in 0..60 {
            if moved {
                break;
            }
            let _ = azul_core::task::advance_test_clock_ms(16);
            let _ = window.process_timers_and_threads();
            moved = offset(&window) != 0.0;
        }
        azul_core::task::reset_test_clock();
        assert!(moved, "the wheel scrolls the box under the pointer");
    }

    #[test]
    fn damage_mouse_move_no_change_is_clean() {
        let state = Arc::new(RefCell::new(RefAny::new(GridState {
            boxes: vec![(200.0, 100.0)],
            highlight: None,
        })));
        let mut window = make_window_with(&state, harness_layout_grid);
        window.regenerate_layout().expect("initial layout");

        // Move the mouse over a static colored box (no :hover rule, no callback).
        let d1 = step(&mut window, HeadlessEvent::MouseMove { x: 50.0, y: 50.0 });
        let d2 = step(&mut window, HeadlessEvent::MouseMove { x: 90.0, y: 70.0 });
        println!("[harness] mouse moves: d1={:?} d2={:?}", d1, d2);

        // Moving the mouse over static content with no hover styles or callbacks must not trigger a
        // repaint.
        assert_eq!(
            d1,
            FrameDamage::None,
            "mouse move over static content produced damage {:?}",
            d1
        );
        assert_eq!(
            d2,
            FrameDamage::None,
            "second mouse move over static content produced damage {:?}",
            d2
        );
    }

    #[test]
    fn damage_single_paint_in_large_grid_is_local() {
        let n = 30usize;
        let boxes: Vec<(f32, f32)> = (0..n).map(|_| (100.0, 20.0)).collect();
        let state = Arc::new(RefCell::new(RefAny::new(GridState {
            boxes,
            highlight: None,
        })));
        let mut window = make_window_with(&state, harness_layout_grid);
        window.regenerate_layout().expect("initial layout");

        // Recolor one visible box (index 7 at y 140..160 in the 300px viewport; box 15 at y=300 is
        // clipped out of frame).
        set_highlight(&state, Some(7));
        window.regenerate_layout().expect("highlight one box");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!(
            "[harness] single paint in {}-box grid: damage={:?}",
            n, damage
        );

        // Recoloring one box must damage roughly one box (100x20 = 2000 px^2), not the whole 600px
        // grid or window.
        let window_area = 400.0 * 300.0;
        match damage_area(&damage) {
            Some(a) if a > 0.0 => assert!(
                a < window_area * 0.2,
                "single-box recolor in a {}-box grid damaged area {} — should be ~one box (~2000 \
                 px²), not the whole grid/window. Damage is not incremental at scale. damage={:?}",
                n,
                a,
                damage
            ),
            other => panic!(
                "single-box recolor should produce small local damage, got area={:?} damage={:?}",
                other, damage
            ),
        }
    }

    // Scroll performance tests

    #[derive(Debug, Clone)]
    struct ScrollTestState {
        n_items: usize,
    }

    /// A 200x100 `overflow:scroll` container holding `n_items` 30px-tall rows
    /// (so n_items > ~3 overflows and makes it scrollable).
    extern "C" fn harness_layout_scroll(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::{
                    dimensions::{LayoutHeight, LayoutWidth},
                    overflow::LayoutOverflow,
                },
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let n = data
            .downcast_ref::<ScrollTestState>()
            .map(|s| s.n_items)
            .unwrap_or(0);
        let mut container = Dom::create_div().with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(200.0))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(100.0))),
                CssPropertyWithConditions::simple(CssProperty::overflow_y(LayoutOverflow::Scroll)),
            ]
            .into(),
        );
        for i in 0..n {
            let color = if i % 2 == 0 {
                ColorU {
                    r: 200,
                    g: 60,
                    b: 60,
                    a: 255,
                }
            } else {
                ColorU {
                    r: 60,
                    g: 60,
                    b: 200,
                    a: 255,
                }
            };
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(color)].into();
            container = container.with_child(
                Dom::create_div().with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(
                            180.0,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                            30.0,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                ),
            );
        }
        Dom::create_body().with_child(container)
    }

    /// A 200x100 container scrollable on both axes holding 400px-wide, 30px-tall alternating-color
    /// rows.
    extern "C" fn harness_layout_scroll_2d(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::{
                    dimensions::{LayoutHeight, LayoutWidth},
                    overflow::LayoutOverflow,
                },
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let n = data
            .downcast_ref::<ScrollTestState>()
            .map(|s| s.n_items)
            .unwrap_or(0);
        let mut container = Dom::create_div().with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(200.0))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(100.0))),
                CssPropertyWithConditions::simple(CssProperty::overflow_x(LayoutOverflow::Scroll)),
                CssPropertyWithConditions::simple(CssProperty::overflow_y(LayoutOverflow::Scroll)),
            ]
            .into(),
        );
        for i in 0..n {
            let color = if i % 2 == 0 {
                ColorU {
                    r: 200,
                    g: 60,
                    b: 60,
                    a: 255,
                }
            } else {
                ColorU {
                    r: 60,
                    g: 60,
                    b: 200,
                    a: 255,
                }
            };
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(color)].into();
            container = container.with_child(
                Dom::create_div().with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(
                            400.0,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                            30.0,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                ),
            );
        }
        Dom::create_body().with_child(container)
    }

    /// Grid harness variant with an opaque dark body background spanning the window to intersect
    /// disjoint damage rects.
    extern "C" fn harness_layout_grid_on_bg(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let (boxes, highlight) = data
            .downcast_ref::<GridState>()
            .map(|s| (s.boxes.clone(), s.highlight))
            .unwrap_or_default();
        let body_bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(ColorU {
            r: 40,
            g: 40,
            b: 40,
            a: 255,
        })]
        .into();
        let mut body = Dom::create_body().with_css_props(
            vec![CssPropertyWithConditions::simple(
                CssProperty::background_content(body_bg),
            )]
            .into(),
        );
        for (i, (w, h)) in boxes.iter().enumerate() {
            let color = if Some(i) == highlight {
                ColorU {
                    r: 30,
                    g: 220,
                    b: 30,
                    a: 255,
                }
            } else if i % 2 == 0 {
                ColorU {
                    r: 220,
                    g: 30,
                    b: 30,
                    a: 255,
                }
            } else {
                ColorU {
                    r: 30,
                    g: 30,
                    b: 220,
                    a: 255,
                }
            };
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(color)].into();
            body = body.with_child(
                Dom::create_div().with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(*w))),
                        CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                            *h,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                ),
            );
        }
        body
    }

    /// Verifies that two disjoint damage rects over a full-window background perform per-rect
    /// passes instead of repainting the union and erasing content between them.
    #[test]
    #[cfg(feature = "cpurender")]
    fn damage_disjoint_rects_do_not_erase_content_between() {
        let state = Arc::new(RefCell::new(RefAny::new(GridState {
            boxes: vec![(100.0, 20.0); 5],
            highlight: Some(0),
        })));
        let mut window = make_window_with(&state, harness_layout_grid_on_bg);
        window.regenerate_layout().expect("initial layout");

        // Box centers: body content starts at (8, 8); box i spans y 8+i*20.
        let box2_px = (58u32, 58u32); // center of box 2 (unchanged, red)
        let before = sample_px(&window, box2_px.0, box2_px.1).expect("sample before");
        assert_eq!(
            before,
            [220, 30, 30, 255],
            "box2 should start red (harness sanity)"
        );

        // Flip the highlight from box0 to box4: box0 green→red AND box4
        // blue→green — two changed items at opposite ends, disjoint rects.
        set_highlight(&state, Some(4));
        window.regenerate_layout().expect("incremental relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] disjoint-change damage = {:?}", damage);

        let after = sample_px(&window, box2_px.0, box2_px.1).expect("sample after");
        assert_eq!(
            after,
            [220, 30, 30, 255],
            "box2 (unchanged, BETWEEN the two damage rects) was overwritten — an item \
             intersecting several disjoint damage rects must not repaint across their union (it \
             erases skipped neighbours); damage={:?}",
            damage
        );
        // And the actually-changed boxes must have their new colors.
        let box0 = sample_px(&window, 58, 18).expect("box0");
        let box4 = sample_px(&window, 58, 98).expect("box4");
        assert_eq!(box0, [220, 30, 30, 255], "box0 should now be red");
        assert_eq!(box4, [30, 220, 30, 255], "box4 should now be green");
    }

    /// Scroll harness variant with a state-driven row color to test updates inside an
    /// already-scrolled frame.
    #[derive(Debug, Clone)]
    struct ScrollHighlightState {
        n_items: usize,
        highlight: Option<usize>,
    }

    extern "C" fn harness_layout_scroll_highlight(
        mut data: RefAny,
        _info: LayoutCallbackInfo,
    ) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::{
                    dimensions::{LayoutHeight, LayoutWidth},
                    overflow::LayoutOverflow,
                },
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let (n, highlight) = data
            .downcast_ref::<ScrollHighlightState>()
            .map(|s| (s.n_items, s.highlight))
            .unwrap_or((0, None));
        let mut container = Dom::create_div().with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(200.0))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(100.0))),
                CssPropertyWithConditions::simple(CssProperty::overflow_y(LayoutOverflow::Scroll)),
            ]
            .into(),
        );
        for i in 0..n {
            let color = if Some(i) == highlight {
                ColorU {
                    r: 30,
                    g: 220,
                    b: 30,
                    a: 255,
                }
            } else if i % 2 == 0 {
                ColorU {
                    r: 200,
                    g: 60,
                    b: 60,
                    a: 255,
                }
            } else {
                ColorU {
                    r: 60,
                    g: 60,
                    b: 200,
                    a: 255,
                }
            };
            let bg: StyleBackgroundContentVec = vec![StyleBackgroundContent::Color(color)].into();
            container = container.with_child(
                Dom::create_div().with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(
                            180.0,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                            30.0,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                ),
            );
        }
        Dom::create_body().with_child(container)
    }

    fn set_scroll_highlight(state: &Arc<RefCell<RefAny>>, highlight: Option<usize>) {
        let mut g = state.borrow_mut();
        let r: &mut RefAny = &mut g;
        let mut opt = r.downcast_mut::<ScrollHighlightState>();
        if let Some(s) = opt.as_mut() {
            s.highlight = highlight;
        }
    }

    /// Scroll the (single) scroll frame of `window` to vertical offset `dy`.
    #[cfg(feature = "cpurender")]
    fn scroll_frame_to(window: &mut HeadlessWindow, dy: f32) {
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let node_id = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.layout_cache
                    .scroll_id_to_node_id
                    .values()
                    .next()
                    .copied()
            })
            .expect("no scroll frame registered");
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(0.0, dy),
                size: LogicalSize::new(200.0, 600.0),
            },
        };
        window
            .common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node_id, sp);
    }

    /// Verifies that changing a row color inside a scrolled frame emits viewport-space damage
    /// rather than content-space damage.
    #[test]
    #[cfg(feature = "cpurender")]
    fn damage_change_inside_scrolled_frame_repaints_at_viewport_position() {
        let state = Arc::new(RefCell::new(RefAny::new(ScrollHighlightState {
            n_items: 20,
            highlight: None,
        })));
        let mut window = make_window_with(&state, harness_layout_scroll_highlight);
        window.regenerate_layout().expect("initial layout");

        // Scroll down 30px and render (row 1's content span y 30..60 is now
        // on screen at viewport y 8..38; parent content starts at y=8).
        scroll_frame_to(&mut window, 30.0);
        window.regenerate_layout().expect("scroll relayout");
        println!(
            "[harness] post-scroll damage = {:?} px(50,20)={:?} px(50,75)={:?}",
            window.cpu_backend.last_frame_damage,
            sample_px(&window, 50, 20),
            sample_px(&window, 50, 75),
        );

        let probe = (50u32, 20u32); // inside row 1's on-screen span (content y=42)
        let before = sample_px(&window, probe.0, probe.1).expect("sample before");
        assert_eq!(before, [60, 60, 200, 255], "row1 starts blue (sanity)");

        // Change row 1 to green while scrolled.
        set_scroll_highlight(&state, Some(1));
        window.regenerate_layout().expect("highlight relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] scrolled-change damage = {:?}", damage);

        let after = sample_px(&window, probe.0, probe.1).expect("sample after");
        assert_eq!(
            after,
            [30, 220, 30, 255],
            "row 1 changed color while the frame was scrolled but its ON-SCREEN pixels did not \
             update — the damage diff must project item bounds through the scroll offset \
             (content-space damage repaints the wrong band); damage={:?}",
            damage
        );
    }

    // Scrolled VirtualView in-place re-renders must translate child display-list damage
    // (compute_virtual_view_damage) into viewport coordinates.

    #[cfg(feature = "cpurender")]
    const SWATCH_RED: [u8; 4] = [220, 30, 30, 255];
    #[cfg(feature = "cpurender")]
    const SWATCH_GREEN: [u8; 4] = [30, 220, 30, 255];
    #[cfg(feature = "cpurender")]
    const SWATCH_BLUE: [u8; 4] = [30, 30, 220, 255];
    #[cfg(feature = "cpurender")]
    const SWATCH_YELLOW: [u8; 4] = [220, 220, 30, 255];

    /// Single-color swatch view payload updated in place like a video frame.
    #[cfg(feature = "cpurender")]
    struct VvSwatch {
        rgba: [u8; 4],
    }

    /// The app state: the swatch's `RefAny`, the same one across builds.
    #[cfg(feature = "cpurender")]
    struct ScrolledSwatchPage {
        swatch: RefAny,
    }

    /// The app state of the video twin: the decoded frames, as the `RefAny`
    /// that `VideoWidget::with_frames` replays.
    #[cfg(feature = "cpurender")]
    struct ScrolledVideoPage {
        frames: RefAny,
    }

    /// Fills the view with the swatch's color.
    #[cfg(feature = "cpurender")]
    extern "C" fn swatch_view_render(
        data: RefAny,
        info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        use azul_core::geom::{LogicalPosition, LogicalRect};
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let mut data = data;
        let [r, g, b, a] = data
            .downcast_ref::<VvSwatch>()
            .map_or([0, 0, 0, 255], |s| s.rgba);
        let size = info.get_bounds().get_logical_size();
        let rect = LogicalRect::new(LogicalPosition::zero(), size);
        let bg: StyleBackgroundContentVec =
            vec![StyleBackgroundContent::Color(ColorU { r, g, b, a })].into();
        azul_core::callbacks::VirtualViewReturn {
            dom: azul_core::dom::OptionDom::Some(
                Dom::create_div().with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(
                            size.width,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                            size.height,
                        ))),
                        CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                    ]
                    .into(),
                ),
            ),
            materialized: rect,
            virtual_rect: rect,
        }
    }

    /// Builds a 200x100 scroll container over a 600px column placing `view` at content y 308..368
    /// (viewport y 8..68 when scrolled by 300px).
    #[cfg(feature = "cpurender")]
    fn scrolled_page_around(view: Dom) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                layout::{
                    dimensions::{LayoutHeight, LayoutWidth},
                    overflow::LayoutOverflow,
                },
                property::CssProperty,
            },
        };

        fn sized(width: f32, height: f32) -> Vec<CssPropertyWithConditions> {
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(width))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(height))),
            ]
        }
        let mut scroller = sized(200.0, 100.0);
        scroller.push(CssPropertyWithConditions::simple(CssProperty::overflow_y(
            LayoutOverflow::Scroll,
        )));
        Dom::create_body().with_child(
            Dom::create_div()
                .with_css_props(scroller.into())
                .with_child(Dom::create_div().with_css_props(sized(180.0, 300.0).into()))
                .with_child(view.with_css_props(sized(180.0, 60.0).into()))
                .with_child(Dom::create_div().with_css_props(sized(180.0, 240.0).into())),
        )
    }

    #[cfg(feature = "cpurender")]
    extern "C" fn scrolled_swatch_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let swatch = data
            .downcast_ref::<ScrolledSwatchPage>()
            .map(|page| page.swatch.clone())
            .expect("page state");
        scrolled_page_around(Dom::create_virtual_view(
            swatch,
            azul_core::callbacks::VirtualViewCallback::create(swatch_view_render),
        ))
    }

    #[cfg(feature = "cpurender")]
    extern "C" fn scrolled_video_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::video::{VideoConfig, VideoSource};
        use azul_layout::widgets::video::VideoWidget;

        let frames = data
            .downcast_ref::<ScrolledVideoPage>()
            .map(|page| page.frames.clone())
            .expect("page state");
        scrolled_page_around(
            VideoWidget::create(VideoConfig::new(VideoSource::Bytes(
                Vec::<u8>::new().into(),
            )))
            .with_frames(frames)
            .dom(),
        )
    }

    /// Updates the swatch's color in place (mutating dataset without changing the DOM).
    #[cfg(feature = "cpurender")]
    fn set_swatch(swatch: &RefAny, rgba: [u8; 4]) {
        let mut handle = swatch.clone();
        if let Some(mut s) = handle.downcast_mut::<VvSwatch>() {
            s.rgba = rgba;
        };
    }

    /// Creates a solid 4x4 video frame of one color.
    #[cfg(feature = "cpurender")]
    fn solid_video_frame(rgba: [u8; 4]) -> azul_core::video::VideoFrame {
        let mut bytes: Vec<u8> = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            bytes.extend_from_slice(&rgba);
        }
        azul_core::video::VideoFrame::new(4, 4, bytes.into())
    }

    /// Matches a painted pixel to its index in `palette`, allowing for image-scaler rounding.
    #[cfg(feature = "cpurender")]
    fn palette_index(px: [u8; 4], palette: &[[u8; 4]]) -> Option<usize> {
        palette
            .iter()
            .position(|c| c.iter().zip(px.iter()).all(|(a, b)| a.abs_diff(*b) <= 12))
    }

    /// Scrolls the outermost scroll frame (lowest node ID) of `window` to vertical offset `dy`.
    #[cfg(feature = "cpurender")]
    fn scroll_outermost_frame_to(window: &mut HeadlessWindow, dy: f32) {
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let node_id = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.layout_cache.scroll_id_to_node_id.values().copied().min())
            .expect("no scroll frame registered");
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(0.0, dy),
                size: LogicalSize::new(200.0, 600.0),
            },
        };
        window
            .common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node_id, sp);
    }

    /// Paint one frame from the layout as it stands - what a desktop
    /// backend's frame path does after it drained the queued view re-renders:
    /// no relayout, no rebuild, only `render_frame` and its damage.
    #[cfg(feature = "cpurender")]
    fn paint_frame(window: &mut HeadlessWindow) {
        let (width, height, dpi) = {
            let ws = window.common.current_window_state();
            (
                ws.size.dimensions.width,
                ws.size.dimensions.height,
                ws.size.dpi as f32 / 96.0,
            )
        };
        if let Some(lw) = window.common.layout_window.as_ref() {
            let _painted = window.cpu_backend.render_frame(
                lw,
                &window.common.renderer_resources,
                width,
                height,
                dpi,
            );
        }
    }

    // GPU value cache updates written to nodes inside a VirtualView child DOM must be read by
    // subsequent CPU frames.

    /// The view's child: a red picture that carries an identity transform at build time and a
    /// blue veil at opacity 0.8.
    #[cfg(feature = "cpurender")]
    extern "C" fn zoom_view_render(
        _data: RefAny,
        info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        use azul_core::geom::{LogicalPosition, LogicalRect};
        let page = Dom::create_div()
            .with_child(Dom::create_div().with_class("picture".into()).with_css(
                "position: absolute; left: 40px; top: 30px; width: 40px; height: 30px; \
                 background: #ff0000; transform: translate(0px, 0px) scale(1);",
            ))
            .with_child(Dom::create_div().with_class("veil".into()).with_css(
                "position: absolute; left: 220px; top: 120px; width: 50px; height: 50px; \
                 background: #0000ff; opacity: 0.8;",
            ));
        let rect = LogicalRect::new(LogicalPosition::zero(), info.get_bounds().get_logical_size());
        azul_core::callbacks::VirtualViewReturn::with_dom(page, rect, rect)
    }

    /// The window: the view at (50, 40), 300 x 200.
    #[cfg(feature = "cpurender")]
    extern "C" fn zoom_page_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body().with_css("margin: 0px;").with_child(
            Dom::create_virtual_view(
                RefAny::new(()),
                azul_core::callbacks::VirtualViewCallback::create(zoom_view_render),
            )
            .with_css("position: absolute; left: 50px; top: 40px; width: 300px; height: 200px;"),
        )
    }

    /// The page laid out and painted once, the view's DOM with its picture and veil.
    #[cfg(feature = "cpurender")]
    fn zoom_window() -> (
        HeadlessWindow,
        azul_core::dom::DomId,
        azul_core::dom::NodeId,
        azul_core::dom::NodeId,
    ) {
        use azul_core::dom::NodeId;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, zoom_page_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        window.common.drain_virtual_view_updates();
        let _ = window.common.take_regeneration();
        paint_frame(&mut window);
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let child = *lw
            .layout_results
            .keys()
            .find(|dom| dom.inner != 0)
            .expect("the view's DOM");
        let nodes = lw.layout_results[&child].styled_dom.node_data.as_container();
        let with_class = |class: &str| -> NodeId {
            (0..nodes.len())
                .map(NodeId::new)
                .find(|n| nodes[*n].has_class(class))
                .unwrap_or_else(|| panic!("a node of class {class}"))
        };
        let (picture, veil) = (with_class("picture"), with_class("veil"));
        (window, child, picture, veil)
    }

    /// What `CallbackInfo::set_css_property` does, and the frame the shell makes for its result.
    #[cfg(feature = "cpurender")]
    fn write_in_view(
        window: &mut HeadlessWindow,
        child: azul_core::dom::DomId,
        node: azul_core::dom::NodeId,
        prop: azul_css::props::property::CssProperty,
    ) {
        use azul_layout::callbacks::CallbackChange;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let result = window.apply_user_change(&CallbackChange::ChangeNodeCssProperties {
            dom_id: child,
            node_id: node,
            properties: vec![prop].into(),
        });
        window.service_frame(result);
    }

    /// `translate(tx, ty) scale(s)`: the editor's zoom.
    #[cfg(feature = "cpurender")]
    fn zoom_css(tx: f32, ty: f32, s: f32) -> azul_css::props::property::CssProperty {
        use azul_css::props::{
            basic::{FloatValue, PixelValue},
            style::{StyleTransform, StyleTransformScale2D, StyleTransformTranslate2D},
        };
        azul_css::props::property::CssProperty::transform(
            vec![
                StyleTransform::Translate(StyleTransformTranslate2D {
                    x: PixelValue::px(tx),
                    y: PixelValue::px(ty),
                }),
                StyleTransform::Scale(StyleTransformScale2D {
                    x: FloatValue::new(s),
                    y: FloatValue::new(s),
                }),
            ]
            .into(),
        )
    }

    /// The inclusive pixel box of the red pixels of the window's last frame.
    #[cfg(feature = "cpurender")]
    fn red_box_of(window: &HeadlessWindow) -> Option<(u32, u32, u32, u32)> {
        let frame = window.cpu_backend.last_frame.as_ref()?;
        let mut found: Option<(u32, u32, u32, u32)> = None;
        for y in 0..frame.height() {
            for x in 0..frame.width() {
                let p = pixel_of(frame, x, y)?;
                // Red by a clear margin over the other channels: the edge pixels of a scaled
                // picture, where its surface is resampled, count.
                if p[0] > 150 && p[0].saturating_sub(p[1].max(p[2])) > 40 {
                    found = Some(match found {
                        None => (x, y, x, y),
                        Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                    });
                }
            }
        }
        found
    }

    /// Verifies that a transform written to a node inside a `VirtualView` applies on the next CPU
    /// frame without layout or list rebuilds, and matches a full repaint.
    #[test]
    #[cfg(feature = "cpurender")]
    fn a_transform_written_inside_a_view_is_painted_by_the_next_cpu_frame() {
        let (mut window, child, picture, _veil) = zoom_window();
        // The view's corner is at (50, 40): the picture is at (90, 70), 40 x 30.
        assert_eq!(red_box_of(&window), Some((90, 70, 129, 99)), "harness: the picture unscaled");
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .frame_report
            .reset_counters();

        write_in_view(&mut window, child, picture, zoom_css(40.0, 20.0, 2.0));
        assert_eq!(
            red_box_of(&window),
            Some((110, 75, 189, 134)),
            "translate(40px, 20px) scale(2) about the centre: 80 x 60 at (60, 35) of the content"
        );
        let (differing, first) = incremental_vs_full(&mut window);
        assert_eq!(differing, 0, "the incremental frame is a full paint's, first diff {first:?}");

        write_in_view(&mut window, child, picture, zoom_css(100.0, 50.0, 2.0));
        assert_eq!(
            red_box_of(&window),
            Some((170, 105, 249, 164)),
            "a second write replaces the first: 80 x 60 at (120, 65) of the content"
        );
        let (differing, first) = incremental_vs_full(&mut window);
        assert_eq!(differing, 0, "after the second write, first diff {first:?}");

        write_in_view(&mut window, child, picture, zoom_css(0.0, 0.0, 1.0));
        assert_eq!(red_box_of(&window), Some((90, 70, 129, 99)), "back at the identity");

        let report = window
            .common
            .layout_window
            .as_ref()
            .expect("a layout window")
            .frame_report
            .clone();
        assert_eq!(report.layout_passes, 0, "no layout: {report:?}");
        assert_eq!(report.dl_rebuilds, 0, "no display list rebuilt: {report:?}");
        assert_eq!(report.dom_regenerations, 0, "no DOM regenerated: {report:?}");
    }

    /// The opacity twin: a node inside a view fades by a value.
    #[test]
    #[cfg(feature = "cpurender")]
    fn an_opacity_written_inside_a_view_is_painted_by_the_next_cpu_frame() {
        use azul_css::props::{
            basic::PercentageValue, property::CssProperty, style::StyleOpacity,
        };
        let opacity = |percent: f32| {
            CssProperty::opacity(StyleOpacity {
                inner: PercentageValue::new(percent),
            })
        };
        let (mut window, child, _picture, veil) = zoom_window();
        // The veil's centre: (50 + 245, 40 + 145).
        let centre = |w: &HeadlessWindow| sample_px(w, 295, 185).map(|p| [p[0], p[1], p[2]]);
        let near = |got: Option<[u8; 3]>, want: [u8; 3]| {
            got.is_some_and(|g| g.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 4))
        };
        assert!(near(centre(&window), [51, 51, 255]), "harness: 0.8 blue over white");

        write_in_view(&mut window, child, veil, opacity(40.0));
        assert!(near(centre(&window), [153, 153, 255]), "0.4 blue over white: {:?}", centre(&window));
        let (differing, first) = incremental_vs_full(&mut window);
        assert_eq!(differing, 0, "first diff {first:?}");

        write_in_view(&mut window, child, veil, opacity(60.0));
        assert!(
            near(centre(&window), [102, 102, 255]),
            "replaced, not stacked: 0.6 blue over white: {:?}",
            centre(&window)
        );
        let (differing, first) = incremental_vs_full(&mut window);
        assert_eq!(differing, 0, "first diff {first:?}");
    }

    #[test]
    #[cfg(feature = "cpurender")]
    fn a_virtual_view_scrolled_into_sight_repaints_where_it_is_shown() {
        let swatch = RefAny::new(VvSwatch { rgba: SWATCH_RED });
        let state = Arc::new(RefCell::new(RefAny::new(ScrolledSwatchPage {
            swatch: swatch.clone(),
        })));
        let mut window = make_window_with(&state, scrolled_swatch_layout);
        window.regenerate_layout().expect("initial layout");
        scroll_outermost_frame_to(&mut window, 300.0);
        window.regenerate_layout().expect("scroll relayout");

        let probe = (50u32, 30u32);
        assert_eq!(
            sample_px(&window, probe.0, probe.1),
            Some(SWATCH_RED),
            "harness: scrolling the view into sight paints it"
        );

        // Update data behind the view in place, queue an in-place re-render, and paint without
        // relayout.
        set_swatch(&swatch, SWATCH_GREEN);
        window
            .common
            .layout_window
            .as_mut()
            .expect("layout window")
            .queue_all_virtual_view_reinvoke();
        assert!(
            window.common.drain_virtual_view_updates(),
            "harness: the view must re-render"
        );
        paint_frame(&mut window);

        let damage = window.cpu_backend.last_frame_damage.clone();
        assert_eq!(
            sample_px(&window, probe.0, probe.1),
            Some(SWATCH_GREEN),
            "the view re-rendered but its pixels on screen kept the old content: a view inside \
             a scrolled box must be damaged where it is PAINTED (its box minus the scroll \
             offset), not at its content position; damage={damage:?}"
        );
    }

    #[test]
    #[cfg(feature = "cpurender")]
    fn a_video_scrolled_into_sight_shows_its_later_frames_too() {
        const PALETTE: [[u8; 4]; 4] = [SWATCH_RED, SWATCH_GREEN, SWATCH_BLUE, SWATCH_YELLOW];

        let frames: Vec<azul_core::video::VideoFrame> =
            PALETTE.iter().map(|c| solid_video_frame(*c)).collect();
        let state = Arc::new(RefCell::new(RefAny::new(ScrolledVideoPage {
            frames: RefAny::new(frames),
        })));
        let mut window = make_window_with(&state, scrolled_video_layout);
        // The first layout mounts the widget, and mounting starts its replay
        // worker: a real thread that writes one frame back about every 33 ms,
        // through the same `video_writeback` the streaming decoder uses.
        window.regenerate_layout().expect("initial layout");
        scroll_outermost_frame_to(&mut window, 300.0);
        window.regenerate_layout().expect("scroll relayout");

        // The film is square: it stands in the middle of its box of 180 x 60, 60 px wide.
        let (probe, beside) = ((98u32, 38u32), (30u32, 38u32));
        let mut shown: Vec<usize> = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while shown.len() < 3 && std::time::Instant::now() < deadline {
            // One turn of a desktop frame loop: deliver the worker's
            // writebacks (each stores its frame and queues the view's
            // re-render), drain the queue, paint.
            let _ = window.process_timers_and_threads();
            let _ = window.common.drain_virtual_view_updates();
            paint_frame(&mut window);
            if let Some(i) =
                sample_px(&window, probe.0, probe.1).and_then(|px| palette_index(px, &PALETTE))
            {
                if !shown.contains(&i) {
                    shown.push(i);
                }
            }
            assert!(
                sample_px(&window, beside.0, beside.1)
                    .is_some_and(|px| palette_index(px, &PALETTE).is_none()),
                "the film is not stretched over its box"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            shown.len() >= 3,
            "the video played for up to 5 s, and its box on screen showed {} of its 4 frame \
             colours ({shown:?}): every frame reaches the widget and re-renders its view, so a \
             view in a scrolled box must be repainted where it is shown, not a scroll offset \
             below it",
            shown.len()
        );
    }

    /// Three-stage test payload: two paragraphs, a 50px box inserted above them (triggering FLIP),
    /// and three un-animated boxes replacing the paragraphs.
    struct FlipPage {
        stage: u8,
    }

    extern "C" fn flip_page_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
            },
        };

        fn sized(dom: Dom, width: f32, height: f32) -> Dom {
            dom.with_css_props(
                vec![
                    CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(width))),
                    CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(
                        height,
                    ))),
                ]
                .into(),
            )
        }

        let stage = data.downcast_ref::<FlipPage>().map_or(0, |p| p.stage);
        let mut body = Dom::create_body();
        if stage >= 1 {
            body = body.with_child(sized(Dom::create_div(), 40.0, 50.0));
        }
        if stage <= 1 {
            // The paragraphs declare their move (moves are opt-in): pushed down
            // by the box, they slide - a FLIP in flight.
            let moving = |text: &str| {
                Dom::create_p_with_text(text)
                    .with_css("width: 40px; height: 20px; animation: move 300ms ease-out;")
            };
            body = body.with_child(moving("guard")).with_child(moving("line"));
        } else {
            body = body
                .with_child(sized(Dom::create_div_with_text("guard"), 40.0, 20.0))
                .with_child(sized(Dom::create_div_with_text("line"), 40.0, 20.0));
        }
        body
    }

    fn set_flip_stage(state: &Arc<RefCell<RefAny>>, stage: u8) {
        let mut g = state.borrow_mut();
        let r: &mut RefAny = &mut g;
        let mut opt = r.downcast_mut::<FlipPage>();
        if let Some(s) = opt.as_mut() {
            s.stage = stage;
        }
    }

    /// How many reference frames the root display list opens.
    fn dl_reference_frames(window: &HeadlessWindow) -> usize {
        window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.layout_results.get(&azul_core::dom::DomId::ROOT_ID))
            .map_or(0, |r| {
                r.display_list
                    .items
                    .iter()
                    .filter(|i| matches!(i, DisplayListItem::PushReferenceFrame { .. }))
                    .count()
            })
    }

    /// The nodes whose animation transform the GPU value cache holds.
    fn animated_nodes(window: &HeadlessWindow) -> Vec<azul_core::dom::NodeId> {
        let mut nodes: Vec<azul_core::dom::NodeId> = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.gpu_state_manager.get_cache(azul_core::dom::DomId::ROOT_ID))
            .map_or(Vec::new(), |c| c.anim_transform_keys.keys().copied().collect());
        nodes.sort();
        nodes
    }

    /// Verifies that when a DOM rebuild renumbers arena IDs, a new node inheriting an animated
    /// node's old ID does not inherit its FLIP animation transform.
    #[test]
    fn a_node_that_inherits_the_id_of_an_animated_node_is_not_painted_through_its_transform() {
        let state = Arc::new(RefCell::new(RefAny::new(FlipPage { stage: 0 })));
        let mut window = make_window_with(&state, flip_page_layout);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        assert_eq!(
            animated_nodes(&window),
            Vec::new(),
            "premise: nothing animates on the first page"
        );

        // The box pushes both paragraphs down by 50px: a FLIP for each,
        // sampled at frame 0 into the cache under their ids.
        set_flip_stage(&state, 1);
        window.regenerate_layout().expect("the paragraphs move");
        let moving = animated_nodes(&window);
        assert!(
            !moving.is_empty(),
            "premise: the moved paragraphs animate (a FLIP is in flight)"
        );
        // FLIP seeds reference frames after solving Last rects, so they appear on the next
        // display-list build.
        if let Some(lw) = window.common.layout_window.as_mut() {
            lw.regenerate_display_list_for_dom(azul_core::dom::DomId::ROOT_ID);
        }
        // Movers open reference frames; text children may appear in `moving` without opening frames
        // of their own.
        assert!(
            dl_reference_frames(&window) > 0,
            "premise: the movers are painted through reference frames once the list is \
             rebuilt with their keys (movers {moving:?})"
        );

        // Paragraphs are replaced by un-animated boxes reusing their IDs; no transform reference
        // frames should remain.
        set_flip_stage(&state, 2);
        window.regenerate_layout().expect("the paragraphs are replaced");
        assert_eq!(
            animated_nodes(&window),
            Vec::new(),
            "the cache keeps no animation transform for a node that is gone: the boxes that \
             inherited the paragraphs' ids ({moving:?}) would be painted through it"
        );
        assert_eq!(
            dl_reference_frames(&window),
            0,
            "a page whose nodes are all new opens no reference frame"
        );
    }

    /// Six 40px stripes of six colors in a row (240px total inside a 120px box) so every
    /// scroll offset up to 120px produces a distinct pattern.
    #[cfg(feature = "cpurender")]
    const STRIPE_COLOURS: [[u8; 4]; 6] = [
        [220, 40, 40, 255],
        [40, 160, 60, 255],
        [40, 80, 220, 255],
        [230, 200, 30, 255],
        [180, 40, 200, 255],
        [30, 200, 210, 255],
    ];

    #[cfg(feature = "cpurender")]
    extern "C" fn stripes_view_render(
        _data: RefAny,
        _info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        stripes_view_return(None)
    }

    /// The stripes view's content, its third stripe painted `tint` when there is one.
    #[cfg(feature = "cpurender")]
    fn stripes_view_return(tint: Option<[u8; 4]>) -> azul_core::callbacks::VirtualViewReturn {
        use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::color::ColorU,
                layout::{
                    dimensions::{LayoutHeight, LayoutWidth},
                    display::LayoutDisplay,
                    flex::LayoutFlexDirection,
                },
                property::CssProperty,
                style::background::{StyleBackgroundContent, StyleBackgroundContentVec},
            },
        };

        let row = Dom::create_div().with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::display(LayoutDisplay::Flex)),
                CssPropertyWithConditions::simple(CssProperty::flex_direction(
                    LayoutFlexDirection::Row,
                )),
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(240.0))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(60.0))),
            ]
            .into(),
        );
        let row = STRIPE_COLOURS.iter().enumerate().fold(row, |row, (k, [r, g, b, a])| {
            let [r, g, b, a] = match tint {
                Some(t) if k == 2 => t,
                _ => [*r, *g, *b, *a],
            };
            let bg: StyleBackgroundContentVec =
                vec![StyleBackgroundContent::Color(ColorU { r, g, b, a })].into();
            row.with_child(Dom::create_div().with_css_props(
                vec![
                    CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(40.0))),
                    CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(60.0))),
                    CssPropertyWithConditions::simple(CssProperty::background_content(bg)),
                ]
                .into(),
            ))
        });
        let all = LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(240.0, 60.0));
        azul_core::callbacks::VirtualViewReturn {
            dom: azul_core::dom::OptionDom::Some(row),
            materialized: all,
            virtual_rect: all,
        }
    }

    /// The tint the stripes view of [`tinted_stripes_page_layout`] paints its third stripe
    /// with: a dataset the test changes in place.
    #[cfg(feature = "cpurender")]
    struct StripeTint {
        rgba: Option<[u8; 4]>,
    }

    /// The app state of the tinted page: the tint's `RefAny`, the same one across builds.
    #[cfg(feature = "cpurender")]
    struct TintedStripesPage {
        tint: RefAny,
    }

    #[cfg(feature = "cpurender")]
    extern "C" fn tinted_stripes_view_render(
        mut data: RefAny,
        _info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        let tint = data.downcast_ref::<StripeTint>().and_then(|t| t.rgba);
        stripes_view_return(tint)
    }

    /// `<body>` with the stripes view in a 120x60 box (at 8,8: the body's
    /// margin).
    #[cfg(feature = "cpurender")]
    extern "C" fn stripes_page_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        stripes_page(
            RefAny::new(()),
            azul_core::callbacks::VirtualViewCallback::create(stripes_view_render),
        )
    }

    /// [`stripes_page_layout`] with the view's dataset the tint of the page's state.
    #[cfg(feature = "cpurender")]
    extern "C" fn tinted_stripes_page_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let tint = data
            .downcast_ref::<TintedStripesPage>()
            .map(|page| page.tint.clone())
            .expect("page state");
        stripes_page(
            tint,
            azul_core::callbacks::VirtualViewCallback::create(tinted_stripes_view_render),
        )
    }

    #[cfg(feature = "cpurender")]
    fn stripes_page(view_data: RefAny, callback: azul_core::callbacks::VirtualViewCallback) -> Dom {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                layout::dimensions::{LayoutHeight, LayoutWidth},
                property::CssProperty,
            },
        };

        Dom::create_body().with_child(
            Dom::create_virtual_view(view_data, callback).with_css_props(
                vec![
                    CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(120.0))),
                    CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(60.0))),
                ]
                .into(),
            ),
        )
    }

    /// Verifies that fractional-pixel smooth-scroll steps align to the device pixel grid, repaint
    /// only the newly exposed strip, and match a full repaint.
    #[test]
    #[cfg(feature = "cpurender")]
    fn a_view_glided_by_fractions_of_a_pixel_moves_its_pixels() {
        use azul_core::{
            dom::{DomId, NodeId},
            events::ProcessEventResult,
            styled_dom::NodeHierarchyItemId,
        };
        use azul_layout::callbacks::CallbackChange;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, stripes_page_layout, 200.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        let view = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.virtual_view_manager
                    .get_all_virtual_view_infos()
                    .first()
                    .map(|info| NodeId::new(info.parent_node_id))
            })
            .expect("premise: the page holds one VirtualView");
        for x in [9.3f32, 18.6, 27.4, 36.9] {
            let tier = PlatformWindow::apply_user_change(
                &mut window,
                &CallbackChange::ScrollTo {
                    dom_id: DomId::ROOT_ID,
                    node_id: NodeHierarchyItemId::from_crate_internal(Some(view)),
                    position: LogicalPosition::new(x, 0.0),
                    unclamped: false,
                },
            );
            if tier > ProcessEventResult::DoNothing {
                window.service_frame(tier);
            }
            let damage = window.cpu_backend.last_frame_damage.clone();
            let area: f32 = match &damage {
                FrameDamage::Rects(rs) => rs.iter().map(|r| r.size.width * r.size.height).sum(),
                FrameDamage::Full => f32::INFINITY,
                FrameDamage::None => 0.0,
            };
            assert!(
                area < 120.0 * 60.0 * 0.5,
                "scrolled to x={x}: the frame repainted {area} px^2 of the view - a glide moves \
                 its pixels (damage {damage:?})"
            );
            let (diffs, first) = incremental_vs_full(&mut window);
            assert_eq!(diffs, 0, "x={x}: {diffs} px differ from a full repaint, first at {first:?}");
        }
    }

    /// Verifies that scrolling a `VirtualView` via `patch_virtual_view_content_offset` reports
    /// damage across `content_offset` changes and matches fresh full repaints.
    #[test]
    #[cfg(feature = "cpurender")]
    fn a_virtual_view_scrolled_on_the_lightweight_path_paints_where_its_content_moved() {
        use azul_core::{
            dom::{DomId, NodeId},
            events::ProcessEventResult,
            styled_dom::NodeHierarchyItemId,
        };
        use azul_layout::callbacks::CallbackChange;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, stripes_page_layout, 200.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();

        let view = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.virtual_view_manager
                    .get_all_virtual_view_infos()
                    .first()
                    .map(|info| NodeId::new(info.parent_node_id))
            })
            .expect("premise: the page holds one VirtualView");
        let scroll_x = |window: &HeadlessWindow| {
            window
                .common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.scroll_manager.get_current_offset(DomId::ROOT_ID, view))
                .map_or(0.0, |p| p.x)
        };
        // 2px into the view's box (at 8,8), mid-height: inside stripe
        // `(x + 2) / 40` of the child at scroll offset x.
        let probe = (10u32, 38u32);
        let (d, f) = incremental_vs_full(&mut window);
        assert_eq!(
            d, 0,
            "premise: the settled frame equals a full repaint ({d} px differ, first at {f:?})"
        );

        for (i, x) in [8.0f32, 24.0, 40.0, 57.0, 80.0, 120.0, 96.0, 30.0, 0.0, 119.0]
            .iter()
            .enumerate()
        {
            // The lightweight scroll path: what the physics timer and
            // `CallbackInfo::scroll_to` push, serviced like any change.
            let tier = PlatformWindow::apply_user_change(
                &mut window,
                &CallbackChange::ScrollTo {
                    dom_id: DomId::ROOT_ID,
                    node_id: NodeHierarchyItemId::from_crate_internal(Some(view)),
                    position: LogicalPosition::new(*x, 0.0),
                    unclamped: false,
                },
            );
            if tier > ProcessEventResult::DoNothing {
                window.service_frame(tier);
            }
            let at = scroll_x(&window);
            assert!(
                (at - x).abs() < 0.01,
                "premise: step {i} scrolled the view to x={x}, it is at {at}"
            );
            let stripe = ((x + 2.0) / 40.0) as usize;
            let full = full_repaint_of(&mut window);
            assert_eq!(
                pixel_of(&full, probe.0, probe.1),
                Some(STRIPE_COLOURS[stripe]),
                "premise: a full repaint at offset {x} shows stripe {stripe} at the view's left \
                 edge"
            );
            let (diffs, first) = incremental_vs_full(&mut window);
            assert_eq!(
                diffs, 0,
                "step {i} (view scrolled to x={x}): the presented frame differs from a full \
                 repaint of the same display list in {diffs} px, first at {first:?} - the \
                 view's content did not move with its scroll (frame damage {:?})",
                window.cpu_backend.last_frame_damage
            );
        }
    }

    /// Verifies that re-rendering a scrolled `VirtualView` in place paints damage at `box_origin +
    /// content_offset` (not `- offset`).
    #[test]
    #[cfg(feature = "cpurender")]
    fn a_view_that_renders_in_place_while_scrolled_is_repainted_where_its_content_is() {
        use azul_core::{
            dom::{DomId, NodeId},
            events::ProcessEventResult,
            styled_dom::NodeHierarchyItemId,
        };
        use azul_layout::callbacks::CallbackChange;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let tint = RefAny::new(StripeTint { rgba: None });
        let state = Arc::new(RefCell::new(RefAny::new(TintedStripesPage { tint: tint.clone() })));
        let mut window = make_window_sized(&state, tinted_stripes_page_layout, 200.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        window.common.drain_virtual_view_updates();
        let view = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.virtual_view_manager
                    .get_all_virtual_view_infos()
                    .first()
                    .map(|info| NodeId::new(info.parent_node_id))
            })
            .expect("premise: the page holds one VirtualView");

        // Scrolled by 57 px: the third stripe (content x 80..120) is at x 31..71 of the box,
        // which starts at x = 8; (50, 38) is inside it.
        let probe = (50u32, 38u32);
        let tier = PlatformWindow::apply_user_change(
            &mut window,
            &CallbackChange::ScrollTo {
                dom_id: DomId::ROOT_ID,
                node_id: NodeHierarchyItemId::from_crate_internal(Some(view)),
                position: LogicalPosition::new(57.0, 0.0),
                unclamped: false,
            },
        );
        if tier > ProcessEventResult::DoNothing {
            window.service_frame(tier);
        }
        assert_eq!(
            sample_px(&window, probe.0, probe.1),
            Some(STRIPE_COLOURS[2]),
            "premise: the scrolled view shows its third stripe at the probe"
        );
        let (d, f) = incremental_vs_full(&mut window);
        assert_eq!(d, 0, "premise: the settled frame is a full repaint ({d} px, first at {f:?})");

        // The data behind the view changes in place, the view is queued for a re-render and
        // the frame path drains the queue and paints.
        if let Some(mut t) = tint.clone().downcast_mut::<StripeTint>() {
            t.rgba = Some([0, 0, 0, 255]);
        }
        window
            .common
            .layout_window
            .as_mut()
            .expect("layout window")
            .queue_all_virtual_view_reinvoke();
        assert!(
            window.common.drain_virtual_view_updates(),
            "harness: the view must render again"
        );
        paint_frame(&mut window);

        assert_eq!(
            sample_px(&window, probe.0, probe.1),
            Some([0, 0, 0, 255]),
            "the stripe turned black in the view's list and stayed on screen as it was: the \
             damage of the view's change must be where the scrolled view shows it (damage {:?})",
            window.cpu_backend.last_frame_damage
        );
        let (d, f) = incremental_vs_full(&mut window);
        assert_eq!(d, 0, "{d} px differ from a full repaint, first at {f:?}");
    }

    /// Verifies that sub-pixel scroll deltas accumulate against the last painted offset baseline
    /// until crossing a device pixel.
    #[test]
    #[cfg(feature = "cpurender")]
    fn damage_subpixel_scroll_accumulates() {
        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 20 })));
        let mut window = make_window_with(&state, harness_layout_scroll);
        window.regenerate_layout().expect("initial layout");

        // Three 0.2px scroll steps. Each individual delta is sub-threshold;
        // cumulatively they cross half a device pixel at 0.6.
        scroll_frame_to(&mut window, 0.2);
        window.regenerate_layout().expect("step 1");
        let d1 = window.cpu_backend.last_frame_damage.clone();
        scroll_frame_to(&mut window, 0.4);
        window.regenerate_layout().expect("step 2");
        let d2 = window.cpu_backend.last_frame_damage.clone();
        scroll_frame_to(&mut window, 0.6);
        window.regenerate_layout().expect("step 3");
        let d3 = window.cpu_backend.last_frame_damage.clone();

        println!(
            "[harness] subpixel damage steps = {:?} / {:?} / {:?}",
            d1, d2, d3
        );
        // A sub-device-pixel scroll must produce FrameDamage::None (both content shift and
        // quantized thumb GPU value stay below threshold across overlay and guttered scrollbars).
        let damaged = |d: &FrameDamage| -> bool { *d != FrameDamage::None };
        assert!(
            !damaged(&d1),
            "0.2px scroll must not repaint ANYTHING: the content shift is below the \
             half-device-pixel threshold and the thumb moves ~0.03px, which quantises to no move \
             at all; got {:?}",
            d1
        );
        assert!(
            !damaged(&d2),
            "0.4px cumulative must not repaint anything yet; got {:?}",
            d2
        );
        assert!(
            damaged(&d3),
            "0.6px CUMULATIVE scroll crossed half a device pixel and must repaint content — if \
             the damage is empty the baseline advanced on skipped frames and slow trackpad \
             scrolling is swallowed forever; got {:?}",
            d3
        );
    }

    /// Verifies that an idle scrollbar window produces `FrameDamage::None` and that scrolling uses
    /// `scroll_shift_region` memmove rather than repainting the whole clip.
    #[test]
    fn damage_scroll_takes_the_memmove_fast_path() {
        use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 20 })));
        let mut window = make_window_with(&state, harness_layout_scroll);
        window.regenerate_layout().expect("initial layout");
        // Second render so the next one is incremental (the first frame is a
        // full repaint by definition, and the fast path only runs then).
        window.regenerate_layout().expect("settle");

        // The scroll clip from `harness_layout_scroll` / `scroll_frame_to`.
        let clip = LogicalRect {
            origin: LogicalPosition::new(8.0, 8.0),
            size: LogicalSize::new(200.0, 100.0),
        };
        let clip_area = clip.size.width * clip.size.height;

        scroll_frame_to(&mut window, 30.0);
        window.regenerate_layout().expect("scroll relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] scroll-30 PAINT damage = {damage:?}");

        // Area actually re-rasterized inside the scroll clip.
        let painted: f32 = match &damage {
            FrameDamage::Full => clip_area,
            FrameDamage::None => 0.0,
            FrameDamage::Rects(rs) => rs
                .iter()
                .filter_map(|r| {
                    let x0 = r.origin.x.max(clip.origin.x);
                    let y0 = r.origin.y.max(clip.origin.y);
                    let x1 = (r.origin.x + r.size.width).min(clip.origin.x + clip.size.width);
                    let y1 = (r.origin.y + r.size.height).min(clip.origin.y + clip.size.height);
                    if x1 > x0 && y1 > y0 {
                        Some((x1 - x0) * (y1 - y0))
                    } else {
                        None
                    }
                })
                .sum(),
        };

        // A 30px scroll of a 100px clip repaints ~30% plus the scrollbar; threshold catches
        // regressions falling back to 100% clip repaint.
        let ratio = painted / clip_area;
        println!("[harness] painted {painted:.0}px2 of clip {clip_area:.0}px2 = {ratio:.2}");
        assert!(
            ratio < 0.6,
            "scrolling 30px of a 100px clip repainted {:.0}% of it. The memmove fast path did not \
             fire, so every pan re-rasterizes the whole scrolled area instead of shifting the \
             pixels it already has. damage = {damage:?}",
            ratio * 100.0
        );
        assert!(
            painted > 0.0,
            "scrolling repainted NOTHING — the newly exposed strip must still be painted, or \
             scrolled-in content is stale pixels"
        );
    }

    /// Scroll container with its scrollbar hidden so sub-pixel scroll steps change no rendered
    /// pixels.
    extern "C" fn harness_layout_scroll_no_bar(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let mut container = Dom::create_div().with_css(
            "width: 200px; height: 100px; overflow-y: scroll; scrollbar-width: none;",
        );
        for i in 0..20 {
            let bg = if i % 2 == 0 { "#c83c3c" } else { "#3c78c8" };
            container = container.with_child(
                Dom::create_div()
                    .with_css(&format!("height: 20px; background-color: {bg};")),
            );
        }
        Dom::create_body().with_child(container)
    }

    /// Verifies that a scroll step with zero net pixel shift writes zero pixels instead of
    /// falling back to a full repaint. Since 64d3dd0b04 the offsets of a scroll frame are whole
    /// device pixels (`snap_scroll_offsets`), so 10.6 and 11.2 are the same offset, 11, and the
    /// frame is idle: `FrameDamage::None`. An incremental frame with empty damage
    /// (`Rects([])`) is the other answer that paints nothing.
    #[test]
    #[cfg(feature = "cpurender")]
    fn a_frame_with_nothing_to_repaint_writes_no_pixel_outside_its_damage() {
        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_with(&state, harness_layout_scroll_no_bar);
        window.regenerate_layout().expect("initial layout");
        // 10.6 and 11.2 both round to 11 device pixels, so the delta exceeds 0.5px yet produces
        // zero integer pixel shift.
        scroll_frame_to(&mut window, 10.6);
        window.regenerate_layout().expect("scroll to 10.6");

        const MARK: [u8; 4] = [1, 2, 3, 4];
        {
            let frame = window.cpu_backend.last_frame.as_mut().expect("retained frame");
            for px in frame.data_mut().chunks_exact_mut(4) {
                px.copy_from_slice(&MARK);
            }
        }
        scroll_frame_to(&mut window, 11.2);
        window.regenerate_layout().expect("zero-pixel scroll step");

        let damage = window.cpu_backend.last_frame_damage.clone();
        assert!(
            matches!(&damage, FrameDamage::None) || matches!(&damage, FrameDamage::Rects(rs) if rs.is_empty()),
            "premise: the step must be a frame with nothing to repaint (idle, or incremental with \
             no damage), got {damage:?}"
        );
        let frame = window.cpu_backend.last_frame.as_ref().expect("retained frame");
        let written = frame.data().chunks_exact(4).filter(|px| *px != MARK).count();
        assert_eq!(
            written, 0,
            "a frame that reports no damage wrote {written} pixels (a full repaint)"
        );
    }

    #[test]
    #[cfg(feature = "cpurender")]
    fn damage_idle_scrollbar_window_skips() {
        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 20 })));
        let mut window = make_window_with(&state, harness_layout_scroll);
        window.regenerate_layout().expect("initial layout");
        // Second render with unchanged state.
        window.regenerate_layout().expect("no-op relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        assert_eq!(
            damage,
            FrameDamage::None,
            "an idle window with a scrollbar must skip (FrameDamage::None);              non-None \
             means the scrollbar (or another item) produces false              per-frame damage \
             and idle windows burn CPU forever"
        );
        // And scrolling must still damage the thumb (it moved through the GPU value cache): the
        // equality arm must not have frozen it.
        let column_of_bar = |window: &HeadlessWindow, bar: &azul_core::geom::LogicalRect| {
            let x = (bar.origin.x + bar.size.width / 2.0) as u32;
            let (y0, y1) = (bar.origin.y as u32, (bar.origin.y + bar.size.height) as u32);
            (y0..y1).map(|y| sample_px(window, x, y)).collect::<Vec<_>>()
        };
        // Read the scrollbar rect from the display list rather than hardcoding per-OS
        // widths/gutters (8px overlay vs 12px reserved gutter).
        use azul_core::dom::ScrollbarOrientation;
        let bar_of = |window: &HeadlessWindow| {
            let lw = window.common.layout_window.as_ref().expect("layout window");
            let r = lw
                .layout_results
                .get(&azul_core::dom::DomId::ROOT_ID)
                .expect("root layout result");
            r.display_list
                .items
                .iter()
                .find_map(|it| match it {
                    DisplayListItem::ScrollBarStyled { info }
                        if info.orientation == ScrollbarOrientation::Vertical =>
                    {
                        Some(info.bounds.0)
                    }
                    _ => None,
                })
                .expect("the scrollable container must paint a vertical scrollbar")
        };
        let bar_before = bar_of(&window);
        let column_before = column_of_bar(&window, &bar_before);
        scroll_frame_to(&mut window, 30.0);
        window.regenerate_layout().expect("scroll relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        let bar = bar_of(&window);
        match &damage {
            FrameDamage::Rects(rs) => {
                // The track and the buttons are the pixels they were, so the damage of a thumb
                // that moved is the thumb where it was and where it is, not the whole bar. It
                // lies in the bar.
                let in_bar = |r: &azul_core::geom::LogicalRect| {
                    r.origin.x < bar.origin.x + bar.size.width
                        && r.origin.x + r.size.width > bar.origin.x
                        && r.origin.y < bar.origin.y + bar.size.height
                        && r.origin.y + r.size.height > bar.origin.y
                };
                assert!(
                    rs.iter().any(in_bar),
                    "scroll must damage the thumb of the scrollbar {bar:?} (it moved via the GPU \
                     value cache, and the display-list items compare equal, so nothing else can \
                     raise it); got {rs:?}"
                );
            }
            other => panic!("scroll should be incremental, got {:?}", other),
        }
        // The pixels say the rest: the thumb is drawn at its new place, and the incremental
        // frame is the frame a full repaint gives.
        assert_ne!(
            column_of_bar(&window, &bar_before),
            column_before,
            "the thumb must have moved on screen"
        );
        let (d, f) = incremental_vs_full(&mut window);
        assert_eq!(
            d, 0,
            "the damage of the scroll left {d} px that differ from a full repaint, first at {f:?} (damage {damage:?})"
        );
    }

    // Press router tests: scripted and physical presses share arbitration

    /// A 200x100 box with a classic reserved vertical scrollbar over 20 rows of 30px.
    extern "C" fn harness_layout_classic_scrollbar(
        _data: RefAny,
        _info: LayoutCallbackInfo,
    ) -> Dom {
        let mut container = Dom::create_div().with_css(
            "width: 200px; height: 100px; overflow-y: scroll; \
             -azul-scrollbar-visibility: always; scrollbar-width: auto;",
        );
        for i in 0..20 {
            let bg = if i % 2 == 0 { "#c83c3c" } else { "#3c78c8" };
            container = container.with_child(
                Dom::create_div().with_css(&format!("height: 30px; background-color: {bg};")),
            );
        }
        Dom::create_body().with_child(container)
    }

    /// The classic box's scroll node and the window point at the centre of
    /// its vertical thumb, read off the bar the scroll manager built.
    fn classic_thumb(
        window: &HeadlessWindow,
    ) -> (azul_core::dom::DomId, azul_core::dom::NodeId, LogicalPosition) {
        use azul_core::dom::ScrollbarOrientation;
        use azul_layout::managers::scroll_state::ScrollbarComponent;

        let sm = &window
            .common
            .layout_window
            .as_ref()
            .expect("layout window")
            .scroll_manager;
        let (dom, node) = sm
            .state_keys()
            .into_iter()
            .find(|&(d, n)| {
                sm.get_scrollbar_state(d, n, ScrollbarOrientation::Vertical)
                    .is_some()
            })
            .expect("the overflowing box must carry a vertical scrollbar");
        let bar = sm
            .get_scrollbar_state(dom, node, ScrollbarOrientation::Vertical)
            .expect("found above");
        let at = LogicalPosition::new(
            bar.track_rect.origin.x + bar.track_rect.size.width / 2.0,
            bar.track_rect.origin.y + bar.button_size + bar.thumb_offset + bar.thumb_length / 2.0,
        );
        assert!(
            matches!(
                sm.hit_test_scrollbars(at).map(|h| h.component),
                Some(ScrollbarComponent::Thumb)
            ),
            "premise: {at:?} is on the thumb of the classic bar {bar:?}"
        );
        (dom, node, at)
    }

    /// Simulates a scripted pointer event via `CallbackChange::ModifyWindowState` (like
    /// `mouse_move`/`mouse_down`/`mouse_up`).
    fn push_pointer(window: &mut HeadlessWindow, at: LogicalPosition, left_down: bool) {
        use azul_core::{events::ProcessEventResult, window::CursorPosition};
        use azul_layout::callbacks::CallbackChange;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let mut state = window.get_current_window_state().clone();
        state.mouse_state.cursor_position = CursorPosition::InWindow(at);
        state.mouse_state.left_down = left_down;
        let tier = PlatformWindow::apply_user_change(
            window,
            &CallbackChange::ModifyWindowState { state },
        );
        if tier > ProcessEventResult::DoNothing {
            window.service_frame(tier);
        }
    }

    fn scroll_y_of(
        window: &HeadlessWindow,
        dom: azul_core::dom::DomId,
        node: azul_core::dom::NodeId,
    ) -> f32 {
        window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.scroll_manager.get_current_offset(dom, node))
            .map_or(0.0, |o| o.y)
    }

    /// Verifies that scripted presses on a scrollbar thumb go through the same scrollbar-first
    /// press router and drag behavior as physical presses.
    #[test]
    fn a_scripted_press_on_a_scrollbar_thumb_drags_it_like_a_physical_press() {
        use azul_core::events::MouseButton;

        use crate::desktop::shell2::common::event::PlatformWindow;

        const DRAG_PX: f32 = 20.0;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut physical = make_window_with(&state, harness_layout_classic_scrollbar);
        physical.regenerate_layout().expect("initial layout");
        let mut scripted = make_window_with(&state, harness_layout_classic_scrollbar);
        scripted.regenerate_layout().expect("initial layout");

        let (dom, node, at) = classic_thumb(&physical);
        assert_eq!(
            classic_thumb(&scripted),
            (dom, node, at),
            "premise: two identical windows lay the bar out identically"
        );
        let to = LogicalPosition::new(at.x, at.y + DRAG_PX);

        // Physical press: native headless ingress routes through scrollbars first.
        step(&mut physical, HeadlessEvent::MouseMove { x: at.x, y: at.y });
        step(
            &mut physical,
            HeadlessEvent::MouseDown {
                button: MouseButton::Left,
            },
        );
        let physical_held = physical.get_scrollbar_drag_state().is_some();
        step(&mut physical, HeadlessEvent::MouseMove { x: to.x, y: to.y });
        let physical_scroll = scroll_y_of(&physical, dom, node);
        step(
            &mut physical,
            HeadlessEvent::MouseUp {
                button: MouseButton::Left,
            },
        );

        // Scripted press: equivalent gesture via scripted ops.
        push_pointer(&mut scripted, at, false);
        push_pointer(&mut scripted, at, true);
        let scripted_held = scripted.get_scrollbar_drag_state().is_some();
        push_pointer(&mut scripted, to, true);
        let scripted_scroll = scroll_y_of(&scripted, dom, node);
        push_pointer(&mut scripted, to, false);

        assert!(physical_held, "premise: a physical press on the thumb grabs it");
        assert!(
            physical_scroll > 0.0,
            "premise: dragging the grabbed thumb {DRAG_PX}px scrolls the box"
        );
        assert!(
            scripted_held,
            "a scripted press on the thumb must grab it too: the same press router, scrollbar \
             first (it went to the content under the bar)"
        );
        assert!(
            (scripted_scroll - physical_scroll).abs() < 0.01,
            "the same drag must scroll the box the same: physical {physical_scroll}, scripted \
             {scripted_scroll}"
        );
        for (name, window) in [("physical", &physical), ("scripted", &scripted)] {
            assert!(
                window.get_scrollbar_drag_state().is_none(),
                "{name}: the release lets go of the thumb"
            );
            assert!(
                !window.get_current_window_state().mouse_state.left_down,
                "{name}: the release clears the button the press latched"
            );
        }
    }

    /// Sample the RGBA of the last rendered frame at physical pixel (x, y).
    #[cfg(feature = "cpurender")]
    fn sample_px(window: &HeadlessWindow, x: u32, y: u32) -> Option<[u8; 4]> {
        pixel_of(window.cpu_backend.last_frame.as_ref()?, x, y)
    }

    /// One pixel of `pm`, RGBA.
    #[cfg(feature = "cpurender")]
    fn pixel_of(pm: &azul_layout::cpurender::AzulPixmap, x: u32, y: u32) -> Option<[u8; 4]> {
        let (w, h) = (pm.width(), pm.height());
        if x >= w || y >= h {
            return None;
        }
        let d = pm.data();
        let i = ((y * w + x) * 4) as usize;
        if i + 4 > d.len() {
            return None;
        }
        Some([d[i], d[i + 1], d[i + 2], d[i + 3]])
    }

    /// Writes the window's last frame to `/tmp/<name>.png` for visual inspection; best-effort no-op
    /// if unavailable.
    #[cfg(feature = "cpurender")]
    fn save_frame_png(window: &HeadlessWindow, name: &str) {
        if let Some(pm) = window.cpu_backend.last_frame.as_ref() {
            if let Ok(bytes) = pm.encode_png() {
                let _ = std::fs::write(format!("/tmp/{}.png", name), bytes);
            }
        }
    }

    /// Count pixels (and the max per-channel delta) that differ between two
    /// pixmaps. (usize::MAX, 255) if the dimensions differ.
    #[cfg(feature = "cpurender")]
    fn pixmap_diff(
        pa: &azul_layout::cpurender::AzulPixmap,
        pb: &azul_layout::cpurender::AzulPixmap,
    ) -> (usize, u8) {
        if pa.width() != pb.width() || pa.height() != pb.height() {
            return (usize::MAX, 255);
        }
        let (da, db) = (pa.data(), pb.data());
        let mut diff_px = 0usize;
        let mut max_d = 0u8;
        for (ca, cb) in da.chunks_exact(4).zip(db.chunks_exact(4)) {
            let d = (0..4)
                .map(|k| (ca[k] as i16 - cb[k] as i16).unsigned_abs() as u8)
                .max()
                .unwrap_or(0);
            if d > 0 {
                diff_px += 1;
                max_d = max_d.max(d);
            }
        }
        (diff_px, max_d)
    }

    /// Renders the window's current state as a full offset-aware reference frame
    /// (`render_display_list_damaged` over the full viewport).
    #[cfg(feature = "cpurender")]
    fn offset_aware_reference(w: &mut HeadlessWindow) -> azul_layout::cpurender::AzulPixmap {
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
        };
        let (pw, ph) = w
            .cpu_backend
            .last_frame
            .as_ref()
            .map(|p| (p.width(), p.height()))
            .unwrap_or((1, 1));
        let dpi = {
            let ws = w.common.current_window_state();
            ws.size.dpi as f32 / 96.0
        };
        let mut reference = azul_layout::cpurender::AzulPixmap::new(pw, ph).expect("ref pixmap");
        reference.fill(255, 255, 255, 255);
        let lw = w.common.layout_window.as_ref().unwrap();
        let dom = DomId { inner: 0 };
        let result = lw.layout_results.get(&dom).unwrap();
        let offsets = lw
            .scroll_manager
            .build_scroll_offset_map(dom, &result.scroll_id_to_node_id);
        // Include GPU value cache transforms and opacities so moved scrollbar thumbs match.
        let (gpu_transforms, gpu_opacities) =
            azul_layout::cpurender::extract_gpu_values(lw.gpu_state_manager.get_cache(dom), dom);
        let mut rs = azul_layout::cpurender::CpuRenderState::new(offsets)
            .with_system_style(lw.system_style.clone());
        rs.transforms = gpu_transforms;
        rs.opacities = gpu_opacities;
        let full_clip = LogicalRect {
            origin: LogicalPosition::new(0.0, 0.0),
            size: LogicalSize::new(pw as f32 / dpi, ph as f32 / dpi),
        };
        let _ = azul_layout::cpurender::render_display_list_damaged(
            &result.display_list,
            &mut reference,
            dpi,
            &w.common.renderer_resources,
            &lw.font_manager,
            &mut w.cpu_backend.glyph_cache,
            &rs,
            &[full_clip],
        );
        reference
    }

    /// Renders a scrolled state via both the incremental fast path (memmove + strip) and a full
    /// offset-aware render, asserting pixel equality and saving `/tmp/<tag>_{fast,full}.png`.
    #[cfg(feature = "cpurender")]
    fn assert_fast_matches_full_scroll(
        cb: azul_core::callbacks::LayoutCallbackType,
        dx: f32,
        dy: f32,
        tag: &str,
    ) -> FrameDamage {
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 100 })));
        let mut w = make_window_with(&state, cb);
        w.regenerate_layout().expect("initial layout");
        let node = w
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.layout_cache
                    .scroll_id_to_node_id
                    .values()
                    .next()
                    .copied()
            })
            .expect("scroll frame should exist");
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(dx, dy),
                size: LogicalSize::new(400.0, 3000.0),
            },
        };
        w.common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node, sp);
        // Incremental fast path.
        w.regenerate_layout().expect("scroll (fast)");
        let damage = w.cpu_backend.last_frame_damage.clone();
        save_frame_png(&w, &format!("{}_fast", tag));
        let fast = w
            .cpu_backend
            .last_frame
            .as_ref()
            .map(|p| p.clone_pixmap())
            .expect("fast frame");

        // Full offset-aware reference render of the viewport.
        let full = offset_aware_reference(&mut w);
        if let Ok(bytes) = full.encode_png() {
            let _ = std::fs::write(format!("/tmp/{}_full.png", tag), bytes);
        }

        let (diff_px, max_d) = pixmap_diff(&fast, &full);
        println!(
            "[harness] {tag}: fast-vs-full diff_px={diff_px} max_delta={max_d} (PNGs in \
             /tmp/{tag}_*.png)"
        );
        assert_eq!(
            diff_px, 0,
            "{tag}: fast-path scroll is NOT pixel-identical to a full re-render ({diff_px} px \
             differ, max channel delta {max_d}). The memmove produced a wrong frame — see \
             /tmp/{tag}_fast.png vs /tmp/{tag}_full.png",
        );
        damage
    }

    #[test]
    fn scroll_moves_content_not_just_scrollbar() {
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 20 })));
        let mut window = make_window_with(&state, harness_layout_scroll);
        window.regenerate_layout().expect("initial layout");
        #[cfg(feature = "cpurender")]
        let before_px = sample_px(&window, 50, 20);

        // Find the scroll frame's node (overflow:scroll should register one).
        let (n_scroll_nodes, scroll_node) = window
            .common
            .layout_window
            .as_ref()
            .map(|lw| {
                (
                    lw.layout_cache.scroll_id_to_node_id.len(),
                    lw.layout_cache
                        .scroll_id_to_node_id
                        .values()
                        .next()
                        .copied(),
                )
            })
            .unwrap_or((0, None));
        println!("[harness] scroll frames registered = {}", n_scroll_nodes);
        let node_id = match scroll_node {
            Some(n) => n,
            None => panic!(
                "overflow:scroll created NO scroll frame (scroll_id_to_node_id empty) — content \
                 {}px in a 100px container should be scrollable",
                20 * 30
            ),
        };

        // Scroll down by 30px (one row).
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(0.0, 30.0),
                size: LogicalSize::new(200.0, 600.0),
            },
        };
        window
            .common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node_id, sp);
        window.regenerate_layout().expect("scroll relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        println!("[harness] scroll damage = {:?}", damage);

        // Check rendered pixels directly (alternating 30px row colors) to confirm content actually
        // shifted rather than only moving the scrollbar.
        #[cfg(feature = "cpurender")]
        {
            let after_px = sample_px(&window, 50, 20);
            println!(
                "[harness] content px @ (50,20): before={:?} after={:?}",
                before_px, after_px
            );
            assert!(
                before_px.is_some() && after_px.is_some(),
                "no rendered pixmap to sample (before={:?} after={:?})",
                before_px,
                after_px
            );
            assert_ne!(
                before_px, after_px,
                "scroll did NOT change the content at (50,20) — content is FROZEN on scroll; only \
                 the scrollbar moved (damage={:?}). scroll_layer is dead code (§0.6) and content \
                 items don't shift in the display list.",
                damage
            );
        }
    }

    #[test]
    #[cfg(feature = "cpurender")]
    fn scroll_present_damage_larger_than_paint_damage() {
        // Paint damage covers only the newly exposed strip while present damage covers the full
        // scroll clip.
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 100 })));
        let mut window = make_window_with(&state, harness_layout_scroll);
        window.regenerate_layout().expect("initial layout");
        let node_id = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.layout_cache
                    .scroll_id_to_node_id
                    .values()
                    .next()
                    .copied()
            })
            .expect("scroll frame should exist");
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(0.0, 30.0),
                size: LogicalSize::new(400.0, 3000.0),
            },
        };
        window
            .common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node_id, sp);
        window.regenerate_layout().expect("scroll");

        let paint = damage_area(&window.cpu_backend.last_frame_damage);
        let present = damage_area(&window.cpu_backend.last_present_damage);
        println!("[harness] paint={:?} present={:?}", paint, present);
        let (paint, present) = (
            paint.expect("paint finite"),
            present.expect("present finite"),
        );
        // Paint stays a strip; present covers the ~188x100 clip; present > paint.
        assert!(
            paint <= 10_000.0,
            "paint damage should be a strip, got {paint}px"
        );
        assert!(
            present >= 18_000.0,
            "present damage should cover the full ~188x100 clip, got {present}px"
        );
        assert!(
            present > paint,
            "present ({present}) must exceed paint ({paint})"
        );
    }

    #[test]
    fn scroll_repaint_pixels_is_strip() {
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 100 })));
        let mut window = make_window_with(&state, harness_layout_scroll);
        window.regenerate_layout().expect("initial layout");
        let node_id = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.layout_cache
                    .scroll_id_to_node_id
                    .values()
                    .next()
                    .copied()
            })
            .expect("scroll frame should exist");

        // Scroll down 30px (one row) in the 200x100 viewport.
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(0.0, 30.0),
                size: LogicalSize::new(200.0, 3000.0),
            },
        };
        window
            .common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node_id, sp);
        window.regenerate_layout().expect("scroll relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        let pixels = damage_area(&damage);
        println!(
            "[harness] scroll repaint pixels = {:?} damage = {:?}",
            pixels, damage
        );

        // Count repainted pixels: scrolling a 200x100 viewport by 30px should repaint only a ~30px
        // strip plus the scrollbar (~6.8k px), not the full ~20k px viewport.
        match pixels {
            Some(px) => assert!(
                px <= 10_000.0,
                "scroll repainted {} px — should be a ~30px strip + scrollbar (~6.8k px), not the \
                 full viewport (~20k px = m×n). Wire scroll_layer pixel-shift (#14). damage={:?}",
                px,
                damage
            ),
            None => panic!(
                "scroll produced Full damage — worse than full-viewport. damage={:?}",
                damage
            ),
        }
    }

    #[test]
    fn scroll_diagonal_pan_two_strips() {
        // Diagonal scroll on both axes must repaint an L-shape (bottom + right strips) via the
        // single-pass 2-D shift rather than a full-clip repaint.
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 100 })));
        let mut window = make_window_with(&state, harness_layout_scroll_2d);
        window.regenerate_layout().expect("initial layout");
        #[cfg(feature = "cpurender")]
        let before_px = sample_px(&window, 50, 20);
        let node_id = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.layout_cache
                    .scroll_id_to_node_id
                    .values()
                    .next()
                    .copied()
            })
            .expect("2-axis scroll frame should exist");

        // Pan down-right: 20px right + 30px down (one row).
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(20.0, 30.0),
                size: LogicalSize::new(400.0, 3000.0),
            },
        };
        window
            .common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node_id, sp);
        window.regenerate_layout().expect("scroll relayout");
        let damage = window.cpu_backend.last_frame_damage.clone();
        let pixels = damage_area(&damage);
        println!(
            "[harness] diagonal pan pixels = {:?} damage = {:?}",
            pixels, damage
        );

        // L-shape paint area (two strips + scrollbars) must stay well below the ~17-20k full
        // viewport.
        match pixels {
            Some(px) => assert!(
                px > 0.0 && px <= 12_000.0,
                "diagonal pan repainted {} px — expected a thin L-shape (two strips + \
                 scrollbars), not a full-clip repaint. damage={:?}",
                px,
                damage
            ),
            None => panic!("diagonal pan produced Full damage. damage={:?}", damage),
        }

        // The damage must contain at least TWO content strips (one per axis) — a
        // single strip would mean only one axis actually scrolled.
        if let FrameDamage::Rects(rs) = &damage {
            let content_strips = rs
                .iter()
                .filter(|r| r.size.width > 20.0 && r.size.height > 20.0)
                .count();
            assert!(
                content_strips >= 2,
                "diagonal pan must expose TWO content strips (bottom + right), got {} sizeable \
                 rects in {:?}",
                content_strips,
                damage
            );
        }

        // Verify content moved (row color at a fixed pixel flips across the 30px vertical pan).
        #[cfg(feature = "cpurender")]
        {
            let after_px = sample_px(&window, 50, 20);
            assert!(before_px.is_some() && after_px.is_some());
            assert_ne!(
                before_px, after_px,
                "diagonal pan did not move content at (50,20) — before={:?} after={:?}",
                before_px, after_px
            );
        }
    }

    // PNG visual tests verifying the scroll fast path (memmove + strip repaint) is byte-identical
    // to a full re-render.
    #[test]
    #[cfg(feature = "cpurender")]
    fn png_scroll_vertical_fast_matches_full_render() {
        let damage =
            assert_fast_matches_full_scroll(harness_layout_scroll, 0.0, 30.0, "scroll_vert");
        // It really took the fast path (a strip), not a full clip repaint.
        match damage_area(&damage) {
            Some(px) => assert!(
                px <= 10_000.0,
                "vertical scroll should be a thin strip via the fast path, got {px}px {:?}",
                damage
            ),
            None => panic!("vertical scroll produced Full damage: {:?}", damage),
        }
    }

    #[test]
    #[cfg(feature = "cpurender")]
    fn png_scroll_diagonal_fast_matches_full_render() {
        let damage =
            assert_fast_matches_full_scroll(harness_layout_scroll_2d, 20.0, 30.0, "scroll_diag");
        match damage_area(&damage) {
            Some(px) => assert!(
                px <= 12_000.0,
                "diagonal pan should be two strips via the fast path, got {px}px {:?}",
                damage
            ),
            None => panic!("diagonal pan produced Full damage: {:?}", damage),
        }
    }

    #[test]
    #[cfg(feature = "cpurender")]
    fn png_scroll_compositor_full_render_applies_offset() {
        // Verify the compositor full-render path (render_layers) applies scroll offsets at a 30px
        // scroll against the offset-aware reference.
        use azul_core::{
            dom::DomId,
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            hit_test::ScrollPosition,
        };

        let state = Arc::new(RefCell::new(RefAny::new(ScrollTestState { n_items: 100 })));
        let mut w = make_window_with(&state, harness_layout_scroll);
        w.regenerate_layout().expect("initial");
        let node = w
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.layout_cache
                    .scroll_id_to_node_id
                    .values()
                    .next()
                    .copied()
            })
            .expect("scroll frame");
        let sp = ScrollPosition {
            parent_rect: LogicalRect {
                origin: LogicalPosition::new(8.0, 8.0),
                size: LogicalSize::new(200.0, 100.0),
            },
            children_rect: LogicalRect {
                origin: LogicalPosition::new(0.0, 30.0),
                size: LogicalSize::new(400.0, 3000.0),
            },
        };
        w.common
            .layout_window
            .as_mut()
            .unwrap()
            .set_scroll_position(DomId { inner: 0 }, node, sp);
        w.regenerate_layout().expect("scroll (incremental)");
        // Force the full compositor path for the next frame at the same offset.
        w.cpu_backend.previous_display_list = None;
        w.regenerate_layout().expect("compositor full");
        save_frame_png(&w, "scroll_compositor_full");
        let comp = w
            .cpu_backend
            .last_frame
            .as_ref()
            .map(|p| p.clone_pixmap())
            .expect("compositor frame");
        let reference = offset_aware_reference(&mut w);
        let (diff_px, max_d) = pixmap_diff(&comp, &reference);
        println!(
            "[harness] compositor-full vs offset-aware reference: diff_px={diff_px} max={max_d}"
        );
        // Allow small AA/compositing path tolerance (~18k px mismatch if offsets are omitted).
        assert!(
            diff_px < 200,
            "compositor full-render does not apply the scroll offset (diff {diff_px}px, max delta \
             {max_d}) — see /tmp/scroll_compositor_full.png",
        );
    }

    #[test]
    fn test_stub_window_close() {
        let mut window = make_stub();
        window.close();
        assert!(!window.is_open());
    }

    #[test]
    fn test_stub_event_injection() {
        let mut window = make_stub();

        assert!(window.poll_event().is_none());

        window.inject_event(HeadlessEvent::MouseMove { x: 100.0, y: 200.0 });
        window.inject_event(HeadlessEvent::Close);

        assert!(matches!(
            window.poll_event(),
            Some(HeadlessEvent::MouseMove { .. })
        ));
        assert!(matches!(window.poll_event(), Some(HeadlessEvent::Close)));
        assert!(window.poll_event().is_none());
    }

    #[test]
    fn test_stub_timer_management() {
        let mut window = make_stub();
        assert!(!window.has_active_timers());

        let get_time = azul_core::task::GetSystemTimeCallback {
            cb: azul_core::task::get_system_time_libstd,
        };
        let timer = azul_layout::timer::Timer::create(
            RefAny::new(()),
            test_timer_callback as azul_layout::timer::TimerCallbackType,
            get_time,
        );
        window.start_timer(1, timer);
        assert!(window.has_active_timers());

        window.stop_timer(1);
        assert!(!window.has_active_timers());
    }

    #[test]
    fn test_stub_window_create_queue() {
        let mut window = make_stub();
        assert_eq!(window.pending_window_count(), 0);

        window.queue_window_create(WindowCreateOptions::default());
        assert_eq!(window.pending_window_count(), 1);
    }

    #[test]
    fn test_cpu_backend_creation() {
        let backend = CpuBackend::new();
        let results = backend
            .hit_tester
            .hit_test(azul_core::geom::LogicalPosition { x: 0.0, y: 0.0 });
        assert!(results.is_empty());
    }

    extern "C" fn test_timer_callback(
        _data: RefAny,
        _info: azul_layout::timer::TimerCallbackInfo,
    ) -> azul_core::callbacks::TimerCallbackReturn {
        azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
    }

    // Idle-CPU laws: animation culling, frame requests, idle timers
    // (`tests/idle_cpu.rs`).
    mod idle_cpu;

    // AZ_E2E / AZ_DEBUG host coverage (`tests/e2e_host.rs`).
    mod e2e_host;

    // A drag and a double click at the top of the window (`tests/the_top_of_a_window_moves_and_zooms_it.rs`).
    mod the_top_of_a_window_moves_and_zooms_it;

    // Permission-bearing node subscription under its own node id (`tests/permission_probe.rs`).
    mod permission_probe;

    // A Linux window draws its own menu bar, on GNOME too (`tests/a_window_on_gnome_shows_its_menu_bar.rs`).
    #[cfg(target_os = "linux")]
    mod a_window_on_gnome_shows_its_menu_bar;

    // Native command keystroke dispatch (`tests/shortcut_keys.rs`).
    mod shortcut_keys;

    // Space / Enter press a focused control as a pointer does
    // (`tests/keyboard_press.rs`).
    mod keyboard_press;

    // What an app hears from a text area is the text that stands in it, on every line
    // (`tests/a_text_area_tells_its_app_the_text_it_shows.rs`).
    mod a_text_area_tells_its_app_the_text_it_shows;

    // Down in a field of one line, Backspace in an empty one: the app hears the keys the caret has no
    // use for (`tests/a_field_hands_on_the_keys_it_has_no_use_for.rs`).
    mod a_field_hands_on_the_keys_it_has_no_use_for;

    // What a phone's keyboard composes is the person's text (`tests/a_phones_keyboard_writes_into_the_field.rs`).
    mod a_phones_keyboard_writes_into_the_field;

    // A step of an input method and a locked pointer's motion: told once, when it happens, and readable
    // (`tests/an_app_hears_what_happens_once.rs`).
    mod an_app_hears_what_happens_once;

    // Two windows of an app both hear of a gamepad or a HID device (`tests/the_reports_of_the_devices_reach_every_window.rs`).
    mod the_reports_of_the_devices_reach_every_window;

    // FocusIn and FocusOut reach the boxes around a field (`tests/a_box_hears_the_focus_of_what_is_inside_it.rs`).
    mod a_box_hears_the_focus_of_what_is_inside_it;

    // The system's BACK is one step in the app (`tests/one_back_is_one_step.rs`).
    mod one_back_is_one_step;

    // Request resume window rebuilds via screen-reader presses (`tests/request_resumes.rs`).
    #[cfg(feature = "a11y")]
    mod request_resumes;

    // Headless `<webview>` creation, placement, and sign-in redirect callback (`tests/webview_sign_in.rs`).
    mod webview_sign_in;

    // Stopping a background thread never waits for it on the UI thread, and its last
    // write-back still runs (`tests/thread_stop.rs`).
    mod thread_stop;

    // A node with `autofocus` takes the focus when it mounts, also when its window opens
    // (`tests/autofocus.rs`).
    mod autofocus;

    // The keyboard that was up for a text field goes down when a rebuild removes the field
    // (`tests/a_field_that_goes_with_a_rebuild_takes_the_keyboard_with_it.rs`).
    mod a_field_that_goes_with_a_rebuild_takes_the_keyboard_with_it;

    // A click that rebuilds the page lays it out once (`tests/click_cost.rs`).
    mod click_cost;

    // Stationary press near a scroll edge stays a click without autoscrolling (`tests/a_press_on_text_at_the_edge_of_a_scrolling_box_is_a_click.rs`).
    mod a_press_on_text_at_the_edge_of_a_scrolling_box_is_a_click;

    // A tap clicks once, a finger that scrolls or that the system takes away clicks nothing, on every system with a touch
    // screen (`tests/the_first_finger_is_the_mouse_of_its_window.rs`).
    mod the_first_finger_is_the_mouse_of_its_window;

    // A finger pulls a list along and lets it roll (`tests/a_finger_scrolls_the_box_under_it.rs`).
    mod a_finger_scrolls_the_box_under_it;

    // The window's tooltip opens once, stays while the pointer moves inside its element and goes when
    // it has left (`tests/a_tooltip_stays_while_the_pointer_is_on_its_element.rs`).
    mod a_tooltip_stays_while_the_pointer_is_on_its_element;

    // A lock or a sleep is told before the first frame after it
    // (`tests/an_app_hears_of_a_suspension_before_its_next_frame.rs`).
    mod an_app_hears_of_a_suspension_before_its_next_frame;

    // How long another app has been in front of this one (`tests/an_app_knows_how_long_another_one_is_in_front.rs`).
    mod an_app_knows_how_long_another_one_is_in_front;

    // An app on a phone knows whether the person is at it (`tests/an_app_on_a_phone_knows_whether_it_is_in_front.rs`).
    mod an_app_on_a_phone_knows_whether_it_is_in_front;

    // An idle page asks for no frame in ten seconds, a page with a caret only for its blinks
    // (`tests/an_idle_page_asks_for_no_frame_and_a_caret_only_for_its_blinks.rs`).
    mod an_idle_page_asks_for_no_frame_and_a_caret_only_for_its_blinks;

    // A layout pass names who asked for it: the first request since the last pass, as `file:line`
    // in the startup timeline (`tests/a_layout_pass_names_who_asked_for_it.rs`, E76).
    mod a_layout_pass_names_who_asked_for_it;

    // A start lays the page out once, and no event that nothing answered lays it out again
    // (`tests/a_start_lays_the_page_out_once_and_no_unasked_event_lays_it_out_again.rs`, E76).
    mod a_start_lays_the_page_out_once_and_no_unasked_event_lays_it_out_again;

    // A window of compact height (a phone held sideways) starts with the tab content folded; what the app started with or a
    // person chose holds for the session
    // (`tests/a_window_of_compact_height_starts_with_the_bands_folded.rs`).
    mod a_window_of_compact_height_starts_with_the_bands_folded;

    // A layout pass names the exit it took and why it did not take the cheaper ones: the
    // timeline's `layout_exit` line (`tests/a_pass_names_the_exit_it_took_and_why_not_the_others.rs`,
    // E78).
    mod a_pass_names_the_exit_it_took_and_why_not_the_others;

    // What a rebuild that changed one node costs, by what it changed: the table of E78
    // (`tests/the_cost_of_one_changed_node_by_what_it_changed.rs`).
    mod the_cost_of_one_changed_node_by_what_it_changed;

    // A rebuild that comes with a change of the window's environment (the bars of a phone, the
    // keyboard, a few pixels of height) leaves what the full path leaves, and is reconciled before
    // it is styled where no node reads the environment
    // (`tests/a_rebuild_that_comes_with_the_window_environment_leaves_what_the_full_path_leaves.rs`, E78).
    mod a_rebuild_that_comes_with_the_window_environment_leaves_what_the_full_path_leaves;

    // A popup that opens after the first layout is laid out by the passes that follow its opening,
    // whatever exit they take (`tests/a_popup_that_opens_after_the_first_layout_is_laid_out.rs`, E78).
    mod a_popup_that_opens_after_the_first_layout_is_laid_out;

    // In a scripted run a dialog's fade goes on with the clock of the script, and the window it hangs from is not at rest
    // before it is over (`tests/a_dialog_follows_the_clock_of_the_script.rs`).
    mod a_dialog_follows_the_clock_of_the_script;

    // A popup is in the picture of the window that opened it. The screenshot of a desktop window holds the sheet that is
    // open, and a list that hangs off the sheet, and it holds the sheet at the density of the window. It does not hold a
    // sheet that closed (`tests/a_popup_is_in_the_picture_of_its_window.rs`).
    #[cfg(all(
        feature = "cpurender",
        any(feature = "debug-server", feature = "e2e-scripting")
    ))]
    mod a_popup_is_in_the_picture_of_its_window;

    // A file drop is one event, a drag move one hover, however many passes they cost
    // (`tests/file_drop.rs`).
    mod file_drop;

    // A layout pass rebuilds the CPU hit tester once (`tests/one_hit_tester.rs`).
    mod one_hit_tester;

    // A rebuild that only adds or changes a context menu opens the new menu
    // (`tests/context_menu_rebuild.rs`).
    mod context_menu_rebuild;

    // The menu of a right click opens at the pointer, the menu of a node where the node is on
    // the screen (`tests/a_menu_opens_where_it_was_asked_for.rs`).
    mod a_menu_opens_where_it_was_asked_for;

    // An app that copies hears what became of it, once, in its window
    // (`tests/an_app_hears_what_became_of_its_copy.rs`).
    mod an_app_hears_what_became_of_its_copy;

    // A context menu's item counts into the model a rebuild's merge kept
    // (`tests/dataset_merge_repoint.rs`).
    mod dataset_merge_repoint;

    // Every holder of a node's data is re-pointed by a rebuild's merge
    // (`tests/every_holder_of_a_nodes_data_is_repointed.rs`).
    mod every_holder_of_a_nodes_data_is_repointed;

    // A scroll easing is moved by the frame of the window, on the engine's clock: a scripted tick and a turn of the loop
    // move it (`tests/a_scroll_easing_moves_with_the_clock_of_the_window.rs`, E129).
    mod a_scroll_easing_moves_with_the_clock_of_the_window;

    // A block of the rich text editor that becomes another element keeps the caret: a mark typed at its start, a button
    // of a ribbon, Tab (`tests/an_editor_keeps_its_caret_when_a_block_changes_its_kind.rs`).
    mod an_editor_keeps_its_caret_when_a_block_changes_its_kind;

    // What a person types fast, writes over several lines, undoes, cuts and copies by a button is in the app at once
    // (`tests/an_editor_loses_no_text.rs`).
    mod an_editor_loses_no_text;

    // Video tiles: ChangeNodeImage updates only ImageRef in place without running layout or
    // rebuilding the display list; offscreen tiles request no frame.

    /// A 120x80 frame of one color matching the tile's size.
    fn tile_frame(rgba: [u8; 4]) -> azul_core::resources::ImageRef {
        use azul_core::resources::{ImageRef, RawImage, RawImageData, RawImageFormat};
        ImageRef::new_rawimage(RawImage {
            pixels: RawImageData::U8(rgba.repeat(120 * 80).into()),
            width: 120,
            height: 80,
            premultiplied_alpha: true,
            data_format: RawImageFormat::RGBA8,
            tag: Vec::new().into(),
        })
        .expect("a well-formed frame")
    }

    /// A 120x80 image tile with class `class`.
    fn video_tile(class: &str) -> Dom {
        Dom::create_image(tile_frame([10, 20, 30, 255]))
            .with_ids_and_classes(vec![azul_core::dom::IdOrClass::Class(class.into())].into())
            .with_css("display: block; width: 120px; height: 80px; margin-bottom: 40px;")
    }

    /// Two tiles, `tile-a` above `tile-b`, 40 px apart; `tile-far` 1000 px
    /// further down, below the bottom of any window the tests open.
    extern "C" fn video_tiles_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body()
            .with_css("margin: 0;")
            .with_child(video_tile("tile-a"))
            .with_child(video_tile("tile-b"))
            .with_child(Dom::create_div().with_css("height: 1000px;"))
            .with_child(video_tile("tile-far"))
    }

    /// A 200x100 scroll box holding a 150 px spacer and then `tile-scrolled`:
    /// the tile (y 150..230) is inside the 300 px window but below the fold
    /// of its box.
    extern "C" fn scrolled_tile_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body().with_css("margin: 0;").with_child(
            Dom::create_div()
                .with_css("width: 200px; height: 100px; overflow-y: scroll;")
                .with_child(Dom::create_div().with_css("height: 150px;"))
                .with_child(video_tile("tile-scrolled")),
        )
    }

    /// The DOM node carrying `class` in the root DOM.
    fn node_of_class(window: &HeadlessWindow, class: &str) -> azul_core::dom::NodeId {
        use azul_core::dom::{DomId, IdOrClass};
        let lw = window.common.layout_window.as_ref().expect("layout window");
        let dom = lw
            .layout_results
            .get(&DomId { inner: 0 })
            .expect("root dom");
        let index = dom
            .styled_dom
            .node_data
            .as_container()
            .internal
            .iter()
            .position(|d| {
                d.get_ids_and_classes()
                    .iter()
                    .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == class))
            })
            .expect("a node with the class");
        azul_core::dom::NodeId::new(index)
    }

    /// What a capture writeback does with a new frame: `change_node_image`
    /// on the tile. Returns the tier the pass reports.
    fn push_tile_frame(
        window: &mut HeadlessWindow,
        class: &str,
        rgba: [u8; 4],
    ) -> azul_core::events::ProcessEventResult {
        use azul_layout::callbacks::CallbackChange;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let node_id = node_of_class(window, class);
        PlatformWindow::apply_user_change(
            window,
            &CallbackChange::ChangeNodeImage {
                dom_id: azul_core::dom::DomId { inner: 0 },
                node_id,
                image: tile_frame(rgba),
                update_type: azul_core::resources::UpdateImageType::Content,
                dirty_rect: None,
            },
        )
    }

    /// A settled window over `layout`, with its frame counters zeroed.
    fn settled_tile_window(
        layout: azul_core::callbacks::LayoutCallbackType,
    ) -> HeadlessWindow {
        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        // A new window is born owing a rebuild. The frame path consumes that
        // request; the direct calls above do not, so the first frame under
        // test would rebuild the DOM for it.
        let _ = window.common.take_regeneration();
        window
            .common
            .layout_window
            .as_mut()
            .expect("layout window")
            .frame_report
            .reset_counters();
        window
    }

    fn frame_report(window: &HeadlessWindow) -> azul_layout::window::FrameReport {
        window
            .common
            .layout_window
            .as_ref()
            .expect("layout window")
            .frame_report
            .clone()
    }

    /// The bounding box of a frame's damage rects (`None` for no damage or a
    /// full repaint).
    fn damage_bounds(d: &FrameDamage) -> Option<azul_core::geom::LogicalRect> {
        let FrameDamage::Rects(rects) = d else {
            return None;
        };
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for r in rects {
            x0 = x0.min(r.origin.x);
            y0 = y0.min(r.origin.y);
            x1 = x1.max(r.origin.x + r.size.width);
            y1 = y1.max(r.origin.y + r.size.height);
        }
        (x1 > x0 && y1 > y0).then(|| {
            azul_core::geom::LogicalRect::new(
                azul_core::geom::LogicalPosition::new(x0, y0),
                azul_core::geom::LogicalSize::new(x1 - x0, y1 - y0),
            )
        })
    }

    fn assert_rect_close(
        got: azul_core::geom::LogicalRect,
        want: azul_core::geom::LogicalRect,
        what: &str,
    ) {
        let close = |a: f32, b: f32| (a - b).abs() <= 1.0;
        assert!(
            close(got.origin.x, want.origin.x)
                && close(got.origin.y, want.origin.y)
                && close(got.size.width, want.size.width)
                && close(got.size.height, want.size.height),
            "{what}: damage {got:?}, tile {want:?}"
        );
    }

    #[cfg(feature = "cpurender")]
    #[test]
    fn a_video_frame_on_a_tile_runs_no_layout_and_rebuilds_no_display_list() {
        use azul_core::events::ProcessEventResult;

        let mut window = settled_tile_window(video_tiles_layout);
        let tier = push_tile_frame(&mut window, "tile-a", [200, 40, 40, 255]);
        assert_eq!(
            tier,
            ProcessEventResult::ShouldReRenderCurrentWindow,
            "a same-size frame is a repaint, nothing more"
        );
        assert!(
            !window.common.display_list_dirty,
            "the display list was patched in place: a dirty flag makes the next frame rebuild \
             it from the layout tree (and send webrender a full transaction)"
        );
        window.service_frame(tier);
        let report = frame_report(&window);
        assert_eq!(report.layout_passes, 0, "a video frame re-ran layout");
        assert_eq!(report.dl_rebuilds, 0, "a video frame rebuilt the display list");
        assert_eq!(report.frames_since_reset, 1, "and one frame was painted");
    }

    /// Verifies that a pure repaint (pointer move without visual changes, tween GPU update, or
    /// `request_repaint`) skips layout.
    #[cfg(feature = "cpurender")]
    #[test]
    fn a_repaint_with_nothing_changed_runs_no_layout() {
        use azul_core::events::ProcessEventResult;

        let mut window = settled_tile_window(video_tiles_layout);
        window.service_frame(ProcessEventResult::ShouldReRenderCurrentWindow);
        let report = frame_report(&window);
        assert_eq!(report.layout_passes, 0, "a repaint re-ran layout");
        assert_eq!(report.dl_rebuilds, 0, "a repaint rebuilt the display list");
        assert_eq!(report.frames_since_reset, 1, "and one frame was painted");
    }

    #[cfg(feature = "cpurender")]
    #[test]
    fn a_video_frame_damages_exactly_its_tile() {
        let mut window = settled_tile_window(video_tiles_layout);
        let tile = rects_by_class(&window, "tile-a")[0];
        let tier = push_tile_frame(&mut window, "tile-a", [200, 40, 40, 255]);
        window.service_frame(tier);
        let damage = window.cpu_backend.last_frame_damage.clone();
        let bounds = damage_bounds(&damage)
            .unwrap_or_else(|| panic!("a tile frame damages a rect, not {damage:?}"));
        assert_rect_close(bounds, tile, "one tile's frame");
    }

    #[cfg(feature = "cpurender")]
    #[test]
    fn two_tiles_updating_in_one_tick_damage_two_rects_not_the_window() {
        let mut window = settled_tile_window(video_tiles_layout);
        let a = rects_by_class(&window, "tile-a")[0];
        let b = rects_by_class(&window, "tile-b")[0];
        let tier = push_tile_frame(&mut window, "tile-a", [200, 40, 40, 255])
            .max(push_tile_frame(&mut window, "tile-b", [40, 200, 40, 255]));
        window.service_frame(tier);
        let FrameDamage::Rects(rects) = window.cpu_backend.last_frame_damage.clone() else {
            panic!("two tiles damage two rects, not the whole window");
        };
        assert_eq!(rects.len(), 2, "one rect per tile: {rects:?}");
        let mut got: Vec<azul_core::geom::LogicalRect> = rects.clone();
        got.sort_by(|p, q| p.origin.y.total_cmp(&q.origin.y));
        assert_rect_close(got[0], a, "the upper tile");
        assert_rect_close(got[1], b, "the lower tile");
        let report = frame_report(&window);
        assert_eq!(report.layout_passes, 0);
        assert_eq!(report.dl_rebuilds, 0);
    }

    #[cfg(feature = "cpurender")]
    #[test]
    fn a_video_frame_on_a_tile_below_the_window_requests_no_frame() {
        use azul_core::events::ProcessEventResult;

        let mut window = settled_tile_window(video_tiles_layout);
        let tier = push_tile_frame(&mut window, "tile-far", [200, 40, 40, 255]);
        assert_eq!(
            tier,
            ProcessEventResult::DoNothing,
            "a tile 1000 px below a 300 px window shows nothing: no frame"
        );
        // The frame is kept: scrolled into view, the tile shows it.
        let node = node_of_class(&window, "tile-far");
        let lw = window.common.layout_window.as_ref().expect("layout window");
        assert!(
            lw.content_overlay
                .image_for_node(azul_core::dom::DomId { inner: 0 }, node)
                .is_some(),
            "the hidden tile still holds its newest frame"
        );
    }

    #[cfg(feature = "cpurender")]
    #[test]
    fn a_video_frame_on_a_tile_scrolled_out_of_its_box_requests_no_frame() {
        use azul_core::events::ProcessEventResult;

        let mut window = settled_tile_window(scrolled_tile_layout);
        let tier = push_tile_frame(&mut window, "tile-scrolled", [200, 40, 40, 255]);
        assert_eq!(
            tier,
            ProcessEventResult::DoNothing,
            "a tile below the fold of its 100 px scroll box shows nothing: no frame"
        );
    }

    #[cfg(feature = "cpurender")]
    #[test]
    fn a_video_frame_on_a_minimized_window_requests_no_frame() {
        use azul_core::events::ProcessEventResult;

        let mut window = settled_tile_window(video_tiles_layout);
        window
            .common
            .layout_window
            .as_mut()
            .expect("layout window")
            .current_window_state
            .flags
            .frame = azul_core::window::WindowFrame::Minimized;
        let tier = push_tile_frame(&mut window, "tile-a", [200, 40, 40, 255]);
        assert_eq!(tier, ProcessEventResult::DoNothing);
    }

    // Node-owned background workers must be signaled to stop when their owning node unmounts and
    // reaped on the next frame.

    #[derive(Debug, Default)]
    struct WorkerProbe {
        started: core::sync::atomic::AtomicBool,
        told_to_stop: core::sync::atomic::AtomicBool,
    }

    #[derive(Debug, Clone)]
    struct WorkerHost {
        show: bool,
        probe: Arc<WorkerProbe>,
    }

    #[derive(Debug, Clone)]
    struct WorkerNode {
        probe: Arc<WorkerProbe>,
    }

    /// A capture-style loop: runs until it is told to stop. Bounded (4 s),
    /// so an engine that never tells it fails the test instead of leaking it.
    extern "C" fn probe_worker(
        mut init: RefAny,
        _sender: azul_layout::thread::ThreadSender,
        recv: azul_core::task::ThreadReceiver,
    ) {
        use core::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        use azul_core::task::ThreadSendMsg;

        let Some(probe) = init.downcast_ref::<WorkerNode>().map(|n| n.probe.clone()) else {
            return;
        };
        probe.started.store(true, Ordering::SeqCst);
        // The window's messages - a `Tick` per frame, then `TerminateThread` -
        // come down the channel inside the receiver: wait on it up to the
        // deadline, instead of polling it every 2 ms.
        let Ok(inner) = recv.ptr.lock() else {
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            match inner.ptr.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(ThreadSendMsg::TerminateThread) => {
                    probe.told_to_stop.store(true, Ordering::SeqCst);
                    return;
                }
                // A frame's `Tick`: keep waiting.
                Ok(_) => {}
                // The deadline passed, or the window dropped the thread untold.
                Err(_) => return,
            }
        }
    }

    /// The node's `AfterMount`: start its worker, like every capture widget.
    extern "C" fn start_probe_worker(
        mut data: RefAny,
        mut info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        use azul_layout::thread::{Thread, ThreadCallback};

        let Some(node) = data.downcast_ref::<WorkerNode>().map(|n| (*n).clone()) else {
            return azul_core::callbacks::Update::DoNothing;
        };
        let thread = Thread::create(
            RefAny::new(node),
            data.clone(),
            ThreadCallback::new(probe_worker),
        );
        info.add_thread(azul_core::task::ThreadId::unique(), thread);
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn worker_host_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            dom::{ComponentEventFilter, EventFilter},
        };
        let host = data
            .downcast_ref::<WorkerHost>()
            .map(|h| (*h).clone())
            .expect("worker host");
        let body = Dom::create_body().with_child(Dom::create_div().with_css("height: 10px;"));
        if !host.show {
            return body;
        }
        body.with_child(
            Dom::create_div().with_css("height: 20px;").with_callbacks(
                vec![CoreCallbackData {
                    event: EventFilter::Component(ComponentEventFilter::AfterMount),
                    callback: CoreCallback {
                        cb: start_probe_worker as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                    refany: RefAny::new(WorkerNode {
                        probe: host.probe.clone(),
                    }),
                }]
                .into(),
            ),
        )
    }

    fn window_thread_ids(window: &HeadlessWindow) -> Vec<azul_core::task::ThreadId> {
        window
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.threads.keys().copied().collect())
            .unwrap_or_default()
    }

    #[test]
    fn the_worker_of_a_node_that_unmounts_is_told_to_stop_and_is_gone_after_a_frame() {
        use core::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        use crate::desktop::shell2::common::event::PlatformWindow;

        let probe = Arc::new(WorkerProbe::default());
        let state = Arc::new(RefCell::new(RefAny::new(WorkerHost {
            show: true,
            probe: probe.clone(),
        })));
        let mut window = make_window_sized(&state, worker_host_layout, 200.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        let started = window_thread_ids(&window);
        assert_eq!(started.len(), 1, "AfterMount starts the node's worker");
        let tid = started[0];
        assert!(
            window
                .common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.thread_owners.owner(&tid))
                .is_some(),
            "a worker the node's own AfterMount started belongs to that node"
        );
        assert!(window.thread_poll_timer_running);

        // The next DOM drops the node.
        {
            let mut g = state.borrow_mut();
            let r: &mut RefAny = &mut g;
            if let Some(mut host) = r.downcast_mut::<WorkerHost>() {
                host.show = false;
            };
        }
        window.regenerate_layout().expect("the node unmounts");

        let deadline = Instant::now() + Duration::from_secs(2);
        while !probe.told_to_stop.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            probe.told_to_stop.load(Ordering::SeqCst),
            "the unmount must tell the node's worker to stop (it ran on: started = {})",
            probe.started.load(Ordering::SeqCst)
        );

        // Once the worker has returned, ONE frame of thread polling removes it.
        let finished = |w: &HeadlessWindow| {
            w.common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.threads.get(&tid))
                .is_none_or(|t| t.ptr.lock().map_or(true, |inner| inner.is_finished()))
        };
        while !finished(&window) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(finished(&window), "the worker returns once it is told to stop");
        let _ = window.invoke_thread_callbacks();
        assert!(
            window_thread_ids(&window).is_empty(),
            "the stopped worker of the unmounted node is gone after a frame"
        );
        assert_eq!(
            window
                .common
                .layout_window
                .as_ref()
                .map(|lw| lw.thread_owners.orphan_count()),
            Some(0),
            "the retired orphan is forgotten"
        );
        assert!(
            !window.thread_poll_timer_running,
            "no thread left, so the thread poll stops (an idle window polls nothing)"
        );
    }

    // Node-owned timers started in lifecycle callbacks (via `managers::thread_owner`) must stop
    // when their owning node unmounts.

    /// The id the node's `AfterMount` starts its timer under.
    const NODE_SWEEP_TIMER: usize = 0x7_3EE9;
    /// A timer of the app's, started outside any node's lifecycle.
    const APP_TIMER: usize = 0x7_A990;

    #[derive(Debug, Clone)]
    struct SweepHost {
        show: bool,
    }

    extern "C" fn sweep_tick(
        _data: RefAny,
        _info: azul_layout::timer::TimerCallbackInfo,
    ) -> azul_core::callbacks::TimerCallbackReturn {
        azul_core::callbacks::TimerCallbackReturn {
            should_update: azul_core::callbacks::Update::DoNothing,
            should_terminate: azul_core::task::TerminateTimer::Continue,
        }
    }

    fn sweep_timer(
        get_system_time_fn: azul_core::task::GetSystemTimeCallback,
    ) -> azul_layout::timer::Timer {
        use azul_core::task::{Duration, SystemTimeDiff};
        azul_layout::timer::Timer::create(
            RefAny::new(()),
            azul_layout::timer::TimerCallback::create(sweep_tick),
            get_system_time_fn,
        )
        .with_interval(Duration::System(SystemTimeDiff::from_millis(250)))
    }

    /// The node's `AfterMount`: start its periodic sweep, like the map does.
    extern "C" fn start_node_sweep(
        _data: RefAny,
        mut info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        let timer = sweep_timer(info.get_system_time_fn());
        info.add_timer(
            azul_core::task::TimerId {
                id: NODE_SWEEP_TIMER,
            },
            timer,
        );
        azul_core::callbacks::Update::DoNothing
    }

    extern "C" fn sweep_host_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            dom::{ComponentEventFilter, EventFilter},
        };
        let show = data.downcast_ref::<SweepHost>().is_some_and(|h| h.show);
        let body = Dom::create_body().with_child(Dom::create_div().with_css("height: 10px;"));
        if !show {
            return body;
        }
        body.with_child(
            Dom::create_div().with_css("height: 20px;").with_callbacks(
                vec![CoreCallbackData {
                    event: EventFilter::Component(ComponentEventFilter::AfterMount),
                    callback: CoreCallback {
                        cb: start_node_sweep as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                    refany: RefAny::new(()),
                }]
                .into(),
            ),
        )
    }

    fn has_timer(window: &HeadlessWindow, id: usize) -> bool {
        window
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.timers.contains_key(&azul_core::task::TimerId { id }))
    }

    #[test]
    fn the_timer_a_node_started_on_mount_stops_when_the_node_unmounts() {
        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(SweepHost { show: true })));
        let mut window = make_window_sized(&state, sweep_host_layout, 200.0, 100.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");

        assert!(
            has_timer(&window, NODE_SWEEP_TIMER),
            "AfterMount starts the node's timer"
        );
        let sweep_id = azul_core::task::TimerId {
            id: NODE_SWEEP_TIMER,
        };
        assert!(
            window
                .common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.thread_owners.timer_owner(&sweep_id))
                .is_some(),
            "a timer the node's own AfterMount started belongs to that node"
        );
        // The app's own timer, started outside the node's lifecycle.
        let get_time =
            azul_layout::callbacks::ExternalSystemCallbacks::rust_internal().get_system_time_fn;
        window.start_timer(APP_TIMER, sweep_timer(get_time));

        // The next DOM drops the node.
        {
            let mut g = state.borrow_mut();
            let r: &mut RefAny = &mut g;
            if let Some(mut host) = r.downcast_mut::<SweepHost>() {
                host.show = false;
            };
        }
        window.regenerate_layout().expect("the node unmounts");

        assert!(
            !has_timer(&window, NODE_SWEEP_TIMER),
            "the timer of the unmounted node is stopped with it"
        );
        assert!(
            has_timer(&window, APP_TIMER),
            "the app's timer is not the node's to stop"
        );
        assert_eq!(
            window
                .common
                .layout_window
                .as_mut()
                .map(|lw| lw.thread_owners.take_timers_to_stop()),
            Some(Vec::new()),
            "the shell has stopped the unmounted node's timer (nothing left to stop)"
        );
    }

    /// `body(0) > div[contenteditable](1) > [p(2) > "Re"(3), p(4) > "Ben"(5)]`: a reply's
    /// editor, the same DOM on every build.
    extern "C" fn reply_editor_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body().with_child(
            Dom::create_div()
                .with_contenteditable(true)
                .with_child(Dom::create_p_with_text("Re"))
                .with_child(Dom::create_p_with_text("Ben")),
        )
    }

    /// Verifies that resetting editor content (`CallbackInfo::reset_editor_content`) and rebuilding
    /// an identical DOM still places the caret at the start.
    #[test]
    fn a_reset_editor_gets_its_caret_when_the_app_rebuilds_the_same_dom() {
        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_with(&state, reply_editor_layout);
        window
            .regenerate_layout()
            .expect("the editor's first layout");
        let _ = window.common.take_regeneration();
        let host = azul_core::dom::DomNodeId {
            dom: azul_core::dom::DomId::ROOT_ID,
            node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(
                azul_core::id::NodeId::new(1),
            )),
        };
        assert!(
            window
                .common
                .layout_window
                .as_mut()
                .expect("a layout window")
                .reset_editor_content(host, false),
            "premise: the host is a live editor"
        );
        window.regenerate_layout().expect("the identical rebuild");
        let _ = window.common.take_regeneration();

        let caret = window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.document_caret())
            .expect("the reset placed the editor's caret");
        assert_eq!(
            caret.node.node.into_crate_internal(),
            Some(azul_core::id::NodeId::new(2)),
            "the caret is in the first block"
        );
        assert_eq!(caret.text_byte, 0, "at its start");
    }

    // Identical rebuilds under a hovered pointer skip re-running the cascade even with rules naming
    // states left of the subject (`.btn:hover .ink`).

    extern "C" fn a3w_hover_noop(
        _data: RefAny,
        _info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        azul_core::callbacks::Update::DoNothing
    }

    /// A 120x60 button at (0, 0) whose 20x20 child ink turns green at rest and red while the button
    /// is hovered.
    extern "C" fn a3w_hover_left_of_subject_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::events::{EventFilter, HoverEventFilter};
        Dom::create_body()
            .with_css("margin: 0px;")
            .with_component_css(azul_css::css::Css::from_string(
                ".a3w-btn { width: 120px; height: 60px; } .a3w-ink { width: 20px; height: 20px; \
                 background: #00ff00; } .a3w-btn:hover .a3w-ink { background: #ff0000; }"
                    .into(),
            ))
            .with_child(
                Dom::create_div()
                    .with_class("a3w-btn".into())
                    .with_callback(
                        EventFilter::Hover(HoverEventFilter::MouseEnter),
                        RefAny::new(()),
                        a3w_hover_noop as usize,
                    )
                    .with_child(Dom::create_div().with_class("a3w-ink".into())),
            )
    }

    /// The solid background the ink of [`a3w_hover_left_of_subject_layout`] resolves to now.
    fn a3w_ink_colour(window: &HeadlessWindow) -> Option<azul_css::props::basic::ColorU> {
        let ink = node_with_class(window, "a3w-ink")?;
        let lw = window.common.layout_window.as_ref()?;
        let styled = &lw.layout_results.get(&azul_core::dom::DomId::ROOT_ID)?.styled_dom;
        let state = styled.styled_nodes.as_container()[ink].styled_node_state;
        azul_layout::solver3::getters::get_background_contents(styled, ink, &state)
            .into_iter()
            .find_map(|layer| match layer {
                azul_css::props::style::StyleBackgroundContent::Color(c) => Some(c),
                _ => None,
            })
    }

    const A3W_RED: azul_css::props::basic::ColorU = azul_css::props::basic::ColorU {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };

    #[test]
    fn an_identical_rebuild_under_a_hovered_node_runs_no_cascade() {
        use crate::desktop::shell2::common::{
            event::PlatformWindow, layout::LayoutRegenerateResult,
        };

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, a3w_hover_left_of_subject_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        // Over the button, beside the ink.
        step(&mut window, HeadlessEvent::MouseMove { x: 80.0, y: 40.0 });
        assert_eq!(
            a3w_ink_colour(&window),
            Some(A3W_RED),
            "premise: the button is hovered and the rule left of the ink holds"
        );

        let cascades = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        let result = window.regenerate_layout().expect("the identical rebuild");
        assert!(
            matches!(result, LayoutRegenerateResult::LayoutUnchanged),
            "premise: an identical rebuild takes the unchanged exit"
        );
        assert_eq!(
            azul_core::styled_dom::compact_cache_rebuilds_on_this_thread() - cascades,
            0,
            "no state moved: the DOM that is kept is styled for the states it holds"
        );
        assert_eq!(a3w_ink_colour(&window), Some(A3W_RED), "and still shows the hover");
    }

    /// The other direction: a hover the managers hold and the kept DOM does not (the pointer
    /// came over the button and the rebuild runs before any restyle) is cascaded by the rebuild.
    #[test]
    fn a_hover_that_comes_with_an_identical_rebuild_is_cascaded() {
        use azul_core::window::CursorPosition;

        use crate::desktop::shell2::common::event::PlatformWindow;

        let state = Arc::new(RefCell::new(RefAny::new(())));
        let mut window = make_window_sized(&state, a3w_hover_left_of_subject_layout, 400.0, 200.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        assert_ne!(a3w_ink_colour(&window), Some(A3W_RED), "premise: at rest the ink is green");

        // The hit test alone: the hover manager knows the button, no event pass restyled it.
        let pos = LogicalPosition { x: 80.0, y: 40.0 };
        window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(pos);
        window.update_hit_test_at(pos);
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        window.regenerate_layout().expect("the identical rebuild");
        assert_eq!(
            a3w_ink_colour(&window),
            Some(A3W_RED),
            "the state came with the rebuild: the rule left of the ink is matched for it"
        );
    }

    // Diff-first text step (`AZ_DIFF_FIRST`): text-only DOM rebuilds patch strings onto the kept
    // StyledDom and inform the solver without re-cascading.

    /// The app state of [`a3w_texts_layout`]: one text per row, whether every third row is
    /// wide, whether row 1 declares a move, whether the text of row 2 has a handler.
    struct A3wTexts {
        texts: Vec<String>,
        wide: bool,
        mover: bool,
        handler: bool,
    }

    /// Rows of one cell each: `body > .a3w-row > span.a3w-cell > text`.
    extern "C" fn a3w_texts_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::events::{EventFilter, HoverEventFilter};
        let (texts, wide, mover, handler) = data
            .downcast_ref::<A3wTexts>()
            .map(|s| (s.texts.clone(), s.wide, s.mover, s.handler))
            .expect("app state");
        let mut body = Dom::create_body()
            .with_css("margin: 0px; font-size: 14px;")
            .with_component_css(azul_css::css::Css::from_string(
                ".a3w-row { padding: 2px; background: #eeeeee; } .a3w-wide { padding: 6px; \
                 background: #dddddd; } .a3w-cell { color: #222222; }"
                    .into(),
            ));
        for (i, text) in texts.iter().enumerate() {
            let mut row = Dom::create_div().with_class("a3w-row".into());
            if wide && i % 3 == 0 {
                row = row.with_class("a3w-wide".into());
            }
            if mover && i == 1 {
                row = row.with_css("animation: move 200ms ease-out;");
            }
            let mut text_node =
                Dom::create_text_do_not_use_without_block_level_wrapper(text.clone());
            if handler && i == 2 {
                text_node = text_node.with_callback(
                    EventFilter::Hover(HoverEventFilter::MouseEnter),
                    RefAny::new(()),
                    a3w_hover_noop as usize,
                );
            }
            body = body.with_child(row.with_child(
                Dom::create_span().with_class("a3w-cell".into()).with_child(text_node),
            ));
        }
        body
    }

    fn a3w_texts_state(rows: usize) -> Arc<RefCell<RefAny>> {
        Arc::new(RefCell::new(RefAny::new(A3wTexts {
            texts: (0..rows).map(|i| format!("row {i}")).collect(),
            wide: false,
            mover: false,
            handler: false,
        })))
    }

    fn a3w_texts_window(state: &Arc<RefCell<RefAny>>) -> HeadlessWindow {
        let mut window = make_window_sized(state, a3w_texts_layout, 400.0, 600.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        window
    }

    fn a3w_change(state: &Arc<RefCell<RefAny>>, change: impl FnOnce(&mut A3wTexts)) {
        let mut guard = state.borrow_mut();
        let any: &mut RefAny = &mut guard;
        let mut app = any.downcast_mut::<A3wTexts>().expect("app state");
        change(&mut *app);
    }

    /// One `RefreshDom` of `window`, down the diff-first path or the full one.
    fn a3w_rebuild(window: &mut HeadlessWindow, diff_first: bool) {
        use crate::desktop::shell2::common::event::PlatformWindow;

        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .switches
            .set_diff_first(Some(diff_first));
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        let result = window.regenerate_layout();
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .switches
            .set_diff_first(None);
        result.expect("the rebuild");
        let _ = window.common.take_regeneration();
    }

    /// Serializes each node (type, classes, state, box) and display-list item (hit areas by bounds)
    /// for full-vs-incremental rebuild equivalence checks.
    fn a3w_dump(window: &HeadlessWindow) -> Vec<String> {
        use azul_core::{
            dom::{DomId, DomNodeId},
            styled_dom::NodeHierarchyItemId,
        };

        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let result = &lw.layout_results[&DomId::ROOT_ID];
        let styled = &result.styled_dom;
        let mut lines = Vec::new();
        for (index, node) in styled.node_data.as_ref().iter().enumerate() {
            let id = DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(azul_core::dom::NodeId::new(
                    index,
                ))),
            };
            lines.push(format!(
                "node {index}: {:?} {:?} state {:?} at {:?} size {:?} in {:?}",
                node.get_node_type(),
                node.get_ids_and_classes()
                    .iter()
                    .map(|class| format!("{class:?}"))
                    .collect::<Vec<_>>(),
                styled.styled_nodes.as_ref()[index],
                lw.get_node_position(id),
                lw.get_node_size(id),
                styled.node_hierarchy.as_ref()[index],
            ));
        }
        for (index, item) in result.display_list.items.iter().enumerate() {
            // A text by all but its font's hash: each window registers the harness font
            // under an id of its own.
            lines.push(match item {
                DisplayListItem::HitTestArea { bounds, .. } => {
                    format!("item {index}: hit area {bounds:?}")
                }
                DisplayListItem::Text {
                    glyphs,
                    font_size_px,
                    color,
                    clip_rect,
                    line_box,
                    source_node_index,
                    ..
                } => format!(
                    "item {index}: text {glyphs:?} {font_size_px} {color:?} {clip_rect:?} \
                     {line_box:?} {source_node_index:?}"
                ),
                DisplayListItem::TextLayout {
                    bounds,
                    font_size_px,
                    color,
                    ..
                } => format!("item {index}: text layout {bounds:?} {font_size_px} {color:?}"),
                other => format!("item {index}: {other:?}"),
            });
        }
        lines
    }

    /// Runs randomized DOM rebuilds comparing the diff-first path against the full path across text
    /// edits, empty strings, class flips, and row add/remove steps.
    #[test]
    fn a_rebuild_down_the_diff_first_path_leaves_what_the_full_path_leaves() {
        const WORDS: [&str; 8] = ["", "a", "41", "42", "Tuebingen", "one two", "x y z", "row"];
        for seed in [1u64, 7, 20261121] {
            let state_first = a3w_texts_state(12);
            let state_full = a3w_texts_state(12);
            let mut first = a3w_texts_window(&state_first);
            let mut full = a3w_texts_window(&state_full);
            let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = |below: u64| {
                random = random
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((random >> 33) % below) as usize
            };
            for step in 0..40 {
                let kind = next(8);
                let picks = [next(64), next(64), next(64), next(8), next(8), next(8)];
                let count = 1 + next(3);
                let change = |app: &mut A3wTexts| match kind {
                    6 => app.wide = !app.wide,
                    7 => {
                        if app.texts.len() > 8 && picks[0] % 2 == 0 {
                            let _ = app.texts.pop();
                        } else {
                            app.texts.push(format!("new {}", picks[0]));
                        }
                    }
                    _ => {
                        for i in 0..count {
                            let row = picks[i] % app.texts.len();
                            app.texts[row] = WORDS[picks[3 + i]].to_string();
                        }
                    }
                };
                a3w_change(&state_first, change);
                a3w_change(&state_full, change);
                a3w_rebuild(&mut first, true);
                a3w_rebuild(&mut full, false);
                let (left, right) = (a3w_dump(&first), a3w_dump(&full));
                let differs = left
                    .iter()
                    .zip(right.iter())
                    .position(|(a, b)| a != b)
                    .or((left.len() != right.len()).then_some(left.len().min(right.len())));
                assert!(
                    differs.is_none(),
                    "seed {seed}, step {step} (kind {kind}): line {differs:?} differs\n \
                     diff-first: {:?}\n full:       {:?}",
                    differs.and_then(|line| left.get(line)),
                    differs.and_then(|line| right.get(line)),
                );
            }
        }
    }

    /// What one changed text costs down the diff-first path: `(cascades, nodes the solver
    /// built fresh, nodes it sized again)` for a page of `rows` rows.
    fn a3w_cost_of_one_text(rows: usize) -> (usize, usize, usize) {
        let state = a3w_texts_state(rows);
        let mut window = a3w_texts_window(&state);
        a3w_change(&state, |app| app.texts[rows / 2] = "another text".to_string());
        let cascades = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
        a3w_rebuild(&mut window, true);
        let cascades = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread() - cascades;
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        (
            cascades,
            lw.layout_cache.last_reconcile_fresh,
            lw.layout_cache.last_intrinsic_dirty,
        )
    }

    /// Verifies that changing one text node runs zero node cascades and lays out a constant number
    /// of boxes across 60-row and 240-row pages.
    #[test]
    fn one_changed_text_styles_no_node_and_lays_out_its_own_boxes() {
        let (cascades_small, fresh_small, sized_small) = a3w_cost_of_one_text(60);
        let (cascades_large, fresh_large, sized_large) = a3w_cost_of_one_text(240);
        assert_eq!((cascades_small, cascades_large), (0, 0), "the cascade is kept");
        assert!(fresh_small >= 1, "premise: the solver saw the text ({fresh_small} fresh)");
        assert!(
            fresh_large <= fresh_small && sized_large <= sized_small,
            "four times the rows, the same boxes: fresh {fresh_small} -> {fresh_large}, sized \
             {sized_small} -> {sized_large}"
        );
        assert!(fresh_small <= 8, "the text and what holds its line: {fresh_small} fresh");
    }

    /// Verifies that changing a moving node or a text node with a handler falls back to the full
    /// cascade path (or when the diff-first switch is off).
    #[test]
    fn a_changed_text_takes_the_full_path_where_the_reconciliation_has_work() {
        let cascades_of = |prepare: fn(&mut A3wTexts), diff_first: bool| {
            let state = a3w_texts_state(12);
            a3w_change(&state, prepare);
            let mut window = a3w_texts_window(&state);
            a3w_change(&state, |app| app.texts[2] = "another text".to_string());
            let before = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
            // Enable only `Text` here (`Nodes` handles text with handlers and `Tree` handles pages
            // with movers in separate tests).
            let steps: &[azul_layout::window::DiffFirstStep] = if diff_first {
                &[azul_layout::window::DiffFirstStep::Text]
            } else {
                &[]
            };
            df_rebuild(&mut window, steps);
            azul_core::styled_dom::compact_cache_rebuilds_on_this_thread() - before
        };
        assert_eq!(cascades_of(|_| {}, true), 0, "premise: a plain text change keeps the cascade");
        assert!(cascades_of(|app| app.mover = true, true) >= 1, "a declared move: the full path");
        assert!(cascades_of(|app| app.handler = true, true) >= 1, "a handler: the full path");
        assert!(cascades_of(|_| {}, false) >= 1, "the switch off: the full path");
    }

    // Diff-first `Nodes` step: when tree shape and stylesheets match, write changed node data onto
    // the kept StyledDom and re-cascade where it stands.

    /// Row descriptor for [`df_layout`]: text, `df-k<kind>` class, [`DF_PLACES`] inline style
    /// index, optional ID, and trailing `div.df-extra` count.
    #[derive(Clone)]
    struct DfRow {
        text: String,
        kind: usize,
        place: usize,
        id: usize,
        extra: usize,
    }

    /// The app state of [`df_layout`]: the rows, whether the list is `df-dense`, and whether
    /// the sheet has its sibling rule (with it a changed row reaches the rows after it).
    struct DfPage {
        rows: Vec<DfRow>,
        dense: bool,
        siblings: bool,
    }

    /// Inline style variants for rows; indices 4 (`animation`) and 5 (list item with `::marker`)
    /// are used by dedicated tests.
    const DF_PLACES: [&str; 6] = [
        "",
        "position: relative; left: 4px;",
        "position: relative; left: 9px;",
        "width: 150px;",
        "animation: all 200ms ease-out;",
        "display: list-item;",
    ];

    /// Layout building `body > .df-list[.df-dense] > .df-row.df-k<n>[#df-id<n>] > span.df-cell >
    /// text` with class, descendant, inherited, ID, hover, and optional sibling rules
    /// (`div.df-extra` colored via `#df-id2`).
    extern "C" fn df_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let (rows, dense, siblings) = data
            .downcast_ref::<DfPage>()
            .map(|page| (page.rows.clone(), page.dense, page.siblings))
            .expect("app state");
        let mut list = Dom::create_div().with_class("df-list".into());
        if dense {
            list = list.with_class("df-dense".into());
        }
        for row in &rows {
            let mut node = Dom::create_div()
                .with_class("df-row".into())
                .with_class(format!("df-k{}", row.kind).into());
            if row.id != 0 {
                node = node.with_id(format!("df-id{}", row.id).into());
            }
            if !DF_PLACES[row.place].is_empty() {
                node = node.with_css(DF_PLACES[row.place]);
            }
            let mut node = node.with_child(
                Dom::create_span().with_class("df-cell".into()).with_child(
                    Dom::create_text_do_not_use_without_block_level_wrapper(row.text.clone()),
                ),
            );
            for n in 0..row.extra {
                node = node.with_child(
                    Dom::create_div().with_class("df-extra".into()).with_child(
                        Dom::create_text_do_not_use_without_block_level_wrapper(format!("x{n}")),
                    ),
                );
            }
            list = list.with_child(node);
        }
        let mut sheet = String::from(
            ".df-list { padding: 2px; } .df-row { padding: 4px; background: #eeeeee; } \
             .df-dense .df-row { padding: 1px; } .df-k1 { background: #ddddff; width: 200px; } \
             .df-k2 { color: #aa0000; font-size: 18px; } .df-k3 { margin-top: 3px; } \
             #df-id1 { background: #00ff00; } .df-row:hover { background: #ffff00; color: \
             #0000aa; } .df-extra { height: 6px; background: #cccccc; } .df-k2 .df-extra { \
             height: 9px; } #df-id2 .df-extra { background: #99cc99; }",
        );
        if siblings {
            sheet.push_str(" .df-k1 + .df-row { margin-left: 6px; }");
        }
        Dom::create_body()
            .with_css("margin: 0px; font-size: 14px;")
            .with_component_css(azul_css::css::Css::from_string(sheet.into()))
            .with_child(list)
    }

    fn df_state(rows: usize) -> Arc<RefCell<RefAny>> {
        df_state_with(rows, true)
    }

    fn df_state_with(rows: usize, siblings: bool) -> Arc<RefCell<RefAny>> {
        Arc::new(RefCell::new(RefAny::new(DfPage {
            rows: (0..rows)
                .map(|i| DfRow {
                    text: format!("row {i}"),
                    kind: i % 4,
                    place: 0,
                    id: 0,
                    extra: 0,
                })
                .collect(),
            dense: false,
            siblings,
        })))
    }

    /// What `window` has done, counted by its own layout window (`LayoutWindow::work`): every
    /// window counts for itself, so a test reads the window it drives.
    fn work_of(window: &HeadlessWindow) -> &azul_layout::window::WindowWork {
        &window.common.layout_window.as_ref().expect("a layout window").work
    }

    fn df_window(state: &Arc<RefCell<RefAny>>) -> HeadlessWindow {
        let mut window = make_window_sized(state, df_layout, 400.0, 600.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        window
    }

    fn df_change(state: &Arc<RefCell<RefAny>>, change: impl FnOnce(&mut DfPage)) {
        let mut guard = state.borrow_mut();
        let any: &mut RefAny = &mut guard;
        let mut page = any.downcast_mut::<DfPage>().expect("app state");
        change(&mut *page);
    }

    /// One `RefreshDom` of `window` with exactly `steps` of the diff-first pipeline on.
    fn df_rebuild(window: &mut HeadlessWindow, steps: &[azul_layout::window::DiffFirstStep]) {
        use crate::desktop::shell2::common::event::PlatformWindow;

        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .switches
            .set_diff_first_steps(Some(steps));
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        let result = window.regenerate_layout();
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .switches
            .set_diff_first_steps(None);
        result.expect("the rebuild");
        let _ = window.common.take_regeneration();
    }

    /// [`a3w_dump`], and of every node what its cascade resolves: each property that has a
    /// value in the state the node is in, its compact entries, and the hit-test tags.
    fn df_dump(window: &HeadlessWindow) -> Vec<String> {
        use azul_core::dom::{DomId, NodeId};

        let mut lines = a3w_dump(window);
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let styled = &lw.layout_results[&DomId::ROOT_ID].styled_dom;
        let cache = styled.get_css_property_cache();
        for (index, node) in styled.node_data.as_ref().iter().enumerate() {
            let state = styled.styled_nodes.as_ref()[index].styled_node_state;
            let id = NodeId::new(index);
            let style: Vec<String> = azul_css::props::property::CssPropertyType::ALL
                .iter()
                .filter_map(|ty| cache.get_property(node, &id, &state, ty))
                .map(|property| format!("{property:?}"))
                .collect();
            lines.push(format!("style {index}: {style:?}"));
            if let Some(compact) = cache.compact_cache.as_ref() {
                lines.push(format!(
                    "compact {index}: {:?} {:?} {:?} {:?}",
                    compact.tier1_enums[index],
                    compact.tier2_dims[index],
                    compact.tier2_cold[index],
                    compact.tier2b_text[index],
                ));
            }
        }
        lines.push(format!("tags: {:?}", styled.tag_ids_to_node_ids));
        lines
    }

    /// [`df_dump`] of a window of the random walks, with the ids of its scroll bars' keys masked: they are counted for the
    /// whole process, so two windows never have the same ones.
    ///
    /// No row of the page is wider than the window. A bar to scroll sideways means that a box reports a content wider than
    /// it is, in both windows alike: a row that got two blocks beside its words did, and reported them side by side.
    #[track_caller]
    fn df_walk_dump(window: &HeadlessWindow) -> Vec<String> {
        let lines = df_mask_key_ids(df_dump(window));
        let sideways = lines.iter().find(|line| line.contains("ScrollBarStyled") && line.contains("orientation: Horizontal"));
        assert!(sideways.is_none(), "every row fits the window, and the page scrolls sideways: {sideways:?}");
        lines
    }

    /// Mutates `page` for step `kind` in [`df_walk`]: 0-1 texts, 2-3 row class, 5 list class, 6 row
    /// id, 7 multi-row, 9 no-op; tree/sheet changes: 4 row sheet, 8 add/remove row, 10 move, 11 row
    /// subtree toggle, 12 mixed edit, 13 swap first/last.
    fn df_mutate(page: &mut DfPage, kind: usize, picks: [usize; 6]) {
        const WORDS: [&str; 8] = ["", "a", "41", "42", "Tuebingen", "one two", "x y z", "row"];
        let rows = page.rows.len();
        match kind {
            0 | 1 => {
                for i in 0..=(picks[5] % 3) {
                    page.rows[picks[i] % rows].text = WORDS[picks[3 + i] % 8].to_string();
                }
            }
            2 | 3 => page.rows[picks[0] % rows].kind = picks[3] % 4,
            4 => page.rows[picks[0] % rows].place = picks[3] % 4,
            5 => page.dense = !page.dense,
            6 => page.rows[picks[0] % rows].id = picks[3] % 3,
            7 => {
                page.rows[picks[0] % rows].text = WORDS[picks[3] % 8].to_string();
                page.rows[picks[1] % rows].kind = picks[4] % 4;
                page.rows[picks[2] % rows].place = picks[5] % 4;
            }
            8 => {
                if rows > 8 && picks[0] % 2 == 0 {
                    let _ = page.rows.remove(picks[1] % rows);
                } else {
                    page.rows.insert(
                        picks[1] % (rows + 1),
                        DfRow {
                            text: format!("new {}", picks[0]),
                            kind: picks[3] % 4,
                            place: picks[4] % 4,
                            id: 0,
                            extra: 0,
                        },
                    );
                }
            }
            10 => {
                let row = page.rows.remove(picks[0] % rows);
                page.rows.insert(picks[1] % rows, row);
            }
            11 => {
                let at = picks[0] % rows;
                page.rows[at].extra = (page.rows[at].extra + 1 + picks[3] % 2) % 3;
            }
            12 => {
                page.rows[picks[2] % rows].kind = picks[5] % 4;
                page.rows.insert(
                    picks[1] % (rows + 1),
                    DfRow {
                        text: format!("came {}", picks[0]),
                        kind: picks[3] % 4,
                        place: 0,
                        id: 0,
                        extra: picks[4] % 2,
                    },
                );
                if page.rows.len() > 9 {
                    let _ = page.rows.remove(picks[0] % page.rows.len());
                }
            }
            13 => page.rows.swap(0, rows - 1),
            _ => {}
        }
    }

    /// Runs randomized page rebuilds comparing `steps` against the full path across nodes, states,
    /// styles, compact entries, tags, boxes, and display lists; returns kept-row rebuild count.
    fn df_walk(
        steps: &[azul_layout::window::DiffFirstStep],
        pointer: bool,
        siblings: bool,
    ) -> usize {
        let mut kept_rows = 0;
        for seed in [1u64, 7, 20261121] {
            let state_first = df_state_with(12, siblings);
            let state_full = df_state_with(12, siblings);
            let mut first = df_window(&state_first);
            let mut full = df_window(&state_full);
            let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = |below: u64| {
                random = random
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((random >> 33) % below) as usize
            };
            for step_index in 0..48 {
                if pointer && step_index % 5 == 0 {
                    let y = 10.0 + 30.0 * next(8) as f32;
                    for window in [&mut first, &mut full] {
                        let _ = step(window, HeadlessEvent::MouseMove { x: 40.0, y });
                    }
                }
                let kind = next(14);
                let picks = [next(64), next(64), next(64), next(64), next(64), next(64)];
                df_change(&state_first, |page| df_mutate(page, kind, picks));
                df_change(&state_full, |page| df_mutate(page, kind, picks));
                df_rebuild(&mut first, steps);
                df_rebuild(&mut full, &[]);
                let (left, right) = (df_walk_dump(&first), df_walk_dump(&full));
                let differs = left
                    .iter()
                    .zip(right.iter())
                    .position(|(a, b)| a != b)
                    .or((left.len() != right.len()).then_some(left.len().min(right.len())));
                assert!(
                    differs.is_none(),
                    "seed {seed}, step {step_index} (kind {kind}, picks {picks:?}, steps \
                     {steps:?}, siblings {siblings}): line {differs:?} differs\n diff-first: \
                     {:?}\n full:       {:?}",
                    differs.and_then(|line| left.get(line)),
                    differs.and_then(|line| right.get(line)),
                );
            }
            kept_rows +=
                work_of(&first).tree_rebuilds_that_kept_rows() + work_of(&full).tree_rebuilds_that_kept_rows();
        }
        kept_rows
    }

    /// Verifies that node-only edits (`Nodes`, `Style`, `Text`) match full rebuilds; tree/sheet
    /// edits (kinds 4, 8, 10-13) take the full path when `Tree` is disabled.
    #[test]
    fn a_rebuild_that_changed_nodes_leaves_what_the_full_path_leaves() {
        use azul_layout::window::DiffFirstStep;
        let _ = df_walk(&[DiffFirstStep::Text, DiffFirstStep::Nodes], false, true);
    }

    /// Verifies that tree/sheet edits (`Tree` enabled) reconcile before cascading, reuse unchanged
    /// rows via `StyledDom::cascade_reusing`, and match full rebuilds.
    #[test]
    fn a_rebuild_that_changed_the_tree_leaves_what_the_full_path_leaves() {
        use azul_layout::window::DiffFirstStep::{Nodes, Style, Text, Tree};
        let kept = df_walk(&[Text, Nodes, Style, Tree], false, false);
        assert!(kept >= 20, "premise: rebuilds that change the tree keep rows ({kept} did)");
        let _ = df_walk(&[Text, Nodes, Style, Tree], false, true);
        // The step alone: every rebuild the fingerprints do not call identical takes it
        // (a changed text, a changed class too).
        let alone = df_walk(&[Tree], false, false);
        assert!(alone >= 20, "premise: the step alone keeps rows too ({alone} rebuilds did)");
    }

    /// Verifies that pointer hover state follows moved rows through pre-cascade reconciliation and
    /// resolves `.df-row:hover { color }` identically to full rebuilds.
    #[test]
    fn a_rebuild_that_changed_the_tree_under_the_pointer_leaves_what_the_full_path_leaves() {
        use azul_layout::window::DiffFirstStep::{Nodes, Style, Text, Tree};
        let _ = df_walk(&[Text, Nodes, Style, Tree], true, false);
        let _ = df_walk(&[Text, Nodes, Style, Tree], true, true);
    }

    /// Returns `(whole_cascades, nodes_cascaded, fresh_boxes, kept_row_rebuilds)` when appending
    /// `added` rows to a `rows`-row page with `steps` enabled.
    fn df_cost_of_rows_that_come(
        rows: usize,
        added: usize,
        steps: &[azul_layout::window::DiffFirstStep],
    ) -> (usize, usize, usize, usize) {
        let state = df_state_with(rows, false);
        let mut window = df_window(&state);
        df_change(&state, |page| {
            for i in 0..added {
                page.rows.push(DfRow {
                    text: format!("came {i}"),
                    kind: i % 4,
                    place: 0,
                    id: 0,
                    extra: 0,
                });
            }
        });
        let whole = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
        let nodes = azul_core::styled_dom::nodes_cascaded_on_this_thread();
        let kept = work_of(&window).tree_rebuilds_that_kept_rows();
        df_rebuild(&mut window, steps);
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        (
            azul_core::styled_dom::compact_cache_rebuilds_on_this_thread() - whole,
            azul_core::styled_dom::nodes_cascaded_on_this_thread() - nodes,
            lw.layout_cache.last_reconcile_fresh,
            lw.work.tree_rebuilds_that_kept_rows() - kept,
        )
    }

    /// Verifies that appending 40 rows (120 nodes) to 300-row or 1,200-row pages cascades and lays
    /// out only the appended nodes rather than scaling with page size.
    #[test]
    fn rows_that_come_are_styled_and_laid_out_and_no_other_node() {
        use azul_layout::window::DiffFirstStep;

        let (whole_small, nodes_small, fresh_small, kept_small) =
            df_cost_of_rows_that_come(300, 40, &DiffFirstStep::ALL);
        let (whole_large, nodes_large, fresh_large, kept_large) =
            df_cost_of_rows_that_come(1200, 40, &DiffFirstStep::ALL);
        assert_eq!((kept_small, kept_large), (1, 1), "reconciled first, rows kept");
        assert_eq!((whole_small, whole_large), (0, 0), "no cascade over the whole DOM");
        assert_eq!((nodes_small, nodes_large), (120, 120), "the rows that came: 3 nodes each");
        assert!(fresh_small >= 40, "premise: the solver built the new rows ({fresh_small})");
        assert!(
            fresh_large <= fresh_small,
            "four times the rows, the same boxes: fresh {fresh_small} -> {fresh_large}"
        );

        // The reference: the full path styles the whole page, in one cascade (the shell does
        // not build the compact cache a second time for a tree out of one cascade).
        let (whole_full, nodes_full, _, kept_full) = df_cost_of_rows_that_come(300, 40, &[]);
        assert_eq!(kept_full, 0, "every step off: the full path");
        assert_eq!(whole_full, 1, "one cascade, one compact cache");
        assert_eq!(nodes_full, 2 + 340 * 3, "over every node");
    }

    /// The case of the trace: about 500 nodes appear among about 3,500 (167 rows after
    /// 1,166). The cascade runs for the 501 nodes that came.
    #[test]
    fn five_hundred_nodes_among_3500_are_styled_alone() {
        use azul_layout::window::DiffFirstStep;

        let (whole, nodes, fresh, kept) = df_cost_of_rows_that_come(1166, 167, &DiffFirstStep::ALL);
        assert_eq!(kept, 1, "reconciled first, rows kept");
        assert_eq!(whole, 0, "no cascade over the whole DOM");
        assert_eq!(nodes, 501, "167 rows of 3 nodes");
        // The solver: the rows that came (a box per row at least, three nodes per row at
        // most, and what the reconcile builds around them), not the 3,500 nodes before.
        assert!(
            (167..=501 + 64).contains(&fresh),
            "the solver builds the boxes of the rows that came: {fresh} fresh"
        );
    }

    /// The same walks with the step `style`: the cascade runs for the nodes a change reaches
    /// (a row and what is below it; with the sibling rule, every row, which is the whole
    /// cascade again), every other node keeps its rows.
    #[test]
    fn a_rebuild_that_styled_its_changed_nodes_leaves_what_the_full_path_leaves() {
        use azul_layout::window::DiffFirstStep;
        let _ = df_walk(&DiffFirstStep::ALL, false, false);
        let _ = df_walk(&DiffFirstStep::ALL, false, true);
    }

    #[test]
    fn a_rebuild_that_styled_its_changed_nodes_under_the_pointer_leaves_what_the_full_path_leaves()
    {
        use azul_layout::window::DiffFirstStep;
        let _ = df_walk(&DiffFirstStep::ALL, true, false);
    }

    /// The same walk with the pointer over a row (a `:hover` rule holds for it), moved every
    /// few steps: the kept DOM holds the states the full path derives again.
    #[test]
    fn a_rebuild_that_changed_nodes_under_the_pointer_leaves_what_the_full_path_leaves() {
        use azul_layout::window::DiffFirstStep;
        let _ = df_walk(&[DiffFirstStep::Text, DiffFirstStep::Nodes], true, true);
    }

    /// What one changed class costs with every step on, in a page of `rows` rows without the
    /// sibling rule: `(whole cascades, nodes the cascade ran for, boxes built fresh)`.
    fn df_cost_of_a_styled_class(rows: usize) -> (usize, usize, usize) {
        let state = df_state_with(rows, false);
        let mut window = df_window(&state);
        df_change(&state, |page| {
            let middle = page.rows.len() / 2;
            page.rows[middle].kind = (page.rows[middle].kind + 2) % 4;
        });
        let whole = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
        let nodes = azul_core::styled_dom::nodes_cascaded_on_this_thread();
        df_rebuild(&mut window, &azul_layout::window::DiffFirstStep::ALL);
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        (
            azul_core::styled_dom::compact_cache_rebuilds_on_this_thread() - whole,
            azul_core::styled_dom::nodes_cascaded_on_this_thread() - nodes,
            lw.layout_cache.last_reconcile_fresh,
        )
    }

    /// One changed class styles the subtree of its node - the row, its cell and its text: 3
    /// nodes - in a page of 60 rows and in one of 244, with no pass over the whole DOM.
    #[test]
    fn one_changed_class_styles_its_row_and_no_other_node() {
        let (whole_small, nodes_small, fresh_small) = df_cost_of_a_styled_class(60);
        let (whole_large, nodes_large, fresh_large) = df_cost_of_a_styled_class(244);
        assert_eq!((whole_small, whole_large), (0, 0), "no cascade over the whole DOM");
        assert_eq!((nodes_small, nodes_large), (3, 3), "the row, its cell and its text");
        assert!(
            fresh_large <= fresh_small,
            "four times the rows, the same boxes: fresh {fresh_small} -> {fresh_large}"
        );
    }

    // Diff-first `WList` step: pass `solver3::cache::CascadedSince` to display-list generation so
    // unchanged boxes copy their previous runs.

    /// Every step but `wlist`, but `tlist`, but `list`: the state before each.
    const DF_BEFORE_WLIST: [azul_layout::window::DiffFirstStep; 7] = {
        use azul_layout::window::DiffFirstStep::{List, Nodes, Style, Text, Tree, TreeList, View};
        [Text, Nodes, Style, Tree, View, List, TreeList]
    };
    const DF_BEFORE_TLIST: [azul_layout::window::DiffFirstStep; 7] = {
        use azul_layout::window::DiffFirstStep::{List, Nodes, Style, Text, Tree, View, WindowList};
        [Text, Nodes, Style, Tree, View, List, WindowList]
    };
    const DF_BEFORE_LIST: [azul_layout::window::DiffFirstStep; 7] = {
        use azul_layout::window::DiffFirstStep::{Nodes, Style, Text, Tree, TreeList, View, WindowList};
        [Text, Nodes, Style, Tree, View, WindowList, TreeList]
    };

    /// What the display-list patching of `window`'s documents did so far
    /// (`LayoutWindow::display_list_patch_counters`: this window's own, no other window's).
    fn df_patch_counters(
        window: &HeadlessWindow,
    ) -> azul_layout::solver3::cache::DisplayListPatchCounters {
        window
            .common
            .layout_window
            .as_ref()
            .expect("a layout window")
            .display_list_patch_counters()
    }

    /// `(lists patched after a named cascade, lists patched across a changed tree, runs
    /// copied, paint calls of patched builds)` of `window` for one rebuild of it after
    /// `change`, with `steps` on.
    fn df_list_cost(
        window: &mut HeadlessWindow,
        state: &Arc<RefCell<RefAny>>,
        steps: &[azul_layout::window::DiffFirstStep],
        change: impl FnOnce(&mut DfPage),
    ) -> (usize, usize, usize, usize) {
        df_change(state, change);
        let before = df_patch_counters(window);
        df_rebuild(window, steps);
        let after = df_patch_counters(window);
        (
            after.lists_patched_after_a_named_cascade - before.lists_patched_after_a_named_cascade,
            after.lists_patched_across_trees - before.lists_patched_across_trees,
            after.cached_runs_copied - before.cached_runs_copied,
            after.runs_painted_by_patched_builds - before.runs_painted_by_patched_builds,
        )
    }

    /// Masks numeric `Key { id: N }` values in a dump while keeping missing/extra key assertions
    /// intact (scrollbar property keys come from process-wide `PROPERTY_KEY_COUNTER` and differ
    /// across windows; masked dumps match across 852..17,372 lines).
    fn df_mask_key_ids(lines: Vec<String>) -> Vec<String> {
        const KEY: &str = "Key { id: ";
        lines
            .into_iter()
            .map(|line| {
                let mut masked = String::with_capacity(line.len());
                let mut rest = line.as_str();
                while let Some(at) = rest.find(KEY) {
                    let end = at + KEY.len();
                    masked.push_str(&rest[..end]);
                    masked.push('_');
                    rest = rest[end..].trim_start_matches(|c: char| c.is_ascii_digit());
                }
                masked.push_str(rest);
                masked
            })
            .collect()
    }

    /// Dumps auxiliary display-list tables (`node_mapping`, `layout_node_mapping`, hit-area tags,
    /// text backgrounds/colors, color-key bindings, carets, fixed ranges, forced breaks, and tween
    /// translations).
    fn df_list_tables(list: &azul_layout::solver3::display_list::DisplayList) -> Vec<String> {
        let mut lines: Vec<String> = list
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let tag = match item {
                    DisplayListItem::HitTestArea { tag, .. } => Some(*tag),
                    _ => None,
                };
                format!(
                    "tables {i}: node {:?} box {:?} tag {tag:?} background {:?} ink {:?} \
                     selection {:?} bound {}",
                    list.node_mapping.get(i).copied().flatten(),
                    list.layout_node_mapping.get(i).copied().flatten(),
                    list.uniform_text_bgs.get(i).copied().flatten(),
                    list.text_ink.get(i).copied().flatten(),
                    list.text_selection_colors.get(i).copied().flatten(),
                    list.color_binding(i).is_some(),
                )
            })
            .collect();
        lines.push(format!("carets: {:?}", list.carets));
        lines.push(format!("fixed ranges: {:?}", list.fixed_position_item_ranges));
        lines.push(format!("forced breaks: {:?}", list.forced_page_breaks));
        lines.push(format!("translated: {:?}", list.translated_since_painted));
        lines
    }

    /// Rebuilds `page` after `change` with all steps vs `reference` and asserts identical DOM dumps
    /// (masked property key IDs) and display-list tables; returns cost metrics.
    fn df_list_against_full(
        page: impl Fn() -> Arc<RefCell<RefAny>>,
        change: impl Fn(&mut DfPage),
        reference: &[azul_layout::window::DiffFirstStep],
        what: &str,
    ) -> (usize, usize, usize, usize) {
        let (state_list, state_full) = (page(), page());
        let mut with_list = df_window(&state_list);
        let mut in_full = df_window(&state_full);
        let cost = df_list_cost(
            &mut with_list,
            &state_list,
            &azul_layout::window::DiffFirstStep::ALL,
            &change,
        );
        let before = df_list_cost(&mut in_full, &state_full, reference, &change);
        assert_eq!(
            (before.0, before.1),
            (0, 0),
            "{what}: premise: without the step no list is patched for the cascade's names"
        );
        let dump = |window: &HeadlessWindow| {
            let mut lines = df_mask_key_ids(df_dump(window));
            let lw = window.common.layout_window.as_ref().expect("a layout window");
            lines.extend(df_list_tables(
                &lw.layout_results[&azul_core::dom::DomId::ROOT_ID].display_list,
            ));
            lines
        };
        let (left, right) = (dump(&with_list), dump(&in_full));
        let differs = left
            .iter()
            .zip(right.iter())
            .position(|(a, b)| a != b)
            .or((left.len() != right.len()).then_some(left.len().min(right.len())));
        assert!(
            differs.is_none(),
            "{what}: line {differs:?} of the window differs\n patched: {:?}\n in full: {:?}",
            differs.and_then(|line| left.get(line)),
            differs.and_then(|line| right.get(line)),
        );
        cost
    }

    /// Verifies that changing one row's class patches the window display list (painting only that
    /// row and copying others) across 60 and 244 rows, matching full emission.
    #[test]
    fn one_changed_class_paints_its_row_and_copies_the_windows_list() {
        // Row 40 wears `df-k0` (40 % 4) at both sizes and takes `df-k1`.
        let restyle_one = |page: &mut DfPage| page.rows[40].kind = 1;
        let mut painted_at = Vec::new();
        for rows in [60_usize, 244] {
            let (patched, _, copied, painted) = df_list_against_full(
                || df_state_with(rows, false),
                restyle_one,
                &DF_BEFORE_WLIST,
                "one row restyled",
            );
            assert_eq!(patched, 1, "{rows} rows: the window's list is patched");
            // A row paints a background and a line of text.
            assert!(
                copied >= rows - 1,
                "{rows} rows: the runs of the rows that stayed are copied ({copied})"
            );
            assert!(
                (1..=12).contains(&painted),
                "{rows} rows: the runs of one row are painted, {painted} were"
            );
            painted_at.push(painted);
        }
        assert_eq!(
            painted_at[0], painted_at[1],
            "what is painted does not grow with the page"
        );
    }

    /// Verifies that a clean layout box whose resolved color changed via a descendant cascade rule
    /// is re-emitted rather than copied with stale color.
    #[test]
    fn a_box_the_windows_cascade_reached_is_painted_though_it_is_clean() {
        let page = || {
            let state = df_state_with(40, false);
            df_change(&state, |page| {
                for row in &mut page.rows {
                    row.extra = 1;
                }
            });
            state
        };
        let (patched, across, copied, painted) = df_list_against_full(
            page,
            |page: &mut DfPage| page.rows[20].id = 2,
            &DF_BEFORE_WLIST,
            "a box recoloured by its row's id",
        );
        // Because anonymous inline boxes prevent reused + fresh == nodes here, this page takes the
        // changed-tree patch arm rather than the named-cascade arm.
        assert_eq!(
            patched + across,
            1,
            "premise: the window's list is patched, by one of the two arms ({patched}, {across})"
        );
        assert!(copied >= 39, "premise: the other rows are copied ({copied} runs)");
        assert!(painted >= 1, "the box is painted ({painted} paint calls)");
    }

    // Diff-first `TList` step: carry display-list runs across tree-size changes via
    // `PatchState::build_across_trees`.

    /// Verifies that appending 40 rows to 300-row and 1,200-row pages copies prior row runs and
    /// paints only new rows, matching full emission.
    #[test]
    fn rows_that_come_are_painted_and_the_rows_before_are_copied() {
        let come = |page: &mut DfPage| {
            for i in 0..40 {
                page.rows.push(DfRow {
                    text: format!("came {i}"),
                    kind: i % 4,
                    place: 0,
                    id: 0,
                    extra: 0,
                });
            }
        };
        let mut painted_at = Vec::new();
        for rows in [300_usize, 1200] {
            let (_, across, copied, painted) = df_list_against_full(
                || df_state_with(rows, false),
                come,
                &DF_BEFORE_TLIST,
                "40 rows came at the end",
            );
            assert_eq!(across, 1, "{rows} rows: the list is patched across the changed tree");
            assert!(
                copied >= rows,
                "{rows} rows: the runs of the rows before are copied ({copied})"
            );
            assert!(
                painted >= 40 && painted <= 40 * 8 + 16,
                "{rows} rows: the 40 rows that came are painted ({painted} paint calls)"
            );
            painted_at.push(painted);
        }
        assert_eq!(
            painted_at[0], painted_at[1],
            "what is painted does not grow with the page"
        );
    }

    /// Verifies that inserting a `::marker` box on row 10 shifts subsequent layout indices while
    /// still copying unaffected rows from their prior layout indices.
    #[test]
    fn a_box_that_got_another_layout_index_is_copied_from_the_run_it_had() {
        use azul_core::dom::{DomId, DomNodeId, NodeId};
        use azul_core::styled_dom::NodeHierarchyItemId;

        // `body 0 > list 1 > row i at 2 + 3 i (its cell, its text)`: where row 30 stands.
        let row_30 = |window: &HeadlessWindow| {
            let lw = window.common.layout_window.as_ref().expect("a layout window");
            lw.get_node_position(DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(2 + 3 * 30))),
            })
        };
        let state = df_state_with(60, false);
        let mut window = df_window(&state);
        let stood = row_30(&window);
        let (_, across, copied, _) = df_list_cost(
            &mut window,
            &state,
            &azul_layout::window::DiffFirstStep::ALL,
            |page: &mut DfPage| page.rows[10].place = 5,
        );
        assert_eq!(across, 1, "premise: the marker changes the tree, and the list is patched across it");
        assert!(stood.is_some(), "premise: row 30 has a place");
        assert_eq!(
            row_30(&window),
            stood,
            "premise: the rows after the list item did not move"
        );
        assert!(
            copied >= 55,
            "the rows before and after the list item are copied ({copied} runs)"
        );
        // And the list is the one a full emission makes.
        let (_, across, _, _) = df_list_against_full(
            || df_state_with(60, false),
            |page: &mut DfPage| page.rows[10].place = 5,
            &DF_BEFORE_TLIST,
            "a row became a list item",
        );
        assert_eq!(across, 1);

        // Insert rows in the middle: earlier rows copy runs by index while shifted trailing rows
        // re-emit with updated DOM node IDs and display-list tables.
        let (_, across, copied, _) = df_list_against_full(
            || df_state_with(60, false),
            |page: &mut DfPage| {
                for i in 0..5 {
                    page.rows.insert(
                        30,
                        DfRow {
                            text: format!("between {i}"),
                            kind: i % 4,
                            place: 0,
                            id: 0,
                            extra: 0,
                        },
                    );
                }
            },
            &DF_BEFORE_TLIST,
            "5 rows came in the middle",
        );
        assert_eq!(across, 1, "premise: the list is patched across the changed tree");
        assert!(copied >= 30, "the rows before the new ones are copied ({copied} runs)");

        // Repeat with anonymous inline boxes whose text runs hold text DOM node IDs that shift
        // after mid-list insertion.
        let with_boxes = || {
            let state = df_state_with(60, false);
            df_change(&state, |page| {
                for row in &mut page.rows {
                    row.extra = 1;
                }
            });
            state
        };
        let (_, across, copied, _) = df_list_against_full(
            with_boxes,
            |page: &mut DfPage| {
                for i in 0..5 {
                    page.rows.insert(
                        30,
                        DfRow {
                            text: format!("between {i}"),
                            kind: i % 4,
                            place: 0,
                            id: 0,
                            extra: 1,
                        },
                    );
                }
            },
            &DF_BEFORE_TLIST,
            "5 rows came in the middle of rows with anonymous boxes",
        );
        assert_eq!(across, 1, "premise: the list is patched across the changed tree");
        assert!(copied >= 30, "the rows before the new ones are copied ({copied} runs)");
    }

    /// The state of [`dfi_layout`]: how many boxes the inline-block of the line holds.
    struct DfiLine(usize);

    /// Inline formatting layout with a fixed-size inline-block containing an absolutely positioned
    /// child so inserting inside the inline-block shifts trailing text node IDs without shifting
    /// layout.
    extern "C" fn dfi_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let inside = data
            .downcast_ref::<DfiLine>()
            .map(|line| line.0)
            .expect("app state");
        let text = |s: &str| Dom::create_text_do_not_use_without_block_level_wrapper(s.to_string());
        let mut boxed = Dom::create_span()
            .with_class("dfi-box".into())
            .with_child(Dom::create_span().with_child(text("a")));
        for _ in 1..inside {
            boxed = boxed.with_child(Dom::create_span().with_class("dfi-out".into()));
        }
        Dom::create_body()
            .with_css("margin: 0px; font-size: 14px;")
            .with_component_css(azul_css::css::Css::from_string(
                ".dfi-line { padding: 4px; background: #eeeeee; } .dfi-box { display: \
                 inline-block; position: relative; width: 40px; height: 14px; background: \
                 #ddddff; } .dfi-out { position: absolute; left: 0px; top: 0px; width: 0px; \
                 height: 0px; }"
                    .to_string()
                    .into(),
            ))
            .with_child(
                Dom::create_div()
                    .with_class("dfi-line".into())
                    .with_child(text("one "))
                    .with_child(boxed)
                    .with_child(text(" two")),
            )
            .with_child(
                Dom::create_div()
                    .with_class("dfi-line".into())
                    .with_child(text("three")),
            )
    }

    /// Verifies that copied display-list runs update `node_mapping` when a sibling text node's ID
    /// shifts inside an inline formatting context (here the inline context reflows and re-emits).
    #[test]
    fn a_text_whose_node_id_moved_is_not_copied_under_the_id_it_had() {
        let window_of = |inside: usize| {
            let state = Arc::new(RefCell::new(RefAny::new(DfiLine(inside))));
            let mut window = make_window_sized(&state, dfi_layout, 400.0, 600.0);
            window.regenerate_layout().expect("initial layout");
            window.regenerate_layout().expect("settle");
            let _ = window.common.take_regeneration();
            (state, window)
        };
        let grow = |state: &Arc<RefCell<RefAny>>| {
            let mut guard = state.borrow_mut();
            let any: &mut RefAny = &mut guard;
            let mut line = any.downcast_mut::<DfiLine>().expect("app state");
            line.0 = 2;
        };
        let dump = |window: &HeadlessWindow| {
            let mut lines = df_mask_key_ids(a3w_dump(window));
            let lw = window.common.layout_window.as_ref().expect("a layout window");
            lines.extend(df_list_tables(
                &lw.layout_results[&azul_core::dom::DomId::ROOT_ID].display_list,
            ));
            lines
        };
        let (state_list, mut with_list) = window_of(1);
        let (state_full, mut in_full) = window_of(1);
        let stood = dump(&with_list);
        grow(&state_list);
        grow(&state_full);
        let before = df_patch_counters(&with_list);
        df_rebuild(&mut with_list, &azul_layout::window::DiffFirstStep::ALL);
        let after = df_patch_counters(&with_list);
        let (across, copied) = (
            after.lists_patched_across_trees - before.lists_patched_across_trees,
            after.cached_runs_copied - before.cached_runs_copied,
        );
        df_rebuild(&mut in_full, &DF_BEFORE_TLIST);
        assert_eq!(across, 1, "premise: the list is patched across the changed tree");
        assert!(copied >= 1, "premise: the second line is copied ({copied} runs)");
        let (left, right) = (dump(&with_list), dump(&in_full));
        // What moved between the two trees, for the reader of a failure: the lines of the
        // dump that are not what they were.
        let moved = stood.iter().zip(right.iter()).filter(|(a, b)| a != b).count();
        assert!(moved >= 1, "premise: the box that came changed the window");
        let differs = left
            .iter()
            .zip(right.iter())
            .position(|(a, b)| a != b)
            .or((left.len() != right.len()).then_some(left.len().min(right.len())));
        assert!(
            differs.is_none(),
            "line {differs:?} of the window differs ({across} lists patched across, {copied} \
             runs copied)\n patched: {:?}\n in full: {:?}",
            differs.and_then(|line| left.get(line)),
            differs.and_then(|line| right.get(line)),
        );
    }

    /// The two cheapest rebuilds, counted: an identical one styles no node, runs no layout
    /// pass and keeps the display list where it lies (the renderers skip a list by its
    /// identity); one changed text styles no node either.
    #[test]
    fn an_identical_rebuild_and_a_changed_text_style_no_node() {
        use azul_core::dom::DomId;

        use crate::desktop::shell2::common::{
            event::PlatformWindow, layout::LayoutRegenerateResult,
        };

        let first_item = |window: &HeadlessWindow| {
            let lw = window.common.layout_window.as_ref().expect("a layout window");
            lw.layout_results[&DomId::ROOT_ID]
                .display_list
                .items
                .iter()
                .next()
                .map(|item| core::ptr::from_ref(item) as usize)
        };
        let state = df_state_with(60, false);
        let mut window = df_window(&state);

        let (nodes, list) = (
            azul_core::styled_dom::nodes_cascaded_on_this_thread(),
            first_item(&window),
        );
        assert!(list.is_some(), "premise: the page has a display list");
        let passes = window
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.frame_report.layout_passes);
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        let result = window.regenerate_layout().expect("the identical rebuild");
        let _ = window.common.take_regeneration();
        assert!(matches!(result, LayoutRegenerateResult::LayoutUnchanged));
        assert_eq!(
            azul_core::styled_dom::nodes_cascaded_on_this_thread() - nodes,
            0,
            "an identical rebuild styles no node"
        );
        assert_eq!(
            window.common.layout_window.as_ref().map(|lw| lw.frame_report.layout_passes),
            passes,
            "and lays nothing out"
        );
        assert_eq!(first_item(&window), list, "and its display list is the list it had");

        df_change(&state, |page| page.rows[30].text = "another text".to_string());
        let nodes = azul_core::styled_dom::nodes_cascaded_on_this_thread();
        df_rebuild(&mut window, &azul_layout::window::DiffFirstStep::ALL);
        assert_eq!(
            azul_core::styled_dom::nodes_cascaded_on_this_thread() - nodes,
            0,
            "a changed text styles no node"
        );
        // Hand the solver the diff when the DOM was untouched since the last pass so unchanged node
        // fingerprints are reused instead of re-hashed.
        let skips = window
            .common
            .layout_window
            .as_ref()
            .map_or(0, |lw| lw.layout_cache.last_fingerprint_skips);
        assert!(skips >= 150, "the solver hashed the changed text, not the page: {skips} skips");
    }

    /// How often [`dfb_layout`] ran (one test builds with it).
    static DFB_LAYOUTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// [`df_layout`] through `azul_core::dom::DomBuilder`: the same page, node for node and
    /// sheet for sheet, handed over as a `Dom` that carries its tree flat.
    extern "C" fn dfb_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::dom::{DomBuilder, NodeType};

        DFB_LAYOUTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (rows, dense, siblings) = data
            .downcast_ref::<DfPage>()
            .map(|page| (page.rows.clone(), page.dense, page.siblings))
            .expect("app state");
        let mut sheet = String::from(
            ".df-list { padding: 2px; } .df-row { padding: 4px; background: #eeeeee; } \
             .df-dense .df-row { padding: 1px; } .df-k1 { background: #ddddff; width: 200px; } \
             .df-k2 { color: #aa0000; font-size: 18px; } .df-k3 { margin-top: 3px; } \
             #df-id1 { background: #00ff00; } .df-row:hover { background: #ffff00; color: \
             #0000aa; } .df-extra { height: 6px; background: #cccccc; } .df-k2 .df-extra { \
             height: 9px; }",
        );
        if siblings {
            sheet.push_str(" .df-k1 + .df-row { margin-left: 6px; }");
        }
        let mut b = DomBuilder::new();
        b.open(NodeType::Body);
        b.set_css("margin: 0px; font-size: 14px;");
        b.add_component_css(azul_css::css::Css::from_string(sheet.into()));
        b.open(NodeType::Div);
        b.add_class_str("df-list");
        if dense {
            b.add_class_str("df-dense");
        }
        for row in &rows {
            b.open(NodeType::Div);
            b.add_class_str("df-row");
            b.add_class_str(&format!("df-k{}", row.kind));
            if row.id != 0 {
                b.add_id_str(&format!("df-id{}", row.id));
            }
            if !DF_PLACES[row.place].is_empty() {
                b.set_css(DF_PLACES[row.place]);
            }
            b.open(NodeType::Span);
            b.add_class_str("df-cell");
            b.add_text_str(&row.text);
            b.close();
            for n in 0..row.extra {
                b.open(NodeType::Div);
                b.add_class_str("df-extra");
                b.add_text_str(&format!("x{n}"));
                b.close();
            }
            b.close();
        }
        b.close();
        b.finish()
    }

    /// Verifies that `DomBuilder`-built DOMs take the same incremental exits as tree-built DOMs
    /// without expanding flat nodes (`flat_expansions_on_this_thread == 0`) when unchanged.
    #[test]
    fn a_builder_made_window_dom_rebuilt_unchanged_is_never_expanded() {
        use std::sync::atomic::Ordering::Relaxed;

        use azul_core::{
            callbacks::RelayoutReason, dom::flat_expansions_on_this_thread as expansions,
            styled_dom::nodes_cascaded_on_this_thread as cascaded,
        };
        use azul_layout::window::DiffFirstStep;

        use crate::desktop::shell2::common::{
            event::PlatformWindow, layout::LayoutRegenerateResult,
        };

        let flat_state = df_state_with(60, false);
        let tree_state = df_state_with(60, false);
        // Two windows: each has its own scrollbar keys (ids of a process-wide counter), so
        // the dumps are compared with those ids masked ([`df_mask_key_ids`]; the page
        // overflows: 60 rows are 1,429 px in a window of 600).
        let dump = |window: &HeadlessWindow| df_mask_key_ids(df_dump(window));

        let before = expansions();
        let mut flat = make_window_sized(&flat_state, dfb_layout, 400.0, 600.0);
        flat.regenerate_layout().expect("initial layout");
        assert!(
            expansions() > before,
            "premise: the first build arrives flat (there is no build before it to equal) \
             and is styled as the tree it stands for"
        );
        flat.regenerate_layout().expect("settle");
        let _ = flat.common.take_regeneration();
        let mut tree = df_window(&tree_state);
        assert_eq!(dump(&flat), dump(&tree), "the first build, built either way");

        // The same page again: read flat, kept, never a tree.
        let unchanged = |flat: &mut HeadlessWindow, what: &str| {
            let (calls, trees, nodes) = (DFB_LAYOUTS.load(Relaxed), expansions(), cascaded());
            flat.common.request_regeneration(RelayoutReason::RefreshDom);
            let result = flat.regenerate_layout().expect("the identical rebuild");
            let _ = flat.common.take_regeneration();
            assert_eq!(DFB_LAYOUTS.load(Relaxed) - calls, 1, "{what}: the callback built it");
            assert!(
                matches!(result, LayoutRegenerateResult::LayoutUnchanged),
                "{what}: the identical-rebuild exit"
            );
            assert_eq!(expansions() - trees, 0, "{what}: the flat DOM stayed flat");
            assert_eq!(cascaded() - nodes, 0, "{what}: no node styled");
        };
        unchanged(&mut flat, "the first identical rebuild");
        unchanged(&mut flat, "the second");
        assert_eq!(dump(&flat), dump(&tree), "after two identical rebuilds");

        // One changed text: the texts exit for both; the flat DOM becomes its tree once.
        for state in [&flat_state, &tree_state] {
            df_change(state, |page| page.rows[30].text = "another text".to_string());
        }
        let (trees, nodes) = (expansions(), cascaded());
        df_rebuild(&mut flat, &DiffFirstStep::ALL);
        assert_eq!(cascaded() - nodes, 0, "a changed text styles no node, built either way");
        assert_eq!(expansions() - trees, 1, "a rebuild that changed something reads the tree");
        df_rebuild(&mut tree, &DiffFirstStep::ALL);
        assert_eq!(dump(&flat), dump(&tree), "after a changed text");

        // One changed class: the same exit for both (the styled DOM kept, or not).
        for state in [&flat_state, &tree_state] {
            df_change(state, |page| page.rows[7].kind = (page.rows[7].kind + 1) % 4);
        }
        let before = work_of(&flat).kept_dom_rebuilds();
        df_rebuild(&mut flat, &DiffFirstStep::ALL);
        let flat_kept = work_of(&flat).kept_dom_rebuilds() - before;
        let before = work_of(&tree).kept_dom_rebuilds();
        df_rebuild(&mut tree, &DiffFirstStep::ALL);
        assert_eq!(
            flat_kept,
            work_of(&tree).kept_dom_rebuilds() - before,
            "a changed class takes the same exit"
        );
        assert_eq!(dump(&flat), dump(&tree), "after a changed class");

        // A row added (the tree changed), then the same page again.
        for state in [&flat_state, &tree_state] {
            df_change(state, |page| {
                let mut row = page.rows[3].clone();
                row.text = "a new row".to_string();
                page.rows.insert(10, row);
            });
        }
        df_rebuild(&mut flat, &DiffFirstStep::ALL);
        df_rebuild(&mut tree, &DiffFirstStep::ALL);
        assert_eq!(dump(&flat), dump(&tree), "after a row was added");
        unchanged(&mut flat, "identical again, after the tree changed");
        assert_eq!(dump(&flat), dump(&tree), "at the end");
    }

    /// `(rebuilds that kept the styled DOM, cascades, boxes the solver built fresh)` for one
    /// rebuild of a page of `rows` rows after `change`, with `steps` on.
    fn df_cost(
        rows: usize,
        steps: &[azul_layout::window::DiffFirstStep],
        change: impl FnOnce(&mut DfPage),
    ) -> (usize, usize, usize) {
        let state = df_state(rows);
        let mut window = df_window(&state);
        df_change(&state, change);
        let kept = work_of(&window).kept_dom_rebuilds();
        let cascades = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
        df_rebuild(&mut window, steps);
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        (
            lw.work.kept_dom_rebuilds() - kept,
            azul_core::styled_dom::compact_cache_rebuilds_on_this_thread() - cascades,
            lw.layout_cache.last_reconcile_fresh,
        )
    }

    /// One changed class keeps the styled DOM (one restyle, no second cascade) and the boxes
    /// the solver builds fresh do not grow with the page; with the step off, and for a row
    /// that came, the rebuild takes the full path.
    #[test]
    fn one_changed_class_keeps_the_styled_dom_and_lays_out_its_own_boxes() {
        use azul_layout::window::DiffFirstStep::{Nodes, Text};

        let class = |page: &mut DfPage| {
            let middle = page.rows.len() / 2;
            page.rows[middle].kind = (page.rows[middle].kind + 2) % 4;
        };
        let (kept_small, cascades_small, fresh_small) = df_cost(60, &[Text, Nodes], class);
        // 244 rows: its middle row wears the class the middle row of 60 wears.
        let (kept_large, cascades_large, fresh_large) = df_cost(244, &[Text, Nodes], class);
        assert_eq!((kept_small, kept_large), (1, 1), "the styled DOM is kept");
        assert_eq!((cascades_small, cascades_large), (1, 1), "one restyle, nothing twice");
        assert!(fresh_small >= 1, "premise: the solver saw the row ({fresh_small} fresh)");
        assert!(
            fresh_large <= fresh_small,
            "four times the rows, the same boxes: fresh {fresh_small} -> {fresh_large}"
        );

        assert_eq!(df_cost(60, &[Text], class).0, 0, "the step off: the full path");
        assert_eq!(df_cost(60, &[], class).0, 0, "every step off: the full path");
        let came = |page: &mut DfPage| {
            let row = page.rows[0].clone();
            page.rows.push(row);
        };
        assert_eq!(df_cost(60, &[Text, Nodes], came).0, 0, "a row came: another tree");
    }

    /// The names of `AZ_DIFF_FIRST`: `0` is no step, a list exactly its steps, anything else
    /// every step.
    #[test]
    fn the_steps_of_the_switch_are_named_one_by_one() {
        use azul_layout::window::{diff_first_steps_of, DiffFirstStep, WindowSwitches};

        let on = |value: &str| -> Vec<&'static str> {
            let bits = diff_first_steps_of(value);
            DiffFirstStep::ALL
                .into_iter()
                .enumerate()
                .filter(|(index, _)| bits & (1 << index) != 0)
                .map(|(_, step)| step.name())
                .collect()
        };
        assert_eq!(on("0"), Vec::<&str>::new());
        let every = vec!["text", "nodes", "style", "tree", "view", "list", "wlist", "tlist"];
        assert_eq!(on("1"), every);
        assert_eq!(on(""), every);
        assert_eq!(on("wlist,list"), vec!["list", "wlist"]);
        assert_eq!(on("tlist"), vec!["tlist"]);
        assert_eq!(
            on("text,nodes,style,tree,view"),
            vec!["text", "nodes", "style", "tree", "view"],
            "the state before `list`"
        );
        assert_eq!(on("list"), vec!["list"]);
        assert_eq!(on("tree"), vec!["tree"]);
        assert_eq!(on("text,nodes,style"), vec!["text", "nodes", "style"], "the state before `tree`");
        assert_eq!(on("text"), vec!["text"]);
        assert_eq!(on("nodes, style"), vec!["nodes", "style"]);
        assert_eq!(on("text,bogus"), vec!["text"], "an unknown name beside a known one is skipped");

        let mut switches = WindowSwitches::default();
        switches.set_diff_first_steps(Some(&[DiffFirstStep::Nodes]));
        let chosen = (
            switches.diff_first_step(DiffFirstStep::Text),
            switches.diff_first_step(DiffFirstStep::Nodes),
            switches.diff_first_enabled(),
        );
        assert_eq!(chosen, (false, true, true));
    }

    // Full rebuilds under a hovered node must preserve inherited `:hover` property values for child
    // text nodes.

    /// The app state of [`df10_layout`]: how many rows the page has.
    struct Df10Rows(usize);

    /// `body > .df10-row > span.df10-cell > text`, each row 40 px high; a hovered row's
    /// `color` (inherited by the cell and the text) is red, a resting one's black.
    extern "C" fn df10_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::events::{EventFilter, HoverEventFilter};
        let rows = data
            .downcast_ref::<Df10Rows>()
            .map(|rows| rows.0)
            .expect("app state");
        let mut body = Dom::create_body()
            .with_css("margin: 0px; font-size: 14px;")
            .with_component_css(azul_css::css::Css::from_string(
                ".df10-row { height: 40px; color: #000000; } .df10-row:hover { color: #ff0000; }"
                    .into(),
            ));
        for i in 0..rows {
            body = body.with_child(
                Dom::create_div()
                    .with_class("df10-row".into())
                    .with_callback(
                        EventFilter::Hover(HoverEventFilter::MouseEnter),
                        RefAny::new(()),
                        a3w_hover_noop as usize,
                    )
                    .with_child(Dom::create_span().with_class("df10-cell".into()).with_child(
                        Dom::create_text_do_not_use_without_block_level_wrapper(format!("row {i}")),
                    )),
            );
        }
        body
    }

    /// Color of the first row's text.
    fn df10_first_text_colour(window: &HeadlessWindow) -> Option<String> {
        let lw = window.common.layout_window.as_ref()?;
        let result = lw.layout_results.get(&azul_core::dom::DomId::ROOT_ID)?;
        result.display_list.items.iter().find_map(|item| match item {
            DisplayListItem::Text { color, .. } | DisplayListItem::TextLayout { color, .. } => {
                Some(format!("{color:?}"))
            }
            _ => None,
        })
    }

    /// Verifies that a tree-changing full rebuild (`AZ_DIFF_FIRST=0`) under a hovered row preserves
    /// the inherited hover text color.
    #[test]
    fn a_full_rebuild_keeps_the_hover_colour_the_hovered_row_hands_its_text() {
        let state = Arc::new(RefCell::new(RefAny::new(Df10Rows(3))));
        let mut window = make_window_sized(&state, df10_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
        let resting = df10_first_text_colour(&window);
        assert!(resting.is_some(), "premise: the first row paints a text");

        // Over the first row.
        step(&mut window, HeadlessEvent::MouseMove { x: 200.0, y: 20.0 });
        let hovered = df10_first_text_colour(&window);
        assert_ne!(hovered, resting, "premise: the hover reaches the text in the row");

        {
            let mut guard = state.borrow_mut();
            let any: &mut RefAny = &mut guard;
            let mut rows = any.downcast_mut::<Df10Rows>().expect("app state");
            rows.0 = 4;
        }
        df_rebuild(&mut window, &[]);
        assert_eq!(
            df10_first_text_colour(&window),
            hovered,
            "the row is still hovered after the rebuild: its text shows the colour it hands down"
        );
    }

    // Narrowing the `animation` gate to nodes a rebuild can restyle

    /// What the window's transitions are, as text: node, property, from, to.
    fn df_transitions(window: &HeadlessWindow) -> Vec<String> {
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let mut out: Vec<String> = lw
            .css_transitions
            .iter()
            .map(|t| format!("{:?} {:?}: {:?} -> {:?}", t.node, t.prop_type, t.from, t.to))
            .collect();
        out.sort();
        out
    }

    /// A page of 12 rows whose row 2 declares `animation: all 200ms`, after `change`, rebuilt
    /// with `steps`: `(rebuilds that kept the styled DOM, rebuilds reconciled first that kept
    /// rows, the transitions that run afterwards)`.
    fn df_cost_beside_an_animated_row(
        steps: &[azul_layout::window::DiffFirstStep],
        change: impl FnOnce(&mut DfPage),
    ) -> (usize, usize, Vec<String>) {
        let state = df_state_with(12, false);
        df_change(&state, |page| page.rows[2].place = 4);
        let mut window = df_window(&state);
        df_change(&state, change);
        let kept = work_of(&window).kept_dom_rebuilds();
        let tree = work_of(&window).tree_rebuilds_that_kept_rows();
        df_rebuild(&mut window, steps);
        (
            work_of(&window).kept_dom_rebuilds() - kept,
            work_of(&window).tree_rebuilds_that_kept_rows() - tree,
            df_transitions(&window),
        )
    }

    /// Verifies that an animated node elsewhere does not force unrelated class edits or row
    /// additions onto the full path, while edits to the animated row itself trigger transitions.
    #[test]
    fn an_animated_node_elsewhere_does_not_send_a_rebuild_down_the_full_path() {
        use azul_layout::window::DiffFirstStep::{Nodes, Style, Text, Tree};
        let all = [Text, Nodes, Style, Tree];

        let other_class = |page: &mut DfPage| page.rows[7].kind = (page.rows[7].kind + 1) % 4;
        let (kept, tree, transitions) = df_cost_beside_an_animated_row(&all, other_class);
        assert_eq!((kept, tree), (1, 0), "another row's class: the styled DOM is kept");
        assert!(transitions.is_empty(), "and nothing animates: {transitions:?}");

        let row_comes = |page: &mut DfPage| {
            let row = page.rows[0].clone();
            page.rows.push(row);
        };
        let (kept, tree, transitions) = df_cost_beside_an_animated_row(&all, row_comes);
        assert_eq!((kept, tree), (0, 1), "a row comes: reconciled first, rows kept");
        assert!(transitions.is_empty(), "and nothing animates: {transitions:?}");

        // Row 2 switches from `df-k2` (color/font-size) to `df-k1` (background/width).
        let its_own_class = |page: &mut DfPage| page.rows[2].kind = 1;
        let (kept, tree, transitions) = df_cost_beside_an_animated_row(&all, its_own_class);
        assert_eq!((kept, tree), (0, 1), "the animated row's class: not exit 1.46, exit 1.47");
        let (_, _, reference) = df_cost_beside_an_animated_row(&[], its_own_class);
        assert!(!reference.is_empty(), "premise: the full path starts transitions for it");
        assert_eq!(transitions, reference, "the same transitions as down the full path");
    }

    // Callback-written styles (`set_css_property`) on a kept arena must still lay out on the
    // requested rebuild even when the app's new DOM differs only in unrelated text.

    /// The app state of [`dfw_layout`]: how often the pad's handler ran.
    struct DfwMoves(usize);

    /// Pointer move handler advancing child `margin-left` by 10px via `set_css_property` and
    /// requesting a DOM rebuild without storing the margin in app state.
    extern "C" fn dfw_on_move(
        mut data: RefAny,
        mut info: azul_layout::callbacks::CallbackInfo,
    ) -> azul_core::callbacks::Update {
        use azul_css::props::{layout::LayoutMarginLeft, property::CssProperty};
        let moves = match data.downcast_mut::<DfwMoves>() {
            Some(mut state) => {
                state.0 += 1;
                state.0
            }
            None => return azul_core::callbacks::Update::DoNothing,
        };
        let pad = info.get_hit_node();
        if let Some(knob) = info.get_first_child(pad) {
            info.set_css_property(
                knob,
                CssProperty::const_margin_left(LayoutMarginLeft::const_px(10 * moves as isize)),
            );
        }
        azul_core::callbacks::Update::RefreshDom
    }

    /// `body > (div > "moves: N"), (div.dfw-pad[MouseMove] > div.dfw-knob)`: the caption is
    /// 20 px high whatever it says, the pad 300 x 100 below it, the knob 10 x 10 at the pad's
    /// top left.
    extern "C" fn dfw_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        use azul_core::events::{EventFilter, HoverEventFilter};
        let moves = data
            .downcast_ref::<DfwMoves>()
            .map(|state| state.0)
            .expect("app state");
        Dom::create_body()
            .with_css("margin: 0px; font-size: 14px;")
            .with_child(Dom::create_div().with_css("height: 20px;").with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(format!("moves: {moves}")),
            ))
            .with_child(
                Dom::create_div()
                    .with_class("dfw-pad".into())
                    .with_css("width: 300px; height: 100px; background: #dddddd;")
                    .with_callback(
                        EventFilter::Hover(HoverEventFilter::MouseMove),
                        data.clone(),
                        dfw_on_move as usize,
                    )
                    .with_child(
                        Dom::create_div()
                            .with_class("dfw-knob".into())
                            .with_css("width: 10px; height: 10px; background: #333333;"),
                    ),
            )
    }

    /// Verifies that callback-written `margin-left` moves the knob on every rebuild across full,
    /// text-only, and full diff-first pipelines.
    #[test]
    fn a_style_a_callback_wrote_is_laid_out_by_the_rebuild_it_asked_for() {
        use azul_layout::window::DiffFirstStep;

        let knob_x = |window: &HeadlessWindow| {
            rects_by_class(window, "dfw-knob").first().map(|r| r.origin.x)
        };
        let all = DiffFirstStep::ALL;
        let paths: [&[DiffFirstStep]; 3] = [&[], &[DiffFirstStep::Text], &all];
        for steps in paths {
            let state = Arc::new(RefCell::new(RefAny::new(DfwMoves(0))));
            let mut window = make_window_sized(&state, dfw_layout, 400.0, 200.0);
            window
                .common
                .layout_window
                .as_mut()
                .expect("a layout window")
                .switches
                .set_diff_first_steps(Some(steps));
            window.regenerate_layout().expect("initial layout");
            window.regenerate_layout().expect("settle");
            let _ = window.common.take_regeneration();
            let start = knob_x(&window).expect("the knob is laid out");
            let mut calls_per_move = Vec::new();
            let mut before = 0;
            for (i, x) in [100.0_f32, 120.0, 140.0, 160.0, 180.0].into_iter().enumerate() {
                step(&mut window, HeadlessEvent::MouseMove { x, y: 100.0 });
                let moves = state
                    .borrow_mut()
                    .downcast_ref::<DfwMoves>()
                    .map(|state| state.0)
                    .unwrap_or(0);
                calls_per_move.push(moves - before);
                before = moves;
                assert_eq!(
                    knob_x(&window),
                    Some(start + 10.0 * moves as f32),
                    "steps {steps:?}, move {i}: the handler ran {moves} times and wrote a \
                     margin of {} px, the knob is not there",
                    10 * moves
                );
            }
            assert!(
                calls_per_move[2..].iter().all(|calls| *calls >= 1),
                "premise (steps {steps:?}): the handler runs on every move inside the pad \
                 ({calls_per_move:?})"
            );
        }
    }

    // Diff-first `View` step: reconcile keyed `VirtualView` documents first and cascade only newly
    // entered labels.

    /// One label of [`dfv_render`]: its key, where it stands, which `dfv-k<kind>` it wears.
    #[derive(Clone)]
    struct DfvLabel {
        key: u64,
        left: f32,
        top: f32,
        kind: usize,
    }

    /// The app state of [`dfv_layout`] and the data of the view it builds.
    #[derive(Clone)]
    struct DfvLabels(Vec<DfvLabel>);

    /// `div.dfv-picture > (div.dfv-label.dfv-k<n>[key][left, top] > text)*` layout with class rules
    /// and optional `div.dfv-badge` descendant coloring for kinds 4 and 5.
    extern "C" fn dfv_render(
        data: RefAny,
        info: azul_core::callbacks::VirtualViewCallbackInfo,
    ) -> azul_core::callbacks::VirtualViewReturn {
        use azul_core::geom::{LogicalPosition, LogicalRect};
        let mut data = data;
        let labels = data
            .downcast_ref::<DfvLabels>()
            .map(|labels| labels.0.clone())
            .unwrap_or_default();
        let mut picture = Dom::create_div()
            .with_class("dfv-picture".into())
            .with_component_css(azul_css::css::Css::from_string(
                ".dfv-picture { position: relative; width: 100%; height: 100%; font-size: 10px; } \
                 .dfv-label { position: absolute; padding: 1px; background: #eeeeee; } \
                 .dfv-k1 { color: #aa0000; } .dfv-k2 { font-size: 12px; background: #ddddff; } \
                 .dfv-k3 { padding: 3px; } \
                 .dfv-badge { position: absolute; left: 0px; top: 0px; width: 4px; height: 4px; } \
                 .dfv-k4 .dfv-badge { background: #00aa00; } \
                 .dfv-k5 .dfv-badge { background: #aa00aa; }"
                    .into(),
            ));
        for label in &labels {
            let mut node = Dom::create_div()
                .with_class("dfv-label".into())
                .with_class(format!("dfv-k{}", label.kind).into())
                .with_key(label.key)
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(format!(
                    "L{}",
                    label.key
                )));
            if label.kind >= 4 {
                node = node.with_child(Dom::create_div().with_class("dfv-badge".into()));
            }
            // The label's OWN style (not a sheet hung on it), as the map view sets it.
            node.root
                .set_css(&format!("left: {}px; top: {}px;", label.left, label.top));
            picture = picture.with_child(node);
        }
        let size = info.get_bounds().get_logical_size();
        let rect = LogicalRect::new(LogicalPosition::zero(), size);
        azul_core::callbacks::VirtualViewReturn {
            dom: azul_core::dom::OptionDom::Some(picture),
            materialized: rect,
            virtual_rect: rect,
        }
    }

    extern "C" fn dfv_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        let labels = data
            .downcast_ref::<DfvLabels>()
            .map(|labels| DfvLabels(labels.0.clone()))
            .expect("app state");
        Dom::create_body().with_css("margin: 0px;").with_child(
            Dom::create_virtual_view(
                RefAny::new(labels),
                azul_core::callbacks::VirtualViewCallback::create(dfv_render),
            )
            .with_css("width: 380px; height: 280px;"),
        )
    }

    /// `count` labels on a grid, keys `first_key..`.
    fn dfv_labels(first_key: u64, count: usize) -> Vec<DfvLabel> {
        (0..count)
            .map(|i| DfvLabel {
                key: first_key + i as u64,
                left: (i % 20) as f32 * 18.0,
                top: (i / 20) as f32 * 9.0,
                kind: i % 4,
            })
            .collect()
    }

    fn dfv_window(state: &Arc<RefCell<RefAny>>) -> HeadlessWindow {
        let mut window = make_window_sized(state, dfv_layout, 400.0, 300.0);
        window.regenerate_layout().expect("initial layout");
        window.regenerate_layout().expect("settle");
        window.common.drain_virtual_view_updates();
        let _ = window.common.take_regeneration();
        window
    }

    fn dfv_change(state: &Arc<RefCell<RefAny>>, change: impl FnOnce(&mut Vec<DfvLabel>)) {
        let mut guard = state.borrow_mut();
        let any: &mut RefAny = &mut guard;
        let mut labels = any.downcast_mut::<DfvLabels>().expect("app state");
        change(&mut labels.0);
    }

    /// The view renders again from the app's state, with exactly `steps` of the diff-first
    /// pipeline on: a rebuild of the window's DOM (identical: the view is the same node)
    /// queues the view, the drain renders it.
    fn dfv_rerender(window: &mut HeadlessWindow, steps: &[azul_layout::window::DiffFirstStep]) {
        use crate::desktop::shell2::common::event::PlatformWindow;

        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .switches
            .set_diff_first_steps(Some(steps));
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        let result = window.regenerate_layout();
        window.common.drain_virtual_view_updates();
        window
            .common
            .layout_window
            .as_mut()
            .expect("a layout window")
            .switches
            .set_diff_first_steps(None);
        result.expect("the rebuild");
        let _ = window.common.take_regeneration();
    }

    /// The view's document: its `DomId`.
    fn dfv_child(window: &HeadlessWindow) -> Option<azul_core::dom::DomId> {
        let lw = window.common.layout_window.as_ref()?;
        lw.layout_results.keys().copied().find(|dom| dom.inner != 0)
    }

    /// Dumps every node (type, classes, state, box, resolved properties, compact entries), tag, and
    /// display-list item of a `VirtualView` document.
    fn dfv_dump(window: &HeadlessWindow) -> Vec<String> {
        use azul_core::{
            dom::{DomNodeId, NodeId},
            styled_dom::NodeHierarchyItemId,
        };

        let lw = window.common.layout_window.as_ref().expect("a layout window");
        let Some(child) = dfv_child(window) else {
            return vec!["no view document".to_string()];
        };
        let result = &lw.layout_results[&child];
        let styled = &result.styled_dom;
        let cache = styled.get_css_property_cache();
        let mut lines = Vec::new();
        for (index, node) in styled.node_data.as_ref().iter().enumerate() {
            let id = NodeId::new(index);
            let dom_node = DomNodeId {
                dom: child,
                node: NodeHierarchyItemId::from_crate_internal(Some(id)),
            };
            let state = styled.styled_nodes.as_ref()[index].styled_node_state;
            lines.push(format!(
                "node {index}: {:?} {:?} state {state:?} at {:?} size {:?} in {:?}",
                node.get_node_type(),
                node.get_ids_and_classes()
                    .iter()
                    .map(|class| format!("{class:?}"))
                    .collect::<Vec<_>>(),
                lw.get_node_position(dom_node),
                lw.get_node_size(dom_node),
                styled.node_hierarchy.as_ref()[index],
            ));
            let style: Vec<String> = azul_css::props::property::CssPropertyType::ALL
                .iter()
                .filter_map(|ty| cache.get_property(node, &id, &state, ty))
                .map(|property| format!("{property:?}"))
                .collect();
            lines.push(format!("style {index}: {style:?}"));
            if let Some(compact) = cache.compact_cache.as_ref() {
                lines.push(format!(
                    "compact {index}: {:?} {:?} {:?} {:?}",
                    compact.tier1_enums[index],
                    compact.tier2_dims[index],
                    compact.tier2_cold[index],
                    compact.tier2b_text[index],
                ));
            }
        }
        lines.push(format!("tags: {:?}", styled.tag_ids_to_node_ids));
        for (index, item) in result.display_list.items.iter().enumerate() {
            lines.push(match item {
                DisplayListItem::HitTestArea { bounds, .. } => {
                    format!("item {index}: hit area {bounds:?}")
                }
                DisplayListItem::Text {
                    glyphs,
                    font_size_px,
                    color,
                    clip_rect,
                    line_box,
                    source_node_index,
                    ..
                } => format!(
                    "item {index}: text {glyphs:?} {font_size_px} {color:?} {clip_rect:?} \
                     {line_box:?} {source_node_index:?}"
                ),
                DisplayListItem::TextLayout {
                    bounds,
                    font_size_px,
                    color,
                    ..
                } => format!("item {index}: text layout {bounds:?} {font_size_px} {color:?}"),
                other => format!("item {index}: {other:?}"),
            });
        }
        lines
    }

    /// Mutates `labels` for step `kind`: 0-1 pan all, 2-3 churn, 4 pan+churn, 5 class edit, 6
    /// reverse list, 7 no-op.
    fn dfv_mutate(labels: &mut Vec<DfvLabel>, next_key: &mut u64, kind: usize, picks: [usize; 6]) {
        let pan = |labels: &mut Vec<DfvLabel>, dx: f32, dy: f32| {
            for label in labels.iter_mut() {
                label.left += dx;
                label.top += dy;
            }
        };
        let mut enter = |labels: &mut Vec<DfvLabel>, at: usize, pick: usize| {
            let key = *next_key;
            *next_key += 1;
            let at = at.min(labels.len());
            labels.insert(
                at,
                DfvLabel {
                    key,
                    left: (pick % 300) as f32,
                    top: (pick % 7) as f32 * 30.0,
                    kind: pick % 4,
                },
            );
        };
        match kind {
            0 | 1 => pan(labels, picks[0] as f32 - 32.0, picks[1] as f32 * 0.5 - 16.0),
            2 | 3 => {
                for i in 0..=(picks[5] % 3) {
                    if labels.len() > 4 {
                        let gone = picks[i] % labels.len();
                        let _ = labels.remove(gone);
                    }
                    let at = picks[3 + i % 2] % (labels.len() + 1);
                    enter(labels, at, picks[i]);
                }
            }
            4 => {
                pan(labels, -(picks[0] as f32), 3.0);
                for i in 0..2 {
                    if labels.len() > 4 {
                        let _ = labels.remove(0);
                    }
                    let end = labels.len();
                    enter(labels, end, picks[1 + i]);
                }
            }
            5 => {
                let at = picks[0] % labels.len();
                labels[at].kind = picks[1] % 4;
            }
            6 => labels.reverse(),
            _ => {}
        }
    }

    /// Runs randomized `VirtualView` re-renders comparing `steps` against the full path across
    /// nodes, styles, compact entries, tags, boxes, and display lists; returns kept-row count.
    fn dfv_walk(steps: &[azul_layout::window::DiffFirstStep]) -> usize {
        let mut kept_rows = 0;
        for seed in [1u64, 7, 20261121] {
            let state_first = Arc::new(RefCell::new(RefAny::new(DfvLabels(dfv_labels(1, 24)))));
            let state_full = Arc::new(RefCell::new(RefAny::new(DfvLabels(dfv_labels(1, 24)))));
            let mut first = dfv_window(&state_first);
            let mut full = dfv_window(&state_full);
            let (mut key_first, mut key_full) = (1000_u64, 1000_u64);
            let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = |below: u64| {
                random = random
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((random >> 33) % below) as usize
            };
            for step_index in 0..32 {
                let kind = next(8);
                let picks = [next(64), next(64), next(64), next(64), next(64), next(64)];
                dfv_change(&state_first, |labels| dfv_mutate(labels, &mut key_first, kind, picks));
                dfv_change(&state_full, |labels| dfv_mutate(labels, &mut key_full, kind, picks));
                dfv_rerender(&mut first, steps);
                dfv_rerender(&mut full, &[]);
                let (left, right) = (dfv_dump(&first), dfv_dump(&full));
                let differs = left
                    .iter()
                    .zip(right.iter())
                    .position(|(a, b)| a != b)
                    .or((left.len() != right.len()).then_some(left.len().min(right.len())));
                assert!(
                    differs.is_none(),
                    "seed {seed}, step {step_index} (kind {kind}, picks {picks:?}, steps \
                     {steps:?}): line {differs:?} differs\n diff-first: {:?}\n full:       {:?}",
                    differs.and_then(|line| left.get(line)),
                    differs.and_then(|line| right.get(line)),
                );
            }
            kept_rows +=
                work_of(&first).tree_rebuilds_that_kept_rows() + work_of(&full).tree_rebuilds_that_kept_rows();
        }
        kept_rows
    }

    /// Verifies that incremental `VirtualView` re-renders match full rebuilds across all
    /// [`dfv_mutate`] step kinds.
    #[test]
    fn a_view_rendered_again_leaves_what_the_full_path_leaves() {
        use azul_layout::window::DiffFirstStep;
        let kept = dfv_walk(&[DiffFirstStep::View]);
        assert!(kept >= 30, "premise: the renders keep rows of the render before ({kept} did)");
        let _ = dfv_walk(&DiffFirstStep::ALL);
    }

    /// `(whole cascades, nodes the cascade ran for, boxes the view's solver built fresh,
    /// renders that kept rows)` for one re-render of a view of `count` labels after `change`,
    /// with `steps` on.
    fn dfv_cost(
        count: usize,
        steps: &[azul_layout::window::DiffFirstStep],
        change: impl FnOnce(&mut Vec<DfvLabel>),
    ) -> (usize, usize, usize, usize) {
        let state = Arc::new(RefCell::new(RefAny::new(DfvLabels(dfv_labels(1, count)))));
        let mut window = dfv_window(&state);
        dfv_change(&state, change);
        let whole = azul_core::styled_dom::compact_cache_rebuilds_on_this_thread();
        let nodes = azul_core::styled_dom::nodes_cascaded_on_this_thread();
        let kept = work_of(&window).tree_rebuilds_that_kept_rows();
        dfv_rerender(&mut window, steps);
        let child = dfv_child(&window).expect("the view's document");
        let lw = window.common.layout_window.as_ref().expect("a layout window");
        (
            azul_core::styled_dom::compact_cache_rebuilds_on_this_thread() - whole,
            azul_core::styled_dom::nodes_cascaded_on_this_thread() - nodes,
            lw.child_layout_caches
                .get(&child)
                .map_or(usize::MAX, |cache| cache.last_reconcile_fresh),
            lw.work.tree_rebuilds_that_kept_rows() - kept,
        )
    }

    /// Verifies that panning all keyed labels in a `VirtualView` (100 or 400 labels) runs zero node
    /// cascades and builds zero fresh layout boxes.
    #[test]
    fn a_view_whose_labels_all_moved_styles_no_node_and_keeps_every_box() {
        use azul_layout::window::DiffFirstStep::View;
        let pan = |labels: &mut Vec<DfvLabel>| {
            for label in labels.iter_mut() {
                label.left += 7.0;
                label.top += 3.0;
            }
        };
        for count in [100, 400] {
            let (whole, nodes, fresh, kept) = dfv_cost(count, &[View], pan);
            assert_eq!(kept, 1, "{count} labels: rows kept");
            assert_eq!((whole, nodes), (0, 0), "{count} labels: no node is cascaded");
            assert_eq!(fresh, 0, "{count} labels: every label keeps its box");
        }
        let (whole, nodes, _, kept) = dfv_cost(100, &[], pan);
        assert_eq!((kept, whole), (0, 1), "the full path: one whole cascade");
        assert_eq!(nodes, 1 + 2 * 100, "over the picture and every label with its text");
    }

    /// Verifies that changing one `VirtualView` label's class cascades only 2 nodes (label + text)
    /// and builds only its boxes across 100 and 400 labels.
    #[test]
    fn one_changed_label_of_a_view_styles_that_label() {
        use azul_layout::window::DiffFirstStep::View;
        let restyle_one = |labels: &mut Vec<DfvLabel>| {
            let at = labels.len() / 2;
            labels[at].kind = (labels[at].kind + 1) % 4;
        };
        for count in [100, 400] {
            let (whole, nodes, fresh, kept) = dfv_cost(count, &[View], restyle_one);
            assert_eq!(kept, 1, "{count} labels: the document is kept");
            assert_eq!((whole, nodes), (0, 2), "{count} labels: the label and its text");
            assert!(
                (1..=6).contains(&fresh),
                "{count} labels: the boxes of one label are built, {fresh} were"
            );
        }
    }

    // Diff-first `List` step: copy unchanged boxes' display-list runs in `VirtualView` re-renders
    // via `CascadedSince`.

    /// `(lists patched after a named cascade, lists patched across a changed tree, runs
    /// copied, paint calls of patched builds)` of `window` for one re-render of it after
    /// `change`, with `steps` on.
    fn dfv_list_cost(
        window: &mut HeadlessWindow,
        state: &Arc<RefCell<RefAny>>,
        steps: &[azul_layout::window::DiffFirstStep],
        change: impl FnOnce(&mut Vec<DfvLabel>),
    ) -> (usize, usize, usize, usize) {
        dfv_change(state, change);
        let before = df_patch_counters(window);
        dfv_rerender(window, steps);
        let after = df_patch_counters(window);
        (
            after.lists_patched_after_a_named_cascade - before.lists_patched_after_a_named_cascade,
            after.lists_patched_across_trees - before.lists_patched_across_trees,
            after.cached_runs_copied - before.cached_runs_copied,
            after.runs_painted_by_patched_builds - before.runs_painted_by_patched_builds,
        )
    }

    /// Re-renders `labels` after `change` with all steps vs `reference` and asserts identical view
    /// documents and display lists; returns cost metrics.
    fn dfv_list_against_full(
        labels: Vec<DfvLabel>,
        change: impl Fn(&mut Vec<DfvLabel>),
        reference: &[azul_layout::window::DiffFirstStep],
        what: &str,
    ) -> (usize, usize, usize, usize) {
        let state_list = Arc::new(RefCell::new(RefAny::new(DfvLabels(labels.clone()))));
        let state_full = Arc::new(RefCell::new(RefAny::new(DfvLabels(labels))));
        let mut with_list = dfv_window(&state_list);
        let mut in_full = dfv_window(&state_full);
        let cost = dfv_list_cost(
            &mut with_list,
            &state_list,
            &azul_layout::window::DiffFirstStep::ALL,
            &change,
        );
        let before = dfv_list_cost(&mut in_full, &state_full, reference, &change);
        assert_eq!(
            (before.0, before.1),
            (0, 0),
            "{what}: premise: without the step no list is patched for the cascade's names"
        );
        let dump = |window: &HeadlessWindow| {
            let mut lines = dfv_dump(window);
            if let Some(child) = dfv_child(window) {
                let lw = window.common.layout_window.as_ref().expect("a layout window");
                lines.extend(df_list_tables(&lw.layout_results[&child].display_list));
            }
            lines
        };
        let (left, right) = (dump(&with_list), dump(&in_full));
        let differs = left
            .iter()
            .zip(right.iter())
            .position(|(a, b)| a != b)
            .or((left.len() != right.len()).then_some(left.len().min(right.len())));
        assert!(
            differs.is_none(),
            "{what}: line {differs:?} of the view differs\n patched: {:?}\n in full: {:?}",
            differs.and_then(|line| left.get(line)),
            differs.and_then(|line| right.get(line)),
        );
        cost
    }

    /// Verifies that changing one `VirtualView` label's class patches the view display list
    /// (painting only that label and copying others) across 100 and 400 labels.
    #[test]
    fn one_changed_label_of_a_view_paints_that_label_and_copies_the_rest() {
        // Keep the same layout box size (changing kind 1 -> 2 alters color and
        // font-size/background) so the two views paint identically.
        let restyle_one = |labels: &mut Vec<DfvLabel>| {
            labels[41].kind = (labels[41].kind + 1) % 4;
        };
        let mut painted_at = Vec::new();
        for count in [100_usize, 400] {
            let (patched, _, copied, painted) = dfv_list_against_full(
                dfv_labels(1, count),
                restyle_one,
                &DF_BEFORE_LIST,
                "one label restyled",
            );
            assert_eq!(patched, 1, "{count} labels: the view's list is patched");
            // A label paints a background and a line of text: two runs each.
            assert!(
                copied >= count - 1,
                "{count} labels: the runs of the labels that stayed are copied ({copied})"
            );
            assert!(
                (1..=12).contains(&painted),
                "{count} labels: the runs of one label are painted, {painted} were"
            );
            painted_at.push(painted);
        }
        assert_eq!(
            painted_at[0], painted_at[1],
            "what is painted does not grow with the view"
        );
    }

    /// 5 % of the labels of a view are restyled where they stand: 5 % are painted and the
    /// rest copied, at 100 labels and at 400, and the list is a full emission's.
    #[test]
    fn a_view_that_restyled_5_percent_of_its_labels_paints_5_percent() {
        let restyle_some = |labels: &mut Vec<DfvLabel>| {
            for label in labels.iter_mut().step_by(20) {
                label.kind = (label.kind + 1) % 4;
            }
        };
        for count in [100_usize, 400] {
            let restyled = count / 20;
            let (patched, _, copied, painted) = dfv_list_against_full(
                dfv_labels(1, count),
                restyle_some,
                &DF_BEFORE_LIST,
                "5 % restyled",
            );
            assert_eq!(patched, 1, "{count} labels: the view's list is patched");
            assert!(
                copied >= count - restyled,
                "{count} labels: the labels that stayed are copied ({copied} runs)"
            );
            assert!(
                painted >= restyled && painted <= 6 * restyled + 8,
                "{count} labels: the runs of {restyled} labels are painted, {painted} were"
            );
        }
    }

    /// Verifies that panning all labels (new insets on every label) re-emits moved boxes while
    /// still copying static picture runs and matching full emission.
    #[test]
    fn a_view_whose_labels_all_moved_paints_every_label() {
        let pan = |labels: &mut Vec<DfvLabel>| {
            for label in labels.iter_mut() {
                label.left += 7.0;
                label.top += 3.0;
            }
        };
        for count in [100_usize, 400] {
            let (patched, _, copied, painted) = dfv_list_against_full(
                dfv_labels(1, count),
                pan,
                &DF_BEFORE_LIST,
                "every label moved",
            );
            assert_eq!(patched, 1, "{count} labels: the list is patched all the same");
            assert!(
                painted >= count,
                "{count} labels: every label is painted ({painted} paint calls)"
            );
            assert!(
                copied <= 8,
                "{count} labels: no label's run is copied ({copied} runs were)"
            );
        }
    }

    /// Verifies that when a `VirtualView` label changes class, a descendant badge with unchanged
    /// node data still re-emits with its updated color instead of being copied.
    #[test]
    fn a_node_the_cascade_reached_is_painted_though_its_box_is_clean() {
        let mut labels = dfv_labels(1, 40);
        for label in &mut labels {
            label.kind = 4;
        }
        let recolour_one = |labels: &mut Vec<DfvLabel>| labels[20].kind = 5;
        let (patched, _, copied, painted) = dfv_list_against_full(
            labels,
            recolour_one,
            &DF_BEFORE_LIST,
            "a badge recoloured by its label's class",
        );
        assert_eq!(patched, 1, "premise: the view's list is patched");
        assert!(copied >= 39, "premise: the other labels are copied ({copied} runs)");
        assert!(painted >= 1, "the badge is painted ({painted} paint calls)");
    }

    /// Verifies that appending 5% labels to a `VirtualView` (5 of 100, 20 of 400) patches across
    /// trees, copying existing labels and painting new ones.
    #[test]
    fn labels_that_enter_a_view_are_painted_and_the_others_copied() {
        for count in [100_usize, 400] {
            let entered = count / 20;
            let (_, across, copied, painted) = dfv_list_against_full(
                dfv_labels(1, count),
                move |labels: &mut Vec<DfvLabel>| labels.extend(dfv_labels(50_000, entered)),
                &DF_BEFORE_TLIST,
                "labels entered at the end",
            );
            assert_eq!(across, 1, "{count} labels: the list is patched across the changed tree");
            assert!(
                copied >= count,
                "{count} labels: the labels that stayed are copied ({copied} runs)"
            );
            assert!(
                painted >= entered && painted <= 8 * entered + 12,
                "{count} labels: the {entered} labels that entered are painted ({painted})"
            );
        }
    }

    /// Verifies that replacing 5% of `VirtualView` labels at the end cascades only new labels
    /// (10/201 at 100, 40/801 at 400); uneven mid-list exchanges renumber trailing boxes.
    #[test]
    fn a_view_that_exchanged_5_percent_of_its_labels_styles_5_percent() {
        use azul_layout::window::DiffFirstStep::View;
        let settle_at_the_end = |labels: &mut Vec<DfvLabel>| {
            let exchanged = labels.len() / 20;
            for label in labels.iter_mut() {
                label.left += 5.0;
                label.top += 2.0;
            }
            let kept = labels.len() - exchanged;
            labels.truncate(kept);
            labels.extend(dfv_labels(50_000, exchanged));
        };
        let settle_in_the_middle = |labels: &mut Vec<DfvLabel>| {
            let exchanged = labels.len() / 20;
            for label in labels.iter_mut() {
                label.left += 5.0;
                label.top += 2.0;
            }
            let from = labels.len() / 3;
            let _ = labels.splice(from..from + exchanged, dfv_labels(50_000, exchanged));
        };
        let (whole_small, nodes_small, fresh_small, kept_small) =
            dfv_cost(100, &[View], settle_at_the_end);
        let (whole_large, nodes_large, fresh_large, kept_large) =
            dfv_cost(400, &[View], settle_at_the_end);
        assert_eq!((kept_small, kept_large), (1, 1), "rows kept");
        assert_eq!((whole_small, whole_large), (0, 0), "no cascade over the whole view");
        assert_eq!((nodes_small, nodes_large), (10, 40), "the labels that entered: 2 nodes each");
        assert!(
            (5..=5 * 3 + 4).contains(&fresh_small) && (20..=20 * 3 + 4).contains(&fresh_large),
            "the solver builds the boxes of the labels that entered: {fresh_small} of 100, \
             {fresh_large} of 400"
        );
        // In the middle of the list: the same cascade.
        let (whole, nodes, _, kept) = dfv_cost(400, &[View], settle_in_the_middle);
        assert_eq!((kept, whole, nodes), (1, 0, 40), "exchanged in the middle of the list");
    }
}

#[cfg(test)]
mod native_backbuffer_reuse_law {
    use super::frame_may_reuse_previous_pixels;

    /// Steady state: same size, same canvas, unforced redraw, and output buffer holds the previous
    /// frame.
    #[test]
    fn a_steady_frame_reuses_the_previous_one() {
        assert!(frame_may_reuse_previous_pixels(
            false, false, false, false, true
        ));
    }

    #[test]
    fn a_shrink_a_recolour_and_a_forced_repaint_do_not() {
        // shrink (resize that did not preserve the pixels)
        assert!(!frame_may_reuse_previous_pixels(
            true, false, false, false, true
        ));
        // Canvas color changed under the reused pixels.
        assert!(!frame_may_reuse_previous_pixels(
            false, false, true, false, true
        ));
        // the shell asked for a full repaint
        assert!(!frame_may_reuse_previous_pixels(
            false, false, false, true, true
        ));
    }

    /// Verifies that growing a window into a freshly allocated zeroed backbuffer triggers a full
    /// repaint instead of incremental reuse.
    #[test]
    fn a_grow_into_a_freshly_allocated_backbuffer_is_a_full_repaint() {
        assert!(
            !frame_may_reuse_previous_pixels(true, true, false, false, false),
            "a grow-resize painted only its damage strips into a backbuffer that holds no \
             previous frame"
        );
    }

    /// Same law without a resize: the shell can hand over a fresh buffer at
    /// any time (a native frame drops the retained `last_frame`, so the next
    /// owned frame starts from a blank pixmap).
    #[test]
    fn a_frame_with_no_previous_pixels_anywhere_is_a_full_repaint() {
        assert!(
            !frame_may_reuse_previous_pixels(false, false, false, false, false),
            "an unchanged-size frame painted only its damage strips into a buffer that holds no \
             previous frame"
        );
    }
}

/// Tests for child windows opened via `CallbackInfo::create_window` (layout, create callbacks,
/// timers, threads, and debug-server reachability).
#[cfg(test)]
mod child_window_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use azul_core::{
        callbacks::{LayoutCallback, LayoutCallbackInfo, TimerCallbackReturn, Update},
        dom::Dom,
        refany::{OptionRefAny, RefAny},
        task::{TerminateTimer, TimerId},
    };
    use azul_layout::{
        callbacks::{Callback, CallbackInfo},
        timer::{Timer, TimerCallbackInfo},
    };

    use super::*;

    static CHILD_CREATED: AtomicUsize = AtomicUsize::new(0);
    static CHILD_LAYOUTS: AtomicUsize = AtomicUsize::new(0);
    static CHILD_TIMER_RUNS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn root_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body()
    }

    extern "C" fn child_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        CHILD_LAYOUTS.fetch_add(1, Ordering::SeqCst);
        Dom::create_body().with_child(Dom::create_div())
    }

    extern "C" fn child_timer(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
        CHILD_TIMER_RUNS.fetch_add(1, Ordering::SeqCst);
        TimerCallbackReturn::terminate_unchanged()
    }

    /// The child's create callback starts a timer, as AzMail's compose window does to put the
    /// caret into its editor once it is laid out.
    extern "C" fn child_created(data: RefAny, mut info: CallbackInfo) -> Update {
        CHILD_CREATED.fetch_add(1, Ordering::SeqCst);
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(data, child_timer as azul_layout::timer::TimerCallbackType, get_time),
        );
        Update::DoNothing
    }

    fn window(layout: azul_core::callbacks::LayoutCallbackType, id: &str) -> WindowCreateOptions {
        let mut opts = WindowCreateOptions::default();
        opts.window_state.layout_callback = LayoutCallback {
            cb: layout,
            ctx: OptionRefAny::None,
        };
        opts.window_state.window_id = id.into();
        opts.window_state.size.dimensions = azul_core::geom::LogicalSize::new(300.0, 200.0);
        opts
    }

    fn root() -> HeadlessWindow {
        root_with(root_layout)
    }

    fn root_with(layout: azul_core::callbacks::LayoutCallbackType) -> HeadlessWindow {
        use azul_core::icon::{IconProviderHandle, SharedIconProvider};
        HeadlessWindow::new(
            window(layout, "root"),
            Arc::new(RefCell::new(RefAny::new(()))),
            event::SharedUndoManager::new(),
            AppConfig::default(),
            SharedIconProvider::from_handle(IconProviderHandle::default()),
            Arc::new(FcFontCache::default()),
            None,
        )
        .unwrap()
    }

    #[test]
    fn a_window_opened_from_a_callback_is_laid_out_and_runs_its_timers() {
        let mut root = root();
        let mut child = window(child_layout, "child");
        child.create_callback =
            Some(Callback::create(child_created as azul_layout::callbacks::CallbackType)).into();
        root.queue_window_create(child);
        root.pump_children();
        assert_eq!(root.children.len(), 1, "the child window exists");
        assert_eq!(CHILD_CREATED.load(Ordering::SeqCst), 1, "its create callback ran once");
        assert!(CHILD_LAYOUTS.load(Ordering::SeqCst) >= 1, "it was laid out");
        assert!(
            root.children[0]
                .common
                .layout_window
                .as_ref()
                .is_some_and(|lw| !lw.layout_results.is_empty()),
            "it has a layout result"
        );
        for _ in 0..3 {
            root.pump_children();
        }
        assert_eq!(CHILD_TIMER_RUNS.load(Ordering::SeqCst), 1, "its timer ran");
        assert_eq!(CHILD_CREATED.load(Ordering::SeqCst), 1, "created once, pumped many times");
    }

    /// Verifies that a child window opened from a callback shares its opener's `RegisteredFonts`.
    #[test]
    fn a_window_opened_from_a_callback_shares_the_registered_fonts_of_its_opener() {
        let fonts = |window: &HeadlessWindow| {
            Arc::clone(
                &window
                    .common
                    .layout_window
                    .as_ref()
                    .expect("a layout window")
                    .font_manager
                    .registered_fonts,
            )
        };
        let mut opener = root();
        opener.queue_window_create(window(root_layout, "child"));
        opener.pump_children();
        assert_eq!(opener.children.len(), 1, "the child window exists");
        assert!(
            Arc::ptr_eq(&fonts(&opener), &fonts(&opener.children[0])),
            "the child draws with the registered fonts of its opener"
        );

        let mut alone = root_with(root_layout);
        assert!(
            !Arc::ptr_eq(&fonts(&opener), &fonts(&alone)),
            "a window built on its own has registered fonts of its own"
        );
        alone.share_registered_fonts(&fonts(&opener));
        assert!(
            Arc::ptr_eq(&fonts(&opener), &fonts(&alone)),
            "and takes the ones it is given"
        );
    }

    static ROOT_LAYOUTS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn counting_root_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        ROOT_LAYOUTS.fetch_add(1, Ordering::SeqCst);
        Dom::create_body()
    }

    /// What AzMail's compose window answers when a mail is sent: the main window must show it
    /// in Sent Items.
    extern "C" fn refresh_all_timer(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
        TimerCallbackReturn {
            should_update: Update::RefreshDomAllWindows,
            should_terminate: TerminateTimer::Terminate,
        }
    }

    extern "C" fn child_refreshing_everything(data: RefAny, mut info: CallbackInfo) -> Update {
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(
                data,
                refresh_all_timer as azul_layout::timer::TimerCallbackType,
                get_time,
            ),
        );
        Update::DoNothing
    }

    extern "C" fn quiet_child_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        Dom::create_body()
    }

    /// Verifies that `Update::RefreshDomAllWindows` from a timer, thread write-back, or finished
    /// request rebuilds all app windows.
    #[test]
    fn a_child_timer_answering_refresh_all_windows_rebuilds_the_root() {
        let mut root = root_with(counting_root_layout);
        root.regenerate_layout().expect("the root's first layout");
        let _ = root.common.take_regeneration();
        let before = ROOT_LAYOUTS.load(Ordering::SeqCst);
        let mut child = window(quiet_child_layout, "child");
        child.create_callback = Some(Callback::create(
            child_refreshing_everything as azul_layout::callbacks::CallbackType,
        ))
        .into();
        root.queue_window_create(child);
        for _ in 0..3 {
            root.pump_children();
            root.pump_once(true);
        }
        assert!(
            ROOT_LAYOUTS.load(Ordering::SeqCst) > before,
            "the root was rebuilt for the child's RefreshDomAllWindows"
        );
    }

    /// A `<transient-window>`'s popup, as the owner's sync opens one (a Modal's window, a
    /// Popover's, a combobox's list): a `Menu`-type window whose layout ctx is its mailbox.
    fn transient_popup(owner: &HeadlessWindow) -> (WindowCreateOptions, RefAny) {
        transient_popup_showing(owner, Dom::create_div())
    }

    /// [`transient_popup`] whose mailbox holds `content`: what the owner's subtree put there.
    fn transient_popup_showing(
        owner: &HeadlessWindow,
        content: Dom,
    ) -> (WindowCreateOptions, RefAny) {
        use azul_core::{
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            id::NodeId,
            transient::TransientWindowConfig,
        };
        use azul_layout::transient::{placement_for, transient_dom_id, OpenTransientWindow};
        let open = OpenTransientWindow {
            source_node: NodeId::new(1),
            content_dom: transient_dom_id(0),
            placement: placement_for(
                NodeId::new(1),
                LogicalRect::new(LogicalPosition::new(0.0, 0.0), LogicalSize::new(300.0, 200.0)),
                &TransientWindowConfig::opened(),
            ),
            content_size: LogicalSize::new(200.0, 120.0),
            surface: OptionRefAny::None,
            torn: None,
            anchor_override: None,
            attr_torn: false,
            overlay: None,
        };
        crate::desktop::shell2::common::transient::popup_create_options(
            0,
            owner.common.current_window_state(),
            &open,
            content,
            None,
            false,
            None,
            &[],
        )
    }

    fn child_ids(owner: &HeadlessWindow) -> Vec<String> {
        owner
            .children
            .iter()
            .map(|c| c.common.current_window_state().window_id.as_str().to_string())
            .collect()
    }

    /// Verifies that an owner dismissing its window-based menus does not close `Menu`-typed
    /// transient popups, which are owned by their node and handle Escape via transient dismissal.
    #[test]
    fn the_owner_dismisses_its_menu_windows_but_not_its_transient_popups() {
        let mut root = root();
        let mut menu = window(root_layout, "azul-menu");
        menu.window_state.flags.window_type = azul_core::window::WindowType::Menu;
        let (popup, _mailbox) = transient_popup(&root);
        root.queue_window_create(menu);
        root.queue_window_create(popup);
        root.pump_children();
        let mut ids = child_ids(&root);
        ids.sort();
        assert_eq!(ids, vec!["azul-menu".to_string(), "azul-transient".to_string()]);

        assert!(root.dismiss_menu_windows(), "a window-based menu was open");
        assert_eq!(
            child_ids(&root),
            vec!["azul-transient".to_string()],
            "the menu closed; the transient popup is its node's to close"
        );
        assert!(
            !root.dismiss_menu_windows(),
            "a transient popup alone is no menu to dismiss"
        );
    }

    /// Verifies that closing a window closes transient popups it opened, including nested popups
    /// hoisted into the root window's children.
    #[test]
    fn a_closing_window_closes_the_popups_it_opened() {
        use azul_core::{
            geom::{LogicalPosition, LogicalRect, LogicalSize},
            id::NodeId,
            transient::TransientWindowConfig,
        };
        use crate::desktop::shell2::common::transient::{poll_popup, PopupAction};

        let mut root = root();
        root.regenerate_layout().expect("the window's first layout");
        let (popup, mailbox) = transient_popup(&root);
        {
            let lw = root
                .common
                .layout_window
                .as_mut()
                .expect("a laid-out window has its layout window");
            let placement = azul_layout::transient::placement_for(
                NodeId::new(1),
                LogicalRect::new(LogicalPosition::new(0.0, 0.0), LogicalSize::new(300.0, 200.0)),
                &TransientWindowConfig::opened(),
            );
            let opened = lw
                .transient_windows
                .reconcile(&[placement], |_, _| Some(LogicalSize::new(200.0, 120.0)))
                .opened;
            assert_eq!(opened.len(), 1, "the window opened a popup");
            lw.transient_windows
                .get_mut(opened[0])
                .expect("the popup is open")
                .surface = OptionRefAny::Some(mailbox);
        }
        assert_eq!(poll_popup(&popup.window_state), PopupAction::Nothing);

        root.close();

        assert_eq!(
            poll_popup(&popup.window_state),
            PopupAction::Close,
            "the popup was told to close with the window that opened it"
        );
        assert!(
            root.common
                .layout_window
                .as_ref()
                .is_some_and(|lw| lw.transient_windows.open_windows().is_empty()),
            "the closed window holds no open popup"
        );
    }

    /// Verifies that a key forwarded by an owner to a transient popup is replayed immediately on
    /// the popup.
    #[test]
    fn a_key_the_owner_forwards_to_its_popup_is_replayed_by_the_popup_at_once() {
        use azul_core::window::{KeyboardState, OptionVirtualKeyCode};

        use crate::desktop::shell2::common::transient::{
            forward_key, has_forwarded_keys, ForwardedKey,
        };
        let mut root = root();
        let (popup, mailbox) = transient_popup(&root);
        root.queue_window_create(popup);
        root.pump_children();
        assert_eq!(child_ids(&root), vec!["azul-transient".to_string()]);

        let mut keyboard = KeyboardState::default();
        keyboard.current_virtual_keycode = Some(VirtualKeyCode::Escape).into();
        keyboard.pressed_virtual_keycodes = vec![VirtualKeyCode::Escape].into();
        assert!(forward_key(
            &mailbox,
            ForwardedKey {
                keyboard,
                previous_key: OptionVirtualKeyCode::None,
                text: None,
            },
        ));
        assert!(has_forwarded_keys(root.children[0].common.current_window_state()));

        root.deliver_forwarded_keys();
        assert!(
            root.children
                .iter()
                .all(|c| !has_forwarded_keys(c.common.current_window_state())),
            "the popup replayed the forwarded key in the owner's pass"
        );
    }

    const PAY_PAGE: &str = "https://pay.example/fields#cs=secret";

    static OWNER_LAYOUTS: AtomicUsize = AtomicUsize::new(0);
    static PAGE_OWNER_LAYOUTS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn counting_owner_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        OWNER_LAYOUTS.fetch_add(1, Ordering::SeqCst);
        Dom::create_body()
    }

    extern "C" fn counting_page_owner_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        PAGE_OWNER_LAYOUTS.fetch_add(1, Ordering::SeqCst);
        Dom::create_body()
    }

    /// What AzDrive's payment popover answers when its card page says which card is typed (a
    /// navigation to `_bridge/brand?v=visa`, cancelled): the state the owner's layout reads
    /// changed - the popup's content is built there.
    extern "C" fn page_said_the_brand(_data: RefAny, mut info: CallbackInfo) -> Update {
        info.prevent_default();
        Update::RefreshDom
    }

    /// The same page in a window of its own, whose answer is for every window (a sign-in that
    /// the main window shows the account of).
    extern "C" fn page_signed_in(_data: RefAny, mut info: CallbackInfo) -> Update {
        info.prevent_default();
        Update::RefreshDomAllWindows
    }

    fn page_with(callback: azul_layout::callbacks::CallbackType) -> Dom {
        Dom::create_body().with_css("margin: 0;").with_child(
            Dom::create_webview(azul_css::AzString::from(PAY_PAGE))
                .with_css("display: block; width: 200px; height: 100px;")
                .with_callback(
                    azul_core::events::EventFilter::Component(
                        azul_core::events::ComponentEventFilter::WebViewNavigationRequested,
                    ),
                    RefAny::new(()),
                    callback as usize,
                ),
        )
    }

    extern "C" fn page_window_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
        page_with(page_signed_in)
    }

    /// The page in `window` navigates to `url`, as its script would; the callbacks run at the
    /// window's next turn.
    fn page_navigates(window: &mut HeadlessWindow, url: &str) {
        let lw = window
            .common
            .layout_window
            .as_mut()
            .expect("a laid-out window has its layout window");
        let id = lw
            .webviews
            .views()
            .first()
            .map(|view| view.id)
            .expect("the window shows the page");
        lw.webviews
            .push_simulated(azul_layout::managers::webview::WebViewReport {
                id,
                request: 0,
                event: azul_core::webview::WebViewEvent::NavigationRequested(
                    azul_core::webview::WebViewNavigation {
                        url: azul_css::AzString::from(url),
                        is_redirect: false,
                    },
                ),
            });
    }

    /// Verifies that a `RefreshDom` from a popup's web view callback rebuilds the owner window so
    /// the popup mirrors the updated subtree.
    #[test]
    fn a_popups_web_view_callback_asking_for_a_rebuild_rebuilds_its_owner() {
        let mut root = root_with(counting_owner_layout);
        root.regenerate_layout().expect("the owner's first layout");
        let _ = root.common.take_regeneration();
        let (popup, _mailbox) = transient_popup_showing(&root, page_with(page_said_the_brand));
        root.queue_window_create(popup);
        for _ in 0..2 {
            root.pump_children();
            root.pump_once(true);
        }
        let before = OWNER_LAYOUTS.load(Ordering::SeqCst);
        page_navigates(&mut root.children[0], "https://pay.example/_bridge/brand?v=visa");
        for _ in 0..3 {
            root.pump_children();
            root.pump_once(true);
        }
        let navigation = root.children[0]
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.webviews.views().first())
            .and_then(|view| view.navigations.last())
            .map(|n| n.allowed);
        assert_eq!(navigation, Some(false), "the popup's callback heard the page and cancelled");
        assert!(
            OWNER_LAYOUTS.load(Ordering::SeqCst) > before,
            "the owner was rebuilt for its popup's web view callback"
        );
    }

    /// A web view callback's `RefreshDomAllWindows` rebuilds every window of the app, as it does
    /// from an event handler or a timer: the web view pump took it for a rebuild of its own
    /// window only.
    #[test]
    fn a_web_view_callback_answering_refresh_all_windows_rebuilds_the_root() {
        let mut root = root_with(counting_page_owner_layout);
        root.regenerate_layout().expect("the root's first layout");
        let _ = root.common.take_regeneration();
        root.queue_window_create(window(page_window_layout, "sign-in"));
        for _ in 0..2 {
            root.pump_children();
            root.pump_once(true);
        }
        let before = PAGE_OWNER_LAYOUTS.load(Ordering::SeqCst);
        page_navigates(&mut root.children[0], "https://pay.example/_bridge/result?v=succeeded");
        for _ in 0..3 {
            root.pump_children();
            root.pump_once(true);
        }
        assert!(
            PAGE_OWNER_LAYOUTS.load(Ordering::SeqCst) > before,
            "the root was rebuilt for the web view's RefreshDomAllWindows"
        );
    }

    /// Verifies that an owned window (`owned: true`) closes when its owner closes.
    #[test]
    fn an_owned_window_closes_with_the_window_that_opened_it() {
        let mut root = root();
        root.queue_window_create(window(root_layout, "editor"));
        root.pump_children();
        let mut options = window(root_layout, "options");
        options.owned = true;
        root.children[0].queue_window_create(options);
        root.pump_children();
        root.pump_children();
        let mut ids = child_ids(&root);
        ids.sort();
        assert_eq!(ids, vec!["editor".to_string(), "options".to_string()]);

        let editor = root
            .children
            .iter_mut()
            .find(|c| c.common.current_window_state().window_id.as_str() == "editor")
            .unwrap();
        editor.close();
        for _ in 0..3 {
            root.pump_children();
        }
        assert!(child_ids(&root).is_empty(), "the owned window closed with its owner");
    }

    /// Verifies that an unowned child window outlives a closed root window while owned windows and
    /// menus close with the root.
    #[test]
    fn a_window_the_root_does_not_own_outlives_it() {
        let mut root = root();
        root.queue_window_create(window(root_layout, "compose"));
        let mut options = window(root_layout, "options");
        options.owned = true;
        root.queue_window_create(options);
        let mut menu = window(root_layout, "azul-menu");
        menu.window_state.flags.window_type = azul_core::window::WindowType::Menu;
        root.queue_window_create(menu);
        root.pump_children();
        assert_eq!(child_ids(&root).len(), 3);

        root.close();
        assert!(root.hand_over_from_closed_root(), "the compose window is left");
        for _ in 0..3 {
            root.pump_children();
        }
        assert_eq!(child_ids(&root), vec!["compose".to_string()]);

        root.children[0].close();
        root.pump_children();
        assert!(root.children.is_empty());
        assert!(!root.hand_over_from_closed_root(), "no window is left");
    }

    /// A window closes while a fingerprint prompt it opened is still on the screen. The person
    /// answers it then, and the window that is left hears the answer.
    #[test]
    fn the_answer_to_a_prompt_of_a_closed_window_reaches_the_window_that_is_left() {
        use azul_core::biometric::BiometricResult;

        fn open_a_prompt(
            window: &mut HeadlessWindow,
        ) -> azul_layout::managers::shared_queue::SharedQueue<BiometricResult> {
            let lw = window.common.layout_window.as_mut().unwrap();
            lw.biometric_manager.mark_requests_dispatched(1);
            lw.app_services.biometric.results.clone()
        }
        fn heard(window: &mut HeadlessWindow) -> Option<BiometricResult> {
            let lw = window.common.layout_window.as_mut().unwrap();
            crate::desktop::shell2::common::capability_pump::pump(lw);
            lw.biometric_manager.last_result()
        }

        let mut root = root();
        root.queue_window_create(window(root_layout, "compose"));
        root.queue_window_create(window(root_layout, "contacts"));
        root.pump_children();

        // A child closes: the root hears it.
        let sheet = open_a_prompt(&mut root.children[1]);
        root.children[1].close();
        root.pump_children();
        assert_eq!(child_ids(&root), vec!["compose".to_string()]);
        sheet.push(BiometricResult::Cancelled);
        assert_eq!(heard(&mut root), Some(BiometricResult::Cancelled));

        // The root closes: the child hears it.
        let sheet = open_a_prompt(&mut root);
        root.close();
        assert!(root.hand_over_from_closed_root());
        sheet.push(BiometricResult::Authenticated);
        assert_eq!(heard(&mut root.children[0]), Some(BiometricResult::Authenticated));
    }
}

