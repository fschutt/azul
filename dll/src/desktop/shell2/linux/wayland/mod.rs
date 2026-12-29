//! Wayland backend implementing `PlatformWindow` for Linux via `dlopen`.
//!
//! - Rendering: EGL + WebRender GPU path with `wl_shm` CPU fallback (double-buffered, fractional scaling via `wp_viewporter`).
//! - Input and IME: multi-seat XKB keyboard/pointer/touch/tablet handling and `zwp_text_input_v3` with GTK IM fallback.
//! - Surfaces and desktop integration: `xdg_toplevel`, `xdg_popup` menus/tooltips, clipboard/primary selection, KDE blur, and D-Bus inhibit.
//! - Protocol constraints: client-side key repeat, compositor-controlled placement, and explicit `wl_buffer.release` ownership tracking.

use crate::desktop::shell2::common::window_top::{MoveRefusal, WindowMenu, WindowMove};
use crate::impl_platform_window_getters;

// OS-level trace uses a runtime switch instead of `feature = "logging"` so
// applications built with `default-features = false` retain platform diagnostics.
//   AZ_WL_TRACE=1                 -> on
//   AZ_LOG=trace | debug | 1 | on -> on (`AZ_LOG=off/0/none` forces off)
// Fatal connection/protocol errors print unconditionally.

/// Runtime gate for [`wl_trace!`].
///
/// Delegates to [`azul_core::log_filter`] so `AZ_LOG` filter rules apply uniformly.
/// `AZ_WL_TRACE=1` (`forced`, `LinuxSettings::wl_trace`) enables only this trace.
pub(super) fn wl_trace_enabled(forced: bool) -> bool {
    if forced {
        return true;
    }
    azul_core::log_filter::enabled(
        azul_core::log_filter::Category::Platform,
        azul_core::log_filter::Level::Debug,
    )
}

/// Wayland/OS-level trace line. Prefixed `[WL]` so a run log can be filtered
/// down to the platform layer with a single grep. The first argument is
/// `AZ_WL_TRACE` as the app read it (`LinuxSettings::wl_trace`).
macro_rules! wl_trace {
    ($forced:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::linux::wayland::wl_trace_enabled($forced) {
            // Route through the shared log sink for consistent timestamps and `AZ_LOG_FILE` output.
            $crate::desktop::shell2::common::log_gate::emit(
                $crate::desktop::shell2::common::debug_server::LogLevel::Debug,
                $crate::desktop::shell2::common::debug_server::LogCategory::Platform,
                format!("[WL] {}", format_args!($($arg)*)),
            );
        }
    };
}
pub(super) use wl_trace;

/// Atomic counters tracking `CpuFallbackState` pool creations vs. configure events.
/// Always maintained so counts are available whenever tracing is enabled.
pub(super) static POOLS_CREATED: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
pub(super) static POOLS_DESTROYED: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
/// `xdg_toplevel.configure` events seen, and how many of those changed the size.
pub(super) static CONFIGURES_SEEN: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
pub(super) static CONFIGURES_RESIZED: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);

/// Format the errno returned by `wl_display_get_error`.
///
/// - `EPIPE`: compositor already closed the socket before write; check compositor logs for the prior violation.
/// - `EPROTO`: libwayland raised a local protocol error; `wl_display_get_protocol_error` identifies the object and code.
pub(super) fn errno_name(e: i32) -> &'static str {
    match e {
        0 => "no error",
        libc::EPIPE => "EPIPE — compositor closed the socket before this write",
        libc::EPROTO => "EPROTO — protocol error",
        libc::ECONNRESET => "ECONNRESET",
        libc::EINVAL => "EINVAL",
        libc::ENOMEM => "ENOMEM",
        _ => "see errno(3)",
    }
}

/// Parse an unread `wl_display.error` event (object 1, opcode 0) from `bytes`.
///
/// When a write hits a closed socket first, libwayland latches `EPIPE` and leaves the queued
/// error in the kernel receive buffer. `bytes` is a `MSG_PEEK` slice that may start mid-message,
/// so every offset is checked for a NUL-terminated string matching header size `padded_len + 20`.
pub(super) fn find_display_error_event(bytes: &[u8]) -> Option<(u32, u32, String)> {
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|w| u32::from_ne_bytes([w[0], w[1], w[2], w[3]]))
    };
    (0..bytes.len()).find_map(|at| {
        if word(at)? != 1 {
            return None;
        }
        let size_opcode = word(at + 4)?;
        let (size, opcode) = ((size_opcode >> 16) as usize, size_opcode & 0xffff);
        let (object, code, len) = (word(at + 8)?, word(at + 12)?, word(at + 16)? as usize);
        if opcode != 0 || len == 0 || size != 20 + ((len + 3) & !3) {
            return None;
        }
        let text = bytes.get(at + 20..at + 20 + len)?;
        let (nul, message) = text.split_last()?;
        (*nul == 0).then(|| (object, code, String::from_utf8_lossy(message).into_owned()))
    })
}

/// Wall-clock timestamp (ms) of the previous `poll_event`.
/// Used on disconnect to detect an event-loop stall that caused the server to drop the client without a protocol error.
static LAST_POLL_MS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn wall_clock_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Trim IME surrounding text to `zwp_text_input_v3.set_surrounding_text`'s size budget,
/// keeping the cursor (and anchor when it fits) inside the returned window.
///
/// `set_surrounding_text` specifies a 4000-byte limit and libwayland enforces a ~4096-byte
/// per-message wire cap; exceeding it fails the send and disconnects the client.
/// Returns `(window_byte_range, cursor_in_window, anchor_in_window)` with rebased, clamped offsets.
fn trim_surrounding_text(
    text: &str,
    cursor_byte: usize,
    anchor_byte: usize,
) -> (core::ops::Range<usize>, i32, i32) {
    /// Comfortably under both the 4000-byte protocol budget and libwayland's
    /// 4096-byte message cap (which must also fit the header + two ints).
    const BUDGET: usize = 3800;

    let len = text.len();
    // Defensive: offsets are computed from a parallel text extraction and may
    // disagree with `text` — clamp instead of trusting them.
    let cursor = cursor_byte.min(len);
    let anchor = anchor_byte.min(len);

    if len <= BUDGET {
        return (0..len, cursor as i32, anchor as i32);
    }

    let (lo, hi) = (cursor.min(anchor), cursor.max(anchor));
    // Center the window on the selection when it fits, or on the cursor when
    // the selection exceeds the budget.
    let (centre_lo, centre_hi) = if hi - lo <= BUDGET {
        (lo, hi)
    } else {
        (cursor, cursor)
    };
    let slack = BUDGET - (centre_hi - centre_lo);
    let mut start = centre_lo.saturating_sub(slack / 2);
    let mut end = (start + BUDGET).min(len);
    start = end.saturating_sub(BUDGET);

    // Snap inward to UTF-8 char boundaries so the window neither exceeds the
    // budget nor splits a multi-byte character.
    while start < len && !text.is_char_boundary(start) {
        start += 1;
    }
    while end > start && !text.is_char_boundary(end) {
        end -= 1;
    }

    let rebase = |b: usize| -> i32 { (b.clamp(start, end) - start) as i32 };
    (start..end, rebase(cursor), rebase(anchor))
}

/// One-line pool census: created / destroyed / still live.
pub(super) fn pool_census() -> String {
    use core::sync::atomic::Ordering::Relaxed;
    let c = POOLS_CREATED.load(Relaxed);
    let d = POOLS_DESTROYED.load(Relaxed);
    format!(
        "pools created={c} destroyed={d} live={}",
        c.saturating_sub(d)
    )
}

pub mod clipboard;
mod defines;
mod dlopen;
mod events;
mod foreign;
mod gl;
pub mod menu;
pub(crate) mod screencopy;
mod shm;
mod tooltip;

use std::{
    cell::RefCell,
    ffi::{c_void, CString},
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
};

use azul_core::{
    callbacks::LayoutCallbackInfo,
    dom::DomId,
    events::{MouseButton, ProcessEventResult},
    geom::LogicalPosition,
    gl::{GlContextPtr, OptionGlContextPtr},
    hit_test::{DocumentId, FullHitTest},
    refany::RefAny,
    resources::{AppConfig, Au, DpiScaleFactor, IdNamespace, ImageCache, RendererResources},
    window::{
        CursorPosition, HwAcceleration, KeyboardState, Monitor, MouseCursorType, MouseState,
        RawWindowHandle, RendererType, WaylandHandle, WindowDecorations,
    },
};
use azul_css::corety::OptionU32;
use azul_layout::{
    managers::{hover::InputPointId, webview::WebViewPointer},
    window::LayoutWindow,
    window_state::{FullWindowState, WindowCreateOptions},
    ScrollbarDragState,
};
use rust_fontconfig::FcFontCache;
use webrender::Renderer as WrRenderer;

use self::{
    defines::*,
    dlopen::{Library, Wayland, Xkb},
};
use super::{
    common::{compose::ComposeAction, gl::GlFunctions},
    x11::accessibility::LinuxAccessibilityAdapter,
};
use crate::{
    desktop::{
        app_settings::AppSettings,
        shell2::common::{
            debug_server::LogCategory,
            event::{
                self, scrollbar_stops_the_button_event, PlatformWindow,
                BUTTON_STATE_LEFT, BUTTON_STATE_MIDDLE, BUTTON_STATE_NONE, BUTTON_STATE_RIGHT,
            },
            WindowError,
        },
        wr_translate2::{self, AsyncHitTester, Notifier, WrRenderApi},
    },
    log_debug, log_error, log_info, log_trace, log_warn,
};

/// Tracks the current rendering mode of the window.
enum RenderMode {
    Gpu(gl::GlContext, GlFunctions),
    /// CPU fallback - initialized lazily after receiving wl_shm from registry
    Cpu(Option<CpuFallbackState>),
}

/// State for CPU fallback rendering.
/// One of the two shm buffers backing a surface (double buffering).
struct ShmSlot {
    buffer: *mut defines::wl_buffer,
    /// Byte offset of this slot inside the shared pool.
    offset: usize,
    /// Heap flag cleared by `wl_buffer.release`; while `true`, writing to the
    /// buffer violates the protocol and causes tearing.
    busy: *mut bool,
    /// Buffer-px regions updated in the sibling slot since this slot was last
    /// presented; copied forward before a partial update here.
    stale: Vec<(i32, i32, i32, i32)>,
    /// Too many stale rects accumulated -> copy full buffer on next use.
    stale_overflow: bool,
    /// True once this slot holds at least one complete frame; before that,
    /// partial catch-up is skipped because remaining pixels are undefined.
    valid: bool,
    /// Given back while the window was idle (WAYLAND8): `buffer` is null (the
    /// `wl_buffer` was destroyed) and the slot's pages were punched out of the
    /// file. `shm::plan_slot` re-creates it when a frame needs it.
    released: bool,
}

/// Set to `true` by the `wl_shm.format` listener when the compositor
/// advertises ABGR8888 (bytes R,G,B,A in LE memory = the CPU renderer's
/// output order). Compositor-global, hence process-global (#27).
pub(crate) static SHM_ABGR8888_ADVERTISED: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

// #27 master switch: `ShellSettings::native_backbuffer`, carried by the app's `AppSettings`.

struct CpuFallbackState {
    wayland: Rc<Wayland>,
    pool: *mut defines::wl_shm_pool,
    /// Double-buffered slots alternated so the client never writes into a
    /// buffer still held by the compositor.
    slots: [ShmSlot; 2],
    /// Slot to draw into / attach next.
    active: usize,
    data: *mut u8,
    pool_size: usize,
    /// Buffer dimensions in physical pixels (`logical * scale`).
    width: i32,
    height: i32,
    stride: i32,
    /// Integer buffer scale (`wl_surface.set_buffer_scale`); 1 on non-HiDPI.
    scale: i32,
    /// Pool pixel format (fixed for the pool's lifetime):
    /// `WL_SHM_FORMAT_ABGR8888` matches renderer byte order (direct rendering/verbatim copy),
    /// while `WL_SHM_FORMAT_ARGB8888` requires R<->B swizzling on commit or copy.
    format: u32,
    fd: i32, // Keep fd open until drop
    /// Bytes from one slot to the next (page-aligned, `shm::pool_layout`).
    slot_bytes: usize,
    /// When a buffer was last attached - the idle clock of `shm::idle_spare`.
    last_attach: std::time::Instant,
    /// Damage rects `(x, y, w, h)` in buffer (physical) coordinates from `CpuBackend::last_present_damage`.
    /// Drained into `wl_surface_damage_buffer` (or scaled `wl_surface_damage`) at commit; empty means unchanged.
    damage_rects: Vec<(i32, i32, i32, i32)>,
    /// `AZ_WL_TRACE` as the app read it: the pool traces its life whatever `AZ_LOG` says.
    wl_trace: bool,
    /// `AZ_BB_DEBUG` as the app read it: the pool traces its catch-up copies.
    bb_debug: bool,
    /// The native back buffer is on (`ShellSettings::native_backbuffer`, `AZ_NATIVE_BACKBUFFER`
    /// is not `0`): the renderer targets a slot directly.
    native_backbuffer: bool,
}

/// `wl_buffer.release`: mark slot reusable when the compositor finishes reading it.
/// `data` points to the slot's `busy` bool; dispatched on the window thread so a plain bool is race-free.
extern "C" fn wl_buffer_release_handler(data: *mut c_void, _buffer: *mut defines::wl_buffer) {
    if !data.is_null() {
        unsafe {
            *(data as *mut bool) = false;
        }
    }
}

static WL_BUFFER_RELEASE_LISTENER: defines::wl_buffer_listener = defines::wl_buffer_listener {
    release: wl_buffer_release_handler,
};

/// Monitor state tracking for multi-monitor support
#[derive(Debug, Clone)]
pub struct MonitorState {
    pub proxy: *mut defines::wl_output,
    /// The `wl_registry` global id this output was advertised under. This is
    /// the ONLY handle `wl_registry.global_remove` gives us, so without it a
    /// monitor unplug cannot be matched to the entry it should drop.
    pub global_name: u32,
    pub name: String,
    pub scale: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub make: String,  // Manufacturer (from wl_output.geometry)
    pub model: String, // Model (from wl_output.geometry)
    /// Refresh in mHz as `wl_output.mode` reports it (60000 = 60 Hz).
    pub refresh_mhz: i32,
}

impl MonitorState {
    /// Generate a stable MonitorId from this monitor's properties
    pub fn get_monitor_id(&self, index: usize) -> azul_core::window::MonitorId {
        use azul_css::props::basic::{LayoutPoint, LayoutSize};

        // Use make + model + name for more stable hash
        // This handles cases where position changes but physical monitor doesn't
        let stable_name = if !self.make.is_empty() && !self.model.is_empty() {
            format!("{}-{}-{}", self.make, self.model, self.name)
        } else {
            self.name.clone()
        };

        azul_core::window::MonitorId::from_properties(
            index,
            &stable_name,
            LayoutPoint::new(self.x as isize, self.y as isize),
            LayoutSize::new(self.width as isize, self.height as isize),
        )
    }
}

/// Timeout before proceeding without `wl_surface.frame`'s `done` callback.
///
/// Deadlock escape rather than frame-pacing: 500 ms (~30 frames at 60 Hz) avoids
/// firing on slow frames while preventing an occluded or un-minimized window from stalling.
const FRAME_CALLBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

/// Accumulated `wl_pointer` axis events for one frame on a non-primary seat,
/// isolating concurrent seats' scroll frames.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct SeatAxisFrame {
    pub(super) source: u32,
    pub(super) value: (f32, f32),
    pub(super) discrete: (f32, f32),
    pub(super) value120_seen: bool,
    pub(super) pending: bool,
    /// Per-axis `axis_relative_direction` for this seat.
    /// Recorded only; compositor deltas already reflect user settings and `record_scroll_input` applies scroll sign.
    pub(super) inverted: (bool, bool),
}

/// Keyboard state and key-repeat timer for a non-primary seat.
pub(super) struct SeatKeyboard {
    pub(super) xkb: events::WaylandKeyboardState,
    pub(super) pressed_key_vks: std::collections::BTreeMap<u32, azul_core::window::VirtualKeyCode>,
    /// Per-seat key-repeat `timerfd` configured from `wl_keyboard.repeat_info`
    /// (`-1` if timerfd creation failed).
    pub(super) repeat_fd: i32,
    /// The scancode currently repeating on this seat, if any.
    pub(super) repeat_keycode: Option<u32>,
    /// Milliseconds between repeats (`0` = the compositor said "no repeat").
    pub(super) repeat_rate_ms: u32,
    /// Milliseconds before the first repeat.
    pub(super) repeat_delay_ms: u32,
}

impl SeatKeyboard {
    fn new() -> Self {
        Self {
            xkb: events::WaylandKeyboardState::new(),
            pressed_key_vks: std::collections::BTreeMap::new(),
            repeat_fd: unsafe {
                libc::timerfd_create(
                    libc::CLOCK_MONOTONIC,
                    libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
                )
            },
            repeat_keycode: None,
            // The same defaults as the primary's, until `repeat_info` arrives.
            repeat_rate_ms: 40,
            repeat_delay_ms: 400,
        }
    }

    /// Start (or re-start for another key) this seat's repeat timer.
    fn arm_repeat(&mut self, keycode: u32) {
        if self.repeat_fd < 0 || self.repeat_rate_ms == 0 {
            return;
        }
        if self.repeat_keycode == Some(keycode) {
            return;
        }
        self.repeat_keycode = Some(keycode);
        let delay = i64::from(self.repeat_delay_ms.max(1));
        let interval = i64::from(self.repeat_rate_ms.max(1));
        let spec = libc::itimerspec {
            it_value: libc::timespec {
                tv_sec: (delay / 1000) as libc::time_t,
                tv_nsec: ((delay % 1000) * 1_000_000) as libc::c_long,
            },
            it_interval: libc::timespec {
                tv_sec: (interval / 1000) as libc::time_t,
                tv_nsec: ((interval % 1000) * 1_000_000) as libc::c_long,
            },
        };
        unsafe {
            libc::timerfd_settime(self.repeat_fd, 0, &spec, std::ptr::null_mut());
        }
    }

    /// Stop this seat's repeat timer.
    fn disarm_repeat(&mut self) {
        self.repeat_keycode = None;
        if self.repeat_fd < 0 {
            return;
        }
        let spec: libc::itimerspec = unsafe { std::mem::zeroed() };
        unsafe {
            libc::timerfd_settime(self.repeat_fd, 0, &spec, std::ptr::null_mut());
        }
    }
}

impl Drop for SeatKeyboard {
    fn drop(&mut self) {
        // The seat's timer goes with the seat (`seat_keyboards.remove`).
        if self.repeat_fd >= 0 {
            unsafe {
                libc::close(self.repeat_fd);
            }
        }
    }
}

pub struct WaylandWindow {
    wayland: Rc<Wayland>,
    xkb: Rc<Xkb>,
    /// GTK input method context (`linux/gtk_im.rs`), lazily loaded on the first
    /// caret update (`sync_ime_position_to_os`) to avoid pulling in GTK libraries at startup.
    gtk_im: std::cell::OnceCell<Option<super::gtk_im::GtkImFallback>>,
    text_input_manager: Option<*mut defines::zwp_text_input_manager_v3>, /* Wayland text-input
                                 * v3 manager */
    text_input: Option<*mut defines::zwp_text_input_v3>, // Wayland text-input v3 instance
    text_input_active: bool,                             /* Whether compositor has activated
                                                          * text input for our surface */
    text_input_enabled: bool, // Whether we've called enable() for current focus
    text_input_pending: events::TextInputPendingState, // Pending IME state between events
    /// Non-primary seats' `zwp_text_input_v3` proxies, keyed by seat id.
    seat_text_inputs: std::collections::BTreeMap<u64, *mut defines::zwp_text_input_v3>,
    /// Their pending IME state between events, by seat id.
    seat_text_input_pending: std::collections::BTreeMap<u64, events::TextInputPendingState>,
    /// The seats whose text input is currently enabled (the seat has a caret).
    seat_text_input_enabled: std::collections::BTreeSet<u64>,
    /// Last caret rectangle sent to each seat's text input, to skip redundant updates.
    seat_ime_rects: std::collections::BTreeMap<u64, azul_core::geom::LogicalRect>,
    pub display: *mut defines::wl_display,
    registry: *mut defines::wl_registry,
    compositor: *mut defines::wl_compositor,
    shm: *mut defines::wl_shm,
    seat: *mut defines::wl_seat,
    /// All bound seats, primary first (`seat` above remains the primary for IME/data-device/tablet/gestures).
    /// Pointer handlers resolve their seat from the `wl_pointer` proxy since `rebind_listeners` overwrites user-data.
    seats: crate::desktop::shell2::common::seats::SeatTable<*mut std::ffi::c_void>,
    /// In-progress `wl_pointer` axis frame for each non-primary seat (primary uses
    /// `pending_axis_*` fields), keeping concurrent pointer scrolls separate.
    seat_axis: std::collections::BTreeMap<u64, SeatAxisFrame>,
    /// Last `wl_pointer.enter` serial per non-primary seat; required by
    /// `wl_pointer.set_cursor` when updating that seat's cursor image.
    seat_serials: std::collections::BTreeMap<u64, u32>,
    /// `zwp_primary_selection_device_v1` per non-primary seat, bound by `try_init_seat_primary_selections`.
    seat_primary_selection_devices:
        std::collections::BTreeMap<u64, *mut defines::zwp_primary_selection_device_v1>,
    /// The live source per seat, replaced on every publish.
    seat_primary_selection_sources:
        std::collections::BTreeMap<u64, *mut defines::zwp_primary_selection_source_v1>,
    /// What each seat source serves, keyed by the source proxy address (the
    /// `send` callback only gets the source).
    seat_primary_texts: std::collections::BTreeMap<usize, String>,
    /// Current primary-selection offer per seat (set by `selection` events for middle-click paste).
    seat_primary_offers:
        std::collections::BTreeMap<u64, *mut defines::zwp_primary_selection_offer_v1>,
    /// Lazily created cursor `wl_surface` per non-primary seat; each pointer
    /// requires its own surface for the cursor role.
    seat_cursor_surfaces: std::collections::BTreeMap<u64, *mut defines::wl_surface>,
    /// Non-primary seats whose pointer is currently over the active menu popup's
    /// surface (per-seat twin of `pointer_over_popup`) so hit-testing uses popup coordinates.
    seat_over_popup: std::collections::BTreeSet<u64>,
    xdg_wm_base: *mut defines::xdg_wm_base,
    pub(crate) surface: *mut defines::wl_surface,
    xdg_surface: *mut defines::xdg_surface,
    xdg_toplevel: *mut defines::xdg_toplevel,
    event_queue: *mut defines::wl_event_queue,
    keyboard_state: events::WaylandKeyboardState,
    pointer_state: events::PointerState,
    // wl_keyboard / wl_touch proxies (created in seat_capabilities_handler). Stored so
    // rebind_listeners() can re-point their listener user-data to the stable boxed `self`.
    keyboard: *mut defines::wl_keyboard,
    /// Per-seat `wl_keyboard` state (XKB keymap/state and scancode map) for
    /// non-primary seats; the primary seat uses `keyboard` and `keyboard_state`.
    seat_keyboards: std::collections::BTreeMap<u64, SeatKeyboard>,
    touch: *mut defines::wl_touch,
    tablet_manager: *mut defines::zwp_tablet_manager_v2,
    tablet_seat: *mut defines::zwp_tablet_seat_v2,
    tablet_initialized: bool,
    /// Non-primary seats' `zwp_tablet_seat_v2` proxies, keyed by seat id.
    seat_tablet_seats: std::collections::BTreeMap<u64, *mut defines::zwp_tablet_seat_v2>,
    /// Which seat announced each tool (`zwp_tablet_tool_v2` pointer -> seat
    /// id); a tool not in here is the primary's.
    tablet_tool_seats: std::collections::HashMap<usize, u64>,
    /// The other seats' pending pen state, one per seat; the primary's is
    /// `tablet_pen`.
    seat_tablet_pens: std::collections::BTreeMap<u64, events::TabletPenPending>,
    /// `zwp_relative_pointer_manager_v1` global, or null when the compositor
    /// has none. Supplies the deltas a pointer lock leaves behind.
    relative_pointer_manager: *mut defines::zwp_relative_pointer_manager_v1,
    /// The per-pointer relative object, alive only while the lock is held.
    relative_pointer: *mut defines::zwp_relative_pointer_v1,
    /// `zwp_pointer_constraints_v1` global, or null when unsupported.
    pointer_constraints: *mut defines::zwp_pointer_constraints_v1,
    /// The live lock. Destroying this object IS the release - unlike X11 and
    /// Win32 there is no "ungrab" call, the constraint exists as long as the
    /// object does.
    locked_pointer: *mut defines::zwp_locked_pointer_v1,
    /// `zwp_pointer_gestures_v1` global, or null when the compositor has none.
    pointer_gestures: *mut defines::zwp_pointer_gestures_v1,
    /// Bound version of that global. Hold gestures are v3+, and requesting one
    /// from an older compositor is a protocol error that kills the connection.
    pointer_gestures_version: u32,
    /// Whether the three gesture objects have been created (needs both the
    /// global and the pointer, which arrive in either order).
    pointer_gestures_initialized: bool,
    /// Cumulative pinch rotation in degrees (the protocol reports per-update deltas).
    pinch_accumulated_rotation: f32,
    /// A pinch began and has not reported an update yet: its first update
    /// carries `DetectedPinch::began` (the protocol's `scale` is already
    /// cumulative since the begin).
    pinch_began: bool,
    /// Cumulative swipe travel; direction is classified at `end` since the protocol streams raw deltas.
    swipe_accumulated: (f32, f32),
    // wl_data_device family for file drag-and-drop destination; created once
    // manager and seat are ready (`events::try_init_data_device`). `drag` holds live transfer state.
    data_device_manager: *mut defines::wl_data_device_manager,
    data_device: *mut defines::wl_data_device,
    /// Current clipboard selection offer from the compositor (null if none),
    /// set by `events::data_device_selection`.
    clipboard_offer: *mut defines::wl_data_offer,
    /// Live outgoing clipboard `wl_data_source` (null when another client owns
    /// the selection), replaced on every copy.
    clipboard_source: *mut defines::wl_data_source,
    /// Most recent pointer button or key press serial, required by `wl_data_device.set_selection`.
    last_input_serial: u32,
    // zwp_primary_selection_v1 — the Wayland select-to-copy / middle-click
    // paste idiom. Null when the compositor does not implement the protocol,
    // in which case both halves simply stay inert.
    primary_selection_manager: *mut defines::zwp_primary_selection_device_manager_v1,
    primary_selection_device: *mut defines::zwp_primary_selection_device_v1,
    /// The offer the compositor last named as the primary selection
    /// (null = no selection).
    primary_selection_offer: *mut defines::zwp_primary_selection_offer_v1,
    /// Our live outgoing primary-selection source (null when another client
    /// owns it). Destroyed and replaced on every selection.
    primary_selection_source: *mut defines::zwp_primary_selection_source_v1,
    primary_selection_initialized: bool,
    /// `wl_pointer.axis_source` of the current pointer frame (0=wheel, 1=finger,
    /// 2=continuous, 3=wheel_tilt); reset to `wheel` by `handle_pointer_frame`.
    /// Finger/continuous events map to `TrackpadContinuous` (direct deltas) and `axis_stop` emits `TrackpadEnd`.
    current_axis_source: u32,
    /// Axis deltas accumulated in the current `wl_pointer` frame (raw-delta sign convention).
    /// Flushed once per frame so diagonal scrolls dispatch as a single scroll event.
    pending_axis_value: (f32, f32),
    /// `wl_pointer.axis_discrete` detents in the current frame (non-zero for ratcheting wheels),
    /// converted to 20px per detent on flush instead of the compositor's ~10-15px raw value.
    pending_axis_discrete: (f32, f32),
    /// Whether `axis_value120` claimed the current frame. v8+ compositors send
    /// it instead of `axis_discrete`, but a client that listens for both must
    /// not accumulate both.
    pending_axis_value120_seen: bool,
    /// Per-axis natural scrolling flag from `axis_relative_direction` (v9+);
    /// recorded only since the compositor already applies it to deltas.
    axis_inverted: (bool, bool),
    /// Whether the current frame carries any axis input to flush.
    pending_axis: bool,
    /// Bound `wl_seat` version. `wl_pointer.frame` and `.axis_discrete` are v5+;
    /// on an older seat no frame event ever arrives, so the axis accumulator has
    /// to flush itself per event instead of waiting forever.
    seat_version: u32,
    data_device_version: u32,
    data_device_initialized: bool,
    drag: events::WaylandDragState,
    tablet_pen: events::TabletPenPending,
    tablet_pad: events::TabletPadPending,
    /// One-shot descriptive data per `zwp_tablet_tool_v2` (type / hardware
    /// serial), keyed by tool proxy address; applied to `tablet_pen` at
    /// `proximity_in`. See `events::TabletToolStatic` for why per-tool.
    tablet_tools: std::collections::HashMap<usize, events::TabletToolStatic>,
    /// Identity (name + USB ids) of the announced `zwp_tablet_v2` device.
    tablet_info: events::TabletStatic,
    /// Static metadata for announced tablets keyed by `zwp_tablet_v2` proxy; `tablet_info` is the fallback.
    tablets: std::collections::HashMap<usize, events::TabletStatic>,
    /// Which tablet each tool was last in proximity over (tool proxy ->
    /// tablet proxy).
    tablet_tool_tablets: std::collections::HashMap<usize, usize>,
    /// Announced `zwp_tablet_pad_v2` (button count, ring/strip); `None` = no pad.
    tablet_pad_static: Option<events::TabletPadStatic>,
    // False until the first poll rebinds all proxy listeners to the stable boxed `self`.
    listeners_rebound: bool,
    /// Proxies registered with `*mut WaylandWindow` user-data before heap boxing,
    /// recorded by [`Self::track_listener`] so [`Self::rebind_listeners`] updates all
    /// of them (including dynamically bound globals like `xdg_wm_base` and `wl_output`).
    listener_proxies: Vec<*mut defines::wl_proxy>,
    is_open: bool,
    configured: bool,
    /// Set by `xdg_toplevel_configure_handler` when a configure batch changes size,
    /// then consumed by `xdg_surface_configure_handler`: size changes wait for the
    /// new-size buffer commit, while state-only configures commit immediately after ack.
    configure_size_changed: bool,

    // Wayland protocols
    subcompositor: Option<*mut defines::wl_subcompositor>,

    // KDE blur protocol (org.kde.kwin.blur)
    blur_manager: Option<*mut defines::org_kde_kwin_blur_manager>,
    current_blur: Option<*mut defines::org_kde_kwin_blur>,

    // xdg-decoration-unstable-v1 (server-side titlebar). Bound from the registry;
    // the per-toplevel decoration is created after the xdg_toplevel and asked for
    // server-side mode so the compositor draws move/close decorations.
    decoration_manager: Option<*mut defines::zxdg_decoration_manager_v1>,
    toplevel_decoration: Option<*mut defines::zxdg_toplevel_decoration_v1>,

    // xdg-activation-v1: raise this window with a token another party minted
    // (a notification click's `ActivationToken`). Bound from the registry.
    xdg_activation: Option<*mut defines::xdg_activation_v1>,
    /// The name that the desktop portal knows this window by.
    foreign: foreign::Foreign,

    // Fractional HiDPI (`wp-fractional-scale-v1` + `wp-viewporter`): when both
    // are present, `preferred_scale` (scale * 120) drives `size.dpi`, buffers stay at
    // buffer_scale=1 in physical pixels, and `wp_viewport.set_destination` scales to logical.
    fractional_scale_manager: Option<*mut defines::wp_fractional_scale_manager_v1>,
    viewporter: Option<*mut defines::wp_viewporter>,
    /// Per-surface wp_fractional_scale_v1 (delivers preferred_scale events).
    fractional_scale: Option<*mut defines::wp_fractional_scale_v1>,
    /// Per-surface wp_viewport for the main surface.
    viewport: Option<*mut defines::wp_viewport>,
    /// Last compositor-preferred scale * 120 (`None` until first event, meaning
    /// integer scaling); preserves full precision while `size.dpi` stores rounded `* 96`.
    pub(crate) preferred_scale_120: Option<u32>,

    // Tooltip
    tooltip: Option<tooltip::TooltipWindow>,

    // Power management (D-Bus)
    screensaver_inhibit_cookie: Option<u32>,
    dbus_connection: Option<*mut super::dbus::DBusConnection>,

    // Shell2 state (common fields shared with all platforms)
    pub common: event::CommonWindowState,
    new_frame_ready: Arc<(Mutex<bool>, Condvar)>,

    render_mode: RenderMode,

    /// GPU damage rects from the last layout pass, submitted via per-rect
    /// `wl_surface_damage` so the compositor can skip unchanged regions.
    gpu_damage_rects: Vec<azul_core::geom::LogicalRect>,

    /// Whether the last GPU frame was swapped; skipped 0-draw-call frames advance
    /// WebRender's damage tracker without advancing EGL buffer age, so the next
    /// frame forces `buffer_age = 0` to resynchronize.
    gpu_last_render_presented: bool,

    /// Shared CPU rendering backend (retained pixmap, glyph cache, damage diff,
    /// and scroll-shift logic), matching the headless and X11 paths.
    #[cfg(feature = "cpurender")]
    cpu_backend: crate::desktop::shell2::headless::CpuBackend,

    /// True when the shm buffer contents are stale (first frame or resize), forcing
    /// the CPU present path in `generate_frame_if_needed` to copy and damage the full frame.
    os_present_requested: bool,

    /// Client-side key-repeat interval in ms (0 = disabled by compositor).
    /// Wayland delivers only single press/release pairs, so clients must synthesize repeats.
    key_repeat_rate_ms: u32,
    /// Delay in ms before the first repeat.
    key_repeat_delay_ms: u32,
    /// Dedicated timerfd driving the repeat (polled in wait_for_events).
    key_repeat_fd: i32,
    /// The evdev keycode currently held (armed for repeat).
    key_repeat_keycode: Option<u32>,

    /// Maps each pressed evdev keycode to the `VirtualKeyCode` resolved at press time.
    ///
    /// Modifier state changes between press and release can alter `xkb_state_key_get_one_sym`,
    /// so releases look up this map instead of re-translating to avoid stuck keys or modifiers.
    pressed_key_vks: std::collections::BTreeMap<u32, azul_core::window::VirtualKeyCode>,

    // Monitor tracking for multi-monitor support
    pub known_outputs: Vec<MonitorState>,
    pub current_outputs: Vec<*mut defines::wl_output>,

    // V2 Event system state
    pub frame_callback_pending: bool, // Wayland frame callback synchronization
    /// Timestamp when `frame_callback_pending` was armed.
    /// Compositors may withhold `done` when a surface is off-screen or occluded;
    /// `FRAME_CALLBACK_TIMEOUT` prevents permanent stalls in that case.
    pub frame_callback_armed_at: Option<std::time::Instant>,
    /// Latched redraw request for visual updates that do not require layout
    /// regeneration (scroll offsets, GPU values), retired by epoch so in-frame
    /// retries and fade re-arms are not lost.
    needs_redraw: super::super::common::event::LatchedRequest,

    /// The desktop's accessibility settings (the text size, the contrast, the motion ...), watched from a thread
    /// this window owns; `check_timers_and_threads` takes what it found.
    preference_watcher: super::system_style::PreferenceWatcher,

    // Native timer support via timerfd (Linux-specific)
    // Maps TimerId -> (timerfd file descriptor)
    pub timer_fds: std::collections::BTreeMap<usize, i32>,

    // Accessibility
    #[cfg(feature = "a11y")]
    pub accessibility_adapter: LinuxAccessibilityAdapter,

    // Multi-window support
    /// Pending window creation requests (for popup menus, dialogs, etc.)
    /// Processed in Phase 3 of the event loop
    pub pending_window_creates: Vec<WindowCreateOptions>,

    /// Active menu popup (`xdg_popup` anchored via `xdg_positioner` with seat
    /// grab for click-outside dismissal), with nested submenus chained via `child`.
    pub active_popup: Option<Box<WaylandPopup>>,

    /// Whether the most recent `wl_pointer.enter` targeted the active popup's
    /// surface, routing subsequent surface-less motion/button events to the popup.
    pub pointer_over_popup: bool,
    /// The surface of the popup the pointer is over, of the chain of open
    /// popups (`active_popup` and the menus opened on it); 0 for none.
    pub pointer_popup_surface: usize,

    // GNOME native menu V2 with dlopen
    pub gnome_menu: Option<super::gnome_menu::GnomeMenuManager>,

    // Shared resources
    pub resources: Arc<super::AppResources>,
    /// Dynamic selector context for evaluating conditional CSS properties
    /// (viewport size, OS, theme, etc.) - updated on resize and theme change
    pub dynamic_selector_context: azul_css::dynamic_selector::DynamicSelectorContext,

    /// The window's `<webview>`s (`linux::webview::WpeWebViews`), made at
    /// the first one: an app without a web view never loads WPE WebKit.
    webviews: Option<super::webview::WpeWebViews>,
}

#[derive(Debug, Clone, Copy)]
pub enum WaylandEvent {
    Redraw,
    Close,
    Other,
}

// Wayland Popup Window (for menus using xdg_popup)

/// Transient popup surface using `xdg_popup` (parent-relative positioning,
/// compositor stacking, grab support, and outside-click dismissal).
pub struct WaylandPopup {
    /// Nested submenu or context menu opened from this popup (closes before its parent).
    pub child: Option<Box<WaylandPopup>>,
    wayland: Rc<Wayland>,
    xkb: Rc<Xkb>,
    display: *mut defines::wl_display,
    parent_surface: *mut defines::wl_surface,
    surface: *mut defines::wl_surface,
    xdg_surface: *mut defines::xdg_surface,
    xdg_popup: *mut defines::xdg_popup,
    positioner: *mut defines::xdg_positioner,
    compositor: *mut defines::wl_compositor,
    seat: *mut defines::wl_seat,
    event_queue: *mut defines::wl_event_queue,
    keyboard_state: events::WaylandKeyboardState,
    pointer_state: events::PointerState,
    is_open: bool,
    configured: bool,

    // Listener context - must be freed on drop
    listener_context: *mut PopupListenerContext,

    /// Shared `PlatformWindow` state; the popup runs the same event pipeline
    /// (hover, drag, capture, text input, lifecycle, transient dismiss) via parent seat listeners.
    pub common: event::CommonWindowState,
    /// Windows a callback inside the popup asked to create (a submenu, a
    /// nested popup); the parent drains these into its own queue.
    pub pending_window_creates: Vec<WindowCreateOptions>,
    /// Evdev scancode -> `VirtualKeyCode` pressed map so releases remove the press code.
    pressed_key_vks: std::collections::BTreeMap<u32, azul_core::window::VirtualKeyCode>,
    render_mode: RenderMode,

    // V2 Event system state
    pub frame_callback_pending: bool,

    // Shared resources
    pub resources: Arc<super::AppResources>,

    /// wl_shm handle (borrowed from the parent) for lazily creating the CPU buffer.
    shm: *mut defines::wl_shm,

    /// Borrowed `wp_viewporter` from the parent; paired with `preferred_scale_120`
    /// to size popup buffers physically and map to logical via `wp_viewport`.
    viewporter: Option<*mut defines::wp_viewporter>,
    preferred_scale_120: Option<u32>,
    /// The popup surface's own wp_viewport (created lazily in
    /// `render_if_ready`, destroyed in `close`).
    viewport: Option<*mut defines::wp_viewport>,
    /// Whether the menu DOM has already been rendered into the buffer.
    rendered: bool,
    /// Set when popup content changes (hover, selection, scroll, submenu) so
    /// `render_if_ready` paints subsequent frames after the initial `rendered` frame.
    needs_repaint: bool,
    /// Shared CPU rendering backend (popups always use the headless CPU path, never WebRender).
    #[cfg(feature = "cpurender")]
    cpu_backend: crate::desktop::shell2::headless::CpuBackend,
}

// Event Handler Types

/// `wl_pointer.axis` axis values.
const WL_POINTER_AXIS_VERTICAL_SCROLL: u32 = 0;
const WL_POINTER_AXIS_HORIZONTAL_SCROLL: u32 = 1;

/// `wl_pointer.axis_source` values.
const WL_AXIS_SOURCE_WHEEL: u32 = 0;
const WL_AXIS_SOURCE_FINGER: u32 = 1;
const WL_AXIS_SOURCE_CONTINUOUS: u32 = 2;

/// Pixels per discrete wheel detent -- shared cross-backend constant.
const WHEEL_TICK_PIXELS: f32 = crate::desktop::shell2::common::event::WHEEL_SCROLL_PIXELS_PER_LINE;

/// `wl_pointer.frame` and `.axis_discrete` were both added in wl_seat v5.
const WL_POINTER_FRAME_SINCE_VERSION: u32 = 5;

/// Update a single mouse button's down flag without clearing the other buttons,
/// preventing multi-button presses from synthesizing spurious release events.
fn set_mouse_button_down(
    mouse_state: &mut azul_core::window::MouseState,
    button: MouseButton,
    down: bool,
) {
    match button {
        MouseButton::Left => mouse_state.left_down = down,
        MouseButton::Right => mouse_state.right_down = down,
        MouseButton::Middle => mouse_state.middle_down = down,
        MouseButton::Other(_) => {}
    }
}

/// Apply one `wl_keyboard.key` press or release to `KeyboardState`.
///
/// - Clears `current_virtual_keycode` on release so `VirtualKeyUp` diffs and repeat taps trigger cleanly.
/// - Leaves unmapped keysyms (`None`) out of virtual key state while still recording physical scancodes.
/// - Removes the `VirtualKeyCode` stored at press time (`pressed_key_vks`) rather than re-translating the release keysym.
fn apply_key_state_change(
    keyboard_state: &mut KeyboardState,
    pressed_key_vks: &mut std::collections::BTreeMap<u32, azul_core::window::VirtualKeyCode>,
    key: u32,
    virtual_keycode: Option<azul_core::window::VirtualKeyCode>,
    is_pressed: bool,
) {
    use azul_core::window::OptionVirtualKeyCode;

    if is_pressed {
        // Key repeats are synthesized client-side via timerfd through `handle_key(..., 1)`;
        // an entry still in `pressed_key_vks` identifies a repeat press.
        keyboard_state.is_repeat = pressed_key_vks.contains_key(&key);
        keyboard_state.current_virtual_keycode = virtual_keycode.into();
        if let Some(vk) = virtual_keycode {
            keyboard_state.pressed_virtual_keycodes.insert_hm_item(vk);
            pressed_key_vks.insert(key, vk);
        }
        keyboard_state.pressed_scancodes.insert_hm_item(key);
    } else {
        keyboard_state.current_virtual_keycode = OptionVirtualKeyCode::None;
        // `.or(virtual_keycode)` only covers a key whose press we never saw
        // (held across focus-in before the keymap arrived); the recorded code
        // wins whenever we have one.
        if let Some(vk) = pressed_key_vks.remove(&key).or(virtual_keycode) {
            keyboard_state.pressed_virtual_keycodes.remove_hm_item(&vk);
        }
        keyboard_state.pressed_scancodes.remove_hm_item(&key);
        // A release is never a repeat.
        keyboard_state.is_repeat = false;
    }
    // `wl_keyboard.key` is an evdev code (X11 minus 8), independent of the active keymap.
    keyboard_state.current_physical_key = if is_pressed {
        azul_core::window::OptionPhysicalKey::Some(azul_core::window::PhysicalKey::from_evdev(key))
    } else {
        azul_core::window::OptionPhysicalKey::None
    };
    keyboard_state.sync_modifiers();
}

/// Return whether a pointer-button event should trigger middle-click primary paste.
///
/// Triggers on middle-button release (after press positions the caret) and only when
/// an editable node has focus so unrelated middle-clicks avoid waiting on the selection owner.
pub(super) fn primary_paste_wanted(
    button: MouseButton,
    is_down: bool,
    has_active_editing: bool,
) -> bool {
    button == MouseButton::Middle && !is_down && has_active_editing
}

fn axis_source_is_trackpad(source: u32) -> bool {
    source == WL_AXIS_SOURCE_FINGER || source == WL_AXIS_SOURCE_CONTINUOUS
}

/// Compute the scroll distance for one completed `wl_pointer.frame`.
///
/// Ratcheting wheels convert `axis_discrete` detents using [`WHEEL_TICK_PIXELS`] (20 px) for
/// cross-backend parity instead of the ~10-15 px compositor raw axis value; trackpad deltas
/// and pre-v5 seats without `axis_discrete` pass through raw values.
fn axis_frame_delta(is_trackpad: bool, raw: (f32, f32), discrete: (f32, f32)) -> (f32, f32) {
    if !is_trackpad && (discrete.0 != 0.0 || discrete.1 != 0.0) {
        (
            discrete.0 * WHEEL_TICK_PIXELS,
            discrete.1 * WHEEL_TICK_PIXELS,
        )
    } else {
        raw
    }
}

// XKB keyboard translation delegates to the shared `x11::events::keysym_to_virtual_keycode`
// mapping via `events::keysym_to_virtual_keycode`, returning `None` for unmapped keysyms.

// Lifecycle methods (formerly on PlatformWindow V1 trait)

impl WaylandWindow {
    pub fn poll_event(&mut self) -> Option<WaylandEvent> {
        let now_ms = wall_clock_ms();
        let previous_poll_ms = LAST_POLL_MS.swap(now_ms, core::sync::atomic::Ordering::Relaxed);

        // First pump after the run loop boxed us: re-point all listeners to this stable
        // address (they were registered against the now-moved `new()` stack frame).
        self.ensure_listeners_rebound();

        // Check timers and threads before processing Wayland events
        self.check_timers_and_threads();

        // Drain the Wayland socket non-blockingly using libwayland's prepare_read,
        // flush, poll(0), read_events/cancel_read, and dispatch_queue_pending sequence
        // so idle windows still receive events such as `xdg_toplevel.close`.
        let mut hung_up = false;
        let dispatched = unsafe {
            while (self.wayland.wl_display_prepare_read_queue)(self.display, self.event_queue) != 0
            {
                // Queue not empty -> dispatch what's already there, then retry prepare.
                (self.wayland.wl_display_dispatch_queue_pending)(self.display, self.event_queue);
            }

            (self.wayland.wl_display_flush)(self.display);

            let fd = (self.wayland.wl_display_get_fd)(self.display);
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let polled = libc::poll(&mut pfd, 1, 0);
            // POLLHUP/POLLERR are reported regardless of the events mask:
            // the compositor closed the socket.
            hung_up = polled > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR)) != 0;
            let readable = polled > 0 && (pfd.revents & libc::POLLIN) != 0;

            if readable {
                (self.wayland.wl_display_read_events)(self.display);
            } else {
                (self.wayland.wl_display_cancel_read)(self.display);
            }

            (self.wayland.wl_display_dispatch_queue_pending)(self.display, self.event_queue)
        };

        // Close the window on a fatal display error or socket hangup instead of
        // treating repeated -1 dispatches as an idle loop.
        let display_error = unsafe { (self.wayland.wl_display_get_error)(self.display) };
        if hung_up || display_error != 0 || dispatched < 0 {
            // Print connection loss unconditionally (bypassing `log_warn!`, which
            // may be compiled out or buffered by `debug-server`).
            let fatal = format!(
                "[WL] CONNECTION LOST — closing the window. hup={hung_up} errno={display_error} \
                 ({}) dispatched={dispatched}{} — previous poll {}ms before this one, \
                 configures={} {}",
                errno_name(display_error),
                self.describe_protocol_error(display_error),
                now_ms.saturating_sub(previous_poll_ms),
                CONFIGURES_SEEN.load(core::sync::atomic::Ordering::Relaxed),
                pool_census(),
            );
            eprintln!("{fatal}");
            // Also emit to the log file so fatal disconnect details survive terminal scrollback.
            crate::desktop::shell2::common::log_gate::emit(
                crate::desktop::shell2::common::debug_server::LogLevel::Error,
                LogCategory::EventLoop,
                fatal,
            );
            log_warn!(
                LogCategory::EventLoop,
                "[Wayland] connection lost (hup={hung_up}, error={display_error}, \
                 dispatched={dispatched}){} - closing the window",
                self.describe_protocol_error(display_error),
            );
            self.is_open = false;
            // Return `None` rather than `Some(Close)` because the run loop drains with
            // `while poll_event().is_some()`, then unregisters when `!window.is_open()`.
            return None;
        }

        // Service any open menu popup: dispatching above may have delivered its
        // configure (so we can render+attach a buffer) or popup_done (dismiss).
        self.drive_active_popup();

        if dispatched > 0 {
            Some(WaylandEvent::Redraw) // Events were processed, a redraw might be needed.
        } else {
            None
        }
    }

    /// Format the protocol error details that closed the display connection.
    ///
    /// For `EPIPE`, reports that the compositor closed the socket before the client wrote;
    /// for `EPROTO`, queries `wl_display_get_protocol_error` for the interface, object id, and code.
    /// Returns an empty string for non-protocol disconnects.
    fn describe_protocol_error(&self, display_error: i32) -> String {
        if display_error == libc::EPIPE {
            // The compositor's verdict is usually still on the socket: it
            // queued `wl_display.error` and closed, our write failed first,
            // and libwayland stopped reading. Peek (never consume) for it.
            let fd = unsafe { (self.wayland.wl_display_get_fd)(self.display) };
            let mut unread = vec![0u8; 1 << 16];
            let n = unsafe {
                libc::recv(
                    fd,
                    unread.as_mut_ptr().cast(),
                    unread.len(),
                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                )
            };
            let unread = usize::try_from(n).map_or(&[][..], |n| &unread[..n]);
            return match find_display_error_event(unread) {
                Some((object, code, message)) => format!(
                    " [compositor protocol error on object {object}, code {code}: {message}]"
                ),
                None => format!(
                    " [no wl_display.error among the {} unread bytes: the compositor \
                     dropped the client without naming a request]",
                    unread.len()
                ),
            };
        }
        if display_error != libc::EPROTO {
            return String::new();
        }
        let mut interface: *const defines::wl_interface = std::ptr::null();
        let mut id: u32 = 0;
        let code = unsafe {
            (self.wayland.wl_display_get_protocol_error)(self.display, &mut interface, &mut id)
        };
        let name = if interface.is_null() {
            "<unknown interface>".to_string()
        } else {
            unsafe {
                let n = (*interface).name;
                if n.is_null() {
                    "<unnamed>".to_string()
                } else {
                    std::ffi::CStr::from_ptr(n).to_string_lossy().into_owned()
                }
            }
        };
        format!(" [protocol error: {name}@{id} code {code}]")
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// The session ends (a logout, a shutdown: `common::session_end`): the window is asked
    /// as xdg_toplevel.close asks it, and closes unless a callback holds it ("Save changes?").
    pub(crate) fn ask_to_close_for_session_end(&mut self) {
        let window_type = self.common.current_window_state().flags.window_type;
        if !self.is_open || !super::super::common::session_end::asks_before_session_end(window_type) {
            return;
        }
        let outcome = self.run_close_protocol("wayland.session_end");
        self.handle_process_event_result(outcome.result);
        if outcome.confirmed {
            self.is_open = false;
        }
    }

    pub fn close_requested(&self) -> bool {
        self.common.current_window_state().flags.close_requested
    }
    pub fn close(&mut self) {
        // The popups this window opened close with it (a popup's own popup has
        // no other parent to close it).
        PlatformWindow::close_transient_windows(self);
        let binding = self.egl_binding();
        self.release_gpu_in_own_context();
        if let Some((binding, egl, closing)) = binding {
            binding.restore_unless(&egl, closing);
        }
        self.is_open = false;
    }

    /// Current thread EGL binding to restore after teardown (`EglBinding::restore_unless`),
    /// or `None` on the CPU path.
    fn egl_binding(
        &self,
    ) -> Option<(
        crate::desktop::shell2::linux::x11::gl::EglBinding,
        Rc<crate::desktop::shell2::linux::x11::dlopen::Egl>,
        *mut core::ffi::c_void,
    )> {
        let RenderMode::Gpu(ref gl_context, _) = self.render_mode else {
            return None;
        };
        let egl = gl_context.egl.clone()?;
        let binding = crate::desktop::shell2::linux::x11::gl::EglBinding::current(&egl);
        Some((
            binding,
            egl,
            gl_context.egl_context.unwrap_or(core::ptr::null_mut()),
        ))
    }

    /// Release WebRender, app GL textures, and shader programs while this window's
    /// EGL context is current so GL calls never target another window's context.
    /// Idempotent across repeated calls; the EGL context itself drops with `render_mode`.
    fn release_gpu_in_own_context(&mut self) {
        if let RenderMode::Gpu(ref gl_context, _) = self.render_mode {
            gl_context.make_current();
        }
        self.common.deinit_renderer();
        if let Some(doc_id) = self.common.document_id {
            crate::desktop::gl_texture_integration::remove_document_textures(&doc_id);
        }
        self.common.gl_context_ptr = OptionGlContextPtr::None;
    }

    /// Re-point registered Wayland listener user-data pointers to this boxed `self`.
    ///
    /// Listeners registered in `new()` point to the temporary stack `WaylandWindow`
    /// before the run loop moves it into a `Box`; updating them prevents dangling
    /// user-data pointers on subsequent compositor events.
    fn rebind_listeners(&mut self) {
        let set = self.wayland.wl_proxy_set_user_data;
        let me = self as *mut Self as *mut std::ffi::c_void;
        // `listener_proxies` holds every proxy bound before this rebind; proxies
        // created later by callbacks already capture the heap address.
        for i in 0..self.listener_proxies.len() {
            let p = self.listener_proxies[i];
            if !p.is_null() {
                unsafe { set(p, me) };
            }
        }
    }

    /// Record a proxy whose listener carries `*mut WaylandWindow` user-data so
    /// [`Self::rebind_listeners`] updates it after heap boxing (no-op once rebound).
    pub(super) fn track_listener<T>(&mut self, proxy: *mut T) {
        if self.listeners_rebound || proxy.is_null() {
            return;
        }
        self.listener_proxies.push(proxy.cast());
    }

    /// Rebind listeners to the stable `self` exactly once, on the first event pump after
    /// the window has been boxed by the run loop. Safe to call every poll.
    #[inline]
    fn ensure_listeners_rebound(&mut self) {
        if !self.listeners_rebound {
            self.rebind_listeners();
            self.listeners_rebound = true;
        }
    }
    /// Process pending accessibility actions from assistive technology (e.g. Orca)
    #[cfg(feature = "a11y")]
    pub fn process_accessibility_actions(&mut self) {
        let mut actions = Vec::new();
        while let Some(action) = self.accessibility_adapter.poll_action() {
            actions.push(action);
        }
        if actions.is_empty() {
            return;
        }

        // Delegate to the shared `PlatformWindow::dispatch_accessibility_actions` implementation.
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.dispatch_accessibility_actions(actions);
        self.request_redraw();
    }

    pub fn request_redraw(&mut self) {
        self.needs_redraw.raise();
        if self.configured {
            self.generate_frame_if_needed();
        }
    }
}

// PlatformWindow Trait Implementation (Cross-platform V2 Event System)

/// Update `wl_surface.set_input_region` from physical-pixel alpha bounds,
/// dividing by buffer scale (rounded outward) to match surface-local coordinates.
fn apply_input_region_from_shape(
    wayland: &Wayland,
    compositor: *mut defines::wl_compositor,
    surface: *mut defines::wl_surface,
    rects: &[azul_layout::cpurender::ShapeRect],
    scale: f32,
) {
    if compositor.is_null() || surface.is_null() || rects.is_empty() {
        return;
    }
    let scale = scale.max(0.01);
    unsafe {
        let region = (wayland.wl_compositor_create_region)(compositor);
        if region.is_null() {
            return;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // pixel coords
        for r in rects {
            let x0 = (r.x as f32 / scale).floor();
            let y0 = (r.y as f32 / scale).floor();
            let x1 = ((r.x + r.width) as f32 / scale).ceil();
            let y1 = ((r.y + r.height) as f32 / scale).ceil();
            (wayland.wl_region_add)(
                region,
                x0 as i32,
                y0 as i32,
                (x1 - x0) as i32,
                (y1 - y0) as i32,
            );
        }
        (wayland.wl_surface_set_input_region)(surface, region);
        (wayland.wl_region_destroy)(region);
    }
}

impl PlatformWindow for WaylandWindow {
    /// The transparency effects were switched: the window's material is the one it asked for, or
    /// `Opaque` (`CommonWindowState::effective_background_material`).
    fn reapply_background_material(&mut self) {
        let requested = self.common.current_window_state().flags.background_material;
        self.apply_background_material(requested);
    }

    /// WPE WebKit, composited (`linux::webview`), made at the first call.
    fn webview_backend(
        &mut self,
    ) -> Option<&mut dyn crate::desktop::shell2::common::webview::WebViewBackend> {
        let scale = self
            .common
            .current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get();
        let views = self
            .webviews
            .get_or_insert_with(|| {
                super::webview::WpeWebViews::new(
                    scale,
                    &self.resources.app_shared.settings().platform,
                )
            });
        views.set_scale(scale);
        Some(views as &mut dyn crate::desktop::shell2::common::webview::WebViewBackend)
    }

    /// `handle_key` routes keys directly to a focus-taking `active_popup`,
    /// so shared mailbox forwarding is skipped (list popups use `deliver_forwarded_keys`).
    fn popups_route_keys_natively(&self) -> bool {
        true
    }

    /// Replay, in the `active_popup`, the keys the parent's pass just
    /// forwarded to it (a list popup's navigation keys), then service
    /// whatever that asked for (an Enter that picked an option closes it).
    fn deliver_forwarded_keys(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        if let Some(popup) = self.topmost_popup_mut() {
            if crate::desktop::shell2::common::transient::has_forwarded_keys(
                popup.common.current_window_state(),
            ) {
                let r = popup.process_window_events(0);
                popup.apply_event_result(r);
            }
        }
        self.drive_active_popup();
    }

    /// Publish clipboard content directly on `self` to avoid re-entrantly
    /// borrowing `&mut WaylandWindow` through the window registry.
    fn write_clipboard_payload(
        &mut self,
        payload: &crate::desktop::shell2::common::clipboard::ClipboardPayload,
    ) -> bool {
        clipboard::write_payload_on(self, payload).is_ok()
    }

    /// See [`Self::write_clipboard_payload`].
    fn read_clipboard_payload(&mut self) -> Option<crate::desktop::shell2::common::clipboard::ClipboardPayload> {
        clipboard::read_payload_on(self)
    }

    fn capture_screen_for_eyedropper(&mut self) -> Option<crate::desktop::eyedropper::Screenshot> {
        let scale = self
            .common
            .current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get();
        crate::desktop::eyedropper::wayland::capture(scale)
    }

    fn apply_window_shape(&mut self, rects: &[azul_layout::cpurender::ShapeRect]) {
        let scale = self
            .common
            .current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get();
        apply_input_region_from_shape(&self.wayland, self.compositor, self.surface, rects, scale);
    }

    /// Rebuild the owned shm pool or EGL drawable on application-initiated resize,
    /// since the compositor does not send a configure event for client-driven sizes.
    fn resize_platform_surface(&mut self, width: i32, height: i32) {
        self.resize_surface(width, height);
    }

    fn regenerate_layout_once(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // The single pass. The bounded lifecycle loop lives in the trait
        // default `regenerate_layout`, which is what frame paths call.
        self.regenerate_layout_inner()
    }

    impl_platform_window_getters!(common);

    fn get_raw_window_handle(&self) -> RawWindowHandle {
        RawWindowHandle::Wayland(WaylandHandle {
            surface: self.surface as *mut c_void,
            display: self.display as *mut c_void,
        })
    }

    fn prepare_callback_invocation(&mut self) -> event::InvokeSingleCallbackBorrows {
        let borrows = self.common.layout_borrows();

        event::InvokeSingleCallbackBorrows {
            layout_window: borrows
                .layout_window
                .expect("Layout window must exist for callback invocation"),
            window_handle: RawWindowHandle::Wayland(WaylandHandle {
                surface: self.surface as *mut c_void,
                display: self.display as *mut c_void,
            }),
            gl_context_ptr: borrows.gl_context_ptr,
            fc_cache_clone: (**borrows.fc_cache).clone(),
            system_style: borrows.system_style.clone(),
            previous_window_state: borrows.previous_window_state,
            current_window_state: borrows.current_window_state,
            renderer_resources: borrows.renderer_resources,
        }
    }

    // Timer Management (Wayland Implementation - uses timerfd for native OS timer support)

    fn flush_a11y_tree_update(&mut self) {
        // Push incremental a11y updates (text edits / caret moves) parked in `last_tree_update`.
        #[cfg(feature = "a11y")]
        {
            let pending = self
                .common
                .layout_window
                .as_mut()
                .and_then(|lw| lw.a11y_manager.take_pending());
            if let Some(update) = pending {
                self.accessibility_adapter.update_tree(update);
            }
        }
    }

    fn start_timer(&mut self, timer_id: usize, timer: azul_layout::timer::Timer) {
        let interval_ms = timer.tick_millis();
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .insert(azul_core::task::TimerId { id: timer_id }, timer);
        }
        super::timer::start_timerfd(&mut self.timer_fds, timer_id, interval_ms, "Wayland");
    }

    fn stop_timer(&mut self, timer_id: usize) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .remove(&azul_core::task::TimerId { id: timer_id });
        }
        super::timer::stop_timerfd(&mut self.timer_fds, timer_id, "Wayland");
    }

    // Thread Management (Wayland Implementation - Stored in LayoutWindow)

    fn start_thread_poll_timer(&mut self) {
        // No timer, and no request: the loop polls on a 16 ms tick for as long as `layout_window.threads` is not
        // empty and reads that at every turn (the `has_threads` of its `poll` timeout), so the thread this
        // follows is polled from the next turn on. This used to mark the DOM for regeneration "to start
        // checking": the app's whole `layout()` and a whole solve, for the first thread of every start that has
        // one (a map's tile fetches and a camera's capture thread are started by the AfterMount of the page's
        // widgets), a second full layout right after the first picture (E76).
    }

    fn stop_thread_poll_timer(&mut self) {
        // No-op for Wayland - thread checking stops automatically when
        // layout_window.threads becomes empty
    }

    fn add_threads(
        &mut self,
        threads: std::collections::BTreeMap<azul_core::task::ThreadId, azul_layout::thread::Thread>,
    ) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            for (thread_id, thread) in threads {
                layout_window.threads.insert(thread_id, thread);
            }
        }
        // No request for a rebuild: the loop polls threads while there are any (see `start_thread_poll_timer`).
    }

    fn remove_threads(
        &mut self,
        thread_ids: &std::collections::BTreeSet<azul_core::task::ThreadId>,
    ) {
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            for thread_id in thread_ids {
                drop(layout_window.remove_thread(thread_id));
            }
        }
    }

    fn request_regeneration_all_windows(&mut self) {
        for wid in super::registry::get_all_window_ids() {
            if wid == self.surface as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::Wayland(w) = unsafe { &mut *wptr } {
                    w.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    w.request_redraw();
                }
            }
        }
        // The nested xdg_popups are not registered windows; repaint them too.
        for depth in 0..self.popup_surfaces().len() {
            if let Some(p) = self.popup_at_depth_mut(depth) {
                p.request_repaint();
            }
        }
    }

    fn adopt_app_light_in_other_windows(&mut self) {
        for wid in super::registry::get_all_window_ids() {
            if wid == self.surface as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::Wayland(w) = unsafe { &mut *wptr } {
                    let changed = w
                        .common
                        .layout_window
                        .as_mut()
                        .is_some_and(azul_layout::window::LayoutWindow::adopt_app_light);
                    if changed {
                        w.request_redraw();
                    }
                }
            }
        }
    }

    fn adopt_app_mode_in_other_windows(&mut self) {
        // The same registry walk as above; each window adopts the app's
        // mode through its own trigger (restyle, or a rebuild where its
        // `layout()` read the mode).
        for wid in super::registry::get_all_window_ids() {
            if wid == self.surface as u64 {
                continue;
            }
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::Wayland(w) = unsafe { &mut *wptr } {
                    if w.adopt_app_mode() {
                        w.request_redraw();
                    }
                }
            }
        }
        // Nested `xdg_popup`s are owned by this window (whose callback is on the stack),
        // so only update light/dark mode and request a rebuild.
        for depth in 0..self.popup_surfaces().len() {
            if let Some(p) = self.popup_at_depth_mut(depth) {
                if p.adopt_app_mode_deferred() {
                    p.request_repaint();
                }
            }
        }
    }

    fn queue_window_create(&mut self, options: azul_layout::window_state::WindowCreateOptions) {
        self.pending_window_creates.push(options);
    }

    // Menu display

    fn show_menu_from_callback(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: azul_core::geom::LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        // Check if native menus are enabled
        if self
            .common
            .current_window_state()
            .flags
            .use_native_context_menus
        {
            // TODO: Show native Wayland popup via xdg_popup protocol
            log_debug!(
                LogCategory::Platform,
                "[Wayland] Native xdg_popup menu at ({}, {}) - not yet implemented, using fallback",
                position.x,
                position.y
            );
            self.show_fallback_menu(menu, position, anchor);
        } else {
            // Show fallback DOM-based menu
            self.show_fallback_menu(menu, position, anchor);
        }
    }

    // Tooltip Methods (Wayland Implementation)

    fn show_tooltip_window(&mut self, tip: &azul_layout::tooltip::TooltipView) {
        // Wayland tooltips are popups anchored on the parent surface, which is
        // the space the placement is in.
        self.show_tooltip(tip);
    }

    fn fade_tooltip_window(&mut self, opacity: f32) {
        if let Some(tooltip) = self.tooltip.as_mut() {
            tooltip.set_opacity(opacity);
        }
    }

    fn hide_tooltip_window(&mut self) {
        self.hide_tooltip();
    }

    /// Toggle pointer lock via `zwp_pointer_constraints_v1` and `zwp_relative_pointer_v1`.
    ///
    /// Both protocols are required (constraints lock position; relative-pointer provides deltas).
    /// Destroying the constraint object releases the lock.
    fn handle_set_pointer_lock(&mut self, locked: bool) -> bool {
        // The listener data pointer is the window itself, the same convention
        // every other listener here uses.
        let data = (self as *mut Self).cast::<core::ffi::c_void>();
        unsafe { events::set_pointer_lock(self, data, locked) }
    }

    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        // Wayland: use xdg_toplevel_move to let the compositor manage the window move.
        // This requires the toplevel handle, seat, and the serial of the press.
        let toplevel = self.xdg_toplevel;
        let seat = self.seat;
        let serial = self.pointer_state.press_serial;
        if toplevel.is_null() || seat.is_null() || serial == 0 {
            wl_trace!(
                self.resources.linux().wl_trace,
                "xdg_toplevel.move NOT sent: toplevel={:?} seat={:?} serial={serial}",
                toplevel,
                seat
            );
            return WindowMove::Refused(MoveRefusal::NoPress);
        }
        wl_trace!(
            self.resources.linux().wl_trace,
            "xdg_toplevel.move serial={serial} — compositor takes the grab"
        );
        unsafe {
            (self.wayland.xdg_toplevel_move)(toplevel, seat, serial);
        }
        WindowMove::BySystem
    }

    fn show_window_menu(&mut self, at: LogicalPosition) -> WindowMenu {
        let serial = self.pointer_state.press_serial;
        if self.xdg_toplevel.is_null() || self.seat.is_null() || serial == 0 {
            return WindowMenu::None;
        }
        unsafe {
            (self.wayland.xdg_toplevel_show_window_menu)(
                self.xdg_toplevel,
                self.seat,
                serial,
                at.x as i32,
                at.y as i32,
            );
        }
        WindowMenu::Shown
    }

    fn sync_window_state(&mut self) {
        WaylandWindow::sync_window_state(self);
    }
}

impl WaylandWindow {
    /// Show a fallback window-based menu anchored via `xdg_positioner` against
    /// the trigger control (or pointer), since Wayland clients have no screen coordinates.
    fn show_fallback_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: azul_core::geom::LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        // Pass the control's anchor rect so `xdg_positioner` flips, slides, and sizes against it.
        let menu_options = self::menu::menu_options(
            self.common.menu_picks.clone(),
            menu,
            &self.common.system_style,
            position,
            anchor,
        );

        log_debug!(
            LogCategory::Window,
            "[Wayland] Queuing fallback menu window at parent-relative ({}, {}) - will be created \
             in event loop",
            position.x,
            position.y
        );

        self.pending_window_creates.push(menu_options);
    }

    /// Open a `WindowType::Menu` as a nested `xdg_popup` anchored to its trigger
    /// rect from `MenuWindowData` (parent-surface coordinates), replacing any open menu.
    pub fn open_menu_popup(&mut self, options: WindowCreateOptions) -> Result<(), String> {
        // A new menu replaces any currently-open one.
        self.dismiss_active_popup();

        // Placement rules come from `MenuWindowData` or `TransientWindowData::floating`
        // in parent-surface coordinates and map directly to `xdg_positioner_rules`.
        let placement = crate::desktop::menu::menu_placement_of(&options)
            .or_else(|| match &options.window_state.layout_callback.ctx {
                azul_core::refany::OptionRefAny::Some(refany) => {
                    let mut r = refany.clone();
                    let transient = r
                        .downcast_ref::<
                            crate::desktop::shell2::common::transient::TransientWindowData,
                        >()
                        .map(|d| d.floating);
                    transient
                }
                azul_core::refany::OptionRefAny::None => None,
            })
        .unwrap_or_else(|| {
            azul_layout::placement::FloatingPlacement::at_point(
                azul_core::geom::LogicalPosition::zero(),
                true,
            )
        });
        let anchor_rect = placement.anchor;

        // One rounding for the positioner, the buffer and the viewport
        // destination alike (see `menu::popup_size_px`).
        let popup_size = self::menu::popup_size_px(options.window_state.size.dimensions);
        let mut options = options;
        options.window_state.size.dimensions = popup_size;

        crate::plog_info!(
            "[wayland-popup] open_menu_popup: anchor=({:.0},{:.0} {:.0}x{:.0}) size={:.0}x{:.0}",
            anchor_rect.origin.x,
            anchor_rect.origin.y,
            anchor_rect.size.width,
            anchor_rect.size.height,
            popup_size.width,
            popup_size.height
        );
        let popup = WaylandPopup::new(self, &placement, popup_size, options, self.xdg_surface)?;
        self.active_popup = Some(Box::new(popup));
        crate::plog_info!("[wayland-popup] xdg_popup created + grab requested, awaiting configure");

        // Flush the get_popup/grab/commit requests so the compositor configures
        // the popup before the next loop iteration renders into it.
        unsafe {
            (self.wayland.wl_display_flush)(self.display);
        }
        Ok(())
    }

    /// Dismiss (close + drop) the active menu popup, if any. Dropping the popup
    /// destroys its wl objects and releases the seat grab.
    pub fn dismiss_active_popup(&mut self) {
        if let Some(mut popup) = self.active_popup.take() {
            // Notify `<transient-window>` owners of dismissal through the mailbox
            // so widget open state stays in sync after `popup_done` or outside clicks.
            use crate::desktop::shell2::common::transient::{
                poll_popup, post_dismissed, PopupAction,
            };
            // Adopt outstanding screen-color pick request IDs from the closing popup
            // so replies still reach the picker callbacks in this parent DOM.
            let orphaned_picks = popup
                .common
                .layout_window
                .as_mut()
                .map(|lw| lw.eyedropper_manager.take_issued())
                .unwrap_or_default();
            if !orphaned_picks.is_empty() {
                if let Some(lw) = self.common.layout_window.as_mut() {
                    lw.eyedropper_manager.adopt_issued(orphaned_picks);
                }
            }
            let closed_by_parent =
                poll_popup(popup.common.current_window_state()) == PopupAction::Close;
            if !closed_by_parent && post_dismissed(popup.common.current_window_state()) {
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                self.request_redraw();
            }
            drop(popup);
            unsafe {
                (self.wayland.wl_display_flush)(self.display);
            }
        }
    }

    /// Service the active popup each loop iteration: drop it if the compositor
    /// dismissed it (click-outside / popup_done), otherwise render it once the
    /// compositor has configured it.
    pub fn drive_active_popup(&mut self) {
        // Close the whole popup chain when any popup is dismissed by the compositor,
        // Escape/focus loss, a menu selection, or the parent mailbox.
        if self.active_popup.is_none() {
            return;
        }
        let mut closes = false;
        let mut popup = self.active_popup.as_deref();
        while let Some(p) = popup {
            closes |= p.is_dismissed()
                || !p.is_open
                || p.close_requested()
                || crate::desktop::shell2::common::transient::poll_popup(
                    p.common.current_window_state(),
                ) == crate::desktop::shell2::common::transient::PopupAction::Close;
            popup = p.child.as_deref();
        }
        if closes {
            self.dismiss_active_popup();
            return;
        }
        // Menus requested from inside a popup nest on that popup (keeping it open);
        // other window requests fall back to the parent and replace the active popup.
        for depth in 0..self.popup_surfaces().len() {
            let Some(opener) = self.popup_at_depth_mut(depth) else {
                break;
            };
            let creates = core::mem::take(&mut opener.pending_window_creates);
            let on_surface = opener.xdg_surface;
            for options in creates {
                if opens_on_its_opener(&options) {
                    if let Err(e) = self.open_menu_on_popup(depth, on_surface, options) {
                        log_error!(
                            LogCategory::Window,
                            "[Wayland] Failed to open a menu on its popup: {}",
                            e
                        );
                    }
                } else {
                    self.pending_window_creates.push(options);
                }
            }
        }
        for depth in 0..self.popup_surfaces().len() {
            if let Some(popup) = self.popup_at_depth_mut(depth) {
                popup.render_if_ready();
            }
        }
    }

    /// Open `options` as a nested submenu on popup `depth` (`on_surface`), anchored
    /// in that popup's local coordinates and replacing any existing child popup.
    fn open_menu_on_popup(
        &mut self,
        depth: usize,
        on_surface: *mut defines::xdg_surface,
        options: WindowCreateOptions,
    ) -> Result<(), String> {
        let placement = crate::desktop::menu::menu_placement_of(&options)
            .ok_or_else(|| "not a menu".to_string())?;
        let popup_size = self::menu::popup_size_px(options.window_state.size.dimensions);
        let mut options = options;
        options.window_state.size.dimensions = popup_size;
        let menu = WaylandPopup::new(self, &placement, popup_size, options, on_surface)?;
        if let Some(opener) = self.popup_at_depth_mut(depth) {
            if let Some(mut previous) = opener.child.replace(Box::new(menu)) {
                previous.close();
            }
        }
        unsafe {
            (self.wayland.wl_display_flush)(self.display);
        }
        Ok(())
    }

    /// The surfaces of the open popups, outermost first: the active popup and
    /// the menus opened on it, each on the surface of the one before.
    fn popup_surfaces(&self) -> Vec<usize> {
        let mut surfaces = Vec::new();
        let mut popup = self.active_popup.as_deref();
        while let Some(p) = popup {
            surfaces.push(p.surface as usize);
            popup = p.child.as_deref();
        }
        surfaces
    }

    /// The popup `depth` menus deep in the chain (0: the active popup).
    fn popup_at_depth_mut(&mut self, depth: usize) -> Option<&mut WaylandPopup> {
        let mut popup = self.active_popup.as_deref_mut()?;
        for _ in 0..depth {
            popup = popup.child.as_deref_mut()?;
        }
        Some(popup)
    }

    /// Whether `surface` is one of the open popups'.
    pub(super) fn is_popup_surface(&self, surface: *mut defines::wl_surface) -> bool {
        !surface.is_null() && self.popup_surfaces().contains(&(surface as usize))
    }

    /// The topmost popup: the last menu opened, which holds the keyboard.
    fn topmost_popup(&self) -> Option<&WaylandPopup> {
        let mut popup = self.active_popup.as_deref()?;
        while let Some(child) = popup.child.as_deref() {
            popup = child;
        }
        Some(popup)
    }

    /// [`Self::topmost_popup`], to hand it input.
    pub(super) fn topmost_popup_mut(&mut self) -> Option<&mut WaylandPopup> {
        let depth = self.popup_surfaces().len().checked_sub(1)?;
        self.popup_at_depth_mut(depth)
    }

    /// The popup with `surface`, of the open ones.
    pub(super) fn popup_with_surface_mut(
        &mut self,
        surface: *mut defines::wl_surface,
    ) -> Option<&mut WaylandPopup> {
        let depth = self
            .popup_surfaces()
            .iter()
            .position(|&s| s == surface as usize)?;
        self.popup_at_depth_mut(depth)
    }

    /// The popup pointer input goes to: the one the pointer entered, else the
    /// topmost.
    fn input_popup_mut(&mut self) -> Option<&mut WaylandPopup> {
        let surfaces = self.popup_surfaces();
        let depth = surfaces
            .iter()
            .position(|&s| s == self.pointer_popup_surface)
            .or_else(|| surfaces.len().checked_sub(1))?;
        self.popup_at_depth_mut(depth)
    }

    pub fn new(
        mut options: WindowCreateOptions,
        resources: Arc<super::AppResources>,
    ) -> Result<Self, WindowError> {
        // If background_color is None and no material effect, use system window background
        // Note: When a material is set, the renderer will use transparent clear color automatically
        crate::desktop::shell2::common::resolve_initial_background_color(
            &mut options,
            &resources.system_style,
            resources.app_shared.mode(),
        );

        // Extract create_callback before consuming options
        let create_callback = options.create_callback.clone();

        // The marks of the app's start (`AZ_STARTUP=1`): a handle of its own, the window moves out of here.
        let startup = resources.app_shared.startup_handle();
        startup.mark("wayland:new_begin");
        let wayland = Wayland::new().map_err(|e| {
            WindowError::PlatformError(format!("Failed to load libwayland-client: {:?}", e))
        })?;
        let xkb = Xkb::new().map_err(|e| {
            WindowError::PlatformError(format!("Failed to load libxkbcommon: {:?}", e))
        })?;
        startup.mark("wayland:libs_loaded");

        let display = unsafe { (wayland.wl_display_connect)(std::ptr::null()) };
        if display.is_null() {
            return Err(WindowError::PlatformError(
                "Failed to connect to Wayland display".into(),
            ));
        }
        startup.mark("wayland:display_connected");

        let event_queue = unsafe { (wayland.wl_display_create_queue)(display) };
        let registry = unsafe { (wayland.wl_display_get_registry)(display) };
        unsafe { (wayland.wl_proxy_set_queue)(registry as _, event_queue) };

        // Initialize LayoutWindow
        let mut layout_window =
            crate::desktop::shell2::common::layout::layout_window_sharing_fonts(
                resources.font_manager.as_ref(),
                &resources.fc_cache,
            )
            .map_err(|e| {
                WindowError::PlatformError(format!("LayoutWindow::new failed: {:?}", e))
            })?;
        layout_window.routes = resources.config.routes.clone();
        resources
            .app_shared
            .seed_window(&mut layout_window, &resources.config);
        layout_window.webviews.set_platform(super::webview::platform());

        let mut common = event::CommonWindowState::new(
            FullWindowState {
                title: options.window_state.title.clone(),
                size: options.window_state.size,
                position: options.window_state.position,
                flags: options.window_state.flags,
                mode: options.window_state.mode,
                debug_state: options.window_state.debug_state,
                keyboard_state: options.window_state.keyboard_state.clone(),
                mouse_state: options.window_state.mouse_state.clone(),
                touch_state: options.window_state.touch_state.clone(),
                ime_position: options.window_state.ime_position,
                platform_specific_options: options.window_state.platform_specific_options.clone(),
                renderer_options: options.window_state.renderer_options,
                background_color: options.window_state.background_color,
                layout_callback: options.window_state.layout_callback.clone(),
                monitor_id: OptionU32::None,
                window_id: options.window_state.window_id.clone(),
                window_focused: false,
                active_route: azul_core::resources::OptionRouteMatch::None,
                pointer_seats: azul_core::window::PointerSeatVec::from_const_slice(&[]),
                keyboard_seats: azul_core::window::KeyboardSeatVec::from_const_slice(&[]),
            },
            options.mode,
            options.background_color_light,
            options.background_color_dark,
            resources.fc_cache.clone(),
            resources.system_style.clone(),
            resources.app_data.clone(),
            resources.undo_manager.clone(),
            resources.app_shared.clone(),
        );
        common.set_layout_window(layout_window);
        common.cpu_hit_tester = Some(azul_layout::headless::CpuHitTester::new());
        common.gl_context_ptr = None.into();
        common.regen = crate::desktop::shell2::common::event::RegenerationState::idle_initial();

        let mut window = Self {
            wayland: wayland.clone(),
            xkb,
            gtk_im: std::cell::OnceCell::new(),
            text_input_manager: None, // Will be populated if compositor supports text-input v3
            text_input: None,
            text_input_active: false,
            text_input_enabled: false,
            text_input_pending: events::TextInputPendingState::default(),
            seat_text_inputs: std::collections::BTreeMap::new(),
            seat_text_input_pending: std::collections::BTreeMap::new(),
            seat_text_input_enabled: std::collections::BTreeSet::new(),
            seat_ime_rects: std::collections::BTreeMap::new(),
            display,
            event_queue,
            registry,
            compositor: std::ptr::null_mut(),
            shm: std::ptr::null_mut(),
            seat: std::ptr::null_mut(),
            seats: crate::desktop::shell2::common::seats::SeatTable::new(),
            seat_axis: std::collections::BTreeMap::new(),
            seat_serials: std::collections::BTreeMap::new(),
            seat_primary_selection_devices: std::collections::BTreeMap::new(),
            seat_primary_selection_sources: std::collections::BTreeMap::new(),
            seat_primary_texts: std::collections::BTreeMap::new(),
            seat_primary_offers: std::collections::BTreeMap::new(),
            seat_cursor_surfaces: std::collections::BTreeMap::new(),
            seat_over_popup: std::collections::BTreeSet::new(),
            xdg_wm_base: std::ptr::null_mut(),
            surface: std::ptr::null_mut(),
            xdg_surface: std::ptr::null_mut(),
            xdg_toplevel: std::ptr::null_mut(),
            is_open: true,
            configured: false,
            configure_size_changed: false,
            subcompositor: None,
            blur_manager: None,
            current_blur: None,
            decoration_manager: None,
            toplevel_decoration: None,
            xdg_activation: None,
            foreign: foreign::Foreign::default(),
            fractional_scale_manager: None,
            viewporter: None,
            fractional_scale: None,
            viewport: None,
            preferred_scale_120: None,
            tooltip: None,
            screensaver_inhibit_cookie: None,
            dbus_connection: None,
            common,
            new_frame_ready: Arc::new((Mutex::new(false), Condvar::new())),
            keyboard_state: events::WaylandKeyboardState::new(),
            pointer_state: events::PointerState::new(),
            keyboard: std::ptr::null_mut(),
            seat_keyboards: std::collections::BTreeMap::new(),
            touch: std::ptr::null_mut(),
            listeners_rebound: false,
            listener_proxies: Vec::new(),
            tablet_manager: std::ptr::null_mut(),
            tablet_seat: std::ptr::null_mut(),
            tablet_initialized: false,
            seat_tablet_seats: std::collections::BTreeMap::new(),
            tablet_tool_seats: std::collections::HashMap::new(),
            seat_tablet_pens: std::collections::BTreeMap::new(),
            relative_pointer_manager: std::ptr::null_mut(),
            relative_pointer: std::ptr::null_mut(),
            pointer_constraints: std::ptr::null_mut(),
            locked_pointer: std::ptr::null_mut(),
            pointer_gestures: std::ptr::null_mut(),
            pointer_gestures_version: 0,
            pointer_gestures_initialized: false,
            pinch_accumulated_rotation: 0.0,
            pinch_began: false,
            swipe_accumulated: (0.0, 0.0),
            data_device_manager: std::ptr::null_mut(),
            data_device: std::ptr::null_mut(),
            clipboard_offer: std::ptr::null_mut(),
            clipboard_source: std::ptr::null_mut(),
            last_input_serial: 0,
            primary_selection_manager: std::ptr::null_mut(),
            primary_selection_device: std::ptr::null_mut(),
            primary_selection_offer: std::ptr::null_mut(),
            primary_selection_source: std::ptr::null_mut(),
            primary_selection_initialized: false,
            current_axis_source: 0,
            pending_axis_value: (0.0, 0.0),
            pending_axis_discrete: (0.0, 0.0),
            pending_axis_value120_seen: false,
            axis_inverted: (false, false),
            pending_axis: false,
            seat_version: 0,
            data_device_version: 0,
            data_device_initialized: false,
            drag: events::WaylandDragState::default(),
            tablet_pen: events::TabletPenPending::default(),
            tablet_pad: events::TabletPadPending::default(),
            tablet_tools: std::collections::HashMap::new(),
            tablet_info: events::TabletStatic::default(),
            tablets: std::collections::HashMap::new(),
            tablet_tool_tablets: std::collections::HashMap::new(),
            tablet_pad_static: None,
            frame_callback_pending: false,
            frame_callback_armed_at: None,
            needs_redraw: super::super::common::event::LatchedRequest::default(),
            preference_watcher: super::system_style::PreferenceWatcher::start(
                &resources.app_shared.settings().platform,
                resources.app_shared.settings().desktop_answer,
            ),
            gpu_damage_rects: Vec::new(),
            gpu_last_render_presented: true,
            timer_fds: std::collections::BTreeMap::new(),
            #[cfg(feature = "a11y")]
            accessibility_adapter: LinuxAccessibilityAdapter::new(),
            // CPU rendering state will be initialized after receiving wl_shm from registry
            render_mode: RenderMode::Cpu(None),
            #[cfg(feature = "cpurender")]
            cpu_backend: crate::desktop::shell2::headless::CpuBackend::for_config(&resources.config),
            os_present_requested: true, // first present must be full
            // 25 chars/s after 400ms — the common compositor default; a
            // wl_keyboard.repeat_info event (seat v4+) overrides both.
            key_repeat_rate_ms: 40,
            key_repeat_delay_ms: 400,
            key_repeat_fd: unsafe {
                libc::timerfd_create(
                    libc::CLOCK_MONOTONIC,
                    libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
                )
            },
            key_repeat_keycode: None,
            pressed_key_vks: std::collections::BTreeMap::new(),
            known_outputs: Vec::new(),
            current_outputs: Vec::new(),
            pending_window_creates: Vec::new(),
            active_popup: None,
            pointer_over_popup: false,
            pointer_popup_surface: 0,
            gnome_menu: None, // Will be initialized if GNOME menus are enabled
            resources: resources.clone(),
            dynamic_selector_context: {
                let mut ctx = azul_css::dynamic_selector::DynamicSelectorContext::from_system_style(
                    &resources.system_style,
                );
                ctx.viewport_width = options.window_state.size.dimensions.width;
                ctx.viewport_height = options.window_state.size.dimensions.height;
                ctx.orientation = if ctx.viewport_width > ctx.viewport_height {
                    azul_css::dynamic_selector::OrientationType::Landscape
                } else {
                    azul_css::dynamic_selector::OrientationType::Portrait
                };
                ctx
            },
            webviews: None,
        };

        // Initialize the AT-SPI accessibility adapter via `accesskit_unix` (mirroring X11).
        #[cfg(feature = "a11y")]
        {
            let window_name = "Azul Window";
            window
                .accessibility_adapter
                .initialize(window_name)
                .map_err(|e| {
                    WindowError::PlatformError(format!("Accessibility init failed: {}", e))
                })?;
            startup.mark("wayland:a11y_initialized");
        }

        // 'static: the proxy keeps the pointer (a stack-local would be a
        // use-after-free once globals arrive after this frame, e.g. hotplug).
        static REGISTRY_LISTENER: defines::wl_registry_listener = defines::wl_registry_listener {
            global: events::registry_global_handler,
            global_remove: events::registry_global_remove_handler,
        };
        unsafe {
            (window.wayland.wl_proxy_add_listener)(
                registry as _,
                &REGISTRY_LISTENER as *const _ as _,
                &mut window as *mut _ as *mut _,
            )
        };
        window.track_listener(registry);
        // The registry and bound globals live on `event_queue`, so the initial
        // roundtrip must dispatch that queue rather than the default queue.
        unsafe { (window.wayland.wl_display_roundtrip_queue)(display, window.event_queue) };
        // Run a second roundtrip so newly bound `wl_output` globals deliver their
        // geometry/mode/scale/`done` events before seeding the monitor cache (avoiding
        // fallback CLI monitor-detection spawns at startup).
        unsafe { (window.wayland.wl_display_roundtrip_queue)(display, window.event_queue) };

        // Initialize monitor cache once at window creation
        if let Some(ref lw) = window.common.layout_window {
            if let Ok(mut guard) = lw.monitors.lock() {
                *guard = crate::desktop::display::get_monitors();
            }
        }

        if window.compositor.is_null() || window.xdg_wm_base.is_null() {
            return Err(WindowError::PlatformError(
                "Wayland: required globals (wl_compositor / xdg_wm_base) not advertised by \
                 compositor"
                    .into(),
            ));
        }
        startup.mark("wayland:globals_bound");

        window.surface =
            unsafe { (window.wayland.wl_compositor_create_surface)(window.compositor) };

        // Add wl_surface listener to track which monitors the window is on
        static SURFACE_LISTENER: defines::wl_surface_listener = defines::wl_surface_listener {
            enter: events::wl_surface_enter_handler,
            leave: events::wl_surface_leave_handler,
        };
        unsafe {
            (window.wayland.wl_surface_add_listener)(
                window.surface,
                &SURFACE_LISTENER,
                &mut window as *mut _ as *mut _,
            )
        };
        window.track_listener(window.surface);

        // Create per-surface `wp-fractional-scale-v1` and `wp-viewporter` objects if bound;
        // integer `wl_output` scaling remains active until `preferred_scale` arrives.
        if let Some(mgr) = window.fractional_scale_manager {
            unsafe {
                // get_fractional_scale: opcode 1, "no" (new_id, object<wl_surface>)
                // — same marshal_constructor pattern as get_toplevel_decoration.
                type GetFracCtor = unsafe extern "C" fn(
                    *mut defines::wl_proxy,
                    u32,
                    *const defines::wl_interface,
                    *mut c_void,
                    *mut defines::wl_surface,
                ) -> *mut defines::wl_proxy;
                let f: GetFracCtor =
                    std::mem::transmute(window.wayland.wl_proxy_marshal_constructor);
                let fs = f(
                    mgr as *mut defines::wl_proxy,
                    1, // opcode 1 = get_fractional_scale (opcode 0 is `destroy`!)
                    defines::get_wp_fractional_scale_v1_interface(),
                    std::ptr::null_mut(),
                    window.surface,
                );
                if !fs.is_null() {
                    static FRACTIONAL_SCALE_LISTENER: defines::wp_fractional_scale_v1_listener =
                        defines::wp_fractional_scale_v1_listener {
                            preferred_scale: events::wp_fractional_scale_preferred_scale_handler,
                        };
                    (window.wayland.wl_proxy_add_listener)(
                        fs,
                        &FRACTIONAL_SCALE_LISTENER as *const _ as *const _,
                        &mut window as *mut _ as *mut _,
                    );
                    window.track_listener(fs);
                    window.fractional_scale = Some(fs as *mut defines::wp_fractional_scale_v1);
                }
            }
        }
        if let Some(vpr) = window.viewporter {
            window.viewport =
                unsafe { wp_viewporter_get_viewport(&window.wayland, vpr, window.surface) };
            if window.fractional_scale.is_some() && window.viewport.is_some() {
                log_info!(
                    LogCategory::Platform,
                    "[Wayland] Fractional scaling enabled (wp_fractional_scale_v1 + wp_viewport)"
                );
            }
        }

        window.xdg_surface = unsafe {
            (window.wayland.xdg_wm_base_get_xdg_surface)(window.xdg_wm_base, window.surface)
        };

        // 'static: wl_proxy_add_listener stores the pointer, so the listener must
        // outlive the proxy (a stack-local here is a use-after-free that only
        // "works" until the stack frame is reused).
        static XDG_SURFACE_LISTENER: defines::xdg_surface_listener =
            defines::xdg_surface_listener {
                configure: events::xdg_surface_configure_handler,
            };
        unsafe {
            (window.wayland.xdg_surface_add_listener)(
                window.xdg_surface,
                &XDG_SURFACE_LISTENER,
                &mut window as *mut _ as *mut _,
            )
        };
        window.track_listener(window.xdg_surface);

        window.xdg_toplevel =
            unsafe { (window.wayland.xdg_surface_get_toplevel)(window.xdg_surface) };

        // Attach listener to receive configure and close events from compositor
        static XDG_TOPLEVEL_LISTENER: defines::xdg_toplevel_listener =
            defines::xdg_toplevel_listener {
                configure: events::xdg_toplevel_configure_handler,
                close: events::xdg_toplevel_close_handler,
                configure_bounds: events::xdg_toplevel_configure_bounds_handler,
                wm_capabilities: events::xdg_toplevel_wm_capabilities_handler,
            };
        unsafe {
            (window.wayland.xdg_toplevel_add_listener)(
                window.xdg_toplevel,
                &XDG_TOPLEVEL_LISTENER,
                &mut window as *mut _ as *mut _,
            )
        };
        window.track_listener(window.xdg_toplevel);
        window.export_toplevel();

        // Negotiate decorations via `xdg-decoration-unstable-v1`: CSD/frameless
        // windows request `client_side` (1), others request `server_side` (2).
        // Compositor-less or unsupported setups fall back to CSD.
        if let Some(mgr) = window.decoration_manager {
            unsafe {
                let deco_iface = defines::get_zxdg_toplevel_decoration_v1_interface();
                // Use `wl_proxy_marshal_constructor` (`get_toplevel_decoration`: opcode 0, "no")
                // because `wl_proxy_marshal_flags` returns null for this constructor.
                type GetDecoCtor = unsafe extern "C" fn(
                    *mut defines::wl_proxy,
                    u32,
                    *const defines::wl_interface,
                    *mut std::ffi::c_void,
                    *mut defines::xdg_toplevel,
                ) -> *mut defines::wl_proxy;
                let f: GetDecoCtor =
                    std::mem::transmute(window.wayland.wl_proxy_marshal_constructor);
                // opcode 1 = get_toplevel_decoration (opcode 0 is `destroy`!).
                let deco = f(
                    mgr as *mut defines::wl_proxy,
                    1,
                    deco_iface,
                    std::ptr::null_mut(),
                    window.xdg_toplevel,
                );
                if !deco.is_null() {
                    static DECO_LISTENER: defines::zxdg_toplevel_decoration_v1_listener =
                        defines::zxdg_toplevel_decoration_v1_listener {
                            configure: events::toplevel_decoration_configure_handler,
                        };
                    (window.wayland.wl_proxy_add_listener)(
                        deco,
                        &DECO_LISTENER as *const _ as *const _,
                        // Temporary stack pointer; `rebind_listeners` updates it
                        // to the boxed `self` before any configure event dispatches.
                        &mut window as *mut WaylandWindow as *mut _,
                    );
                    window.track_listener(deco);
                    // Request `client_side` (1) for CSD/frameless windows and
                    // `server_side` (2) otherwise, honoring `flags.decorations`.
                    let flags = &window.common.current_window_state().flags;
                    let mode: u32 =
                        xdg_decoration_mode(flags.has_decorations, flags.decorations);
                    // set_mode: opcode 1, signature "u".
                    type SetModeFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32, u32);
                    let set_mode_fn: SetModeFn =
                        std::mem::transmute(window.wayland.wl_proxy_marshal);
                    set_mode_fn(deco, 1, mode);
                    window.toplevel_decoration =
                        Some(deco as *mut defines::zxdg_toplevel_decoration_v1);
                    log_info!(
                        LogCategory::Platform,
                        "[Wayland] Requested {} decorations (xdg-decoration)",
                        if mode == 2 {
                            "server-side"
                        } else {
                            "client-side"
                        }
                    );
                }
            }
        } else {
            // Without `xdg-decoration` (e.g., GNOME), the compositor draws no frame;
            // enable CSD for decorated windows so they retain titlebars and controls.
            if window.common.current_window_state().flags.decorations
                != azul_core::window::WindowDecorations::None
            {
                window
                    .common
                    .update_window_state(event::WindowStateSource::Os, |ws| {
                        ws.flags.decorations = azul_core::window::WindowDecorations::None;
                        ws.flags.has_decorations = true;
                    });
                log_info!(
                    LogCategory::Platform,
                    "[Wayland] No xdg-decoration protocol — falling back to CSD titlebar"
                );
            }
        }

        let title = CString::new(options.window_state.title.as_str()).unwrap();
        unsafe { (window.wayland.xdg_toplevel_set_title)(window.xdg_toplevel, title.as_ptr()) };

        // Set `app_id` for compositor window rules and taskbar/.desktop matching,
        // falling back to `desktop::app_identity` (binary name or `FLATPAK_ID`).
        let app_id: String = options
            .window_state
            .platform_specific_options
            .linux_options
            .wayland_app_id
            .as_ref()
            .map(|s| s.as_str().to_string())
            .unwrap_or_else(|| crate::desktop::app_identity::current().desktop_entry());
        if let Ok(app_id) = CString::new(app_id) {
            unsafe {
                (window.wayland.xdg_toplevel_set_app_id)(window.xdg_toplevel, app_id.as_ptr())
            };
        }

        let width = options.window_state.size.dimensions.width as i32;
        let height = options.window_state.size.dimensions.height as i32;

        // Backend selection:
        // - `AZ_BACKEND=cpu` / `HwAcceleration::Disabled`: pure CPU (`wl_shm` + `cpurender`), no GL.
        // - `AZ_BACKEND=gpu`: force GL even on software drivers.
        // - Auto: try GL, falling back to CPU on software rasterizers (`llvmpipe`/`swrast`).
        use crate::desktop::shell2::common::compositor::{AzBackend, GpuCheckResult};
        let backend = AzBackend::resolve(
            resources.app_shared.settings().shell.backend.as_deref(),
            options
                .renderer
                .as_option()
                .map(|r| r.hw_accel)
                .or(Some(options.window_state.renderer_options.hw_accel)),
        );
        let force_cpu = matches!(backend, AzBackend::Cpu | AzBackend::Headless);
        let force_gpu = matches!(backend, AzBackend::Gpu);

        let render_mode = if force_cpu {
            log_info!(
                LogCategory::Rendering,
                "[Wayland] AZ_BACKEND=cpu -> CPU rendering (no GL context created)"
            );
            RenderMode::Cpu(Some(CpuFallbackState::new(
                &wayland,
                window.shm,
                width,
                height,
                1,
                resources.app_shared.settings(),
            )?))
        } else {
            match gl::GlContext::new(&wayland, display, window.surface, width, height) {
                Ok(mut gl_context) => 'gpu: {
                    gl_context.configure_vsync(options.window_state.renderer_options.vsync);
                    // GL function loading must never dead-end to "no window".
                    let gl_functions = match gl_context
                        .egl
                        .as_ref()
                        .and_then(|egl| GlFunctions::initialize(egl).ok())
                    {
                        Some(f) => f,
                        None => {
                            log_warn!(
                                LogCategory::Rendering,
                                "[Wayland] GL function loading failed — falling back to CPU \
                                 rendering"
                            );
                            drop(gl_context);
                            break 'gpu RenderMode::Cpu(Some(CpuFallbackState::new(
                                &wayland,
                                window.shm,
                                width,
                                height,
                                1,
                                resources.app_shared.settings(),
                            )?));
                        }
                    };
                    // Detect a software rasterizer; under Auto, prefer cpurender.
                    gl_context.make_current();
                    // Query renderer info so diagnostics identify the rejected software GL driver.
                    let software_info =
                        match crate::desktop::shell2::common::compositor::query_gpu_info(
                            &gl_functions.functions,
                        ) {
                            GpuCheckResult::Blacklisted { info, reason } => Some((info, reason)),
                            _ => None,
                        };
                    let is_software = software_info.is_some();
                    if is_software && !force_gpu {
                        let (info, reason) = software_info.unwrap_or_default();
                        log_info!(
                            LogCategory::Rendering,
                            "[Wayland] software GL detected ({:?}: {}) -> CPU rendering \
                             (cpurender is faster; set AZ_BACKEND=gpu to override)",
                            info,
                            reason
                        );
                        drop(gl_context);
                        RenderMode::Cpu(Some(CpuFallbackState::new(
                            &wayland,
                            window.shm,
                            width,
                            height,
                            1,
                            resources.app_shared.settings(),
                        )?))
                    } else {
                        RenderMode::Gpu(gl_context, gl_functions)
                    }
                }
                Err(e) => {
                    log_warn!(
                        LogCategory::Rendering,
                        "[Wayland] GPU context failed: {:?}. Falling back to CPU.",
                        e
                    );
                    RenderMode::Cpu(Some(CpuFallbackState::new(
                        &wayland,
                        window.shm,
                        width,
                        height,
                        1,
                        resources.app_shared.settings(),
                    )?))
                }
            }
        };
        window.render_mode = render_mode;
        startup.mark_with("render_backend", || {
            format!(
                "backend={} requested={} device=wayland",
                if matches!(window.render_mode, RenderMode::Gpu(..)) { "gpu" } else { "cpu" },
                if force_cpu { "cpu" } else if force_gpu { "gpu" } else { "auto" }
            )
        });

        // Initialize WebRender on the GPU context; fall back to CPU on shader/init failure.
        let webrender_failed =
            if let RenderMode::Gpu(gl_context, gl_functions) = &mut window.render_mode {
                gl_context.make_current();
                // Borrow gl_functions separately to avoid double mutable borrow
                let gl_funcs_ref = gl_functions as *const GlFunctions;
                match window.initialize_webrender(&options, unsafe { &*gl_funcs_ref }) {
                    Ok(_) => false,
                    Err(e) => {
                        log_warn!(
                            LogCategory::Rendering,
                            "[Wayland] WebRender init failed: {:?} — falling back to CPU rendering",
                            e
                        );
                        true
                    }
                }
            } else {
                false
            };
        if webrender_failed {
            window.render_mode = RenderMode::Cpu(Some(CpuFallbackState::new(
                &wayland,
                window.shm,
                width,
                height,
                1,
                resources.app_shared.settings(),
            )?));
        }

        unsafe { (window.wayland.wl_surface_commit)(window.surface) };
        unsafe { (window.wayland.wl_display_flush)(display) };
        startup.mark("wayland:surface_committed");

        // Wayland delegates window placement to the compositor; position and monitor
        // fields act only as hints (`position_window_on_monitor` is a no-op).
        window.position_window_on_monitor(&options);

        // Initialize GNOME menu integration V2 (dlopen-based, no compile-time dependency)
        if options.window_state.flags.use_native_menus
            && super::gnome_menu::should_use_gnome_menus(resources.linux(), resources.platform())
        {
            let menu_trace =
                super::gnome_menu::MenuTrace::new(resources.linux().gnome_menu_debug);
            // Get shared DBus library instance (loaded once, shared across all windows)
            if let Some(dbus_lib) = super::gnome_menu::get_shared_dbus_lib_traced(menu_trace) {
                let app_name = &options.window_state.title;

                match super::gnome_menu::GnomeMenuManager::new(app_name, dbus_lib, menu_trace) {
                    Ok(manager) => {
                        // Register window with GNOME Shell
                        // Note: We don't have direct access to wl_surface handle as XID,
                        // but GNOME Shell may be able to find the window via app ID
                        let app_id = None; // TODO: Extract from x11_wm_classes if needed

                        if let Err(e) = manager.set_window_properties_wayland(
                            window.surface as u64, // Use surface pointer as window ID
                            &app_id,
                        ) {
                            log_warn!(
                                LogCategory::Platform,
                                "[Wayland] Failed to set GNOME menu window properties: {}. \
                                 Falling back to client-side decorations.",
                                e
                            );
                        } else {
                            window.gnome_menu = Some(manager);
                            log_info!(
                                LogCategory::Platform,
                                "[Wayland] GNOME menu integration V2 initialized successfully"
                            );
                        }
                    }
                    Err(e) => {
                        log_warn!(
                            LogCategory::Platform,
                            "[Wayland] Failed to initialize GNOME menu integration V2: {}. \
                             Falling back to client-side decorations.",
                            e
                        );
                    }
                }
            }
        }

        // Invoke create_callback if provided (for GL resource upload, config loading, etc.).
        // This runs after GL context is ready but before any layout is done.
        if let Some(mut callback) = create_callback.into_option() {
            use azul_core::window::RawWindowHandle;

            let raw_handle = RawWindowHandle::Wayland(azul_core::window::WaylandHandle {
                surface: window.surface as *mut _,
                display: window.display as *mut _,
            });

            // Initialize LayoutWindow if not already done
            if window.common.layout_window.is_none() {
                let mut layout_window =
                    crate::desktop::shell2::common::layout::layout_window_sharing_fonts(
                        window.resources.font_manager.as_ref(),
                        &window.resources.fc_cache,
                    )
                    .map_err(|e| {
                        WindowError::PlatformError(format!(
                            "Failed to create LayoutWindow: {:?}",
                            e
                        ))
                    })?;

                if let Some(doc_id) = window.common.document_id {
                    layout_window.document_id = doc_id;
                }
                if let Some(ns_id) = window.common.id_namespace {
                    layout_window.id_namespace = ns_id;
                }
                layout_window.current_window_state = window.common.current_window_state().clone();
                layout_window.renderer_type = Some(azul_core::window::RendererType::Hardware);
                layout_window.routes = window.resources.config.routes.clone();
                window
                    .resources
                    .app_shared
                    .seed_window(&mut layout_window, &window.resources.config);
                layout_window.webviews.set_platform(super::webview::platform());
                // Initialize monitor cache once at window creation
                if let Ok(mut guard) = layout_window.monitors.lock() {
                    *guard = crate::desktop::display::refresh_monitors();
                }
                window.common.set_layout_window(layout_window);
                // A fresh layout window starts with no tablet-device list;
                // re-publish what the descriptive listeners accumulated.
                window.sync_tablet_devices();
            }

            // Get mutable references needed for invoke_single_callback
            let borrows = window.common.layout_borrows();
            let layout_window = borrows
                .layout_window
                .expect("LayoutWindow should exist at this point");
            // Get app_data for callback
            let mut app_data_ref = window.resources.app_data.borrow_mut();

            let (changes, _update) = layout_window.invoke_single_callback(
                &mut callback,
                &mut *app_data_ref,
                &raw_handle,
                borrows.gl_context_ptr,
                window.resources.system_style.clone(),
                &azul_layout::callbacks::ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );

            drop(app_data_ref);
            use crate::desktop::shell2::common::event::PlatformWindow;
            for change in &changes {
                let r = window.apply_user_change(change);
                if r != azul_core::events::ProcessEventResult::DoNothing {
                    window
                        .common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                }
            }
        }

        // Register debug timer if AZ_DEBUG is enabled
        #[cfg(feature = "std")]
        if crate::desktop::shell2::common::debug_server::is_debug_enabled() {
            // Initialize LayoutWindow if not already done
            if window.common.layout_window.is_none() {
                if let Ok(mut layout_window) =
                    crate::desktop::shell2::common::layout::layout_window_sharing_fonts(
                        window.resources.font_manager.as_ref(),
                        &window.resources.fc_cache,
                    )
                {
                    if let Some(doc_id) = window.common.document_id {
                        layout_window.document_id = doc_id;
                    }
                    if let Some(ns_id) = window.common.id_namespace {
                        layout_window.id_namespace = ns_id;
                    }
                    layout_window.current_window_state =
                        window.common.current_window_state().clone();
                    layout_window.renderer_type = Some(azul_core::window::RendererType::Hardware);
                    layout_window.routes = window.resources.config.routes.clone();
                    window
                        .resources
                        .app_shared
                        .seed_window(&mut layout_window, &window.resources.config);
                    layout_window.webviews.set_platform(super::webview::platform());
                    // Initialize monitor cache once at window creation
                    if let Ok(mut guard) = layout_window.monitors.lock() {
                        *guard = crate::desktop::display::refresh_monitors();
                    }
                    window.common.set_layout_window(layout_window);
                    // Fresh layout window: re-publish the tablet-device list.
                    window.sync_tablet_devices();
                }
            }

            // Register debug timer is now done from run() with explicit channel + component map
        }

        // Apply initial background material if not Opaque
        {
            use azul_core::window::WindowBackgroundMaterial;
            let initial_material = window
                .common
                .current_window_state()
                .flags
                .background_material;
            if !matches!(initial_material, WindowBackgroundMaterial::Opaque) {
                log_trace!(
                    LogCategory::Window,
                    "[Wayland] Applying initial background material: {:?}",
                    initial_material
                );
                window.apply_background_material(initial_material);
            }
        }

        // Apply initial window state for fields not set during window creation
        window.apply_initial_window_state();

        startup.mark("wayland:new_done");
        Ok(window)
    }

    /// Position window on requested monitor (Wayland does not support this)
    fn position_window_on_monitor(&mut self, _options: &WindowCreateOptions) {
        // No-op on Wayland: the compositor controls window placement.
        // Fullscreen output selection or `zwlr_layer_shell_v1` could be added later.
    }

    fn initialize_webrender(
        &mut self,
        options: &WindowCreateOptions,
        gl_functions: &GlFunctions,
    ) -> Result<(), WindowError> {
        let new_frame_ready = Arc::new((Mutex::new(false), Condvar::new()));
        let (mut renderer, sender) = webrender::create_webrender_instance(
            gl_functions.functions.clone(),
            Box::new(Notifier {
                new_frame_ready: new_frame_ready.clone(),
                // The Wayland loop consumes the flag in its render path; frame
                // callbacks provide the wake. (An eventfd wake like X11's can
                // be added if idle-frame latency shows up here.)
                wake: None,
            }),
            wr_translate2::default_renderer_options(
                options,
                wr_translate2::create_program_cache(&gl_functions.functions),
                // EGL backend: buffer-age partial present (WR accumulates
                // dirty regions over the back buffer's age and reports the
                // total through this cell for eglSwapBuffersWithDamage).
                match &self.render_mode {
                    RenderMode::Gpu(gl_context, _) => Some(gl_context.wr_damage.clone()),
                    _ => None,
                },
            ),
            None,
        )
        .map_err(|e| WindowError::PlatformError(format!("WebRender init failed: {:?}", e)))?;

        // Register an `ExternalImageHandler` so canvas/GL texture external images
        // resolve instead of panicking inside WebRender.
        renderer.set_external_image_handler(Box::new(
            crate::desktop::wr_translate2::Compositor::default(),
        ));

        self.common.renderer = Some(renderer);
        self.common.render_api = Some(sender.create_api());

        // Size the initial framebuffer in rounded physical pixels (`get_physical_size`), matching X11.
        let phys = self.common.current_window_state().size.get_physical_size();
        let framebuffer_size = webrender::api::units::DeviceIntSize::new(
            (phys.width as i32).max(1),
            (phys.height as i32).max(1),
        );
        let render_api = self.common.render_api.as_mut().unwrap();
        let wr_doc_id = render_api.add_document(framebuffer_size);
        self.common.document_id = Some(wr_translate2::translate_document_id_wr(wr_doc_id));
        self.common.id_namespace = Some(wr_translate2::translate_id_namespace_wr(
            render_api.get_namespace_id(),
        ));
        let hit_tester_request = render_api.request_hit_tester(wr_doc_id);
        self.common.hit_tester = Some(AsyncHitTester::Requested(hit_tester_request));
        // Downgrade software GL drivers (`llvmpipe`/`swrast`) so desktop GLSL-150 SVG/FXAA shaders are skipped.
        let mut renderer_type = match crate::desktop::shell2::common::compositor::query_gpu_info(
            &gl_functions.functions,
        ) {
            crate::desktop::shell2::common::compositor::GpuCheckResult::Blacklisted {
                ref info,
                ref reason,
            } => {
                log_warn!(
                    LogCategory::Platform,
                    "[Wayland] software/blacklisted GL ({}): {} -- skipping GPU SVG/FXAA shaders",
                    info.renderer,
                    reason
                );
                RendererType::Software
            }
            _ => RendererType::Hardware,
        };
        // Probe shader compilation with `is_gl_usable()`; on failure downgrade
        // `GlContextPtr` to Software while keeping WebRender active.
        if matches!(renderer_type, RendererType::Hardware) {
            let probe = GlContextPtr::new(RendererType::Hardware, gl_functions.functions.clone());
            if !probe.is_gl_usable() {
                crate::plog_warn!(
                    "[Wayland] GL context unusable (shaders failed to compile at any GLSL \
                     version) -- skipping GPU SVG/FXAA/brush shaders"
                );
                renderer_type = RendererType::Software;
            }
        }
        self.common.gl_context_ptr = OptionGlContextPtr::Some(GlContextPtr::new(
            renderer_type,
            gl_functions.functions.clone(),
        ));
        self.new_frame_ready = new_frame_ready;

        Ok(())
    }

    pub fn wait_for_events(&mut self) -> Result<(), WindowError> {
        use super::super::common::event::PlatformWindow;

        // Re-point listeners to this stable address before the first dispatch (see
        // ensure_listeners_rebound / rebind_listeners).
        self.ensure_listeners_rebound();

        // First, dispatch any pending events without blocking
        let pending = unsafe {
            (self.wayland.wl_display_dispatch_queue_pending)(self.display, self.event_queue)
        };
        if pending > 0 {
            return Ok(()); // Events were processed
        }

        // Flush any pending render before parking in `poll()`: CPU buffer-held retries,
        // initial lazy shm allocation, or coalesced redraws after `done` leave work owed
        // with no outstanding frame callback (`generate_frame_if_needed` still honors the latch).
        let closing_now = !self.is_open || self.common.current_window_state().flags.close_requested;
        if self.configured && !closing_now {
            let vview_pending = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| !lw.pending_virtual_view_updates.is_empty())
                .unwrap_or(false);
            if self.common.regeneration_pending()
                || self.common.relayout_only_pending()
                || self.common.resize_relayout_pending()
                || self.needs_redraw.pending()
                || vview_pending
            {
                self.generate_frame_if_needed();
            }
        }

        // Skip parking when `loop_waker` signals pending app-level work (D-Bus
        // messages, notifications, or thread wakes) for the main loop to drain.
        if crate::desktop::loop_waker::must_not_park() {
            unsafe {
                (self.wayland.wl_display_flush)(self.display);
            }
            return Ok(());
        }

        // Get the display fd
        let display_fd = unsafe { (self.wayland.wl_display_get_fd)(self.display) };

        // An idle CPU window gives its spare shm buffer back (shm::idle_spare)
        // and otherwise says when to ask again - the poll below must not sleep
        // past that deadline. The destroy request goes out with the flush.
        let spare_deadline = match &mut self.render_mode {
            RenderMode::Cpu(Some(cpu_state)) if !closing_now => {
                cpu_state.release_idle_spare(std::time::Instant::now())
            }
            _ => None,
        };

        unsafe {
            // Flush outgoing requests
            (self.wayland.wl_display_flush)(self.display);

            // Build pollfd array: Wayland connection + all timer fds
            let mut pollfds: Vec<libc::pollfd> = Vec::with_capacity(1 + self.timer_fds.len());

            // Add Wayland display fd
            pollfds.push(libc::pollfd {
                fd: display_fd,
                events: libc::POLLIN,
                revents: 0,
            });

            // Add all timerfd's
            let timer_ids: Vec<usize> = self.timer_fds.keys().copied().collect();
            for &timer_id in &timer_ids {
                if let Some(&fd) = self.timer_fds.get(&timer_id) {
                    pollfds.push(libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    });
                }
            }

            // Key-repeat timerfd (armed while a repeatable key is held)
            let key_repeat_idx = pollfds.len();
            if self.key_repeat_fd >= 0 {
                pollfds.push(libc::pollfd {
                    fd: self.key_repeat_fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }
            // Per-seat key-repeat timer fds (one fd per non-primary seat).
            let seat_repeat_idx: Vec<(u64, usize)> = self
                .seat_keyboards
                .iter()
                .filter(|(_, kb)| kb.repeat_fd >= 0)
                .map(|(seat_id, kb)| {
                    let idx = pollfds.len();
                    pollfds.push(libc::pollfd {
                        fd: kb.repeat_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    });
                    (*seat_id, idx)
                })
                .collect();

            // Poll the `xdg-desktop-portal` `SettingChanged` eventfd so runtime
            // light/dark color-scheme changes wake an otherwise idle window.
            let theme_wake_idx = pollfds.len();
            let theme_wake_fd = super::system_style::theme_wake_fd(
                &self.resources.app_shared.settings().platform,
            );
            if theme_wake_fd >= 0 {
                pollfds.push(libc::pollfd {
                    fd: theme_wake_fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            // Include app-level wake fds (tray/notification D-Bus sockets and hotkey
            // portal waker) so readability wakes the main loop's collector.
            for fd in crate::desktop::loop_waker::wait_fds() {
                pollfds.push(libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            // Background worker threads have no poll fd; poll at ~16 ms while
            // active to drain writebacks, otherwise block until an fd wakes.
            let has_threads = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| !lw.threads.is_empty())
                .unwrap_or(false);
            // Use a zero timeout while closing so the run loop never blocks
            // indefinitely waiting for compositor events after the window closed.
            let closing = !self.is_open || self.common.current_window_state().flags.close_requested;
            let timeout_ms: i32 = if closing {
                0
            } else if has_threads {
                // Poll the threads once per frame of this window.
                i32::try_from(self.common.frame_interval().as_millis())
                    .unwrap_or(16)
                    .max(1)
            } else {
                -1
            };
            // ...but no longer than the spare buffer's idle deadline.
            let timeout_ms = match spare_deadline {
                Some(left) => {
                    let ms = i32::try_from(left.as_millis())
                        .unwrap_or(i32::MAX)
                        .saturating_add(1);
                    if timeout_ms < 0 {
                        ms
                    } else {
                        timeout_ms.min(ms)
                    }
                }
                None => timeout_ms,
            };

            let result = libc::poll(
                pollfds.as_mut_ptr(),
                pollfds.len() as libc::nfds_t,
                timeout_ms,
            );

            let mut any_timer_fired = false;
            let mut theme_woke = false;
            if result > 0 {
                // Check Wayland display fd
                if pollfds[0].revents & libc::POLLIN != 0 {
                    // Drain the socket non-blockingly (`prepare_read_queue`, `read_events`,
                    // `dispatch_queue_pending`) rather than `wl_display_dispatch_queue`,
                    // which would sleep on the display fd alone if readable bytes belonged
                    // to another queue (delete_id, popup, or EGL) and starve timerfds.
                    while (self.wayland.wl_display_prepare_read_queue)(
                        self.display,
                        self.event_queue,
                    ) != 0
                    {
                        (self.wayland.wl_display_dispatch_queue_pending)(
                            self.display,
                            self.event_queue,
                        );
                    }
                    (self.wayland.wl_display_read_events)(self.display);
                    (self.wayland.wl_display_dispatch_queue_pending)(
                        self.display,
                        self.event_queue,
                    );
                }

                // Treat `POLLERR`/`POLLHUP`/`POLLNVAL` on the display fd as a close
                // request so a dead compositor never spins `poll()` at 100% CPU.
                if pollfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] display connection lost (revents {:#x}) — closing window",
                        pollfds[0].revents,
                    );
                    // Dispatch a final close notification so the app sees the event,
                    // then force `close_requested = true` since the disconnect is non-vetoable.
                    self.snapshot_window_state_baseline("wayland.display_connection_lost");
                    self.common
                        .update_window_state(event::WindowStateSource::Os, |ws| {
                            ws.flags.close_requested = true;
                        });
                    let _ = self.process_window_events(0);
                    self.common
                        .update_window_state(event::WindowStateSource::Os, |ws| {
                            ws.flags.close_requested = true;
                        });
                    return Ok(());
                }

                // Check timerfd's - if any fired, invoke timer callbacks
                for (i, &timer_id) in timer_ids.iter().enumerate() {
                    let pollfd_idx = i + 1; // +1 because display fd is at index 0
                    if pollfd_idx < pollfds.len() && pollfds[pollfd_idx].revents & libc::POLLIN != 0
                    {
                        // Read from timerfd to acknowledge the timer
                        if let Some(&fd) = self.timer_fds.get(&timer_id) {
                            let mut expirations: u64 = 0;
                            libc::read(fd, &mut expirations as *mut u64 as *mut libc::c_void, 8);
                            any_timer_fired = true;
                        }
                    }
                }

                // Key repeat fired: replay the held key through the normal
                // key path (state 1 = pressed). One replay per wake is enough
                // (repeats coalesce under load instead of bursting).
                if self.key_repeat_fd >= 0
                    && key_repeat_idx < pollfds.len()
                    && pollfds[key_repeat_idx].revents & libc::POLLIN != 0
                {
                    let mut expirations: u64 = 0;
                    libc::read(
                        self.key_repeat_fd,
                        &mut expirations as *mut u64 as *mut libc::c_void,
                        8,
                    );
                    if let Some(keycode) = self.key_repeat_keycode {
                        self.handle_key(keycode, 1);
                    }
                }
                // Drain the theme-change wake eventfd; `check_timers_and_threads`
                // applies the updated color scheme.
                if theme_wake_fd >= 0
                    && theme_wake_idx < pollfds.len()
                    && pollfds[theme_wake_idx].revents & libc::POLLIN != 0
                {
                    super::system_style::drain_theme_wake();
                    theme_woke = true;
                }

                // Replay the repeating key for any seat whose timerfd fired.
                for (seat_id, idx) in &seat_repeat_idx {
                    if *idx >= pollfds.len() || pollfds[*idx].revents & libc::POLLIN == 0 {
                        continue;
                    }
                    let Some(kb) = self.seat_keyboards.get(seat_id) else {
                        continue;
                    };
                    let fd = kb.repeat_fd;
                    let keycode = kb.repeat_keycode;
                    let mut expirations: u64 = 0;
                    libc::read(fd, &mut expirations as *mut u64 as *mut libc::c_void, 8);
                    if let Some(keycode) = keycode {
                        self.handle_seat_key(*seat_id, keycode, WL_KEYBOARD_KEY_STATE_PRESSED);
                    }
                }
            }

            // Run expired timer and thread callbacks via `check_timers_and_threads`,
            // which raises `needs_redraw` if callbacks changed visual state.
            if any_timer_fired || has_threads || theme_woke {
                self.check_timers_and_threads();
            }
            // result == 0: timeout (shouldn't happen with -1)
            // result < 0: error or EINTR - ignore and continue
        }

        Ok(())
    }

    /// Export the root DOM's menu bar to GNOME Shell over DBus when native
    /// GNOME menus are active (no-op otherwise or when unchanged).
    fn update_gnome_menu(&self) {
        let manager = match self.gnome_menu.as_ref() {
            Some(m) => m,
            None => return,
        };

        let menu_opt: Option<azul_core::menu::Menu> =
            self.common.layout_window.as_ref().and_then(|lw| {
                lw.layout_results
                    .get(&azul_core::dom::DomId::ROOT_ID)
                    .and_then(|lr| {
                        lr.styled_dom
                            .node_data
                            .as_container()
                            .get(azul_core::dom::NodeId::ZERO)
                            .and_then(|n| n.get_menu_bar())
                            .map(|boxed_menu| boxed_menu.clone())
                    })
            });

        if let Some(menu) = menu_opt {
            if let Err(e) = manager.sync_menu(&menu) {
                super::gnome_menu::MenuTrace::new(self.resources.linux().gnome_menu_debug)
                    .log(&format!("Failed to sync GNOME menu: {}", e));
            }
        }
    }

    /// Drain and invoke queued GNOME DBus menu item callbacks with `CallbackInfo`.
    fn process_pending_menu_callbacks(&mut self) {
        use super::gnome_menu::drain_pending_menu_callbacks;

        let pending_callbacks = drain_pending_menu_callbacks();
        if pending_callbacks.is_empty() {
            return;
        }

        for pending in pending_callbacks {
            log_debug!(
                LogCategory::Callbacks,
                "[WaylandWindow] Processing menu callback for action: {}",
                pending.action_name
            );

            // Convert CoreMenuCallback to layout MenuCallback
            use azul_layout::callbacks::{Callback, MenuCallback};

            let layout_callback = Callback::from_core(pending.menu_callback.callback);
            let mut menu_callback = MenuCallback {
                callback: layout_callback,
                refany: pending.menu_callback.refany,
            };

            // Get layout window
            let borrows = self.common.layout_borrows();
            let layout_window = match borrows.layout_window {
                Some(lw) => lw,
                None => {
                    log_warn!(
                        LogCategory::Callbacks,
                        "[WaylandWindow] No layout window available for menu callback"
                    );
                    continue;
                }
            };

            use azul_core::window::RawWindowHandle;

            // Use Wayland handle for menu callbacks
            let raw_handle = RawWindowHandle::Wayland(azul_core::window::WaylandHandle {
                display: self.display as *mut _,
                surface: self.surface as *mut _,
            });

            let (changes, update) = layout_window.invoke_single_callback(
                &mut menu_callback.callback,
                &mut menu_callback.refany,
                &raw_handle,
                borrows.gl_context_ptr,
                borrows.system_style.clone(),
                &azul_layout::callbacks::ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );

            use crate::desktop::shell2::common::event::PlatformWindow;
            let mut event_result = azul_core::events::ProcessEventResult::DoNothing;
            for change in &changes {
                event_result = event_result.max(self.apply_user_change(change));
            }
            use azul_core::callbacks::Update;
            match update {
                Update::RefreshDom | Update::RefreshDomAllWindows => {
                    event_result = event_result.max(
                        azul_core::events::ProcessEventResult::ShouldRegenerateDomCurrentWindow,
                    );
                }
                Update::DoNothing => {}
            }

            // Handle the event result
            use azul_core::events::ProcessEventResult;
            match event_result {
                ProcessEventResult::ShouldIncrementalRelayout => {
                    // Re-run layout on the existing `StyledDom` and set relayout-only so
                    // `generate_frame_if_needed()` skips `regenerate_layout()` and sends the transaction.
                    let mut debug_messages = None;
                    if let Err(e) = self.incremental_relayout_dispatching(
                        crate::desktop::shell2::common::event::IncrementalRelayout::Restyle,
                        &mut debug_messages,
                    ) {
                        log_warn!(LogCategory::Layout, "Incremental relayout failed: {}", e);
                    }
                    self.common.request_relayout_only();
                    self.request_redraw();
                }
                ProcessEventResult::ShouldRegenerateDomCurrentWindow
                | ProcessEventResult::ShouldRegenerateDomAllWindows
                | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
                    self.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    self.request_redraw();
                }
                // ShouldUpdateDisplayListCurrentWindow: pending VirtualView updates are
                // queued in layout_window.pending_virtual_view_updates and will be processed
                // in the render path — no full layout regeneration needed.
                ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                | ProcessEventResult::ShouldReRenderCurrentWindow => {
                    self.request_redraw();
                }
                ProcessEventResult::DoNothing => {
                    // No action needed
                }
            }
        }
    }

    /// Handle keyboard key event with full XKB translation
    pub fn handle_key(&mut self, key: u32, state: u32) {
        use azul_core::window::OptionVirtualKeyCode;

        // Only process key press events (state == 1)
        let is_pressed = state == 1;

        // Save previous state before changes; clear `current_virtual_keycode` in
        // the snapshot on repeat so state-diff emits a fresh key press.
        let mut prev_snapshot = self.common.current_window_state().clone();
        if is_pressed {
            // We can't resolve the VK here yet (need XKB), but we can check
            // pressed_scancodes. The evdev keycode maps 1:1 with scan codes.
            let scan = key;
            let already_pressed = self
                .common
                .current_window_state()
                .keyboard_state
                .pressed_scancodes
                .as_ref()
                .iter()
                .any(|s| *s == scan);
            if already_pressed {
                prev_snapshot.keyboard_state.current_virtual_keycode =
                    azul_core::window::OptionVirtualKeyCode::None;
            }
        }
        self.set_previous_window_state(prev_snapshot);

        // Phase 2: OnFocus callback (delayed) - if we receive keyboard events, we must have focus
        // Wayland doesn't have explicit focus events like X11, so we detect focus from keyboard
        // activity
        if is_pressed && !self.common.current_window_state().window_focused {
            self.common
                .update_unsynced_state(|ws| ws.window_focused = true);
            self.common.note_focus_gained();
            self.note_front_window();
            self.dynamic_selector_context.window_focused = true;
            self.sync_ime_position_to_os();
        }

        // XKB uses keycode = evdev_keycode + 8
        let xkb_keycode = key + 8;

        // Get XKB state
        let xkb_state = self.keyboard_state.state;
        if xkb_state.is_null() {
            // XKB not initialized yet - V2 input system will handle text input
            self.common.keyboard_state_mut().current_virtual_keycode = OptionVirtualKeyCode::None;
            // Unmapped key: no virtual key translation, no event emitted.
            {
                use crate::desktop::shell2::common::event::PlatformWindow as _;
                self.discard_input_delta("wayland.handle_key.xkb_null");
            }
            return;
        }

        // Get keysym (symbolic key identifier)
        let keysym = unsafe { (self.xkb.xkb_state_key_get_one_sym)(xkb_state, xkb_keycode) };

        // A composited `<webview>` page with the keyboard focus takes the
        // key as a keysym (no input method or key repeat inside the page
        // yet), and the window's own key handling does not see it.
        if PlatformWindow::route_webview_key(self, keysym, xkb_keycode, is_pressed) {
            self.discard_input_delta("wayland.handle_key.webview");
            return;
        }

        // Translate keysym via the shared XKB table (`events::keysym_to_virtual_keycode`),
        // leaving unmapped keysyms as `None` (printable text still comes from `xkb_state_key_get_utf8`).
        let virtual_keycode: Option<azul_core::window::VirtualKeyCode> =
            events::keysym_to_virtual_keycode(keysym);

        // Arm client-side key repeat on press of a keymap-repeatable key and disarm
        // when that key is released (modifiers, Compose, and dead keys do not repeat).
        {
            // The shared `Xkb` binding (one dlopen path per library — the
            // codebase convention) resolves the symbol; the fallback below
            // only covers a still-missing keymap.
            let repeats = match (
                Some(self.xkb.xkb_keymap_key_repeats),
                self.keyboard_state.keymap.is_null(),
            ) {
                (Some(key_repeats), false) => unsafe {
                    key_repeats(self.keyboard_state.keymap, xkb_keycode) != 0
                },
                // Fallback without a keymap: repeat everything except known modifier keys.
                _ => {
                    use azul_core::window::VirtualKeyCode as VK;
                    !matches!(
                        virtual_keycode,
                        Some(
                            VK::LShift
                                | VK::RShift
                                | VK::LControl
                                | VK::RControl
                                | VK::LAlt
                                | VK::RAlt
                                | VK::LWin
                                | VK::RWin
                                | VK::Capital
                                | VK::Numlock
                                | VK::Scroll
                        )
                    )
                }
            };
            if is_pressed && repeats {
                self.arm_key_repeat(key);
            } else if !is_pressed && self.key_repeat_keycode == Some(key) {
                self.disarm_key_repeat();
            }
        }

        // Focus-taking popups (with `xdg_popup` grab) consume keys directly via
        // the parent's XKB state; non-focus popups (e.g., combobox lists) stay on
        // the parent pipeline and forward navigation keys via `parent_key_route`.
        let popup_holds_keyboard = self.topmost_popup().is_some_and(|p| {
            crate::desktop::shell2::common::transient::popup_takes_focus(
                p.common.current_window_state(),
            )
        });
        if popup_holds_keyboard {
            let text = if is_pressed {
                let mut buffer: [core::ffi::c_char; 32] = [0; 32];
                let len = unsafe {
                    (self.xkb.xkb_state_key_get_utf8)(
                        xkb_state,
                        xkb_keycode,
                        buffer.as_mut_ptr(),
                        buffer.len(),
                    )
                };
                if len > 0 && len < buffer.len() as i32 {
                    let raw = unsafe {
                        std::slice::from_raw_parts(buffer.as_ptr() as *const u8, len as usize)
                    };
                    std::str::from_utf8(raw)
                        .ok()
                        .filter(|t| !t.chars().all(char::is_control))
                        .map(str::to_string)
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(popup) = self.topmost_popup_mut() {
                popup.key_event(key, virtual_keycode, is_pressed, text.as_deref());
            }
            // The popup may have asked to close (Escape): service it now.
            self.drive_active_popup();
            // Popup consumed the key.
            {
                use crate::desktop::shell2::common::event::PlatformWindow as _;
                self.discard_input_delta("wayland.handle_key.popup_route");
            }
            return;
        }

        // Update `current_virtual_keycode`, `pressed_virtual_keycodes`, and `pressed_scancodes`:
        // clear `current_virtual_keycode` on release, leave unmapped keysyms unset, and remove
        // the press-time code from `pressed_key_vks` (modifier changes can alter the release keysym).
        apply_key_state_change(
            self.common.keyboard_state_mut(),
            &mut self.pressed_key_vks,
            key,
            virtual_keycode,
            is_pressed,
        );

        // Process Compose/dead-key sequences before `xkb_state_key_get_utf8`,
        // which otherwise returns the dead key's raw accent character.
        let compose = if is_pressed {
            match self.keyboard_state.compose.as_mut() {
                Some(sequencer) => sequencer.feed(keysym),
                None => ComposeAction::Pass,
            }
        } else {
            ComposeAction::Pass
        };
        match compose {
            ComposeAction::Commit(text) => {
                if let Some(ref mut layout_window) = self.common.layout_window {
                    layout_window.record_text_input(&text);
                }
                let result = self.process_window_events(0);
                self.handle_process_event_result(result);
                return;
            }
            ComposeAction::Composing | ComposeAction::Cancelled => {
                // Key belongs to an in-progress Compose sequence: emit no text, still run keydown.
                let result = self.process_window_events(0);
                self.handle_process_event_result(result);
                return;
            }
            ComposeAction::Pass => {}
        }

        // Get UTF-8 character (if printable)
        if is_pressed {
            let mut buffer: [core::ffi::c_char; 32] = [0; 32];
            let len = unsafe {
                (self.xkb.xkb_state_key_get_utf8)(
                    xkb_state,
                    xkb_keycode,
                    buffer.as_mut_ptr(),
                    buffer.len(),
                )
            };

            if len > 0 && len < buffer.len() as i32 {
                let raw_bytes = unsafe {
                    std::slice::from_raw_parts(buffer.as_ptr() as *const u8, len as usize)
                };

                // Use safe UTF-8 validation — XKB should always produce valid UTF-8,
                // but a corrupt keymap could cause UB with unchecked conversion.
                if let Ok(utf8_str) = std::str::from_utf8(raw_bytes) {
                    // Skip control characters (Backspace, Tab, Enter, Escape, Delete);
                    // edit commands run via `VirtualKeyCode` below, so only printable text belongs here.
                    let is_control_only = utf8_str.chars().all(|c| c.is_control());
                    if !utf8_str.is_empty() && !is_control_only {
                        if let Some(ref mut layout_window) = self.common.layout_window {
                            layout_window.record_text_input(utf8_str);
                        }
                    }
                }
            }
        }

        // Dispatch through the shared state-diffing event handler.
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    fn handle_process_event_result(&mut self, result: ProcessEventResult) {
        match result {
            ProcessEventResult::ShouldIncrementalRelayout => {
                // Re-run layout on the existing `StyledDom`, then let `generate_frame_if_needed()`
                // take the relayout-only path to rebuild hit-testing and submit the transaction.
                let mut debug_messages = None;
                if let Err(e) = self.incremental_relayout_dispatching(
                    crate::desktop::shell2::common::event::IncrementalRelayout::Restyle,
                    &mut debug_messages,
                ) {
                    log_warn!(LogCategory::Layout, "Incremental relayout failed: {}", e);
                }
                self.common.request_relayout_only();
                self.request_redraw();
            }
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
            | ProcessEventResult::ShouldRegenerateDomAllWindows
            | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
                // Layout/content changed: request full regeneration in `generate_frame_if_needed()`
                // (for `ShouldRegenerateDomAllWindows`, mark every registered window).
                if result == ProcessEventResult::ShouldRegenerateDomAllWindows {
                    for wid in super::registry::get_all_window_ids() {
                        if wid == self.surface as u64 {
                            continue;
                        }
                        if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                            if let super::LinuxWindow::Wayland(w) = unsafe { &mut *wptr } {
                                w.common.request_regeneration(
                                    azul_core::callbacks::RelayoutReason::RefreshDom,
                                );
                                w.request_redraw();
                            }
                        }
                    }
                }
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                self.request_redraw();
            }
            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            | ProcessEventResult::ShouldReRenderCurrentWindow => {
                self.request_redraw();
            }
            ProcessEventResult::DoNothing => {}
        }

        self.sync_ime_after_input();
    }

    /// Sync IME focus and caret rectangle after an input pass.
    ///
    /// Runs after input/incremental relayout (not only on DOM regeneration) so
    /// `zwp_text_input_v3.enable()` and caret updates stay current while typing.
    fn sync_ime_after_input(&mut self) {
        let editing = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.text_edit_manager.has_active_editing())
            .unwrap_or(false);
        if !editing && !self.text_input_enabled {
            return;
        }

        let was_enabled = self.text_input_enabled;
        let old_position = self.common.current_window_state().ime_position;

        self.update_ime_position_from_cursor();
        self.sync_text_input_v3_focus_state();

        if self.text_input_enabled
            && (!was_enabled || self.common.current_window_state().ime_position != old_position)
        {
            self.sync_ime_position_to_os();
        }
    }

    /// Record the contact ellipse (`wl_touch.shape`) for an active touch point.
    /// Arrives between `down`/`motion` and `frame`; unknown contact IDs are ignored.
    pub fn handle_touch_shape(&mut self, id: i32, major: f32, minor: f32) {
        use azul_core::window::TouchPointVec;
        let ts = self.common.touch_state_mut();
        let mut pts: Vec<azul_core::window::TouchPoint> =
            ts.touch_points.clone().into_library_owned_vec();
        if let Some(p) = pts.iter_mut().find(|p| p.id == id as u64) {
            p.major = major;
            p.minor = minor;
            // A contact with a measurable ellipse is a finger: a stylus
            // reports through the tablet protocol, not wl_touch, and a
            // compositor that classifies a palm sends no shape for it.
            if p.tool_type == azul_core::window::TouchToolType::Unknown {
                p.tool_type = azul_core::window::TouchToolType::Finger;
            }
        }
        ts.touch_points = TouchPointVec::from_vec(pts);
    }

    /// Record the contact ellipse orientation (`wl_touch.orientation`).
    /// Converts Wayland degrees clockwise from +Y to radians from +X.
    pub fn handle_touch_orientation(&mut self, id: i32, degrees_from_y: f32) {
        use azul_core::window::TouchPointVec;
        let radians_from_x = (degrees_from_y - 90.0).to_radians();
        let ts = self.common.touch_state_mut();
        let mut pts: Vec<azul_core::window::TouchPoint> =
            ts.touch_points.clone().into_library_owned_vec();
        if let Some(p) = pts.iter_mut().find(|p| p.id == id as u64) {
            p.orientation_rad = radians_from_x;
        }
        ts.touch_points = TouchPointVec::from_vec(pts);
    }

    pub fn handle_touch_point(&mut self, id: i32, x: f64, y: f64) {
        self.handle_touch_point_for_seat(azul_core::window::PRIMARY_POINTER_SEAT, id, x, y);
    }

    /// Handle a touch down or motion on `seat_id`'s touchscreen, keying points
    /// and gesture sessions by `(seat_id, id)` so seats do not collide.
    pub fn handle_touch_point_for_seat(&mut self, seat_id: u64, id: i32, x: f64, y: f64) {
        use azul_core::window::{touch_point_key, TouchPoint, TouchPointVec};
        let pos = LogicalPosition::new(x as f32, y as f32);
        self.snapshot_window_state_baseline("wayland.handle_touch_point");
        let ts = self.common.touch_state_mut();
        let mut pts: Vec<TouchPoint> = ts.touch_points.clone().into_library_owned_vec();
        let mine = |p: &TouchPoint| p.seat_id == seat_id && p.id == id as u64;
        let is_new = !pts.iter().any(|p| mine(p));
        if let Some(p) = pts.iter_mut().find(|p| mine(p)) {
            p.position = pos;
        } else {
            pts.push(TouchPoint {
                id: id as u64,
                seat_id,
                position: pos,
                force: 1.0,
                major: 0.0,
                minor: 0.0,
                orientation_rad: 0.0,
                tool_type: azul_core::window::TouchToolType::Unknown,
            });
        }
        ts.touch_points = TouchPointVec::from_vec(pts);
        ts.num_touches = ts.touch_points.len();
        {
            let now = azul_core::task::Instant::from(std::time::Instant::now());
            let window_position = self.common.current_window_state().position;
            let key = touch_point_key(seat_id, id as u64);
            if let Some(lw) = self.common.layout_window.as_mut() {
                if is_new {
                    lw.gesture_drag_manager
                        .touch_down(key, pos, now, window_position, pos);
                } else {
                    lw.gesture_drag_manager.touch_move(key, pos, now, pos);
                }
            }
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    pub fn handle_touch_up(&mut self, id: i32) {
        self.handle_touch_up_for_seat(azul_core::window::PRIMARY_POINTER_SEAT, id);
    }

    pub fn handle_touch_up_for_seat(&mut self, seat_id: u64, id: i32) {
        use azul_core::window::{touch_point_key, TouchPoint, TouchPointVec};
        self.snapshot_window_state_baseline("wayland.handle_touch_up");
        let ts = self.common.touch_state_mut();
        let mut pts: Vec<TouchPoint> = ts.touch_points.clone().into_library_owned_vec();
        let mine = |p: &TouchPoint| p.seat_id == seat_id && p.id == id as u64;
        let last_pos = pts.iter().find(|p| mine(p)).map(|p| p.position);
        pts.retain(|p| !mine(p));
        ts.touch_points = TouchPointVec::from_vec(pts);
        ts.num_touches = ts.touch_points.len();
        if let Some(pos) = last_pos {
            let now = azul_core::task::Instant::from(std::time::Instant::now());
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.gesture_drag_manager.touch_up(
                    touch_point_key(seat_id, id as u64),
                    pos,
                    now,
                    pos,
                );
            }
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    pub fn handle_touch_cancel(&mut self) {
        self.handle_touch_cancel_for_seat(azul_core::window::PRIMARY_POINTER_SEAT);
    }

    /// `wl_touch.cancel` on one seat, or that seat's touchscreen going away:
    /// only ITS contacts are dropped and ITS gesture sessions ended - the
    /// other seats' fingers stay down.
    pub fn handle_touch_cancel_for_seat(&mut self, seat_id: u64) {
        use azul_core::window::{touch_point_key, TouchPoint, TouchPointVec};
        self.snapshot_window_state_baseline("wayland.handle_touch_cancel");
        let ts = self.common.touch_state_mut();
        let mut pts: Vec<TouchPoint> = ts.touch_points.clone().into_library_owned_vec();
        let gone: Vec<TouchPoint> = pts
            .iter()
            .copied()
            .filter(|p| p.seat_id == seat_id)
            .collect();
        pts.retain(|p| p.seat_id != seat_id);
        ts.touch_points = TouchPointVec::from_vec(pts);
        ts.num_touches = ts.touch_points.len();
        if let Some(lw) = self.common.layout_window.as_mut() {
            let now = azul_core::task::Instant::from(std::time::Instant::now());
            for p in gone {
                lw.gesture_drag_manager.touch_up(
                    touch_point_key(seat_id, p.id),
                    p.position,
                    now.clone(),
                    p.position,
                );
            }
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    /// Return the combined `(vendor_id << 32) | product_id` for `tablet`,
    /// or `0` if the proxy is unknown or undescribed.
    pub(super) fn tablet_composite_id(&self, tablet: *mut defines::zwp_tablet_v2) -> u64 {
        self.tablets
            .get(&(tablet as usize))
            .map_or(0, |t| ((t.vendor_id as u64) << 32) | t.product_id as u64)
    }

    /// A pen frame's tablet identity: the tablet the tool came into
    /// proximity over, else the last-announced tablet's.
    fn pen_device_id(&self, p: &events::TabletPenPending) -> u64 {
        if p.device_id != 0 {
            p.device_id
        } else {
            ((self.tablet_info.vendor_id as u64) << 32) | self.tablet_info.product_id as u64
        }
    }

    pub(super) fn sync_tablet_devices(&mut self) {
        use azul_layout::managers::gesture as gest;
        let mut devices = Vec::new();
        let composite_id =
            ((self.tablet_info.vendor_id as u64) << 32) | self.tablet_info.product_id as u64;
        for (tool, stat) in &self.tablet_tools {
            // Use the tool's associated tablet when known; fall back to the last-announced tablet.
            let info = self
                .tablet_tool_tablets
                .get(tool)
                .and_then(|tablet| self.tablets.get(tablet))
                .unwrap_or(&self.tablet_info);
            let tool_composite = ((info.vendor_id as u64) << 32) | info.product_id as u64;
            devices.push(gest::TabletDeviceInfo {
                name: info.name.clone().into(),
                vendor_name: gest::tablet_usb_vendor_name(info.vendor_id).into(),
                vendor_id: info.vendor_id,
                product_id: info.product_id,
                kind: if stat.is_eraser {
                    gest::TabletToolKind::Eraser
                } else {
                    gest::TabletToolKind::Stylus
                },
                // Matches what the pen bridge reports as PenState.device_id.
                device_id: tool_composite,
                capabilities: stat.capabilities,
                // zwp_tablet_tool_v2.pressure is always 0..=65535 on the wire.
                pressure_max: if stat.capabilities & gest::TABLET_CAP_PRESSURE != 0 {
                    65535.0
                } else {
                    0.0
                },
                // Wayland reports no physical size; 0 = unknown, not a guess.
                physical_width_mm: 0.0,
                physical_height_mm: 0.0,
                num_buttons: 0,
                path: info.path.clone().into(),
            });
        }
        if let Some(pad) = self.tablet_pad_static {
            devices.push(gest::TabletDeviceInfo {
                name: self.tablet_info.name.clone().into(),
                vendor_name: gest::tablet_usb_vendor_name(self.tablet_info.vendor_id).into(),
                vendor_id: self.tablet_info.vendor_id,
                product_id: self.tablet_info.product_id,
                kind: gest::TabletToolKind::Pad,
                device_id: composite_id,
                capabilities: if pad.has_ring || pad.has_strip {
                    gest::TABLET_CAP_TOUCHRING
                } else {
                    0
                },
                pressure_max: 0.0,
                physical_width_mm: 0.0,
                physical_height_mm: 0.0,
                num_buttons: pad.buttons,
                path: self.tablet_info.path.clone().into(),
            });
        }
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.gesture_drag_manager.set_tablet_devices(devices);
        }
    }

    pub fn handle_tablet_pad_frame(&mut self) {
        let pad = self.tablet_pad;
        let device_id =
            ((self.tablet_info.vendor_id as u64) << 32) | self.tablet_info.product_id as u64;
        self.snapshot_window_state_baseline("wayland.handle_tablet_pad_frame");
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.gesture_drag_manager.update_pad_state(
                azul_layout::managers::gesture::TabletPadState {
                    express_keys: pad.express_keys,
                    touch_ring: pad.touch_ring,
                    touch_ring_active: pad.touch_ring_active,
                    device_id,
                    // The strip and the mode are separate controls, not the
                    // ring under another name — an Intuos Pro body has both.
                    strip: pad.strip,
                    strip_active: pad.strip_active,
                    dial_delta: pad.dial_delta,
                    mode: pad.mode,
                    mode_count: pad.mode_count,
                },
            );
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);

        // Publish the dial alongside the pad. It rides the pad frame because
        // that is the frame the protocol delivers it in — a dial belongs to a
        // pad group, not to a device of its own.
        if let Some(lw) = self.common.layout_window.as_mut() {
            if self.tablet_pad.dial_delta != 0.0 {
                lw.gesture_drag_manager.update_dial_state(
                    azul_layout::managers::gesture::DialState {
                        device_id,
                        delta_rad: self.tablet_pad.dial_delta,
                        // A tablet-pad dial is smooth: the protocol reports
                        // rotation, never clicks.
                        detent_count: 0.0,
                        pressed: false,
                        // Never on-screen — that is a Surface Studio property.
                        contact_position: azul_core::geom::OptionLogicalPosition::None,
                    },
                );
            }
        }
    }

    /// Return the seat id that owns `tool`, defaulting to the primary seat if unrecorded.
    pub(super) fn seat_of_tablet_tool(&self, tool: *mut defines::zwp_tablet_tool_v2) -> u64 {
        self.tablet_tool_seats
            .get(&(tool as usize))
            .copied()
            .unwrap_or(azul_core::window::PRIMARY_POINTER_SEAT)
    }

    /// The pending pen state a tool's events accumulate into: the primary's
    /// `tablet_pen`, or the tool's seat's own.
    pub(super) fn pen_pending_mut(
        &mut self,
        tool: *mut defines::zwp_tablet_tool_v2,
    ) -> &mut events::TabletPenPending {
        let seat_id = self.seat_of_tablet_tool(tool);
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            &mut self.tablet_pen
        } else {
            self.seat_tablet_pens.entry(seat_id).or_default()
        }
    }

    /// `zwp_tablet_tool_v2.frame` for whichever seat the tool belongs to.
    pub(super) fn handle_tablet_frame_for_tool(&mut self, tool: *mut defines::zwp_tablet_tool_v2) {
        let seat_id = self.seat_of_tablet_tool(tool);
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            self.handle_tablet_frame();
        } else {
            self.handle_tablet_frame_for_seat(seat_id);
        }
    }

    /// Process a tablet tool `frame` for a non-primary seat, updating its
    /// pen/pointer state, hit-testing, gesture sessions, context menu, and primary selection.
    pub fn handle_tablet_frame_for_seat(&mut self, seat_id: u64) {
        let Some(p) = self.seat_tablet_pens.get(&seat_id).copied() else {
            return;
        };
        self.snapshot_window_state_baseline("wayland.handle_tablet_frame.seat");

        if !p.in_proximity {
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.gesture_drag_manager.clear_pen_state_for(seat_id);
            }
            let ms = self.common.pointer_seat_mut(seat_id);
            ms.left_down = false;
            ms.right_down = false;
            let result = self.process_window_events(0);
            self.handle_process_event_result(result);
            return;
        }

        let device_id = self.pen_device_id(&p);
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.gesture_drag_manager.update_pen_state_full_for(
                seat_id,
                p.position,
                p.pressure,
                (p.tilt_x, p.tilt_y),
                p.in_contact,
                p.is_eraser,
                p.barrel_button,
                device_id,
                p.tangential,
                p.rotation,
                p.tool_id as u32,
            );
            lw.gesture_drag_manager
                .set_pen_hover_distance_for(seat_id, p.distance);
            lw.gesture_drag_manager.set_pen_tool_kind_for(
                seat_id,
                if p.is_eraser {
                    azul_layout::managers::gesture::TabletToolKind::Eraser
                } else {
                    azul_layout::managers::gesture::TabletToolKind::Stylus
                },
            );
        }

        // Snapshot prior button state so a barrel press edges into a seat-hovered right click.
        let (was_left, was_right) = self
            .common
            .current_window_state()
            .pointer_seat(seat_id)
            .map_or((false, false), |s| (s.left_down, s.right_down));
        {
            let ms = self.common.pointer_seat_mut(seat_id);
            ms.pointer_source = if p.is_eraser {
                azul_core::events::PointerSource::Eraser
            } else {
                azul_core::events::PointerSource::Pen
            };
            ms.cursor_position = CursorPosition::InWindow(p.position);
            ms.left_down = p.in_contact;
            ms.right_down = p.barrel_button;
        }
        {
            use crate::desktop::shell2::common::event::PlatformWindow;
            self.update_seat_hit_test_at(seat_id, p.position);
        }

        // Open any context menu on the seat's hovered node on barrel press.
        if p.barrel_button && !was_right && self.try_show_context_menu_for(seat_id, p.position) {
            self.request_redraw();
        }

        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        // Claim this seat's primary selection when pen-up ends a selection gesture.
        if was_left && !p.in_contact {
            self.publish_seat_primary_selection(seat_id);
        }
    }

    pub fn handle_tablet_frame(&mut self) {
        let p = self.tablet_pen;
        self.snapshot_window_state_baseline("wayland.handle_tablet_frame");

        if !p.in_proximity {
            // On `proximity_out`, clear pen state (triggering `PenLeave`) and release
            // synthesized buttons so no button stays latched.
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.gesture_drag_manager.clear_pen_state();
            }
            let ms = self.common.mouse_state_mut();
            ms.left_down = false;
            ms.right_down = false;
            let result = self.process_window_events(0);
            self.handle_process_event_result(result);
            return;
        }

        let (was_left, was_right) = {
            let ms = &self.common.current_window_state().mouse_state;
            (ms.left_down, ms.right_down)
        };
        let now_left = p.in_contact;
        let now_right = p.barrel_button;
        let device_id = self.pen_device_id(&p);

        // 1) Full-fidelity pen state for CallbackInfo::get_pen_state().
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.gesture_drag_manager.update_pen_state_full(
                p.position,
                p.pressure,
                (p.tilt_x, p.tilt_y),
                p.in_contact,
                p.is_eraser,
                p.barrel_button,
                // Identify the device by the proximity tablet's USB vid/pid and pass
                // the truncated 32-bit tool hardware serial in `tool_id`.
                device_id,
                p.tangential,
                p.rotation,
                p.tool_id as u32,
            );
            // Distance and tool kind arrive on their own tablet-tool events,
            // between motion frames, so they are applied after the sample
            // rather than passed into it — see set_pen_hover_distance.
            lw.gesture_drag_manager.set_pen_hover_distance(p.distance);
            lw.gesture_drag_manager.set_pen_tool_kind(if p.is_eraser {
                azul_layout::managers::gesture::TabletToolKind::Eraser
            } else {
                azul_layout::managers::gesture::TabletToolKind::Stylus
            });
        }

        // 2) Pointer bridge: tag `PointerSource` as stylus/eraser before synthesizing pointer events.
        self.common.mouse_state_mut().pointer_source = if p.is_eraser {
            azul_core::events::PointerSource::Eraser
        } else {
            azul_core::events::PointerSource::Pen
        };
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(p.position);
        self.common.mouse_state_mut().left_down = now_left;
        self.common.mouse_state_mut().right_down = now_right;
        self.update_hit_test(p.position);

        let button_state = if now_left {
            BUTTON_STATE_LEFT
        } else {
            BUTTON_STATE_NONE
        } | if now_right {
            BUTTON_STATE_RIGHT
        } else {
            BUTTON_STATE_NONE
        };
        let any_down_edge = (!was_left && now_left) || (!was_right && now_right);
        let any_up_edge = (was_left && !now_left) || (was_right && !now_right);
        self.record_input_sample(p.position, button_state, any_down_edge, any_up_edge, None);

        // Barrel press over a node with a context menu behaves like a right
        // click (parity with handle_pointer_button).
        if now_right && !was_right && self.try_show_context_menu(p.position) {
            self.request_redraw();
        }

        let result = self.process_window_events(0);
        // Claim primary selection on pen-up, matching left-button release.
        if was_left && !now_left {
            self.publish_primary_selection();
        }
        self.handle_process_event_result(result);
    }

    pub fn handle_pointer_motion(&mut self, x: f64, y: f64) {
        let logical_pos = LogicalPosition::new(x as f32, y as f32);
        // Surface-local position of every real motion event: the one place a
        // trace can be lined up against injected input and screen-space tools.
        log_trace!(
            LogCategory::Input,
            "[Wayland] pointer motion ({:.1},{:.1}) left_down={}",
            x,
            y,
            self.common.current_window_state().mouse_state.left_down
        );

        // While the pointer is over an open menu popup, forward motion to the
        // popup (just tracks the popup-relative cursor for a later click/Return)
        // and don't touch the parent's hover/hit-test state.
        if self.pointer_over_popup && self.active_popup.is_some() {
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_motion(logical_pos);
            }
            return;
        }

        // Save previous state before making changes.
        self.snapshot_window_state_baseline("wayland.handle_pointer_motion");

        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);

        // Route active scrollbar thumb drags first and consume the motion event.
        if let Some(result) = PlatformWindow::route_pointer_move(
            self,
            logical_pos,
            "wayland.pointer_motion.scrollbar_drag",
        ) {
            // Dispatch scrollbar drag results through the standard event handler.
            self.handle_process_event_result(result);
            return;
        }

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
        self.record_input_sample(logical_pos, button_state, false, false, None);

        // Update hit test for hover effects
        self.update_hit_test(logical_pos);

        // A composited `<webview>` page under the pointer (or holding it
        // since a press) follows it.
        let _ = PlatformWindow::route_webview_pointer(self, logical_pos, WebViewPointer::Move);

        // Update cursor from CSS cursor properties before callbacks so callbacks can override it.
        if let Some(layout_window) = self.common.layout_window.as_ref() {
            if let Some(hit_test) = layout_window
                .hover_manager
                .get_current(&azul_layout::managers::hover::InputPointId::Mouse)
            {
                let cursor_test = layout_window.compute_cursor_type_hit_test(hit_test);
                // Update the window state cursor type
                self.common.mouse_state_mut().mouse_cursor_type =
                    Some(cursor_test.cursor_icon).into();
                // Set the actual OS cursor
                self.set_cursor(cursor_test.cursor_icon);
            }
        }

        // V2: Process events through state-diffing system
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    /// Handle pointer button event
    pub fn handle_pointer_button(&mut self, serial: u32, button: u32, state: u32) {
        self.pointer_state.serial = serial;
        if state == 1 {
            self.pointer_state.press_serial = serial;
        }
        self.last_input_serial = serial; // Valid serial for set_selection

        // Route clicks to the active menu popup when hovered (delivered via `xdg_popup` grab);
        // left-press activates an item and dismisses the menu.
        if self.pointer_over_popup && self.active_popup.is_some() {
            crate::plog_info!(
                "[wayland-popup] pointer button (btn={:#x} state={}) -> routing to popup",
                button,
                state
            );
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_button(button, state);
            }
            return;
        }

        let mouse_button = match button {
            0x110 => MouseButton::Left,   // BTN_LEFT
            0x111 => MouseButton::Right,  // BTN_RIGHT
            0x112 => MouseButton::Middle, // BTN_MIDDLE
            _ => return,
        };

        let is_down = state == 1;
        let position = match self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
        {
            CursorPosition::InWindow(pos) => pos,
            _ => LogicalPosition::zero(),
        };
        log_trace!(
            LogCategory::Input,
            "[Wayland] pointer button {:#x} {} at ({:.1},{:.1})",
            button,
            if is_down { "down" } else { "up" },
            position.x,
            position.y
        );

        // Save previous state before making changes.
        self.snapshot_window_state_baseline("wayland.handle_pointer_button");

        // CSD resize edges: hand border-band presses on frameless windows to
        // `xdg_toplevel.resize` using xdg-shell edge codes.
        if is_down && button == 0x110
        // BTN_LEFT
        {
            use crate::desktop::shell2::common::event::{
                csd_resize_edge_for_press, CsdResizeEdge, CSD_RESIZE_BAND_PX,
            };
            let ws = self.common.current_window_state();
            let size = ws.size.dimensions;
            let (decorations, frame) = (ws.flags.decorations, ws.flags.frame);
            // Skip maximized/fullscreen windows so titlebar drag/double-click still work;
            // CSD/frameless windows rely on client-side resize handles because the compositor draws no frame.
            let frameless = {
                use azul_core::window::WindowDecorations as D;
                matches!(decorations, D::None | D::NoTitle | D::NoControls)
            };
            if let Some(edge) =
                csd_resize_edge_for_press(position, frameless, size, frame, CSD_RESIZE_BAND_PX)
            {
                let edges: u32 = match edge {
                    CsdResizeEdge::Top => 1,
                    CsdResizeEdge::Bottom => 2,
                    CsdResizeEdge::Left => 4,
                    CsdResizeEdge::TopLeft => 5,
                    CsdResizeEdge::BottomLeft => 6,
                    CsdResizeEdge::Right => 8,
                    CsdResizeEdge::TopRight => 9,
                    CsdResizeEdge::BottomRight => 10,
                };
                if !self.xdg_toplevel.is_null() && !self.seat.is_null() && serial != 0 {
                    unsafe {
                        (self.wayland.xdg_toplevel_resize)(
                            self.xdg_toplevel,
                            self.seat,
                            serial,
                            edges,
                        );
                    }
                    return;
                }
            }
        }

        // Route press to scrollbars first; if consumed, the button remains down
        // for the thumb drag and the press event is swallowed.
        if is_down {
            if let Some(result) = PlatformWindow::route_pointer_press(
                self,
                position,
                mouse_button,
                "wayland.handle_pointer_button.scrollbar_click",
            ) {
                // Route like every other pointer path (see handle_pointer_motion): a
                // scroll callback can restyle / rebuild the DOM. DoNothing stays a
                // no-op; the other variants still request_redraw.
                self.handle_process_event_result(result);
                if scrollbar_stops_the_button_event(is_down, true) {
                    return;
                }
            }

            // Check for right-click context menu using the live hover manager.
            if mouse_button == MouseButton::Right {
                // Hit-test the press position directly in case no motion preceded the click.
                self.update_hit_test(position);
                if self.try_show_context_menu(position) {
                    // Context menu was shown, consume the event
                    self.request_redraw();
                    return;
                }
            }
        } else if PlatformWindow::end_scrollbar_drag(
            self,
            position,
            mouse_button,
            "wayland.handle_pointer_button.scrollbar_release",
        )
        .is_some()
        {
            // Release a held scrollbar thumb and check whether the shared rule consumes the release.
            self.request_redraw();
            if scrollbar_stops_the_button_event(is_down, true) {
                return;
            }
        }

        // Update only the button that changed so pressing a second button does not
        // synthesize a release for an already-held button.
        set_mouse_button_down(self.common.mouse_state_mut(), mouse_button, is_down);
        self.pointer_state.button_down = if is_down { Some(mouse_button) } else { None };

        // A composited `<webview>` page under the pointer (the last motion's
        // hit test) gets the button too.
        let _ = PlatformWindow::route_webview_pointer(
            self,
            position,
            WebViewPointer::Button {
                button: mouse_button,
                pressed: is_down,
            },
        );

        // Record input sample for gesture detection
        let button_state = match mouse_button {
            MouseButton::Left => BUTTON_STATE_LEFT,
            MouseButton::Right => BUTTON_STATE_RIGHT,
            MouseButton::Middle => BUTTON_STATE_MIDDLE,
            _ => BUTTON_STATE_NONE,
        };
        self.record_input_sample(position, button_state, is_down, !is_down, None);

        // Record middle-click primary-selection paste before the event pass so it
        // applies at the caret positioned by the press.
        if primary_paste_wanted(
            mouse_button,
            is_down,
            self.common
                .layout_window
                .as_ref()
                .is_some_and(|lw| lw.text_edit_manager.has_active_editing()),
        ) {
            // Read primary selection from this window's own connection/seat.
            if let Some(text) = clipboard::get_primary_content(self) {
                if !text.is_empty() {
                    if let Some(ref mut layout_window) = self.common.layout_window {
                        layout_window.record_text_input(&text);
                    }
                }
            }
        }

        // V2: Process events through state-diffing system
        let result = self.process_window_events(0);

        // Claim primary selection after the event pass finalizes a left-drag text selection.
        if !is_down && mouse_button == MouseButton::Left {
            self.publish_primary_selection();
        }

        self.handle_process_event_result(result);
    }

    /// Claim a non-primary seat's Wayland primary selection for its active text selection,
    /// using that seat's own selection state, serial, and primary-selection device.
    fn publish_seat_primary_selection(&mut self, seat_id: u64) {
        let Some(text) = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.seat_selected_text(seat_id))
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let Some(&device) = self.seat_primary_selection_devices.get(&seat_id) else {
            return;
        };
        let serial = self.seat_serials.get(&seat_id).copied().unwrap_or(0);
        if self.primary_selection_manager.is_null() || device.is_null() || serial == 0 {
            return;
        }
        self.drop_seat_primary_source(seat_id);
        unsafe {
            type CreateSrcCtor = unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *const defines::wl_interface,
                *mut std::ffi::c_void,
            ) -> *mut defines::wl_proxy;
            let ctor: CreateSrcCtor =
                std::mem::transmute(self.wayland.wl_proxy_marshal_constructor);
            let src = ctor(
                self.primary_selection_manager as *mut defines::wl_proxy,
                0,
                defines::get_primary_selection_source_v1_interface(),
                std::ptr::null_mut(),
            );
            if src.is_null() {
                return;
            }
            let offer: unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *const std::os::raw::c_char,
            ) = std::mem::transmute(self.wayland.wl_proxy_marshal);
            for mime in ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"] {
                let Ok(c) = std::ffi::CString::new(mime) else {
                    continue;
                };
                offer(src, 0, c.as_ptr());
            }
            (self.wayland.wl_proxy_add_listener)(
                src,
                &events::SEAT_PRIMARY_SELECTION_SOURCE_LISTENER as *const _ as *const _,
                self as *mut Self as *mut _,
            );
            let set_selection: unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *mut defines::wl_proxy,
                u32,
            ) = std::mem::transmute(self.wayland.wl_proxy_marshal);
            set_selection(device as *mut defines::wl_proxy, 0, src, serial);
            (self.wayland.wl_display_flush)(self.display);
            let src = src as *mut defines::zwp_primary_selection_source_v1;
            self.seat_primary_texts.insert(src as usize, text);
            self.seat_primary_selection_sources.insert(seat_id, src);
        }
    }

    /// Destroy a seat's live primary-selection source, if any.
    fn drop_seat_primary_source(&mut self, seat_id: u64) {
        if let Some(src) = self.seat_primary_selection_sources.remove(&seat_id) {
            self.seat_primary_texts.remove(&(src as usize));
            if !src.is_null() {
                unsafe {
                    let destroy: unsafe extern "C" fn(*mut defines::wl_proxy, u32) =
                        std::mem::transmute(self.wayland.wl_proxy_marshal);
                    destroy(src as *mut defines::wl_proxy, 1);
                    (self.wayland.wl_proxy_destroy)(src as *mut defines::wl_proxy);
                }
            }
        }
    }

    /// Read the primary-selection text for `seat_id`, serving our own live source
    /// directly in-process to avoid self-deadlocking on a pipe read.
    fn read_seat_primary_selection(&self, seat_id: u64) -> Option<String> {
        if let Some(src) = self.seat_primary_selection_sources.get(&seat_id) {
            if let Some(text) = self.seat_primary_texts.get(&(*src as usize)) {
                return Some(text.clone());
            }
        }
        let offer = *self.seat_primary_offers.get(&seat_id)?;
        if offer.is_null() {
            return None;
        }
        let bytes = unsafe {
            events::receive_from_offer(
                self,
                offer as *mut defines::wl_proxy,
                events::PRIMARY_OFFER_RECEIVE_OPCODE,
                "text/plain;charset=utf-8",
            )
        };
        if bytes.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// A seat left (`handle_seat_gone`): its offer, source and device go with
    /// it (`zwp_primary_selection_device_v1.destroy` is request 1).
    fn drop_seat_primary_selection(&mut self, seat_id: u64) {
        if let Some(offer) = self.seat_primary_offers.remove(&seat_id) {
            unsafe { events::destroy_primary_offer(self, offer) };
        }
        self.drop_seat_primary_source(seat_id);
        if let Some(dev) = self.seat_primary_selection_devices.remove(&seat_id) {
            if !dev.is_null() {
                unsafe {
                    let destroy: unsafe extern "C" fn(*mut defines::wl_proxy, u32) =
                        std::mem::transmute(self.wayland.wl_proxy_marshal);
                    destroy(dev as *mut defines::wl_proxy, 1);
                    (self.wayland.wl_proxy_destroy)(dev as *mut defines::wl_proxy);
                }
            }
        }
    }

    fn publish_primary_selection(&mut self) {
        let text = {
            let Some(lw) = self.common.layout_window.as_ref() else {
                return;
            };
            if !lw.text_edit_manager.has_active_editing() {
                return;
            }
            let dom_id = lw
                .text_edit_manager
                .get_editing_dom_id()
                .unwrap_or(azul_core::dom::DomId { inner: 0 });
            match lw.get_selected_content_for_clipboard(&dom_id) {
                Some(content) => content.plain_text.as_str().to_string(),
                None => return,
            }
        };
        if text.is_empty() {
            return;
        }
        // The selection belongs to the seat of the window the gesture happened
        // in — this one.
        let _ = clipboard::write_to_primary(self, &text);
    }

    /// Accumulate one `wl_pointer.axis` event into the current pointer frame;
    /// `handle_pointer_frame` flushes it via [`Self::pending_axis_value`].
    pub fn handle_pointer_axis(&mut self, axis: u32, value: f64) {
        // Negate `wl_pointer.axis` (positive toward bottom/right) to match
        // `ScrollManager`'s X11 raw-delta convention (+1 up, -1 down).
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => {
                self.pending_axis_value.0 -= value as f32;
            }
            WL_POINTER_AXIS_VERTICAL_SCROLL => {
                self.pending_axis_value.1 -= value as f32;
            }
            _ => return,
        }
        self.pending_axis = true;
        // Pre-v5 seats emit no `wl_pointer.frame`, so flush immediately.
        if self.seat_version < WL_POINTER_FRAME_SINCE_VERSION {
            self.flush_pending_axis();
        }
    }

    /// Accumulate one `wl_pointer.axis_discrete` (detent count) into the frame.
    pub fn handle_pointer_axis_discrete(&mut self, axis: u32, discrete: i32) {
        // Defer to `axis_value120` when present on v8+ compositors to avoid double-counting.
        if self.pending_axis_value120_seen {
            return;
        }
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => {
                self.pending_axis_discrete.0 -= discrete as f32;
            }
            WL_POINTER_AXIS_VERTICAL_SCROLL => {
                self.pending_axis_discrete.1 -= discrete as f32;
            }
            _ => return,
        }
        self.pending_axis = true;
    }

    /// Accumulate `wl_pointer.axis_value120` (v8+ high-resolution wheel deltas).
    /// Divides by 120 (`WHEEL_DELTA`-equivalent) for fractional detent units.
    pub fn handle_pointer_axis_value120(&mut self, axis: u32, value120: i32) {
        let detents = value120 as f32 / WL_POINTER_AXIS_VALUE120_PER_DETENT;
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => {
                self.pending_axis_discrete.0 -= detents;
            }
            WL_POINTER_AXIS_VERTICAL_SCROLL => {
                self.pending_axis_discrete.1 -= detents;
            }
            _ => return,
        }
        self.pending_axis_value120_seen = true;
        self.pending_axis = true;
    }

    /// Record `wl_pointer.axis_relative_direction` (v9+ natural-scroll flag).
    /// Stored for callers needing device-space direction; deltas from the compositor are already adjusted.
    pub fn handle_pointer_axis_relative_direction(&mut self, axis: u32, direction: u32) {
        let inverted = direction == WL_POINTER_AXIS_RELATIVE_DIRECTION_INVERTED;
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => self.axis_inverted.0 = inverted,
            WL_POINTER_AXIS_VERTICAL_SCROLL => {
                self.axis_inverted.1 = inverted;
                // Propagate the compositor's natural-scroll preference without double-inverting deltas.
                self.resources
                    .app_shared
                    .set_system_natural_scroll(Some(inverted));
                if let Some(lw) = self.common.layout_window.as_mut() {
                    lw.scroll_manager.set_system_natural_scroll(Some(inverted));
                }
            }
            _ => {}
        }
    }

    /// Flush accumulated `wl_pointer` axis input for the completed frame and reset `current_axis_source`.
    pub fn handle_pointer_frame(&mut self) {
        self.flush_pending_axis();
        self.current_axis_source = WL_AXIS_SOURCE_WHEEL;
    }

    /// Dispatch the axis input accumulated in the current pointer frame as ONE
    /// scroll, then run a single event pass.
    fn flush_pending_axis(&mut self) {
        if !self.pending_axis {
            return;
        }
        self.pending_axis = false;
        // Per-frame, like the accumulators it guards: the next frame has to be
        // free to take axis_discrete again if the compositor sends it.
        self.pending_axis_value120_seen = false;
        let (raw_x, raw_y) = std::mem::replace(&mut self.pending_axis_value, (0.0, 0.0));
        let (disc_x, disc_y) = std::mem::replace(&mut self.pending_axis_discrete, (0.0, 0.0));

        // When the pointer is over an open menu popup, forward the drained
        // axis frame to the popup rather than scrolling the parent window.
        if self.pointer_over_popup && self.active_popup.is_some() {
            let is_trackpad = axis_source_is_trackpad(self.current_axis_source);
            let (dx, dy) = axis_frame_delta(is_trackpad, (raw_x, raw_y), (disc_x, disc_y));
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_axis(dx, dy, is_trackpad);
            }
            return;
        }

        let is_trackpad = axis_source_is_trackpad(self.current_axis_source);
        // Tag `PointerSource` from `wl_pointer.axis_source` since motion events alone do not distinguish mouse vs. touchpad.
        self.common.mouse_state_mut().pointer_source = if is_trackpad {
            azul_core::events::PointerSource::Touchpad
        } else {
            azul_core::events::PointerSource::Mouse
        };
        let (delta_x, delta_y) = axis_frame_delta(is_trackpad, (raw_x, raw_y), (disc_x, disc_y));

        if delta_x == 0.0 && delta_y == 0.0 {
            return;
        }

        // Save previous state before making changes.
        self.snapshot_window_state_baseline("wayland.flush_pending_axis");

        // Re-run hit-testing at the cursor position in case content scrolled or relaid out underneath.
        let hover_pos = match self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
        {
            CursorPosition::InWindow(pos) => Some(pos),
            _ => None,
        };
        if let Some(pos) = hover_pos {
            self.update_hit_test(pos);
            // A composited `<webview>` page under the pointer scrolls itself
            // (its delta: positive y scrolls the content up; this one is
            // the other way round, as X11's).
            let _ = PlatformWindow::route_webview_pointer(
                self,
                pos,
                WebViewPointer::Wheel {
                    delta: LogicalPosition::new(-delta_x, -delta_y),
                },
            );
        }

        // Queue scroll input for the physics timer instead of directly setting offsets.
        self.dispatch_scroll_delta(InputPointId::Mouse, delta_x, delta_y, is_trackpad);

        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    /// Record a scroll delta for `input_id` with the scroll manager and arm the
    /// scroll-physics timer if requested, resolving targets from that input's hover history.
    fn dispatch_scroll_delta(
        &mut self,
        input_id: InputPointId,
        delta_x: f32,
        delta_y: f32,
        is_trackpad: bool,
    ) {
        {
            let mut should_start_timer = false;
            let mut input_queue_clone = None;

            if let Some(ref mut layout_window) = self.common.layout_window {
                use azul_core::task::Instant;
                use azul_layout::managers::scroll_state::ScrollInputSource;

                let now = Instant::from(std::time::Instant::now());

                // Classify finger/continuous `axis_source` as `TrackpadContinuous` (direct
                // position deltas) and wheel sources as `WheelDiscrete` (`axis_stop` -> `TrackpadEnd`).
                let (source, device) = if is_trackpad {
                    (
                        ScrollInputSource::TrackpadContinuous,
                        azul_layout::managers::scroll_state::ScrollInputDevice::Touchpad,
                    )
                } else {
                    (
                        ScrollInputSource::WheelDiscrete,
                        azul_layout::managers::scroll_state::ScrollInputDevice::MouseWheel,
                    )
                };

                azul_layout::scroll_timer::trace_scroll_input(
                    layout_window.settings.window.scroll_debug,
                    "wayland",
                    delta_x,
                    delta_y,
                    is_trackpad,
                    if is_trackpad {
                        "TrackpadContinuous"
                    } else {
                        "WheelDiscrete"
                    },
                    if is_trackpad {
                        "Touchpad"
                    } else {
                        "MouseWheel"
                    },
                );

                if let Some((_dom_id, _node_id, start_timer)) =
                    layout_window.scroll_manager.record_scroll_from_hit_test(
                        // Raw delta; sign applied centrally (natural-scroll flag).
                        delta_x,
                        delta_y,
                        source,
                        device,
                        &layout_window.hover_manager,
                        &input_id,
                        now,
                    )
                {
                    // Only arm the scroll-physics timer if it is not already registered,
                    // so incoming gesture events do not reset active `ScrollPhysicsState`.
                    should_start_timer = start_timer
                        && !layout_window
                            .timers
                            .contains_key(&azul_core::task::SCROLL_MOMENTUM_TIMER_ID);
                    if start_timer {
                        input_queue_clone = Some(layout_window.scroll_manager.get_input_queue());
                    }
                }
            }

            // Start the scroll momentum timer if this is the first input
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

        // V2: Process events through state-diffing system
    }

    // Axis frames of additional seats

    pub(super) fn handle_seat_pointer_axis(&mut self, seat_id: u64, axis: u32, value: f64) {
        let frame = self.seat_axis.entry(seat_id).or_default();
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => frame.value.0 -= value as f32,
            WL_POINTER_AXIS_VERTICAL_SCROLL => frame.value.1 -= value as f32,
            _ => return,
        }
        frame.pending = true;
        // A seat bound below v5 never sends `frame`: flush per event, like
        // the primary does.
        let version = self
            .seats
            .iter()
            .find(|(id, _)| *id == seat_id)
            .map_or(self.seat_version, |(_, e)| e.version);
        if version < WL_POINTER_FRAME_SINCE_VERSION {
            self.flush_seat_axis(seat_id);
        }
    }

    pub(super) fn handle_seat_pointer_axis_discrete(
        &mut self,
        seat_id: u64,
        axis: u32,
        discrete: i32,
    ) {
        let frame = self.seat_axis.entry(seat_id).or_default();
        if frame.value120_seen {
            return;
        }
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => frame.discrete.0 -= discrete as f32,
            WL_POINTER_AXIS_VERTICAL_SCROLL => frame.discrete.1 -= discrete as f32,
            _ => return,
        }
        frame.pending = true;
    }

    pub(super) fn handle_seat_pointer_axis_value120(
        &mut self,
        seat_id: u64,
        axis: u32,
        value120: i32,
    ) {
        let detents = value120 as f32 / WL_POINTER_AXIS_VALUE120_PER_DETENT;
        let frame = self.seat_axis.entry(seat_id).or_default();
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => frame.discrete.0 -= detents,
            WL_POINTER_AXIS_VERTICAL_SCROLL => frame.discrete.1 -= detents,
            _ => return,
        }
        frame.value120_seen = true;
        frame.pending = true;
    }

    pub(super) fn handle_seat_pointer_axis_source(&mut self, seat_id: u64, source: u32) {
        self.seat_axis.entry(seat_id).or_default().source = source;
    }

    pub(super) fn handle_seat_pointer_frame(&mut self, seat_id: u64) {
        self.flush_seat_axis(seat_id);
        if let Some(frame) = self.seat_axis.get_mut(&seat_id) {
            frame.source = WL_AXIS_SOURCE_WHEEL;
        }
    }

    /// Record `wl_pointer.axis_relative_direction` on a non-primary seat's frame.
    pub(super) fn handle_seat_pointer_axis_relative_direction(
        &mut self,
        seat_id: u64,
        axis: u32,
        direction: u32,
    ) {
        let inverted = direction == WL_POINTER_AXIS_RELATIVE_DIRECTION_INVERTED;
        let frame = self.seat_axis.entry(seat_id).or_default();
        match axis {
            WL_POINTER_AXIS_HORIZONTAL_SCROLL => frame.inverted.0 = inverted,
            WL_POINTER_AXIS_VERTICAL_SCROLL => frame.inverted.1 = inverted,
            _ => {}
        }
    }

    /// Handle `wl_pointer.axis_stop` for a non-primary seat, flushing its frame
    /// and recording `TrackpadEnd` under that seat's input point.
    pub(super) fn handle_seat_pointer_axis_stop(&mut self, seat_id: u64) {
        use azul_core::task::Instant;
        use azul_layout::managers::{hover::InputPointId, scroll_state::ScrollInputSource};

        self.flush_seat_axis(seat_id);
        let source = self
            .seat_axis
            .get(&seat_id)
            .map_or(WL_AXIS_SOURCE_WHEEL, |f| f.source);
        if source != WL_AXIS_SOURCE_FINGER && source != WL_AXIS_SOURCE_CONTINUOUS {
            return;
        }
        if let Some(ref mut layout_window) = self.common.layout_window {
            let now = Instant::from(std::time::Instant::now());
            layout_window.scroll_manager.record_scroll_from_hit_test(
                0.0,
                0.0,
                ScrollInputSource::TrackpadEnd,
                azul_layout::managers::scroll_state::ScrollInputDevice::Touchpad,
                &layout_window.hover_manager,
                &InputPointId::for_seat(seat_id),
                now,
            );
        }
    }

    /// Flush accumulated `wl_pointer` axis input for a non-primary seat using its own frame and hover history.
    fn flush_seat_axis(&mut self, seat_id: u64) {
        let Some(frame) = self.seat_axis.get_mut(&seat_id) else {
            return;
        };
        if !frame.pending {
            return;
        }
        frame.pending = false;
        frame.value120_seen = false;
        let (raw_x, raw_y) = std::mem::replace(&mut frame.value, (0.0, 0.0));
        let (disc_x, disc_y) = std::mem::replace(&mut frame.discrete, (0.0, 0.0));
        // Ends the `seat_axis` borrow before the popup guard below reads the
        // rest of `self`.
        let axis_source = frame.source;

        // When the pointer is over an open menu popup, forward the drained
        // axis frame to the popup rather than scrolling the parent window.
        if self.pointer_over_popup && self.active_popup.is_some() {
            let is_trackpad = axis_source_is_trackpad(axis_source);
            let (dx, dy) = axis_frame_delta(is_trackpad, (raw_x, raw_y), (disc_x, disc_y));
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_axis(dx, dy, is_trackpad);
            }
            return;
        }
        let is_trackpad = axis_source_is_trackpad(axis_source);
        let (delta_x, delta_y) = axis_frame_delta(is_trackpad, (raw_x, raw_y), (disc_x, disc_y));
        if delta_x == 0.0 && delta_y == 0.0 {
            return;
        }
        let Some(pos) = self
            .common
            .current_window_state()
            .pointer_seat(seat_id)
            .and_then(|s| s.cursor_position.get_position())
        else {
            return;
        };
        self.snapshot_window_state_baseline("wayland.seat.flush_axis");
        self.common.pointer_seat_mut(seat_id).pointer_source = if is_trackpad {
            azul_core::events::PointerSource::Touchpad
        } else {
            azul_core::events::PointerSource::Mouse
        };
        {
            use crate::desktop::shell2::common::event::PlatformWindow;
            self.update_seat_hit_test_at(seat_id, pos);
        }
        self.dispatch_scroll_delta(
            InputPointId::for_seat(seat_id),
            delta_x,
            delta_y,
            is_trackpad,
        );
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    pub fn handle_pointer_axis_stop(&mut self) {
        use azul_core::task::Instant;
        use azul_layout::managers::{hover::InputPointId, scroll_state::ScrollInputSource};

        // Flush prior axis events in the same frame before recording `TrackpadEnd`.
        self.flush_pending_axis();

        if self.current_axis_source != WL_AXIS_SOURCE_FINGER
            && self.current_axis_source != WL_AXIS_SOURCE_CONTINUOUS
        {
            // Wheel sources get axis_stop too on some compositors; spring-back
            // only applies to trackpad-style rubber-banding.
            return;
        }

        if let Some(ref mut layout_window) = self.common.layout_window {
            let now = Instant::from(std::time::Instant::now());
            layout_window.scroll_manager.record_scroll_from_hit_test(
                0.0,
                0.0,
                ScrollInputSource::TrackpadEnd,
                azul_layout::managers::scroll_state::ScrollInputDevice::Touchpad,
                &layout_window.hover_manager,
                &InputPointId::Mouse,
                now,
            );
            // Do not start the physics timer here; any active overshoot already armed it.
        }
    }

    /// Handle `wl_pointer.enter`; `over_popup` marks whether the entered surface
    /// belongs to the active menu popup so subsequent grab-routed events forward to it.
    pub fn handle_pointer_enter(&mut self, serial: u32, x: f64, y: f64, over_popup: bool) {
        self.pointer_state.serial = serial;
        let logical_pos = LogicalPosition::new(x as f32, y as f32);

        // Route to the active popup if the pointer entered ITS surface.
        let over_popup = over_popup && self.active_popup.is_some();
        self.pointer_over_popup = over_popup;
        if over_popup {
            crate::plog_info!(
                "[wayland-popup] pointer entered popup surface at ({:.1},{:.1})",
                x,
                y
            );
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_enter(logical_pos);
            }
            return;
        }

        // Snapshot state and run the event pass so `MouseEnter` and `:hover` fire immediately.
        self.snapshot_window_state_baseline("wayland.handle_pointer_enter");
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);
        self.update_hit_test(logical_pos);
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    // Non-primary seat keyboard handling (per-seat XKB state, repeat timer, and focus).

    pub(super) fn seat_keyboard_mut(&mut self, seat_id: u64) -> &mut SeatKeyboard {
        self.seat_keyboards
            .entry(seat_id)
            .or_insert_with(SeatKeyboard::new)
    }

    pub(super) fn handle_seat_key(&mut self, seat_id: u64, key: u32, state: u32) {
        let is_pressed = state == WL_KEYBOARD_KEY_STATE_PRESSED;
        let xkb_keycode = key + 8;
        let xkb_state = self
            .seat_keyboards
            .get(&seat_id)
            .map_or(std::ptr::null_mut(), |k| k.xkb.state);
        if xkb_state.is_null() {
            return;
        }
        let keysym = unsafe { (self.xkb.xkb_state_key_get_one_sym)(xkb_state, xkb_keycode) };
        let virtual_keycode = events::keysym_to_virtual_keycode(keysym);

        self.snapshot_window_state_baseline("wayland.seat.key");
        {
            let Some(seat_kb) = self.seat_keyboards.get_mut(&seat_id) else {
                return;
            };
            apply_key_state_change(
                self.common.keyboard_seat_mut(seat_id),
                &mut seat_kb.pressed_key_vks,
                key,
                virtual_keycode,
                is_pressed,
            );
        }
        // Arm key repeat on this seat's timerfd using its keymap's repeat rules (with modifier fallback).
        {
            let keymap = self
                .seat_keyboards
                .get(&seat_id)
                .map_or(std::ptr::null_mut(), |k| k.xkb.keymap);
            let repeats = match (Some(self.xkb.xkb_keymap_key_repeats), keymap.is_null()) {
                (Some(key_repeats), false) => unsafe { key_repeats(keymap, xkb_keycode) != 0 },
                _ => {
                    use azul_core::window::VirtualKeyCode as VK;
                    !matches!(
                        virtual_keycode,
                        Some(
                            VK::LShift
                                | VK::RShift
                                | VK::LControl
                                | VK::RControl
                                | VK::LAlt
                                | VK::RAlt
                                | VK::LWin
                                | VK::RWin
                                | VK::Capital
                                | VK::Numlock
                                | VK::Scroll
                        )
                    )
                }
            };
            if let Some(seat_kb) = self.seat_keyboards.get_mut(&seat_id) {
                if is_pressed && repeats {
                    seat_kb.arm_repeat(key);
                } else if !is_pressed && seat_kb.repeat_keycode == Some(key) {
                    seat_kb.disarm_repeat();
                }
            }
        }

        if is_pressed {
            let mut buffer: [core::ffi::c_char; 32] = [0; 32];
            let len = unsafe {
                (self.xkb.xkb_state_key_get_utf8)(
                    xkb_state,
                    xkb_keycode,
                    buffer.as_mut_ptr(),
                    buffer.len(),
                )
            };
            if len > 0 && len < buffer.len() as i32 {
                let raw = unsafe {
                    std::slice::from_raw_parts(buffer.as_ptr() as *const u8, len as usize)
                };
                if let Ok(text) = std::str::from_utf8(raw) {
                    if !text.is_empty() && !text.chars().all(char::is_control) {
                        if let Some(ref mut layout_window) = self.common.layout_window {
                            // Record text input for this seat's focused node.
                            layout_window.record_text_input_for_seat(seat_id, text);
                        }
                    }
                }
            }
        }

        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    pub(super) fn handle_seat_keyboard_enter(&mut self, seat_id: u64, held_scancodes: &[u32]) {
        self.snapshot_window_state_baseline("wayland.seat.keyboard_enter");
        let xkb_state = self
            .seat_keyboards
            .get(&seat_id)
            .map_or(std::ptr::null_mut(), |k| k.xkb.state);
        for &scancode in held_scancodes {
            self.common
                .keyboard_seat_mut(seat_id)
                .pressed_scancodes
                .insert_hm_item(scancode);
            if xkb_state.is_null() {
                continue;
            }
            let keysym = unsafe { (self.xkb.xkb_state_key_get_one_sym)(xkb_state, scancode + 8) };
            if let Some(vk) = events::keysym_to_virtual_keycode(keysym) {
                self.common
                    .keyboard_seat_mut(seat_id)
                    .pressed_virtual_keycodes
                    .insert_hm_item(vk);
                self.seat_keyboard_mut(seat_id)
                    .pressed_key_vks
                    .insert(scancode, vk);
            }
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    /// The seat's keyboard left the surface: every key it held is released
    /// somewhere we will never hear about, so drop them all (the primary's
    /// `handle_keyboard_leave` rule).
    pub(super) fn handle_seat_keyboard_leave(&mut self, seat_id: u64) {
        self.snapshot_window_state_baseline("wayland.seat.keyboard_leave");
        if let Some(seat_kb) = self.seat_keyboards.get_mut(&seat_id) {
            // Focus is gone - the compositor will not send the key release.
            seat_kb.disarm_repeat();
            seat_kb.pressed_key_vks.clear();
        }
        self.common.update_unsynced_state(|ws| {
            *ws.keyboard_seat_mut(seat_id) = azul_core::window::KeyboardState::default();
        });
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    /// The seat no longer advertises a keyboard: what it composes and its state go with it.
    pub(super) fn handle_seat_keyboard_gone(&mut self, seat_id: u64) {
        self.end_composition(seat_id);
        self.snapshot_window_state_baseline("wayland.seat.keyboard_gone");
        self.seat_keyboards.remove(&seat_id);
        self.common.update_unsynced_state(|ws| {
            ws.remove_keyboard_seat(seat_id);
        });
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
    }

    /// Handle keyboard leave event (window lost focus)
    pub fn handle_keyboard_leave(&mut self) {
        // Focus is gone — the compositor will not send the key release.
        self.disarm_key_repeat();
        self.snapshot_window_state_baseline("wayland.handle_keyboard_leave");
        // Release any active pointer lock on focus loss so a persistent constraint
        // does not silently re-activate on refocus without app consent.
        {
            use crate::desktop::shell2::common::event::PlatformWindow;
            self.release_pointer_lock_on_focus_loss();
        }
        self.common.update_unsynced_state(|ws| {
            ws.window_focused = false;
            // Clear held mouse buttons on focus loss since the release event will go
            // to the newly focused window instead.
            ws.mouse_state.left_down = false;
            ws.mouse_state.right_down = false;
            ws.mouse_state.middle_down = false;
            // Clear `current_virtual_keycode` because key-up events go to the newly focused window.
            ws.keyboard_state.current_virtual_keycode =
                azul_core::window::OptionVirtualKeyCode::None;
            ws.keyboard_state.pressed_virtual_keycodes =
                azul_core::window::VirtualKeyCodeVec::from_vec(Vec::new());
            ws.keyboard_state.pressed_scancodes =
                azul_core::window::ScanCodeVec::from_vec(Vec::new());
        });
        self.dynamic_selector_context.window_focused = false;
        // Drop all held virtual keys since modifiers are derived from `pressed_virtual_keycodes`.
        self.common.keyboard_state_mut().pressed_virtual_keycodes =
            azul_core::window::VirtualKeyCodeVec::new();
        self.common.keyboard_state_mut().pressed_scancodes = azul_core::window::ScanCodeVec::new();
        self.common.keyboard_state_mut().current_virtual_keycode =
            azul_core::window::OptionVirtualKeyCode::None;
        // The press→code record must die with the list it mirrors, or a key held
        // across the focus change keeps an entry that a much later release of the
        // same physical key would use to remove a code nobody pressed.
        self.pressed_key_vks.clear();
        // Reset any in-progress Compose sequence on focus loss.
        if let Some(compose) = self.keyboard_state.compose.as_mut() {
            compose.reset();
        }
        // Forward keyboard focus loss to AT-SPI (`accesskit_unix` does not infer it).
        #[cfg(feature = "a11y")]
        self.accessibility_adapter.set_focus(false);
        // Run the state-diff pass so WindowFocusLost callbacks fire and
        // focus-conditional styling restyles (the bare snapshot alone was
        // overwritten by the next event's snapshot before anything diffed it).
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    /// Raw wayland connection fd (for the multi-window run-loop poll).
    #[must_use]
    pub fn display_fd(&self) -> i32 {
        unsafe { (self.wayland.wl_display_get_fd)(self.display) }
    }

    /// Integer buffer scale derived from `size.dpi` (96 -> 1, 192 -> 2, ...).
    fn buffer_scale(&self) -> i32 {
        (self.common.current_window_state().size.dpi as f32 / 96.0)
            .round()
            .max(1.0) as i32
    }

    /// Return whether fractional viewport scaling is active (`preferred_scale` and `wp_viewport` present),
    /// keeping buffer scale at 1 and scaling via `wp_viewport.set_destination`.
    fn fractional_scale_active(&self) -> bool {
        self.viewport.is_some() && self.preferred_scale_120.is_some()
    }

    /// Scale factor for frames and shm buffers (`preferred_scale / 120` when fractional
    /// scaling is active, otherwise `size.dpi / 96`).
    fn frame_factor(&self) -> f32 {
        azul_layout::window::present_geometry::wayland_frame_scale(
            self.common.current_window_state().size.dpi,
            self.preferred_scale_120,
            self.viewport.is_some(),
        )
    }

    /// Tell the layout side the frame's factor where `size.dpi` cannot hold
    /// it (`LayoutWindow::frame_scale`): what is snapped to whole device
    /// pixels there is snapped on the grid the frame is rendered on.
    fn publish_frame_factor(&self) {
        if let Some(lw) = self.common.layout_window.as_ref() {
            lw.set_frame_scale(self.fractional_scale_active().then(|| self.frame_factor()));
        }
    }

    /// Compute `(physical_width, physical_height, buffer_scale)` for CPU shm buffers from logical size:
    /// fractional scaling rounds `logical * dpi / 96` with `buffer_scale = 1`; integer scaling multiplies by rounded scale.
    fn cpu_buffer_spec(&self, logical_w: i32, logical_h: i32) -> (i32, i32, i32) {
        if self.fractional_scale_active() {
            let d = self.frame_factor().max(0.01);
            (
                azul_layout::window::present_geometry::surface_len_px(logical_w.max(1) as f32, d)
                    as i32,
                azul_layout::window::present_geometry::surface_len_px(logical_h.max(1) as f32, d)
                    as i32,
                1,
            )
        } else {
            let s = self.buffer_scale();
            (logical_w.max(1) * s, logical_h.max(1) * s, s)
        }
    }

    /// Arm the key-repeat timer for `keycode` (delay, then interval).
    fn arm_key_repeat(&mut self, keycode: u32) {
        if self.key_repeat_fd < 0 || self.key_repeat_rate_ms == 0 {
            return;
        }
        // Skip re-arming if this key is already repeating so `it_interval` drives
        // the repeat rate rather than resetting the initial `it_value` delay.
        if self.key_repeat_keycode == Some(keycode) {
            return;
        }
        self.key_repeat_keycode = Some(keycode);
        let delay = self.key_repeat_delay_ms.max(1) as i64;
        let interval = self.key_repeat_rate_ms.max(1) as i64;
        // tv_sec/tv_nsec are i32 on 32-bit targets (i686, armv7) — cast via
        // the libc typedefs; the ms-derived values always fit.
        let spec = libc::itimerspec {
            it_value: libc::timespec {
                tv_sec: (delay / 1000) as libc::time_t,
                tv_nsec: ((delay % 1000) * 1_000_000) as libc::c_long,
            },
            it_interval: libc::timespec {
                tv_sec: (interval / 1000) as libc::time_t,
                tv_nsec: ((interval % 1000) * 1_000_000) as libc::c_long,
            },
        };
        unsafe {
            libc::timerfd_settime(self.key_repeat_fd, 0, &spec, std::ptr::null_mut());
        }
    }

    /// Stop key repeat (key released / keyboard focus lost).
    fn disarm_key_repeat(&mut self) {
        self.key_repeat_keycode = None;
        if self.key_repeat_fd < 0 {
            return;
        }
        let spec: libc::itimerspec = unsafe { std::mem::zeroed() };
        unsafe {
            libc::timerfd_settime(self.key_repeat_fd, 0, &spec, std::ptr::null_mut());
        }
    }

    // Native Wayland clipboard

    /// Claim Wayland clipboard ownership with a `wl_data_source` backed by
    /// `clipboard::NATIVE_COPY` (served via `events::data_source_send`); returns
    /// `false` if prerequisites (`data_device` or input serial) are missing.
    pub(super) fn wayland_set_selection(&mut self) -> bool {
        if self.data_device_manager.is_null() || self.data_device.is_null() {
            crate::plog_info!("[wl-clipboard] set_selection: no data_device — copy dropped");
            return false;
        }
        if self.last_input_serial == 0 {
            crate::plog_info!(
                "[wl-clipboard] set_selection: no input serial yet — copy dropped (compositor \
                 ignores a serial-less selection)"
            );
            return false;
        }
        unsafe {
            // Destroy any previous outgoing source. destroy: opcode 1, "".
            if !self.clipboard_source.is_null() {
                // Destroy on both sides: protocol destroy request plus `wl_proxy_destroy`.
                let destroy: unsafe extern "C" fn(*mut defines::wl_proxy, u32) =
                    std::mem::transmute(self.wayland.wl_proxy_marshal);
                destroy(self.clipboard_source as *mut defines::wl_proxy, 1);
                (self.wayland.wl_proxy_destroy)(self.clipboard_source as *mut defines::wl_proxy);
                self.clipboard_source = std::ptr::null_mut();
            }

            // create_data_source: opcode 0 on wl_data_device_manager, "n".
            type CreateSrcCtor = unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *const defines::wl_interface,
                *mut std::ffi::c_void,
            ) -> *mut defines::wl_proxy;
            let ctor: CreateSrcCtor =
                std::mem::transmute(self.wayland.wl_proxy_marshal_constructor);
            let src = ctor(
                self.data_device_manager as *mut defines::wl_proxy,
                0,
                defines::get_wl_data_source_interface(),
                std::ptr::null_mut(),
            );
            if src.is_null() {
                return false;
            }

            // Advertise all parked MIME flavors plus legacy plain-text spellings via `offer` (opcode 0).
            let offer: unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *const std::os::raw::c_char,
            ) = std::mem::transmute(self.wayland.wl_proxy_marshal);
            let mimes = clipboard::native_copy_mimes();
            if mimes.is_empty() {
                // No flavors parked to serve: destroy the source on both server and
                // client sides rather than taking ownership with an empty pipe.
                let destroy: unsafe extern "C" fn(*mut defines::wl_proxy, u32) =
                    std::mem::transmute(self.wayland.wl_proxy_marshal);
                destroy(src, 1);
                (self.wayland.wl_proxy_destroy)(src);
                return false;
            }
            for mime in &mimes {
                // A mime with an interior NUL cannot be marshalled; skipping
                // it loses one flavor rather than the whole copy.
                let Ok(c) = std::ffi::CString::new(mime.as_str()) else {
                    continue;
                };
                offer(src, 0, c.as_ptr());
            }

            (self.wayland.wl_proxy_add_listener)(
                src,
                &events::WL_DATA_SOURCE_LISTENER as *const _ as *const _,
                self as *mut Self as *mut _,
            );

            // set_selection(source, serial): opcode 1 on wl_data_device.
            let set_selection: unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *mut defines::wl_proxy,
                u32,
            ) = std::mem::transmute(self.wayland.wl_proxy_marshal);
            set_selection(
                self.data_device as *mut defines::wl_proxy,
                1,
                src,
                self.last_input_serial,
            );
            (self.wayland.wl_display_flush)(self.display);

            crate::plog_info!(
                "[wl-clipboard] set_selection sent: serial={} flavors={}",
                self.last_input_serial,
                mimes.len()
            );
            self.clipboard_source = src as *mut defines::wl_data_source;
        }
        true
    }

    /// Read the current clipboard selection (another client's offer) as
    /// UTF-8 text via a pipe (same mechanism as the DnD uri-list receive).
    pub(super) fn read_wayland_selection(&mut self) -> Option<String> {
        if self.clipboard_offer.is_null() {
            return None;
        }
        let bytes = unsafe {
            events::receive_offer_bytes(self, self.clipboard_offer, "text/plain;charset=utf-8")
        };
        if bytes.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Read the current clipboard offer with a single pipe transfer.
    ///
    /// Selects the highest-ranked MIME flavor via `clipboard::best_offered_mime` from the
    /// offer's advertised list instead of guessing or transferring multiple flavors synchronously.
    pub(super) fn read_wayland_selection_payload(
        &mut self,
    ) -> Option<rich_clipboard::ClipboardPayload> {
        use rich_clipboard::Platform;

        if self.clipboard_offer.is_null() {
            return None;
        }
        // Cloned because the transport below borrows `self`.
        let offered: Vec<String> = self.drag.clipboard_mimes().to_vec();
        let offer = self.clipboard_offer;

        let transferred = {
            let mut pipe = clipboard::OfferPipe {
                window: self,
                offer,
            };
            clipboard::read_offer_payload(&offered, &mut pipe)
        };
        if let Some(payload) = transferred {
            return Some(payload);
        }

        // Fall back to an unconditional plain-text read if no usable MIME
        // type was advertised or the transfer returned empty.
        let text = self.read_wayland_selection()?;
        rich_clipboard::encode(&rich_clipboard::RichItem::Text(text), Platform::Unix).ok()
    }

    // --- Primary selection (zwp_primary_selection_v1) ---

    /// Claim the Wayland primary selection for the current selection text without
    /// modifying the clipboard; returns `false` if unsupported or missing an input serial.
    pub(super) fn wayland_set_primary_selection(&mut self) -> bool {
        if self.primary_selection_manager.is_null() || self.primary_selection_device.is_null() {
            return false;
        }
        if self.last_input_serial == 0 {
            return false;
        }
        unsafe {
            // Release any previous source. destroy: opcode 1, "". BOTH halves.
            if !self.primary_selection_source.is_null() {
                let destroy: unsafe extern "C" fn(*mut defines::wl_proxy, u32) =
                    std::mem::transmute(self.wayland.wl_proxy_marshal);
                destroy(self.primary_selection_source as *mut defines::wl_proxy, 1);
                (self.wayland.wl_proxy_destroy)(
                    self.primary_selection_source as *mut defines::wl_proxy,
                );
                self.primary_selection_source = std::ptr::null_mut();
            }

            // create_source: opcode 0 on the manager, "n".
            type CreateSrcCtor = unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *const defines::wl_interface,
                *mut std::ffi::c_void,
            ) -> *mut defines::wl_proxy;
            let ctor: CreateSrcCtor =
                std::mem::transmute(self.wayland.wl_proxy_marshal_constructor);
            let src = ctor(
                self.primary_selection_manager as *mut defines::wl_proxy,
                0,
                defines::get_primary_selection_source_v1_interface(),
                std::ptr::null_mut(),
            );
            if src.is_null() {
                return false;
            }

            // offer(mime_type): opcode 0, "s".
            let offer: unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *const std::os::raw::c_char,
            ) = std::mem::transmute(self.wayland.wl_proxy_marshal);
            for mime in ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"] {
                let Ok(c) = std::ffi::CString::new(mime) else {
                    continue;
                };
                offer(src, 0, c.as_ptr());
            }

            (self.wayland.wl_proxy_add_listener)(
                src,
                &events::PRIMARY_SELECTION_SOURCE_LISTENER as *const _ as *const _,
                self as *mut Self as *mut _,
            );

            // `set_selection(source, serial)` is opcode 0 on the primary-selection device.
            let set_selection: unsafe extern "C" fn(
                *mut defines::wl_proxy,
                u32,
                *mut defines::wl_proxy,
                u32,
            ) = std::mem::transmute(self.wayland.wl_proxy_marshal);
            set_selection(
                self.primary_selection_device as *mut defines::wl_proxy,
                0,
                src,
                self.last_input_serial,
            );
            (self.wayland.wl_display_flush)(self.display);

            self.primary_selection_source = src as *mut defines::zwp_primary_selection_source_v1;
        }
        true
    }

    /// Read the current primary selection (another client's offer) as UTF-8.
    pub(super) fn read_wayland_primary_selection(&mut self) -> Option<String> {
        if self.primary_selection_offer.is_null() {
            return None;
        }
        let bytes = unsafe {
            events::receive_from_offer(
                self,
                self.primary_selection_offer as *mut defines::wl_proxy,
                events::PRIMARY_OFFER_RECEIVE_OPCODE,
                "text/plain;charset=utf-8",
            )
        };
        if bytes.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Handle `wl_keyboard.enter`, seeding `held_scancodes` reported as already
    /// down at focus time so derived modifier state starts accurate.
    pub fn handle_keyboard_enter(&mut self, held_scancodes: &[u32]) {
        self.snapshot_window_state_baseline("wayland.handle_keyboard_enter");
        self.common
            .update_unsynced_state(|ws| ws.window_focused = true);
        self.common.note_focus_gained();
        self.note_front_window();
        self.dynamic_selector_context.window_focused = true;
        // A changed wallpaper is read again for the metals.
        if self
            .common
            .layout_window
            .as_ref()
            .is_some_and(crate::desktop::wallpaper::refresh)
        {
            self.request_redraw();
        }

        let xkb_state = self.keyboard_state.state;
        for &scancode in held_scancodes {
            self.common
                .keyboard_state_mut()
                .pressed_scancodes
                .insert_hm_item(scancode);
            if xkb_state.is_null() {
                continue;
            }
            // XKB keycode = evdev keycode + 8 (same offset as handle_key).
            let keysym = unsafe { (self.xkb.xkb_state_key_get_one_sym)(xkb_state, scancode + 8) };
            // Record press-time virtual keycodes for unmapped-safe removal on release.
            if let Some(vk) = events::keysym_to_virtual_keycode(keysym) {
                self.common
                    .keyboard_state_mut()
                    .pressed_virtual_keycodes
                    .insert_hm_item(vk);
                self.pressed_key_vks.insert(scancode, vk);
            }
        }
        // Forward keyboard focus gain to AT-SPI.
        #[cfg(feature = "a11y")]
        self.accessibility_adapter.set_focus(true);
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    /// Handle pointer leave event
    pub fn handle_pointer_leave(&mut self, _serial: u32) {
        // Pointer left the popup surface (e.g. moved back onto the parent):
        // tell the popup, clear the routing flag; the parent is not out-of-window.
        if self.pointer_over_popup {
            self.pointer_over_popup = false;
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_leave();
            }
            self.pointer_popup_surface = 0;
            return;
        }

        // Get last known position before leaving
        let last_pos = match self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
        {
            CursorPosition::InWindow(pos) => pos,
            _ => LogicalPosition::zero(),
        };
        // Snapshot state and run the event pass immediately so `MouseLeave`, tooltip stop, and `:hover` update.
        self.snapshot_window_state_baseline("wayland.handle_pointer_leave");
        self.common.mouse_state_mut().cursor_position = CursorPosition::OutOfWindow(last_pos);
        if let Some(ref mut layout_window) = self.common.layout_window {
            layout_window
                .hover_manager
                .push_hit_test(InputPointId::Mouse, FullHitTest::empty(None));
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    // Additional seats

    /// Resolve the seat id for `pointer`, defaulting to the primary seat if unknown.
    pub(super) fn seat_id_for_pointer(&self, pointer: *mut defines::wl_pointer) -> u64 {
        self.seats.seat_id_for_pointer(pointer.cast())
    }

    /// Handle `wl_pointer.enter` for a non-primary seat, updating its own cursor and hover state.
    pub(super) fn handle_seat_pointer_enter(
        &mut self,
        seat_id: u64,
        serial: u32,
        x: f64,
        y: f64,
        over_popup: bool,
    ) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        let pos = LogicalPosition::new(x as f32, y as f32);
        // Save the enter serial required by `wl_pointer.set_cursor` for this seat.
        self.seat_serials.insert(seat_id, serial);
        // Track per-seat popup hover so this seat's pointer events route to the popup.
        if over_popup && self.active_popup.is_some() {
            self.seat_over_popup.insert(seat_id);
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_enter(pos);
            }
            return;
        }
        self.snapshot_window_state_baseline("wayland.seat.pointer_enter");
        self.common.pointer_seat_mut(seat_id).cursor_position = CursorPosition::InWindow(pos);
        self.update_seat_hit_test_at(seat_id, pos);
        self.sync_seat_cursor_image(seat_id);
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    /// Set `seat_id`'s cursor image from the hovered node under its pointer,
    /// falling back to the default arrow when unhit so the cursor remains visible.
    fn sync_seat_cursor_image(&mut self, seat_id: u64) {
        let icon = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| {
                lw.hover_manager
                    .get_current(&InputPointId::for_seat(seat_id))
                    .map(|hit| lw.compute_cursor_type_hit_test(hit).cursor_icon)
            })
            .unwrap_or(azul_core::window::MouseCursorType::Default);
        let current = self
            .common
            .current_window_state()
            .pointer_seat(seat_id)
            .and_then(|s| s.mouse_cursor_type.into_option());
        let needs_set = current != Some(icon) || !self.seat_cursor_surfaces.contains_key(&seat_id);
        self.common.pointer_seat_mut(seat_id).mouse_cursor_type = Some(icon).into();
        if needs_set {
            self.set_cursor_for(seat_id, icon);
        }
    }

    pub(super) fn handle_seat_pointer_leave(&mut self, seat_id: u64) {
        if self.seat_over_popup.remove(&seat_id) {
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_leave();
            }
            return;
        }
        let last = self
            .common
            .current_window_state()
            .pointer_seat(seat_id)
            .and_then(|s| s.cursor_position.get_position())
            .unwrap_or_else(LogicalPosition::zero);
        self.snapshot_window_state_baseline("wayland.seat.pointer_leave");
        self.common.pointer_seat_mut(seat_id).cursor_position = CursorPosition::OutOfWindow(last);
        if let Some(ref mut layout_window) = self.common.layout_window {
            layout_window
                .hover_manager
                .push_hit_test(InputPointId::for_seat(seat_id), FullHitTest::empty(None));
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    pub(super) fn handle_seat_pointer_motion(&mut self, seat_id: u64, x: f64, y: f64) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        let pos = LogicalPosition::new(x as f32, y as f32);
        if self.seat_over_popup.contains(&seat_id) && self.active_popup.is_some() {
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_motion(pos);
            }
            return;
        }
        self.snapshot_window_state_baseline("wayland.seat.pointer_motion");
        self.common.pointer_seat_mut(seat_id).cursor_position = CursorPosition::InWindow(pos);
        self.update_seat_hit_test_at(seat_id, pos);
        self.sync_seat_cursor_image(seat_id);
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    /// Handle `wl_pointer.button` for a non-primary seat without overwriting
    /// `last_input_serial` (which authorizes the primary seat's data device).
    pub(super) fn handle_seat_pointer_button(&mut self, seat_id: u64, button: u32, state: u32) {
        use crate::desktop::shell2::common::event::{apply_pointer_button_state, PlatformWindow};
        if self.seat_over_popup.contains(&seat_id) && self.active_popup.is_some() {
            if let Some(popup) = self.input_popup_mut() {
                popup.pointer_button(button, state);
            }
            return;
        }
        // An xdg_popup grabs only the seat that opened it; treat a press on the
        // parent from another seat as click-outside dismissal and consume it.
        if state == 1 && self.active_popup.is_some() {
            if let Some(popup) = self.active_popup.as_mut() {
                popup.mark_dismissed();
            }
            return;
        }
        let mouse_button = match button {
            0x110 => MouseButton::Left,
            0x111 => MouseButton::Right,
            0x112 => MouseButton::Middle,
            _ => return,
        };
        let position = self
            .common
            .current_window_state()
            .pointer_seat(seat_id)
            .and_then(|s| s.cursor_position.get_position())
            .unwrap_or_else(LogicalPosition::zero);
        // Open any context menu on this seat's hovered node on right-click.
        if state == 1
            && mouse_button == MouseButton::Right
            && self.try_show_context_menu_for(seat_id, position)
        {
            self.request_redraw();
            return;
        }
        self.snapshot_window_state_baseline("wayland.seat.pointer_button");
        apply_pointer_button_state(
            self.common.pointer_seat_mut(seat_id),
            position,
            mouse_button,
            state == 1,
        );
        self.update_seat_hit_test_at(seat_id, position);
        // Record this seat's middle-click primary paste before the event pass applies it.
        let seat_editing = self
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.text_edit_manager.caret_of(seat_id).is_some());
        if primary_paste_wanted(mouse_button, state == 1, seat_editing) {
            if let Some(text) = self.read_seat_primary_selection(seat_id) {
                if !text.is_empty() {
                    if let Some(ref mut lw) = self.common.layout_window {
                        let _ = lw.record_text_input_for_seat(seat_id, &text);
                    }
                }
            }
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        // Claim this seat's primary selection when left-release ends a selection.
        if state == 0 && mouse_button == MouseButton::Left {
            self.publish_seat_primary_selection(seat_id);
        }
        self.request_redraw();
    }

    /// A second seat lost its pointer, or its global went away: the cursor
    /// leaves with it, and the diff pass (a seat present before and absent
    /// now is diffed against a default state) releases whatever it held.
    pub(super) fn handle_seat_gone(&mut self, seat_id: u64) {
        self.seat_serials.remove(&seat_id);
        self.drop_seat_primary_selection(seat_id);
        self.seat_over_popup.remove(&seat_id);
        self.seat_axis.remove(&seat_id);
        if let Some(sf) = self.seat_cursor_surfaces.remove(&seat_id) {
            if !sf.is_null() {
                unsafe { (self.wayland.wl_proxy_destroy)(sf.cast()) };
            }
        }
        self.snapshot_window_state_baseline("wayland.seat.gone");
        self.common.update_unsynced_state(|ws| {
            let _ = ws.remove_pointer_seat(seat_id);
        });
        if let Some(ref mut layout_window) = self.common.layout_window {
            layout_window
                .hover_manager
                .remove_input_point(&InputPointId::for_seat(seat_id));
        }
        let result = self.process_window_events(0);
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    /// Update hit test at current cursor position
    fn update_hit_test(&mut self, position: LogicalPosition) {
        // Resolve WebRender (GPU) or `cpu_hit_tester` (CPU) via `CommonWindowState::perform_hit_test`.
        let hit_test = self.common.perform_hit_test(position);
        if let Some(ref mut layout_window) = self.common.layout_window {
            layout_window
                .hover_manager
                .push_hit_test(InputPointId::Mouse, hit_test);
        }
    }

    /// Handle `wl_data_device` drag enter/motion, emitting `EventType::FileHover`
    /// with a placeholder path list until drop exposes the dropped URIs.
    pub fn handle_file_drag_entered(
        &mut self,
        position: LogicalPosition,
        paths: Vec<String>,
    ) -> ProcessEventResult {
        self.snapshot_window_state_baseline("wayland.handle_file_drag_entered");
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);
        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                // Pass all dropped file paths rather than truncating multi-file drops.
                layout_window
                    .file_drop_manager
                    .set_hovered_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }
        self.update_hit_test(position);
        self.process_window_events(0)
    }

    /// wl_data_device drag leaving without a drop (emits
    /// `EventType::FileHoverCancel`). Mirrors the X11/macOS handlers.
    pub fn handle_file_drag_exited(&mut self) -> ProcessEventResult {
        self.snapshot_window_state_baseline("wayland.handle_file_drag_exited");
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_hovered_file(None);
        }
        let result = self.process_window_events(0);
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.clear_hover_cancelled();
        }
        result
    }

    /// wl_data_device drop completed: the real file paths (parsed from
    /// `text/uri-list`) dropped at window-local `position` (emits
    /// `EventType::FileDrop`). Mirrors the X11/macOS handlers.
    pub fn handle_file_drop(
        &mut self,
        position: LogicalPosition,
        paths: Vec<String>,
    ) -> ProcessEventResult {
        self.snapshot_window_state_baseline("wayland.handle_file_drop");
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(position);
        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                // Pass all dropped file paths rather than truncating multi-file drops.
                layout_window
                    .file_drop_manager
                    .set_dropped_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }
        self.update_hit_test(position);
        let result = self.process_window_events(0);
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_dropped_file(None);
        }
        result
    }

    /// Try to show a context menu under the primary pointer at `position`, returning whether one opened.
    fn try_show_context_menu(&mut self, position: LogicalPosition) -> bool {
        self.try_show_context_menu_for(azul_core::window::PRIMARY_POINTER_SEAT, position)
    }

    /// Try to show a context menu under `seat_id`'s hovered node at `position`.
    /// Resolves the front-most hovered node (including nested `VirtualView`s) via `context_menu_under_seat`.
    fn try_show_context_menu_for(&mut self, seat_id: u64, position: LogicalPosition) -> bool {
        // A window with one surface shows its context menu inside itself: the engine opens it
        // from the long press / the secondary press the common event pass sees.
        if crate::desktop::shell2::common::event::PlatformWindow::has_one_surface(&*self) {
            return false;
        }
        let Some((owner, context_menu)) = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.context_menu_under_seat(seat_id))
        else {
            return false;
        };

        log_debug!(
            LogCategory::Input,
            "[Wayland Context Menu] Showing context menu at ({}, {}) for node {:?} with {} items",
            position.x,
            position.y,
            owner,
            context_menu.items.as_slice().len()
        );

        // Queue the window creation instead of creating immediately
        self.show_window_based_context_menu(&context_menu, position);
        true
    }

    /// Queue a window-based context menu anchored to a zero-sized trigger rect
    /// at the cursor position for `xdg_positioner` placement.
    fn show_window_based_context_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: LogicalPosition,
    ) {
        // At the pointer, by the menu's own rule (a context menu flips to the
        // pointer's left or above it at the screen's edge).
        let menu_options = self::menu::menu_options(
            self.common.menu_picks.clone(),
            menu,
            &self.common.system_style,
            position,
            None,
        );

        log_debug!(
            LogCategory::Window,
            "[Wayland] Queuing window-based context menu at parent-relative ({}, {})",
            position.x,
            position.y
        );
        self.pending_window_creates.push(menu_options);
    }

    /// Regenerate layout after DOM changes
    ///
    /// Wayland-specific implementation with mandatory CSD injection.
    pub fn regenerate_layout_inner(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // Consume the relayout reason tag before mutably borrowing `layout_window`.
        let relayout_reason = self.common.take_relayout_reason();

        let borrows = self.common.layout_borrows();
        let layout_window = borrows.layout_window.ok_or("No layout window")?;

        // Collect debug messages if debug server is enabled
        let debug_enabled = crate::desktop::shell2::common::debug_server::layout_trace_enabled(
            &borrows.settings.shell,
        );
        let mut debug_messages = if debug_enabled {
            Some(Vec::new())
        } else {
            None
        };

        // Call unified regenerate_layout from common module
        let result = crate::desktop::shell2::common::layout::regenerate_layout(
            layout_window,
            &self.resources.app_data,
            borrows.current_window_state,
            borrows.renderer_resources,
            borrows.gl_context_ptr,
            borrows.fc_cache,
            &self.resources.font_registry,
            borrows.system_style,
            &self.resources.icon_provider,
            &mut debug_messages,
            relayout_reason,
            borrows.settings,
            borrows.startup,
        )?;

        // Forward layout debug messages to the debug server's log queue
        if let Some(msgs) = debug_messages {
            for msg in msgs {
                crate::desktop::shell2::common::debug_server::log(
                    crate::desktop::shell2::common::debug_server::LogLevel::Debug,
                    crate::desktop::shell2::common::debug_server::LogCategory::Layout,
                    msg.message.as_str().to_string(),
                    None,
                );
            }
        }

        // Do not request regeneration here; `generate_frame_if_needed` owns that flag.

        // Update accessibility tree on Wayland
        #[cfg(feature = "a11y")]
        {
            // Rebuild full a11y bounds/scroll tree after scroll when due
            // (called directly while `layout_window` is already borrowed).
            if layout_window.a11y_rebuild_after_scroll_due(
                std::time::Instant::now(),
                std::time::Duration::from_millis(100),
            ) {
                layout_window.update_a11y_tree();
            }
            if let Some(tree_update) = layout_window.a11y_manager.take_pending() {
                self.accessibility_adapter.update_tree(tree_update);
            }
        }

        // Dispatch accessibility actions queued by the AT-SPI adapter thread.
        #[cfg(feature = "a11y")]
        self.process_accessibility_actions();

        // Dispatch Mount / AfterMount / Unmount lifecycle events produced by layout reconciliation.

        // Phase 2: Sync IME caret position and focus state after layout.
        self.update_ime_position_from_cursor();
        self.sync_text_input_v3_focus_state();
        self.sync_seat_text_inputs();
        self.sync_ime_position_to_os();

        // Export the (possibly changed) application menu bar to GNOME Shell.
        // No-op unless GNOME native menus are active for this window.
        self.update_gnome_menu();

        Ok(result)
    }

    /// Update ime_position in window state from focused text cursor
    /// Called after layout to ensure IME window appears at correct position
    fn update_ime_position_from_cursor(&mut self) {
        use azul_core::window::ImePosition;

        if let Some(layout_window) = &self.common.layout_window {
            if let Some(cursor_rect) = layout_window.get_focused_cursor_rect_viewport() {
                // Successfully calculated cursor position from text layout
                self.common.update_unsynced_state(|ws| {
                    ws.ime_position = ImePosition::Initialized(cursor_rect);
                });
            }
        }
    }

    /// Apply startup window state fields not set in `new()` (where title, size,
    /// and background material are already applied) and seed both event and OS-sync baselines.
    fn apply_initial_window_state(&mut self) {
        use azul_core::{geom::OptionLogicalSize, window::WindowFrame};

        let mut needs_commit = false;

        // Window frame (Maximized, Minimized, Fullscreen)
        match self.common.current_window_state().flags.frame {
            WindowFrame::Maximized => {
                unsafe {
                    (self.wayland.xdg_toplevel_set_maximized)(self.xdg_toplevel);
                }
                needs_commit = true;
            }
            WindowFrame::Fullscreen => {
                unsafe {
                    (self.wayland.xdg_toplevel_set_fullscreen)(
                        self.xdg_toplevel,
                        std::ptr::null_mut(), // NULL = current output
                    );
                }
                needs_commit = true;
            }
            WindowFrame::Minimized => {
                unsafe {
                    (self.wayland.xdg_toplevel_set_minimized)(self.xdg_toplevel);
                }
                needs_commit = true;
            }
            WindowFrame::Normal => {} // Already in normal state
        }

        // Min dimensions
        if let OptionLogicalSize::Some(dims) =
            self.common.current_window_state().size.min_dimensions
        {
            unsafe {
                (self.wayland.xdg_toplevel_set_min_size)(
                    self.xdg_toplevel,
                    dims.width as i32,
                    dims.height as i32,
                );
            }
            needs_commit = true;
        }

        // Max dimensions
        if let OptionLogicalSize::Some(dims) =
            self.common.current_window_state().size.max_dimensions
        {
            unsafe {
                (self.wayland.xdg_toplevel_set_max_size)(
                    self.xdg_toplevel,
                    dims.width as i32,
                    dims.height as i32,
                );
            }
            needs_commit = true;
        }

        // is_top_level
        if self.common.current_window_state().flags.is_top_level {
            self.set_is_top_level(true);
        }

        // prevent_system_sleep
        if self
            .common
            .current_window_state()
            .flags
            .prevent_system_sleep
        {
            self.set_prevent_system_sleep(true);
        }

        // Commit changes if needed
        if needs_commit {
            unsafe {
                (self.wayland.wl_surface_commit)(self.surface);
            }
        }

        // Seed both event-diff and OS-sync baselines so `sync_window_state()` only
        // pushes subsequent changes after initial startup state is applied.
        self.seed_window_state_baseline("wayland.apply_initial_window_state");
        self.common.mark_os_synced();
    }

    /// Synchronize window state with Wayland compositor
    ///
    /// Wayland-specific state synchronization using Wayland protocols.
    pub fn sync_window_state(&mut self) {
        use azul_core::window::WindowFrame;

        // Diff against the OS-sync baseline (not `previous_window_state`, which advances
        // per event pass) so compositor configure state is not echoed back.
        let (previous, current) = match self.common.take_os_sync_diff() {
            Some(pair) => pair,
            None => return, // First frame: no state diff to sync
        };

        // Note: Wayland state changes must be committed
        let mut needs_commit = false;

        // Sync title
        if previous.title != current.title {
            let c_title = match std::ffi::CString::new(current.title.as_str()) {
                Ok(s) => s,
                Err(_) => return,
            };
            unsafe {
                (self.wayland.xdg_toplevel_set_title)(self.xdg_toplevel, c_title.as_ptr());
            }
            needs_commit = true;
        }

        // Window frame state changed? (Minimize/Maximize/Normal/Fullscreen)
        if previous.flags.frame != current.flags.frame {
            match current.flags.frame {
                WindowFrame::Minimized => unsafe {
                    (self.wayland.xdg_toplevel_set_minimized)(self.xdg_toplevel);
                },
                WindowFrame::Maximized => {
                    // If previously fullscreen, unset fullscreen first
                    if previous.flags.frame == WindowFrame::Fullscreen {
                        unsafe {
                            (self.wayland.xdg_toplevel_unset_fullscreen)(self.xdg_toplevel);
                        }
                    }
                    unsafe {
                        (self.wayland.xdg_toplevel_set_maximized)(self.xdg_toplevel);
                    }
                }
                WindowFrame::Fullscreen => {
                    // If previously maximized, unset maximized first
                    if previous.flags.frame == WindowFrame::Maximized {
                        unsafe {
                            (self.wayland.xdg_toplevel_unset_maximized)(self.xdg_toplevel);
                        }
                    }
                    unsafe {
                        (self.wayland.xdg_toplevel_set_fullscreen)(
                            self.xdg_toplevel,
                            std::ptr::null_mut(), // NULL = current output
                        );
                    }
                }
                WindowFrame::Normal => {
                    if previous.flags.frame == WindowFrame::Maximized {
                        unsafe {
                            (self.wayland.xdg_toplevel_unset_maximized)(self.xdg_toplevel);
                        }
                    }
                    if previous.flags.frame == WindowFrame::Fullscreen {
                        unsafe {
                            (self.wayland.xdg_toplevel_unset_fullscreen)(self.xdg_toplevel);
                        }
                    }
                    // Note: Wayland has no explicit "unminimize" — the compositor handles it
                }
            }
            needs_commit = true;
        }

        // Min dimensions changed?
        if previous.size.min_dimensions != current.size.min_dimensions {
            use azul_core::geom::OptionLogicalSize;
            let (w, h) = match current.size.min_dimensions {
                OptionLogicalSize::Some(dims) => (dims.width as i32, dims.height as i32),
                OptionLogicalSize::None => (0, 0), // 0 = no minimum
            };
            unsafe {
                (self.wayland.xdg_toplevel_set_min_size)(self.xdg_toplevel, w, h);
            }
            needs_commit = true;
        }

        // Max dimensions changed?
        if previous.size.max_dimensions != current.size.max_dimensions {
            use azul_core::geom::OptionLogicalSize;
            let (w, h) = match current.size.max_dimensions {
                OptionLogicalSize::Some(dims) => (dims.width as i32, dims.height as i32),
                OptionLogicalSize::None => (0, 0), // 0 = no maximum
            };
            unsafe {
                (self.wayland.xdg_toplevel_set_max_size)(self.xdg_toplevel, w, h);
            }
            needs_commit = true;
        }

        // Check window flags for is_top_level
        if previous.flags.is_top_level != current.flags.is_top_level {
            self.set_is_top_level(current.flags.is_top_level);
        }

        // Check window flags for prevent_system_sleep
        if previous.flags.prevent_system_sleep != current.flags.prevent_system_sleep {
            self.set_prevent_system_sleep(current.flags.prevent_system_sleep);
        }

        // Background material changed? (transparency/blur effects)
        if previous.flags.background_material != current.flags.background_material {
            self.apply_background_material(current.flags.background_material);
            needs_commit = true;
        }

        // Note: Wayland doesn't support direct position control
        // The compositor decides window placement

        // Sync visibility
        // TODO: Wayland visibility control via xdg_toplevel methods

        // Commit changes if needed
        if needs_commit {
            unsafe {
                (self.wayland.wl_surface_commit)(self.surface);
            }
        }
    }

    /// Apply window background material (opaque region and compositor blur).
    ///
    /// Clears the opaque region (`NULL`) when transparent, sets full-surface opaque
    /// region otherwise, and enables `org.kde.kwin.blur` on KDE when requested.
    fn apply_background_material(&mut self, material: azul_core::window::WindowBackgroundMaterial) {
        use azul_core::window::WindowBackgroundMaterial;
        // `Opaque` while the user has the transparency effects off
        let material = self.common.effective_background_material(material);

        if self.surface.is_null() || self.compositor.is_null() {
            log_debug!(
                LogCategory::Platform,
                "[Wayland] Cannot apply background material - surface or compositor is null"
            );
            return;
        }

        // First, handle the opaque region based on material type
        let needs_transparency = !matches!(material, WindowBackgroundMaterial::Opaque);

        if needs_transparency {
            // Set opaque region to NULL to enable transparency
            // This tells the compositor the surface may have transparent areas
            unsafe {
                (self.wayland.wl_surface_set_opaque_region)(self.surface, std::ptr::null_mut());
            }
            log_debug!(
                LogCategory::Platform,
                "[Wayland] Set opaque region to NULL for transparency"
            );
        } else {
            // For opaque windows, set opaque region covering the entire surface
            // This optimizes compositing by telling the compositor it can skip blending
            let (width, height) = (
                self.common.current_window_state().size.dimensions.width as i32,
                self.common.current_window_state().size.dimensions.height as i32,
            );

            if width > 0 && height > 0 {
                unsafe {
                    let region = (self.wayland.wl_compositor_create_region)(self.compositor);
                    if !region.is_null() {
                        (self.wayland.wl_region_add)(region, 0, 0, width, height);
                        (self.wayland.wl_surface_set_opaque_region)(self.surface, region);
                        (self.wayland.wl_region_destroy)(region);
                        log_debug!(
                            LogCategory::Platform,
                            "[Wayland] Set opaque region to {}x{} for opaque window",
                            width,
                            height
                        );
                    }
                }
            }
        }

        // Handle blur effects for supported materials on KDE Plasma
        match material {
            WindowBackgroundMaterial::Opaque => {
                // Remove any existing blur effect
                self.remove_kde_blur();
            }
            WindowBackgroundMaterial::Transparent => {
                // Transparent but no blur - remove any existing blur
                self.remove_kde_blur();
            }
            WindowBackgroundMaterial::Sidebar
            | WindowBackgroundMaterial::Menu
            | WindowBackgroundMaterial::HUD
            | WindowBackgroundMaterial::Titlebar
            | WindowBackgroundMaterial::MicaAlt => {
                // These materials want blur effects
                // Try to apply KDE blur if blur_manager is available
                if self.blur_manager.is_some() {
                    self.apply_kde_blur();
                } else {
                    log_debug!(
                        LogCategory::Platform,
                        "[Wayland] Blur effects requested ({:?}) but no blur manager available - \
                         window will be transparent without blur (compositor may not support \
                         org.kde.kwin.blur)",
                        material
                    );
                }
            }
        }

        // Commit the surface to apply changes
        unsafe {
            (self.wayland.wl_surface_commit)(self.surface);
        }
    }

    /// Remove any existing KDE blur effect from the surface
    fn remove_kde_blur(&mut self) {
        if let Some(blur) = self.current_blur.take() {
            unsafe {
                // org_kde_kwin_blur.release: opcode 2 (destructor). Tell the server to
                // drop the blur, then free the client-side proxy.
                type ReleaseFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
                let release_fn: ReleaseFn = std::mem::transmute(self.wayland.wl_proxy_marshal);
                release_fn(blur as *mut defines::wl_proxy, 2);
                (self.wayland.wl_proxy_destroy)(blur as *mut defines::wl_proxy);
            }
            log_debug!(
                LogCategory::Platform,
                "[Wayland] Removed KDE blur effect from surface"
            );
        }
    }

    /// Enable whole-surface blur via KDE's `org.kde.kwin.blur` protocol.
    fn apply_kde_blur(&mut self) {
        let blur_manager = match self.blur_manager {
            Some(bm) => bm,
            None => return,
        };

        // Remove any existing blur first
        self.remove_kde_blur();

        // Create the blur proxy (`org_kde_kwin_blur_manager.create`: opcode 0, "no")
        // with an explicit interface (`wl_proxy_marshal_flags`, falling back to
        // `wl_proxy_marshal_constructor` on libwayland < 1.20).
        unsafe {
            let blur_iface = defines::get_kde_blur_interface();
            let version =
                (self.wayland.wl_proxy_get_version)(blur_manager as *mut defines::wl_proxy);
            let blur = if !self.wayland.wl_proxy_marshal_flags.is_null() {
                type CreateFlags = unsafe extern "C" fn(
                    *mut defines::wl_proxy,
                    u32,
                    *const defines::wl_interface,
                    u32,
                    u32,
                    *mut std::ffi::c_void,
                    *mut defines::wl_surface,
                ) -> *mut defines::wl_proxy;
                let f: CreateFlags = std::mem::transmute(self.wayland.wl_proxy_marshal_flags);
                f(
                    blur_manager as *mut defines::wl_proxy,
                    0,
                    blur_iface,
                    version,
                    0,
                    std::ptr::null_mut(),
                    self.surface,
                )
            } else {
                type CreateCtor = unsafe extern "C" fn(
                    *mut defines::wl_proxy,
                    u32,
                    *const defines::wl_interface,
                    *mut std::ffi::c_void,
                    *mut defines::wl_surface,
                ) -> *mut defines::wl_proxy;
                let f: CreateCtor = std::mem::transmute(self.wayland.wl_proxy_marshal_constructor);
                f(
                    blur_manager as *mut defines::wl_proxy,
                    0,
                    blur_iface,
                    std::ptr::null_mut(),
                    self.surface,
                )
            };

            if blur.is_null() {
                log_debug!(
                    LogCategory::Platform,
                    "[Wayland] Failed to create KDE blur object"
                );
                return;
            }
            let blur = blur as *mut defines::org_kde_kwin_blur;

            // set_region(NULL) => blur the entire surface. opcode 1, signature "?o".
            type SetRegionFn =
                unsafe extern "C" fn(*mut defines::wl_proxy, u32, *const defines::wl_region);
            let set_region_fn: SetRegionFn = std::mem::transmute(self.wayland.wl_proxy_marshal);
            set_region_fn(
                blur as *mut defines::wl_proxy,
                1,
                std::ptr::null::<defines::wl_region>(),
            );

            // `commit()` is opcode 0 on `org_kde_kwin_blur` (opcode 2 is `release`).
            type CommitFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
            let commit_fn: CommitFn = std::mem::transmute(self.wayland.wl_proxy_marshal);
            commit_fn(blur as *mut defines::wl_proxy, 0);

            self.current_blur = Some(blur);

            log_debug!(
                LogCategory::Platform,
                "[Wayland] Applied KDE blur effect to surface"
            );
        }
    }

    /// Render and present a frame if work is pending.
    ///
    /// Runs either the full/relayout-only path (regenerating layout/hit-testing and
    /// sending a full WebRender transaction) or the lightweight path (scroll, GPU
    /// values, and image callbacks only), then presents and arms a frame callback.
    pub fn generate_frame_if_needed(&mut self) {
        // The first frame after a resume shows what the app made of the resume.
        let _ = self.hear_session_changes();

        // Treat queued out-of-band VirtualView re-renders (e.g., async tile writebacks) as pending frame work.
        let vview_pending = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| !lw.pending_virtual_view_updates.is_empty())
            .unwrap_or(false);
        // Measure total frame duration (layout, render, attach/damage, commit) for comparison with X11.
        let frame_started = std::time::Instant::now();
        let needs_work = self.common.regeneration_pending()
            || self.common.relayout_only_pending()
            || self.common.resize_relayout_pending()
            || self.needs_redraw.pending()
            || vview_pending;
        if !needs_work {
            return;
        }
        if self.frame_callback_pending {
            // Expire stale `frame_callback_pending` if the compositor withheld `done` (e.g., surface occluded).
            let stale = self
                .frame_callback_armed_at
                .is_some_and(|t| t.elapsed() > FRAME_CALLBACK_TIMEOUT);
            if !stale {
                return;
            }
            log_warn!(
                LogCategory::Rendering,
                "[Wayland] frame callback not delivered within {:?} — proceeding anyway. The \
                 surface is likely occluded or minimised, where the compositor is entitled to \
                 withhold it.",
                FRAME_CALLBACK_TIMEOUT,
            );
            self.frame_callback_pending = false;
            self.frame_callback_armed_at = None;
        }

        // Begin telemetry frame clock for scope="present" (one per `generate_frame_if_needed` pass).
        #[cfg(feature = "telemetry")]
        let _frame_pump = azul_layout::telemetry::FramePump::begin("present");

        let mut surface_committed = false;

        // True when rendering completed (even with empty damage / zero draw calls)
        // so pending requests retire by epoch; remains false if presentation was skipped.
        let mut frame_visually_complete = false;

        // Make the OpenGL context current before `generate_frame` so image callbacks can allocate/draw textures.
        if let RenderMode::Gpu(ref gl_context, _) = self.render_mode {
            gl_context.make_current();
        }

        // Coalesced resize fast path: run one incremental relayout at the latest size
        // unless superseded by a pending full layout regeneration.
        if self.common.take_resize_relayout() && !self.common.regeneration_pending() {
            let mut resize_relayout_failed = false;
            let mut debug_messages = None;
            let _span = crate::log_span!(LogCategory::Window, "resize_incremental_relayout");
            if let Err(e) = self.incremental_relayout_dispatching(
                crate::desktop::shell2::common::event::IncrementalRelayout::Resize,
                &mut debug_messages,
            ) {
                log_warn!(
                    LogCategory::Layout,
                    "[Wayland] resize fast-path relayout failed: {e} — falling back to a                          full regeneration"
                );
                resize_relayout_failed = true;
            }
            if resize_relayout_failed {
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
            } else {
                // Layout is now up to date on the existing StyledDom: take the
                // established relayout-only path below (skip regenerate_layout,
                // still rebuild the hit-tester + send the full transaction).
                self.common.request_relayout_only();
            }
        }

        // Snapshot request epochs before rendering so requests raised mid-frame survive retirement.
        let regen_epoch_seen = self.common.regen_epoch();
        // Same for the redraw request: the CPU "both buffers held" retry and the
        // scrollbar-fade re-arm BOTH raise it from inside this function.
        let redraw_epoch_seen = self.needs_redraw.epoch();
        let relayout_only = self.common.take_relayout_only();
        if self.common.regeneration_pending() || relayout_only {
            // Full or relayout-only path: both rebuild CPU hit-testing and send a full
            // transaction; only full regeneration re-invokes `regenerate_layout()`.
            if self.common.regeneration_pending() && !relayout_only {
                // Regenerate DOM and layout.
                if let Err(e) = self.regenerate_layout() {
                    log_error!(
                        LogCategory::Layout,
                        "[Wayland] Layout regeneration failed: {:?}",
                        e
                    );
                }
            }
            // Defer retiring `regeneration_pending` until a frame commits (or completes visually)
            // so early returns or held-buffer skips do not drop pending layout rebuilds.

            // Rebuild the CPU hit-tester from the fresh layout (CPU mode has no WebRender hit-tester).
            self.common.rebuild_cpu_hit_tester();

            // Send the full transaction (regenerate_layout only re-runs layout, doesn't
            // build/send the WebRender transaction on Wayland)
            if let (Some(ref mut layout_window), Some(ref mut render_api), Some(document_id)) = (
                self.common.layout_window.as_mut(),
                self.common.render_api.as_mut(),
                self.common.document_id,
            ) {
                crate::desktop::shell2::common::layout::generate_frame(
                    layout_window,
                    render_api,
                    document_id,
                    &self.common.gl_context_ptr,
                );
            }
        } else {
            // Lightweight path: update scroll offsets, GPU values, and image callbacks only.
            if let (Some(ref mut layout_window), Some(ref mut render_api), Some(document_id)) = (
                self.common.layout_window.as_mut(),
                self.common.render_api.as_mut(),
                self.common.document_id,
            ) {
                // Advance easing-based scroll animations: one frame, on the engine's clock.
                let _ = layout_window
                    .scroll_manager
                    .advance_easings(azul_core::task::Instant::now);

                // Process pending VirtualView updates (queued by ScrollTo →
                // check_and_queue_virtual_view_reinvoke). If present, we need a
                // full display list rebuild rather than lightweight.
                let has_virtual_view_updates =
                    !layout_window.pending_virtual_view_updates.is_empty();
                if has_virtual_view_updates {
                    crate::desktop::shell2::common::layout::generate_frame(
                        layout_window,
                        render_api,
                        document_id,
                        &self.common.gl_context_ptr,
                    );
                } else {
                    // No-op when unchanged; the scene-builder flush runs unconditionally below.
                    let _sent = crate::desktop::shell2::common::layout::submit_lightweight_frame(
                        layout_window,
                        render_api,
                        document_id,
                        &self.common.gl_context_ptr,
                        false,
                        "Wayland",
                    );
                }
            }
        }

        // Flush the scene builder synchronously before rendering so the first frame
        // produces and maps a buffer cleanly.
        if let Some(ref mut render_api) = self.common.render_api {
            render_api.flush_scene_builder();
            // Re-request `AsyncHitTester` after flushing because `resolve()` caches its scene.
            if let Some(doc_id) = self.common.document_id {
                let req =
                    render_api.request_hit_tester(wr_translate2::wr_translate_document_id(doc_id));
                self.common.hit_tester = Some(AsyncHitTester::Requested(req));
            }
        }

        // Defer retiring `needs_redraw` by epoch until the commit path so
        // transient render/swap failures or skipped presents do not drop repaints.

        // Query fractional scaling before borrowing `render_mode` (buffer_scale stays 1, viewport scales to logical).
        let fractional = self.fractional_scale_active();
        // The factor of the frame and of the shm buffers (A10-10), read
        // before the borrows below.
        let frame_factor = self.frame_factor();
        let (logical_w, logical_h) = {
            let d = &self.common.current_window_state().size.dimensions;
            (d.width as i32, d.height as i32)
        };
        // Read before `self.common.renderer` is borrowed mutably below.
        let physical_size = self.common.current_window_state().size.get_physical_size();
        // Match the WebRender/backbuffer clear color to the current window mode.
        let clear = self.common.sync_renderer_clear_color();

        match &mut self.render_mode {
            RenderMode::Gpu(gl_context, gl_functions) => {
                if let Some(renderer) = &mut self.common.renderer {
                    // Scene builder was flushed above; clear the readiness flag and render.
                    {
                        let (lock, _cvar) = &*self.new_frame_ready;
                        if let Ok(mut ready) = lock.lock() {
                            *ready = false;
                        }
                    }

                    // Clear FBO 0 to the window background when undefined; WebRender's
                    // `clear_color` only clears offscreen render targets.
                    use azul_core::gl as gl_types;
                    gl_context.make_current();

                    // Query `EGL_EXT_buffer_age` for incremental rendering, passing 0 after
                    // a skipped swap because WebRender counts renders while EGL counts swaps.
                    let buffer_age = if self.gpu_last_render_presented {
                        gl_context.buffer_age()
                    } else {
                        0
                    };

                    gl_functions
                        .functions
                        .bind_framebuffer(gl_types::FRAMEBUFFER, 0);
                    gl_functions.functions.viewport(
                        0,
                        0,
                        physical_size.width as gl_types::GLint,
                        physical_size.height as gl_types::GLint,
                    );
                    // Only clear the full backbuffer when content is undefined (`buffer_age == 0`),
                    // keeping preserved regions intact for partial renders (`age >= 1`).
                    if buffer_age == 0 {
                        gl_functions.functions.clear_color(
                            f32::from(clear.r) / 255.0,
                            f32::from(clear.g) / 255.0,
                            f32::from(clear.b) / 255.0,
                            f32::from(clear.a) / 255.0,
                        );
                        gl_functions
                            .functions
                            .clear(gl_types::COLOR_BUFFER_BIT | gl_types::DEPTH_BUFFER_BIT);
                    }

                    // 2. Update and render
                    renderer.update();
                    let device_size = webrender::api::units::DeviceIntSize::new(
                        physical_size.width as i32,
                        physical_size.height as i32,
                    );
                    // Skip `eglSwapBuffers` on 0-draw-call frames so multi-buffered EGL
                    // does not swap an untouched backbuffer over the last presented frame.
                    let mut should_present = false;
                    match renderer.render(device_size, buffer_age) {
                        Ok(results) => {
                            if results.stats.total_draw_calls > 0 {
                                should_present = true;
                            }
                            let drew = results.stats.total_draw_calls > 0;
                            // Store dirty rects for wl_surface_damage per-rect hints.
                            let dpi_scale =
                                self.common.current_window_state().size.dpi as f32 / 96.0;
                            self.gpu_damage_rects = results
                                .dirty_rects
                                .iter()
                                .map(|dr| azul_core::geom::LogicalRect {
                                    origin: azul_core::geom::LogicalPosition {
                                        x: dr.min.x as f32 / dpi_scale,
                                        y: dr.min.y as f32 / dpi_scale,
                                    },
                                    size: azul_core::geom::LogicalSize {
                                        width: dr.width() as f32 / dpi_scale,
                                        height: dr.height() as f32 / dpi_scale,
                                    },
                                })
                                .collect();
                            // The frame goes on the window's frame report, with what WebRender says it drew: the
                            // e2e counters read the report (`LayoutWindow::record_frame`).
                            let damage = azul_layout::window::FrameDamage::of_gpu_frame(
                                drew,
                                &self.gpu_damage_rects,
                            );
                            if let Some(lw) = self.common.layout_window.as_mut() {
                                lw.record_frame(damage.clone(), damage);
                            }
                        }
                        Err(e) => {
                            log_error!(
                                LogCategory::Rendering,
                                "[Wayland] WebRender render failed: {:?}",
                                e
                            );
                            return;
                        }
                    }

                    // 3. Present — but only if this frame actually drew content (see
                    // should_present above). Swapping an empty (0-draw-call) buffer would
                    // wipe the last good frame, since the EGL surface is multi-buffered.
                    if should_present {
                        // Pass accumulated `buffer_age` damage via `eglSwapBuffersWithDamage`,
                        // which also posts `wl_surface` damage.
                        let fb_w = physical_size.width;
                        let fb_h = physical_size.height;
                        let present_rects = if gl_context.partial_present.swap_with_damage.is_some()
                        {
                            gl_context.wr_damage.take().map(|rects| {
                                wr_translate2::device_rects_to_present_rects(&rects, fb_w, fb_h)
                            })
                        } else {
                            let _ = gl_context.wr_damage.take();
                            None
                        };
                        let swap_result = match &present_rects {
                            // Empty rect list falls back to a full swap inside
                            // swap_buffers_with_damage (never silently ∅).
                            Some(rects) => gl_context.swap_buffers_with_damage(rects, fb_h),
                            None => gl_context.swap_buffers(),
                        };
                        if let Err(e) = swap_result {
                            log_error!(
                                LogCategory::Rendering,
                                "[Wayland] Swap buffers failed: {:?}",
                                e
                            );
                            return;
                        }
                        self.gpu_last_render_presented = true;
                        // `eglSwapBuffers` attaches, damages, and commits; record it
                        // to avoid a duplicate commit before arming the frame callback.
                        surface_committed = true;
                        let swap_carried_damage =
                            matches!(&present_rects, Some(r) if !r.is_empty());

                        // Post per-rect `wl_surface_damage` hints when the swap did not carry damage.
                        if swap_carried_damage {
                            self.gpu_damage_rects.clear();
                        } else if !self.gpu_damage_rects.is_empty() {
                            for dr in &self.gpu_damage_rects {
                                unsafe {
                                    (self.wayland.wl_surface_damage)(
                                        self.surface,
                                        dr.origin.x as i32,
                                        dr.origin.y as i32,
                                        dr.size.width as i32,
                                        dr.size.height as i32,
                                    );
                                }
                            }
                            self.gpu_damage_rects.clear();
                        } else if self.common.display_list_initialized {
                            // No damage rects computed — full surface damage as fallback
                            let physical_size =
                                self.common.current_window_state().size.get_physical_size();
                            unsafe {
                                (self.wayland.wl_surface_damage)(
                                    self.surface,
                                    0,
                                    0,
                                    physical_size.width as i32,
                                    physical_size.height as i32,
                                );
                            }
                        }
                    } else {
                        // Swap skipped: force `buffer_age = 0` on the next frame and drop stale damage.
                        self.gpu_last_render_presented = false;
                        let _ = gl_context.wr_damage.take();
                        // Zero draw calls = the scene is visually unchanged;
                        // the requests this frame saw are satisfied.
                        frame_visually_complete = true;
                    }

                    self.common.display_list_initialized = true;

                    // Clean up old textures from previous epochs to prevent memory leak
                    if let Some(ref layout_window) = self.common.layout_window {
                        crate::desktop::gl_texture_integration::remove_old_gl_textures(
                            &layout_window.document_id,
                            layout_window.epoch,
                        );
                    }
                }
            }
            RenderMode::Cpu(Some(cpu_state)) => {
                // CPU rendering - render display list into shared memory buffer
                #[cfg(feature = "cpurender")]
                {
                    use azul_core::dom::DomId;

                    // Drain queued VirtualView in-place re-renders (e.g., async tile
                    // writebacks) and refresh the CPU hit-tester before `render_frame`.
                    self.common.drain_virtual_view_updates();

                    // Shared per-frame content preparation (journal clock, image
                    // callbacks through the content chokepoint, scrollbar cache).
                    // The logic lives in LayoutWindow so no backend can skip a piece.
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.prepare_frame_cpu();
                    }

                    // The both-buffers-held skip below re-raises needs_redraw
                    // deliberately; it must NOT count as "visually complete".
                    let mut present_skipped_buffers_held = false;
                    let mut cpu_frame_rendered = false;
                    let rendered = if let Some(ref layout_window) = self.common.layout_window {
                        let dom_id = DomId { inner: 0 };
                        // render_frame looks up the layout result itself; we only
                        // need to know one exists before computing window dims.
                        if layout_window.layout_results.contains_key(&dom_id) {
                            let ws = &layout_window.current_window_state;
                            // Pass exact fractional `frame_scale()` to match `cpu_buffer_spec`.
                            layout_window.set_frame_scale(fractional.then_some(frame_factor));
                            let dpi = layout_window.frame_scale();
                            // At fractional scale, pass the logical size whose `ceil(logical * scale)`
                            // matches the rounded `round(logical * scale)` shm buffer size to avoid resampling.
                            let logical = ws.size.dimensions;
                            let (width, height) = if fractional
                                && logical.width > 0.0
                                && logical.height > 0.0
                            {
                                use azul_layout::window::present_geometry::{
                                    logical_len_for_px, surface_len_px,
                                };
                                // The same numbers as `cpu_buffer_spec`.
                                let d = dpi.max(0.01);
                                let logical_w = (logical.width as i32).max(1) as f32;
                                let logical_h = (logical.height as i32).max(1) as f32;
                                (
                                    logical_len_for_px(surface_len_px(logical_w, d), d),
                                    logical_len_for_px(surface_len_px(logical_h, d), d),
                                )
                            } else {
                                (logical.width, logical.height)
                            };

                            if width > 0.0 && height > 0.0 {
                                // Native backbuffer: render directly into the free shm slot
                                // after catching up missed sibling rects; falls back to owned+copy on size mismatch.
                                let native_expected_w = (width * dpi).ceil() as u32;
                                let native_expected_h = (height * dpi).ceil() as u32;
                                let mut native_slot: Option<usize> = None;
                                let mut native_skip_render = false;
                                if (cpu_state.is_native() || cpu_state.needs_commit_swizzle())
                                    && cpu_state.width.max(0) as u32 == native_expected_w
                                    && cpu_state.height.max(0) as u32 == native_expected_h
                                {
                                    match cpu_state.acquire_slot() {
                                        Some(slot) => {
                                            cpu_state.catch_up_slot(slot);
                                            {
                                                let stride = cpu_state.stride.max(0) as usize;
                                                bb_probe(
                                                    self.resources.linux().bb_probe.as_deref(),
                                                    "after-catch-up",
                                                    slot,
                                                    cpu_state.slot_buffer_mut(slot),
                                                    stride,
                                                );
                                            }
                                            if !cpu_state.slots[slot].valid {
                                                // A never-filled slot (e.g., after resize with no valid sibling)
                                                // must take a full render by clearing `previous_display_list`.
                                                self.cpu_backend.previous_display_list = None;
                                            }
                                            // True if this slot now holds frame N-1 after catch-up.
                                            self.cpu_backend
                                                .native_target_holds_previous_frame =
                                                cpu_state.slots[slot].valid;
                                            self.cpu_backend.native_target_pool_order =
                                                cpu_state.needs_commit_swizzle();
                                            // Pass 256-byte-aligned row padding from `shm.rs` to the renderer.
                                            let pitch_px = cpu_state.pitch_px();
                                            self.cpu_backend.native_target_row_padding_px =
                                                pitch_px.saturating_sub(native_expected_w);
                                            self.cpu_backend.native_target = unsafe {
                                                azul_layout::cpurender::AzulPixmap::from_external(
                                                    cpu_state.slot_ptr(slot),
                                                    pitch_px,
                                                    native_expected_h,
                                                )
                                            };
                                            native_slot = Some(slot);
                                        }
                                        None => {
                                            // Both slots compositor-held: skip rendering this cycle
                                            // and arm retry via `needs_redraw` + `os_present_requested`.
                                            self.needs_redraw.raise();
                                            self.os_present_requested = true;
                                            present_skipped_buffers_held = true;
                                            native_skip_render = true;
                                        }
                                    }
                                }

                                // Render via the shared CPU backend (damage diff + scroll-shift).
                                if !native_skip_render {
                                    // Transparent material clears to alpha 0
                                    // (ARGB8888 carries it); shape if asked.
                                    self.cpu_backend
                                        .sync_window_flags(&layout_window.current_window_state);
                                    self.cpu_backend.render_frame(
                                        layout_window,
                                        &layout_window.renderer_resources,
                                        width,
                                        height,
                                        dpi,
                                    );
                                    cpu_frame_rendered = true;
                                }
                                // Clear `native_target` on all paths so it cannot dangle if the pool resizes.
                                self.cpu_backend.native_target = None;

                                if self.resources.linux().bb_debug {
                                    eprintln!(
                                        "[bb] native={} slot={:?} frame_damage={:?} present_damage_rects={:?}",
                                        self.cpu_backend.rendered_native,
                                        native_slot,
                                        match self.cpu_backend.last_frame_damage {
                                            crate::desktop::shell2::headless::FrameDamage::Full => "FULL".to_string(),
                                            crate::desktop::shell2::headless::FrameDamage::None => "NONE".to_string(),
                                            crate::desktop::shell2::headless::FrameDamage::Rects(ref r) => format!("{} rects {:?}", r.len(), r.iter().take(4).collect::<Vec<_>>()),
                                        },
                                        self.cpu_backend.last_present_damage
                                            .to_present_rects_physical(dpi, native_expected_w, native_expected_h, false)
                                            .map(|r| r.len()),
                                    );
                                }
                                if self.cpu_backend.rendered_native {
                                    // Native slot already holds the rasterized frame; record damage rects for commit.
                                    let force_full = self.os_present_requested
                                        || !self.common.display_list_initialized;
                                    self.os_present_requested = false;
                                    let rects = self
                                        .cpu_backend
                                        .last_present_damage
                                        .to_present_rects_physical(
                                            dpi,
                                            native_expected_w,
                                            native_expected_h,
                                            force_full,
                                        );
                                    if let (Some(rects), Some(slot)) = (rects, native_slot) {
                                        let full_render = matches!(
                                            self.cpu_backend.last_frame_damage,
                                            crate::desktop::shell2::headless::FrameDamage::Full
                                        );
                                        if full_render {
                                            cpu_state.slots[slot].valid = true;
                                            cpu_state.slots[slot].stale.clear();
                                            cpu_state.slots[slot].stale_overflow = false;
                                        } else if !cpu_state.slots[slot].valid {
                                            // Invariant check: a fresh pool slot received a partial update.
                                            log_error!(
                                                LogCategory::Rendering,
                                                "[native-bb] INCREMENTAL render into never-filled \
                                                 slot {} — undefined pixels may be on screen",
                                                slot
                                            );
                                        }
                                        // Record rects missed by the sibling slot.
                                        let other = 1 - slot;
                                        for (x, y, w, h) in &rects {
                                            cpu_state.slots[other]
                                                .stale
                                                .push((*x as i32, *y as i32, *w as i32, *h as i32));
                                        }
                                        if cpu_state.slots[other].stale.len() > 32 {
                                            cpu_state.slots[other].stale.clear();
                                            cpu_state.slots[other].stale_overflow = true;
                                        }
                                        cpu_state.damage_rects.extend(rects.iter().map(
                                            |(x, y, w, h)| {
                                                (*x as i32, *y as i32, *w as i32, *h as i32)
                                            },
                                        ));
                                        // ARGB8888 native slot: swizzle R<->B in place only for
                                        // pixels written this frame (without `force_full` so unwritten
                                        // retained pixels are not toggled).
                                        if cpu_state.needs_commit_swizzle() {
                                            let stride = cpu_state.stride.max(0) as usize;
                                            let h = cpu_state.height.max(0) as usize;
                                            bb_probe(
                                                self.resources.linux().bb_probe.as_deref(),
                                                "after-render",
                                                slot,
                                                cpu_state.slot_buffer_mut(slot),
                                                stride,
                                            );
                                            let swizzle_rects = if full_render {
                                                // A genuinely full render
                                                // wrote every pixel.
                                                Some(vec![(
                                                    0u32,
                                                    0u32,
                                                    native_expected_w,
                                                    native_expected_h,
                                                )])
                                            } else {
                                                // Use exact written rects (not the capped present set).
                                                self.cpu_backend
                                                    .last_present_damage
                                                    .to_rects_physical(
                                                        dpi,
                                                        native_expected_w,
                                                        native_expected_h,
                                                    )
                                            };
                                            let int_rects: Vec<(i32, i32, i32, i32)> =
                                                swizzle_rects
                                                    .unwrap_or_default()
                                                    .iter()
                                                    .map(|(x, y, w, h)| {
                                                        (*x as i32, *y as i32, *w as i32, *h as i32)
                                                    })
                                                    .collect();
                                            if self.resources.linux().bb_debug {
                                                eprintln!(
                                                    "[bb] SWIZZLE slot={slot} rects={int_rects:?}"
                                                );
                                            }
                                            crate::desktop::shell2::headless::swizzle_rb_in_rects(
                                                cpu_state.slot_buffer_mut(slot),
                                                stride,
                                                h,
                                                &int_rects,
                                            );
                                            bb_probe(
                                                self.resources.linux().bb_probe.as_deref(),
                                                "after-swizzle",
                                                slot,
                                                cpu_state.slot_buffer_mut(slot),
                                                stride,
                                            );
                                        }
                                    }
                                } else
                                // Fallback CPU blit: copy and swizzle only damaged rows into a free
                                // shm slot and queue per-rect damage (empty damage skips copy/damage).
                                if let Some(ref pixmap) = self.cpu_backend.last_frame {
                                    let force_full = self.os_present_requested
                                        || !self.common.display_list_initialized;
                                    self.os_present_requested = false;
                                    let src_w = pixmap.width();
                                    let src_h = pixmap.height();
                                    // Clamp the presentable area to BOTH the
                                    // pixmap and the shm buffer (they diverge
                                    // when a resize configure races a render).
                                    let clamp_w = src_w.min(cpu_state.width.max(0) as u32);
                                    let clamp_h = src_h.min(cpu_state.height.max(0) as u32);
                                    let rects = self
                                        .cpu_backend
                                        .last_present_damage
                                        .to_present_rects_physical(
                                            dpi, clamp_w, clamp_h, force_full,
                                        );
                                    if let Some(rects) = rects {
                                        // Acquire a non-held buffer slot, or skip and retry on release.
                                        if let Some(slot) = cpu_state.acquire_slot() {
                                            // Copy set = new damage ∪ what this
                                            // slot missed while the other one
                                            // was on screen.
                                            let full = (0u32, 0u32, clamp_w, clamp_h);
                                            let copy_rects: Vec<(u32, u32, u32, u32)> = if cpu_state
                                                .slots[slot]
                                                .stale_overflow
                                            {
                                                vec![full]
                                            } else {
                                                rects
                                                    .iter()
                                                    .copied()
                                                    .chain(cpu_state.slots[slot].stale.iter().map(
                                                        |&(x, y, w, h)| {
                                                            (
                                                                x.max(0) as u32,
                                                                y.max(0) as u32,
                                                                w.max(0) as u32,
                                                                h.max(0) as u32,
                                                            )
                                                        },
                                                    ))
                                                    .collect()
                                            };
                                            // The pool's own pitch (shm.rs owns
                                            // the layout), never width * 4.
                                            let dst_stride = cpu_state.stride.max(0) as usize;
                                            let src_stride = (src_w as usize) * 4;
                                            // ABGR pools copy rows verbatim; ARGB pools swizzle R<->B.
                                            let straight = cpu_state.is_native();
                                            let src = pixmap.data();
                                            let buf = cpu_state.slot_buffer_mut(slot);
                                            // Upload damaged rects with row-pitch alignment.
                                            crate::desktop::shell2::headless::copy_rgba_rects_into(
                                                buf,
                                                dst_stride,
                                                src,
                                                src_stride,
                                                clamp_w as usize,
                                                clamp_h as usize,
                                                &copy_rects,
                                                !straight,
                                            );
                                            // `AZ_PRESENT_VERIFY=1`: verify slot pixels match `pixmap` across the whole buffer.
                                            if self.resources.linux().present_verify {
                                                let mut bad = 0usize;
                                                let mut first: Option<(usize, usize)> = None;
                                                'rows: for y in 0..clamp_h as usize {
                                                    let so = y * src_stride;
                                                    let doff = y * dst_stride;
                                                    for x in 0..clamp_w as usize {
                                                        let s = &src[so + x * 4..so + x * 4 + 4];
                                                        let d =
                                                            &buf[doff + x * 4..doff + x * 4 + 4];
                                                        let differs = if straight {
                                                            d[0] != s[0]
                                                                || d[1] != s[1]
                                                                || d[2] != s[2]
                                                        } else {
                                                            d[0] != s[2]
                                                                || d[1] != s[1]
                                                                || d[2] != s[0]
                                                        };
                                                        if differs {
                                                            bad += 1;
                                                            if first.is_none() {
                                                                first = Some((x, y));
                                                            }
                                                            if bad > 4096 {
                                                                break 'rows;
                                                            }
                                                        }
                                                    }
                                                }
                                                if bad > 0 {
                                                    log_error!(
                                                        LogCategory::Rendering,
                                                        "[present-verify] slot {} STALE: {}+ px \
                                                         differ from the pixmap, first at {:?} \
                                                         ({} copy rects this present)",
                                                        slot,
                                                        bad,
                                                        first,
                                                        copy_rects.len()
                                                    );
                                                }
                                            }
                                            // Clear this slot's stale list and mark the sibling slot stale for these rects.
                                            cpu_state.slots[slot].stale.clear();
                                            cpu_state.slots[slot].stale_overflow = false;
                                            // Mark this slot valid now that catch-up + new damage are complete.
                                            cpu_state.slots[slot].valid = true;
                                            let other = 1 - slot;
                                            for (x, y, w, h) in &rects {
                                                cpu_state.slots[other].stale.push((
                                                    *x as i32, *y as i32, *w as i32, *h as i32,
                                                ));
                                            }
                                            if cpu_state.slots[other].stale.len() > 32 {
                                                cpu_state.slots[other].stale.clear();
                                                cpu_state.slots[other].stale_overflow = true;
                                            }
                                            // Queue new damage rects in buffer coordinates.
                                            cpu_state.damage_rects.extend(rects.iter().map(
                                                |(x, y, w, h)| {
                                                    (*x as i32, *y as i32, *w as i32, *h as i32)
                                                },
                                            ));
                                        } else {
                                            // Both slots held: defer via `needs_redraw` + `os_present_requested`
                                            // so the next cycle forces a full copy/present.
                                            self.needs_redraw.raise();
                                            self.os_present_requested = true;
                                            present_skipped_buffers_held = true;
                                        }
                                    }
                                }
                                // (previous-display-list tracking now lives inside
                                // CpuBackend::render_frame.)
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    // The frame goes on the window's frame report (the frames since the last counter reset and the
                    // damage): the e2e counters read it, not the backend (`CpuBackend::record_last_frame_on`).
                    if cpu_frame_rendered {
                        if let Some(lw) = self.common.layout_window.as_mut() {
                            self.cpu_backend.record_last_frame_on(lw);
                        }
                    }

                    if !rendered {
                        if cpu_state.acquire_slot().is_some() {
                            cpu_state.draw_blue();
                            let (w, h) = (cpu_state.width, cpu_state.height);
                            cpu_state.damage_rects.push((0, 0, w, h));
                        } else {
                            self.needs_redraw.raise();
                        }
                    }

                    // Mark frame complete unless presentation was skipped due to all slots being held.
                    frame_visually_complete = rendered && !present_skipped_buffers_held;
                }

                #[cfg(not(feature = "cpurender"))]
                {
                    if cpu_state.acquire_slot().is_some() {
                        cpu_state.draw_blue();
                        let (w, h) = (cpu_state.width, cpu_state.height);
                        cpu_state.damage_rects.push((0, 0, w, h));
                    } else {
                        self.needs_redraw.raise();
                    }
                }

                unsafe {
                    let surface_version =
                        (self.wayland.wl_proxy_get_version)(self.surface as *mut defines::wl_proxy);
                    // Attach only when something was drawn/damaged — attaching
                    // is what marks the buffer busy.
                    if !cpu_state.damage_rects.is_empty() {
                        (self.wayland.wl_surface_attach)(
                            self.surface,
                            cpu_state.active_buffer(),
                            0,
                            0,
                        );
                        *cpu_state.slots[cpu_state.active].busy = true;
                        // The idle clock of the spare-buffer release.
                        cpu_state.last_attach = std::time::Instant::now();
                        surface_committed = true;
                        // Mark display list initialized after first CPU commit so later frames use incremental damage.
                        self.common.display_list_initialized = true;
                        if fractional {
                            // Fractional path keeps `buffer_scale = 1` and maps physical -> logical via viewport.
                            if surface_version >= 3 {
                                (self.wayland.wl_surface_set_buffer_scale)(self.surface, 1);
                            }
                            if let Some(vp) = self.viewport {
                                wp_viewport_set_destination(
                                    &self.wayland,
                                    vp,
                                    logical_w,
                                    logical_h,
                                );
                            }
                        } else if surface_version >= 3 && cpu_state.scale > 1 {
                            // HiDPI: tell the compositor the buffer is scale×
                            // the surface size (v3+). Without this a
                            // physical-sized buffer displays scale× too large.
                            (self.wayland.wl_surface_set_buffer_scale)(
                                self.surface,
                                cpu_state.scale,
                            );
                        }
                    }
                    // Submit per-rect buffer damage (`damage_buffer` on v4+, scaled surface coords otherwise).
                    let scale = cpu_state.scale.max(1);
                    for (dx, dy, dw, dh) in cpu_state.damage_rects.drain(..) {
                        if surface_version >= 4 {
                            (self.wayland.wl_surface_damage_buffer)(self.surface, dx, dy, dw, dh);
                        } else {
                            let x0 = dx.div_euclid(scale);
                            let y0 = dy.div_euclid(scale);
                            let x1 = (dx + dw + scale - 1).div_euclid(scale);
                            let y1 = (dy + dh + scale - 1).div_euclid(scale);
                            (self.wayland.wl_surface_damage)(
                                self.surface,
                                x0,
                                y0,
                                x1 - x0,
                                y1 - y0,
                            );
                        }
                    }
                }
            }
            RenderMode::Cpu(None) => {
                // CPU fallback not yet initialized - initialize it now if we have shm
                if !self.shm.is_null() {
                    let width = self.common.current_window_state().size.dimensions.width as i32;
                    let height = self.common.current_window_state().size.dimensions.height as i32;
                    let (buf_w, buf_h, scale) = self.cpu_buffer_spec(width, height);
                    match CpuFallbackState::new(
                        &self.wayland,
                        self.shm,
                        buf_w,
                        buf_h,
                        scale,
                        self.resources.app_shared.settings(),
                    ) {
                        Ok(cpu_state) => {
                            self.render_mode = RenderMode::Cpu(Some(cpu_state));
                            self.os_present_requested = true; // fresh buffer
                            log_info!(
                                LogCategory::Rendering,
                                "[Wayland] CPU fallback initialized: {}x{}",
                                width,
                                height
                            );
                        }
                        Err(e) => {
                            log_error!(
                                LogCategory::Rendering,
                                "[Wayland] Failed to initialize CPU fallback: {:?}",
                                e
                            );
                        }
                    }
                }
            }
        }

        // Skip arming `wl_surface.frame` when no buffer was committed
        // so the latch cannot stall waiting for a `done` that will never arrive.
        if !surface_committed {
            if frame_visually_complete {
                // Frame rendered cleanly with empty damage: retire observed requests by epoch.
                self.common
                    .clear_regeneration_unless_reraised(regen_epoch_seen);
                self.needs_redraw.retire_unless_reraised(redraw_epoch_seen);
                log_debug!(
                    LogCategory::Rendering,
                    "[Wayland] frame rendered with no visual change — nothing committed, requests \
                     retired, frame callback not armed",
                );
            } else {
                log_warn!(
                    LogCategory::Rendering,
                    "[Wayland] frame produced no buffer commit (lazy CPU alloc, both shm buffers \
                     held, or no renderer) — requests stay raised; not arming the frame callback, \
                     so the next frame is not blocked waiting for a `done` that cannot come",
                );
            }
            return;
        }

        // The startup timeline (`AZ_STARTUP=1`): a buffer reached the compositor, the first present.
        self.common.app.startup().mark_first_present(|| String::from("wayland"));

        // `AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER=1`: request exit once a buffer has
        // actually been attached, damaged, and committed.
        if self.common.app.settings().shell.exit_after_first_frame {
            log_info!(
                LogCategory::Rendering,
                "[Wayland] AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER: a buffer was committed to the \
                 compositor, requesting close",
            );
            // Request close via the flag rather than calling `self.close()` mid-frame,
            // letting the run loop tear down GL/WebRender safely at loop level.
            self.snapshot_window_state_baseline("wayland.exit_after_frame_render");
            self.common
                .update_window_state(event::WindowStateSource::App, |ws| {
                    ws.flags.close_requested = true;
                });
            let _ = self.process_window_events(0);
            // A synthetic shutdown, so it is announced but not refusable.
            self.common
                .update_window_state(event::WindowStateSource::App, |ws| {
                    ws.flags.close_requested = true;
                });
            return;
        }
        // Request `wl_surface.frame` and commit to schedule the VSync callback.
        // Note: on the GPU path this issues a commit after `eglSwapBuffers`; safe
        // because `eglSwapInterval(0)` disables Mesa's internal swap throttling, though
        // moving `wl_surface_frame` before the swap would avoid the extra commit.
        unsafe {
            let frame_callback = (self.wayland.wl_surface_frame)(self.surface);
            // Use a `'static` listener because `wl_proxy_add_listener` stores the pointer without copying.
            static FRAME_CALLBACK_LISTENER: defines::wl_callback_listener =
                defines::wl_callback_listener {
                    done: frame_done_callback,
                };
            (self.wayland.wl_callback_add_listener)(
                frame_callback,
                &FRAME_CALLBACK_LISTENER,
                self as *mut _ as *mut _,
            );
        }
        // A shaped window: the input region rides on this commit.
        if let Some(rects) = self.cpu_backend.take_changed_shape() {
            self.apply_window_shape(&rects);
        }
        unsafe {
            (self.wayland.wl_surface_commit)(self.surface);
        }

        // Retire only the request epochs seen at the start of this frame so mid-frame requests survive.
        self.common
            .clear_regeneration_unless_reraised(regen_epoch_seen);
        self.needs_redraw.retire_unless_reraised(redraw_epoch_seen);

        // Arm `frame_callback_pending` before re-arming fade/animation redraws because
        // `request_redraw` calls `generate_frame_if_needed()` synchronously on Wayland.
        self.frame_callback_pending = true;
        self.frame_callback_armed_at = Some(std::time::Instant::now());

        // Schedule another frame while any scrollbar fade or layout animation remains active.
        let needs_anim_frame = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.gpu_state_manager.frames_owed() || lw.needs_animation_frame())
            .unwrap_or(false);
        if needs_anim_frame {
            self.request_redraw();
        }

        // Only a pass that actually put content on the surface is a frame;
        // the early bails above return before here.
        if surface_committed {
            log_debug!(
                LogCategory::Window,
                "[Wayland] generate_frame {}x{} took={:.2}ms",
                self.common.current_window_state().size.dimensions.width as u32,
                self.common.current_window_state().size.dimensions.height as u32,
                frame_started.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    /// Set the mouse cursor for this window
    fn set_cursor(&mut self, cursor_type: azul_core::window::MouseCursorType) {
        self.set_cursor_for(azul_core::window::PRIMARY_POINTER_SEAT, cursor_type);
    }

    /// Set the cursor shape for `seat_id` using its own `wl_pointer`, enter
    /// serial, and cursor surface (Wayland hides cursors until answered after `enter`).
    fn set_cursor_for(&mut self, seat_id: u64, cursor_type: azul_core::window::MouseCursorType) {
        // Only proceed if we have cursor functions loaded
        let cursor_theme_load = match self.wayland.wl_cursor_theme_load {
            Some(f) => f,
            None => return, // Cursor library not available
        };
        let cursor_theme_get = match self.wayland.wl_cursor_theme_get_cursor {
            Some(f) => f,
            None => return,
        };
        let cursor_image_get_buffer = match self.wayland.wl_cursor_image_get_buffer {
            Some(f) => f,
            None => return,
        };
        let pointer_set_cursor = match self.wayland.wl_pointer_set_cursor {
            Some(f) => f,
            None => return,
        };

        // Resolve the `wl_pointer` and last enter serial for the target seat.
        let (pointer, serial): (*mut defines::wl_pointer, u32) =
            if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
                (self.pointer_state.pointer, self.pointer_state.serial)
            } else {
                let Some(seat) = self
                    .seats
                    .iter()
                    .find(|(id, _)| *id == seat_id)
                    .map(|(_, e)| e.seat)
                else {
                    return;
                };
                let Some(p) = self.seats.pointer_of(seat) else {
                    return;
                };
                let Some(serial) = self.seat_serials.get(&seat_id).copied() else {
                    return;
                };
                (p.cast(), serial)
            };
        if pointer.is_null() {
            return;
        }

        // Load cursor theme once if not already loaded
        if self.pointer_state.cursor_theme.is_null() {
            self.pointer_state.cursor_theme = unsafe {
                cursor_theme_load(
                    std::ptr::null(), // Use default theme name
                    24,               // Cursor size
                    self.shm,         // Shared memory object
                )
            };
            if self.pointer_state.cursor_theme.is_null() {
                return; // Failed to load theme
            }
        }

        // Map MouseCursorType to Wayland cursor name
        let cursor_name = match cursor_type {
            azul_core::window::MouseCursorType::Default
            | azul_core::window::MouseCursorType::Arrow => "default",
            azul_core::window::MouseCursorType::Hand => "pointer",
            azul_core::window::MouseCursorType::Crosshair => "crosshair",
            azul_core::window::MouseCursorType::Text => "text",
            azul_core::window::MouseCursorType::Move => "move",
            azul_core::window::MouseCursorType::Wait => "wait",
            azul_core::window::MouseCursorType::Progress => "progress",
            azul_core::window::MouseCursorType::NotAllowed
            | azul_core::window::MouseCursorType::NoDrop => "not-allowed",
            azul_core::window::MouseCursorType::Help => "help",
            azul_core::window::MouseCursorType::ContextMenu => "context-menu",
            azul_core::window::MouseCursorType::Cell => "cell",
            azul_core::window::MouseCursorType::VerticalText => "vertical-text",
            azul_core::window::MouseCursorType::Alias => "alias",
            azul_core::window::MouseCursorType::Copy => "copy",
            azul_core::window::MouseCursorType::Grab => "grab",
            azul_core::window::MouseCursorType::Grabbing => "grabbing",
            azul_core::window::MouseCursorType::AllScroll => "all-scroll",
            azul_core::window::MouseCursorType::ZoomIn => "zoom-in",
            azul_core::window::MouseCursorType::ZoomOut => "zoom-out",
            azul_core::window::MouseCursorType::EResize => "e-resize",
            azul_core::window::MouseCursorType::NResize => "n-resize",
            azul_core::window::MouseCursorType::NeResize => "ne-resize",
            azul_core::window::MouseCursorType::NwResize => "nw-resize",
            azul_core::window::MouseCursorType::SResize => "s-resize",
            azul_core::window::MouseCursorType::SeResize => "se-resize",
            azul_core::window::MouseCursorType::SwResize => "sw-resize",
            azul_core::window::MouseCursorType::WResize => "w-resize",
            azul_core::window::MouseCursorType::EwResize => "ew-resize",
            azul_core::window::MouseCursorType::NsResize => "ns-resize",
            azul_core::window::MouseCursorType::NeswResize => "nesw-resize",
            azul_core::window::MouseCursorType::NwseResize => "nwse-resize",
            azul_core::window::MouseCursorType::ColResize => "col-resize",
            azul_core::window::MouseCursorType::RowResize => "row-resize",
        };

        // Get cursor from theme
        let cursor_name_cstr = match std::ffi::CString::new(cursor_name) {
            Ok(s) => s,
            Err(_) => return,
        };
        let cursor =
            unsafe { cursor_theme_get(self.pointer_state.cursor_theme, cursor_name_cstr.as_ptr()) };
        if cursor.is_null() {
            return; // Cursor not found in theme
        }

        // Get first image from cursor
        let cursor_struct = unsafe { &*cursor };
        if cursor_struct.image_count == 0 || cursor_struct.images.is_null() {
            return;
        }
        let image = unsafe { *cursor_struct.images };
        if image.is_null() {
            return;
        }

        // Get buffer from image
        let buffer = unsafe { cursor_image_get_buffer(image) };
        if buffer.is_null() {
            return;
        }

        // Lazily create and reuse a dedicated cursor `wl_surface` for this seat.
        let cursor_surface = if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            if self.pointer_state.cursor_surface.is_null() {
                self.pointer_state.cursor_surface =
                    unsafe { (self.wayland.wl_compositor_create_surface)(self.compositor) };
            }
            self.pointer_state.cursor_surface
        } else {
            let existing = self.seat_cursor_surfaces.get(&seat_id).copied();
            match existing {
                Some(sf) if !sf.is_null() => sf,
                _ => {
                    let sf =
                        unsafe { (self.wayland.wl_compositor_create_surface)(self.compositor) };
                    if !sf.is_null() {
                        self.seat_cursor_surfaces.insert(seat_id, sf);
                    }
                    sf
                }
            }
        };
        if cursor_surface.is_null() {
            return;
        }

        // Attach buffer to cursor surface and commit
        unsafe {
            (self.wayland.wl_surface_attach)(cursor_surface, buffer, 0, 0);
            (self.wayland.wl_surface_damage)(cursor_surface, 0, 0, i32::MAX, i32::MAX);
            (self.wayland.wl_surface_commit)(cursor_surface);
        }

        // Set cursor on pointer
        let image_struct = unsafe { &*image };
        unsafe {
            pointer_set_cursor(
                pointer,
                serial,
                cursor_surface,
                image_struct.hotspot_x as i32,
                image_struct.hotspot_y as i32,
            );
        }

        // No need to destroy cursor_surface - it's reused for the next cursor change
    }
}

/// Wayland frame callback - called when compositor is ready for next frame
extern "C" fn frame_done_callback(
    data: *mut std::ffi::c_void,
    callback: *mut defines::wl_callback,
    _callback_data: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.frame_callback_pending = false;
    window.frame_callback_armed_at = None;

    // Destroy the one-shot `wl_callback` proxy once `done` arrives to avoid leaking proxies per frame.
    if !callback.is_null() {
        unsafe {
            (window.wayland.wl_proxy_destroy)(callback as _);
        }
    }

    // Flush another frame if regeneration, resize relayout, redraw, or
    // queued VirtualView re-renders remain pending.
    let vview_pending = window
        .common
        .layout_window
        .as_ref()
        .map(|lw| !lw.pending_virtual_view_updates.is_empty())
        .unwrap_or(false);
    if window.common.regeneration_pending()
        || window.common.relayout_only_pending()
        || window.common.resize_relayout_pending()
        || window.needs_redraw.pending()
        || vview_pending
    {
        window.generate_frame_if_needed();
    }
}

impl Drop for WaylandWindow {
    fn drop(&mut self) {
        // Teardown order invariants:
        // 1. Release WebRender/GL shaders (`release_gpu_in_own_context`) while this window's EGL context is current.
        // 2. Replace `render_mode` before destroying `surface` or disconnecting `display` (struct fields drop after `Drop::drop`).
        // 3. Restore the previous thread EGL binding afterward.
        // Note: do not walk `listener_proxies` here; those proxies are destroyed explicitly below.
        let binding = self.egl_binding();
        self.release_gpu_in_own_context();

        drop(std::mem::replace(
            &mut self.render_mode,
            RenderMode::Cpu(None),
        ));
        if let Some((binding, egl, closing)) = binding {
            binding.restore_unless(&egl, closing);
        }

        // Close all timerfd's
        for (_timer_id, fd) in std::mem::take(&mut self.timer_fds) {
            unsafe {
                libc::close(fd);
            }
        }
        if self.key_repeat_fd >= 0 {
            unsafe {
                libc::close(self.key_repeat_fd);
            }
        }

        unsafe {
            // Destroy any held clipboard `wl_data_offer` before disconnecting
            // (offers are not tracked in `listener_proxies`).
            if !self.clipboard_offer.is_null() {
                events::destroy_data_offer_for_teardown(self, self.clipboard_offer);
                self.clipboard_offer = std::ptr::null_mut();
            }
            // Hand off owned clipboard data to another open window before closing
            // this connection (Wayland has no ICCCM SAVE_TARGETS).
            clipboard::hand_off_selection(self.surface as u64);
            // Destroy any held primary-selection offer while the display is still connected.
            if !self.primary_selection_offer.is_null() {
                events::destroy_primary_offer(self, self.primary_selection_offer);
                self.primary_selection_offer = std::ptr::null_mut();
            }

            // Clean up text-input v3 resources
            if let Some(text_input) = self.text_input.take() {
                (self.wayland.wl_proxy_destroy)(text_input as _);
            }
            for (_, text_input) in std::mem::take(&mut self.seat_text_inputs) {
                (self.wayland.wl_proxy_destroy)(text_input as _);
            }
            if let Some(manager) = self.text_input_manager.take() {
                (self.wayland.wl_proxy_destroy)(manager as _);
            }

            // Clean up KDE blur resources
            if let Some(blur) = self.current_blur.take() {
                (self.wayland.wl_proxy_destroy)(blur as _);
            }
            if let Some(blur_manager) = self.blur_manager.take() {
                (self.wayland.wl_proxy_destroy)(blur_manager as _);
            }

            // Clean up fractional-scale / viewporter resources
            if let Some(vp) = self.viewport.take() {
                wp_viewport_destroy(&self.wayland, vp);
            }
            if let Some(fs) = self.fractional_scale.take() {
                (self.wayland.wl_proxy_destroy)(fs as _);
            }
            if let Some(vpr) = self.viewporter.take() {
                (self.wayland.wl_proxy_destroy)(vpr as _);
            }
            if let Some(mgr) = self.fractional_scale_manager.take() {
                (self.wayland.wl_proxy_destroy)(mgr as _);
            }

            // Clean up xdg-decoration resources
            if let Some(deco) = self.toplevel_decoration.take() {
                (self.wayland.wl_proxy_destroy)(deco as _);
            }
            if let Some(deco_manager) = self.decoration_manager.take() {
                (self.wayland.wl_proxy_destroy)(deco_manager as _);
            }
            self.end_export();
            if let Some(activation) = self.xdg_activation.take() {
                (self.wayland.wl_proxy_destroy)(activation as _);
            }

            // Clean up cursor resources
            if !self.pointer_state.cursor_surface.is_null() {
                (self.wayland.wl_proxy_destroy)(self.pointer_state.cursor_surface as _);
                self.pointer_state.cursor_surface = std::ptr::null_mut();
            }
            if !self.pointer_state.cursor_theme.is_null() {
                if let Some(destroy_fn) = self.wayland.wl_cursor_theme_destroy {
                    destroy_fn(self.pointer_state.cursor_theme);
                }
                self.pointer_state.cursor_theme = std::ptr::null_mut();
            }

            // Clean up window surfaces
            if !self.xdg_toplevel.is_null() {
                (self.wayland.wl_proxy_destroy)(self.xdg_toplevel as _);
            }
            if !self.xdg_surface.is_null() {
                (self.wayland.wl_proxy_destroy)(self.xdg_surface as _);
            }
            if !self.surface.is_null() {
                (self.wayland.wl_proxy_destroy)(self.surface as _);
            }
            if !self.event_queue.is_null() {
                (self.wayland.wl_event_queue_destroy)(self.event_queue);
            }
            if !self.display.is_null() {
                (self.wayland.wl_display_disconnect)(self.display);
            }
        }
    }
}

// wp-viewporter marshal helpers (transmute `wl_proxy_marshal[_constructor]` with interface tables from `defines.rs`).

/// `wp_viewporter.get_viewport` (opcode 1, "no"): one wp_viewport per
/// wl_surface. Returns None if the request failed.
unsafe fn wp_viewporter_get_viewport(
    wayland: &Wayland,
    viewporter: *mut defines::wp_viewporter,
    surface: *mut defines::wl_surface,
) -> Option<*mut defines::wp_viewport> {
    if viewporter.is_null() || surface.is_null() {
        return None;
    }
    type GetViewportCtor = unsafe extern "C" fn(
        *mut defines::wl_proxy,
        u32,
        *const defines::wl_interface,
        *mut c_void,
        *mut defines::wl_surface,
    ) -> *mut defines::wl_proxy;
    let f: GetViewportCtor = std::mem::transmute(wayland.wl_proxy_marshal_constructor);
    let vp = f(
        viewporter as *mut defines::wl_proxy,
        1, // opcode 1 = get_viewport (opcode 0 is `destroy`!)
        defines::get_wp_viewport_interface(),
        std::ptr::null_mut(), // NULL new_id placeholder ("n" arg)
        surface,
    );
    if vp.is_null() {
        None
    } else {
        Some(vp as *mut defines::wp_viewport)
    }
}

/// `wp_viewport.set_destination(width, height)` (opcode 2, "ii"): set the
/// surface destination size in logical coordinates for the next commit.
unsafe fn wp_viewport_set_destination(
    wayland: &Wayland,
    viewport: *mut defines::wp_viewport,
    logical_w: i32,
    logical_h: i32,
) {
    if viewport.is_null() || logical_w <= 0 || logical_h <= 0 {
        return; // 0/negative destination is a protocol error
    }
    type SetDestFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32, i32, i32);
    let f: SetDestFn = std::mem::transmute(wayland.wl_proxy_marshal);
    f(viewport as *mut defines::wl_proxy, 2, logical_w, logical_h);
}

/// `wp_viewport.destroy` (opcode 0, "") + proxy teardown.
unsafe fn wp_viewport_destroy(wayland: &Wayland, viewport: *mut defines::wp_viewport) {
    if viewport.is_null() {
        return;
    }
    type DestroyFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
    let f: DestroyFn = std::mem::transmute(wayland.wl_proxy_marshal);
    f(viewport as *mut defines::wl_proxy, 0);
    (wayland.wl_proxy_destroy)(viewport as *mut _);
}

/// Select which slot of a two-slot `wl_shm` pool the next paint may write into.
///
/// Prefers the current `active` slot when not `busy`; returns `None` if the
/// compositor still holds both slots (awaiting `wl_buffer.release`).
pub(crate) fn next_writable_slot(active: usize, busy: [bool; 2]) -> Option<usize> {
    // The one law lives in shm.rs (`plan_slot`, which also knows buffers an
    // idle window gave back); a pool that never releases one is this.
    match shm::plan_slot(active, busy, [false, false]) {
        shm::SlotPlan::Use(slot) => Some(slot),
        shm::SlotPlan::Recreate(_) | shm::SlotPlan::Wait => None,
    }
}

/// Select a writable shm slot for a popup repaint, enforcing the same compositor-ownership rule.
pub(crate) fn popup_paint_slot(active: usize, busy: [bool; 2]) -> Option<usize> {
    // Delegate to `next_writable_slot` so popup repaints never overwrite a compositor-held buffer.
    next_writable_slot(active, busy)
}

/// One `wl_buffer` of a slot of a `CpuFallbackState` pool, with the release
/// listener writing into the slot's `busy` flag - the ONE constructor for the
/// pool's creation and for re-creating a slot an idle window gave back.
#[allow(clippy::too_many_arguments)]
fn create_slot_buffer(
    wayland: &Wayland,
    pool: *mut defines::wl_shm_pool,
    offset: usize,
    width: i32,
    height: i32,
    stride: i32,
    format: u32,
    busy: *mut bool,
) -> *mut defines::wl_buffer {
    unsafe {
        let buffer = (wayland.wl_shm_pool_create_buffer)(
            pool,
            offset as i32,
            width,
            height,
            stride,
            format,
        );
        if !buffer.is_null() {
            *busy = false;
            (wayland.wl_buffer_add_listener)(
                buffer,
                &WL_BUFFER_RELEASE_LISTENER,
                busy as *mut c_void,
            );
        }
        buffer
    }
}

impl CpuFallbackState {
    /// Create a double-buffered shm pool at physical pixel size `(physical_width, physical_height)`
    /// with `wl_surface.set_buffer_scale` value `scale` (`1` under fractional viewport scaling).
    fn new(
        wayland: &Rc<Wayland>,
        shm: *mut wl_shm,
        physical_width: i32,
        physical_height: i32,
        scale: i32,
        settings: &AppSettings,
    ) -> Result<Self, WindowError> {
        let linux = &settings.linux;
        let native_backbuffer = settings.shell.native_backbuffer;
        let scale = scale.max(1);
        let width = physical_width.max(1);
        let height = physical_height.max(1);
        // Allocate two page-aligned slots in one `F_SEAL_SHRINK` memfd with
        // 256-byte row pitch so compositors can zero-copy import via udmabuf.
        let page = shm::page_size();
        let layout = shm::pool_layout(width, height, 2, page).ok_or_else(|| {
            WindowError::PlatformError(format!("shm pool for {width}x{height} exceeds 2 GiB"))
        })?;
        let stride = layout.stride;
        let size = layout.pool_bytes as i32;

        let fd = shm::create_shm_file("azul-fb", layout.pool_bytes)
            .map_err(|e| WindowError::PlatformError(e.into()))?;

        let data = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                layout.pool_bytes,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };

        if data == libc::MAP_FAILED {
            unsafe { libc::close(fd) };
            return Err(WindowError::PlatformError("mmap failed".into()));
        }

        // Create the pool before closing the fd; Wayland needs it open.
        let pool = unsafe { (wayland.wl_shm_create_pool)(shm, fd, size) };
        // Prefer `ABGR8888` (matches CPU renderer RGBA output order); fall back
        // to `ARGB8888` (requires R<->B swizzle).
        let format = if SHM_ABGR8888_ADVERTISED.load(core::sync::atomic::Ordering::Relaxed)
            && native_backbuffer
        {
            WL_SHM_FORMAT_ABGR8888
        } else {
            WL_SHM_FORMAT_ARGB8888
        };
        let make_slot = |idx: usize| -> ShmSlot {
            let offset = layout.offset_of(idx);
            let busy = Box::into_raw(Box::new(false));
            let buffer = create_slot_buffer(
                wayland, pool, offset, width, height, stride, format, busy,
            );
            ShmSlot {
                buffer,
                offset,
                busy,
                stale: Vec::new(),
                // A fresh slot has undefined content: full copy on first use.
                stale_overflow: true,
                valid: false,
                released: false,
            }
        };

        POOLS_CREATED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        // Whether a udmabuf-capable compositor can sample these buffers in
        // place: the import rule (layout + the seals the file really got) and
        // the 256-byte pitch every common GPU samples (widths % 64 == 0).
        let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
        let importable = (0..2).all(|i| {
            shm::udmabuf_importable(
                layout.offset_of(i),
                stride,
                height,
                page,
                layout.pool_bytes,
                seals,
            )
        });
        wl_trace!(
            linux.wl_trace,
            "shm pool CREATE pool={pool:p} {width}x{height} stride={stride} scale={scale} \
             bytes={size} fd={fd} fmt={} udmabuf={} pitch256={} — {}",
            if format == WL_SHM_FORMAT_ABGR8888 {
                "ABGR(native)"
            } else {
                "ARGB(legacy)"
            },
            if importable { "yes" } else { "no" },
            if stride % 256 == 0 { "yes" } else { "no" },
            pool_census()
        );
        log_debug!(
            LogCategory::Rendering,
            "[native-bb] shm pool {}x{}: {}",
            width,
            height,
            if format == WL_SHM_FORMAT_ABGR8888 {
                "ABGR8888 — renderer targets the slot directly"
            } else if !native_backbuffer {
                "ARGB8888 (AZ_NATIVE_BACKBUFFER=0)"
            } else {
                "ARGB8888 + commit-swizzle — renderer targets the slot; damage rects converted in \
                 place (ABGR8888 not advertised at 8-bit)"
            }
        );

        Ok(Self {
            wayland: wayland.clone(),
            pool,
            slots: [make_slot(0), make_slot(1)],
            active: 0,
            data: data as *mut u8,
            pool_size: layout.pool_bytes,
            width,
            height,
            stride,
            scale,
            format,
            fd, // Keep fd open - will be closed in Drop
            slot_bytes: layout.slot_bytes,
            last_attach: std::time::Instant::now(),
            damage_rects: Vec::new(),
            wl_trace: linux.wl_trace,
            bb_debug: linux.bb_debug,
            native_backbuffer,
        })
    }

    /// Acquire a free shm slot via `shm::plan_slot` (re-creating an idle-released
    /// slot if needed), or return `None` when both slots are compositor-held.
    fn acquire_slot(&mut self) -> Option<usize> {
        let slot = match shm::plan_slot(self.active, self.busy_flags(), self.released_flags()) {
            shm::SlotPlan::Use(slot) => slot,
            shm::SlotPlan::Recreate(slot) => {
                if !self.recreate_slot(slot) {
                    return None;
                }
                slot
            }
            shm::SlotPlan::Wait => return None,
        };
        self.active = slot;
        Some(slot)
    }

    /// Which slots an idle window gave back (`ShmSlot::released`).
    fn released_flags(&self) -> [bool; 2] {
        [self.slots[0].released, self.slots[1].released]
    }

    /// Release an idle spare slot by destroying its `wl_buffer` and punching
    /// its memfd pages (`shm::idle_spare`); bytes are undefined until caught up.
    fn release_slot(&mut self, slot: usize) {
        let s = &mut self.slots[slot];
        if s.released || s.buffer.is_null() {
            return;
        }
        unsafe {
            (self.wayland.wl_buffer_destroy)(s.buffer);
            // The proxy is gone: no release event can fire into the flag.
            *s.busy = false;
            // Reclaim resident pages while keeping file size unchanged (compatible with `F_SEAL_SHRINK`).
            let _ = libc::fallocate(
                self.fd,
                libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE,
                s.offset as libc::off_t,
                self.slot_bytes as libc::off_t,
            );
        }
        s.buffer = std::ptr::null_mut();
        s.released = true;
        s.valid = false;
        s.stale.clear();
        s.stale_overflow = true;
        wl_trace!(
            self.wl_trace,
            "shm pool slot {slot} RELEASED (idle) - {} bytes punched out",
            self.slot_bytes
        );
    }

    /// Re-create a `wl_buffer` for an idle-released slot (marked `valid = false`
    /// until caught up or full-repainted); returns `false` on allocation failure.
    fn recreate_slot(&mut self, slot: usize) -> bool {
        let buffer = create_slot_buffer(
            &self.wayland,
            self.pool,
            self.slots[slot].offset,
            self.width,
            self.height,
            self.stride,
            self.format,
            self.slots[slot].busy,
        );
        if buffer.is_null() {
            return false;
        }
        let s = &mut self.slots[slot];
        s.buffer = buffer;
        s.released = false;
        s.valid = false;
        s.stale.clear();
        s.stale_overflow = true;
        wl_trace!(self.wl_trace, "shm pool slot {slot} RE-CREATED on demand");
        true
    }

    /// Release the spare buffer slot once idle for `shm::SPARE_IDLE_RELEASE`,
    /// returning the remaining duration until the next check if any.
    fn release_idle_spare(&mut self, now: std::time::Instant) -> Option<std::time::Duration> {
        let idle_for = now.saturating_duration_since(self.last_attach);
        match shm::idle_spare(self.active, self.busy_flags(), self.released_flags(), idle_for) {
            shm::IdleSpare::Release(slot) => {
                self.release_slot(slot);
                None
            }
            shm::IdleSpare::WakeIn(left) => Some(left),
            shm::IdleSpare::Nothing => None,
        }
    }

    /// The compositor's holds on the two slots: `busy[i]` is slot `i`'s
    /// `wl_buffer.release` flag, `true` while the compositor still owns it.
    fn busy_flags(&self) -> [bool; 2] {
        unsafe { [*self.slots[0].busy, *self.slots[1].busy] }
    }

    /// The buffer that will be (or was last) attached.
    fn active_buffer(&self) -> *mut defines::wl_buffer {
        self.slots[self.active].buffer
    }

    /// Mutable pixels of `slot` (ARGB8888, physical px).
    fn slot_buffer_mut(&mut self, slot: usize) -> &mut [u8] {
        let buf_bytes = (self.stride * self.height) as usize;
        let off = self.slots[slot].offset;
        unsafe { std::slice::from_raw_parts_mut(self.data.add(off), buf_bytes) }
    }

    /// Return a mutable pixel slice for the active buffer slot.
    fn pixel_buffer_mut(&mut self) -> &mut [u8] {
        self.slot_buffer_mut(self.active)
    }

    /// Return whether the pool uses `ABGR8888` (matching the CPU renderer's byte order).
    fn is_native(&self) -> bool {
        self.format == WL_SHM_FORMAT_ABGR8888
    }

    /// Return whether native rendering writes into an `ARGB8888` pool,
    /// requiring in-place R<->B swizzling of written damage rects at commit.
    fn needs_commit_swizzle(&self) -> bool {
        self.format == WL_SHM_FORMAT_ARGB8888 && self.native_backbuffer
    }

    /// One row of a slot in pixels, the 256-byte padding included (shm.rs) -
    /// the width of the renderer's view of a slot. `>= self.width`.
    fn pitch_px(&self) -> u32 {
        (self.stride.max(0) as usize / shm::BYTES_PER_PIXEL) as u32
    }

    /// Raw pointer to `slot`'s first pixel inside the pool mapping.
    fn slot_ptr(&mut self, slot: usize) -> *mut u8 {
        unsafe { self.data.add(self.slots[slot].offset) }
    }

    /// Copy stale damage regions from the sibling slot into `slot` so
    /// incremental rendering starts from the previous frame (reading an
    /// attached slot is valid; only writes violate the protocol).
    fn catch_up_slot(&mut self, slot: usize) {
        let other = 1 - slot;
        if self.bb_debug {
            eprintln!(
                "[bb] catch_up slot={} valid={} overflow={} stale={:?} other_valid={}",
                slot,
                self.slots[slot].valid,
                self.slots[slot].stale_overflow,
                self.slots[slot].stale.iter().take(4).collect::<Vec<_>>(),
                self.slots[other].valid,
            );
        }
        if self.slots[slot].stale_overflow {
            if self.slots[other].valid {
                let buf_bytes = (self.stride * self.height) as usize;
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        self.data.add(self.slots[other].offset),
                        self.data.add(self.slots[slot].offset),
                        buf_bytes,
                    );
                }
                self.slots[slot].valid = true;
                self.slots[slot].stale.clear();
                self.slots[slot].stale_overflow = false;
            }
            // Fresh pool with no valid sibling: leave `valid = false` so the next render paints full-frame.
            return;
        }
        let stride = self.stride.max(0) as usize;
        let (w, h) = (self.width.max(0), self.height.max(0));
        let stale = std::mem::take(&mut self.slots[slot].stale);
        for (x, y, rw, rh) in &stale {
            let x0 = (*x).clamp(0, w) as usize;
            let y0 = (*y).clamp(0, h) as usize;
            let x1 = x.saturating_add(*rw).clamp(0, w) as usize;
            let y1 = y.saturating_add(*rh).clamp(0, h) as usize;
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let n = (x1 - x0) * 4;
            for row in y0..y1 {
                let off = row * stride + x0 * 4;
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        self.data.add(self.slots[other].offset + off),
                        self.data.add(self.slots[slot].offset + off),
                        n,
                    );
                }
            }
        }
    }

    fn draw_blue(&mut self) {
        let native = self.is_native();
        let slice = self.pixel_buffer_mut();
        for chunk in slice.chunks_exact_mut(4) {
            if native {
                chunk[0] = 0x00; // R
                chunk[1] = 0x00; // G
                chunk[2] = 0xFF; // B
                chunk[3] = 0xFF; // A (ABGR pool: RGBA byte order)
            } else {
                chunk[0] = 0xFF; // Blue
                chunk[1] = 0x00; // Green
                chunk[2] = 0x00; // Red
                chunk[3] = 0xFF; // Alpha (ARGB format)
            }
        }
    }
}

impl Drop for CpuFallbackState {
    fn drop(&mut self) {
        POOLS_DESTROYED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        wl_trace!(
            self.wl_trace,
            "shm pool DESTROY pool={:p} {}x{} bytes={} — {}",
            self.pool,
            self.width,
            self.height,
            self.pool_size,
            pool_census()
        );
        unsafe {
            for slot in &mut self.slots {
                if !slot.buffer.is_null() {
                    (self.wayland.wl_buffer_destroy)(slot.buffer);
                }
                if !slot.busy.is_null() {
                    // The proxy is destroyed above, so no release event can
                    // fire into this flag afterwards.
                    drop(Box::from_raw(slot.busy));
                    slot.busy = std::ptr::null_mut();
                }
            }
            if !self.pool.is_null() {
                (self.wayland.wl_shm_pool_destroy)(self.pool);
            }
            if !self.data.is_null() {
                libc::munmap(self.data as *mut _, self.pool_size);
            }
            // Close fd after destroying pool; Wayland protocol requires it to stay open.
            if self.fd != -1 {
                libc::close(self.fd);
            }
        }
    }
}

// Helper methods for WaylandWindow to get display information
impl WaylandWindow {
    /// Resize the rendering surface to match compositor's requested size
    pub(super) fn resize_surface(&mut self, width: i32, height: i32) {
        // Physical buffer size + integer buffer scale (fractional-aware);
        // computed before the render_mode borrow below.
        let (buf_w, buf_h, scale) = self.cpu_buffer_spec(width, height);
        // Time shm pool / GL surface reallocation across configure-driven resizes.
        let t0 = std::time::Instant::now();
        match &mut self.render_mode {
            RenderMode::Gpu(gl_context, _gl_functions) => {
                gl_context.resize(&self.wayland, width, height);
            }
            RenderMode::Cpu(cpu_opt) => {
                if !self.shm.is_null() {
                    drop(cpu_opt.take());
                    match CpuFallbackState::new(
                        &self.wayland,
                        self.shm,
                        buf_w,
                        buf_h,
                        scale,
                        self.resources.app_shared.settings(),
                    ) {
                        Ok(new_state) => {
                            *cpu_opt = Some(new_state);
                            // Fresh buffer = undefined content: the next
                            // present must copy + damage the full frame.
                            self.os_present_requested = true;
                        }
                        Err(e) => {
                            // Print unconditionally to stderr since `log_error!` may be buffered by `debug-server`.
                            eprintln!("[WL] CPU buffer resize FAILED: {e:?}");
                            log_error!(
                                LogCategory::Rendering,
                                "[Wayland] CPU buffer resize failed: {:?}",
                                e
                            );
                        }
                    }
                }
            }
        }
        wl_trace!(
            self.resources.linux().wl_trace,
            "resize_surface logical={width}x{height} buffer={buf_w}x{buf_h} scale={scale} \
             took={:.2}ms — {}",
            t0.elapsed().as_secs_f64() * 1000.0,
            pool_census()
        );
    }

    /// Run expired timers and background thread callbacks, requesting a redraw if visual state changed.
    fn check_timers_and_threads(&mut self) {
        use super::super::common::event::PlatformWindow;
        if self.process_timers_and_threads() {
            self.needs_redraw.raise();
            self.generate_frame_if_needed();
        }

        // Adopt runtime light/dark theme changes signaled via `xdg-desktop-portal`
        // (`Settings.SettingChanged` on a background thread waking an eventfd).
        if let Some(new_style) = super::system_style::adopt_observed_theme(&mut self.common) {
            let _ = self.process_window_events(0);
            // Refresh theme-tinted system icons before relayout repaints with the new palette.
            super::system_icons::refresh_system_icons(
                &self.resources.icon_provider,
                &new_style,
                &self.resources.app_shared.settings().platform,
            );
            // Full rebuild or restyle, decided from what the app's `layout()`
            // declared it reads — see `PlatformWindow::adopt_system_style`.
            if self.adopt_system_style(new_style) {
                // The adoption raised the notice: the pass that tells the window's
                // `SystemStyleChanged` listeners (the one above ran before it).
                let _ = self.process_window_events(0);
            }
            self.needs_redraw.raise();
            self.generate_frame_if_needed();
        }

        // The desktop's accessibility settings (the text size, the contrast, the motion ...): what the watcher
        // thread found since the last turn. The adoption restyles, and the pass tells the window's listeners.
        if let Some(reported) = self.preference_watcher.newest() {
            if self.adopt_reported_preferences_and_tell(reported.preferences).is_some() {
                self.needs_redraw.raise();
                self.generate_frame_if_needed();
            }
            // Another accent or selection colour, or the answer that was not there at the start.
            match reported.palette {
                super::system_style::PaletteNews::Same => {}
                super::system_style::PaletteNews::Moved(style) => {
                    let style = super::system_style::in_the_language_of(&self.common, *style);
                    self.snapshot_window_state_baseline("linux.palette_moved");
                    if self.adopt_system_style(style) {
                        let _ = self.process_window_events(0); // drop: the window is drawn again below in any case
                        self.needs_redraw.raise();
                        self.generate_frame_if_needed();
                    }
                }
            }
        }
    }

    /// Returns the logical size of the window's surface.
    pub fn get_window_size_logical(&self) -> (i32, i32) {
        let size = self.common.current_window_state().size.get_logical_size();
        (size.width as i32, size.height as i32)
    }

    /// Returns the physical size of the window by applying the scale factor.
    pub fn get_window_size_physical(&self) -> (i32, i32) {
        let size = self.common.current_window_state().size.get_physical_size();
        (size.width as i32, size.height as i32)
    }

    /// Returns the DPI scale factor for the window.
    pub fn get_scale_factor(&self) -> f32 {
        self.common
            .current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get()
    }

    /// Calculate the current scale factor based on active outputs
    /// Returns the highest scale factor among all outputs the window is on
    pub fn calculate_current_scale_factor(&self) -> f32 {
        if self.current_outputs.is_empty() {
            return 1.0;
        }

        let mut max_scale = 1.0f32;
        for output_ptr in &self.current_outputs {
            if let Some(monitor_state) = self.known_outputs.iter().find(|m| m.proxy == *output_ptr)
            {
                max_scale = max_scale.max(monitor_state.scale as f32);
            }
        }

        max_scale
    }

    /// Return the current `DisplayInfo` matching active `wl_output` surfaces
    /// (first monitor if spanning multiple, or primary if uninitialized).
    pub fn get_current_monitor(&self) -> Option<crate::desktop::display::DisplayInfo> {
        let all_displays = crate::desktop::display::get_displays();

        if all_displays.is_empty() {
            return None;
        }

        // If we don't have any tracked outputs yet, return the primary display
        if self.current_outputs.is_empty() {
            return all_displays.into_iter().find(|d| d.is_primary);
        }

        // Try to match the first current output with our known outputs
        let current_output_ptr = self.current_outputs.first()?;

        // Find the index of this output in our known outputs list
        let output_index = self
            .known_outputs
            .iter()
            .position(|known| &known.proxy == current_output_ptr)?;

        // Return the display at that index, or the primary if out of range
        all_displays
            .get(output_index)
            .cloned()
            .or_else(|| all_displays.into_iter().find(|d| d.is_primary))
    }

    /// Return a stable `MonitorId` for the window's current monitor based on name, position, and size.
    pub fn get_current_monitor_id(&self) -> azul_core::window::MonitorId {
        if self.current_outputs.is_empty() {
            return azul_core::window::MonitorId::PRIMARY;
        }

        // Find the MonitorState for the first current output
        let current_output_ptr = self.current_outputs.first().copied();

        if let Some(ptr) = current_output_ptr {
            if let Some((index, monitor_state)) = self
                .known_outputs
                .iter()
                .enumerate()
                .find(|(_, m)| m.proxy == ptr)
            {
                return monitor_state.get_monitor_id(index);
            }
        }

        azul_core::window::MonitorId::PRIMARY
    }
}

// WaylandPopup Implementation

impl WaylandPopup {
    /// Create an `xdg_popup` positioned relative to `parent` via `xdg_positioner`
    /// using `placement` and `popup_size` (logical coordinates).
    pub fn new(
        parent: &WaylandWindow,
        placement: &azul_layout::placement::FloatingPlacement,
        popup_size: azul_core::geom::LogicalSize,
        options: WindowCreateOptions,
        on_surface: *mut defines::xdg_surface,
    ) -> Result<Self, String> {
        use crate::desktop::shell2::linux::wayland::defines::*;

        let wayland = parent.wayland.clone();
        let xkb = parent.xkb.clone();

        let current_window_state = FullWindowState {
            title: options.window_state.title.clone(),
            size: options.window_state.size,
            position: options.window_state.position,
            flags: options.window_state.flags,
            mode: parent.common.current_window_state().mode,
            debug_state: parent.common.current_window_state().debug_state,
            keyboard_state: azul_core::window::KeyboardState::default(),
            mouse_state: azul_core::window::MouseState::default(),
            touch_state: azul_core::window::TouchState::default(),
            ime_position: parent.common.current_window_state().ime_position,
            platform_specific_options: options.window_state.platform_specific_options.clone(),
            renderer_options: parent.common.current_window_state().renderer_options,
            background_color: options.window_state.background_color,
            layout_callback: options.window_state.layout_callback.clone(),
            monitor_id: parent.common.current_window_state().monitor_id,
            window_id: options.window_state.window_id.clone(),
            // The xdg_popup grab gives it the keyboard; report it focused so
            // the engine's focus-loss dismiss sees a true→false edge later.
            window_focused: true,
            active_route: azul_core::resources::OptionRouteMatch::None,
            pointer_seats: azul_core::window::PointerSeatVec::from_const_slice(&[]),
            keyboard_seats: azul_core::window::KeyboardSeatVec::from_const_slice(&[]),
        };
        // Share the parent's warmed font/image state when available; fall back to app-level managers.
        let mut layout_window = match parent.common.layout_window.as_ref() {
            Some(parent_lw) => {
                LayoutWindow::from_font_manager(parent_lw.font_manager.clone_shared())
            }
            None => crate::desktop::shell2::common::layout::layout_window_sharing_fonts(
                parent.resources.font_manager.as_ref(),
                &parent.resources.fc_cache,
            )
            .map_err(|e| format!("LayoutWindow::new failed: {e:?}"))?,
        };
        layout_window.routes = parent.resources.config.routes.clone();
        parent
            .resources
            .app_shared
            .seed_window(&mut layout_window, &parent.resources.config);
        layout_window.webviews.set_platform(super::webview::platform());
        // Seed with the parent window's image map so css-id / url("...")
        // images inside the popup resolve (whole-map seed at creation).
        if let Some(parent_lw) = parent.common.layout_window.as_ref() {
            layout_window.seed_image_id_map(parent_lw.image_id_map_snapshot());
            // The seeded images include the parent's material images, which
            // draw with the parent's renderer: the popup reads that one as
            // its own (the frames they drew, the wallpapers they reflect).
            layout_window.material_renderer = parent_lw.material_renderer.clone();
        }
        let mut common = event::CommonWindowState::new(
            current_window_state,
            options.mode,
            options.background_color_light,
            options.background_color_dark,
            parent.common.fc_cache.clone(),
            parent.resources.system_style.clone(),
            parent.common.app_data.clone(),
            parent.resources.undo_manager.clone(),
            parent.resources.app_shared.clone(),
        );
        common.set_layout_window(layout_window);
        common.cpu_hit_tester = Some(azul_layout::headless::CpuHitTester::new());
        common.gl_context_ptr = None.into();
        common.regen = crate::desktop::shell2::common::event::RegenerationState::idle_initial();
        // Route picked menu items to the parent's `MenuPicks` mailbox because submenus replace this popup.
        common.menu_picks = parent.common.menu_picks.clone();
        // Measure content-sized popups off-screen first because `xdg_positioner`
        // requires the final popup dimensions before mapping.
        let popup_size = if options.size_to_content {
            match measure_popup_content(&mut common, &parent.resources, popup_size) {
                Some(measured) => measured,
                None => popup_size,
            }
        } else {
            popup_size
        };
        common.update_unsynced_state(|ws| ws.size.dimensions = popup_size);

        // 1. Create xdg_positioner
        let positioner = unsafe { (wayland.xdg_wm_base_create_positioner)(parent.xdg_wm_base) };

        if positioner.is_null() {
            return Err("Failed to create xdg_positioner".to_string());
        }

        // 2. Configure positioner: the popup's measured size, its anchor on the
        //    parent surface and the rule the compositor places it by.
        configure_positioner(&wayland, positioner, placement, popup_size);

        // 3. Create wl_surface
        let surface = unsafe { (wayland.wl_compositor_create_surface)(parent.compositor) };

        if surface.is_null() {
            unsafe {
                (wayland.xdg_positioner_destroy)(positioner);
            }
            return Err("Failed to create wl_surface for popup".to_string());
        }

        // 4. Create xdg_surface
        let xdg_surface =
            unsafe { (wayland.xdg_wm_base_get_xdg_surface)(parent.xdg_wm_base, surface) };

        if xdg_surface.is_null() {
            unsafe {
                (wayland.wl_proxy_destroy)(surface as *mut _);
                (wayland.xdg_positioner_destroy)(positioner);
            }
            return Err("Failed to create xdg_surface for popup".to_string());
        }

        // 5. Get xdg_popup role
        let xdg_popup = unsafe {
            (wayland.xdg_surface_get_popup)(
                xdg_surface,
                on_surface, // the window's, or the popup's this menu opens on
                positioner,
            )
        };

        if xdg_popup.is_null() {
            unsafe {
                (wayland.wl_proxy_destroy)(xdg_surface as *mut _);
                (wayland.wl_proxy_destroy)(surface as *mut _);
                (wayland.xdg_positioner_destroy)(positioner);
            }
            return Err("Failed to create xdg_popup".to_string());
        }

        // 6. Create listener context that will be passed to callbacks
        // This context must live as long as the listeners are active
        let listener_context = Box::new(PopupListenerContext {
            wayland: wayland.clone(),
            xdg_surface,
            xdg_popup,
            configured: std::cell::Cell::new(false),
            dismissed: std::cell::Cell::new(false),
        });
        let listener_context_ptr = Box::into_raw(listener_context);

        // 7. Add xdg_surface listener (configure events). 'static: the proxy stores
        // the pointer, so a stack-local would be a use-after-free.
        static POPUP_XDG_SURFACE_LISTENER: xdg_surface_listener = xdg_surface_listener {
            configure: popup_xdg_surface_configure,
        };

        unsafe {
            (wayland.xdg_surface_add_listener)(
                xdg_surface,
                &POPUP_XDG_SURFACE_LISTENER,
                listener_context_ptr as *mut _,
            );
        }

        // 8. Add xdg_popup listener
        static POPUP_LISTENER: xdg_popup_listener = xdg_popup_listener {
            configure: popup_configure,
            popup_done,
        };

        unsafe {
            (wayland.xdg_popup_add_listener)(
                xdg_popup,
                &POPUP_LISTENER,
                listener_context_ptr as *mut _,
            );
        }

        // 9. Grab exclusive input using the originating input serial (keyboard or pointer).
        let grab_serial = crate::desktop::shell2::common::transient::popup_grab_serial(
            parent.last_input_serial,
            parent.pointer_state.serial,
        );
        unsafe {
            (wayland.xdg_popup_grab)(xdg_popup, parent.seat, grab_serial);
        }

        // 10. Commit surface to make popup visible
        unsafe {
            (wayland.wl_surface_commit)(surface);
        }

        // 11. Create window state — the popup's own `CommonWindowState`, so it
        // is a `PlatformWindow` like every toplevel.
        Ok(Self {
            wayland,
            xkb,
            display: parent.display,
            parent_surface: parent.surface,
            surface,
            xdg_surface,
            xdg_popup,
            positioner,
            compositor: parent.compositor,
            seat: parent.seat,
            event_queue: parent.event_queue,
            keyboard_state: events::WaylandKeyboardState::new(),
            pointer_state: events::PointerState::new(),
            is_open: true,
            configured: false,
            listener_context: listener_context_ptr,
            common,
            pending_window_creates: Vec::new(),
            pressed_key_vks: std::collections::BTreeMap::new(),
            render_mode: RenderMode::Cpu(None),
            frame_callback_pending: false,
            resources: parent.resources.clone(),
            shm: parent.shm,
            viewporter: parent.viewporter,
            preferred_scale_120: parent.preferred_scale_120,
            viewport: None,
            rendered: false,
            needs_repaint: false,
            child: None,
            #[cfg(feature = "cpurender")]
            cpu_backend: crate::desktop::shell2::headless::CpuBackend::for_config(&parent.resources.config),
        })
    }

    /// Close the popup window
    pub fn close(&mut self) {
        // A menu opened on this popup goes first: xdg-shell destroys popups
        // topmost first.
        if let Some(mut child) = self.child.take() {
            child.close();
        }
        if self.is_open {
            unsafe {
                // The viewport must go before its wl_surface (protocol).
                if let Some(vp) = self.viewport.take() {
                    wp_viewport_destroy(&self.wayland, vp);
                }

                if !self.xdg_popup.is_null() {
                    (self.wayland.xdg_popup_destroy)(self.xdg_popup);
                    self.xdg_popup = std::ptr::null_mut();
                }

                if !self.xdg_surface.is_null() {
                    (self.wayland.wl_proxy_destroy)(self.xdg_surface as *mut _);
                    self.xdg_surface = std::ptr::null_mut();
                }

                if !self.surface.is_null() {
                    (self.wayland.wl_proxy_destroy)(self.surface as *mut _);
                    self.surface = std::ptr::null_mut();
                }

                if !self.positioner.is_null() {
                    (self.wayland.xdg_positioner_destroy)(self.positioner);
                    self.positioner = std::ptr::null_mut();
                }
            }

            self.is_open = false;
        }
    }

    /// `true` once the compositor has sent the initial xdg_surface configure.
    fn is_configured(&self) -> bool {
        if self.listener_context.is_null() {
            return false;
        }
        unsafe { (*self.listener_context).configured.get() }
    }

    /// `true` once the compositor dismissed the popup (click-outside / popup_done).
    fn is_dismissed(&self) -> bool {
        if self.listener_context.is_null() {
            return false;
        }
        unsafe { (*self.listener_context).dismissed.get() }
    }

    /// Signal popup dismissal so the parent drops it on the next loop iteration
    /// (or close immediately if not yet configured), handling secondary-seat outside clicks.
    fn mark_dismissed(&mut self) {
        if self.listener_context.is_null() {
            self.is_open = false;
            return;
        }
        unsafe { (*self.listener_context).dismissed.set(true) }
    }

    /// Mark the popup dirty so `render_if_ready` paints another frame after hover, scroll, or submenu updates.
    pub fn request_repaint(&mut self) {
        self.needs_repaint = true;
    }

    fn render_if_ready(&mut self) {
        if !self.is_open || !self.is_configured() {
            return;
        }
        // Paint the first frame, and thereafter only when something asked.
        if self.rendered && !self.needs_repaint {
            return;
        }
        if self.surface.is_null() || self.shm.is_null() {
            return;
        }

        let logical_w = self
            .common
            .current_window_state()
            .size
            .dimensions
            .width
            .max(1.0);
        let logical_h = self
            .common
            .current_window_state()
            .size
            .dimensions
            .height
            .max(1.0);
        // The parent's factor (A10-10): its preferred scale / 120 where the
        // popup is presented through a viewport, `size.dpi / 96` otherwise.
        let dpi_factor = azul_layout::window::present_geometry::wayland_frame_scale(
            self.common.current_window_state().size.dpi,
            self.preferred_scale_120,
            self.viewporter.is_some(),
        );
        let buf_w = (logical_w * dpi_factor).ceil() as i32;
        let buf_h = (logical_h * dpi_factor).ceil() as i32;
        crate::plog_info!(
            "[wayland-popup] configured -> rendering menu: {:.0}x{:.0} logical, {}x{} px (dpi \
             {:.2})",
            logical_w,
            logical_h,
            buf_w,
            buf_h,
            dpi_factor
        );

        // Fractional viewport scaling (inherited from the parent window):
        // buffer at exact physical size, buffer scale 1, wp_viewport maps it
        // to the logical popup size at attach.
        let fractional = self.viewporter.is_some() && self.preferred_scale_120.is_some();

        // Lazily create the CPU shm buffer (sized in physical pixels).
        if matches!(self.render_mode, RenderMode::Cpu(None)) {
            // Integer path: set `buffer_scale` to match the physical-sized pixmap.
            let scale = if fractional {
                1
            } else {
                dpi_factor.round().max(1.0) as i32
            };
            let (phys_w, phys_h) = if fractional {
                (buf_w, buf_h)
            } else {
                (
                    ((buf_w + scale - 1) / scale) * scale,
                    ((buf_h + scale - 1) / scale) * scale,
                )
            };
            match CpuFallbackState::new(
                &self.wayland,
                self.shm,
                phys_w,
                phys_h,
                scale,
                self.resources.app_shared.settings(),
            ) {
                Ok(state) => self.render_mode = RenderMode::Cpu(Some(state)),
                Err(e) => {
                    log_error!(
                        LogCategory::Rendering,
                        "[Wayland popup] failed to create CPU buffer: {:?}",
                        e
                    );
                    return;
                }
            }
        }

        // Build + lay out the menu DOM (CPU path only — popups never use WebRender).
        #[cfg(feature = "cpurender")]
        let laid_out = self.ensure_layout();

        if let RenderMode::Cpu(Some(cpu_state)) = &mut self.render_mode {
            // #27: which slot of the popup's OWN pool this repaint may write
            // is `popup_paint_slot`'s to say - the first frame and every
            // repaint after it go through the same rule.
            let Some(slot) = popup_paint_slot(cpu_state.active, cpu_state.busy_flags()) else {
                // Both slots are the compositor's. Leave `needs_repaint` set;
                // the release event wakes the loop and `drive_active_popup`
                // retries.
                return;
            };
            cpu_state.active = slot;
            let mut painted = false;

            #[cfg(feature = "cpurender")]
            {
                if laid_out {
                    // Shared per-frame content preparation (journal clock, image
                    // callbacks through the content chokepoint, scrollbar cache).
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        lw.prepare_frame_cpu();
                    }
                    if let Some(ref layout_window) = self.common.layout_window {
                        self.cpu_backend
                            .sync_window_flags(&layout_window.current_window_state);
                        layout_window.set_frame_scale(fractional.then_some(dpi_factor));
                        self.cpu_backend.render_frame(
                            layout_window,
                            &layout_window.renderer_resources,
                            logical_w,
                            logical_h,
                            dpi_factor,
                        );
                        // The popup's frame goes on its window's frame report (`CpuBackend::record_last_frame_on`).
                        if let Some(lw) = self.common.layout_window.as_mut() {
                            self.cpu_backend.record_last_frame_on(lw);
                        }
                        if let Some(ref pixmap) = self.cpu_backend.last_frame {
                            // Copy rows verbatim for ABGR pools or swizzle for ARGB, aligned to slot pitch.
                            let straight = cpu_state.is_native();
                            let dst_pitch = cpu_state.stride.max(0) as usize;
                            let (fw, fh) = (pixmap.width(), pixmap.height());
                            let buf = cpu_state.pixel_buffer_mut();
                            crate::desktop::shell2::headless::copy_rgba_rects_into(
                                buf,
                                dst_pitch,
                                pixmap.data(),
                                fw as usize * 4,
                                fw as usize,
                                fh as usize,
                                &[(0, 0, fw, fh)],
                                !straight,
                            );
                            painted = true;
                        }
                    }
                }
            }

            if !painted {
                // Fallback so the popup still maps + grabs even if layout failed.
                cpu_state.draw_blue();
            }

            unsafe {
                (self.wayland.wl_surface_attach)(self.surface, cpu_state.active_buffer(), 0, 0);
                unsafe { *cpu_state.slots[cpu_state.active].busy = true };
                let surface_version =
                    (self.wayland.wl_proxy_get_version)(self.surface as *mut defines::wl_proxy);
                if fractional {
                    // Physical-sized buffer + wp_viewport → logical size.
                    // Buffer scale MUST stay 1 in this mode.
                    if self.viewport.is_none() {
                        if let Some(vpr) = self.viewporter {
                            self.viewport =
                                wp_viewporter_get_viewport(&self.wayland, vpr, self.surface);
                        }
                    }
                    if let Some(vp) = self.viewport {
                        wp_viewport_set_destination(
                            &self.wayland,
                            vp,
                            logical_w.ceil() as i32,
                            logical_h.ceil() as i32,
                        );
                    }
                } else if surface_version >= 3 && cpu_state.scale > 1 {
                    // Integer HiDPI: announce the buffer scale, or the
                    // physical-sized buffer displays scale× too large.
                    (self.wayland.wl_surface_set_buffer_scale)(self.surface, cpu_state.scale);
                }
                if surface_version >= 4 {
                    (self.wayland.wl_surface_damage_buffer)(
                        self.surface,
                        0,
                        0,
                        cpu_state.width,
                        cpu_state.height,
                    );
                } else {
                    (self.wayland.wl_surface_damage)(
                        self.surface,
                        0,
                        0,
                        cpu_state.width,
                        cpu_state.height,
                    );
                }
                (self.wayland.wl_surface_commit)(self.surface);
                (self.wayland.wl_display_flush)(self.display);
            }
        }

        self.rendered = true;
        self.needs_repaint = false;
    }

    /// Lazily create `LayoutWindow` and run `PlatformWindow::regenerate_layout` when uninitialized or dirty.
    #[cfg(feature = "cpurender")]
    fn ensure_layout(&mut self) -> bool {
        use azul_core::dom::DomId;

        use crate::desktop::shell2::common::event::PlatformWindow as _;
        let has_root = self
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.layout_results.contains_key(&DomId::ROOT_ID));
        if !has_root || self.common.regeneration_pending() {
            if let Err(e) = self.regenerate_layout() {
                log_error!(
                    LogCategory::Layout,
                    "[Wayland popup] regenerate_layout failed: {}",
                    e
                );
                return false;
            }
        }
        self.common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.layout_results.contains_key(&DomId::ROOT_ID))
    }

    /// Apply a `ProcessEventResult` for the popup (incremental relayout, regeneration/repaint,
    /// and waking all toplevels on `ShouldRegenerateDomAllWindows`).
    fn apply_event_result(&mut self, result: ProcessEventResult) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        match result {
            ProcessEventResult::ShouldIncrementalRelayout => {
                // The dispatching entry point: relayout, CPU hit-tester
                // rebuild (the popup has no WebRender one), NodeResized.
                let mut debug_messages = None;
                if let Err(e) = self.incremental_relayout_dispatching(
                    crate::desktop::shell2::common::event::IncrementalRelayout::Restyle,
                    &mut debug_messages,
                ) {
                    log_warn!(
                        LogCategory::Layout,
                        "[Wayland popup] incremental relayout failed: {}",
                        e
                    );
                }
                self.common.request_relayout_only();
                self.needs_repaint = true;
            }
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
            | ProcessEventResult::ShouldRegenerateDomAllWindows
            | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
                if result == ProcessEventResult::ShouldRegenerateDomAllWindows {
                    self.request_regeneration_all_windows();
                }
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                self.needs_repaint = true;
            }
            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            | ProcessEventResult::ShouldReRenderCurrentWindow => {
                self.needs_repaint = true;
            }
            ProcessEventResult::DoNothing => {}
        }
    }

    /// The pointer entered the popup surface at `pos` (popup-local logical).
    pub fn pointer_enter(&mut self, pos: LogicalPosition) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.snapshot_window_state_baseline("wayland.popup.pointer_enter");
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(pos);
        self.update_hit_test_at(pos);
        let r = self.process_window_events(0);
        self.apply_event_result(r);
    }

    /// The pointer moved over the popup surface (coords already popup-local;
    /// the xdg_popup grab delivers them that way).
    pub fn pointer_motion(&mut self, pos: LogicalPosition) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.snapshot_window_state_baseline("wayland.popup.pointer_motion");
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(pos);
        self.update_hit_test_at(pos);
        // Gestures (a tear-off drag on the popup's grip) need the samples.
        let buttons = self.pressed_button_state();
        self.record_input_sample(pos, buttons, false, false, None);
        let r = self.process_window_events(0);
        self.apply_event_result(r);
    }

    /// Scroll the popup surface in response to pointer wheel or trackpad axis deltas.
    pub fn pointer_axis(&mut self, delta_x: f32, delta_y: f32, is_trackpad: bool) {
        use azul_core::task::Instant;
        use azul_layout::managers::scroll_state::{ScrollInputDevice, ScrollInputSource};

        use crate::desktop::shell2::common::event::PlatformWindow as _;

        if delta_x == 0.0 && delta_y == 0.0 {
            return;
        }
        self.snapshot_window_state_baseline("wayland.popup.pointer_axis");
        let pos = self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
            .get_position();
        if let Some(pos) = pos {
            self.update_hit_test_at(pos);
        }
        let (source, device) = if is_trackpad {
            (
                ScrollInputSource::TrackpadContinuous,
                ScrollInputDevice::Touchpad,
            )
        } else {
            (
                ScrollInputSource::WheelDiscrete,
                ScrollInputDevice::MouseWheel,
            )
        };
        let input_id = InputPointId::Mouse;
        let now = Instant::from(std::time::Instant::now());
        if let Some(ref mut layout_window) = self.common.layout_window {
            layout_window.scroll_manager.record_scroll_from_hit_test(
                delta_x,
                delta_y,
                source,
                device,
                &layout_window.hover_manager,
                &input_id,
                now,
            );
        }
        let r = self.process_window_events(0);
        self.apply_event_result(r);
    }

    /// The gesture manager's button bitfield from the popup's mouse state.
    fn pressed_button_state(&self) -> u8 {
        use crate::desktop::shell2::common::event::{
            BUTTON_STATE_LEFT, BUTTON_STATE_MIDDLE, BUTTON_STATE_NONE, BUTTON_STATE_RIGHT,
        };
        let ms = &self.common.current_window_state().mouse_state;
        let mut state = BUTTON_STATE_NONE;
        if ms.left_down {
            state |= BUTTON_STATE_LEFT;
        }
        if ms.right_down {
            state |= BUTTON_STATE_RIGHT;
        }
        if ms.middle_down {
            state |= BUTTON_STATE_MIDDLE;
        }
        state
    }

    /// A button went down/up over the popup. `button` is the evdev code
    /// (0x110 left, 0x111 right, 0x112 middle), `state` 1 = pressed.
    pub fn pointer_button(&mut self, button: u32, state: u32) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.snapshot_window_state_baseline("wayland.popup.pointer_button");
        let down = state == 1;
        {
            let ms = self.common.mouse_state_mut();
            match button {
                0x110 => ms.left_down = down,
                0x111 => ms.right_down = down,
                0x112 => ms.middle_down = down,
                _ => {}
            }
        }
        if let CursorPosition::InWindow(pos) = self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
        {
            self.update_hit_test_at(pos);
            let buttons = self.pressed_button_state();
            self.record_input_sample(pos, buttons, down, !down, None);
        }
        let r = self.process_window_events(0);
        self.apply_event_result(r);
    }

    /// The pointer left the popup surface.
    pub fn pointer_leave(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.snapshot_window_state_baseline("wayland.popup.pointer_leave");
        let last = self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
            .get_position()
            .unwrap_or(LogicalPosition::zero());
        self.common.mouse_state_mut().cursor_position = CursorPosition::OutOfWindow(last);
        let r = self.process_window_events(0);
        self.apply_event_result(r);
    }

    /// Apply a key event (with virtual keycode and text resolved by the parent) to the popup's keyboard pipeline.
    pub fn key_event(
        &mut self,
        key: u32,
        virtual_keycode: Option<azul_core::window::VirtualKeyCode>,
        is_pressed: bool,
        text: Option<&str>,
    ) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.snapshot_window_state_baseline("wayland.popup.key");
        apply_key_state_change(
            self.common.keyboard_state_mut(),
            &mut self.pressed_key_vks,
            key,
            virtual_keycode,
            is_pressed,
        );
        if let (true, Some(t)) = (is_pressed, text) {
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.record_text_input(t);
            }
        }
        let r = self.process_window_events(0);
        self.apply_event_result(r);
    }

    /// Handle `wl_keyboard.leave` routed to this popup surface so
    /// outside-dismissable popups close on focus loss.
    pub fn keyboard_left(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.snapshot_window_state_baseline("wayland.popup.keyboard_leave");
        self.common
            .update_unsynced_state(|ws| ws.window_focused = false);
        let r = self.process_window_events(0);
        self.apply_event_result(r);
    }

    /// Return whether the popup requested close (Escape, focus loss, parent mailbox, or menu item).
    pub fn close_requested(&self) -> bool {
        self.common.current_window_state().flags.close_requested
    }
}

impl PlatformWindow for WaylandPopup {
    /// A popup is positioned by its parent surface, never dragged by a user.
    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        WindowMove::Refused(MoveRefusal::FixedWindow)
    }

    fn capture_screen_for_eyedropper(&mut self) -> Option<crate::desktop::eyedropper::Screenshot> {
        let scale = self
            .common
            .current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get();
        crate::desktop::eyedropper::wayland::capture(scale)
    }

    fn apply_window_shape(&mut self, rects: &[azul_layout::cpurender::ShapeRect]) {
        let scale = self
            .common
            .current_window_state()
            .size
            .get_hidpi_factor()
            .inner
            .get();
        apply_input_region_from_shape(&self.wayland, self.compositor, self.surface, rects, scale);
    }

    fn regenerate_layout_once(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        let relayout_reason = self.common.take_relayout_reason();
        let resources = self.resources.clone();
        let borrows = self.common.layout_borrows();
        let layout_window = borrows.layout_window.ok_or("No layout window")?;
        let mut debug_messages = None;
        let result = crate::desktop::shell2::common::layout::regenerate_layout(
            layout_window,
            borrows.app_data,
            borrows.current_window_state,
            borrows.renderer_resources,
            borrows.gl_context_ptr,
            borrows.fc_cache,
            &resources.font_registry,
            borrows.system_style,
            &resources.icon_provider,
            &mut debug_messages,
            relayout_reason,
            borrows.settings,
            borrows.startup,
        )?;
        // The popup has no WebRender hit-tester; the CPU one answers clicks.
        if let Some(ref mut cpu_ht) = self.common.cpu_hit_tester {
            if let Some(lw) = self.common.layout_window.as_ref() {
                // `AZ_TRACE_HIT`, as the window's settings carry it.
                cpu_ht.set_trace(lw.settings.window.trace_hit);
                cpu_ht
                    .rebuild_from_layout_with_gpu(&lw.layout_results, Some(&lw.gpu_state_manager));
            }
        }
        self.needs_repaint = true;
        Ok(result)
    }

    impl_platform_window_getters!(common);

    fn get_raw_window_handle(&self) -> RawWindowHandle {
        RawWindowHandle::Wayland(WaylandHandle {
            surface: self.surface as *mut c_void,
            display: self.display as *mut c_void,
        })
    }

    fn prepare_callback_invocation(&mut self) -> event::InvokeSingleCallbackBorrows<'_> {
        let window_handle = self.get_raw_window_handle();
        let borrows = self.common.layout_borrows();
        event::InvokeSingleCallbackBorrows {
            layout_window: borrows
                .layout_window
                .expect("Layout window must exist for callback invocation"),
            window_handle,
            gl_context_ptr: borrows.gl_context_ptr,
            fc_cache_clone: (**borrows.fc_cache).clone(),
            system_style: borrows.system_style.clone(),
            previous_window_state: borrows.previous_window_state,
            current_window_state: borrows.current_window_state,
            renderer_resources: borrows.renderer_resources,
        }
    }

    fn start_timer(&mut self, timer_id: usize, timer: azul_layout::timer::Timer) {
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.timers
                .insert(azul_core::task::TimerId { id: timer_id }, timer);
        }
    }

    fn stop_timer(&mut self, timer_id: usize) {
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.timers.remove(&azul_core::task::TimerId { id: timer_id });
        }
    }

    fn start_thread_poll_timer(&mut self) {}

    fn stop_thread_poll_timer(&mut self) {}

    fn add_threads(
        &mut self,
        threads: std::collections::BTreeMap<azul_core::task::ThreadId, azul_layout::thread::Thread>,
    ) {
        if let Some(lw) = self.common.layout_window.as_mut() {
            for (id, thread) in threads {
                lw.threads.insert(id, thread);
            }
        }
    }

    fn remove_threads(
        &mut self,
        thread_ids: &std::collections::BTreeSet<azul_core::task::ThreadId>,
    ) {
        if let Some(lw) = self.common.layout_window.as_mut() {
            for id in thread_ids {
                drop(lw.remove_thread(id));
            }
        }
    }

    fn queue_window_create(&mut self, options: WindowCreateOptions) {
        // Drained by the parent into its own queue (a submenu replaces the
        // popup; a nested transient window becomes the active popup).
        self.pending_window_creates.push(options);
    }

    fn request_regeneration_all_windows(&mut self) {
        // The popup is not in the registry: every registered window is
        // "another" one — its parent included, which is the point.
        for wid in super::registry::get_all_window_ids() {
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::Wayland(w) = unsafe { &mut *wptr } {
                    w.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                    w.request_redraw();
                }
            }
        }
    }

    fn adopt_app_mode_in_other_windows(&mut self) {
        // Only update theme mode and request rebuild on other windows (including
        // the parent owning this popup) to avoid re-entering callbacks mid-pass.
        for wid in super::registry::get_all_window_ids() {
            if let Some(wptr) = unsafe { super::registry::get_window(wid) } {
                if let super::LinuxWindow::Wayland(w) = unsafe { &mut *wptr } {
                    if w.adopt_app_mode_deferred() {
                        w.request_redraw();
                    }
                }
            }
        }
    }

    fn show_menu_from_callback(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        // Context menus inside a popup nest on this popup's surface and deliver picks to the parent mailbox.
        let options = self::menu::menu_options(
            self.common.menu_picks.clone(),
            menu,
            &self.resources.system_style,
            position,
            anchor,
        );
        self.pending_window_creates.push(options);
    }

    fn show_tooltip_window(&mut self, _tip: &azul_layout::tooltip::TooltipView) {}

    fn fade_tooltip_window(&mut self, _opacity: f32) {}

    fn hide_tooltip_window(&mut self) {}

    fn sync_window_state(&mut self) {}

    fn window_follows_position_changes(&self) -> bool {
        // `xdg_wm_base` is bound at v1 (no `xdg_popup.reposition`); tear-off drops compute final geometry directly.
        false
    }
}

impl Drop for WaylandPopup {
    fn drop(&mut self) {
        self.close();

        // Free the listener context if it was allocated
        if !self.listener_context.is_null() {
            unsafe {
                let _ = Box::from_raw(self.listener_context);
                self.listener_context = std::ptr::null_mut();
            }
        }
    }
}

/// Whether a window a popup asked for opens ON that popup, nested on its
/// surface - a menu (a submenu, a context menu inside a popover) - instead of
/// replacing it as the parent's one active popup.
fn opens_on_its_opener(options: &WindowCreateOptions) -> bool {
    crate::desktop::menu::menu_placement_of(options).is_some()
}

/// The `xdg_positioner` form of a placement rule: which point of the anchor
/// rect the surface hangs from, which way it grows, and the constraint
/// adjustment the compositor may apply at the screen edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct XdgPositionerRules {
    anchor: u32,
    gravity: u32,
    constraint_adjustment: u32,
}

/// Translate `FloatingPlacement` into `xdg_positioner` anchor, gravity, and constraint-adjustment flags.
fn xdg_positioner_rules(
    placement: &azul_layout::placement::FloatingPlacement,
) -> XdgPositionerRules {
    use azul_layout::placement::{AxisEnd, AxisRule};

    const fn anchor_of(x: AxisEnd, y: AxisEnd) -> u32 {
        match (x, y) {
            (AxisEnd::Center, AxisEnd::Center) => XDG_POSITIONER_ANCHOR_NONE,
            (AxisEnd::Center, AxisEnd::Start) => XDG_POSITIONER_ANCHOR_TOP,
            (AxisEnd::Center, AxisEnd::End) => XDG_POSITIONER_ANCHOR_BOTTOM,
            (AxisEnd::Start, AxisEnd::Center) => XDG_POSITIONER_ANCHOR_LEFT,
            (AxisEnd::End, AxisEnd::Center) => XDG_POSITIONER_ANCHOR_RIGHT,
            (AxisEnd::Start, AxisEnd::Start) => XDG_POSITIONER_ANCHOR_TOP_LEFT,
            (AxisEnd::Start, AxisEnd::End) => XDG_POSITIONER_ANCHOR_BOTTOM_LEFT,
            (AxisEnd::End, AxisEnd::Start) => XDG_POSITIONER_ANCHOR_TOP_RIGHT,
            (AxisEnd::End, AxisEnd::End) => XDG_POSITIONER_ANCHOR_BOTTOM_RIGHT,
        }
    }
    const fn gravity_of(x: AxisEnd, y: AxisEnd) -> u32 {
        match (x, y) {
            (AxisEnd::Center, AxisEnd::Center) => XDG_POSITIONER_GRAVITY_NONE,
            (AxisEnd::Center, AxisEnd::Start) => XDG_POSITIONER_GRAVITY_TOP,
            (AxisEnd::Center, AxisEnd::End) => XDG_POSITIONER_GRAVITY_BOTTOM,
            (AxisEnd::Start, AxisEnd::Center) => XDG_POSITIONER_GRAVITY_LEFT,
            (AxisEnd::End, AxisEnd::Center) => XDG_POSITIONER_GRAVITY_RIGHT,
            (AxisEnd::Start, AxisEnd::Start) => XDG_POSITIONER_GRAVITY_TOP_LEFT,
            (AxisEnd::Start, AxisEnd::End) => XDG_POSITIONER_GRAVITY_BOTTOM_LEFT,
            (AxisEnd::End, AxisEnd::Start) => XDG_POSITIONER_GRAVITY_TOP_RIGHT,
            (AxisEnd::End, AxisEnd::End) => XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT,
        }
    }
    const fn adjustment_of(rule: AxisRule, flip: u32, slide: u32, resize: u32) -> u32 {
        (if rule.flip { flip } else { 0 })
            | (if rule.slide { slide } else { 0 })
            | (if rule.resize { resize } else { 0 })
    }

    XdgPositionerRules {
        anchor: anchor_of(placement.x.anchor, placement.y.anchor),
        gravity: gravity_of(placement.x.grow, placement.y.grow),
        constraint_adjustment: adjustment_of(
            placement.x,
            XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_X,
            XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X,
            XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_RESIZE_X,
        ) | adjustment_of(
            placement.y,
            XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_Y,
            XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y,
            XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_RESIZE_Y,
        ),
    }
}

/// Configure `positioner` for `size` and `placement` in parent-surface logical
/// coordinates (clamping zero-sized anchors to 1x1 as required by the protocol).
#[allow(clippy::cast_possible_truncation)] // whole logical pixels
fn configure_positioner(
    wayland: &Wayland,
    positioner: *mut xdg_positioner,
    placement: &azul_layout::placement::FloatingPlacement,
    size: azul_core::geom::LogicalSize,
) {
    let rules = xdg_positioner_rules(placement);
    let anchor = placement.anchor;
    unsafe {
        (wayland.xdg_positioner_set_size)(
            positioner,
            (size.width.ceil() as i32).max(1),
            (size.height.ceil() as i32).max(1),
        );
        (wayland.xdg_positioner_set_anchor_rect)(
            positioner,
            anchor.origin.x as i32,
            anchor.origin.y as i32,
            (anchor.size.width as i32).max(1),
            (anchor.size.height as i32).max(1),
        );
        (wayland.xdg_positioner_set_anchor)(positioner, rules.anchor);
        (wayland.xdg_positioner_set_gravity)(positioner, rules.gravity);
        (wayland.xdg_positioner_set_constraint_adjustment)(
            positioner,
            rules.constraint_adjustment,
        );
    }
}

// XDG Popup Listener Callbacks

/// Context passed to popup listener callbacks
struct PopupListenerContext {
    wayland: Rc<Wayland>,
    xdg_surface: *mut defines::xdg_surface,
    xdg_popup: *mut defines::xdg_popup,
    /// Set by the xdg_surface configure callback once the compositor has
    /// configured the popup, so the parent knows it may attach a buffer.
    configured: std::cell::Cell<bool>,
    /// Set by the xdg_popup popup_done callback (click-outside / compositor
    /// dismiss). The parent drops the popup on its next loop iteration.
    dismissed: std::cell::Cell<bool>,
}

/// xdg_surface configure callback for popup
extern "C" fn popup_xdg_surface_configure(
    data: *mut c_void,
    xdg_surface: *mut defines::xdg_surface,
    serial: u32,
) {
    if data.is_null() {
        log_error!(
            LogCategory::Platform,
            "[xdg_popup] configure: null data pointer!"
        );
        return;
    }

    unsafe {
        let ctx = &*(data as *const PopupListenerContext);
        // Acknowledge configure using the Wayland instance from context
        (ctx.wayland.xdg_surface_ack_configure)(xdg_surface, serial);
        // Signal the parent that the popup may now attach its first buffer.
        ctx.configured.set(true);
    }
}

// IME Position Management

impl WaylandWindow {
    /// Raise and focus this window using an `xdg_activation_v1` token (e.g., from
    /// a notification click, which carries no input serial); returns `false` if unavailable.
    pub(crate) fn activate_with_token(&mut self, token: &str) -> bool {
        let Some(activation) = self.xdg_activation else {
            return false;
        };
        if self.surface.is_null() {
            return false;
        }
        let Ok(token) = std::ffi::CString::new(token) else {
            return false;
        };
        // activate: opcode 2, "so" (string token, object<wl_surface>).
        type ActivateFn = unsafe extern "C" fn(
            *mut defines::wl_proxy,
            u32,
            *const std::ffi::c_char,
            *mut defines::wl_surface,
        );
        unsafe {
            let marshal: ActivateFn = std::mem::transmute(self.wayland.wl_proxy_marshal);
            marshal(
                activation as *mut defines::wl_proxy,
                2,
                token.as_ptr(),
                self.surface,
            );
            (self.wayland.wl_display_flush)(self.display);
        }
        true
    }

    /// Sync ime_position from window state to OS
    /// Sync IME position to OS (Wayland with text-input-v3 or GTK fallback)
    pub fn sync_ime_position_to_os(&self) {
        use azul_core::window::ImePosition;

        if let ImePosition::Initialized(rect) = self.common.current_window_state().ime_position {
            // Use text-input v3 protocol if available (native Wayland IME)
            if let Some(text_input) = self.text_input {
                if self.text_input_enabled {
                    // set_cursor_rectangle: opcode 6, args (x, y, width, height)
                    type MarshalFn = unsafe extern "C" fn(
                        *mut defines::wl_proxy,
                        u32, // opcode
                        i32,
                        i32,
                        i32,
                        i32,
                    );
                    let marshal: MarshalFn =
                        unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
                    unsafe {
                        marshal(
                            text_input as *mut defines::wl_proxy,
                            defines::ZWP_TEXT_INPUT_V3_SET_CURSOR_RECTANGLE,
                            rect.origin.x as i32,
                            rect.origin.y as i32,
                            rect.size.width.max(1.0) as i32,
                            rect.size.height.max(1.0) as i32,
                        );
                    }
                    // commit the pending state
                    type CommitFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
                    let commit: CommitFn =
                        unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
                    unsafe {
                        commit(
                            text_input as *mut defines::wl_proxy,
                            defines::ZWP_TEXT_INPUT_V3_COMMIT,
                        );
                        (self.wayland.wl_display_flush)(self.display);
                    }
                }
            }

            // Fallback to GTK IM context (works across X11 and Wayland): loaded now, the first time
            if let Some(fallback) = self
                .gtk_im
                .get_or_init(|| super::gtk_im::load(self.common.app.startup(), "Wayland"))
            {
                let gdk_rect = dlopen::GdkRectangle {
                    x: rect.origin.x as i32,
                    y: rect.origin.y as i32,
                    width: rect.size.width as i32,
                    height: rect.size.height as i32,
                };

                unsafe {
                    (fallback.gtk.gtk_im_context_set_cursor_location)(fallback.context, &gdk_rect);
                }
            }
        }
    }

    /// Check if a contenteditable is focused and enable/disable text-input v3 accordingly.
    /// Called after every layout pass.
    fn sync_text_input_v3_focus_state(&mut self) {
        let has_contenteditable_focus = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.text_edit_manager.has_active_editing())
            .unwrap_or(false);

        if has_contenteditable_focus && !self.text_input_enabled {
            self.text_input_v3_enable(); // enable() calls send_surrounding_text() before commit
        } else if !has_contenteditable_focus && self.text_input_enabled {
            self.text_input_v3_disable();
        }
    }

    /// Send surrounding text context to IME so it can provide context-aware completions.
    fn send_surrounding_text(&self) {
        let text_input = match self.text_input {
            Some(ti) if self.text_input_enabled => ti,
            _ => return,
        };

        // Get the actual text content and cursor byte offset from the focused node
        let (text, cursor_byte, anchor_byte) = match self.common.layout_window.as_ref() {
            Some(lw) => {
                let mc = match lw.text_edit_manager.multi_cursor.as_ref() {
                    Some(mc) => mc,
                    None => return,
                };
                // Read flat block text and affinity-resolved caret offsets directly from `ime_document`.
                let Some(block) = mc.block() else {
                    return;
                };
                let text_str = lw.block_content(block).flat_text();
                let offset = |cursor: &azul_core::selection::TextCursor| -> usize {
                    lw.byte_offset_of_cursor(block, cursor).unwrap_or(0)
                };

                // text-input-v3: `cursor` is the selection focus (`end`), `anchor` is the opposite end.
                let (cursor_byte, anchor_byte) = match mc.get_primary() {
                    Some(identified) => match &identified.selection {
                        azul_core::selection::Selection::Cursor(c) => {
                            let off = offset(c);
                            (off, off)
                        }
                        azul_core::selection::Selection::Range(r) => {
                            (offset(&r.end), offset(&r.start))
                        }
                    },
                    None => (0, 0),
                };

                // Never hand the wire an oversized string — see
                // trim_surrounding_text: beyond ~4 KB the message is not
                // truncated, the compositor disconnects us.
                let (window, cursor_in_window, anchor_in_window) =
                    trim_surrounding_text(&text_str, cursor_byte, anchor_byte);
                match std::ffi::CString::new(&text_str[window]) {
                    Ok(cstr) => (cstr, cursor_in_window, anchor_in_window),
                    Err(_) => (std::ffi::CString::new("").unwrap(), 0, 0),
                }
            }
            None => return,
        };

        // set_surrounding_text: opcode 3, args (text: string, cursor: int, anchor: int)
        type SurroundingFn =
            unsafe extern "C" fn(*mut defines::wl_proxy, u32, *const std::ffi::c_char, i32, i32);
        let set_surrounding: SurroundingFn =
            unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
        unsafe {
            set_surrounding(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_SET_SURROUNDING_TEXT,
                text.as_ptr(),
                cursor_byte,
                anchor_byte,
            );
        }
        // Note: commit is called by the caller (enable or sync_ime_position)
    }

    /// Enable text-input v3 for IME input (call when contenteditable gains focus)
    pub fn text_input_v3_enable(&mut self) {
        if let Some(text_input) = self.text_input {
            if self.text_input_enabled {
                return;
            }
            type MarshalFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
            let marshal: MarshalFn = unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
            unsafe {
                // enable (opcode 1)
                marshal(
                    text_input as *mut defines::wl_proxy,
                    defines::ZWP_TEXT_INPUT_V3_ENABLE,
                );
                // set_content_type (opcode 5): hint=COMPLETION|SPELLCHECK, purpose=NORMAL
                type ContentTypeFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32, u32, u32);
                let content_type: ContentTypeFn =
                    std::mem::transmute(self.wayland.wl_proxy_marshal);
                content_type(
                    text_input as *mut defines::wl_proxy,
                    defines::ZWP_TEXT_INPUT_V3_SET_CONTENT_TYPE,
                    defines::ZWP_TEXT_INPUT_V3_CONTENT_HINT_COMPLETION
                        | defines::ZWP_TEXT_INPUT_V3_CONTENT_HINT_SPELLCHECK,
                    defines::ZWP_TEXT_INPUT_V3_CONTENT_PURPOSE_NORMAL,
                );
            }
            self.text_input_enabled = true;
            // Send surrounding text before commit so IME gets context.
            self.send_surrounding_text();
            unsafe {
                marshal(
                    text_input as *mut defines::wl_proxy,
                    defines::ZWP_TEXT_INPUT_V3_COMMIT,
                );
                (self.wayland.wl_display_flush)(self.display);
            }
            log_debug!(
                LogCategory::Platform,
                "[Wayland] text_input_v3: enabled for contenteditable focus"
            );
        }
    }

    /// Disable text-input v3 (call when contenteditable loses focus)
    pub fn text_input_v3_disable(&mut self) {
        if let Some(text_input) = self.text_input {
            if !self.text_input_enabled {
                return;
            }
            type MarshalFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
            let marshal: MarshalFn = unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
            unsafe {
                // disable (opcode 2)
                marshal(
                    text_input as *mut defines::wl_proxy,
                    defines::ZWP_TEXT_INPUT_V3_DISABLE,
                );
                // commit (opcode 7)
                marshal(
                    text_input as *mut defines::wl_proxy,
                    defines::ZWP_TEXT_INPUT_V3_COMMIT,
                );
                (self.wayland.wl_display_flush)(self.display);
            }
            self.text_input_enabled = false;
            // Clear preedit state
            if let Some(ref mut lw) = self.common.layout_window {
                lw.ime_cancel();
            }
            log_debug!(
                LogCategory::Platform,
                "[Wayland] text_input_v3: disabled on blur"
            );
        }
    }

    /// Return the seat id owning `text_input`, defaulting to the primary seat.
    pub(super) fn seat_of_text_input(&self, text_input: *mut defines::zwp_text_input_v3) -> u64 {
        self.seat_text_inputs
            .iter()
            .find(|(_, ti)| **ti == text_input)
            .map_or(azul_core::window::PRIMARY_POINTER_SEAT, |(seat_id, _)| {
                *seat_id
            })
    }

    /// Enable or disable each non-primary seat's `zwp_text_input_v3` to match whether it has an active caret.
    pub(super) fn sync_seat_text_inputs(&mut self) {
        let seats: Vec<u64> = self.seat_text_inputs.keys().copied().collect();
        for seat_id in seats {
            let editing = self
                .common
                .layout_window
                .as_ref()
                .is_some_and(|lw| lw.text_edit_manager.caret_of(seat_id).is_some());
            let enabled = self.seat_text_input_enabled.contains(&seat_id);
            if editing && !enabled {
                self.seat_text_input_enable(seat_id);
            } else if !editing && enabled {
                self.seat_text_input_disable(seat_id);
                self.seat_ime_rects.remove(&seat_id);
            }
            if self.seat_text_input_enabled.contains(&seat_id) {
                self.sync_seat_ime_position(seat_id);
            }
        }
    }

    /// Send `seat_id`'s IME caret rectangle when changed so candidate popups track that seat's caret.
    fn sync_seat_ime_position(&mut self, seat_id: u64) {
        let Some(&text_input) = self.seat_text_inputs.get(&seat_id) else {
            return;
        };
        let Some(rect) = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.seat_cursor_rect_viewport(seat_id))
        else {
            return;
        };
        if self.seat_ime_rects.get(&seat_id) == Some(&rect) {
            return;
        }
        self.seat_ime_rects.insert(seat_id, rect);
        type MarshalFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32, i32, i32, i32, i32);
        let marshal: MarshalFn = unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
        type CommitFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
        let commit: CommitFn = unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
        unsafe {
            marshal(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_SET_CURSOR_RECTANGLE,
                rect.origin.x as i32,
                rect.origin.y as i32,
                rect.size.width.max(1.0) as i32,
                rect.size.height.max(1.0) as i32,
            );
            commit(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_COMMIT,
            );
            (self.wayland.wl_display_flush)(self.display);
        }
    }

    fn seat_text_input_enable(&mut self, seat_id: u64) {
        let Some(&text_input) = self.seat_text_inputs.get(&seat_id) else {
            return;
        };
        type MarshalFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
        let marshal: MarshalFn = unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
        unsafe {
            marshal(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_ENABLE,
            );
            type ContentTypeFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32, u32, u32);
            let content_type: ContentTypeFn = std::mem::transmute(self.wayland.wl_proxy_marshal);
            content_type(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_SET_CONTENT_TYPE,
                defines::ZWP_TEXT_INPUT_V3_CONTENT_HINT_COMPLETION
                    | defines::ZWP_TEXT_INPUT_V3_CONTENT_HINT_SPELLCHECK,
                defines::ZWP_TEXT_INPUT_V3_CONTENT_PURPOSE_NORMAL,
            );
        }
        self.seat_text_input_enabled.insert(seat_id);
        self.send_seat_surrounding_text(seat_id);
        unsafe {
            marshal(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_COMMIT,
            );
            (self.wayland.wl_display_flush)(self.display);
        }
    }

    fn seat_text_input_disable(&mut self, seat_id: u64) {
        let Some(&text_input) = self.seat_text_inputs.get(&seat_id) else {
            return;
        };
        type MarshalFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
        let marshal: MarshalFn = unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
        unsafe {
            marshal(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_DISABLE,
            );
            marshal(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_COMMIT,
            );
            (self.wayland.wl_display_flush)(self.display);
        }
        self.seat_text_input_enabled.remove(&seat_id);
        if let Some(ref mut lw) = self.common.layout_window {
            let _was_composing = lw.ime_cancel_for_seat(seat_id);
        }
    }

    /// The input method of the seat's keyboard is gone, or the keyboard: what it was composing goes, and the app hears
    /// of the end.
    pub(super) fn end_composition(&mut self, seat_id: u64) {
        let mut was_composing = false;
        let result = self.process_input_method_step("wayland.end_composition", |lw| {
            was_composing = lw.ime_cancel_for_seat(seat_id);
        });
        self.handle_process_event_result(result);
        if was_composing {
            self.request_redraw();
        }
    }

    /// The seat is gone: its input method object goes with it, and what waited in it.
    pub(super) fn drop_seat_text_input(&mut self, seat_id: u64) {
        self.seat_text_input_pending.remove(&seat_id);
        self.seat_text_input_enabled.remove(&seat_id);
        self.seat_ime_rects.remove(&seat_id);
        let Some(text_input) = self.seat_text_inputs.remove(&seat_id) else {
            return;
        };
        let dead = text_input.cast::<defines::wl_proxy>();
        self.listener_proxies.retain(|p| *p != dead);
        type DestroyFn = unsafe extern "C" fn(*mut defines::wl_proxy, u32);
        unsafe {
            let destroy: DestroyFn = std::mem::transmute(self.wayland.wl_proxy_marshal);
            destroy(dead, defines::ZWP_TEXT_INPUT_V3_DESTROY);
            (self.wayland.wl_proxy_destroy)(dead.cast());
        }
    }

    /// The seat's node text around ITS caret, as `send_surrounding_text` sends
    /// the primary's.
    fn send_seat_surrounding_text(&self, seat_id: u64) {
        let Some(&text_input) = self.seat_text_inputs.get(&seat_id) else {
            return;
        };
        if !self.seat_text_input_enabled.contains(&seat_id) {
            return;
        }
        let Some(lw) = self.common.layout_window.as_ref() else {
            return;
        };
        let Some(caret) = lw.text_edit_manager.caret_of(seat_id) else {
            return;
        };
        // The seat's caret block's flat text, read like the primary's: in the
        // caret's own numbering, affinity resolved.
        let block = caret.block;
        let text_str = lw.block_content(block).flat_text();
        let global_of = |cursor: &azul_core::selection::TextCursor| -> usize {
            lw.byte_offset_of_cursor(block, cursor).unwrap_or(0)
        };
        let cursor_byte = global_of(&caret.cursor());
        let anchor_byte = caret.range().map_or(cursor_byte, |range| global_of(&range.start));
        let (window, cursor_in_window, anchor_in_window) =
            trim_surrounding_text(&text_str, cursor_byte, anchor_byte);
        let Ok(text) = std::ffi::CString::new(&text_str[window]) else {
            return;
        };
        type SurroundingFn =
            unsafe extern "C" fn(*mut defines::wl_proxy, u32, *const std::ffi::c_char, i32, i32);
        let set_surrounding: SurroundingFn =
            unsafe { std::mem::transmute(self.wayland.wl_proxy_marshal) };
        unsafe {
            set_surrounding(
                text_input as *mut defines::wl_proxy,
                defines::ZWP_TEXT_INPUT_V3_SET_SURROUNDING_TEXT,
                text.as_ptr(),
                cursor_in_window,
                anchor_in_window,
            );
        }
    }

    /// Apply a non-primary seat's `zwp_text_input_v3.done` (deletes, commit, preedit) at its caret.
    pub(super) fn apply_seat_text_input_done(
        &mut self,
        seat_id: u64,
        pending: events::TextInputPendingState,
    ) {
        use azul_core::events::{SelectionDirection, SelectionMode, SelectionOp, SelectionStep};
        let mut needs_process = false;
        let target = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.host_of_seat(seat_id));
        if let (Some(target), Some(lw)) = (target, self.common.layout_window.as_mut()) {
            if pending.delete_before > 0 {
                let mut op = SelectionOp::new(
                    SelectionDirection::Backward,
                    SelectionStep::Character,
                    SelectionMode::Delete,
                );
                op.repeat = pending.delete_before as usize;
                lw.apply_selection_op_for_seat(seat_id, target, &op);
                needs_process = true;
            }
            if pending.delete_after > 0 {
                let mut op = SelectionOp::new(
                    SelectionDirection::Forward,
                    SelectionStep::Character,
                    SelectionMode::Delete,
                );
                op.repeat = pending.delete_after as usize;
                lw.apply_selection_op_for_seat(seat_id, target, &op);
                needs_process = true;
            }
        }
        if let Some(text) = pending.commit_text {
            if !text.is_empty() {
                if let Some(ref mut lw) = self.common.layout_window {
                    lw.text_edit_manager
                        .commit_composition_for_seat(seat_id, text.clone());
                    lw.end_seat_preedit_shaping(seat_id);
                    let _ = lw.record_text_input_for_seat(seat_id, &text);
                }
                needs_process = true;
            }
        }
        if needs_process {
            self.snapshot_window_state_baseline("wayland.seat_text_input_done");
            let result = self.process_window_events(0);
            self.handle_process_event_result(result);
        }
        let (begin, end) = (pending.preedit_cursor_begin, pending.preedit_cursor_end);
        let result = self.process_input_method_step("wayland.seat_text_input_done.preedit", |lw| {
            // (No text is no composition any more.)
            lw.ime_set_preedit_for_seat(seat_id, pending.preedit_text.unwrap_or_default(), begin, end);
        });
        self.handle_process_event_result(result);
        self.request_redraw();
    }

    /// Show `tip`, placed on this window's surface (logical coordinates): an
    /// `xdg_popup` the compositor places by the tooltip rule (see `tooltip.rs`).
    fn show_tooltip(&mut self, tip: &azul_layout::tooltip::TooltipView) {
        // Create tooltip if needed
        if self.tooltip.is_none() {
            match tooltip::TooltipWindow::new(
                self.wayland.clone(),
                self.display,
                self.compositor,
                self.shm,
                self.xdg_wm_base,
                self.xdg_surface,
                self.viewporter,
            ) {
                Ok(tooltip_window) => {
                    self.tooltip = Some(tooltip_window);
                }
                Err(e) => {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] Failed to create tooltip: {}",
                        e
                    );
                    return;
                }
            }
        }

        // Show tooltip
        #[allow(clippy::cast_precision_loss)] // a DPI
        let dpi = self.common.current_window_state().size.dpi as f32 / 96.0;
        let fonts = self.common.layout_window.as_ref().map(|lw| &lw.font_manager);
        if let (Some(tooltip), Some(fonts)) = (self.tooltip.as_mut(), fonts) {
            if let Err(e) = tooltip.show(tip, fonts, dpi) {
                log_error!(
                    LogCategory::Platform,
                    "[Wayland] Failed to show tooltip: {}",
                    e
                );
            }
        }
    }

    /// Hide the tooltip (Wayland implementation)
    fn hide_tooltip(&mut self) {
        if let Some(tooltip) = self.tooltip.as_mut() {
            let _ = tooltip.hide();
        }
    }

    /// No-op on Wayland: regular toplevels cannot request always-on-top
    /// (system overlays require compositor-specific `zwlr_layer_shell_v1`).
    fn set_is_top_level(&mut self, _is_top_level: bool) {
        // Wayland does not support always-on-top for regular application windows
        // This would require zwlr_layer_shell_v1 which is compositor-specific
        log_debug!(
            LogCategory::Platform,
            "[Wayland] set_is_top_level not supported - Wayland does not allow applications to \
             force window stacking"
        );
    }

    /// Inhibit or uninhibit system sleep via the `org.freedesktop.portal.Inhibit` D-Bus portal.
    fn set_prevent_system_sleep(&mut self, prevent: bool) {
        use std::ffi::CString;

        use super::dbus;

        if prevent {
            // Already inhibited?
            if self.screensaver_inhibit_cookie.is_some() {
                return;
            }

            // Get shared D-Bus library (loaded once, shared across all windows)
            let dbus_lib = match super::gnome_menu::get_shared_dbus_lib() {
                Some(lib) => lib,
                None => {
                    log_warn!(
                        LogCategory::Platform,
                        "[Wayland] Failed to load D-Bus library"
                    );
                    log_warn!(
                        LogCategory::Platform,
                        "[Wayland] System sleep prevention not available"
                    );
                    return;
                }
            };

            // Connect to session bus if not already connected
            if self.dbus_connection.is_none() {
                unsafe {
                    let mut error: dbus::DBusError = std::mem::zeroed();
                    (dbus_lib.dbus_error_init)(&mut error);

                    let conn = (dbus_lib.dbus_bus_get)(dbus::DBUS_BUS_SESSION, &mut error);
                    if (dbus_lib.dbus_error_is_set)(&error) != 0 {
                        log_error!(
                            LogCategory::Platform,
                            "[Wayland] Failed to connect to D-Bus session bus"
                        );
                        (dbus_lib.dbus_error_free)(&mut error);
                        return;
                    }

                    self.dbus_connection = Some(conn);
                }
            }

            let conn = match self.dbus_connection {
                Some(c) => c,
                None => return,
            };

            unsafe {
                // Create method call: org.freedesktop.ScreenSaver.Inhibit
                // (This works on both X11 and Wayland)
                let destination = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let path = CString::new("/org/freedesktop/ScreenSaver").unwrap();
                let interface = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let method = CString::new("Inhibit").unwrap();

                let msg = (dbus_lib.dbus_message_new_method_call)(
                    destination.as_ptr(),
                    path.as_ptr(),
                    interface.as_ptr(),
                    method.as_ptr(),
                );

                if msg.is_null() {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] Failed to create D-Bus method call"
                    );
                    return;
                }

                // Append arguments: app_name (string), reason (string)
                let app_name = CString::new("Azul GUI Application").unwrap();
                let reason = CString::new("Video playback or presentation mode").unwrap();

                let mut iter: dbus::DBusMessageIter = std::mem::zeroed();
                (dbus_lib.dbus_message_iter_init_append)(msg, &mut iter);

                let app_name_ptr = app_name.as_ptr();
                (dbus_lib.dbus_message_iter_append_basic)(
                    &mut iter,
                    dbus::DBUS_TYPE_STRING,
                    &app_name_ptr as *const _ as *const c_void,
                );

                let reason_ptr = reason.as_ptr();
                (dbus_lib.dbus_message_iter_append_basic)(
                    &mut iter,
                    dbus::DBUS_TYPE_STRING,
                    &reason_ptr as *const _ as *const c_void,
                );

                // Send with reply and wait for cookie
                let mut error: dbus::DBusError = std::mem::zeroed();
                (dbus_lib.dbus_error_init)(&mut error);

                let reply = (dbus_lib.dbus_connection_send_with_reply_and_block)(
                    conn, msg, -1, // default timeout
                    &mut error,
                );

                (dbus_lib.dbus_message_unref)(msg);

                if (dbus_lib.dbus_error_is_set)(&error) != 0 {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] D-Bus ScreenSaver.Inhibit failed"
                    );
                    (dbus_lib.dbus_error_free)(&mut error);
                    return;
                }

                if reply.is_null() {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] D-Bus ScreenSaver.Inhibit returned no reply"
                    );
                    return;
                }

                // Parse reply to get the cookie (uint32)
                let mut reply_iter: dbus::DBusMessageIter = std::mem::zeroed();
                if (dbus_lib.dbus_message_iter_init)(reply, &mut reply_iter) == 0 {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] D-Bus reply has no arguments"
                    );
                    (dbus_lib.dbus_message_unref)(reply);
                    return;
                }

                let arg_type = (dbus_lib.dbus_message_iter_get_arg_type)(&mut reply_iter);
                if arg_type != dbus::DBUS_TYPE_UINT32 {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] D-Bus reply has wrong type: expected uint32"
                    );
                    (dbus_lib.dbus_message_unref)(reply);
                    return;
                }

                let mut cookie: u32 = 0;
                (dbus_lib.dbus_message_iter_get_basic)(
                    &mut reply_iter,
                    &mut cookie as *mut _ as *mut c_void,
                );

                self.screensaver_inhibit_cookie = Some(cookie);
                (dbus_lib.dbus_message_unref)(reply);

                log_info!(
                    LogCategory::Platform,
                    "[Wayland] System sleep prevented (cookie: {})",
                    cookie
                );
            }
        } else {
            // Remove inhibit
            let cookie = match self.screensaver_inhibit_cookie.take() {
                Some(c) => c,
                None => return, // Not inhibited
            };

            let conn = match self.dbus_connection {
                Some(c) => c,
                None => return,
            };

            // Get shared D-Bus library
            let dbus_lib = match super::gnome_menu::get_shared_dbus_lib() {
                Some(lib) => lib,
                None => {
                    log_warn!(
                        LogCategory::Platform,
                        "[Wayland] Failed to load D-Bus library"
                    );
                    return;
                }
            };

            unsafe {
                // Create method call: org.freedesktop.ScreenSaver.UnInhibit(cookie)
                let destination = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let path = CString::new("/org/freedesktop/ScreenSaver").unwrap();
                let interface = CString::new("org.freedesktop.ScreenSaver").unwrap();
                let method = CString::new("UnInhibit").unwrap();

                let msg = (dbus_lib.dbus_message_new_method_call)(
                    destination.as_ptr(),
                    path.as_ptr(),
                    interface.as_ptr(),
                    method.as_ptr(),
                );

                if msg.is_null() {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] Failed to create D-Bus method call"
                    );
                    return;
                }

                // Append argument: cookie (uint32)
                let mut iter: dbus::DBusMessageIter = std::mem::zeroed();
                (dbus_lib.dbus_message_iter_init_append)(msg, &mut iter);
                (dbus_lib.dbus_message_iter_append_basic)(
                    &mut iter,
                    dbus::DBUS_TYPE_UINT32,
                    &cookie as *const _ as *const c_void,
                );

                // Send (no reply needed)
                let mut error: dbus::DBusError = std::mem::zeroed();
                (dbus_lib.dbus_error_init)(&mut error);

                let reply = (dbus_lib.dbus_connection_send_with_reply_and_block)(
                    conn, msg, -1, // default timeout
                    &mut error,
                );

                (dbus_lib.dbus_message_unref)(msg);

                if (dbus_lib.dbus_error_is_set)(&error) != 0 {
                    log_error!(
                        LogCategory::Platform,
                        "[Wayland] D-Bus ScreenSaver.UnInhibit failed"
                    );
                    (dbus_lib.dbus_error_free)(&mut error);
                    return;
                }

                if !reply.is_null() {
                    (dbus_lib.dbus_message_unref)(reply);
                }

                log_info!(
                    LogCategory::Platform,
                    "[Wayland] System sleep allowed (cookie: {})",
                    cookie
                );
            }
        }
    }
}

/// Lay out a popup DOM once to compute its natural content size (rounded up like
/// `menu::popup_size_px`), returning `None` if no measurable root box is produced.
fn measure_popup_content(
    common: &mut event::CommonWindowState,
    resources: &super::AppResources,
    fallback: azul_core::geom::LogicalSize,
) -> Option<azul_core::geom::LogicalSize> {
    use azul_core::geom::LogicalSize;
    // The page, and with it the fonts it needs, in a window of the estimated size.
    common.update_unsynced_state(|ws| {
        ws.size.dimensions = LogicalSize::new(fallback.width.max(1.0), fallback.height.max(1.0));
    });
    let relayout_reason = common.take_relayout_reason();
    let borrows = common.layout_borrows();
    let layout_window = borrows.layout_window?;
    let mut debug_messages = None;
    crate::desktop::shell2::common::layout::regenerate_layout(
        layout_window,
        borrows.app_data,
        borrows.current_window_state,
        borrows.renderer_resources,
        borrows.gl_context_ptr,
        borrows.fc_cache,
        &resources.font_registry,
        borrows.system_style,
        &resources.icon_provider,
        &mut debug_messages,
        relayout_reason,
        borrows.settings,
        borrows.startup,
    )
    .ok()?;
    let natural = common.layout_window.as_ref().and_then(azul_layout::window::LayoutWindow::size_of_the_page);
    let Some(natural) = natural else {
        common.update_unsynced_state(|ws| ws.size.dimensions = fallback);
        return None;
    };
    let measured = self::menu::popup_size_px(natural);
    crate::plog_info!(
        "[wayland-popup] size_to_content: measured {:.0}x{:.0} (estimate was {:.0}x{:.0})",
        measured.width,
        measured.height,
        fallback.width,
        fallback.height
    );
    Some(measured)
}

/// Return the `zxdg_toplevel_decoration_v1` mode (`1` = client-side, `2` = server-side).
///
/// Wayland compositors provide no border-only frame, so custom-titlebar modes (`NoTitle`,
/// CSD, frameless) request client-side decorations (`1`) to avoid double titlebars.
fn xdg_decoration_mode(
    has_decorations: bool,
    decorations: azul_core::window::WindowDecorations,
) -> u32 {
    use azul_core::window::WindowDecorations as D;
    let wants_csd = crate::desktop::csd::should_inject_csd(has_decorations, decorations);
    if wants_csd || matches!(decorations, D::None | D::NoTitle | D::NoControls) {
        1
    } else {
        2
    }
}

/// Return whether `granted` (`1` = CSD, `2` = SSD) means the compositor refused a server-side decoration request.
fn compositor_refused_server_side(
    has_decorations: bool,
    decorations: azul_core::window::WindowDecorations,
    granted: u32,
) -> bool {
    granted == 1 && xdg_decoration_mode(has_decorations, decorations) == 2
}

#[cfg(test)]
mod positioner_rule_tests {
    use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};
    use azul_layout::placement::FloatingPlacement;

    use super::*;

    /// A menu a popup opens - a submenu of a menu, a context menu inside a
    /// popover - opens on that popup, nested on its surface, so the menu it
    /// came from stays open; any other window it asks for is the parent's.
    #[test]
    fn a_menu_opened_from_a_popup_opens_on_that_popup() {
        let menu = azul_core::menu::Menu {
            items: azul_core::menu::MenuItemVec::from_vec(vec![azul_core::menu::MenuItem::String(
                azul_core::menu::StringMenuItem::create("Open".to_string().into()),
            )]),
            position: azul_core::menu::MenuPopupPosition::RightOfHitRect,
            context_mouse_btn: azul_core::window::ContextMenuMouseButton::Right,
        };
        let submenu = crate::desktop::menu::show_menu(
            menu,
            Arc::new(azul_css::system::defaults::kde_breeze_light()),
            None,
            Some(LogicalRect::new(LogicalPosition::new(0.0, 94.0), LogicalSize::new(160.0, 22.0))),
            None,
            None,
            crate::desktop::menu::MenuPicks::default(),
        );
        assert!(opens_on_its_opener(&submenu));
        assert!(!opens_on_its_opener(&WindowCreateOptions::default()));
    }

    /// Verify `xdg_positioner_rules` mapping for dropdown, tooltip, submenu, and cover placements.
    #[test]
    fn the_compositor_is_handed_the_rule_every_other_backend_places_by() {
        let control = LogicalRect::new(
            LogicalPosition::new(40.0, 60.0),
            LogicalSize::new(120.0, 24.0),
        );
        let flip_slide = XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_X
            | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_Y
            | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X
            | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y;
        assert_eq!(
            xdg_positioner_rules(&FloatingPlacement::below(control, true)),
            XdgPositionerRules {
                anchor: XDG_POSITIONER_ANCHOR_BOTTOM_LEFT,
                gravity: XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT,
                constraint_adjustment: flip_slide,
            }
        );
        assert_eq!(
            xdg_positioner_rules(&FloatingPlacement::tooltip(control)).constraint_adjustment,
            flip_slide | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_RESIZE_Y
        );
        assert_eq!(
            xdg_positioner_rules(&FloatingPlacement::right_of(control)),
            XdgPositionerRules {
                anchor: XDG_POSITIONER_ANCHOR_TOP_RIGHT,
                gravity: XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT,
                constraint_adjustment: XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_X
                    | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X
                    | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y,
            }
        );
        assert_eq!(
            xdg_positioner_rules(&FloatingPlacement::pinned(LogicalPosition::zero())),
            XdgPositionerRules {
                anchor: XDG_POSITIONER_ANCHOR_TOP_LEFT,
                gravity: XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT,
                constraint_adjustment: XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_NONE,
            }
        );
    }
}

#[cfg(test)]
mod decoration_mode_tests {
    use azul_core::window::WindowDecorations as D;

    use super::xdg_decoration_mode;

    #[test]
    fn only_a_normal_frame_is_left_to_the_compositor() {
        assert_eq!(xdg_decoration_mode(true, D::Normal), 2);
        assert_eq!(xdg_decoration_mode(true, D::NoTitleAutoInject), 2);
    }

    /// Verify that a compositor granting `client_side` when requested (e.g., `NoTitle`) is not treated as a refusal.
    #[test]
    fn a_granted_client_side_request_is_not_a_refusal() {
        use super::compositor_refused_server_side as refused;
        assert!(!refused(true, D::NoTitle, 1), "NoTitle asked for client-side and got it");
        assert!(!refused(true, D::NoControls, 1));
        assert!(refused(true, D::Normal, 1), "a normal frame asked for server-side");
        assert!(!refused(true, D::Normal, 2), "server-side granted");
    }

    #[test]
    fn a_window_that_draws_its_own_title_asks_for_client_side() {
        assert_eq!(xdg_decoration_mode(true, D::NoTitle), 1, "the app draws the title");
        assert_eq!(xdg_decoration_mode(true, D::NoControls), 1);
        assert_eq!(xdg_decoration_mode(true, D::None), 1, "frameless");
        assert_eq!(xdg_decoration_mode(false, D::None), 1);
    }
}

/// Diagnostic helper (`AZ_BB_PROBE=x,y`) printing the four pixel bytes at `(x, y)` of a shm slot.
fn bb_probe(spec: Option<&str>, stage: &str, slot: usize, buf: &[u8], stride: usize) {
    let Some(spec) = spec else {
        return;
    };
    let mut it = spec.split(',').filter_map(|v| v.trim().parse::<usize>().ok());
    let (Some(x), Some(y)) = (it.next(), it.next()) else {
        return;
    };
    let o = y * stride + x * 4;
    if o + 4 <= buf.len() {
        eprintln!(
            "[bb] PROBE {stage} slot={slot} ({x},{y}) = [{},{},{},{}]",
            buf[o],
            buf[o + 1],
            buf[o + 2],
            buf[o + 3]
        );
    }
}

/// xdg_popup configure callback
extern "C" fn popup_configure(
    data: *mut c_void,
    _xdg_popup: *mut defines::xdg_popup,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    if data.is_null() {
        log_error!(
            LogCategory::Platform,
            "[xdg_popup] configure: null data pointer!"
        );
        return;
    }

    log_debug!(
        LogCategory::Platform,
        "[xdg_popup] configure: x={}, y={}, width={}, height={}",
        x,
        y,
        width,
        height
    );
    // Compositor has positioned the popup
    // We could resize the popup here if needed
}

/// xdg_popup done callback - popup was dismissed by compositor
extern "C" fn popup_done(data: *mut c_void, _xdg_popup: *mut defines::xdg_popup) {
    if data.is_null() {
        log_error!(
            LogCategory::Platform,
            "[xdg_popup] popup_done: null data pointer!"
        );
        return;
    }

    log_debug!(
        LogCategory::Platform,
        "[xdg_popup] popup_done: compositor dismissed popup"
    );

    unsafe {
        let ctx = &*(data as *const PopupListenerContext);
        // Only signal dismissal; `WaylandPopup::close()` destroys the proxies on the next loop iteration.
        ctx.dismissed.set(true);
    }
}

#[cfg(test)]
mod display_error_event_tests {
    use super::find_display_error_event;

    fn message(object: u32, opcode: u32, args: &[u8]) -> Vec<u8> {
        let mut m = Vec::new();
        m.extend_from_slice(&object.to_ne_bytes());
        m.extend_from_slice(&(((8 + args.len() as u32) << 16) | opcode).to_ne_bytes());
        m.extend_from_slice(args);
        m
    }

    fn error_event(object: u32, code: u32, text: &str) -> Vec<u8> {
        let mut args = Vec::new();
        args.extend_from_slice(&object.to_ne_bytes());
        args.extend_from_slice(&code.to_ne_bytes());
        args.extend_from_slice(&(text.len() as u32 + 1).to_ne_bytes());
        args.extend_from_slice(text.as_bytes());
        args.push(0);
        while args.len() % 4 != 0 {
            args.push(0);
        }
        message(1, 0, &args)
    }

    #[test]
    fn finds_the_error_behind_other_events() {
        let mut stream = message(25, 2, &[0; 12]); // a wl_pointer.motion
        stream.extend(message(1, 1, &7u32.to_ne_bytes())); // wl_display.delete_id
        stream.extend(error_event(32, 1, "invalid destination size"));
        assert_eq!(
            find_display_error_event(&stream),
            Some((32, 1, "invalid destination size".to_string()))
        );
    }

    #[test]
    fn finds_the_error_when_the_peek_starts_mid_message() {
        let mut stream = message(25, 2, &[0; 12]);
        stream.extend(error_event(4278190082, 0, "x"));
        assert_eq!(
            find_display_error_event(&stream[6..]),
            Some((4278190082, 0, "x".to_string()))
        );
    }

    #[test]
    fn a_truncated_or_inconsistent_error_is_not_reported() {
        let full = error_event(32, 1, "invalid destination size");
        assert_eq!(find_display_error_event(&full[..full.len() - 4]), None);
        let mut bad_size = full.clone();
        bad_size[6] = bad_size[6].wrapping_add(4); // header size no longer matches
        assert_eq!(find_display_error_event(&bad_size), None);
        assert_eq!(
            find_display_error_event(&message(1, 1, &7u32.to_ne_bytes())),
            None
        );
        assert_eq!(find_display_error_event(&[]), None);
    }
}

#[cfg(test)]
mod primary_selection_tests {
    use azul_core::events::MouseButton;

    use super::primary_paste_wanted;

    /// Verify middle-click primary paste triggers on button release rather than press.
    #[test]
    fn middle_click_pastes_on_release_only() {
        assert!(primary_paste_wanted(MouseButton::Middle, false, true));
        assert!(!primary_paste_wanted(MouseButton::Middle, true, true));
    }

    /// Verify middle-click without an editable focus target skips primary-selection reads.
    #[test]
    fn a_middle_click_outside_an_editable_costs_nothing() {
        assert!(!primary_paste_wanted(MouseButton::Middle, false, false));
    }

    /// Verify left and right button releases never trigger primary paste.
    #[test]
    fn the_other_buttons_never_paste() {
        assert!(!primary_paste_wanted(MouseButton::Left, false, true));
        assert!(!primary_paste_wanted(MouseButton::Right, false, true));
    }
}

#[cfg(test)]
mod trim_surrounding_text_tests {
    use super::trim_surrounding_text;

    const BUDGET: usize = 3800;

    #[test]
    fn small_text_passes_through_untouched() {
        let t = "hello world";
        let (r, c, a) = trim_surrounding_text(t, 5, 2);
        assert_eq!(r, 0..t.len());
        assert_eq!((c, a), (5, 2));
    }

    #[test]
    fn huge_text_is_bounded_and_offsets_stay_inside() {
        // The miniword crash case: a document paragraph far over the budget.
        let t = "x".repeat(60_000);
        let (r, c, a) = trim_surrounding_text(&t, 30_000, 29_990);
        assert!(
            r.end - r.start <= BUDGET,
            "window {} exceeds the budget",
            r.end - r.start
        );
        assert!(c >= 0 && (c as usize) <= r.end - r.start);
        assert!(a >= 0 && (a as usize) <= r.end - r.start);
        // The cursor's absolute position must be preserved relative to the window.
        assert_eq!(r.start + c as usize, 30_000);
        assert_eq!(r.start + a as usize, 29_990);
    }

    #[test]
    fn multibyte_boundaries_are_never_split() {
        // 4-byte scalars everywhere: any non-boundary cut would panic at the
        // slice (or send invalid UTF-8 — its own protocol violation).
        let t = "\u{1F600}".repeat(2_000); // 8000 bytes
        let (r, _c, _a) = trim_surrounding_text(&t, 4_000, 4_000);
        assert!(t.is_char_boundary(r.start) && t.is_char_boundary(r.end));
        assert!(r.end - r.start <= BUDGET);
        let _slice = &t[r.clone()]; // must not panic
    }

    #[test]
    fn selection_wider_than_the_budget_keeps_the_cursor() {
        let t = "y".repeat(20_000);
        let (r, c, a) = trim_surrounding_text(&t, 15_000, 1_000); // 14 KB selection
        assert!(r.end - r.start <= BUDGET);
        assert_eq!(r.start + c as usize, 15_000, "cursor must stay exact");
        // Anchor cannot fit — clamped to the window, still valid.
        assert!((a as usize) <= r.end - r.start);
    }

    #[test]
    fn out_of_range_offsets_are_clamped_not_fatal() {
        let t = "abc";
        let (r, c, a) = trim_surrounding_text(t, 999, 999);
        assert_eq!(r, 0..3);
        assert_eq!((c, a), (3, 3));
    }

    #[test]
    fn cursor_at_the_very_end_of_a_huge_text() {
        let t = "z".repeat(10_000);
        let (r, c, _a) = trim_surrounding_text(&t, 10_000, 10_000);
        assert!(r.end - r.start <= BUDGET);
        assert_eq!(
            r.end, 10_000,
            "window must reach the end to contain the cursor"
        );
        assert_eq!(r.start + c as usize, 10_000);
    }
}

#[cfg(test)]
mod wayland_input_state_tests {
    use azul_core::{
        events::MouseButton,
        window::{KeyboardState, MouseState, VirtualKeyCode},
    };

    use super::{
        apply_key_state_change, axis_frame_delta, axis_source_is_trackpad, set_mouse_button_down,
        WHEEL_TICK_PIXELS, WL_AXIS_SOURCE_CONTINUOUS, WL_AXIS_SOURCE_FINGER, WL_AXIS_SOURCE_WHEEL,
    };

    type PressedKeyVks = std::collections::BTreeMap<u32, VirtualKeyCode>;

    /// evdev keycodes (`wl_keyboard.key` reports these raw, xkb adds 8).
    const KEY_BACKSPACE: u32 = 14;
    const KEY_LEFTCTRL: u32 = 29;
    const KEY_Q: u32 = 16;

    fn press(
        state: &mut KeyboardState,
        map: &mut PressedKeyVks,
        key: u32,
        vk: Option<VirtualKeyCode>,
    ) {
        apply_key_state_change(state, map, key, vk, true);
    }

    fn release(
        state: &mut KeyboardState,
        map: &mut PressedKeyVks,
        key: u32,
        vk: Option<VirtualKeyCode>,
    ) {
        apply_key_state_change(state, map, key, vk, false);
    }

    /// Verify key release clears `current_virtual_keycode` so `VirtualKeyUp` diffs emit.
    #[test]
    fn a_release_clears_the_current_keycode() {
        let mut state = KeyboardState::default();
        let mut map = PressedKeyVks::new();

        press(
            &mut state,
            &mut map,
            KEY_BACKSPACE,
            Some(VirtualKeyCode::Back),
        );
        assert_eq!(
            state.current_virtual_keycode.into_option(),
            Some(VirtualKeyCode::Back)
        );

        release(
            &mut state,
            &mut map,
            KEY_BACKSPACE,
            Some(VirtualKeyCode::Back),
        );
        assert_eq!(
            state.current_virtual_keycode.into_option(),
            None,
            "a stale Some(vk) makes VirtualKeyUp unreachable"
        );
        assert!(state.pressed_virtual_keycodes.as_ref().is_empty());
        assert!(state.pressed_scancodes.as_ref().is_empty());
        assert!(map.is_empty());
    }

    /// Verify tapping the same key twice emits two `KeyDown` transitions via the `None` gap.
    #[test]
    fn tapping_one_key_twice_produces_two_separate_downs() {
        let mut state = KeyboardState::default();
        let mut map = PressedKeyVks::new();

        for tap in 0..2 {
            press(
                &mut state,
                &mut map,
                KEY_BACKSPACE,
                Some(VirtualKeyCode::Back),
            );
            assert_eq!(
                state.current_virtual_keycode.into_option(),
                Some(VirtualKeyCode::Back),
                "tap {tap}"
            );
            release(
                &mut state,
                &mut map,
                KEY_BACKSPACE,
                Some(VirtualKeyCode::Back),
            );
            assert_eq!(
                state.current_virtual_keycode.into_option(),
                None,
                "tap {tap} must end at None so the next press is a fresh transition"
            );
        }
    }

    /// Verify unmapped keysyms leave `current_virtual_keycode` as `None` instead of fabricating `Escape`.
    #[test]
    fn an_unmapped_keysym_invents_no_key() {
        let mut state = KeyboardState::default();
        let mut map = PressedKeyVks::new();

        press(&mut state, &mut map, 47, None);
        assert_eq!(state.current_virtual_keycode.into_option(), None);
        assert!(state.pressed_virtual_keycodes.as_ref().is_empty());
        assert!(map.is_empty(), "nothing to undo means nothing recorded");
        assert_eq!(
            state.pressed_scancodes.as_ref().len(),
            1,
            "the PHYSICAL key list is still written — key repeat reads it"
        );
        assert_eq!(state.pressed_scancodes.as_ref()[0], 47);

        release(&mut state, &mut map, 47, None);
        assert!(state.pressed_scancodes.as_ref().is_empty());
    }

    /// Verify key release removes the press-time virtual keycode even when modifier release changes the keysym.
    #[test]
    fn a_release_removes_the_code_the_press_recorded() {
        let mut state = KeyboardState::default();
        let mut map = PressedKeyVks::new();

        press(&mut state, &mut map, KEY_Q, Some(VirtualKeyCode::Key2));
        assert!(state.is_key_down(VirtualKeyCode::Key2));

        release(&mut state, &mut map, KEY_Q, Some(VirtualKeyCode::Q));
        assert!(
            state.pressed_virtual_keycodes.as_ref().is_empty(),
            "left over: {:?}",
            state.pressed_virtual_keycodes.as_ref()
        );
        assert!(map.is_empty());
    }

    /// Verify modifier releases with unmapped release keysyms still clear derived modifier state.
    #[test]
    fn a_release_that_resolves_to_nothing_still_lifts_the_modifier() {
        let mut state = KeyboardState::default();
        let mut map = PressedKeyVks::new();

        press(
            &mut state,
            &mut map,
            KEY_LEFTCTRL,
            Some(VirtualKeyCode::LControl),
        );
        assert!(state.ctrl_down());

        release(&mut state, &mut map, KEY_LEFTCTRL, None);
        assert!(!state.ctrl_down());
    }

    /// Verify updating one mouse button flag leaves other held buttons intact.
    #[test]
    fn a_press_writes_exactly_one_button_flag() {
        let mut mouse = MouseState::default();

        set_mouse_button_down(&mut mouse, MouseButton::Left, true);
        assert!(mouse.left_down);

        set_mouse_button_down(&mut mouse, MouseButton::Right, true);
        assert!(
            mouse.left_down,
            "the drag in progress must survive a second button"
        );
        assert!(mouse.right_down);
        assert!(!mouse.middle_down);

        set_mouse_button_down(&mut mouse, MouseButton::Right, false);
        assert!(mouse.left_down);
        assert!(!mouse.right_down);

        set_mouse_button_down(&mut mouse, MouseButton::Middle, true);
        assert!(mouse.left_down);
        assert!(mouse.middle_down);
    }

    /// A button with no flag of its own must leave all three alone rather than
    /// fall into a catch-all that clears them.
    #[test]
    fn an_extra_button_touches_nothing() {
        let mut mouse = MouseState::default();
        mouse.left_down = true;
        mouse.middle_down = true;

        set_mouse_button_down(&mut mouse, MouseButton::Other(9), true);
        assert!(mouse.left_down);
        assert!(mouse.middle_down);
        assert!(!mouse.right_down);
    }

    /// Verify discrete wheel detents scale by `WHEEL_TICK_PIXELS` (20 px) rather than compositor raw deltas.
    #[test]
    fn a_wheel_detent_is_worth_the_shared_tick_distance() {
        assert_eq!(
            axis_frame_delta(false, (0.0, -12.0), (0.0, -1.0)),
            (0.0, -WHEEL_TICK_PIXELS)
        );
        assert_eq!(
            axis_frame_delta(false, (0.0, -36.0), (0.0, -3.0)),
            (0.0, -3.0 * WHEEL_TICK_PIXELS)
        );
        assert_eq!(WHEEL_TICK_PIXELS, 20.0, "the cross-backend detent distance");
    }

    /// Verify trackpad frames pass raw pixel deltas through without discrete-detent scaling.
    #[test]
    fn a_trackpad_frame_keeps_its_pixel_deltas() {
        assert_eq!(
            axis_frame_delta(true, (0.0, -7.5), (0.0, -1.0)),
            (0.0, -7.5)
        );
    }

    /// Verify frames without an `axis_discrete` count fall back to the raw axis value.
    #[test]
    fn a_frame_without_a_detent_count_falls_back_to_the_raw_value() {
        assert_eq!(
            axis_frame_delta(false, (0.0, -10.0), (0.0, 0.0)),
            (0.0, -10.0)
        );
    }

    /// Both axes of one frame are one scroll, so both must survive the flush.
    #[test]
    fn a_diagonal_frame_keeps_both_axes() {
        assert_eq!(
            axis_frame_delta(false, (-5.0, -10.0), (-1.0, -2.0)),
            (-WHEEL_TICK_PIXELS, -2.0 * WHEEL_TICK_PIXELS)
        );
    }

    /// Verify only finger and continuous `wl_pointer.axis_source` values classify as trackpad input.
    #[test]
    fn only_finger_and_continuous_sources_are_trackpads() {
        assert!(!axis_source_is_trackpad(WL_AXIS_SOURCE_WHEEL));
        assert!(axis_source_is_trackpad(WL_AXIS_SOURCE_FINGER));
        assert!(axis_source_is_trackpad(WL_AXIS_SOURCE_CONTINUOUS));
    }
}

#[cfg(test)]
mod popup_axis_tests {
    //! Source-level checks ensuring pointer axis frames route to an open
    //! menu popup after accumulator draining rather than scrolling the parent.

    /// The body of a free-standing `fn <name>` in this module's source, up to
    /// the first line that is de-indented back to its own `fn` level.
    fn body_of(name: &str) -> String {
        let source = include_str!("mod.rs");
        let source = source.split_once("mod popup_axis_tests {").map_or(source, |(b, _)| b);
        let start = source
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("{name} exists"));
        let rest = &source[start..];
        let end = rest[1..]
            .find("\n    fn ")
            .map_or(rest.len(), |i| i + 1);
        rest[..end].to_string()
    }

    #[test]
    fn an_axis_frame_stops_at_an_open_popup_like_every_other_pointer_event() {
        for flush in ["flush_pending_axis", "flush_seat_axis"] {
            let body = body_of(flush);
            assert!(
                body.contains("pointer_over_popup"),
                "{flush} delivers the wheel to the parent while a popup is open, so scrolling \
                 over a menu scrolls the page behind it"
            );
        }
    }

    #[test]
    fn the_frame_reaches_the_popup_rather_than_being_dropped() {
        // A menu is a list, and a list longer than the output scrolls itself.
        for flush in ["flush_pending_axis", "flush_seat_axis"] {
            let body = body_of(flush);
            assert!(
                body.contains("popup.pointer_axis("),
                "{flush} swallows the wheel over an open menu instead of scrolling the menu"
            );
        }
    }

    #[test]
    fn the_guard_runs_after_the_accumulators_are_drained() {
        // Consumed, not deferred: a frame held back would be replayed against
        // the parent the moment the menu closed.
        for flush in ["flush_pending_axis", "flush_seat_axis"] {
            let body = body_of(flush);
            let drained = body.find("std::mem::replace").expect("the frame is drained");
            let guarded = body.find("pointer_over_popup").expect("the guard is there");
            assert!(
                drained < guarded,
                "{flush} returns before draining its accumulators"
            );
        }
    }
}

#[cfg(test)]
mod native_backbuffer_slot_ownership {
    use super::{next_writable_slot, popup_paint_slot};

    /// The toplevel path's rule, for contrast with the popup's.
    #[test]
    fn a_paint_rotates_away_from_a_slot_the_compositor_holds() {
        assert_eq!(next_writable_slot(0, [false, false]), Some(0));
        assert_eq!(next_writable_slot(0, [true, false]), Some(1));
        assert_eq!(next_writable_slot(1, [false, true]), Some(0));
        assert_eq!(next_writable_slot(1, [false, false]), Some(1));
    }

    /// Verify popup repaints select the alternate buffer slot while the active slot is compositor-held.
    #[test]
    fn a_popup_repaint_never_writes_a_slot_the_compositor_holds() {
        // Frame 1: neither slot is held.
        let mut busy = [false, false];
        let first = popup_paint_slot(0, busy).expect("a free slot");
        // attach + commit hands it to the compositor.
        busy[first] = true;

        // Frame 2 - a hover, a submenu opening, a scroll inside the menu -
        // arrives before any `wl_buffer.release`.
        let second = popup_paint_slot(first, busy).expect("the other slot is free");
        assert_ne!(
            second, first,
            "the popup repainted the slot the compositor still holds"
        );

        // And once the compositor gives the first one back, it may be reused.
        busy[second] = true;
        busy[first] = false;
        assert_eq!(popup_paint_slot(second, busy), Some(first));
    }

    /// Both slots held = no paint at all. Skipping is the only correct answer;
    /// picking one anyway is the same protocol violation.
    #[test]
    fn a_paint_with_both_slots_held_is_skipped() {
        assert_eq!(next_writable_slot(0, [true, true]), None);
        assert_eq!(popup_paint_slot(0, [true, true]), None);
        assert_eq!(popup_paint_slot(1, [true, true]), None);
    }
}
