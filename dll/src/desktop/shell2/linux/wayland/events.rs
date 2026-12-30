//! Wayland event handling and IME support.

use std::{
    ffi::{c_char, c_void, CStr},
    os::unix::io::FromRawFd,
};

use azul_core::{
    events::MouseButton,
    window::{VirtualKeyCode, WindowFrame},
};

use super::{
    super::{
        super::common::{
            clipboard::MAX_FLAVOR_BYTES, debug_server::LogCategory, event::PlatformWindow,
            finger_pan::EventTime,
        },
        common::compose::{ComposeAction, ComposeSequencer},
    },
    clipboard::SourceId,
    defines,
    defines::*,
    WaylandWindow,
};
use crate::{log_debug, log_error, log_info, log_trace, log_warn};

// -- State for input devices --

/// XKB keyboard state for translating Wayland key events into keysyms.
pub(super) struct WaylandKeyboardState {
    pub(super) context: *mut xkb_context,
    pub(super) keymap: *mut xkb_keymap,
    pub(super) state: *mut xkb_state,
    /// Dead keys / the Compose key. `None` when the locale has no Compose
    /// file or libxkbcommon predates the compose API; the key path then falls
    /// back to the raw keysym, which is what it did everywhere before.
    pub(super) compose: Option<ComposeSequencer>,
}

impl WaylandKeyboardState {
    pub(super) fn new() -> Self {
        Self {
            context: std::ptr::null_mut(),
            keymap: std::ptr::null_mut(),
            state: std::ptr::null_mut(),
            compose: None,
        }
    }
}

/// Tracks Wayland pointer (mouse) state including cursor theme and current button.
pub(super) struct PointerState {
    /// The wl_pointer object from Wayland
    pub(super) pointer: *mut super::defines::wl_pointer,
    /// The serial of the last pointer event, used for requests like popups or moves.
    pub(super) serial: u32,
    /// The serial of the last press: a compositor moves a window and opens its menu for a press, not for a release.
    pub(super) press_serial: u32,
    /// Tracks which button was pressed down to distinguish clicks from drags.
    pub(super) button_down: Option<MouseButton>,
    /// Current cursor theme (loaded once)
    pub(super) cursor_theme: *mut super::defines::wl_cursor_theme,
    /// Dedicated surface for cursor (reused instead of creating/destroying)
    pub(super) cursor_surface: *mut super::defines::wl_surface,
}

/// Per-frame accumulator for the tablet tool (pen); fed on the tool `frame` event.
#[derive(Default, Clone, Copy)]
pub struct TabletPenPending {
    pub position: azul_core::geom::LogicalPosition,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub rotation: f32,
    pub in_contact: bool,
    pub is_eraser: bool,
    pub tool_id: u64,
    /// Either barrel button (`BTN_STYLUS` / `BTN_STYLUS2`) held.
    pub barrel_button: bool,
    /// Between `proximity_in` and `proximity_out`; when false, the frame handler clears pen state and releases synthesized pointer buttons.
    pub in_proximity: bool,
    /// Hover distance while in proximity, normalized 0.0-1.0 against the
    /// tool's own sensing range. 0.0 = touching or not reported.
    pub distance: f32,
    /// Airbrush wheel (`slider`), normalized. 0.0 = not reported.
    pub tangential: f32,
    /// USB vid/pid composite of the tablet for this proximity session (`0` falls back to the last-announced tablet).
    pub device_id: u64,
}

/// One-shot descriptive metadata for a `zwp_tablet_tool_v2` (pen vs. eraser, serial, Wacom hardware ID).
///
/// Stored per tool proxy because these events arrive once at tool announcement rather than per
/// proximity; `proximity_in` copies them into the shared [`TabletPenPending`] accumulator.
#[derive(Debug, Clone, Copy, Default)]
pub struct TabletToolStatic {
    pub is_eraser: bool,
    /// `hardware_serial` (hi << 32 | lo). 0 when the tool has none.
    pub serial: u64,
    /// `hardware_id_wacom` (hi << 32 | lo). 0 when not a Wacom-id tool.
    pub wacom_id: u64,
    /// `TABLET_CAP_*` bitset accumulated from the tool's `capability` events.
    pub capabilities: u32,
}

/// Descriptive metadata for a `zwp_tablet_v2` device (name, USB IDs, device path) from one-shot init events.
#[derive(Debug, Clone, Default)]
pub struct TabletStatic {
    pub name: String,
    pub vendor_id: u32,
    pub product_id: u32,
    /// Kernel device node (`/dev/input/event..`), from the `path` event.
    pub path: String,
}

/// Descriptive data of the announced `zwp_tablet_pad_v2` (button count +
/// whether any group carries a ring / strip). `None` on the window = no pad.
#[derive(Debug, Clone, Copy, Default)]
pub struct TabletPadStatic {
    pub buttons: u32,
    pub has_ring: bool,
    pub has_strip: bool,
}

/// Pad state accumulated between `frame` events, mirroring `TabletPenPending`.
#[derive(Debug, Clone, Copy, Default)]
pub struct TabletPadPending {
    pub express_keys: u32,
    pub touch_ring: f32,
    pub touch_ring_active: bool,
    /// Touch-strip position, tracked separately from the touch ring (e.g., Intuos Pro has both).
    pub strip: f32,
    pub strip_active: bool,
    /// Dial rotation accumulated since the last pad frame, in radians.
    pub dial_delta: f32,
    /// Which mode the pad's button group is in, and how many it has.
    pub mode: u32,
    pub mode_count: u32,
}

impl PointerState {
    pub(super) fn new() -> Self {
        Self {
            pointer: std::ptr::null_mut(),
            serial: 0,
            press_serial: 0,
            button_down: None,
            cursor_theme: std::ptr::null_mut(),
            cursor_surface: std::ptr::null_mut(),
        }
    }
}

// -- Static listener tables --
// These must be `static` because wl_proxy_add_listener stores the pointer
// without copying. A stack-local struct would become a dangling pointer.

static XDG_WM_BASE_LISTENER: xdg_wm_base_listener = xdg_wm_base_listener {
    ping: xdg_wm_base_ping_handler,
};

/// `wl_shm.format`: records compositor ABGR8888 support (matching CPU renderer RGBA byte order).
/// Formats are compositor-wide, so a process-global flag suffices across multiple windows.
extern "C" fn wl_shm_format_handler(_data: *mut c_void, _shm: *mut defines::wl_shm, format: u32) {
    // Log every received format so listener silence is distinguishable from missing ABGR8888 support.
    crate::log_debug!(
        super::super::super::common::debug_server::LogCategory::Platform,
        "[native-bb] wl_shm.format advertised: {:#010x}",
        format
    );
    if format == defines::WL_SHM_FORMAT_ABGR8888 {
        super::SHM_ABGR8888_ADVERTISED.store(true, core::sync::atomic::Ordering::Relaxed);
    }
}

static WL_SHM_LISTENER: wl_shm_listener = wl_shm_listener {
    format: wl_shm_format_handler,
};

static WL_SEAT_LISTENER: wl_seat_listener = wl_seat_listener {
    capabilities: seat_capabilities_handler,
    name: seat_name_handler,
};

static WL_OUTPUT_LISTENER: wl_output_listener = wl_output_listener {
    geometry: wl_output_geometry_handler,
    mode: wl_output_mode_handler,
    done: wl_output_done_handler,
    scale: wl_output_scale_handler,
};

static WL_POINTER_LISTENER: wl_pointer_listener = wl_pointer_listener {
    enter: pointer_enter_handler,
    leave: pointer_leave_handler,
    motion: pointer_motion_handler,
    button: pointer_button_handler,
    axis: pointer_axis_handler,
    frame: pointer_frame_handler,
    axis_source: pointer_axis_source_handler,
    axis_stop: pointer_axis_stop_handler,
    axis_discrete: pointer_axis_discrete_handler,
    axis_value120: pointer_axis_value120_handler,
    axis_relative_direction: pointer_axis_relative_direction_handler,
};

static WL_KEYBOARD_LISTENER: wl_keyboard_listener = wl_keyboard_listener {
    keymap: keyboard_keymap_handler,
    enter: keyboard_enter_handler,
    leave: keyboard_leave_handler,
    key: keyboard_key_handler,
    modifiers: keyboard_modifiers_handler,
    repeat_info: keyboard_repeat_info_handler,
};

static ZWP_TEXT_INPUT_V3_LISTENER: defines::zwp_text_input_v3_listener =
    defines::zwp_text_input_v3_listener {
        enter: text_input_enter_handler,
        leave: text_input_leave_handler,
        preedit_string: text_input_preedit_string_handler,
        commit_string: text_input_commit_string_handler,
        delete_surrounding_text: text_input_delete_surrounding_text_handler,
        done: text_input_done_handler,
    };

// -- Listener Implementations --

// wl_output listener handlers
extern "C" fn wl_output_geometry_handler(
    data: *mut c_void,
    output: *mut wl_output,
    x: i32,
    y: i32,
    _physical_width: i32,
    _physical_height: i32,
    _subpixel: i32,
    make: *const c_char,
    model: *const c_char,
    _transform: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // Find the MonitorState for this output
    if let Some(monitor) = window.known_outputs.iter_mut().find(|m| m.proxy == output) {
        monitor.x = x;
        monitor.y = y;

        if !make.is_null() {
            if let Ok(make_str) = unsafe { CStr::from_ptr(make).to_str() } {
                monitor.make = make_str.to_string();
            }
        }

        if !model.is_null() {
            if let Ok(model_str) = unsafe { CStr::from_ptr(model).to_str() } {
                monitor.model = model_str.to_string();
            }
        }
    }
}

extern "C" fn wl_output_mode_handler(
    data: *mut c_void,
    output: *mut wl_output,
    _flags: u32,
    width: i32,
    height: i32,
    refresh: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // Find the MonitorState for this output and update dimensions
    if let Some(monitor) = window.known_outputs.iter_mut().find(|m| m.proxy == output) {
        monitor.width = width;
        monitor.height = height;
        // Preserve compositor refresh rate so the frame pacer does not fall back to 60 Hz on high-refresh panels.
        monitor.refresh_mhz = refresh;
    }
}

extern "C" fn wl_output_done_handler(data: *mut c_void, _output: *mut wl_output) {
    // `done` atomically commits output geometry, mode, and scale; publish monitor info here instead of
    // shelling out to external compositor tools (which fail on KWin).
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let outputs = window
        .known_outputs
        .iter()
        .filter(|m| m.width > 0 && m.height > 0)
        .map(|m| crate::desktop::display::WaylandOutput {
            name: m.name.clone(),
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            scale: m.scale,
            refresh_mhz: m.refresh_mhz,
            make: m.make.clone(),
            model: m.model.clone(),
        })
        .collect();
    let changed = crate::desktop::display::publish_wayland_outputs(outputs);

    // Refresh the memoized monitor list on the first `wl_output.done` (which arrives after initial
    // window creation) so the app sees actual outputs instead of the fallback placeholder.
    if changed {
        if let Some(ref mut lw) = window.common.layout_window {
            if let Ok(mut guard) = lw.monitors.lock() {
                *guard = crate::desktop::display::refresh_monitors();
            }
        }
    }
}

extern "C" fn wl_output_scale_handler(data: *mut c_void, output: *mut wl_output, factor: i32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // Find the MonitorState for this output and update scale
    if let Some(monitor) = window.known_outputs.iter_mut().find(|m| m.proxy == output) {
        monitor.scale = factor;
    }
}

// wl_surface listener handlers
pub(super) extern "C" fn wl_surface_enter_handler(
    data: *mut c_void,
    _surface: *mut wl_surface,
    output: *mut wl_output,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // Add this output to current_outputs if not already present
    if !window.current_outputs.contains(&output) {
        window.current_outputs.push(output);
    }

    // Fractional-scale protocol active? Then it — not the integer wl_output
    // scale — owns size.dpi (the compositor sends preferred_scale on monitor
    // changes too). Keep the output bookkeeping above, skip the dpi update.
    if window.preferred_scale_120.is_some() {
        return;
    }

    // Check if scale factor changed (entered monitor with different DPI)
    let new_scale = window.calculate_current_scale_factor();
    let old_dpi = window.common.current_window_state().size.dpi;
    let new_dpi = (new_scale * 96.0) as u32;

    // Only regenerate if DPI changed significantly
    if (new_dpi as i32 - old_dpi as i32).abs() > 1 {
        log_info!(
            LogCategory::Window,
            "[Wayland DPI Change] {} -> {} (entered new monitor)",
            old_dpi,
            new_dpi
        );
        apply_os_dpi_change(window, new_dpi);
    }
}

/// Repaints and recreates shm buffers when compositor scale changes without changing rounded `size.dpi`.
fn apply_frame_scale_change(window: &mut WaylandWindow) {
    #[cfg(feature = "cpurender")]
    {
        window.cpu_backend.force_full_repaint = true;
    }
    window.publish_frame_factor();
    let (w, h) = {
        let d = &window.common.current_window_state().size.dimensions;
        (d.width as i32, d.height as i32)
    };
    window.resize_surface(w, h);
    window.request_redraw();
}

/// Applies an OS-driven DPI change: snapshots baseline, updates `size.dpi`, recreates shm buffers,
/// schedules a frame, and runs `process_window_events` so `WindowDpiChanged` is not dropped.
fn apply_os_dpi_change(window: &mut WaylandWindow, new_dpi: u32) {
    window.snapshot_window_state_baseline("wayland.apply_os_dpi_change");
    // Source = Os: the compositor already applied the scale, so the write lands
    // in `current` AND the OS-sync baseline, and never in `previous_window_state`
    // (the event delta the pass at the bottom consumes).
    window.common.update_window_state(
        crate::desktop::shell2::common::event::WindowStateSource::Os,
        |ws| {
            ws.size.dpi = new_dpi;
        },
    );
    // Force a full repaint on scale change; logical display-list diffs do not match old physical buffers.
    #[cfg(feature = "cpurender")]
    {
        window.cpu_backend.force_full_repaint = true;
    }
    // The layout side learns the frame's factor before it lays out for it.
    window.publish_frame_factor();
    window
        .common
        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
    // Recreate shm buffers at the new physical size (`logical * scale`) so copies are not clamped.
    let (w, h) = {
        let d = &window.common.current_window_state().size.dimensions;
        (d.width as i32, d.height as i32)
    };
    window.resize_surface(w, h);
    // Schedule a frame immediately because Wayland does not emit expose events after monitor switches.
    window.request_redraw();

    let result = window.process_window_events(0);
    window.handle_process_event_result(result);
}

pub(super) extern "C" fn wl_surface_leave_handler(
    data: *mut c_void,
    _surface: *mut wl_surface,
    output: *mut wl_output,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // Remove this output from current_outputs
    window.current_outputs.retain(|&o| o != output);

    // Fractional-scale protocol owns size.dpi when active (see enter handler).
    if window.preferred_scale_120.is_some() {
        return;
    }

    // Check if scale factor changed (left monitor, now on different monitor)
    let new_scale = window.calculate_current_scale_factor();
    let old_dpi = window.common.current_window_state().size.dpi;
    let new_dpi = (new_scale * 96.0) as u32;

    // Only regenerate if DPI changed significantly
    if (new_dpi as i32 - old_dpi as i32).abs() > 1 {
        log_info!(
            LogCategory::Window,
            "[Wayland DPI Change] {} -> {} (left monitor)",
            old_dpi,
            new_dpi
        );
        apply_os_dpi_change(window, new_dpi);
    }
}

/// Handles `wp_fractional_scale_v1.preferred_scale` (scale * 120: 120 = 1.0, 144 = 1.2, 180 = 1.5).
///
/// Takes DPI ownership (`size.dpi = scale * 96`), recreates shm buffers at the new physical size,
/// relayouts, and schedules a full repaint while keeping `WindowSize.dimensions` logical.
pub(super) extern "C" fn wp_fractional_scale_preferred_scale_handler(
    data: *mut c_void,
    _fractional_scale: *mut wp_fractional_scale_v1,
    scale_120: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    if scale_120 == 0 || window.preferred_scale_120 == Some(scale_120) {
        return;
    }
    let old_dpi = window.common.current_window_state().size.dpi;
    // dpi = scale × 96 = scale_120 × 96 / 120, rounded to the nearest integer
    // (size.dpi is u32; the exact ×120 value stays in preferred_scale_120).
    let new_dpi = azul_layout::window::present_geometry::dpi_of_preferred_scale(scale_120);
    let factor_before = window.frame_factor();
    window.preferred_scale_120 = Some(scale_120);

    if new_dpi == old_dpi {
        // Skip no-op scale events; still recreate buffers if fractional scale changed without altering rounded integer DPI.
        if window.frame_factor() != factor_before {
            apply_frame_scale_change(window);
        }
        return;
    }

    log_info!(
        LogCategory::Window,
        "[Wayland DPI Change] {} -> {} (wp_fractional_scale preferred_scale = {}/120)",
        old_dpi,
        new_dpi,
        scale_120
    );
    apply_os_dpi_change(window, new_dpi);
}

extern "C" fn xdg_wm_base_ping_handler(data: *mut c_void, shell: *mut xdg_wm_base, serial: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    unsafe { (window.wayland.xdg_wm_base_pong)(shell, serial) };
}

// wl_registry listener
pub(super) extern "C" fn registry_global_handler(
    data: *mut c_void,
    registry: *mut wl_registry,
    name: u32,
    interface: *const c_char,
    version: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let interface_str = unsafe { CStr::from_ptr(interface).to_str().unwrap_or_default() };

    // Track presence of `zwlr_data_control_manager_v1` / `ext_data_control_manager_v1` without binding
    // (a clipboard manager runs externally; we only query presence for shutdown diagnostics).
    super::clipboard::note_global(interface_str);

    match interface_str {
        "wl_compositor" => {
            window.compositor = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    &window.wayland.wl_compositor_interface,
                    version.min(4),
                ) as *mut _
            };
        }
        "wl_subcompositor" => {
            let subcompositor = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    &window.wayland.wl_subcompositor_interface,
                    1,
                ) as *mut _
            };
            window.subcompositor = Some(subcompositor);
        }
        "wl_shm" => {
            window.shm = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    &window.wayland.wl_shm_interface,
                    1,
                ) as *mut _
            };
            // Probe supported `wl_shm` pixel formats during setup roundtrips (falls back to ARGB8888 if unreported).
            if !window.shm.is_null() {
                unsafe {
                    let rc = (window.wayland.wl_proxy_add_listener)(
                        window.shm as *mut wl_proxy,
                        &WL_SHM_LISTENER as *const _ as *const c_void,
                        std::ptr::null_mut(),
                    );
                    // Warn if listener registration fails so silent format-detection failure is visible.
                    if rc != 0 {
                        crate::log_warn!(
                            super::super::super::common::debug_server::LogCategory::Platform,
                            "[native-bb] wl_shm listener attach FAILED (rc={rc}) — format \
                             detection dead, pools stay ARGB8888"
                        );
                    }
                }
            }
        }
        "xdg_wm_base" => {
            window.xdg_wm_base = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    &window.wayland.xdg_wm_base_interface,
                    1,
                ) as *mut _
            };
            unsafe {
                (window.wayland.xdg_wm_base_add_listener)(
                    window.xdg_wm_base,
                    &XDG_WM_BASE_LISTENER,
                    data,
                )
            };
            // Track proxy for `rebind_listeners` once `WaylandWindow` is boxed (listener attaches before move).
            window.track_listener(window.xdg_wm_base);
        }
        "wl_seat" => {
            // Bind up to v9 so `axis_value120` (v8) and `axis_relative_direction` (v9) are delivered.
            let seat_version = version.min(9);
            let seat = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    &window.wayland.wl_seat_interface,
                    seat_version,
                ) as *mut wl_seat
            };
            unsafe { (window.wayland.wl_seat_add_listener)(seat, &WL_SEAT_LISTENER, data) };
            window.track_listener(seat);
            // First `wl_seat` becomes the primary seat; subsequent seats are registered as separate pointer/input seats.
            crate::log_debug!(
                LogCategory::Platform,
                "[Wayland] Bound wl_seat v{} (offered v{}) - {}",
                seat_version,
                version,
                match seat_version {
                    9.. => "high-res wheel + relative-direction available",
                    8 => "high-res wheel (axis_value120) available",
                    _ => "discrete wheel only",
                }
            );
            let seat_id = window.seats.insert(name, seat.cast(), seat_version);
            if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
                window.seat = seat;
                window.seat_version = seat_version;
                unsafe { try_init_tablet(window, data) };
                unsafe { try_init_data_device(window, data) };
                unsafe { try_init_primary_selection(window, data) };
            } else {
                log_info!(
                    LogCategory::Input,
                    "[Wayland] wl_seat global {} bound as an additional pointer seat (id {})",
                    name,
                    seat_id
                );
                // Bind this seat's tablet seat if `zwp_tablet_manager_v2` is already bound.
                unsafe { try_init_seat_tablets(window, data) };
                // Bind per-seat primary-selection device so secondary seats do not clobber primary selection.
                unsafe { try_init_seat_primary_selections(window, data) };
                // Bind per-seat text-input proxy.
                unsafe { try_init_seat_text_inputs(window, data) };
            }
        }
        "zwp_relative_pointer_manager_v1" => {
            window.relative_pointer_manager = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    get_relative_pointer_manager_v1_interface(),
                    1,
                ) as *mut _
            };
            crate::log_debug!(
                LogCategory::Platform,
                "[Wayland] Bound zwp_relative_pointer_manager_v1 - raw motion available"
            );
        }
        "zwp_pointer_constraints_v1" => {
            window.pointer_constraints = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    get_pointer_constraints_v1_interface(),
                    1,
                ) as *mut _
            };
            crate::log_debug!(
                LogCategory::Platform,
                "[Wayland] Bound zwp_pointer_constraints_v1 - pointer lock available"
            );
        }
        "zwp_pointer_gestures_v1" => {
            // Touchpad pinch / swipe / hold. Bound at up to v3 — v1 has swipe
            // and pinch, v2 adds `release`, v3 adds hold.
            let v = version.min(3);
            window.pointer_gestures_version = v;
            window.pointer_gestures = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    get_pointer_gestures_v1_interface(),
                    v,
                ) as *mut _
            };
            crate::log_debug!(
                LogCategory::Platform,
                "[Wayland] Bound zwp_pointer_gestures_v1 v{} - touchpad {}",
                v,
                if v >= 3 {
                    "pinch/swipe/hold"
                } else {
                    "pinch/swipe"
                }
            );
            unsafe { try_init_pointer_gestures(window, data) };
        }
        "zwp_tablet_manager_v2" => {
            window.tablet_manager = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    get_tablet_manager_v2_interface(),
                    version.min(2),
                ) as *mut _
            };
            crate::log_debug!(
                LogCategory::Platform,
                "[Wayland] Bound zwp_tablet_manager_v2 - pen/tablet available"
            );
            unsafe { try_init_tablet(window, data) };
        }
        "wl_data_device_manager" => {
            // Bind at version.min(3): v3 adds the DnD-action negotiation
            // (set_actions/finish/source_actions/action) required by modern
            // compositors. Lower versions skip those (version-gated below).
            let v = version.min(3);
            window.data_device_version = v;
            window.data_device_manager = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    &window.wayland.wl_data_device_manager_interface,
                    v,
                ) as *mut _
            };
            unsafe { try_init_data_device(window, data) };
        }
        "zwp_primary_selection_device_manager_v1" => {
            // Wayland primary selection (select-to-copy / middle-click paste); unstable-v1 only has v1.
            window.primary_selection_manager = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    get_primary_selection_device_manager_v1_interface(),
                    version.min(1),
                ) as *mut _
            };
            crate::log_debug!(
                LogCategory::Platform,
                "[Wayland] Bound zwp_primary_selection_device_manager_v1 - middle-click paste \
                 available"
            );
            unsafe { try_init_primary_selection(window, data) };
            unsafe { try_init_seat_primary_selections(window, data) };
        }
        "wl_output" => {
            let output = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    &window.wayland.wl_output_interface,
                    version.min(3),
                ) as *mut wl_output
            };

            // Add a new MonitorState entry
            use super::MonitorState;
            window.known_outputs.push(MonitorState {
                proxy: output,
                global_name: name,
                name: format!("output-{}", name),
                scale: 1,
                x: 0,
                y: 0,
                width: 0,
                height: 0,
                make: String::new(),
                model: String::new(),
                refresh_mhz: 0,
            });

            // Refresh monitor list when a `wl_output` global is advertised (including initial roundtrip outputs).
            if let Some(ref mut lw) = window.common.layout_window {
                lw.device_event_manager.note_monitor(true);
            }

            unsafe { (window.wayland.wl_output_add_listener)(output, &WL_OUTPUT_LISTENER, data) };
            // Track output proxy for rebinding once `WaylandWindow` is boxed.
            window.track_listener(output);
        }
        "zwp_text_input_manager_v3" => {
            let manager_interface = defines::get_text_input_manager_v3_interface();
            let text_input_interface = defines::get_text_input_v3_interface();

            // Bind via `wl_registry_bind` ("usun" signature) rather than generic proxy marshaling.
            let manager = unsafe {
                (window.wayland.wl_registry_bind)(registry, name, manager_interface, version.min(1))
                    as *mut zwp_text_input_manager_v3
            };

            if !manager.is_null() {
                window.text_input_manager = Some(manager);

                // Create text_input instance via get_text_input(seat)
                // Opcode 1 = get_text_input, args: new_id + seat
                if !window.seat.is_null() {
                    // `get_text_input(id: new_id, seat)` requires a NULL `new_id` slot before `seat` in varargs.
                    let text_input = unsafe {
                        let version =
                            (window.wayland.wl_proxy_get_version)(manager as *mut wl_proxy);
                        if !window.wayland.wl_proxy_marshal_flags.is_null() {
                            type GetFlags = unsafe extern "C" fn(
                                *mut wl_proxy,
                                u32,
                                *const wl_interface,
                                u32,
                                u32,
                                *mut std::ffi::c_void,
                                *mut wl_seat,
                            )
                                -> *mut wl_proxy;
                            let f: GetFlags =
                                std::mem::transmute(window.wayland.wl_proxy_marshal_flags);
                            f(
                                manager as *mut wl_proxy,
                                defines::ZWP_TEXT_INPUT_MANAGER_V3_GET_TEXT_INPUT,
                                text_input_interface,
                                version,
                                0,
                                std::ptr::null_mut(),
                                window.seat,
                            ) as *mut zwp_text_input_v3
                        } else {
                            type GetCtor = unsafe extern "C" fn(
                                *mut wl_proxy,
                                u32,
                                *const wl_interface,
                                *mut std::ffi::c_void,
                                *mut wl_seat,
                            )
                                -> *mut wl_proxy;
                            let f: GetCtor =
                                std::mem::transmute(window.wayland.wl_proxy_marshal_constructor);
                            f(
                                manager as *mut wl_proxy,
                                defines::ZWP_TEXT_INPUT_MANAGER_V3_GET_TEXT_INPUT,
                                text_input_interface,
                                std::ptr::null_mut(),
                                window.seat,
                            ) as *mut zwp_text_input_v3
                        }
                    };

                    if !text_input.is_null() {
                        // Register event listener for text-input events
                        unsafe {
                            (window.wayland.wl_proxy_add_listener)(
                                text_input as *mut wl_proxy,
                                &ZWP_TEXT_INPUT_V3_LISTENER as *const _ as *const c_void,
                                data,
                            )
                        };
                        window.track_listener(text_input);

                        window.text_input = Some(text_input);
                        crate::log_debug!(
                            LogCategory::Platform,
                            "[Wayland] Bound zwp_text_input_v3 - native IME available"
                        );
                    }
                    // Bind text inputs for any already-known secondary seats.
                    unsafe { try_init_seat_text_inputs(window, data) };
                }
            }
        }
        "org_kde_kwin_blur_manager" => {
            // KDE Plasma blur protocol requires a hand-built `wl_interface` (non-null interface required for new_id binds).
            let blur_manager = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    super::defines::get_kde_blur_manager_interface(),
                    version.min(1),
                ) as *mut org_kde_kwin_blur_manager
            };
            if !blur_manager.is_null() {
                window.blur_manager = Some(blur_manager);
                crate::log_debug!(
                    LogCategory::Platform,
                    "[Wayland] Bound org_kde_kwin_blur_manager - blur effects available"
                );
            }
        }
        "wp_fractional_scale_manager_v1" => {
            // Staging `wp_fractional_scale_v1` (reports scale * 120); uses a hand-built interface.
            let mgr = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    super::defines::get_wp_fractional_scale_manager_v1_interface(),
                    version.min(1),
                ) as *mut wp_fractional_scale_manager_v1
            };
            if !mgr.is_null() {
                window.fractional_scale_manager = Some(mgr);
                crate::log_debug!(
                    LogCategory::Platform,
                    "[Wayland] Bound wp_fractional_scale_manager_v1 - fractional scaling available"
                );
            }
        }
        "wp_viewporter" => {
            // Stable `wp_viewporter` (`set_destination` maps physical buffers to logical surface size for fractional scaling).
            let vpr = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    super::defines::get_wp_viewporter_interface(),
                    version.min(1),
                ) as *mut wp_viewporter
            };
            if !vpr.is_null() {
                window.viewporter = Some(vpr);
                crate::log_debug!(
                    LogCategory::Platform,
                    "[Wayland] Bound wp_viewporter - viewport scaling available"
                );
            }
        }
        "xdg_activation_v1" => {
            // Staging `xdg_activation_v1` for raising windows via externally minted tokens (e.g., notification clicks).
            let activation = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    super::defines::get_xdg_activation_v1_interface(),
                    version.min(1),
                ) as *mut super::defines::xdg_activation_v1
            };
            if !activation.is_null() {
                window.xdg_activation = Some(activation);
                crate::log_debug!(
                    LogCategory::Platform,
                    "[Wayland] Bound xdg_activation_v1 - notification clicks can raise the window"
                );
            }
        }
        "zxdg_decoration_manager_v1" => {
            // Unstable `zxdg_decoration_manager_v1` for negotiating server-side vs. client-side window decorations.
            let mgr = unsafe {
                (window.wayland.wl_registry_bind)(
                    registry,
                    name,
                    super::defines::get_zxdg_decoration_manager_v1_interface(),
                    version.min(1),
                ) as *mut zxdg_decoration_manager_v1
            };
            if !mgr.is_null() {
                window.decoration_manager = Some(mgr);
                crate::log_debug!(
                    LogCategory::Platform,
                    "[Wayland] Bound zxdg_decoration_manager_v1 - server-side decorations \
                     available"
                );
            }
        }
        _ => {}
    }
}

/// `zxdg_toplevel_decoration_v1.configure`: reports whether the compositor chose CSD (1) or SSD (2).
pub(super) extern "C" fn toplevel_decoration_configure_handler(
    data: *mut c_void,
    _deco: *mut zxdg_toplevel_decoration_v1,
    mode: u32,
) {
    // Switch to CSD and regenerate if the compositor declined SSD while the window expected server decorations.
    if data.is_null() {
        return;
    }
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let refuses_ssd = {
        let flags = &window.common.current_window_state().flags;
        super::compositor_refused_server_side(flags.has_decorations, flags.decorations, mode)
    };
    if refuses_ssd {
        window.common.update_window_state(
            crate::desktop::shell2::common::event::WindowStateSource::Os,
            |ws| {
                ws.flags.decorations = azul_core::window::WindowDecorations::None;
                ws.flags.has_decorations = true;
            },
        );
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        window.request_redraw();
    }
}

/// Handles `wl_registry.global_remove` for unplugged/dropped `wl_output` globals, cleaning up
/// `known_outputs` (kept index-aligned with `display::get_displays()`), tracked listeners, and proxies.
pub(super) extern "C" fn registry_global_remove_handler(
    data: *mut c_void,
    _registry: *mut wl_registry,
    name: u32,
) {
    let window = unsafe { &mut *(data as *mut super::WaylandWindow) };

    // Remove secondary seats on unplug; the primary seat is ignored here to avoid dangling `window.seat` consumers.
    if let Some(gone) = window.seats.remove_by_name(name) {
        let seat_id = u64::from(gone.global_name);
        if gone.keyboard.is_some() {
            window.handle_seat_keyboard_gone(seat_id);
        }
        window.drop_seat_text_input(seat_id);
        if gone.touch.is_some() {
            window.handle_touch_cancel(seat_id);
        }
        for proxy in [gone.pointer, Some(gone.seat)].into_iter().flatten() {
            let dead = proxy.cast::<super::defines::wl_proxy>();
            window.listener_proxies.retain(|p| *p != dead);
            unsafe { (window.wayland.wl_proxy_destroy)(dead.cast()) };
        }
        window.handle_seat_gone(seat_id);
        log_info!(
            LogCategory::Input,
            "[Wayland] additional pointer seat {} removed; {} seat(s) left",
            seat_id,
            window.seats.len()
        );
        return;
    }

    let Some(idx) = window
        .known_outputs
        .iter()
        .position(|m| m.global_name == name)
    else {
        // Not an output — seats, shells and every other global share this
        // event, and we only track outputs here.
        return;
    };

    let removed = window.known_outputs.remove(idx);

    // The surface may still list this output as one it had entered; drop it,
    // or `calculate_current_scale_factor()` keeps folding a dead output's
    // scale into the max forever.
    window.current_outputs.retain(|p| *p != removed.proxy);

    // Drop the rebind entry before destroying the proxy, or the next
    // `rebind_listeners()` re-registers a listener on freed memory.
    let dead = removed.proxy.cast::<super::defines::wl_proxy>();
    window.listener_proxies.retain(|p| *p != dead);
    unsafe { (window.wayland.wl_proxy_destroy)(removed.proxy.cast()) };

    log_info!(
        LogCategory::Window,
        "[Wayland] output {} ({}) removed; {} left",
        name,
        removed.name,
        window.known_outputs.len()
    );

    // Refresh the memoized monitor list because this `wl_output` global was explicitly removed.
    if let Some(ref mut lw) = window.common.layout_window {
        if let Ok(mut guard) = lw.monitors.lock() {
            *guard = crate::desktop::display::refresh_monitors();
        }
        lw.device_event_manager.note_monitor(false);
    }

    // Losing the output the window was on changes its effective scale — same
    // recompute as the `leave` handler. The fractional-scale protocol owns
    // size.dpi outright when active, so leave it alone there.
    if window.preferred_scale_120.is_some() {
        return;
    }
    let new_dpi = (window.calculate_current_scale_factor() * 96.0) as u32;
    let old_dpi = window.common.current_window_state().size.dpi;
    if new_dpi > 0 && (new_dpi as i32 - old_dpi as i32).abs() > 1 {
        apply_os_dpi_change(window, new_dpi);
    }
}

// wl_seat listener
// wl_touch listeners -> touch_state and the mouse of the surface (`first_finger`).
/// Where a finger is in its surface, in logical pixels: `wl_fixed_t` counts in 1/256.
fn touch_place(x: i32, y: i32) -> azul_core::geom::LogicalPosition {
    azul_core::geom::LogicalPosition::new(
        (f64::from(x) / 256.0) as f32,
        (f64::from(y) / 256.0) as f32,
    )
}
/// The time of a touch event: milliseconds on a clock of the compositor.
fn touch_time(ms: u32) -> EventTime {
    EventTime::System(f64::from(ms))
}
pub(super) extern "C" fn touch_down_handler(
    data: *mut c_void,
    touch: *mut wl_touch,
    serial: u32,
    time: u32,
    surface: *mut wl_surface,
    id: i32,
    x: i32,
    y: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Touch IDs are scoped per seat.
    let seat_id = window.seats.seat_id_for_touch(touch.cast());
    if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
        // A finger is user input like a key: `set_selection` and the grab of a menu ask for its serial.
        window.last_input_serial = serial;
    }
    window.handle_touch_down(seat_id, surface, id, touch_place(x, y), touch_time(time));
}
pub(super) extern "C" fn touch_up_handler(
    data: *mut c_void,
    touch: *mut wl_touch,
    _serial: u32,
    time: u32,
    id: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seats.seat_id_for_touch(touch.cast());
    window.handle_touch_up(seat_id, id, touch_time(time));
}
pub(super) extern "C" fn touch_motion_handler(
    data: *mut c_void,
    touch: *mut wl_touch,
    time: u32,
    id: i32,
    x: i32,
    y: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seats.seat_id_for_touch(touch.cast());
    window.handle_touch_motion(seat_id, id, touch_place(x, y), touch_time(time));
}
extern "C" fn touch_frame_handler(_data: *mut c_void, _touch: *mut wl_touch) {}
pub(super) extern "C" fn touch_cancel_handler(data: *mut c_void, touch: *mut wl_touch) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seats.seat_id_for_touch(touch.cast());
    window.handle_touch_cancel(seat_id);
}
/// `wl_touch.shape`: contact ellipse axes (`wl_fixed` surface-local lengths scaled like touch coordinates).
extern "C" fn touch_shape_handler(
    data: *mut c_void,
    touch: *mut wl_touch,
    id: i32,
    major: i32,
    minor: i32,
) {
    let window = unsafe { &mut *(data as *mut super::WaylandWindow) };
    let seat_id = window.seats.seat_id_for_touch(touch.cast());
    window.handle_touch_shape(
        seat_id,
        id,
        (major as f64 / 256.0) as f32,
        (minor as f64 / 256.0) as f32,
    );
}

/// `wl_touch.orientation`: contact ellipse angle (`wl_fixed` degrees clockwise from +Y), converted to radians from +X.
extern "C" fn touch_orientation_handler(
    data: *mut c_void,
    touch: *mut wl_touch,
    id: i32,
    orientation: i32,
) {
    let window = unsafe { &mut *(data as *mut super::WaylandWindow) };
    let seat_id = window.seats.seat_id_for_touch(touch.cast());
    window.handle_touch_orientation(seat_id, id, (orientation as f64 / 256.0) as f32);
}

static WL_TOUCH_LISTENER: wl_touch_listener = wl_touch_listener {
    down: touch_down_handler,
    up: touch_up_handler,
    motion: touch_motion_handler,
    frame: touch_frame_handler,
    cancel: touch_cancel_handler,
    shape: touch_shape_handler,
    orientation: touch_orientation_handler,
};

// Tablet (`zwp_tablet_v2`) pen and pad handlers
/// Once both the tablet manager + the seat are bound, get the tablet seat and
/// start listening. Idempotent; called from both registry arms (any order).
pub(super) unsafe fn try_init_tablet(window: &mut WaylandWindow, data: *mut c_void) {
    // Bind tablet seats for secondary seats regardless of whether the manager or seat arrived first.
    try_init_seat_tablets(window, data);
    if window.tablet_initialized || window.tablet_manager.is_null() || window.seat.is_null() {
        return;
    }
    let seat =
        (window.wayland.zwp_tablet_manager_v2_get_tablet_seat)(window.tablet_manager, window.seat);
    window.tablet_seat = seat;
    (window.wayland.zwp_tablet_seat_v2_add_listener)(seat, &ZWP_TABLET_SEAT_LISTENER, data);
    window.track_listener(seat);
    window.tablet_initialized = true;
}

/// Calls `zwp_text_input_manager_v3.get_text_input(seat)` for one `wl_seat`.
unsafe fn get_text_input_for_seat(
    window: &WaylandWindow,
    manager: *mut zwp_text_input_manager_v3,
    seat: *mut wl_seat,
) -> *mut zwp_text_input_v3 {
    let text_input_interface = defines::get_text_input_v3_interface();
    let version = (window.wayland.wl_proxy_get_version)(manager as *mut wl_proxy);
    if !window.wayland.wl_proxy_marshal_flags.is_null() {
        type GetFlags = unsafe extern "C" fn(
            *mut wl_proxy,
            u32,
            *const wl_interface,
            u32,
            u32,
            *mut std::ffi::c_void,
            *mut wl_seat,
        ) -> *mut wl_proxy;
        let f: GetFlags = std::mem::transmute(window.wayland.wl_proxy_marshal_flags);
        f(
            manager as *mut wl_proxy,
            defines::ZWP_TEXT_INPUT_MANAGER_V3_GET_TEXT_INPUT,
            text_input_interface,
            version,
            0,
            std::ptr::null_mut(),
            seat,
        ) as *mut zwp_text_input_v3
    } else {
        type GetCtor = unsafe extern "C" fn(
            *mut wl_proxy,
            u32,
            *const wl_interface,
            *mut std::ffi::c_void,
            *mut wl_seat,
        ) -> *mut wl_proxy;
        let f: GetCtor = std::mem::transmute(window.wayland.wl_proxy_marshal_constructor);
        f(
            manager as *mut wl_proxy,
            defines::ZWP_TEXT_INPUT_MANAGER_V3_GET_TEXT_INPUT,
            text_input_interface,
            std::ptr::null_mut(),
            seat,
        ) as *mut zwp_text_input_v3
    }
}

/// Initializes `zwp_text_input_v3` on the shared listener for each non-primary seat that lacks one.
pub(super) unsafe fn try_init_seat_text_inputs(window: &mut WaylandWindow, data: *mut c_void) {
    let Some(manager) = window.text_input_manager else {
        return;
    };
    let pending: Vec<(u64, *mut wl_seat)> = window
        .seats
        .iter()
        .filter(|(seat_id, _)| *seat_id != azul_core::window::PRIMARY_POINTER_SEAT)
        .filter(|(seat_id, _)| !window.seat_text_inputs.contains_key(seat_id))
        .map(|(seat_id, entry)| (seat_id, entry.seat.cast::<wl_seat>()))
        .collect();
    for (seat_id, wl_seat) in pending {
        if wl_seat.is_null() {
            continue;
        }
        let text_input = get_text_input_for_seat(window, manager, wl_seat);
        if text_input.is_null() {
            continue;
        }
        (window.wayland.wl_proxy_add_listener)(
            text_input as *mut wl_proxy,
            &ZWP_TEXT_INPUT_V3_LISTENER as *const _ as *const c_void,
            data,
        );
        window.track_listener(text_input);
        window.seat_text_inputs.insert(seat_id, text_input);
    }
}

pub(super) unsafe fn try_init_seat_tablets(window: &mut WaylandWindow, data: *mut c_void) {
    if window.tablet_manager.is_null() {
        return;
    }
    let pending: Vec<(u64, *mut wl_seat)> = window
        .seats
        .iter()
        .filter(|(seat_id, _)| *seat_id != azul_core::window::PRIMARY_POINTER_SEAT)
        .filter(|(seat_id, _)| !window.seat_tablet_seats.contains_key(seat_id))
        .map(|(seat_id, entry)| (seat_id, entry.seat.cast::<wl_seat>()))
        .collect();
    for (seat_id, wl_seat) in pending {
        if wl_seat.is_null() {
            continue;
        }
        let tablet_seat =
            (window.wayland.zwp_tablet_manager_v2_get_tablet_seat)(window.tablet_manager, wl_seat);
        if tablet_seat.is_null() {
            continue;
        }
        (window.wayland.zwp_tablet_seat_v2_add_listener)(
            tablet_seat,
            &ZWP_TABLET_SEAT_LISTENER,
            data,
        );
        window.track_listener(tablet_seat);
        window.seat_tablet_seats.insert(seat_id, tablet_seat);
    }
}

/// The seat a tablet seat proxy belongs to; the primary for the primary's.
fn seat_of_tablet_seat(window: &WaylandWindow, tablet_seat: *mut zwp_tablet_seat_v2) -> u64 {
    window
        .seat_tablet_seats
        .iter()
        .find(|(_, ts)| **ts == tablet_seat)
        .map_or(azul_core::window::PRIMARY_POINTER_SEAT, |(seat_id, _)| {
            *seat_id
        })
}

extern "C" fn tablet_seat_tablet_added(
    data: *mut c_void,
    _seat: *mut zwp_tablet_seat_v2,
    id: *mut zwp_tablet_v2,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Count the tablet itself as a device; stylus ends (`tool_added`) belong to the parent tablet.
    if let Some(ref mut lw) = window.common.layout_window {
        lw.device_event_manager.note_device(true);
    }
    unsafe { (window.wayland.zwp_tablet_v2_add_listener)(id, &ZWP_TABLET_V2_LISTENER, data) };
    window.track_listener(id);
}
extern "C" fn tablet_seat_tool_added(
    data: *mut c_void,
    seat: *mut zwp_tablet_seat_v2,
    id: *mut zwp_tablet_tool_v2,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Record owning seat so tool events route to that seat's pen and pointer state.
    let seat_id = seat_of_tablet_seat(window, seat);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.tablet_tool_seats.insert(id as usize, seat_id);
    }
    unsafe {
        (window.wayland.zwp_tablet_tool_v2_add_listener)(id, &ZWP_TABLET_TOOL_LISTENER, data)
    };
    window.track_listener(id);
}
extern "C" fn tablet_seat_pad_added(
    data: *mut c_void,
    _seat: *mut zwp_tablet_seat_v2,
    id: *mut zwp_tablet_pad_v2,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // A pad is its own device — a separate button/ring/strip cluster, not part
    // of the tablet's pointer surface — so it counts.
    if let Some(ref mut lw) = window.common.layout_window {
        lw.device_event_manager.note_device(true);
    }
    unsafe { (window.wayland.zwp_tablet_pad_v2_add_listener)(id, &ZWP_TABLET_PAD_LISTENER, data) };
    window.track_listener(id);
}

// `zwp_tablet_pad_v2` (ExpressKeys, ring, and strip).
//
// Unit differences: ring reports `wl_fixed` degrees (`/ 256.0 / 360.0`), while strip reports `0..=65535`.

extern "C" fn pad_group(
    data: *mut c_void,
    _pad: *mut zwp_tablet_pad_v2,
    id: *mut zwp_tablet_pad_group_v2,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    unsafe {
        (window.wayland.zwp_tablet_pad_group_v2_add_listener)(
            id,
            &ZWP_TABLET_PAD_GROUP_LISTENER,
            data,
        )
    };
    window.track_listener(id);
}
extern "C" fn pad_path(_d: *mut c_void, _p: *mut zwp_tablet_pad_v2, _path: *const c_char) {}
extern "C" fn pad_buttons(data: *mut c_void, _p: *mut zwp_tablet_pad_v2, n: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window
        .tablet_pad_static
        .get_or_insert_with(Default::default)
        .buttons = n;
}
extern "C" fn pad_done(data: *mut c_void, _p: *mut zwp_tablet_pad_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Make the pad exist in the device list even when it has zero buttons.
    window
        .tablet_pad_static
        .get_or_insert_with(Default::default);
    window.sync_tablet_devices();
}
extern "C" fn pad_button(
    data: *mut c_void,
    _p: *mut zwp_tablet_pad_v2,
    _time: u32,
    button: u32,
    state: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // `TabletPadState::express_keys` is a u32 bitset, so buttons past 31 have
    // nowhere to go. Real pads top out well below that; drop rather than wrap,
    // which would report the wrong key as held.
    if button < 32 {
        let bit = 1u32 << button;
        if state == 1 {
            window.tablet_pad.express_keys |= bit;
        } else {
            window.tablet_pad.express_keys &= !bit;
        }
    }
    window.handle_tablet_pad_frame();
}
extern "C" fn pad_enter(
    _d: *mut c_void,
    _p: *mut zwp_tablet_pad_v2,
    _serial: u32,
    _tablet: *mut zwp_tablet_v2,
    _surface: *mut wl_surface,
) {
}
extern "C" fn pad_leave(
    data: *mut c_void,
    _p: *mut zwp_tablet_pad_v2,
    _serial: u32,
    _surface: *mut wl_surface,
) {
    // Focus left the surface: the compositor stops sending button releases, so
    // holding state here would latch a key down forever.
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.tablet_pad = TabletPadPending::default();
    window.handle_tablet_pad_frame();
}
extern "C" fn pad_removed(data: *mut c_void, _p: *mut zwp_tablet_pad_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.tablet_pad = TabletPadPending::default();
    window.tablet_pad_static = None;
    window.sync_tablet_devices();
    window.handle_tablet_pad_frame();
}
static ZWP_TABLET_PAD_LISTENER: zwp_tablet_pad_v2_listener = zwp_tablet_pad_v2_listener {
    group: pad_group,
    path: pad_path,
    buttons: pad_buttons,
    done: pad_done,
    button: pad_button,
    enter: pad_enter,
    leave: pad_leave,
    removed: pad_removed,
};

extern "C" fn pad_group_buttons(
    _d: *mut c_void,
    _g: *mut zwp_tablet_pad_group_v2,
    _b: *mut wl_array,
) {
}
extern "C" fn pad_group_ring(
    data: *mut c_void,
    _g: *mut zwp_tablet_pad_group_v2,
    id: *mut zwp_tablet_pad_ring_v2,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window
        .tablet_pad_static
        .get_or_insert_with(Default::default)
        .has_ring = true;
    unsafe {
        (window.wayland.zwp_tablet_pad_ring_v2_add_listener)(
            id,
            &ZWP_TABLET_PAD_RING_LISTENER,
            data,
        )
    };
    window.track_listener(id);
}
extern "C" fn pad_group_strip(
    data: *mut c_void,
    _g: *mut zwp_tablet_pad_group_v2,
    id: *mut zwp_tablet_pad_strip_v2,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window
        .tablet_pad_static
        .get_or_insert_with(Default::default)
        .has_strip = true;
    unsafe {
        (window.wayland.zwp_tablet_pad_strip_v2_add_listener)(
            id,
            &ZWP_TABLET_PAD_STRIP_LISTENER,
            data,
        )
    };
    window.track_listener(id);
}
/// `zwp_tablet_pad_group_v2.modes`: announces the mode count for this pad group before `done`.
extern "C" fn pad_group_modes(d: *mut c_void, _g: *mut zwp_tablet_pad_group_v2, modes: u32) {
    let window = unsafe { &mut *(d as *mut WaylandWindow) };
    window.tablet_pad.mode_count = modes;
}
extern "C" fn pad_group_done(_d: *mut c_void, _g: *mut zwp_tablet_pad_group_v2) {}
/// `zwp_tablet_pad_group_v2.mode_switch`: updates the active mode for ExpressKeys/ring multiplexing.
extern "C" fn pad_group_mode_switch(
    d: *mut c_void,
    _g: *mut zwp_tablet_pad_group_v2,
    _time: u32,
    _serial: u32,
    mode: u32,
) {
    let window = unsafe { &mut *(d as *mut WaylandWindow) };
    window.tablet_pad.mode = mode;
    window.handle_tablet_pad_frame();
}
/// `zwp_tablet_pad_group_v2.dial`: announces a dial on this pad group.
extern "C" fn pad_group_dial(
    data: *mut c_void,
    _g: *mut zwp_tablet_pad_group_v2,
    id: *mut zwp_tablet_pad_dial_v2,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    unsafe {
        (window.wayland.zwp_tablet_pad_dial_v2_add_listener)(
            id,
            &ZWP_TABLET_PAD_DIAL_LISTENER,
            data,
        )
    };
    window.track_listener(id);
}

static ZWP_TABLET_PAD_GROUP_LISTENER: zwp_tablet_pad_group_v2_listener =
    zwp_tablet_pad_group_v2_listener {
        buttons: pad_group_buttons,
        ring: pad_group_ring,
        strip: pad_group_strip,
        modes: pad_group_modes,
        done: pad_group_done,
        mode_switch: pad_group_mode_switch,
        dial: pad_group_dial,
    };

/// `zwp_tablet_pad_dial_v2.delta`: rotational delta in 1/120-degree steps, converted to radians.
extern "C" fn pad_dial_delta(data: *mut c_void, _d: *mut zwp_tablet_pad_dial_v2, delta120: i32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let degrees = delta120 as f32 / 120.0;
    // Accumulated, not assigned: several delta events can arrive before the
    // frame that publishes them, and taking only the last would silently drop
    // rotation during a fast spin.
    window.tablet_pad.dial_delta += degrees.to_radians();
}

extern "C" fn pad_dial_frame(data: *mut c_void, _d: *mut zwp_tablet_pad_dial_v2, _time: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.handle_tablet_pad_frame();
    // A delta is consumed by the frame that reports it — leaving it would make
    // the next frame re-report rotation that already happened.
    window.tablet_pad.dial_delta = 0.0;
}

static ZWP_TABLET_PAD_DIAL_LISTENER: zwp_tablet_pad_dial_v2_listener =
    zwp_tablet_pad_dial_v2_listener {
        delta: pad_dial_delta,
        frame: pad_dial_frame,
    };

extern "C" fn pad_ring_source(_d: *mut c_void, _r: *mut zwp_tablet_pad_ring_v2, _s: u32) {}
extern "C" fn pad_ring_angle(data: *mut c_void, _r: *mut zwp_tablet_pad_ring_v2, degrees: i32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // wl_fixed (24.8) degrees -> 0.0..=1.0 around the ring.
    let deg = degrees as f32 / 256.0;
    window.tablet_pad.touch_ring = (deg / 360.0).clamp(0.0, 1.0);
    window.tablet_pad.touch_ring_active = true;
}
extern "C" fn pad_ring_stop(data: *mut c_void, _r: *mut zwp_tablet_pad_ring_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.tablet_pad.touch_ring_active = false;
}
extern "C" fn pad_ring_frame(data: *mut c_void, _r: *mut zwp_tablet_pad_ring_v2, _time: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.handle_tablet_pad_frame();
}
static ZWP_TABLET_PAD_RING_LISTENER: zwp_tablet_pad_ring_v2_listener =
    zwp_tablet_pad_ring_v2_listener {
        source: pad_ring_source,
        angle: pad_ring_angle,
        stop: pad_ring_stop,
        frame: pad_ring_frame,
    };

extern "C" fn pad_strip_source(_d: *mut c_void, _s: *mut zwp_tablet_pad_strip_v2, _src: u32) {}
extern "C" fn pad_strip_position(
    data: *mut c_void,
    _s: *mut zwp_tablet_pad_strip_v2,
    position: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Strip position is `0..=65535` integer (unlike ring's `wl_fixed` degrees), stored separately from `touch_ring`.
    window.tablet_pad.strip = (position as f32 / 65535.0).clamp(0.0, 1.0);
    window.tablet_pad.strip_active = true;
}
extern "C" fn pad_strip_stop(data: *mut c_void, _s: *mut zwp_tablet_pad_strip_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.tablet_pad.strip_active = false;
}
extern "C" fn pad_strip_frame(data: *mut c_void, _s: *mut zwp_tablet_pad_strip_v2, _time: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.handle_tablet_pad_frame();
}
static ZWP_TABLET_PAD_STRIP_LISTENER: zwp_tablet_pad_strip_v2_listener =
    zwp_tablet_pad_strip_v2_listener {
        source: pad_strip_source,
        position: pad_strip_position,
        stop: pad_strip_stop,
        frame: pad_strip_frame,
    };
static ZWP_TABLET_SEAT_LISTENER: zwp_tablet_seat_v2_listener = zwp_tablet_seat_v2_listener {
    tablet_added: tablet_seat_tablet_added,
    tool_added: tablet_seat_tool_added,
    pad_added: tablet_seat_pad_added,
};

// `zwp_tablet_v2` static device metadata (keyed per proxy; `tablet_info` keeps the last-announced fallback).
extern "C" fn tablet_name(data: *mut c_void, t: *mut zwp_tablet_v2, name: *const c_char) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    if !name.is_null() {
        let name = unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        window.tablets.entry(t as usize).or_default().name = name.clone();
        window.tablet_info.name = name;
    }
}
extern "C" fn tablet_id(data: *mut c_void, t: *mut zwp_tablet_v2, vid: u32, pid: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let entry = window.tablets.entry(t as usize).or_default();
    entry.vendor_id = vid;
    entry.product_id = pid;
    window.tablet_info.vendor_id = vid;
    window.tablet_info.product_id = pid;
}
extern "C" fn tablet_path(data: *mut c_void, t: *mut zwp_tablet_v2, path: *const c_char) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    if !path.is_null() {
        let path = unsafe { CStr::from_ptr(path) }
            .to_string_lossy()
            .into_owned();
        window.tablets.entry(t as usize).or_default().path = path.clone();
        window.tablet_info.path = path;
    }
}
extern "C" fn tablet_done(data: *mut c_void, _t: *mut zwp_tablet_v2) {
    // All descriptive events for this tablet have arrived — publish the
    // (re)built device list to the gesture manager.
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.sync_tablet_devices();
}
extern "C" fn tablet_removed(data: *mut c_void, t: *mut zwp_tablet_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.tablets.remove(&(t as usize));
    window
        .tablet_tool_tablets
        .retain(|_, tablet| *tablet != t as usize);
    // The fallback record follows whatever tablet is still here.
    window.tablet_info = window.tablets.values().next().cloned().unwrap_or_default();
    window.sync_tablet_devices();
}
extern "C" fn tablet_noop_bustype(_d: *mut c_void, _t: *mut zwp_tablet_v2, _b: u32) {}
static ZWP_TABLET_V2_LISTENER: zwp_tablet_v2_listener = zwp_tablet_v2_listener {
    name: tablet_name,
    id: tablet_id,
    path: tablet_path,
    done: tablet_done,
    removed: tablet_removed,
    bustype: tablet_noop_bustype,
};

// `zwp_tablet_tool_v2`: one-shot tool metadata (`type_`, serial, Wacom ID) is cached per tool proxy
// and applied to the pen accumulator on `proximity_in` so multiple tools (pen/eraser) do not clobber each other.
fn tool_static_mut<'a>(
    window: &'a mut WaylandWindow,
    t: *mut zwp_tablet_tool_v2,
) -> &'a mut TabletToolStatic {
    window.tablet_tools.entry(t as usize).or_default()
}
extern "C" fn tool_type(data: *mut c_void, t: *mut zwp_tablet_tool_v2, tool_type: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // zwp_tablet_tool_v2.type: 0x140 pen, 0x141 eraser, 0x142 brush, ...
    tool_static_mut(window, t).is_eraser = tool_type == 0x141;
}
extern "C" fn tool_hw_serial(data: *mut c_void, t: *mut zwp_tablet_tool_v2, hi: u32, lo: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    tool_static_mut(window, t).serial = ((hi as u64) << 32) | lo as u64;
}
extern "C" fn tool_hw_wacom(data: *mut c_void, t: *mut zwp_tablet_tool_v2, hi: u32, lo: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    tool_static_mut(window, t).wacom_id = ((hi as u64) << 32) | lo as u64;
}
extern "C" fn tool_removed(data: *mut c_void, t: *mut zwp_tablet_tool_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.tablet_tools.remove(&(t as usize));
    window.tablet_tool_seats.remove(&(t as usize));
    window.tablet_tool_tablets.remove(&(t as usize));
    window.sync_tablet_devices();
}
extern "C" fn tool_capability(data: *mut c_void, t: *mut zwp_tablet_tool_v2, capability: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    use azul_layout::managers::gesture as gest;
    // zwp_tablet_tool_v2.capability values (one event per capability).
    let bit = match capability {
        1 => gest::TABLET_CAP_TILT,
        2 => gest::TABLET_CAP_PRESSURE,
        4 => gest::TABLET_CAP_ROTATION,
        5 => gest::TABLET_CAP_SLIDER,
        6 => gest::TABLET_CAP_WHEEL,
        _ => 0, // 3 = distance: not surfaced
    };
    tool_static_mut(window, t).capabilities |= bit;
}
extern "C" fn tool_done(data: *mut c_void, _t: *mut zwp_tablet_tool_v2) {
    // The tool's descriptive burst (type / serial / capabilities) is
    // complete — rebuild the published device list.
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.sync_tablet_devices();
}
extern "C" fn tool_proximity_in(
    data: *mut c_void,
    t: *mut zwp_tablet_tool_v2,
    serial: u32,
    tablet: *mut zwp_tablet_v2,
    _surface: *mut wl_surface,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Proximity is user input: a copy made with only the pen in hand needs
    // this serial for wl_data_device.set_selection.
    window.last_input_serial = serial;
    // Resolve the tablet identity for this tool's proximity session.
    let device_id = window.tablet_composite_id(tablet);
    if !tablet.is_null() {
        window
            .tablet_tool_tablets
            .insert(t as usize, tablet as usize);
    }
    let stat = *tool_static_mut(window, t);
    window.pen_pending_mut(t).device_id = device_id;
    window.pen_pending_mut(t).in_proximity = true;
    window.pen_pending_mut(t).is_eraser = stat.is_eraser;
    window.pen_pending_mut(t).tool_id = if stat.serial != 0 {
        stat.serial
    } else {
        stat.wacom_id
    };
}
extern "C" fn tool_proximity_out(data: *mut c_void, t: *mut zwp_tablet_tool_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pen_pending_mut(t).in_proximity = false;
    window.pen_pending_mut(t).in_contact = false;
    window.pen_pending_mut(t).pressure = 0.0;
    window.pen_pending_mut(t).barrel_button = false;
}
extern "C" fn tool_down(data: *mut c_void, t: *mut zwp_tablet_tool_v2, serial: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.last_input_serial = serial;
    window.pen_pending_mut(t).in_contact = true;
}
extern "C" fn tool_up(data: *mut c_void, t: *mut zwp_tablet_tool_v2) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pen_pending_mut(t).in_contact = false;
}
extern "C" fn tool_motion(data: *mut c_void, t: *mut zwp_tablet_tool_v2, x: i32, y: i32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pen_pending_mut(t).position =
        azul_core::geom::LogicalPosition::new(x as f32 / 256.0, y as f32 / 256.0);
}
extern "C" fn tool_pressure(data: *mut c_void, t: *mut zwp_tablet_tool_v2, pressure: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pen_pending_mut(t).pressure = pressure as f32 / 65535.0;
}
extern "C" fn tool_distance(d: *mut c_void, t: *mut zwp_tablet_tool_v2, distance: u32) {
    // Normalized hover distance (u16 fraction of sensing range, device-relative, not millimeters).
    let window = unsafe { &mut *(d as *mut WaylandWindow) };
    window.pen_pending_mut(t).distance = f32::from(distance as u16) / f32::from(u16::MAX);
}
extern "C" fn tool_tilt(data: *mut c_void, t: *mut zwp_tablet_tool_v2, tx: i32, ty: i32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pen_pending_mut(t).tilt_x = tx as f32 / 256.0;
    window.pen_pending_mut(t).tilt_y = ty as f32 / 256.0;
}
extern "C" fn tool_rotation(data: *mut c_void, t: *mut zwp_tablet_tool_v2, degrees: i32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pen_pending_mut(t).rotation = (degrees as f32 / 256.0) * core::f32::consts::PI / 180.0;
}
extern "C" fn tool_slider(data: *mut c_void, t: *mut zwp_tablet_tool_v2, position: i32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Protocol: normalized -65535..=65535; an airbrush wheel rests at 0.
    // Maps to `PenState.tangential_pressure` (W3C tangentialPressure).
    window.pen_pending_mut(t).tangential = (position as f32 / 65535.0).clamp(-1.0, 1.0);
}
extern "C" fn tool_wheel(
    _d: *mut c_void,
    _t: *mut zwp_tablet_tool_v2,
    _degrees: i32,
    _clicks: i32,
) {
}
extern "C" fn tool_button(
    data: *mut c_void,
    t: *mut zwp_tablet_tool_v2,
    serial: u32,
    button: u32,
    state: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.last_input_serial = serial;
    // `BTN_STYLUS` (0x14b) / `BTN_STYLUS2` (0x14c) mirror to right mouse button per W3C pen mapping.
    const BTN_STYLUS: u32 = 0x14b;
    const BTN_STYLUS2: u32 = 0x14c;
    if button == BTN_STYLUS || button == BTN_STYLUS2 {
        window.pen_pending_mut(t).barrel_button = state == 1;
    }
}
extern "C" fn tool_frame(data: *mut c_void, t: *mut zwp_tablet_tool_v2, _time: u32) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.handle_tablet_frame_for_tool(t);
}
static ZWP_TABLET_TOOL_LISTENER: zwp_tablet_tool_v2_listener = zwp_tablet_tool_v2_listener {
    type_: tool_type,
    hardware_serial: tool_hw_serial,
    hardware_id_wacom: tool_hw_wacom,
    capability: tool_capability,
    done: tool_done,
    removed: tool_removed,
    proximity_in: tool_proximity_in,
    proximity_out: tool_proximity_out,
    down: tool_down,
    up: tool_up,
    motion: tool_motion,
    pressure: tool_pressure,
    distance: tool_distance,
    tilt: tool_tilt,
    rotation: tool_rotation,
    slider: tool_slider,
    wheel: tool_wheel,
    button: tool_button,
    frame: tool_frame,
};

// File drag-and-drop destination (`wl_data_device`)

/// DnD MIME type accepted for file drops.
const URI_LIST_MIME: &str = "text/uri-list";
/// wl_data_device_manager.dnd_action: copy (bit 1).
const WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY: u32 = 1;

/// Live state for an in-progress drag over our surface (one drag at a time).
#[derive(Default)]
pub struct WaylandDragState {
    /// The current incoming `wl_data_offer` (set by `data_offer`, consumed/
    /// destroyed on leave or drop).
    pub offer: *mut wl_data_offer,
    /// Serial from the most recent `enter`, required for `accept`.
    pub enter_serial: u32,
    /// Whether the active drag offer advertised `text/uri-list` (set only by `data_device.enter` from `pending_has_uri_list`).
    pub has_uri_list: bool,
    /// Last drag position (window-local pixels), updated on enter/motion.
    pub position: azul_core::geom::LogicalPosition,
    /// Offer whose `wl_data_offer.offer` MIME events are arriving before `enter` or `selection` identifies its role.
    pub pending_offer: *mut wl_data_offer,
    /// Whether [`Self::pending_offer`] advertised `text/uri-list`.
    pub pending_has_uri_list: bool,
    /// Advertised MIME types for [`Self::pending_offer`] in source order (avoids blind `receive` probes).
    pub pending_mimes: Vec<String>,
    /// Advertised MIME types promoted when `selection` designates the clipboard offer.
    pub clipboard_mimes: Vec<String>,
}

impl WaylandDragState {
    /// Staged by `data_device.data_offer` before `enter`/`selection` (does not alter active drag state).
    pub(super) fn begin_offer(&mut self, id: *mut wl_data_offer) {
        self.pending_offer = id;
        self.pending_has_uri_list = false;
        self.pending_mimes.clear();
    }

    /// Promoted by `data_device.selection` (or cleared on null offer).
    pub(super) fn begin_selection(&mut self, id: *mut wl_data_offer) {
        self.clipboard_mimes = if !id.is_null() && id == self.pending_offer {
            self.pending_mimes.clone()
        } else {
            Vec::new()
        };
    }

    /// The mime types the current clipboard offer advertised.
    pub(super) fn clipboard_mimes(&self) -> &[String] {
        &self.clipboard_mimes
    }

    /// Records one advertised MIME type on `offer` before `enter`/`selection` classifies it.
    pub(super) fn note_offered_mime(&mut self, offer: *mut wl_data_offer, mime: &str) {
        if offer != self.pending_offer {
            return;
        }
        if mime == URI_LIST_MIME {
            self.pending_has_uri_list = true;
        }
        // Bounded: a source is free to advertise as many types as it likes,
        // and this list is held for as long as the offer is. A real clipboard
        // offers a handful — Safari's eleven is the most anything sane does.
        const MAX_ADVERTISED_MIMES: usize = 64;
        if self.pending_mimes.len() < MAX_ADVERTISED_MIMES
            && !self.pending_mimes.iter().any(|m| m == mime)
        {
            self.pending_mimes.push(mime.to_owned());
        }
    }

    /// Promotes `pending_has_uri_list` to `has_uri_list` when `data_device.enter` classifies `offer` as a drag.
    pub(super) fn begin_drag(&mut self, id: *mut wl_data_offer) {
        self.has_uri_list = !id.is_null() && id == self.pending_offer && self.pending_has_uri_list;
    }
}

/// Creates `wl_data_device` once both manager and seat are bound (idempotent across registry arrival order).
pub(super) unsafe fn try_init_data_device(window: &mut WaylandWindow, data: *mut c_void) {
    if window.data_device_initialized
        || window.data_device_manager.is_null()
        || window.seat.is_null()
    {
        return;
    }
    let dev = (window.wayland.wl_data_device_manager_get_data_device)(
        window.data_device_manager,
        window.seat,
    );
    window.data_device = dev;
    (window.wayland.wl_data_device_add_listener)(dev, &WL_DATA_DEVICE_LISTENER, data);
    window.track_listener(dev);
    window.data_device_initialized = true;
}

// `wl_data_offer` events
extern "C" fn data_offer_offer(
    data: *mut c_void,
    offer: *mut wl_data_offer,
    mime_type: *const c_char,
) {
    if mime_type.is_null() {
        return;
    }
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let mime = unsafe { CStr::from_ptr(mime_type).to_str().unwrap_or_default() };
    // Track MIME offer state per offer before `enter` or `selection` classifies it.
    window.drag.note_offered_mime(offer, mime);
}
extern "C" fn data_offer_source_actions(
    _data: *mut c_void,
    _offer: *mut wl_data_offer,
    _source_actions: u32,
) {
}
extern "C" fn data_offer_action(_data: *mut c_void, _offer: *mut wl_data_offer, _dnd_action: u32) {}
static WL_DATA_OFFER_LISTENER: wl_data_offer_listener = wl_data_offer_listener {
    offer: data_offer_offer,
    source_actions: data_offer_source_actions,
    action: data_offer_action,
};

// `wl_data_device` events
/// Attaches `WL_DATA_OFFER_LISTENER` to an incoming offer so its MIME list is collected before `enter`/`selection`.
extern "C" fn data_device_data_offer(
    data: *mut c_void,
    _dev: *mut wl_data_device,
    id: *mut wl_data_offer,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Begin collecting MIME types for this offer without disturbing active drag `has_uri_list` state.
    window.drag.begin_offer(id);
    unsafe { (window.wayland.wl_data_offer_add_listener)(id, &WL_DATA_OFFER_LISTENER, data) };
}

/// Disposes of a `wl_data_offer` by sending the destroy request then calling `wl_proxy_destroy`.
///
/// Both steps are required in this order: omitting the request leaks server state, and omitting
/// `wl_proxy_destroy` leaves the server-allocated ID (`0xFF000000+`) in libwayland's object map,
/// causing a fatal protocol error when the compositor recycles that ID on a subsequent offer.
unsafe fn destroy_data_offer(window: &WaylandWindow, offer: *mut wl_data_offer) {
    destroy_data_offer_raw(
        std::mem::transmute(window.wayland.wl_proxy_marshal),
        window.wayland.wl_proxy_destroy,
        offer,
    );
}

/// [`destroy_data_offer`], reachable from `WaylandWindow::drop`.
pub(super) unsafe fn destroy_data_offer_for_teardown(
    window: &WaylandWindow,
    offer: *mut wl_data_offer,
) {
    destroy_data_offer(window, offer);
}

/// [`destroy_data_offer`] against explicit libwayland entry points, so the
/// pair can be exercised without a compositor (see the tests below).
unsafe fn destroy_data_offer_raw(
    marshal: unsafe extern "C" fn(*mut wl_proxy, u32),
    proxy_destroy: unsafe extern "C" fn(*mut wl_proxy),
    offer: *mut wl_data_offer,
) {
    if offer.is_null() {
        return;
    }
    // wl_data_offer.destroy: opcode 2, signature "".
    marshal(offer as *mut wl_proxy, 2);
    proxy_destroy(offer as *mut wl_proxy);
}

/// Marshals `wl_data_offer.accept(serial, mime_type)` (opcode 0, signature `"u?s"`).
unsafe fn data_offer_accept(window: &WaylandWindow, offer: *mut wl_data_offer, serial: u32) {
    let mime = std::ffi::CString::new(URI_LIST_MIME).unwrap();
    let f: unsafe extern "C" fn(*mut wl_proxy, u32, u32, *const c_char) =
        std::mem::transmute(window.wayland.wl_proxy_marshal);
    f(offer as *mut wl_proxy, 0, serial, mime.as_ptr());
}

/// Marshals `wl_data_offer.set_actions(dnd_actions, preferred)` (opcode 4, v3+).
unsafe fn data_offer_set_actions(window: &WaylandWindow, offer: *mut wl_data_offer) {
    if window.data_device_version < 3 {
        return;
    }
    let f: unsafe extern "C" fn(*mut wl_proxy, u32, u32, u32) =
        std::mem::transmute(window.wayland.wl_proxy_marshal);
    f(
        offer as *mut wl_proxy,
        4,
        WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY,
        WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY,
    );
}

extern "C" fn data_device_enter(
    data: *mut c_void,
    _dev: *mut wl_data_device,
    serial: u32,
    _surface: *mut wl_surface,
    x: i32,
    y: i32,
    id: *mut wl_data_offer,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.drag.offer = id;
    window.drag.enter_serial = serial;
    // Classify this offer as a drag and promote its pending `text/uri-list` flag.
    window.drag.begin_drag(id);
    // wl_fixed (24.8) -> logical pixels.
    let pos = azul_core::geom::LogicalPosition::new(x as f32 / 256.0, y as f32 / 256.0);
    window.drag.position = pos;
    if id.is_null() {
        return;
    }
    // MUST accept the offer (and set DnD actions on v3+) or the compositor
    // rejects the drop. Only accept if the source actually offered files.
    if window.drag.has_uri_list {
        unsafe {
            data_offer_accept(window, id, serial);
            data_offer_set_actions(window, id);
        }
        // Wayland file paths cannot be read until drop without blocking; pass a `"<file>"` placeholder during hover.
        let r = window.handle_file_drag_entered(pos, vec!["<file>".to_string()]);
        window.handle_process_event_result(r);
    } else {
        // Decline offer via `accept(serial, null)`.
        unsafe {
            let f: unsafe extern "C" fn(*mut wl_proxy, u32, u32, *const c_char) =
                std::mem::transmute(window.wayland.wl_proxy_marshal);
            f(id as *mut wl_proxy, 0, serial, std::ptr::null());
        }
    }
}

extern "C" fn data_device_motion(
    data: *mut c_void,
    _dev: *mut wl_data_device,
    _time: u32,
    x: i32,
    y: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let pos = azul_core::geom::LogicalPosition::new(x as f32 / 256.0, y as f32 / 256.0);
    window.drag.position = pos;
    if window.drag.has_uri_list && !window.drag.offer.is_null() {
        // Re-accept with the saved enter serial (compositors expect a response
        // on each motion to keep the drag alive). "<file>" placeholder: see
        // data_device_enter — paths are only readable at drop.
        unsafe { data_offer_accept(window, window.drag.offer, window.drag.enter_serial) };
        let r = window.handle_file_drag_entered(pos, vec!["<file>".to_string()]);
        window.handle_process_event_result(r);
    }
}

extern "C" fn data_device_leave(data: *mut c_void, _dev: *mut wl_data_device) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    unsafe { destroy_data_offer(window, window.drag.offer) };
    window.drag.offer = std::ptr::null_mut();
    window.drag.has_uri_list = false;
    let r = window.handle_file_drag_exited();
    window.handle_process_event_result(r);
}

extern "C" fn data_device_drop(data: *mut c_void, _dev: *mut wl_data_device) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let offer = window.drag.offer;
    let pos = window.drag.position;
    if offer.is_null() || !window.drag.has_uri_list {
        return;
    }

    // Receive the text/uri-list payload through a pipe: receive(mime, write_fd)
    // [opcode 1, "sh"], flush, close write end, read read end to EOF.
    let paths = unsafe { receive_uri_list(window, offer) };

    // v3+: finish() [opcode 3] before the destroy pair.
    unsafe {
        if window.data_device_version >= 3 {
            let f: unsafe extern "C" fn(*mut wl_proxy, u32) =
                std::mem::transmute(window.wayland.wl_proxy_marshal);
            f(offer as *mut wl_proxy, 3);
        }
        destroy_data_offer(window, offer);
    }
    window.drag.offer = std::ptr::null_mut();
    window.drag.has_uri_list = false;

    if !paths.is_empty() {
        let r = window.handle_file_drop(pos, paths);
        window.handle_process_event_result(r);
    }
}

/// Ask the source to write `text/uri-list` into a pipe, read it fully, and parse
/// it into local file paths. Returns empty on any failure.
unsafe fn receive_uri_list(window: &WaylandWindow, offer: *mut wl_data_offer) -> Vec<String> {
    let bytes = receive_offer_bytes(window, offer, URI_LIST_MIME);
    let text = String::from_utf8_lossy(&bytes);
    parse_uri_list(&text)
}

/// Worker-thread pipe transfer deadline for `wl_data_offer` reads from external peers.
const OFFER_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Maximum UI-thread wait for a clipboard pipe transfer (matches `x11/clipboard.rs::PASTE_UI_DEADLINE`)
/// so a stalled peer costs at most a brief hitch instead of freezing the event loop for 3 seconds.
pub(super) const PASTE_UI_DEADLINE: std::time::Duration = std::time::Duration::from_millis(400);

/// `wl_data_offer.receive` (opcode 1, signature `"sh"`).
const WL_DATA_OFFER_RECEIVE_OPCODE: u32 = 1;

/// Receives a MIME payload from a `wl_data_offer` pipe (shared by clipboard paste and DnD).
pub(super) unsafe fn receive_offer_bytes(
    window: &WaylandWindow,
    offer: *mut wl_data_offer,
    mime_type: &str,
) -> Vec<u8> {
    receive_from_offer(
        window,
        offer as *mut wl_proxy,
        WL_DATA_OFFER_RECEIVE_OPCODE,
        mime_type,
    )
}

/// Shared pipe-based `receive(mime, fd)` helper for both `wl_data_offer` (opcode 1) and
/// `zwp_primary_selection_offer_v1` (opcode 0).
///
/// Allocates the pipe, marshals the request, and flushes on the UI thread (single-threaded
/// libwayland access), then hands off the blocking pipe drain to the transfer worker.
pub(super) unsafe fn receive_from_offer(
    window: &WaylandWindow,
    offer: *mut wl_proxy,
    receive_opcode: u32,
    mime_type: &str,
) -> Vec<u8> {
    let mut fds = [0i32; 2];
    if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
        return Vec::new();
    }
    let (read_fd, write_fd) = (fds[0], fds[1]);

    let Ok(mime) = std::ffi::CString::new(mime_type) else {
        libc::close(read_fd);
        libc::close(write_fd);
        return Vec::new();
    };
    let f: unsafe extern "C" fn(*mut wl_proxy, u32, *const c_char, i32) =
        std::mem::transmute(window.wayland.wl_proxy_marshal);
    f(offer, receive_opcode, mime.as_ptr(), write_fd);

    // Flush before closing `write_fd` so the request reaches the server and the read end does not deadlock.
    (window.wayland.wl_display_flush)(window.display);
    libc::close(write_fd);

    drain_offer_pipe_off_thread(read_fd, OFFER_READ_TIMEOUT, PASTE_UI_DEADLINE, mime_type)
}

/// Work handed to the Wayland transfer worker: drain this pipe and answer.
struct TransferJob {
    read_fd: i32,
    timeout: std::time::Duration,
    mime_type: String,
    reply: std::sync::mpsc::SyncSender<Vec<u8>>,
}

/// Handle to the lazily spawned transfer worker (one serialized thread prevents unbounded thread
/// creation on stalled peers and isolates abandoned transfers).
fn transfer_worker() -> Option<std::sync::MutexGuard<'static, std::sync::mpsc::Sender<TransferJob>>>
{
    use std::sync::{mpsc, Mutex, OnceLock};
    static WORKER: OnceLock<Mutex<mpsc::Sender<TransferJob>>> = OnceLock::new();
    let m = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<TransferJob>();
        let _ = std::thread::Builder::new()
            .name("azul-wayland-transfer".to_string())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    // `drain_offer_pipe` closes the fd on every exit path, so
                    // abandoning the reply never leaks it.
                    let bytes =
                        unsafe { drain_offer_pipe(job.read_fd, job.timeout, &job.mime_type) };
                    let _ = job.reply.try_send(bytes);
                }
            });
        Mutex::new(tx)
    });
    m.lock().ok()
}

/// Drains `read_fd` on the transfer worker, waiting at most `ui_deadline` on the UI thread
/// (the worker continues draining and closing abandoned fds).
///
/// # Safety
/// `read_fd` must be an owned, open fd; ownership moves to the worker.
pub(super) unsafe fn drain_offer_pipe_off_thread(
    read_fd: i32,
    timeout: std::time::Duration,
    ui_deadline: std::time::Duration,
    mime_type: &str,
) -> Vec<u8> {
    let (reply, answer) = std::sync::mpsc::sync_channel(1);
    let queued = match transfer_worker() {
        Some(sender) => sender
            .send(TransferJob {
                read_fd,
                timeout,
                mime_type: mime_type.to_owned(),
                reply,
            })
            .is_ok(),
        None => false,
    };
    if !queued {
        // No worker: fall back to draining here rather than losing the paste
        // entirely. Still bounded, just by the transfer deadline.
        return drain_offer_pipe(read_fd, timeout, mime_type);
    }
    await_transfer(&answer, ui_deadline, mime_type)
}

/// Wait for the worker's answer, but never longer than `deadline`.
fn await_transfer(
    answer: &std::sync::mpsc::Receiver<Vec<u8>>,
    deadline: std::time::Duration,
    mime_type: &str,
) -> Vec<u8> {
    match answer.recv_timeout(deadline) {
        Ok(bytes) => bytes,
        Err(_) => {
            log_warn!(
                LogCategory::Platform,
                "[Wayland] '{}' source did not answer within {:?} — abandoning the transfer \
                 rather than blocking the UI thread",
                mime_type,
                deadline
            );
            Vec::new()
        }
    }
}

/// Reads a `wl_data_offer` pipe to EOF with timeout and [`MAX_FLAVOR_BYTES`] cap, closing `read_fd` on all paths.
///
/// Uses a non-blocking read end (`O_NONBLOCK` is not set on the write end handed to the source) with
/// `poll` timeout, and discards oversized payloads rather than returning truncated prefixes.
///
/// # Safety
/// `read_fd` must be an owned, open fd; this function closes it.
pub(super) unsafe fn drain_offer_pipe(
    read_fd: i32,
    timeout: std::time::Duration,
    mime_type: &str,
) -> Vec<u8> {
    let flags = libc::fcntl(read_fd, libc::F_GETFL, 0);
    if flags >= 0 {
        libc::fcntl(read_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }

    let deadline = std::time::Instant::now() + timeout;
    let mut buf = Vec::new();
    // One read a round, so that both limits are asked after each: a source that writes without a pause never leaves the pipe
    // empty. A pipe holds 64 KB.
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if buf.len() as u64 > MAX_FLAVOR_BYTES {
            log_warn!(
                LogCategory::Platform,
                "[Wayland] '{}' transfer exceeded the {}-byte cap — abandoning it. The protocol \
                 declares no length, so counting is the only bound there is.",
                mime_type,
                MAX_FLAVOR_BYTES
            );
            libc::close(read_fd);
            // Discard oversized payload rather than returning a truncated prefix.
            return Vec::new();
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            log_warn!(
                LogCategory::Platform,
                "[Wayland] '{}' transfer timed out after {:?} ({} bytes read) — abandoning the \
                 pipe rather than blocking the UI thread",
                mime_type,
                timeout,
                buf.len()
            );
            break;
        }

        let mut pfd = libc::pollfd {
            fd: read_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // `.max(1)`: ensure sub-millisecond remainder polls rather than spinning.
        let timeout_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
        let ready = libc::poll(&mut pfd, 1, timeout_ms);
        if ready < 0 {
            if *libc::__errno_location() == libc::EINTR {
                continue;
            }
            break;
        }
        if ready == 0 {
            continue; // deadline check above turns this into the timeout branch
        }

        // `POLLHUP` without pending data still requires `read()` to observe EOF.
        let n = libc::read(read_fd, chunk.as_mut_ptr() as *mut c_void, chunk.len());
        if n > 0 {
            buf.extend_from_slice(&chunk[..n as usize]);
        } else if n == 0 {
            break;
        } else {
            let err = *libc::__errno_location();
            if err != libc::EINTR && err != libc::EAGAIN && err != libc::EWOULDBLOCK {
                break;
            }
        }
    }
    libc::close(read_fd);

    buf
}

/// Parses an RFC 2483 `text/uri-list` payload into decoded local paths (skipping `#` comments).
fn parse_uri_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split("\r\n").flat_map(|l| l.split('\n')) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let path = if let Some(rest) = line.strip_prefix("file://") {
            match rest.find('/') {
                Some(idx) => &rest[idx..],
                None => continue,
            }
        } else if line.starts_with('/') {
            line
        } else {
            continue;
        };
        out.push(percent_decode(path));
    }
    out
}

/// Minimal `%XX` percent-decoder; invalid escapes pass through unchanged.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

extern "C" fn data_device_selection(
    data: *mut c_void,
    _dev: *mut wl_data_device,
    id: *mut wl_data_offer,
) {
    // Stash the current clipboard selection offer (destroying the prior one); null clears selection.
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let old = window.clipboard_offer;
    if !old.is_null() && old != id {
        unsafe { destroy_data_offer(window, old) };
    }
    window.clipboard_offer = id;
    // Promote this offer's MIME list so clipboard reads avoid probing unsupported flavors.
    window.drag.begin_selection(id);
    super::clipboard::selection_is(if id.is_null() {
        super::clipboard::Selection::Empty
    } else {
        super::clipboard::Selection::Offers(window.drag.clipboard_mimes())
    });
}

// Primary selection (`zwp_primary_selection_v1`: select-to-copy / middle-click paste)

/// `zwp_primary_selection_offer_v1.destroy` (opcode 1, distinct from `wl_data_offer.destroy`'s opcode 2).
const PRIMARY_OFFER_DESTROY_OPCODE: u32 = 1;
/// `zwp_primary_selection_offer_v1.receive` (opcode 0, vs. `wl_data_offer.receive` opcode 1).
pub(super) const PRIMARY_OFFER_RECEIVE_OPCODE: u32 = 0;
/// `zwp_primary_selection_source_v1.destroy` (opcode 1).
const PRIMARY_SOURCE_DESTROY_OPCODE: u32 = 1;

static PRIMARY_SELECTION_DEVICE_LISTENER: zwp_primary_selection_device_v1_listener =
    zwp_primary_selection_device_v1_listener {
        data_offer: primary_selection_data_offer,
        selection: primary_selection_selection,
    };

static PRIMARY_SELECTION_OFFER_LISTENER: zwp_primary_selection_offer_v1_listener =
    zwp_primary_selection_offer_v1_listener {
        offer: primary_selection_offer_mime,
    };

pub(super) static PRIMARY_SELECTION_SOURCE_LISTENER: zwp_primary_selection_source_v1_listener =
    zwp_primary_selection_source_v1_listener {
        send: primary_selection_source_send,
        cancelled: primary_selection_source_cancelled,
    };

/// Creates `zwp_primary_selection_device_v1` once both manager and seat are bound (idempotent).
pub(super) unsafe fn try_init_primary_selection(window: &mut WaylandWindow, data: *mut c_void) {
    if window.primary_selection_initialized
        || window.primary_selection_manager.is_null()
        || window.seat.is_null()
    {
        return;
    }
    // get_device(new_id<device>, seat): opcode 1, signature "no".
    type GetDeviceCtor = unsafe extern "C" fn(
        *mut wl_proxy,
        u32,
        *const wl_interface,
        *mut c_void,
        *mut wl_seat,
    ) -> *mut wl_proxy;
    let ctor: GetDeviceCtor = std::mem::transmute(window.wayland.wl_proxy_marshal_constructor);
    let dev = ctor(
        window.primary_selection_manager as *mut wl_proxy,
        1,
        get_primary_selection_device_v1_interface(),
        std::ptr::null_mut(),
        window.seat,
    );
    if dev.is_null() {
        return;
    }
    (window.wayland.wl_proxy_add_listener)(
        dev,
        &PRIMARY_SELECTION_DEVICE_LISTENER as *const _ as *const _,
        data,
    );
    window.primary_selection_device = dev as *mut zwp_primary_selection_device_v1;
    window.track_listener(dev);
    window.primary_selection_initialized = true;
    log_debug!(
        LogCategory::Platform,
        "[Wayland] primary selection bound — middle-click paste is live"
    );
}

/// Creates primary-selection devices for non-primary seats on arrival (idempotent).
pub(super) unsafe fn try_init_seat_primary_selections(
    window: &mut WaylandWindow,
    data: *mut c_void,
) {
    if window.primary_selection_manager.is_null() {
        return;
    }
    let pending: Vec<(u64, *mut wl_seat)> = window
        .seats
        .iter()
        .filter(|(id, _)| *id != azul_core::window::PRIMARY_POINTER_SEAT)
        .filter(|(id, _)| !window.seat_primary_selection_devices.contains_key(id))
        .map(|(id, e)| (id, e.seat.cast::<wl_seat>()))
        .collect();
    for (seat_id, seat) in pending {
        if seat.is_null() {
            continue;
        }
        type GetDeviceCtor = unsafe extern "C" fn(
            *mut wl_proxy,
            u32,
            *const wl_interface,
            *mut c_void,
            *mut wl_seat,
        ) -> *mut wl_proxy;
        let ctor: GetDeviceCtor = std::mem::transmute(window.wayland.wl_proxy_marshal_constructor);
        let dev = ctor(
            window.primary_selection_manager as *mut wl_proxy,
            1,
            get_primary_selection_device_v1_interface(),
            std::ptr::null_mut(),
            seat,
        );
        if dev.is_null() {
            continue;
        }
        (window.wayland.wl_proxy_add_listener)(
            dev,
            &SEAT_PRIMARY_SELECTION_DEVICE_LISTENER as *const _ as *const _,
            data,
        );
        window.track_listener(dev);
        window
            .seat_primary_selection_devices
            .insert(seat_id, dev as *mut zwp_primary_selection_device_v1);
        log_debug!(
            LogCategory::Platform,
            "[Wayland] primary selection bound for pointer seat {}",
            seat_id
        );
    }
}

static SEAT_PRIMARY_SELECTION_DEVICE_LISTENER: zwp_primary_selection_device_v1_listener =
    zwp_primary_selection_device_v1_listener {
        data_offer: seat_primary_selection_data_offer,
        selection: seat_primary_selection_selection,
    };

pub(super) static SEAT_PRIMARY_SELECTION_SOURCE_LISTENER: zwp_primary_selection_source_v1_listener =
    zwp_primary_selection_source_v1_listener {
        send: seat_primary_selection_source_send,
        cancelled: seat_primary_selection_source_cancelled,
    };

/// Attaches `PRIMARY_SELECTION_OFFER_LISTENER` to a secondary seat's offer (paste requests UTF-8 plain text).
extern "C" fn seat_primary_selection_data_offer(
    data: *mut c_void,
    _dev: *mut zwp_primary_selection_device_v1,
    offer: *mut zwp_primary_selection_offer_v1,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    unsafe {
        (window.wayland.wl_proxy_add_listener)(
            offer as *mut wl_proxy,
            &PRIMARY_SELECTION_OFFER_LISTENER as *const _ as *const _,
            data,
        );
    }
}

/// Updates the secondary seat's active primary-selection offer (or clears it when null).
extern "C" fn seat_primary_selection_selection(
    data: *mut c_void,
    dev: *mut zwp_primary_selection_device_v1,
    id: *mut zwp_primary_selection_offer_v1,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let Some(seat_id) = window
        .seat_primary_selection_devices
        .iter()
        .find(|(_, d)| **d == dev)
        .map(|(s, _)| *s)
    else {
        unsafe { destroy_primary_offer(window, id) };
        return;
    };
    let old = window
        .seat_primary_offers
        .remove(&seat_id)
        .unwrap_or(std::ptr::null_mut());
    if !old.is_null() && old != id {
        unsafe { destroy_primary_offer(window, old) };
    }
    if !id.is_null() {
        window.seat_primary_offers.insert(seat_id, id);
    }
}

/// Maps a secondary seat's primary-selection source proxy to the text it serves.
extern "C" fn seat_primary_selection_source_send(
    data: *mut c_void,
    source: *mut zwp_primary_selection_source_v1,
    _mime: *const c_char,
    fd: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let text = window
        .seat_primary_texts
        .get(&(source as usize))
        .cloned()
        .unwrap_or_default();
    unsafe { serve_paste(window, fd, text.into_bytes()) };
}

extern "C" fn seat_primary_selection_source_cancelled(
    data: *mut c_void,
    source: *mut zwp_primary_selection_source_v1,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.seat_primary_texts.remove(&(source as usize));
    window
        .seat_primary_selection_sources
        .retain(|_, s| *s != source);
    unsafe {
        let destroy: unsafe extern "C" fn(*mut wl_proxy, u32) =
            std::mem::transmute(window.wayland.wl_proxy_marshal);
        destroy(source as *mut wl_proxy, PRIMARY_SOURCE_DESTROY_OPCODE);
        (window.wayland.wl_proxy_destroy)(source as *mut wl_proxy);
    }
}

extern "C" fn primary_selection_data_offer(
    data: *mut c_void,
    _dev: *mut zwp_primary_selection_device_v1,
    offer: *mut zwp_primary_selection_offer_v1,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    unsafe {
        (window.wayland.wl_proxy_add_listener)(
            offer as *mut wl_proxy,
            &PRIMARY_SELECTION_OFFER_LISTENER as *const _ as *const _,
            data,
        );
    }
}

/// Receives advertised MIME types; ignored because primary-selection reads always request UTF-8 plain text.
extern "C" fn primary_selection_offer_mime(
    _data: *mut c_void,
    _offer: *mut zwp_primary_selection_offer_v1,
    _mime: *const c_char,
) {
}

/// The current primary selection changed hands. `id == NULL` clears it.
extern "C" fn primary_selection_selection(
    data: *mut c_void,
    _dev: *mut zwp_primary_selection_device_v1,
    id: *mut zwp_primary_selection_offer_v1,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let old = window.primary_selection_offer;
    if !old.is_null() && old != id {
        unsafe { destroy_primary_offer(window, old) };
    }
    window.primary_selection_offer = id;
}

/// Disposes of a primary-selection offer by sending the destroy request then calling `wl_proxy_destroy`
/// (so server-recycled IDs are freed cleanly).
pub(super) unsafe fn destroy_primary_offer(
    window: &WaylandWindow,
    offer: *mut zwp_primary_selection_offer_v1,
) {
    destroy_primary_offer_raw(
        std::mem::transmute(window.wayland.wl_proxy_marshal),
        window.wayland.wl_proxy_destroy,
        offer,
    );
}

/// [`destroy_primary_offer`] against explicit libwayland entry points, so the
/// pair can be exercised without a compositor (see the tests below).
unsafe fn destroy_primary_offer_raw(
    marshal: unsafe extern "C" fn(*mut wl_proxy, u32),
    proxy_destroy: unsafe extern "C" fn(*mut wl_proxy),
    offer: *mut zwp_primary_selection_offer_v1,
) {
    if offer.is_null() {
        return;
    }
    marshal(offer as *mut wl_proxy, PRIMARY_OFFER_DESTROY_OPCODE);
    proxy_destroy(offer as *mut wl_proxy);
}

/// The compositor (on behalf of the pasting client) pulls our selected text.
extern "C" fn primary_selection_source_send(
    data: *mut c_void,
    source: *mut zwp_primary_selection_source_v1,
    _mime: *const c_char,
    fd: i32,
) {
    let window = unsafe { &*(data as *const WaylandWindow) };
    let text = super::clipboard::native_primary_text_of(SourceId::of(source)).unwrap_or_default();
    unsafe { serve_paste(window, fd, text.into_bytes()) };
}

/// Another client or another window of ours claimed the primary selection: stop serving what this
/// source offered, and release it (both halves, like every destructor here).
extern "C" fn primary_selection_source_cancelled(
    data: *mut c_void,
    source: *mut zwp_primary_selection_source_v1,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    super::clipboard::primary_cancelled(SourceId::of(source));
    if window.primary_selection_source == source {
        window.primary_selection_source = std::ptr::null_mut();
    }
    unsafe {
        let destroy: unsafe extern "C" fn(*mut wl_proxy, u32) =
            std::mem::transmute(window.wayland.wl_proxy_marshal);
        destroy(source as *mut wl_proxy, PRIMARY_SOURCE_DESTROY_OPCODE);
        (window.wayland.wl_proxy_destroy)(source as *mut wl_proxy);
    }
}

// `wl_data_source` events (outgoing clipboard)

extern "C" fn data_source_target(
    _data: *mut c_void,
    _source: *mut wl_data_source,
    _mime: *const c_char,
) {
}

/// The compositor (on behalf of the pasting client) pulls our copy text.
extern "C" fn data_source_send(
    data: *mut c_void,
    source: *mut wl_data_source,
    mime: *const c_char,
    fd: i32,
) {
    // Serve the MIME representation requested by the peer and close `fd` on all paths to unblock the reader.
    let requested = if mime.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(mime).to_str().unwrap_or_default().to_owned() }
    };
    let bytes =
        super::clipboard::native_copy_bytes(SourceId::of(source), &requested).unwrap_or_default();
    // Log empty serves because clipboard managers (e.g., klipper) may reclaim the selection.
    crate::plog_info!(
        "[wl-clipboard] send: peer asked for '{}', serving {} byte(s)",
        requested,
        bytes.len()
    );
    let window = unsafe { &*(data as *const WaylandWindow) };
    unsafe { serve_paste(window, fd, bytes) };
}

/// Gives what another program pastes from us to a thread of its own, which writes it into the pipe `fd` and closes it
/// ([`super::outgoing`]).
///
/// # Safety
/// `fd` must be an owned, open fd (a `send` event hands one over).
unsafe fn serve_paste(window: &WaylandWindow, fd: i32, bytes: Vec<u8>) {
    use super::outgoing::Request;
    let pipe = std::os::fd::OwnedFd::from_raw_fd(fd);
    match window.outgoing_pastes.serve(pipe, bytes) {
        Request::Served => {}
        refused @ (Request::TooMany | Request::NoThread) => log_warn!(
            LogCategory::Platform,
            "[Wayland] a paste of another program gets nothing: {:?}",
            refused
        ),
    }
}

/// Another client or another window of ours claimed the clipboard: what this source offered is over.
extern "C" fn data_source_cancelled(data: *mut c_void, source: *mut wl_data_source) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    super::clipboard::copy_cancelled(SourceId::of(source));
    if window.clipboard_source == source {
        window.clipboard_source = std::ptr::null_mut();
    }
    // `wl_data_source.destroy` (opcode 1): send destroy request then `wl_proxy_destroy` to avoid leaking the client proxy.
    unsafe {
        let destroy: unsafe extern "C" fn(*mut wl_proxy, u32) =
            std::mem::transmute(window.wayland.wl_proxy_marshal);
        destroy(source as *mut wl_proxy, 1);
        (window.wayland.wl_proxy_destroy)(source as *mut wl_proxy);
    }
}

extern "C" fn data_source_dnd_drop_performed(_data: *mut c_void, _source: *mut wl_data_source) {}
extern "C" fn data_source_dnd_finished(_data: *mut c_void, _source: *mut wl_data_source) {}
extern "C" fn data_source_action(_data: *mut c_void, _source: *mut wl_data_source, _action: u32) {}

pub(super) static WL_DATA_SOURCE_LISTENER: wl_data_source_listener = wl_data_source_listener {
    target: data_source_target,
    send: data_source_send,
    cancelled: data_source_cancelled,
    dnd_drop_performed: data_source_dnd_drop_performed,
    dnd_finished: data_source_dnd_finished,
    action: data_source_action,
};

static WL_DATA_DEVICE_LISTENER: wl_data_device_listener = wl_data_device_listener {
    data_offer: data_device_data_offer,
    enter: data_device_enter,
    leave: data_device_leave,
    motion: data_device_motion,
    drop: data_device_drop,
    selection: data_device_selection,
};

pub(super) extern "C" fn seat_capabilities_handler(
    data: *mut c_void,
    seat: *mut wl_seat,
    capabilities: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // Secondary seats bind per-seat pointer/keyboard/touch/tablet state routed by proxy.
    if !window.seats.is_primary(seat.cast()) {
        let Some(seat_id) = window.seats.seat_id_of(seat.cast()) else {
            return;
        };
        let has_pointer = capabilities & WL_SEAT_CAPABILITY_POINTER != 0;
        match (has_pointer, window.seats.pointer_of(seat.cast())) {
            (true, None) => {
                let pointer = unsafe { (window.wayland.wl_seat_get_pointer)(seat) };
                unsafe {
                    (window.wayland.wl_pointer_add_listener)(pointer, &WL_POINTER_LISTENER, data)
                };
                window.track_listener(pointer);
                window.seats.set_pointer(seat.cast(), Some(pointer.cast()));
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.device_event_manager.note_device(true);
                }
            }
            (false, Some(_)) => {
                window.seats.set_pointer(seat.cast(), None);
                window.handle_seat_gone(seat_id);
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.device_event_manager.note_device(false);
                }
            }
            _ => {}
        }
        // Secondary seat `wl_keyboard` with per-seat XKB state.
        let has_keyboard = capabilities & WL_SEAT_CAPABILITY_KEYBOARD != 0;
        match (has_keyboard, window.seats.keyboard_of(seat.cast())) {
            (true, None) => {
                let keyboard = unsafe { (window.wayland.wl_seat_get_keyboard)(seat) };
                unsafe {
                    (window.wayland.wl_keyboard_add_listener)(keyboard, &WL_KEYBOARD_LISTENER, data)
                };
                window.track_listener(keyboard);
                window
                    .seats
                    .set_keyboard(seat.cast(), Some(keyboard.cast()));
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.device_event_manager.note_device(true);
                }
            }
            (false, Some(_)) => {
                window.seats.set_keyboard(seat.cast(), None);
                window.handle_seat_keyboard_gone(seat_id);
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.device_event_manager.note_device(false);
                }
            }
            _ => {}
        }
        // Secondary seat `wl_touch` sharing the touch listener (routed by proxy).
        let has_touch = capabilities & WL_SEAT_CAPABILITY_TOUCH != 0;
        match (has_touch, window.seats.touch_of(seat.cast())) {
            (true, None) => {
                let touch = unsafe { (window.wayland.wl_seat_get_touch)(seat) };
                unsafe { (window.wayland.wl_touch_add_listener)(touch, &WL_TOUCH_LISTENER, data) };
                window.track_listener(touch);
                window.seats.set_touch(seat.cast(), Some(touch.cast()));
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.device_event_manager.note_device(true);
                }
            }
            (false, Some(_)) => {
                window.seats.set_touch(seat.cast(), None);
                window.handle_touch_cancel(seat_id);
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.device_event_manager.note_device(false);
                }
            }
            _ => {}
        }
        return;
    }

    // `wl_seat.capabilities` is level-triggered (full capability bitmask on each change); compare against bound proxies.
    for (bit, was_bound) in [
        (
            WL_SEAT_CAPABILITY_POINTER,
            !window.pointer_state.pointer.is_null(),
        ),
        (WL_SEAT_CAPABILITY_KEYBOARD, !window.keyboard.is_null()),
        (WL_SEAT_CAPABILITY_TOUCH, !window.touch.is_null()),
    ] {
        let has_now = capabilities & bit != 0;
        if has_now != was_bound {
            if let Some(ref mut lw) = window.common.layout_window {
                lw.device_event_manager.note_device(has_now);
            }
        }
    }

    if capabilities & WL_SEAT_CAPABILITY_POINTER != 0 {
        let pointer = unsafe { (window.wayland.wl_seat_get_pointer)(seat) };
        window.pointer_state.pointer = pointer;
        unsafe { (window.wayland.wl_pointer_add_listener)(pointer, &WL_POINTER_LISTENER, data) };
        window.track_listener(pointer);
        // The gestures global and the pointer arrive in either order, so both
        // sides call this and it is idempotent — same shape as try_init_tablet.
        unsafe { try_init_pointer_gestures(window, data) };
    }

    if capabilities & WL_SEAT_CAPABILITY_KEYBOARD != 0 {
        let keyboard = unsafe { (window.wayland.wl_seat_get_keyboard)(seat) };
        window.keyboard = keyboard;
        unsafe { (window.wayland.wl_keyboard_add_listener)(keyboard, &WL_KEYBOARD_LISTENER, data) };
        window.track_listener(keyboard);
    }

    if capabilities & WL_SEAT_CAPABILITY_TOUCH != 0 {
        let touch = unsafe { (window.wayland.wl_seat_get_touch)(seat) };
        window.touch = touch;
        unsafe { (window.wayland.wl_touch_add_listener)(touch, &WL_TOUCH_LISTENER, data) };
        window.track_listener(touch);
    }
}

pub(super) extern "C" fn seat_name_handler(
    _data: *mut c_void,
    _seat: *mut wl_seat,
    _name: *const c_char,
) {
}

// wl_keyboard listener
pub(super) extern "C" fn keyboard_keymap_handler(
    data: *mut c_void,
    keyboard: *mut wl_keyboard,
    format: u32,
    fd: i32,
    size: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Keymap events are per `wl_keyboard`; route to the owning seat's XKB state.
    let seat_id = window.seats.seat_id_for_keyboard(keyboard.cast());
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        if let Some((context, keymap, state)) = parse_xkb_keymap(window, format, fd, size) {
            let seat_kb = window.seat_keyboard_mut(seat_id);
            seat_kb.xkb.context = context;
            seat_kb.xkb.keymap = keymap;
            seat_kb.xkb.state = state;
        }
        return;
    }
    let Some((context, keymap, state)) = parse_xkb_keymap(window, format, fd, size) else {
        return;
    };
    window.keyboard_state.context = context;
    window.keyboard_state.keymap = keymap;
    window.keyboard_state.state = state;
    // Compose tables depend on locale rather than keymap; preserve across keymap switches so in-flight sequences survive.
    if window.keyboard_state.compose.is_none() {
        let library: std::rc::Rc<dyn std::any::Any> = window.xkb.clone();
        // The locale the session names, read once at the start of the app.
        let locale = window
            .resources
            .app_shared
            .settings()
            .platform
            .compose_locale()
            .to_string();
        window.keyboard_state.compose = window
            .xkb
            .compose_fns()
            .and_then(|fns| ComposeSequencer::new(fns, library, &locale));
    }
}

/// Maps the compositor's keymap fd and builds an `(xkb_keymap, xkb_state)` pair (shared across seats; closes fd).
fn parse_xkb_keymap(
    window: &WaylandWindow,
    format: u32,
    fd: i32,
    size: u32,
) -> Option<(*mut xkb_context, *mut xkb_keymap, *mut xkb_state)> {
    if format != WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 || size == 0 {
        unsafe { libc::close(fd) };
        return None;
    }

    // Read the NUL-terminated sealed shm keymap via `mmap` rather than `read()` and degrade gracefully on errors.
    let map = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size as usize,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            fd,
            0,
        )
    };
    if map == libc::MAP_FAILED {
        unsafe { libc::close(fd) };
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(map as *const u8, size as usize) };
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let c_string = std::ffi::CString::new(&bytes[..end]).ok();
    unsafe {
        libc::munmap(map, size as usize);
        libc::close(fd);
    }
    let c_string = match c_string {
        Some(c) => c,
        None => return None,
    };

    let context = unsafe { (window.xkb.xkb_context_new)(XKB_CONTEXT_NO_FLAGS) };
    if context.is_null() {
        return None;
    }
    let keymap = unsafe {
        (window.xkb.xkb_keymap_new_from_string)(
            context,
            c_string.as_ptr(),
            XKB_KEYMAP_FORMAT_TEXT_V1,
            XKB_KEYMAP_COMPILE_NO_FLAGS,
        )
    };
    if keymap.is_null() {
        // Keep prior keymap/state if compilation fails to avoid null `xkb_state` dereferences.
        crate::log_warn!(
            LogCategory::Platform,
            "[Wayland] xkb_keymap_new_from_string failed to parse the keymap; keyboard input \
             disabled"
        );
        return None;
    }
    let state = unsafe { (window.xkb.xkb_state_new)(keymap) };
    if state.is_null() {
        return None;
    }
    Some((context, keymap, state))
}

pub(super) extern "C" fn keyboard_key_handler(
    data: *mut c_void,
    keyboard: *mut wl_keyboard,
    serial: u32,
    _time: u32,
    key: u32,
    state: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Record key serial before keymap guard so `set_selection` works without prior pointer clicks.
    window.last_input_serial = serial;
    let seat_id = window.seats.seat_id_for_keyboard(keyboard.cast());
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        // Route secondary seat key events to that seat's keyboard state.
        window.handle_seat_key(seat_id, key, state);
        return;
    }
    // Skip translation if the keymap failed to compile (`xkb_state` is null).
    if window.keyboard_state.state.is_null() {
        return;
    }
    window.handle_key(key, state);
}

pub(super) extern "C" fn keyboard_modifiers_handler(
    data: *mut c_void,
    keyboard: *mut wl_keyboard,
    _serial: u32,
    mods_depressed: u32,
    mods_latched: u32,
    mods_locked: u32,
    group: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seats.seat_id_for_keyboard(keyboard.cast());
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        // Update the secondary seat's XKB state and lock flags.
        let xkb_state = window
            .seat_keyboards
            .get(&seat_id)
            .map_or(std::ptr::null_mut(), |k| k.xkb.state);
        if xkb_state.is_null() {
            return;
        }
        unsafe {
            (window.xkb.xkb_state_update_mask)(
                xkb_state,
                mods_depressed,
                mods_latched,
                mods_locked,
                0,
                0,
                group,
            )
        };
        if let Some(is_active) = window.xkb.xkb_state_mod_name_is_active {
            const LOCKED: u32 = 1 << 2;
            let query = |name: &[u8]| -> bool {
                unsafe { is_active(xkb_state, name.as_ptr().cast(), LOCKED) == 1 }
            };
            let caps = query(b"Lock\0");
            let num = query(b"Mod2\0");
            let ks = window.common.keyboard_seat_mut(seat_id);
            ks.locks.caps_lock = caps;
            ks.locks.num_lock = num;
        }
        return;
    }
    if window.keyboard_state.state.is_null() {
        return;
    }
    unsafe {
        (window.xkb.xkb_state_update_mask)(
            window.keyboard_state.state,
            mods_depressed,
            mods_latched,
            mods_locked,
            0,
            0,
            group,
        )
    };

    // Query Caps Lock / Num Lock via `xkb_state_mod_name_is_active` since `mods_locked` uses keymap-specific bit indices.
    if let Some(is_active) = window.xkb.xkb_state_mod_name_is_active {
        // XKB_STATE_MODS_LOCKED. Named constants are not exported by the C
        // header in a form worth binding for one use.
        const LOCKED: u32 = 1 << 2;
        // xkb's own names: caps lock is "Lock", num lock is "Mod2".
        let query = |name: &[u8]| -> bool {
            // 1 = active, 0 = not, -1 = no such modifier in this keymap.
            unsafe { is_active(window.keyboard_state.state, name.as_ptr().cast(), LOCKED) == 1 }
        };
        let caps = query(b"Lock\0");
        let num = query(b"Mod2\0");
        let ks = window.common.keyboard_state_mut();
        ks.locks.caps_lock = caps;
        ks.locks.num_lock = num;
        // Scroll lock has no conventional xkb name — the same reason the X11
        // path leaves it alone rather than guessing at a Mod3/Mod5 bit.
    }
}

// xdg_surface listener
pub(super) extern "C" fn xdg_surface_configure_handler(
    data: *mut c_void,
    xdg_surface: *mut xdg_surface,
    serial: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    unsafe { (window.wayland.xdg_surface_ack_configure)(xdg_surface, serial) };
    let first_configure = !window.configured;
    window.configured = true;

    // Complete non-resize/repeated configures with an empty surface commit so the compositor does not stall or drop the connection.
    let size_changed_batch = std::mem::take(&mut window.configure_size_changed);
    if !first_configure && !size_changed_batch {
        unsafe { (window.wayland.wl_surface_commit)(window.surface) };
        super::wl_trace!(
            window.resources.linux().wl_trace,
            "xdg_surface.ack_configure serial={serial}: state-only — completed with an              empty commit"
        );
    }
    // Force full layout regeneration only on the initial map configure (post-map size updates go through `xdg_toplevel_configure_handler`).
    if first_configure {
        window
            .common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
    }
    // request_redraw() raises needs_redraw so the frame that applies whatever
    // was decided actually happens.
    window.request_redraw();
}

// xdg_toplevel listener handlers
pub(super) extern "C" fn xdg_toplevel_configure_handler(
    data: *mut c_void,
    _xdg_toplevel: *mut xdg_toplevel,
    width: i32,
    height: i32,
    states: *mut wl_array,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // Parse states array to determine window state (maximized, fullscreen, etc.)
    let new_frame = if states.is_null() {
        None
    } else {
        let array = unsafe { &*states };
        let states_data = array.data as *const u32;
        let states_count = array.size / std::mem::size_of::<u32>();

        let mut is_maximized = false;
        let mut is_fullscreen = false;
        let mut is_activated = false;

        for i in 0..states_count {
            let state = unsafe { *states_data.add(i) };
            // XDG toplevel states: 1=maximized, 2=fullscreen, 3=resizing, 4=activated
            match state {
                1 => is_maximized = true,
                2 => is_fullscreen = true,
                4 => is_activated = true,
                _ => {}
            }
        }

        let _ = is_activated; // Can be used for focus indication if needed
        Some(if is_fullscreen {
            WindowFrame::Fullscreen
        } else if is_maximized {
            WindowFrame::Maximized
        } else {
            WindowFrame::Normal
        })
    };

    // Snapshot baseline before mutating window state on OS-driven configure changes, skipping no-op repeats.
    let frame_changed =
        new_frame.is_some_and(|f| window.common.current_window_state().flags.frame != f);
    let size_changed = width > 0
        && height > 0
        && (width != window.common.current_window_state().size.dimensions.width as i32
            || height != window.common.current_window_state().size.dimensions.height as i32);

    if frame_changed || size_changed {
        window.snapshot_window_state_baseline("wayland.xdg_toplevel_configure_handler");
    }
    if let Some(frame) = new_frame {
        // Source = Os: the compositor has already applied the frame state, so
        // the OS-sync baseline advances with it and the next sync_window_state()
        // does not send xdg_toplevel_set_maximized straight back.
        window.common.update_window_state(
            crate::desktop::shell2::common::event::WindowStateSource::Os,
            |ws| {
                ws.flags.frame = frame;
            },
        );
    }

    // Record configure count for resize/pool diagnostics.
    super::CONFIGURES_SEEN.fetch_add(1, core::sync::atomic::Ordering::Relaxed);

    // If width/height are non-zero, the compositor is requesting a specific size
    if width > 0 && height > 0 {
        let current_width = window.common.current_window_state().size.dimensions.width as i32;
        let current_height = window.common.current_window_state().size.dimensions.height as i32;

        super::wl_trace!(
            window.resources.linux().wl_trace,
            "xdg_toplevel.configure {}x{} (current {}x{}) changed={} — configures={} {}",
            width,
            height,
            current_width,
            current_height,
            width != current_width || height != current_height,
            super::CONFIGURES_SEEN.load(core::sync::atomic::Ordering::Relaxed),
            super::pool_census(),
        );

        if width != current_width || height != current_height {
            super::CONFIGURES_RESIZED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            // Size changed in this configure batch; defer commit to the frame path's new-size buffer instead of empty-committing.
            window.configure_size_changed = true;
            // Store old context for breakpoint detection
            let old_context = window.dynamic_selector_context.clone();
            let old_logical =
                azul_core::geom::LogicalSize::new(current_width as f32, current_height as f32);

            window.common.update_window_state(
                crate::desktop::shell2::common::event::WindowStateSource::Os,
                |ws| {
                    ws.size.dimensions.width = width as f32;
                    ws.size.dimensions.height = height as f32;
                },
            );
            // Coalesce resize layout updates to one per frame and skip full `layout()` unless size queries, breakpoints, or initial layout require it.
            let full = window.common.request_regeneration_for_resize(
                old_logical,
                azul_core::geom::LogicalSize::new(width as f32, height as f32),
            );
            super::wl_trace!(
                window.resources.linux().wl_trace,
                "xdg_toplevel.configure resize {}x{} -> {}x{}: {}",
                current_width,
                current_height,
                width,
                height,
                if full {
                    "FULL regeneration (boundary crossed)"
                } else {
                    "fast relayout"
                },
            );

            // Update dynamic selector context with new viewport dimensions
            window.dynamic_selector_context.viewport_width = width as f32;
            window.dynamic_selector_context.viewport_height = height as f32;
            window.dynamic_selector_context.orientation = if width > height {
                azul_css::dynamic_selector::OrientationType::Landscape
            } else {
                azul_css::dynamic_selector::OrientationType::Portrait
            };

            // Check if any CSS breakpoints were crossed
            if old_context.viewport_breakpoint_changed(
                &window.dynamic_selector_context,
                super::super::super::common::CSS_BREAKPOINTS,
            ) {
                log_debug!(
                    LogCategory::Layout,
                    "[Wayland Resize] Breakpoint crossed: {}x{} -> {}x{}",
                    old_context.viewport_width,
                    old_context.viewport_height,
                    window.dynamic_selector_context.viewport_width,
                    window.dynamic_selector_context.viewport_height
                );
            }

            // Resize the rendering surface
            window.resize_surface(width, height);
        }
    }

    // Relayout is already scheduled above (request_regeneration_for_resize keeps
    // the per-pixel drag off the full-regeneration path); this pass exists purely
    // so the app's WindowResize / frame-change callbacks actually run.
    if frame_changed || size_changed {
        let result = window.process_window_events(0);
        window.handle_process_event_result(result);
    }
}

pub(super) extern "C" fn xdg_toplevel_close_handler(
    data: *mut c_void,
    _xdg_toplevel: *mut xdg_toplevel,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    // `xdg_toplevel.close` is a close request: set `close_requested` and emit `WindowClose` so callbacks can veto it.
    let outcome = window.request_window_close("wayland.xdg_toplevel_close_handler");
    window.handle_process_event_result(outcome.result);

    if outcome.confirmed {
        window.is_open = false;
    } else {
        log_debug!(
            LogCategory::Window,
            "[Wayland] xdg_toplevel.close cancelled by callback"
        );
    }
}

pub(super) extern "C" fn xdg_toplevel_configure_bounds_handler(
    _data: *mut c_void,
    _xdg_toplevel: *mut xdg_toplevel,
    _width: i32,
    _height: i32,
) {
    // Optional: could store bounds for future reference
    // This event provides hints about maximum window size
}

pub(super) extern "C" fn xdg_toplevel_wm_capabilities_handler(
    _data: *mut c_void,
    _xdg_toplevel: *mut xdg_toplevel,
    _capabilities: *mut wl_array,
) {
    // Optional: could parse capabilities to know what the compositor supports
    // (e.g., maximize, minimize, fullscreen, window menu)
}

// wl_pointer listeners
pub(super) extern "C" fn pointer_enter_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    serial: u32,
    surface: *mut wl_surface,
    surface_x: i32,
    surface_y: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Secondary pointer seat path (see `seat_id_for_pointer`).
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        // Check whether the entered `wl_surface` belongs to an active popup or the main window.
        let seat_over_popup = window.is_popup_surface(surface);
        window.handle_seat_pointer_enter(
            seat_id,
            serial,
            surface_x as f64 / 256.0,
            surface_y as f64 / 256.0,
            seat_over_popup,
        );
        return;
    }
    // wl_fixed_t (24.8 fixed-point) -> logical f64.
    let (x, y) = (surface_x as f64 / 256.0, surface_y as f64 / 256.0);
    // Classify popup vs. window surface here so `handle_pointer_enter` avoids raw FFI surface pointers.
    let over_popup = window.is_popup_surface(surface);
    // Which popup of the chain (a menu and the submenus opened on it): the
    // motion and buttons that follow without a surface go to it.
    window.pointer_popup_surface = if over_popup { surface as usize } else { 0 };
    window.handle_pointer_enter(serial, x, y, over_popup);
}

pub(super) extern "C" fn pointer_leave_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    serial: u32,
    _surface: *mut wl_surface,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_leave(seat_id);
        return;
    }
    window.handle_pointer_leave(serial);
}

pub(super) extern "C" fn pointer_motion_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    _time: u32,
    surface_x: i32,
    surface_y: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_motion(
            seat_id,
            surface_x as f64 / 256.0,
            surface_y as f64 / 256.0,
        );
        return;
    }
    let (x, y) = (surface_x as f64 / 256.0, surface_y as f64 / 256.0);
    window.handle_pointer_motion(x, y);
}

pub(super) extern "C" fn pointer_button_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    serial: u32,
    _time: u32,
    button: u32,
    state: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_button(seat_id, button, state);
        return;
    }
    window.handle_pointer_button(serial, button, state);
}

pub(super) extern "C" fn pointer_axis_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    _time: u32,
    axis: u32,
    value: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Route secondary seat axis events to that seat's own pointer frame.
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_axis(seat_id, axis, value as f64 / 256.0);
        return;
    }
    window.handle_pointer_axis(axis, value as f64 / 256.0);
}

/// `wl_pointer.frame`: dispatches accumulated axis deltas as one scroll event and resets frame-scoped `axis_source`.
extern "C" fn pointer_frame_handler(data: *mut c_void, pointer: *mut wl_pointer) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Route secondary seat axis events to that seat's own pointer frame.
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_frame(seat_id);
        return;
    }
    window.handle_pointer_frame();
}
// `axis_source` precedes frame axis events; `axis_stop` marks finger lift for momentum/rubber-band.
extern "C" fn pointer_axis_source_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    axis_source: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Route secondary seat axis events to that seat's own pointer frame.
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_axis_source(seat_id, axis_source);
        return;
    }
    window.current_axis_source = axis_source;
}
extern "C" fn pointer_axis_stop_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    _time: u32,
    _axis: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Route secondary seat axis events to that seat's own pointer frame.
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        // Track momentum phase per seat.
        window.handle_seat_pointer_axis_stop(seat_id);
        return;
    }
    window.handle_pointer_axis_stop();
}
/// `wl_pointer.axis_value120` (v8+ high-resolution wheel, 120 units per detent).
extern "C" fn pointer_axis_value120_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    axis: u32,
    value120: i32,
) {
    let window = unsafe { &mut *(data as *mut super::WaylandWindow) };
    // Route secondary seat axis events to that seat's own pointer frame.
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_axis_value120(seat_id, axis, value120);
        return;
    }
    window.handle_pointer_axis_value120(axis, value120);
}

/// `wl_pointer.axis_relative_direction` (v9+ natural-scroll flag).
extern "C" fn pointer_axis_relative_direction_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    axis: u32,
    direction: u32,
) {
    let window = unsafe { &mut *(data as *mut super::WaylandWindow) };
    // Route secondary seat axis events to that seat's own pointer frame.
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        // Track natural-scroll flag per seat.
        window.handle_seat_pointer_axis_relative_direction(seat_id, axis, direction);
        return;
    }
    window.handle_pointer_axis_relative_direction(axis, direction);
}

extern "C" fn pointer_axis_discrete_handler(
    data: *mut c_void,
    pointer: *mut wl_pointer,
    axis: u32,
    discrete: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Route secondary seat axis events to that seat's own pointer frame.
    let seat_id = window.seat_id_for_pointer(pointer);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_pointer_axis_discrete(seat_id, axis, discrete);
        return;
    }
    window.handle_pointer_axis_discrete(axis, discrete);
}

extern "C" fn keyboard_enter_handler(
    data: *mut c_void,
    keyboard: *mut wl_keyboard,
    _serial: u32,
    surface: *mut wl_surface,
    keys: *mut c_void,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };

    let held = unsafe { held_keycodes_from_wl_array(keys) };
    let seat_id = window.seats.seat_id_for_keyboard(keyboard.cast());
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_keyboard_enter(seat_id, &held);
        return;
    }
    // Keep parent window inactive while an `xdg_popup` grab holds keyboard focus; forward keys to the popup.
    {
        use crate::desktop::shell2::common::transient::{
            keyboard_focus_surface, KeyboardFocusSurface,
        };
        let popup_surface = window.is_popup_surface(surface).then_some(surface as usize);
        if keyboard_focus_surface(surface as usize, window.surface as usize, popup_surface)
            == KeyboardFocusSurface::Popup
        {
            return;
        }
    }
    window.handle_keyboard_enter(&held);
}

/// Decodes the evdev keycodes held on focus entry from `wl_keyboard.enter`'s `wl_array` (`size` is in bytes).
///
/// # Safety
/// `keys` must be null or a live `wl_array` of `u32`.
pub(super) unsafe fn held_keycodes_from_wl_array(keys: *mut c_void) -> Vec<u32> {
    if keys.is_null() {
        return Vec::new();
    }
    let array = unsafe { &*(keys as *const wl_array) };
    if array.data.is_null() {
        return Vec::new();
    }
    let count = array.size / std::mem::size_of::<u32>();
    let keycodes = array.data as *const u32;
    (0..count).map(|i| unsafe { *keycodes.add(i) }).collect()
}
extern "C" fn keyboard_leave_handler(
    data: *mut c_void,
    keyboard: *mut wl_keyboard,
    _serial: u32,
    surface: *mut wl_surface,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seats.seat_id_for_keyboard(keyboard.cast());
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        window.handle_seat_keyboard_leave(seat_id);
        return;
    }
    // Treat keyboard leave from an active popup surface as popup focus loss rather than parent focus loss.
    {
        use crate::desktop::shell2::common::transient::{
            keyboard_focus_surface, KeyboardFocusSurface,
        };
        let popup_surface = window.is_popup_surface(surface).then_some(surface as usize);
        if keyboard_focus_surface(surface as usize, window.surface as usize, popup_surface)
            == KeyboardFocusSurface::Popup
        {
            // A menu that opened a submenu hands the keyboard to it: that is
            // not the user going elsewhere. Only the topmost popup losing the
            // keyboard is the chain's focus loss.
            let is_topmost = window
                .topmost_popup_mut()
                .is_some_and(|top| top.surface == surface);
            if is_topmost {
                if let Some(popup) = window.popup_with_surface_mut(surface) {
                    popup.keyboard_left();
                }
            }
            window.drive_active_popup();
            return;
        }
    }
    window.handle_keyboard_leave();
}
extern "C" fn keyboard_repeat_info_handler(
    data: *mut c_void,
    keyboard: *mut wl_keyboard,
    rate: i32,
    delay: i32,
) {
    // `rate` = repeats/sec (0 disables repeat); `delay` = ms before first repeat.
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let rate_ms = if rate > 0 {
        (1000 / rate.max(1)) as u32
    } else {
        0
    };
    let delay_ms = delay.max(0) as u32;
    let seat_id = window.seats.seat_id_for_keyboard(keyboard.cast());
    if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
        window.key_repeat_rate_ms = rate_ms;
        window.key_repeat_delay_ms = delay_ms;
    } else {
        // Store repeat rate and delay on the secondary seat's keyboard.
        let kb = window.seat_keyboard_mut(seat_id);
        kb.repeat_rate_ms = rate_ms;
        kb.repeat_delay_ms = delay_ms;
    }
}

/// Translates an XKB keysym to an Azul `VirtualKeyCode` via the shared `x11::events::keysym_to_virtual_keycode` table.
///
/// Returns `None` for unmapped keysyms (character output still flows through `xkb_state_key_get_utf8`).
pub(super) fn keysym_to_virtual_keycode(keysym: xkb_keysym_t) -> Option<VirtualKeyCode> {
    // Re-use the X11 keysym mapping as they are identical
    use super::super::x11::events::keysym_to_virtual_keycode as x11_map;
    x11_map(keysym as super::super::x11::defines::KeySym)
}

// `zwp_text_input_v3` event handlers

/// Pending text-input state buffered between `preedit_string`/`commit_string` and `done`.
pub(super) struct TextInputPendingState {
    pub preedit_text: Option<String>,
    pub preedit_cursor_begin: i32,
    pub preedit_cursor_end: i32,
    pub commit_text: Option<String>,
    /// Number of UTF-8 bytes to delete before cursor
    pub delete_before: u32,
    /// Number of UTF-8 bytes to delete after cursor
    pub delete_after: u32,
}

impl Default for TextInputPendingState {
    fn default() -> Self {
        Self {
            preedit_text: None,
            preedit_cursor_begin: -1,
            preedit_cursor_end: -1,
            commit_text: None,
            delete_before: 0,
            delete_after: 0,
        }
    }
}

pub(super) extern "C" fn text_input_enter_handler(
    data: *mut c_void,
    text_input: *mut zwp_text_input_v3,
    _surface: *mut wl_surface,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Mark seat input eligible on enter; enabling follows the seat's caret in `sync_seat_text_inputs`.
    if window.seat_of_text_input(text_input) != azul_core::window::PRIMARY_POINTER_SEAT {
        return;
    }
    log_debug!(
        LogCategory::Platform,
        "[Wayland] text_input_v3: enter - IME activated for surface"
    );
    // The compositor tells us IME is available for this surface.
    // We'll call enable() when a contenteditable gains focus.
    window.text_input_active = true;
}

pub(super) extern "C" fn text_input_leave_handler(
    data: *mut c_void,
    text_input: *mut zwp_text_input_v3,
    _surface: *mut wl_surface,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let seat_id = window.seat_of_text_input(text_input);
    if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
        log_debug!(
            LogCategory::Platform,
            "[Wayland] text_input_v3: leave - IME deactivated"
        );
        window.text_input_active = false;
    }
    window.end_composition(seat_id);
}

pub(super) extern "C" fn text_input_preedit_string_handler(
    data: *mut c_void,
    text_input: *mut zwp_text_input_v3,
    text: *const std::ffi::c_char,
    cursor_begin: i32,
    cursor_end: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let preedit = if text.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(text) }
            .to_str()
            .ok()
            .map(|s| s.to_string())
    };
    log_debug!(
        LogCategory::Platform,
        "[Wayland] text_input_v3: preedit_string letters={:?} cursor={}..{}",
        preedit.as_ref().map(|preedit| preedit.chars().count()),
        cursor_begin,
        cursor_end
    );
    let seat_id = window.seat_of_text_input(text_input);
    let pending = if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
        &mut window.text_input_pending
    } else {
        window.seat_text_input_pending.entry(seat_id).or_default()
    };
    pending.preedit_text = preedit;
    pending.preedit_cursor_begin = cursor_begin;
    pending.preedit_cursor_end = cursor_end;
}

pub(super) extern "C" fn text_input_commit_string_handler(
    data: *mut c_void,
    text_input: *mut zwp_text_input_v3,
    text: *const std::ffi::c_char,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let commit = if text.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(text) }
            .to_str()
            .ok()
            .map(|s| s.to_string())
    };
    log_debug!(
        LogCategory::Platform,
        "[Wayland] text_input_v3: commit_string letters={:?}",
        commit.as_ref().map(|commit| commit.chars().count())
    );
    let seat_id = window.seat_of_text_input(text_input);
    if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
        window.text_input_pending.commit_text = commit;
    } else {
        window
            .seat_text_input_pending
            .entry(seat_id)
            .or_default()
            .commit_text = commit;
    }
}

pub(super) extern "C" fn text_input_delete_surrounding_text_handler(
    data: *mut c_void,
    text_input: *mut zwp_text_input_v3,
    before_length: u32,
    after_length: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    log_debug!(
        LogCategory::Platform,
        "[Wayland] text_input_v3: delete_surrounding_text before={} after={}",
        before_length,
        after_length
    );
    let seat_id = window.seat_of_text_input(text_input);
    let pending = if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
        &mut window.text_input_pending
    } else {
        window.seat_text_input_pending.entry(seat_id).or_default()
    };
    pending.delete_before = before_length;
    pending.delete_after = after_length;
}

pub(super) extern "C" fn text_input_done_handler(
    data: *mut c_void,
    text_input: *mut zwp_text_input_v3,
    serial: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Apply `done` at the owning seat's caret.
    let seat_id = window.seat_of_text_input(text_input);
    if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
        let pending = window
            .seat_text_input_pending
            .remove(&seat_id)
            .unwrap_or_default();
        window.apply_seat_text_input_done(seat_id, pending);
        return;
    }
    log_debug!(
        LogCategory::Platform,
        "[Wayland] text_input_v3: done serial={}",
        serial
    );

    // Extract all pending state at once
    let commit_text = window.text_input_pending.commit_text.take();
    let preedit_text = window.text_input_pending.preedit_text.take();
    let preedit_begin = window.text_input_pending.preedit_cursor_begin;
    let preedit_end = window.text_input_pending.preedit_cursor_end;
    let delete_before = window.text_input_pending.delete_before;
    let delete_after = window.text_input_pending.delete_after;

    // Reset pending state
    window.text_input_pending = TextInputPendingState::default();

    let mut needs_process = false;

    // Step 1: Apply surrounding text deletions
    // The IME sends byte counts, but delete_selection operates on grapheme clusters.
    // Approximate: each deletion request removes one grapheme cluster.
    if delete_before > 0 || delete_after > 0 {
        if let Some(ref mut lw) = window.common.layout_window {
            if let Some(focused) = lw.focus_manager.get_focused_node().copied() {
                // Delete before cursor (backspace direction)
                for _ in 0..delete_before {
                    lw.delete_selection(focused, false);
                }
                // Delete after cursor (forward/delete direction)
                for _ in 0..delete_after {
                    lw.delete_selection(focused, true);
                }
                needs_process = true;
            }
        }
    }

    // Step 2: Commit confirmed text
    if let Some(text) = commit_text {
        if !text.is_empty() {
            if let Some(ref mut lw) = window.common.layout_window {
                // Pass committed string alongside commit clear so `CompositionEnd` carries `data` per W3C.
                lw.text_edit_manager.commit_composition(text.clone());
                let _ = lw.record_text_input(&text);
            }
            needs_process = true;
        }
    }

    if needs_process {
        // Dispatch via the shared result handler on a fresh baseline (committed text emits
        // `EventType::Input` directly rather than via state diff) so relayout and WebRender commits run.
        window.snapshot_window_state_baseline("wayland.text_input_done_handler");
        let result = window.process_window_events(0);
        window.handle_process_event_result(result);
    }

    // Step 3: what is being composed now, shown in the text and told to the app
    let result = window.process_input_method_step("wayland.text_input_done_handler.preedit", |lw| {
        if let Some(preedit) = preedit_text {
            lw.ime_set_preedit(preedit, preedit_begin, preedit_end);
        } else {
            lw.ime_cancel();
        }
    });
    window.handle_process_event_result(result);
    // Preedit changes (set or clear) need a redraw
    window.request_redraw();
}

#[cfg(test)]
mod tests {
    use super::*;

    // Recorded libwayland calls verifying both destroy request and `wl_proxy_destroy` are emitted.
    static MARSHAL_CALLS: std::sync::Mutex<Vec<(usize, u32)>> = std::sync::Mutex::new(Vec::new());
    static DESTROY_CALLS: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
    /// Interleaved order: ("marshal"|"destroy", proxy).
    static ORDER: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

    unsafe extern "C" fn stub_marshal(p: *mut wl_proxy, opcode: u32) {
        MARSHAL_CALLS.lock().unwrap().push((p as usize, opcode));
        ORDER.lock().unwrap().push("marshal");
    }
    unsafe extern "C" fn stub_proxy_destroy(p: *mut wl_proxy) {
        DESTROY_CALLS.lock().unwrap().push(p as usize);
        ORDER.lock().unwrap().push("destroy");
    }

    /// Global recorder lock held by stub-based tests running in parallel.
    static RECORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Resets recorded libwayland calls and acquires the recorder lock (poison-tolerant across panics).
    #[must_use]
    fn reset() -> std::sync::MutexGuard<'static, ()> {
        let guard = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
        MARSHAL_CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        DESTROY_CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        ORDER.lock().unwrap_or_else(|e| e.into_inner()).clear();
        guard
    }

    /// Split this file into top-level item bodies, keyed by the item's first
    /// line. Everything in here is at column 0, so a line that starts with a
    /// non-space, non-`}` character opens the next item.
    fn top_level_items(source: &str) -> Vec<(String, String)> {
        let mut items: Vec<(String, String)> = Vec::new();
        let mut header: Option<String> = None;
        let mut body = String::new();
        for line in source.lines() {
            let opens_item = !line.is_empty()
                && !line.starts_with(char::is_whitespace)
                && !line.starts_with('}')
                && !line.starts_with("//")
                && !line.starts_with('#');
            if opens_item {
                if let Some(h) = header.take() {
                    items.push((h, std::mem::take(&mut body)));
                }
                header = Some(line.to_string());
            }
            if header.is_some() {
                body.push_str(line);
                body.push('\n');
            }
        }
        if let Some(h) = header {
            items.push((h, body));
        }
        items
    }

    /// Verifies every `process_window_events` pass in this file opens on a fresh event-diff baseline.
    #[test]
    fn every_event_pass_in_this_file_opens_on_a_fresh_baseline() {
        const OPENERS: [&str; 3] = [
            "snapshot_window_state_baseline",
            "seed_window_state_baseline",
            "discard_input_delta",
        ];

        let mut offenders = Vec::new();
        for (header, body) in top_level_items(include_str!("events.rs")) {
            if header.starts_with("mod tests") {
                continue;
            }
            let Some(pass_at) = body.find("process_window_events(") else {
                continue;
            };
            let before_pass = &body[..pass_at];
            if !OPENERS.iter().any(|opener| before_pass.contains(opener)) {
                offenders.push(header);
            }
        }

        assert!(
            offenders.is_empty(),
            "these handlers run an event pass on a stale event-diff baseline: {offenders:#?}"
        );
    }

    // Primary selection (`zwp_primary_selection_v1`)

    /// Decode a hand-rolled `wl_interface` back into what libwayland will read
    /// out of it.
    unsafe fn describe(
        i: &wl_interface,
    ) -> (String, i32, Vec<(String, String)>, Vec<(String, String)>) {
        let name = CStr::from_ptr(i.name).to_string_lossy().into_owned();
        let read = |ptr: *const wl_message, count: i32| -> Vec<(String, String)> {
            (0..count)
                .map(|k| {
                    let m = &*ptr.offset(k as isize);
                    (
                        CStr::from_ptr(m.name).to_string_lossy().into_owned(),
                        CStr::from_ptr(m.signature).to_string_lossy().into_owned(),
                    )
                })
                .collect()
        };
        let methods = read(i.methods, i.method_count);
        let events = if i.event_count > 0 {
            read(i.events, i.event_count)
        } else {
            Vec::new()
        };
        (name, i.version, methods, events)
    }

    /// Verifies hand-rolled `primary-selection-unstable-v1` interface tables match protocol XML order and signatures.
    #[test]
    fn the_primary_selection_interfaces_match_the_protocol() {
        unsafe {
            let (name, version, methods, events) =
                describe(get_primary_selection_device_manager_v1_interface());
            assert_eq!(name, "zwp_primary_selection_device_manager_v1");
            assert_eq!(version, 1);
            assert_eq!(
                methods,
                vec![
                    ("create_source".to_string(), "n".to_string()),
                    ("get_device".to_string(), "no".to_string()),
                    ("destroy".to_string(), String::new()),
                ]
            );
            assert!(events.is_empty());

            let (name, version, methods, events) =
                describe(get_primary_selection_device_v1_interface());
            assert_eq!(name, "zwp_primary_selection_device_v1");
            assert_eq!(version, 1);
            assert_eq!(
                methods,
                vec![
                    ("set_selection".to_string(), "?ou".to_string()),
                    ("destroy".to_string(), String::new()),
                ]
            );
            assert_eq!(
                events,
                vec![
                    ("data_offer".to_string(), "n".to_string()),
                    ("selection".to_string(), "?o".to_string()),
                ]
            );

            let (name, version, methods, events) =
                describe(get_primary_selection_offer_v1_interface());
            assert_eq!(name, "zwp_primary_selection_offer_v1");
            assert_eq!(version, 1);
            assert_eq!(
                methods,
                vec![
                    ("receive".to_string(), "sh".to_string()),
                    ("destroy".to_string(), String::new()),
                ]
            );
            assert_eq!(events, vec![("offer".to_string(), "s".to_string())]);

            let (name, version, methods, events) =
                describe(get_primary_selection_source_v1_interface());
            assert_eq!(name, "zwp_primary_selection_source_v1");
            assert_eq!(version, 1);
            assert_eq!(
                methods,
                vec![
                    ("offer".to_string(), "s".to_string()),
                    ("destroy".to_string(), String::new()),
                ]
            );
            assert_eq!(
                events,
                vec![
                    ("send".to_string(), "sh".to_string()),
                    ("cancelled".to_string(), String::new()),
                ]
            );
        }
    }

    /// Verifies `data_offer`'s `new_id` argument specifies the `zwp_primary_selection_offer_v1` interface pointer.
    #[test]
    fn the_new_id_event_carries_its_interface() {
        unsafe {
            let device = get_primary_selection_device_v1_interface();
            let data_offer = &*device.methods.offset(0);
            // `set_selection` takes an object argument (not `new_id`), so its type slot is null.
            assert_eq!(
                CStr::from_ptr(data_offer.name).to_string_lossy(),
                "set_selection"
            );

            let event = &*device.events.offset(0);
            assert_eq!(CStr::from_ptr(event.name).to_string_lossy(), "data_offer");
            assert!(!event.types.is_null());
            let referenced = *event.types;
            assert!(
                !referenced.is_null(),
                "data_offer's new_id has no interface"
            );
            assert_eq!(
                CStr::from_ptr((*referenced).name).to_string_lossy(),
                "zwp_primary_selection_offer_v1"
            );
        }
    }

    /// Verifies primary-selection offer disposal emits destroy opcode 1 followed by `wl_proxy_destroy`.
    #[test]
    fn a_primary_offer_is_destroyed_with_its_own_opcode_and_both_halves() {
        let _recorder = reset();
        let offer = 0x5150 as *mut zwp_primary_selection_offer_v1;
        unsafe { destroy_primary_offer_raw(stub_marshal, stub_proxy_destroy, offer) };

        // The opcode is spelled out, NOT read back from the constant: a test
        // that compares the constant with itself would pass whatever it was
        // changed to.
        assert_eq!(*MARSHAL_CALLS.lock().unwrap(), vec![(0x5150usize, 1u32)]);
        assert_eq!(*DESTROY_CALLS.lock().unwrap(), vec![0x5150usize]);
        assert_eq!(*ORDER.lock().unwrap(), vec!["marshal", "destroy"]);
    }

    /// Verifies marshaled primary-selection opcodes match method indices in the interface table.
    #[test]
    fn the_marshalled_opcodes_are_the_table_positions() {
        let (_, _, methods, _) = unsafe { describe(get_primary_selection_offer_v1_interface()) };
        let position = |name: &str| {
            methods
                .iter()
                .position(|(n, _)| n == name)
                .unwrap_or_else(|| panic!("{name} is not in the offer interface"))
                as u32
        };
        assert_eq!(PRIMARY_OFFER_RECEIVE_OPCODE, position("receive"));
        assert_eq!(PRIMARY_OFFER_DESTROY_OPCODE, position("destroy"));

        let (_, _, methods, _) = unsafe { describe(get_primary_selection_source_v1_interface()) };
        assert_eq!(
            PRIMARY_SOURCE_DESTROY_OPCODE as usize,
            methods.iter().position(|(n, _)| n == "destroy").unwrap()
        );
    }

    /// Verifies null primary-selection offers are a no-op without calling libwayland.
    #[test]
    fn a_null_primary_offer_calls_nothing() {
        let _recorder = reset();
        unsafe {
            destroy_primary_offer_raw(stub_marshal, stub_proxy_destroy, std::ptr::null_mut())
        };
        assert!(MARSHAL_CALLS.lock().unwrap().is_empty());
        assert!(DESTROY_CALLS.lock().unwrap().is_empty());
    }

    // Off-thread clipboard read

    /// Verifies a stalled selection pipe only blocks the UI thread up to `ui_deadline`.
    #[test]
    fn a_silent_wayland_source_costs_only_the_ui_deadline() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (read_fd, write_fd) = (fds[0], fds[1]);

        let started = std::time::Instant::now();
        let bytes = unsafe {
            drain_offer_pipe_off_thread(
                read_fd,
                std::time::Duration::from_secs(3),
                std::time::Duration::from_millis(80),
                "text/plain;charset=utf-8",
            )
        };
        let elapsed = started.elapsed();

        assert!(bytes.is_empty());
        assert!(
            elapsed < std::time::Duration::from_secs(1),
            "the UI thread waited {elapsed:?} on a silent source"
        );
        // Only now let the abandoned worker finish and close the read end.
        unsafe { libc::close(write_fd) };
    }

    /// Verifies responsive selection pipes are read to EOF through the worker thread.
    #[test]
    fn a_wayland_source_that_answers_is_read_to_eof() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (read_fd, write_fd) = (fds[0], fds[1]);

        let payload = b"pasted text";
        unsafe {
            libc::write(write_fd, payload.as_ptr() as *const c_void, payload.len());
            libc::close(write_fd);
        }

        let bytes = unsafe {
            drain_offer_pipe_off_thread(
                read_fd,
                std::time::Duration::from_secs(3),
                std::time::Duration::from_secs(5),
                "text/plain;charset=utf-8",
            )
        };
        assert_eq!(bytes, payload.to_vec());
    }

    /// Verifies `PASTE_UI_DEADLINE` remains sub-second and shorter than `OFFER_READ_TIMEOUT`.
    #[test]
    fn the_wayland_paste_budget_stays_sub_second() {
        assert!(
            PASTE_UI_DEADLINE <= std::time::Duration::from_millis(500),
            "PASTE_UI_DEADLINE = {PASTE_UI_DEADLINE:?}"
        );
        assert!(PASTE_UI_DEADLINE < OFFER_READ_TIMEOUT);
    }

    /// On a tablet the first input of a run may be a finger. Without its serial the compositor gives no selection to a copy that
    /// a touch or a gesture starts, and without XWayland that copy is refused.
    #[test]
    fn a_finger_gives_the_serial_that_a_copy_needs() {
        let source = include_str!("events.rs");
        let start = source
            .find("extern \"C\" fn touch_down_handler(")
            .expect("the handler of a finger that comes down");
        let down = &source[start..];
        let down = &down[..down.find("\n}\n").expect("the end of the handler")];
        let serial = down
            .find("window.last_input_serial = serial;")
            .expect("the serial is stored");
        let dispatch = down
            .find("handle_touch_down(")
            .expect("the touch is handled");
        assert!(
            serial < dispatch,
            "a copy in the callback of this touch comes before the serial"
        );
    }

    /// Sanity-checks that the baseline audit finds the event passes in this file.
    #[test]
    fn the_baseline_audit_actually_finds_the_passes() {
        let passes = top_level_items(include_str!("events.rs"))
            .into_iter()
            .filter(|(header, body)| {
                !header.starts_with("mod tests") && body.contains("process_window_events(")
            })
            .count();
        assert!(
            passes >= 3,
            "the audit only found {passes} event passes in wayland/events.rs — the item splitter \
             stopped matching this file"
        );
    }

    /// Verifies `wl_data_offer` disposal sends the destroy request then calls `wl_proxy_destroy`.
    #[test]
    fn destroys_the_request_and_the_proxy_in_that_order() {
        let _recorder = reset();
        let offer = 0xDEAD_BEEF_usize as *mut wl_data_offer;
        unsafe { destroy_data_offer_raw(stub_marshal, stub_proxy_destroy, offer) };

        assert_eq!(
            *MARSHAL_CALLS.lock().unwrap(),
            vec![(offer as usize, 2)],
            "the wl_data_offer.destroy request (opcode 2) must be sent to the server exactly \
             once, for this offer"
        );
        assert_eq!(
            *DESTROY_CALLS.lock().unwrap(),
            vec![offer as usize],
            "wl_proxy_destroy must free the local proxy exactly once — without it the \
             server-allocated id stays in the client's object map and its next reuse is a fatal \
             protocol error"
        );
        assert_eq!(
            *ORDER.lock().unwrap(),
            vec!["marshal", "destroy"],
            "the request has to go out BEFORE the proxy is freed; the other order marshals \
             through a dead proxy"
        );
    }

    /// Verifies null data offers are ignored without reaching libwayland.
    #[test]
    fn a_null_offer_calls_nothing() {
        let _recorder = reset();
        unsafe { destroy_data_offer_raw(stub_marshal, stub_proxy_destroy, std::ptr::null_mut()) };
        assert!(MARSHAL_CALLS.lock().unwrap().is_empty());
        assert!(DESTROY_CALLS.lock().unwrap().is_empty());
    }

    fn offer(n: usize) -> *mut wl_data_offer {
        n as *mut wl_data_offer
    }

    /// Verifies incoming clipboard offers during a drag do not clear active drag `has_uri_list` state.
    #[test]
    fn a_clipboard_offer_mid_drag_does_not_cancel_the_drop() {
        let mut drag = WaylandDragState::default();
        let dragged = offer(0x1001);
        let clipboard = offer(0x2002);

        drag.begin_offer(dragged);
        drag.note_offered_mime(dragged, URI_LIST_MIME);
        drag.begin_drag(dragged);
        assert!(drag.has_uri_list);

        drag.begin_offer(clipboard);
        drag.note_offered_mime(clipboard, "text/plain");
        assert!(
            drag.has_uri_list,
            "another app's clipboard change is not this drag's business"
        );
    }

    /// Verifies `begin_drag` promotes MIME state only for the matching offer proxy.
    #[test]
    fn a_drag_only_inherits_its_own_mime_advertisement() {
        let mut drag = WaylandDragState::default();
        let with_files = offer(0x1001);
        let without = offer(0x2002);

        drag.begin_offer(with_files);
        drag.note_offered_mime(with_files, URI_LIST_MIME);
        drag.begin_offer(without);
        drag.begin_drag(without);
        assert!(!drag.has_uri_list);

        // Ignore MIME advertisements belonging to a different offer proxy.
        drag.note_offered_mime(with_files, URI_LIST_MIME);
        assert!(!drag.pending_has_uri_list);
    }

    /// Verifies a drag with no offer is not droppable.
    #[test]
    fn a_null_drag_offer_is_not_droppable() {
        let mut drag = WaylandDragState::default();
        drag.begin_offer(std::ptr::null_mut());
        drag.note_offered_mime(std::ptr::null_mut(), URI_LIST_MIME);
        drag.begin_drag(std::ptr::null_mut());
        assert!(!drag.has_uri_list);
    }

    /// Verifies `wl_keyboard.enter` decodes evdev keycodes already held at focus entry.
    #[test]
    fn the_enter_array_yields_every_held_keycode() {
        let mut held: Vec<u32> = vec![29, 42, 16];
        let mut array = wl_array {
            size: held.len() * std::mem::size_of::<u32>(),
            alloc: held.len() * std::mem::size_of::<u32>(),
            data: held.as_mut_ptr() as *mut c_void,
        };

        let decoded =
            unsafe { held_keycodes_from_wl_array(&mut array as *mut wl_array as *mut c_void) };
        assert_eq!(decoded, vec![29, 42, 16]);
    }

    /// Verifies `wl_array.size` is interpreted in bytes (`size / 4` u32 keycodes).
    #[test]
    fn the_enter_array_size_is_bytes_not_elements() {
        let mut held: Vec<u32> = vec![58];
        let mut array = wl_array {
            size: std::mem::size_of::<u32>(),
            alloc: std::mem::size_of::<u32>(),
            data: held.as_mut_ptr() as *mut c_void,
        };
        let decoded =
            unsafe { held_keycodes_from_wl_array(&mut array as *mut wl_array as *mut c_void) };
        assert_eq!(decoded, vec![58]);
    }

    /// Verifies empty and degenerate `wl_array` inputs return no keycodes.
    #[test]
    fn an_empty_or_null_enter_array_holds_nothing() {
        assert!(unsafe { held_keycodes_from_wl_array(std::ptr::null_mut()) }.is_empty());

        let mut empty = wl_array {
            size: 0,
            alloc: 0,
            data: std::ptr::null_mut(),
        };
        assert!(
            unsafe { held_keycodes_from_wl_array(&mut empty as *mut wl_array as *mut c_void) }
                .is_empty()
        );
    }

    /// Verifies unresponsive `wl_data_offer` pipes stop at `timeout` without hanging.
    #[test]
    fn a_silent_pipe_source_cannot_hold_the_ui_thread() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (read_fd, write_fd) = (fds[0], fds[1]);

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let got = unsafe {
                drain_offer_pipe(read_fd, std::time::Duration::from_millis(120), "text/plain")
            };
            let _ = tx.send((got, started.elapsed()));
        });

        let (got, elapsed) = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the drain must give up on its own deadline, not block forever");
        assert!(got.is_empty());
        assert!(
            elapsed >= std::time::Duration::from_millis(100),
            "it must WAIT for the deadline, not spin: {elapsed:?}"
        );
        unsafe { libc::close(write_fd) };
    }

    /// A source that writes without a pause and without an end. The time is over all the same, and the limit of bytes too.
    ///
    /// Mutation: the pipe is read until it is empty before a limit is asked: with a fast writer this never comes back.
    #[test]
    fn a_source_that_never_stops_is_cut_off() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (read_fd, write_fd) = (fds[0], fds[1]);
        let writers: Vec<_> = (0..3)
            .map(|_| {
                std::thread::spawn(move || {
                    let much = vec![b'x'; 64 * 1024];
                    // Ends when the reader closes its end (a Rust program ignores SIGPIPE).
                    while unsafe { libc::write(write_fd, much.as_ptr().cast(), much.len()) } > 0 {}
                })
            })
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let time = std::time::Duration::from_millis(200);
            tx.send(unsafe { drain_offer_pipe(read_fd, time, "text/plain") }.len())
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the drain ends while the source still writes");
        assert!(got as u64 <= MAX_FLAVOR_BYTES + 64 * 1024, "{got} bytes");
        for writer in writers {
            writer.join().unwrap();
        }
        unsafe { libc::close(write_fd) };
    }

    /// Verifies chunked `EAGAIN` pipe reads still receive all bytes before EOF.
    #[test]
    fn a_pipe_that_answers_is_read_to_eof() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (read_fd, write_fd) = (fds[0], fds[1]);

        let payload = vec![b'z'; 200_000];
        let expected = payload.len();
        let writer = std::thread::spawn(move || {
            let mut sent = 0usize;
            while sent < payload.len() {
                let n = unsafe {
                    libc::write(
                        write_fd,
                        payload[sent..].as_ptr() as *const c_void,
                        payload.len() - sent,
                    )
                };
                if n <= 0 {
                    break;
                }
                sent += n as usize;
            }
            unsafe { libc::close(write_fd) };
        });

        let got =
            unsafe { drain_offer_pipe(read_fd, std::time::Duration::from_secs(5), "text/plain") };
        writer.join().unwrap();
        assert_eq!(got.len(), expected);
        assert!(got.iter().all(|b| *b == b'z'));
    }
}

// Pointer lock (`relative-pointer` + `pointer-constraints`)

extern "C" fn relative_pointer_motion(
    data: *mut c_void,
    _p: *mut zwp_relative_pointer_v1,
    _utime_hi: u32,
    _utime_lo: u32,
    _dx: i32,
    _dy: i32,
    dx_unaccel: i32,
    dy_unaccel: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Use unaccelerated deltas (`dx_unaccel`/`dy_unaccel`); `wl_pointer.motion` already carries accelerated motion.
    let dx = defines::wl_fixed_to_f64(dx_unaccel);
    let dy = defines::wl_fixed_to_f64(dy_unaccel);
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    // No `is_cursor_locked` check needed here because `relative_pointer` only emits while locked.
    if let Some(ref mut lw) = window.common.layout_window {
        // Wayland gives no per-device id on this event - the relative pointer
        // is per-seat, not per-device.
        lw.device_event_manager.note_raw_motion(dx, dy, 0);
    }
}

static ZWP_RELATIVE_POINTER_LISTENER: defines::zwp_relative_pointer_v1_listener =
    defines::zwp_relative_pointer_v1_listener {
        relative_motion: relative_pointer_motion,
    };

extern "C" fn locked_pointer_locked(_data: *mut c_void, _p: *mut zwp_locked_pointer_v1) {}

extern "C" fn locked_pointer_unlocked(data: *mut c_void, _p: *mut zwp_locked_pointer_v1) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    // Track lock state from compositor `locked`/`unlocked` events rather than app requests.
    window.common.update_window_state(
        crate::desktop::shell2::common::event::WindowStateSource::Os,
        |s| {
            s.mouse_state.is_cursor_locked = false;
        },
    );
}

static ZWP_LOCKED_POINTER_LISTENER: defines::zwp_locked_pointer_v1_listener =
    defines::zwp_locked_pointer_v1_listener {
        locked: locked_pointer_locked,
        unlocked: locked_pointer_unlocked,
    };

/// Take or release the Wayland pointer lock. Returns whether it is held.
pub(super) unsafe fn set_pointer_lock(
    window: &mut WaylandWindow,
    data: *mut c_void,
    locked: bool,
) -> bool {
    if !locked {
        // Destroying the objects IS the release: a Wayland constraint lives
        // exactly as long as its object, and there is no ungrab request.
        if !window.locked_pointer.is_null() {
            (window.wayland.zwp_locked_pointer_v1_destroy)(window.locked_pointer);
            window.locked_pointer = std::ptr::null_mut();
        }
        if !window.relative_pointer.is_null() {
            (window.wayland.zwp_relative_pointer_v1_destroy)(window.relative_pointer);
            window.relative_pointer = std::ptr::null_mut();
        }
        return false;
    }
    if !window.locked_pointer.is_null() {
        return true; // already held
    }
    // Pointer lock requires both `zwp_relative_pointer_manager_v1` and `zwp_pointer_constraints_v1`.
    if window.pointer_constraints.is_null()
        || window.relative_pointer_manager.is_null()
        || window.pointer_state.pointer.is_null()
        || window.surface.is_null()
    {
        return false;
    }

    let rel = (window
        .wayland
        .zwp_relative_pointer_manager_v1_get_relative_pointer)(
        window.relative_pointer_manager,
        window.pointer_state.pointer,
    );
    if rel.is_null() {
        return false;
    }
    (window.wayland.zwp_relative_pointer_v1_add_listener)(
        rel,
        &ZWP_RELATIVE_POINTER_LISTENER,
        data,
    );
    window.relative_pointer = rel;

    let lock = (window.wayland.zwp_pointer_constraints_v1_lock_pointer)(
        window.pointer_constraints,
        window.surface,
        window.pointer_state.pointer,
        std::ptr::null_mut(), // null region = the whole surface
        defines::ZWP_POINTER_CONSTRAINTS_V1_LIFETIME_PERSISTENT,
    );
    if lock.is_null() {
        (window.wayland.zwp_relative_pointer_v1_destroy)(rel);
        window.relative_pointer = std::ptr::null_mut();
        return false;
    }
    (window.wayland.zwp_locked_pointer_v1_add_listener)(lock, &ZWP_LOCKED_POINTER_LISTENER, data);
    window.locked_pointer = lock;
    (window.wayland.wl_display_flush)(window.display);
    true
}

// Touchpad gestures (`zwp_pointer_gestures_v1`): pinch, swipe, and hold fed into `inject_native_gesture`
// (compositors synthesize these from touchpad finger geometry without reporting raw touch points).

/// Where the current pinch started, so `scale` can be turned into the
/// `DetectedPinch` distances the engine's gesture payload carries.
const PINCH_NOMINAL_DISTANCE: f32 = 100.0;

extern "C" fn gesture_pinch_begin(
    data: *mut c_void,
    _g: *mut zwp_pointer_gesture_pinch_v1,
    _serial: u32,
    _time: u32,
    _surface: *mut wl_surface,
    _fingers: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pinch_accumulated_rotation = 0.0;
    window.pinch_began = true;
}

extern "C" fn gesture_pinch_update(
    data: *mut c_void,
    _g: *mut zwp_pointer_gesture_pinch_v1,
    _time: u32,
    _dx: i32,
    _dy: i32,
    scale: i32,
    rotation: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let scale_f = (scale as f64 / 256.0) as f32;
    // `rotation` is a per-event delta in degrees and must be accumulated.
    let rotation_deg = (rotation as f64 / 256.0) as f32;
    window.pinch_accumulated_rotation += rotation_deg;

    let center = window
        .common
        .current_window_state()
        .mouse_state
        .cursor_position
        .get_position()
        .unwrap_or(azul_core::geom::LogicalPosition { x: 0.0, y: 0.0 });
    let Some(ref mut lw) = window.common.layout_window else {
        return;
    };

    // Pinch and rotation arrive in the same event; inject both.
    if (scale_f - 1.0).abs() > f32::EPSILON {
        // `scale` is the protocol's scale since the begin: cumulative, as
        // `DetectedPinch` is defined; the first update reported begins it.
        let began = core::mem::replace(&mut window.pinch_began, false);
        lw.gesture_drag_manager.inject_native_gesture(
            azul_layout::managers::gesture::NativeGestureEvent::Pinch(
                azul_layout::managers::gesture::DetectedPinch {
                    scale: scale_f,
                    center,
                    initial_distance: PINCH_NOMINAL_DISTANCE,
                    current_distance: PINCH_NOMINAL_DISTANCE * scale_f,
                    duration_ms: 0,
                    began,
                    ended: false,
                },
            ),
        );
    }
    if window.pinch_accumulated_rotation.abs() > f32::EPSILON {
        lw.gesture_drag_manager.inject_native_gesture(
            azul_layout::managers::gesture::NativeGestureEvent::Rotation(
                azul_layout::managers::gesture::DetectedRotation {
                    angle_radians: window.pinch_accumulated_rotation.to_radians(),
                    center,
                    duration_ms: 0,
                },
            ),
        );
    }
}

extern "C" fn gesture_pinch_end(
    data: *mut c_void,
    _g: *mut zwp_pointer_gesture_pinch_v1,
    _serial: u32,
    _time: u32,
    _cancelled: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.pinch_accumulated_rotation = 0.0;
}

extern "C" fn gesture_swipe_begin(
    data: *mut c_void,
    _g: *mut zwp_pointer_gesture_swipe_v1,
    _serial: u32,
    _time: u32,
    _surface: *mut wl_surface,
    _fingers: u32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.swipe_accumulated = (0.0, 0.0);
}

extern "C" fn gesture_swipe_update(
    data: *mut c_void,
    _g: *mut zwp_pointer_gesture_swipe_v1,
    _time: u32,
    dx: i32,
    dy: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    window.swipe_accumulated.0 += (dx as f64 / 256.0) as f32;
    window.swipe_accumulated.1 += (dy as f64 / 256.0) as f32;
}

extern "C" fn gesture_swipe_end(
    data: *mut c_void,
    _g: *mut zwp_pointer_gesture_swipe_v1,
    _serial: u32,
    _time: u32,
    cancelled: i32,
) {
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let (dx, dy) = window.swipe_accumulated;
    window.swipe_accumulated = (0.0, 0.0);
    // A cancelled gesture is not a swipe — the compositor took it over (a
    // workspace switch, an edge gesture) and the app must not act on it too.
    if cancelled != 0 {
        return;
    }
    // Swipe direction is resolved at `end` from accumulated net travel.
    const SWIPE_MIN_TRAVEL: f32 = 40.0;
    if dx.abs().max(dy.abs()) < SWIPE_MIN_TRAVEL {
        return;
    }
    use azul_layout::managers::gesture::GestureDirection;
    let dir = if dx.abs() > dy.abs() {
        if dx > 0.0 {
            GestureDirection::Right
        } else {
            GestureDirection::Left
        }
    } else if dy > 0.0 {
        GestureDirection::Down
    } else {
        GestureDirection::Up
    };
    if let Some(ref mut lw) = window.common.layout_window {
        lw.gesture_drag_manager.inject_native_gesture(
            azul_layout::managers::gesture::NativeGestureEvent::Swipe(dir),
        );
    }
}

extern "C" fn gesture_hold_begin(
    _data: *mut c_void,
    _g: *mut zwp_pointer_gesture_hold_v1,
    _serial: u32,
    _time: u32,
    _surface: *mut wl_surface,
    _fingers: u32,
) {
}

extern "C" fn gesture_hold_end(
    data: *mut c_void,
    _g: *mut zwp_pointer_gesture_hold_v1,
    _serial: u32,
    _time: u32,
    cancelled: i32,
) {
    // Uncancelled hold end maps to a long press (cancelled means it transitioned to swipe/pinch).
    if cancelled != 0 {
        return;
    }
    let window = unsafe { &mut *(data as *mut WaylandWindow) };
    let position = window
        .common
        .current_window_state()
        .mouse_state
        .cursor_position
        .get_position()
        .unwrap_or(azul_core::geom::LogicalPosition { x: 0.0, y: 0.0 });
    if let Some(ref mut lw) = window.common.layout_window {
        lw.gesture_drag_manager.inject_native_gesture(
            azul_layout::managers::gesture::NativeGestureEvent::LongPress(
                azul_layout::managers::gesture::DetectedLongPress {
                    position,
                    duration_ms: 0,
                    callback_invoked: false,
                    session_id: 0,
                },
            ),
        );
    }
}

pub(super) static ZWP_POINTER_GESTURE_PINCH_LISTENER: zwp_pointer_gesture_pinch_v1_listener =
    zwp_pointer_gesture_pinch_v1_listener {
        begin: gesture_pinch_begin,
        update: gesture_pinch_update,
        end: gesture_pinch_end,
    };

pub(super) static ZWP_POINTER_GESTURE_SWIPE_LISTENER: zwp_pointer_gesture_swipe_v1_listener =
    zwp_pointer_gesture_swipe_v1_listener {
        begin: gesture_swipe_begin,
        update: gesture_swipe_update,
        end: gesture_swipe_end,
    };

pub(super) static ZWP_POINTER_GESTURE_HOLD_LISTENER: zwp_pointer_gesture_hold_v1_listener =
    zwp_pointer_gesture_hold_v1_listener {
        begin: gesture_hold_begin,
        end: gesture_hold_end,
    };

/// Bind the three gesture objects once both the gestures global and the
/// pointer exist. Idempotent; called from the registry arm and from
/// `seat_capabilities_handler`, which can run in either order.
pub(super) unsafe fn try_init_pointer_gestures(window: &mut WaylandWindow, data: *mut c_void) {
    if window.pointer_gestures_initialized
        || window.pointer_gestures.is_null()
        || window.pointer_state.pointer.is_null()
    {
        return;
    }
    let g = window.pointer_gestures;
    let p = window.pointer_state.pointer;

    let pinch = (window.wayland.zwp_pointer_gestures_v1_get_pinch_gesture)(g, p);
    (window.wayland.zwp_pointer_gesture_pinch_v1_add_listener)(
        pinch,
        &ZWP_POINTER_GESTURE_PINCH_LISTENER,
        data,
    );
    window.track_listener(pinch);

    let swipe = (window.wayland.zwp_pointer_gestures_v1_get_swipe_gesture)(g, p);
    (window.wayland.zwp_pointer_gesture_swipe_v1_add_listener)(
        swipe,
        &ZWP_POINTER_GESTURE_SWIPE_LISTENER,
        data,
    );
    window.track_listener(swipe);

    // Hold is v3+. Asking an older compositor for it is a protocol error that
    // kills the connection, so the version has to gate the request.
    if window.pointer_gestures_version >= 3 {
        let hold = (window.wayland.zwp_pointer_gestures_v1_get_hold_gesture)(g, p);
        (window.wayland.zwp_pointer_gesture_hold_v1_add_listener)(
            hold,
            &ZWP_POINTER_GESTURE_HOLD_LISTENER,
            data,
        );
        window.track_listener(hold);
    }

    window.pointer_gestures_initialized = true;
}
