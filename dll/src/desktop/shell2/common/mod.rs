//! Platform-agnostic shell2 abstractions shared across desktop and mobile backends
//! (compositors, dynamic loading, event handling, layout, and window lifecycle).

pub mod compositor;
pub mod cpu_compositor;
/// When a shell re-reads the user's accessibility preferences on its own schedule.
pub mod preference_watch;
pub mod dlopen;
/// EGL for OpenGL ES, loaded at run time: the GPU path of the phone shells (Android), and the host test of it (Linux).
#[cfg(any(target_os = "android", target_os = "linux"))]
pub mod egl_gles;
/// The pure tables of the EGL binding: constants, extension caps, config requests, damage rectangles, swap errors.
pub mod egl_pure;
pub mod error;
pub mod gl_loader;
/// What an OpenGL ES context says about itself, read as a decision: version, software or emulated, WebRender's minimum.
pub mod gles_probe;
/// What the GL context and the pixels of a frame say where a black window must be told from one that draws: reads only.
#[cfg(any(target_os = "android", target_os = "linux"))]
pub mod gles_trace;
/// The GPU path of a window that draws with OpenGL ES over EGL: the executor of the lifecycle reducer (Android; and Linux for
/// its host test).
#[cfg(any(target_os = "android", target_os = "linux"))]
pub mod gles_gpu;
/// The lifecycle executor against real EGL and WebRender on a host with Mesa (test only).
#[cfg(all(test, target_os = "linux"))]
mod gles_gpu_host_test;
/// The GPU renderer on OpenGL ES against the CPU renderer, on a host with Mesa (test only).
#[cfg(all(test, target_os = "linux"))]
mod gles_host_test;
/// The shared WebRender bring-up of the phone shells' GPU paths and the steps of a GPU frame.
pub mod gpu_renderer;
/// The framebuffer a window is drawn into, kept while the image callbacks of a frame run.
pub(crate) mod window_target;
/// How often a window presents while it is drawn continuously and how long the draw takes, measured inside the
/// engine: the lines the phone QA reads for the frame times of a scroll.
pub mod frame_stats;
/// Pure state reducer for mobile GL context, surface, and renderer lifecycle.
pub mod gpu_lifecycle;
/// The mark that a start of the app leaves while a graphics driver is tried.
pub mod gpu_trial;
/// Which renderer a phone window gets: `AZ_BACKEND` and `hw_accel`, what the GPU bring-up said stage by
/// stage, the one decision, the failure plan of a test run (`AZ_GPU_FAIL`) and the one line the QA harness reads.
pub mod gpu_select;

// Unified cross-platform modules
pub mod accessibility;
/// What the app chose (its mode, its language) and configured, shared by every window of it.
pub mod app_shared;
pub mod capability_pump;
/// Keeping a window out of screen captures (`WindowFlags::exclude_from_capture`): the one decision every
/// shell makes about it, and the values the platforms take.
pub mod capture_exclusion;
pub mod clipboard;
/// What an app hears of a copy it asked for (`CallbackInfo::get_copy_answer`).
pub mod copy_answer;
/// `WindowCreateOptions::create_callback`: the one function a shell calls to fire it (a phone shell dropped it).
pub mod create_callback;
pub mod debug_server;
#[cfg(feature = "e2e-test")]
pub mod e2e_test;
pub mod event;
/// A finger that moves scrolls what is under it, on the systems that tell one finger at a time.
pub mod finger_pan;
/// The first finger on a touch screen is the mouse of its window: the press and the release of every platform's touch.
pub mod first_finger;
/// First-frame layout gate (skips redundant layout when the constructor already ran one).
pub mod first_frame;
/// Vsync-driven frame pump decision helper (macOS display link).
pub mod frame_pacer;
/// GPU-path synchronization decision (whether to wait for renderer threads after send).
pub mod frame_schedule;
/// The decisions of the iOS shell that need no UIKit (safe-area insets, the keyboard's cover, the
/// names of its Objective-C classes, the pieces of a log line), so a host can test them.
pub mod ios_display;
/// The engine's `DisplayFeatures` of an iOS display (the answer of `ios_display` in the shapes of the layout window), host-tested.
pub mod ios_display_features;
pub mod ios_logic;
/// iOS shim defining `SystemConfiguration` symbols marked unavailable on iOS for `iroh` deps.
pub mod ios_system_configuration;
pub mod layout;
/// Runtime atomic gate for `log_*!` macros and RAII trace spans (never feature-gated).
pub mod log_gate;
/// Top-level window owned by another window (stays above, minimizes, and closes with its owner).
pub mod owned_window;
/// Where a new window opens: on a screen that is there, no larger than its usable part.
pub mod opening;
/// Ending the process from a thread that is not the UI thread: the worker
/// asks, the run loop exits with everything else stopped.
pub mod process_exit;
pub mod seats;
/// The operating system asks the app to quit (a logout, a shutdown): every window's close
/// protocol runs.
pub mod session_end;
/// What the start of an app asks of the system and of subprocesses, as pure decisions (a command-line fallback only where
/// the native query did not answer; the per-step log of `App::create`).
pub mod style_discovery;
/// A closing window hands the app's background threads to a window that stays open.
pub mod thread_handover;
/// Which presses may start a text selection by dragging (a finger scrolls).
pub mod touch_selection;
/// What counts as a user gesture (a click, a tap, a key press): a permission that may ask the user goes out only after one.
pub mod user_gesture;
pub mod transient;
pub mod window_top;
/// `<webview>`: the backend trait every platform's native web view
/// implements, the headless one, and the pump that runs them.
pub mod webview;
/// The X11 backend on a non-Linux host (`x11-macos`): library names per host,
/// the macOS windowing request, and the "X11 drives this process" flag.
pub mod x11_host;
/// A window that fills the usable part of its screen and goes back to the frame it had (macOS sets both itself).
pub mod zoom;

// Re-exports for convenience
/// Re-exported from `azul_core::window` so shells and the headless runner share breakpoints.
pub use azul_core::window::CSS_BREAKPOINTS;
pub use compositor::{
    check_gpu_blacklist, AzBackend, Compositor, CompositorMode, GpuCheckResult, GpuInfo,
    RenderContext,
};
pub use cpu_compositor::CpuCompositor;
pub use dlopen::DynamicLibrary;
pub use error::{CompositorError, DlError, WindowError};
pub use event::{CommonWindowState, HitTestNode, PlatformWindow};
pub use layout::{generate_frame, regenerate_layout};
use azul_css::system::DarkLightMode;

/// Seed the initial opaque window background color from the resolved app/window theme mode.
///
/// Leaves explicit `background_color` values and non-`Opaque` (material/blur) windows untouched
/// so the renderer clears to transparent. Derives from [`event::initial_window_theme`] via
/// [`mode_background`] so [`CommonWindowState::move_mode_background`] can update seeded colors
/// on mode changes.
pub fn resolve_initial_background_color(
    options: &mut azul_layout::window_state::WindowCreateOptions,
    system_style: &azul_css::system::SystemStyle,
    app_mode: azul_core::window::OptionDarkLightMode,
) {
    use azul_core::window::WindowBackgroundMaterial;

    if options.window_state.background_color.is_some() {
        return;
    }
    if !matches!(
        options.window_state.flags.background_material,
        WindowBackgroundMaterial::Opaque
    ) {
        return;
    }
    let mode = event::initial_window_theme(app_mode, options.mode, system_style.mode);
    options.window_state.background_color =
        azul_css::props::basic::OptionColorU::Some(mode_background(
            mode,
            system_style,
            options.background_color_light,
            options.background_color_dark,
        ));
}

pub use azul_layout::window_background::{mode_background, window_clear_color};

/// Return `window_id` if free, or the first unused `<window_id>-2`, `-3`, ... according to `taken`.
/// Prevents debug-server ID collisions across popups (`azul-transient`) and menus (`azul-menu`).
#[must_use]
pub fn free_window_id(window_id: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(window_id) {
        return window_id.to_string();
    }
    (2usize..)
        .map(|n| format!("{window_id}-{n}"))
        .find(|id| !taken(id))
        .unwrap_or_else(|| window_id.to_string())
}

#[cfg(test)]
mod window_id_tests {
    use super::free_window_id;

    /// Verifies unique `-2`, `-3`, ... suffix allocation when a window ID is already taken.
    #[test]
    fn a_window_under_a_taken_id_takes_the_first_free_number() {
        let open = ["azul-window", "azul-transient", "azul-transient-2"];
        let taken = |id: &str| open.contains(&id);
        assert_eq!(free_window_id("azul-transient", taken), "azul-transient-3");
        assert_eq!(free_window_id("azul-menu", taken), "azul-menu");
        assert_eq!(
            free_window_id("azul-window", |id| id == "azul-window"),
            "azul-window-2"
        );
    }
}
