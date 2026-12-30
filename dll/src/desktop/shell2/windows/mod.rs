//! Win32 windowing backend integrating `LayoutWindow` with WebRender (WGL) and CPU rendering.
//!
//! Win32, GDI, DWM, IMM32, and OpenGL/WGL entry points are dynamically loaded via `dlopen` to
//! support cross-compilation.
//!
//! Key Win32/WGL constraints:
//! - WGL lacks a buffer-age query, so GPU frames present without partial damage.
//! - Modal OS loops (`TrackPopupMenu`, `WM_ENTERSIZEMOVE`) re-enter `window_proc` or stall the
//!   outer loop; native menus are parked before tracking and resize/move runs via a timer pump.
//! - Win32 sizing APIs operate on physical outer-frame coordinates, while layout uses logical
//!   client-area dimensions.

use crate::desktop::shell2::common::gpu_trial::Verdict;
use crate::desktop::shell2::common::window_top::{WindowMenu, WindowMove};
use crate::desktop::shell2::common::debug_server::LogCategory;

/// `WM_SIZE` events seen; Win32 counterpart to Wayland `CONFIGURES_SEEN` for resize counting.
pub(super) static WM_SIZE_SEEN: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
use crate::{impl_platform_window_getters, log_debug, log_error, log_info, log_trace, log_warn};

pub mod accessibility;
pub mod clipboard;
pub mod direct_manipulation;
pub mod dlopen;
pub mod dnd;
mod dpi;
mod gl;
pub mod menu;
pub mod radial_controller;
pub mod registry;
#[cfg(feature = "cpurender")]
mod subpixel;
pub(crate) mod system_style;
mod tooltip;
mod wcreate;
/// `<webview>`: Microsoft Edge WebView2 through `WebView2Loader.dll`.
pub mod webview;
#[cfg(test)]
mod webview_test;
pub mod win_event;

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    ffi::c_void,
    ptr,
    rc::Rc,
    sync::Arc,
};

use azul_core::{
    dom::{DomId, NodeId},
    events::ProcessEventResult,
    geom::LogicalPosition,
    gl::OptionGlContextPtr,
    hit_test::{DocumentId, PipelineId},
    menu::CoreMenuCallback,
    refany::RefAny,
    resources::{DpiScaleFactor, IdNamespace, ImageCache, RendererResources},
    window::{
        Monitor, OptionMouseCursorType, RawWindowHandle, RendererType, WindowFrame, WindowsHandle,
    },
};
use azul_css::corety::OptionU32;
use azul_layout::{
    managers::hover::InputPointId,
    window::LayoutWindow,
    window_state::{FullWindowState, WindowCreateOptions},
    ScrollbarDragState,
};
use rust_fontconfig::FcFontCache;
use webrender::{RenderApi as WrRenderApi, Renderer as WrRenderer, Transaction as WrTransaction};

use self::{
    dlopen::{DynamicLibrary, HDC, HGLRC, HINSTANCE, HMENU, HWND},
    dpi::DpiFunctions,
    gl::GlFunctions,
};
use crate::desktop::{
    shell2::common::{
        event::{self, PlatformWindow, BUTTON_STATE_LEFT, BUTTON_STATE_NONE},
        first_finger::{self, TouchPhase},
        Compositor, WindowError,
    },
    wr_translate2::{
        create_program_cache, default_renderer_options, translate_document_id_wr,
        translate_id_namespace_wr, wr_translate_document_id, AsyncHitTester, Notifier,
    },
};

/// Rendering mode for the window (GPU via WebRender or CPU fallback)
enum RenderMode {
    /// GPU rendering via WebRender + OpenGL
    Gpu {
        gl_context: HGLRC,
        hdc: *mut std::ffi::c_void,
    },
    /// CPU software rendering via cpurender + StretchDIBits
    Cpu,
}

/// Posted by the WebRender notifier thread when a frame finishes building so `window_proc` presents it.
pub(crate) const WM_APP_FRAME_READY: u32 = 0x8000 + 0x0042; // WM_APP + 0x42
/// Present a parked native popup menu on a clean turn of the message loop.
///
/// `TrackPopupMenu` runs a modal loop that re-enters `window_proc` (such as for `WM_TIMER`),
/// which would alias `&mut Win32Window` if invoked directly from a handler.
pub(crate) const WM_APP_SHOW_PENDING_MENU: u32 = 0x8000 + 0x0043; // WM_APP + 0x43

/// Whose a native menu is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuOf {
    /// The page's: built for this one time, its choice comes as `WM_COMMAND`.
    Page,
    /// The window's (`GetSystemMenu`): Windows owns it, its choice is a `WM_SYSCOMMAND`.
    Window,
}

/// Native popup menu positioned in screen coordinates, queued until no `&mut Win32Window` is active.
pub(crate) struct PendingNativeMenu {
    hmenu: HMENU,
    of: MenuOf,
    /// Screen coordinates, already converted.
    x: i32,
    y: i32,
}

/// Persistent RGBA-mask DIB section used as the CPU renderer's direct render target.
///
/// Created and probe-verified in the present path; recreated on size change.
#[cfg(feature = "cpurender")]
struct NativeDib {
    mem_dc: dlopen::HDC,
    bitmap: *mut core::ffi::c_void,
    old_bitmap: *mut core::ffi::c_void,
    ptr: *mut u8,
    w: i32,
    h: i32,
    /// Whether a frame has been rendered into this DIB (it is the retained frame).
    has_frame: bool,
}

/// Disabled process-wide on the first RGBA-mask probe failure so GDI stacks that ignore
/// `BI_BITFIELDS` byte order use the legacy path without per-window retries.
#[cfg(feature = "cpurender")]
static NATIVE_DIB_SUPPORTED: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(true);

pub struct Win32Window {
    /// Win32 window handle
    pub hwnd: HWND,
    /// Owned popup of another Azul window (transient window or fallback menu); never made topmost.
    owned_popup: bool,
    /// The owner's registry id (its HWND), for re-placing a
    /// `RelativeToParentWindow` popup against the owner's live position.
    owner_id: u64,
    /// Application instance handle
    pub hinstance: HINSTANCE,

    // Rendering infrastructure
    /// Rendering mode (GPU or CPU)
    render_mode: RenderMode,
    /// OpenGL function loader (kept for WebRender even in CPU mode for fallback)
    pub gl_functions: GlFunctions,
    /// Signal from WebRender that a new frame is ready
    pub new_frame_ready: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    /// Shared CPU rendering backend owning the retained pixmap, compositor, glyph cache,
    /// display-list damage diff, and scroll-shift machinery.
    #[cfg(feature = "cpurender")]
    cpu_backend: crate::desktop::shell2::headless::CpuBackend,
    /// Monitor the LCD stripe order was last read for.
    #[cfg(feature = "cpurender")]
    panel_monitor: isize,
    /// Cached BGRA conversion buffer reused across CPU frames
    #[cfg(feature = "cpurender")]
    bgra_buffer: Vec<u8>,
    /// Persistent RGBA-mask DIB section for direct CPU rendering, recreated on size change.
    /// Final GDI objects are reclaimed by the OS at process exit.
    #[cfg(feature = "cpurender")]
    native_dib: Option<NativeDib>,
    /// Damage rects for incremental rendering (CPU and GPU)
    /// When non-empty, only these regions need redrawing
    gpu_damage_rects: Vec<azul_core::geom::LogicalRect>,

    /// Common window state (layout, resources, WebRender, etc.)
    pub common: event::CommonWindowState,

    // Win32 libraries
    /// Dynamically loaded Win32 libraries
    pub win32: dlopen::Win32Libraries,

    // Window state
    /// Window is open flag
    pub is_open: bool,
    /// `close` posted a WM_CLOSE that has not run yet: the raised
    /// `close_requested` is still waiting for its protocol there, not one a
    /// pass confirmed (see [`Win32Window::finish_confirmed_close`]).
    wm_close_posted: bool,
    /// Whether the first frame has been shown (for deferred window visibility)
    pub first_frame_shown: bool,
    /// Set when a redraw is explicitly requested so the GPU skip heuristic never skips it;
    /// cleared once the GPU render proceeds.
    pub needs_gpu_present: bool,

    // Menu and UI state
    /// Surface Dial controller kept alive for the window lifetime (`None` when unsupported);
    /// dropping it unregisters the app from the Dial menu.
    pub radial_controller: Option<radial_controller::RadialControllerOwner>,
    /// `hDevice` of the last raw mouse input received, used for `MouseState::pointer_device_id`.
    /// Raw input precedes the legacy `WM_MOUSEMOVE` message it corresponds to, naming the
    /// physical mouse driving the primary cursor.
    last_raw_mouse_device: u64,
    /// DirectManipulation viewport for precision-touchpad pinch/pan (`None` when unavailable,
    /// in which case Ctrl+wheel synthesis handles touchpad zoom).
    pub direct_manipulation: Option<direct_manipulation::DirectManipulationOwner>,
    /// Menu bar (if any)
    pub menu_bar: Option<menu::WindowsMenuBar>,
    /// Context menu callbacks (active when context menu is open)
    pub context_menu: Option<BTreeMap<u16, CoreMenuCallback>>,
    /// A native popup menu parked by a handler, presented from
    /// [`WM_APP_SHOW_PENDING_MENU`] once no `&mut` to this window is live.
    pending_native_menu: Option<PendingNativeMenu>,

    // Timers and threads
    /// Active timers (TimerId -> Win32 timer handle)
    pub timers: HashMap<usize, usize>,
    /// Thread timer (for polling thread messages)
    pub thread_timer_running: Option<usize>,

    // Input state
    /// Contact separation (px) at the start of the current `WM_GESTURE` zoom, used as the
    /// baseline because `GID_ZOOM` reports an absolute distance rather than a ratio.
    pub gesture_zoom_baseline: f32,
    /// A WM_GESTURE zoom began and has not reported a scale yet: its first
    /// scale carries `DetectedPinch::began`.
    pub gesture_zoom_began: bool,
    pub high_surrogate: Option<u16>,
    /// IME composition string (for preview during typing)
    pub ime_composition: Option<String>,
    /// Whether the window's IME context is currently associated (Windows defaults to true);
    /// diffed against editable focus in `sync_ime_enabled_state`.
    pub ime_enabled: bool,
    /// Saved `HIMC` returned by `ImmAssociateContext(hwnd, NULL)` when disabling the IME;
    /// restored on re-enable and null while enabled.
    pub ime_saved_himc: dlopen::HIMC,
    /// Last focus/editing-node/caret identity synced to the OS IME so `sync_ime_state` only
    /// recomputes composition/candidate windows when it changes.
    ime_sync_key: event::ImeSyncKey,

    // System functions
    /// DPI functions
    pub dpi: DpiFunctions,

    // Shared resources
    /// Async font registry for background font scanning
    pub font_registry: Option<Arc<rust_fontconfig::registry::FcFontRegistry>>,
    /// Dynamic selector context for evaluating conditional CSS properties
    /// (viewport size, OS, theme, etc.) - updated on resize and theme change
    pub dynamic_selector_context: azul_css::dynamic_selector::DynamicSelectorContext,
    /// Icon provider for resolving icon names to renderable content
    pub icon_provider: azul_core::icon::SharedIconProvider,
    /// Config snapshot retained so modal size/move pumps can create pending windows without
    /// access to the outer event loop locals.
    pub app_config: azul_core::resources::AppConfig,

    // Multi-window support
    /// Pending window creation requests (for popup menus, dialogs, etc.)
    /// Processed in Phase 3 of the event loop
    pub pending_window_creates: Vec<WindowCreateOptions>,

    // Tooltip
    /// Tooltip window (for programmatic tooltip display)
    pub tooltip: Option<tooltip::TooltipWindow>,

    /// The window's `<webview>`s (`webview::WebView2Views`), made at the
    /// first one: an app without a web view never loads WebView2.
    webviews: Option<webview::WebView2Views>,

    // Accessibility
    /// Windows accessibility adapter
    #[cfg(feature = "a11y")]
    pub accessibility_adapter: accessibility::WindowsAccessibilityAdapter,
}

impl Win32Window {
    /// Create a new Win32 window with given options
    pub fn new(
        mut options: WindowCreateOptions,
        config: azul_core::resources::AppConfig,
        fc_cache: Arc<FcFontCache>,
        font_registry: Option<Arc<rust_fontconfig::registry::FcFontRegistry>>,
        app_data: Arc<std::cell::RefCell<RefAny>>,
        undo_manager: event::SharedUndoManager,
        // What the app chose and configured (its mode, its language, ...), shared by every
        // window of it.
        app_shared: Arc<crate::desktop::shell2::common::app_shared::AppShared>,
        // THE app-level font manager, so every window shares one set of font
        // pools; see `layout_window_sharing_fonts`.
        app_font_manager: Option<
            Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
        >,
    ) -> Result<Self, WindowError> {
        // If background_color is None and no material effect, use system window background
        // Note: When a material is set, the renderer will use transparent clear color automatically
        crate::desktop::shell2::common::resolve_initial_background_color(
            &mut options,
            &config.system_style,
            app_shared.mode(),
        );

        let total_start = std::time::Instant::now();
        let mut step_start = std::time::Instant::now();

        // The marks of the app's start (`AZ_STARTUP=1`): a handle of its own, the window moves out of here.
        let startup = app_shared.startup_handle();
        startup.mark("win:new_begin");

        macro_rules! timing_log {
            ($step:expr, $mark:expr) => {{
                let elapsed = step_start.elapsed();
                log_debug!(LogCategory::Window, "[Win32] {} took {:?}", $step, elapsed);
                step_start = std::time::Instant::now();
                startup.mark($mark);
            }};
        }

        log_trace!(LogCategory::Window, "[Win32] Win32Window::new() called");
        // Load Win32 libraries
        let win32 = dlopen::Win32Libraries::load().map_err(|e| {
            log_error!(
                LogCategory::Platform,
                "[Win32] Failed to load Win32 libraries: {}",
                e
            );
            WindowError::PlatformError(format!("Failed to load Win32 libraries: {}", e))
        })?;
        timing_log!("Load Win32 libraries", "win:libs_loaded");

        // Get HINSTANCE from GetModuleHandleW(NULL)
        log_trace!(LogCategory::Window, "[Win32] getting HINSTANCE");
        let hinstance = if let Some(ref k32) = win32.kernel32 {
            unsafe { (k32.GetModuleHandleW)(ptr::null()) }
        } else {
            log_error!(LogCategory::Platform, "[Win32] kernel32.dll not available");
            return Err(WindowError::PlatformError(
                "kernel32.dll not available".into(),
            ));
        };
        timing_log!("Get HINSTANCE", "win:hinstance");

        if hinstance.is_null() {
            log_error!(LogCategory::Platform, "[Win32] Failed to get HINSTANCE");
            return Err(WindowError::PlatformError("Failed to get HINSTANCE".into()));
        }

        // Initialize DPI awareness
        let dpi_functions = DpiFunctions::init();
        dpi_functions.become_dpi_aware();
        timing_log!("DPI awareness init", "win:dpi_aware");

        // Register window class with our window procedure
        wcreate::register_window_class(hinstance, Some(window_proc), &win32)?;
        timing_log!("Register window class", "win:class_registered");

        // Parent-owned popups and dialogs use the parent HWND as owner so they z-order above
        // and minimize with it, avoiding `HWND_TOPMOST` over unrelated applications.
        let owner_hwnd: Option<HWND> = if (options.owned
            || matches!(
                options.window_state.flags.window_type,
                azul_core::window::WindowType::Menu | azul_core::window::WindowType::Dialog
            ))
            && options.parent_window_id != 0
        {
            registry::get_window(options.parent_window_id as usize as HWND)
                .map(|_| options.parent_window_id as usize as HWND)
        } else {
            None
        };

        #[allow(clippy::cast_possible_truncation)] // a scale such as 1.25
        crate::desktop::shell2::common::opening::fit_new_window(&mut options, crate::desktop::display::get_monitors().as_ref(), |monitor| monitor.scale_factor as f32);

        // Create HWND (invisible initially to avoid black flash)
        let hwnd = wcreate::create_hwnd(
            hinstance,
            &options,
            owner_hwnd,
            ptr::null_mut(), // User data will be set later
            &win32,
        )?;
        timing_log!("Create HWND", "win:hwnd_created");

        // Get DPI for window
        let dpi = unsafe { dpi_functions.hwnd_dpi(hwnd as _) };
        let dpi_factor = dpi::dpi_to_scale_factor(dpi);
        timing_log!("Get window DPI", "win:dpi_read");

        // Update options with actual DPI
        let mut options = options;
        options.window_state.size.dpi = dpi;

        // `CreateWindowExW` interprets the initial size as physical outer-frame pixels. Now that
        // per-monitor DPI is known, resize so the client area matches the requested logical size
        // (`size_to_content` keeps its 1x1 placeholder until after the first layout).
        if !options.size_to_content {
            let want_w = libm::roundf(options.window_state.size.dimensions.width * dpi_factor)
                .max(1.0) as i32;
            let want_h = libm::roundf(options.window_state.size.dimensions.height * dpi_factor)
                .max(1.0) as i32;
            if let Err(e) = wcreate::set_client_size(hwnd, want_w, want_h, &win32) {
                log_warn!(
                    LogCategory::Window,
                    "[Win32] initial client-size correction failed: {:?}",
                    e
                );
            }
        }

        // Initialize OpenGL context + WebRender (if hardware rendering requested)
        let mut gl_functions = GlFunctions::initialize(&win32);

        // Resolve renderer via `AzBackend::resolve` (`AZ_BACKEND` > `hw_accel` > Auto); hardware
        // paths fall back to CPU below if the shader probe fails.
        let should_use_hardware = {
            use crate::desktop::shell2::common::compositor::AzBackend;
            let hw_accel = options
                .renderer
                .as_option()
                .map(|r| r.hw_accel)
                .or(Some(options.window_state.renderer_options.hw_accel));
            !matches!(
                AzBackend::resolve(app_shared.settings().shell.backend.as_deref(), hw_accel),
                AzBackend::Cpu | AzBackend::Headless
            ) && app_shared.may_try_the_gpu() == Verdict::TryTheGpu
        };

        // Get window size
        let (width, height) = wcreate::get_client_rect(hwnd, &win32)?;
        let physical_size = azul_core::geom::PhysicalSize::new(width, height);

        let new_frame_ready =
            std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));

        // Try GPU path: GL context + WebRender; fall back to CPU if anything fails
        let (
            render_mode,
            renderer,
            render_api,
            hit_tester,
            document_id,
            id_namespace,
            gl_context_ptr,
        ) = if should_use_hardware {
            let gpu_result: Result<_, WindowError> = (|| {
                let vsync = options.window_state.renderer_options.vsync;
                let hglrc = wcreate::create_gl_context(hwnd, hinstance, &win32, vsync)?;
                let hdc = unsafe { (win32.user32.GetDC)(hwnd) };
                if hdc.is_null() {
                    return Err(WindowError::PlatformError("Failed to get HDC".into()));
                }
                if let Some(wgl) = win32.opengl32 {
                    unsafe { (wgl.wglMakeCurrent)(hdc, hglrc) };
                }
                gl_functions.load();
                let gl_ctx_inner = azul_core::gl::GlContextPtr::new(
                    RendererType::Hardware,
                    gl_functions.functions.clone(),
                );
                // Verify SVG/brush shaders compile on this driver; otherwise fail back to CPU
                // before creating a WebRender instance.
                if !gl_ctx_inner.is_gl_usable() {
                    return Err(WindowError::PlatformError(
                        "GL context unusable (azul shaders failed to compile at any GLSL version)"
                            .into(),
                    ));
                }
                let gl_context_ptr = OptionGlContextPtr::Some(gl_ctx_inner);

                // Wake the Win32 message loop from WebRender's backend thread via thread-safe
                // `PostMessageW` so `WaitMessage` returns and presents the final frame.
                let post_message = win32.user32.PostMessageW;
                let hwnd_for_notifier = hwnd as usize;
                let (mut renderer, sender) = webrender::create_webrender_instance(
                    gl_functions.functions.clone(),
                    Box::new(Notifier {
                        new_frame_ready: new_frame_ready.clone(),
                        wake: Some(std::sync::Arc::new(move || unsafe {
                            (post_message)(hwnd_for_notifier as HWND, WM_APP_FRAME_READY, 0, 0);
                        })),
                    }),
                    // WGL has no buffer-age query — no partial present.
                    default_renderer_options(
                        &options,
                        create_program_cache(&gl_functions.functions),
                        None,
                    ),
                    None,
                )
                .map_err(|e| WindowError::PlatformError(format!("WebRender error: {:?}", e)))?;

                renderer.set_external_image_handler(Box::new(
                    crate::desktop::wr_translate2::Compositor::default(),
                ));

                let render_api = sender.create_api();
                let framebuffer_size =
                    webrender::api::units::DeviceIntSize::new(width as i32, height as i32);
                let wr_doc_id = render_api.add_document(framebuffer_size);
                let document_id = translate_document_id_wr(wr_doc_id);
                let id_namespace = translate_id_namespace_wr(render_api.get_namespace_id());
                let hit_tester_request =
                    render_api.request_hit_tester(wr_translate_document_id(document_id));

                log_debug!(
                    LogCategory::Rendering,
                    "[Win32] GPU rendering initialized ({}x{})",
                    width,
                    height
                );

                Ok((
                    RenderMode::Gpu {
                        gl_context: hglrc,
                        hdc,
                    },
                    Some(renderer),
                    Some(render_api),
                    Some(AsyncHitTester::Requested(hit_tester_request)),
                    Some(document_id),
                    Some(id_namespace),
                    gl_context_ptr,
                ))
            })();

            match gpu_result {
                Ok(tuple) => tuple,
                Err(e) => {
                    log_warn!(
                        LogCategory::Rendering,
                        "[Win32] GPU init failed: {:?}, falling back to CPU rendering",
                        e
                    );
                    (
                        RenderMode::Cpu,
                        None,
                        None,
                        None,
                        None,
                        None,
                        OptionGlContextPtr::None,
                    )
                }
            }
        } else {
            log_info!(
                LogCategory::Rendering,
                "[Win32] Hardware acceleration disabled, using CPU rendering"
            );
            (
                RenderMode::Cpu,
                None,
                None,
                None,
                None,
                None,
                OptionGlContextPtr::None,
            )
        };
        timing_log!("Create rendering context", "win:render_context_ready");
        startup.mark_with("render_backend", || {
            format!(
                "backend={} requested={} device=win32",
                if matches!(render_mode, RenderMode::Gpu { .. }) { "gpu" } else { "cpu" },
                if should_use_hardware { "auto" } else { "cpu" }
            )
        });

        // Update options size with actual window size
        options.window_state.size.dimensions = physical_size.to_logical(dpi_factor);

        // Determine renderer type
        let renderer_type = if matches!(render_mode, RenderMode::Gpu { .. }) {
            RendererType::Hardware
        } else {
            RendererType::Software
        };

        // Extract create_callback before cloning (will be invoked after window is ready)
        let create_callback = options.create_callback.clone();

        // Create initial window state
        let initial_window_state = options.window_state.clone();

        // Create LayoutWindow with initial UI callback
        // Shares the app-level manager's font pools rather than starting a
        // private universe; falls back to a fresh one when there is none.
        let mut layout_window =
            crate::desktop::shell2::common::layout::layout_window_sharing_fonts(
                app_font_manager.as_ref(),
                &fc_cache,
            )
            .map_err(|e| {
                WindowError::PlatformError(format!("Failed to create LayoutWindow: {:?}", e))
            })?;

        // Build FullWindowState from WindowState
        let current_window_state = FullWindowState {
            title: initial_window_state.title.clone(),
            size: initial_window_state.size.clone(),
            position: initial_window_state.position,
            flags: initial_window_state.flags,
            mode: initial_window_state.mode,
            debug_state: initial_window_state.debug_state,
            keyboard_state: Default::default(),
            mouse_state: Default::default(),
            touch_state: Default::default(),
            ime_position: initial_window_state.ime_position,
            platform_specific_options: initial_window_state.platform_specific_options.clone(),
            renderer_options: initial_window_state.renderer_options,
            background_color: initial_window_state.background_color,
            layout_callback: initial_window_state.layout_callback,
            monitor_id: OptionU32::None, // Monitor ID will be detected from platform
            window_id: initial_window_state.window_id.clone(),
            window_focused: true,
            active_route: azul_core::resources::OptionRouteMatch::None,
            pointer_seats: azul_core::window::PointerSeatVec::from_const_slice(&[]),
            keyboard_seats: azul_core::window::KeyboardSeatVec::from_const_slice(&[]),
        };

        // Set document_id and id_namespace for this window
        if let Some(doc_id) = document_id {
            layout_window.document_id = doc_id;
        }
        if let Some(ns_id) = id_namespace {
            layout_window.id_namespace = ns_id;
        }
        layout_window.current_window_state = current_window_state.clone();
        layout_window.renderer_type = Some(renderer_type);
        layout_window.routes = config.routes.clone();
        app_shared.seed_window(&mut layout_window, &config);
        layout_window.webviews.set_platform(webview::platform());

        // Initialize monitor cache once at window creation
        if let Ok(mut guard) = layout_window.monitors.lock() {
            *guard = crate::desktop::display::get_monitors();
        }
        timing_log!("Create LayoutWindow", "win:layout_window_built");

        // Set up menu bar if present
        // TODO: Menu bar needs to be extracted from window state
        let menu_bar = None;

        // `size_to_content` is applied after the first layout below.

        // Keep the window hidden until a11y is initialized; AccessKit's `SubclassingAdapter`
        // requires the window to be invisible during setup.
        let should_show_window = layout_window.current_window_state.flags.is_visible;
        let window_frame = layout_window.current_window_state.flags.frame;
        log_trace!(
            LogCategory::Window,
            "[Win32] deferring show_window until after a11y init (is_visible: {})",
            should_show_window
        );

        // Position on the requested monitor (or center on primary). `hash: 0` tells
        // `position_window_on_monitor` to match by index only.
        let target_monitor_id = azul_core::window::MonitorId {
            index: current_window_state.monitor_id.into_option().unwrap_or(0) as usize,
            hash: 0,
        };
        position_window_on_monitor(
            hwnd,
            target_monitor_id,
            current_window_state.position,
            current_window_state.size,
            options.parent_window_id,
            &win32,
        );
        timing_log!("Position window", "win:positioned");

        // Register raw mouse input for relative motion while pointer-locked (`WM_MOUSEMOVE`
        // only yields clamped client coordinates). Omit `RIDEV_INPUTSINK` so raw motion is not
        // leaked while unfocused; failure is non-fatal and only logged.
        unsafe {
            let rid = dlopen::RAWINPUTDEVICE {
                usUsagePage: dlopen::HID_USAGE_PAGE_GENERIC,
                usUsage: dlopen::HID_USAGE_GENERIC_MOUSE,
                dwFlags: 0,
                hwndTarget: hwnd,
            };
            let ok = (win32.user32.RegisterRawInputDevices)(
                &rid,
                1,
                core::mem::size_of::<dlopen::RAWINPUTDEVICE>() as u32,
            );
            if ok == 0 {
                log_error!(
                    LogCategory::Window,
                    "[Win32] RegisterRawInputDevices failed; RawMouseMotion will not fire"
                );
            }

            // Register generic HID controllers (usage page 1: joystick 4, gamepad 5,
            // multi-axis 8) separately per usage so a rejected usage does not fail the rest.
            for usage in [0x04u16, 0x05, 0x08] {
                let rid = dlopen::RAWINPUTDEVICE {
                    usUsagePage: dlopen::HID_USAGE_PAGE_GENERIC,
                    usUsage: usage,
                    dwFlags: 0,
                    hwndTarget: hwnd,
                };
                let _ = (win32.user32.RegisterRawInputDevices)(
                    &rid,
                    1,
                    core::mem::size_of::<dlopen::RAWINPUTDEVICE>() as u32,
                );
            }
            // The device list is published on the App's HID channel.
            crate::desktop::extra::hid::windows::enumerate(
                &win32.user32,
                &undo_manager.services().hid,
            );
        }

        // File drag-and-drop uses OLE `RegisterDragDrop` via `register_drag_drop()` once the
        // window pointer is registered globally.

        // Get current window state
        let current_window_state = layout_window.current_window_state.clone();

        // Create dynamic selector context before building window
        let initial_viewport_width = current_window_state.size.dimensions.width;
        let initial_viewport_height = current_window_state.size.dimensions.height;
        let system_style = Arc::new(config.system_style.clone());
        let dynamic_selector_context = {
            let mut ctx = azul_css::dynamic_selector::DynamicSelectorContext::from_system_style(
                &system_style,
            );
            ctx.viewport_width = initial_viewport_width;
            ctx.viewport_height = initial_viewport_height;
            ctx.orientation = if initial_viewport_width > initial_viewport_height {
                azul_css::dynamic_selector::OrientationType::Landscape
            } else {
                azul_css::dynamic_selector::OrientationType::Portrait
            };
            ctx
        };

        // Build window structure
        let is_cpu_mode = matches!(render_mode, RenderMode::Cpu);
        let mut common = event::CommonWindowState::new(
            current_window_state,
            options.mode,
            options.background_color_light,
            options.background_color_dark,
            fc_cache,
            system_style,
            app_data,
            undo_manager,
            app_shared,
        );
        common.set_layout_window(layout_window);
        common.owner_window_id =
            crate::desktop::shell2::common::owned_window::owner_of(&options);
        common.gl_context_ptr = gl_context_ptr;
        common.renderer = renderer;
        common.render_api = render_api;
        common.hit_tester = hit_tester;
        // Allocate the CPU hit-tester unconditionally; `perform_hit_test` uses it in both CPU
        // and GPU modes.
        common.cpu_hit_tester = Some(azul_layout::headless::CpuHitTester::new());
        common.document_id = document_id;
        common.id_namespace = id_namespace;

        let mut result = Win32Window {
            hwnd,
            // Built after HWND creation below because `CreateViewport` and `CreateForWindow`
            // require a live window handle.
            direct_manipulation: None,
            radial_controller: None,
            last_raw_mouse_device: 0,
            owned_popup: owner_hwnd.is_some(),
            owner_id: owner_hwnd.map_or(0, |h| h as usize as u64),
            hinstance,
            render_mode,
            gl_functions,
            new_frame_ready,
            #[cfg(feature = "cpurender")]
            cpu_backend: crate::desktop::shell2::headless::CpuBackend::for_config(&config),
            #[cfg(feature = "cpurender")]
            panel_monitor: 0,
            #[cfg(feature = "cpurender")]
            bgra_buffer: Vec::new(),
            #[cfg(feature = "cpurender")]
            native_dib: None,
            gpu_damage_rects: Vec::new(),
            common,
            win32, // Store Win32 libraries for later use
            is_open: true,
            wm_close_posted: false,
            first_frame_shown: false, // Window will be shown after first SwapBuffers
            needs_gpu_present: false,
            menu_bar,
            context_menu: None,
            pending_native_menu: None,
            timers: HashMap::new(),
            thread_timer_running: None,
            high_surrogate: None,
            gesture_zoom_baseline: 0.0,
            gesture_zoom_began: false,
            ime_composition: None,
            ime_enabled: true,
            ime_saved_himc: std::ptr::null_mut(),
            ime_sync_key: event::ImeSyncKey::default(),
            dpi: dpi_functions,
            font_registry,
            dynamic_selector_context,
            icon_provider: azul_core::icon::SharedIconProvider::from_handle(
                config.icon_provider.clone(),
            ),
            app_config: config.clone(),
            pending_window_creates: Vec::new(),
            tooltip: None, // Created lazily when first needed
            webviews: None,
            #[cfg(feature = "a11y")]
            accessibility_adapter: accessibility::WindowsAccessibilityAdapter::new(),
        };
        timing_log!("Build Win32Window struct", "win:struct_built");

        // Initialize accessibility before showing the window (required by AccessKit's
        // `SubclassingAdapter`).
        #[cfg(feature = "a11y")]
        {
            if let Err(e) = result.accessibility_adapter.initialize(hwnd) {
                // Don't fail window creation if a11y fails, just log and continue
                log_warn!(
                    LogCategory::Platform,
                    "[Win32] a11y adapter init failed: {}, continuing without a11y",
                    e
                );
            }
        }
        timing_log!("Initialize accessibility adapter", "win:a11y_initialized");

        // The user's accessibility settings are read again once a second (the text size is the one
        // Windows does not broadcast).
        result.start_preference_poll();

        // Apply initial background material if not Opaque
        // This enables Mica/Acrylic effects on Windows 11
        {
            use azul_core::window::WindowBackgroundMaterial;
            // Precision-touchpad pinch/pan; requires a live HWND and client size. `None` is
            // normal when unavailable (Ctrl+wheel synthesis handles zoom fallback).
            {
                let dims = result.common.current_window_state().size.dimensions;
                result.direct_manipulation = direct_manipulation::DirectManipulationOwner::new(
                    hwnd as isize,
                    dims.width as i32,
                    dims.height as i32,
                );
            }

            // Surface Dial controller; requires a live HWND for `CreateForWindow`. `None` is
            // normal when no Dial is paired or supported.
            result.radial_controller = radial_controller::RadialControllerOwner::new(hwnd as isize);

            let initial_material = result
                .common
                .current_window_state()
                .flags
                .background_material;
            if !matches!(initial_material, WindowBackgroundMaterial::Opaque) {
                log_trace!(
                    LogCategory::Window,
                    "[Win32] Applying initial background material: {:?}",
                    initial_material
                );
                result.apply_background_material(initial_material);
            }
        }
        timing_log!("Apply initial background material", "win:material_applied");

        // Render the first frame before showing to avoid a white/black flash; `run.rs` shows
        // the window after `new_frame_ready` fires.
        {
            // Set window/taskbar icons before first show so the title bar and Alt+Tab never
            // flash the default icon, then capture the regen epoch before the first layout pass.
            unsafe {
                apply_window_icons(
                    &result.win32,
                    result.hwnd,
                    &options
                        .window_state
                        .platform_specific_options
                        .windows_options,
                );
            }
            // Before the first show, so a dark window never flashes a light caption.
            result.apply_titlebar_theme();
            #[cfg(feature = "cpurender")]
            result.sync_panel_subpixel_order(true);

            let regen_epoch_seen = result.common.regen_epoch();
            if let Err(e) = result.regenerate_layout() {
                log_error!(LogCategory::Layout, "First frame layout error: {:?}", e);
            }

            // Resize `size_to_content` windows from their 1x1 placeholder using the first layout's
            // root size before `render_and_present` shows the window.
            if options.size_to_content {
                if let Some(layout_window) = result.common.layout_window.as_ref() {
                    if let Some(root_size) = layout_window.size_of_the_page() {
                        // Scale logical `root_size` by DPI so `set_client_size` accounts for
                        // the physical outer frame without clipping content.
                        let w = libm::roundf(root_size.width * dpi_factor).max(1.0) as i32;
                        let h = libm::roundf(root_size.height * dpi_factor).max(1.0) as i32;
                        log_trace!(
                            LogCategory::Window,
                            "[Win32] size_to_content: resizing client area to {}x{}px",
                            w,
                            h
                        );
                        if let Err(e) = wcreate::set_client_size(result.hwnd, w, h, &result.win32) {
                            log_warn!(
                                LogCategory::Window,
                                "[Win32] size_to_content set_client_size failed: {:?}",
                                e
                            );
                        }
                        // Re-place borderless window-drawn menus using the measured layout size so
                        // tall menus flip above their anchor or clamp to the screen.
                        let ctx = result
                            .common
                            .current_window_state()
                            .layout_callback
                            .ctx
                            .clone();
                        if let Some(placed) =
                            crate::desktop::menu::place_measured_menu(&ctx, root_size)
                        {
                            let frame = placed.frame;
                            use dlopen::constants::{SWP_NOACTIVATE, SWP_NOZORDER};
                            #[allow(clippy::cast_possible_truncation)] // whole screen pixels
                            let (x, y, fw, fh) = (
                                frame.origin.x.round() as i32,
                                frame.origin.y.round() as i32,
                                frame.size.width.round() as i32,
                                frame.size.height.round() as i32,
                            );
                            unsafe {
                                (result.win32.user32.SetWindowPos)(
                                    result.hwnd,
                                    ptr::null_mut(),
                                    x,
                                    y,
                                    fw.max(1),
                                    fh.max(1),
                                    SWP_NOZORDER | SWP_NOACTIVATE,
                                );
                            }
                        }
                    }
                }
            }

            // The initial request is satisfied by the pass above — retire only
            // what that pass observed.
            result
                .common
                .clear_regeneration_unless_reraised(regen_epoch_seen);
            let _ = result.render_and_present(true);
        }
        timing_log!("Render first frame (async - not waiting for completion)", "win:first_frame_requested");

        // The window will be shown after the first frame renders via the
        // `first_frame_shown` gate inside render_and_present (CPU and GPU paths).
        timing_log!("Skip show window (will be shown after first frame render)", "win:show_deferred");

        // Invoke `create_callback` after the GL context is ready and before the first layout.
        if let Some(mut callback) = create_callback.into_option() {
            use azul_core::window::RawWindowHandle;

            let raw_handle = RawWindowHandle::Windows(azul_core::window::WindowsHandle {
                hwnd: hwnd as *mut _,
                hinstance: hinstance as *mut _,
            });

            // Get mutable references needed for invoke_single_callback
            let app_data = result.common.app_data.clone();
            let borrows = result.common.layout_borrows();
            let layout_window = borrows
                .layout_window
                .expect("LayoutWindow should exist at this point");
            // Get app_data for callback
            let mut app_data_ref = app_data.borrow_mut();

            let (changes, _update) = layout_window.invoke_single_callback(
                &mut callback,
                &mut *app_data_ref,
                &raw_handle,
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
                let r = result.apply_user_change(change);
                if r != azul_core::events::ProcessEventResult::DoNothing {
                    result
                        .common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                }
            }
        }

        // Register debug timer is now done from run() with explicit channel + component map
        timing_log!("Final setup (callback)", "win:create_callback_done");

        // Apply initial window state for fields not set during window creation
        result.apply_initial_window_state();

        log_debug!(
            LogCategory::Window,
            "[Win32] ===== TOTAL Win32Window::new() took {:?} =====",
            total_start.elapsed()
        );
        Ok(result)
    }

    /// Apply a batch of timer additions and removals in one call.
    pub fn start_stop_timers(
        &mut self,
        added: HashMap<usize, azul_layout::timer::Timer>,
        removed: std::collections::BTreeSet<usize>,
    ) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        for (id, timer) in added {
            PlatformWindow::start_timer(self, id, timer);
        }
        for id in removed {
            PlatformWindow::stop_timer(self, id);
        }
    }

    /// Win32 timer ID reserved for thread-polling (one tick per frame).
    const THREAD_POLL_TIMER_ID: usize = 0xFFFF;

    /// Frame interval in whole ms (at least 1) from `LayoutWindow::frame_interval_nanos`,
    /// capped by `RendererOptions::max_frame_rate`.
    fn frame_interval_ms(&self) -> u32 {
        u32::try_from(self.common.frame_interval().as_millis())
            .unwrap_or(16)
            .max(1)
    }

    /// Win32 timer ID reserved for the modal size/move pump (one tick per frame).
    ///
    /// Distinct from [`Self::THREAD_POLL_TIMER_ID`] because `SetTimer` replaces an active
    /// timer with the same ID, which would kill background-thread polling at `WM_EXITSIZEMOVE`.
    pub(crate) const MODAL_LOOP_TIMER_ID: usize = 0xFFFE;

    /// Win32 timer ID of the once-a-second read of the user's accessibility settings.
    ///
    /// Windows broadcasts some of them (`WM_SETTINGCHANGE` with the `SPI_*` action of a high
    /// contrast, a screen reader, the client-area animation) and none reliably of the rest (the
    /// "Text size" slider, the transparency switch, the pointer size, the colour filters): one
    /// poll covers every option the same way, and costs a dozen registry reads.
    pub(crate) const PREFERENCE_POLL_TIMER_ID: usize = 0xFFFD;

    /// How often the accessibility settings are read, in ms.
    const PREFERENCE_POLL_INTERVAL_MS: u32 = 1000;

    /// Start the once-a-second read of the accessibility settings (the window's own timer: it
    /// dies with the window).
    fn start_preference_poll(&self) {
        unsafe {
            (self.win32.user32.SetTimer)(
                self.hwnd,
                Self::PREFERENCE_POLL_TIMER_ID,
                Self::PREFERENCE_POLL_INTERVAL_MS,
                ptr::null(),
            );
        }
    }

    /// Read the accessibility settings and adopt what moved: the restyle (or the rebuild, where
    /// `layout()` read them), and the pass that tells the window's `SystemStyleChanged`
    /// listeners. Answers whether the window changed (the caller owes a repaint).
    fn poll_preferences(&mut self, hwnd: HWND) -> bool {
        use crate::desktop::shell2::common::event::PlatformWindow;
        let Some(reported) = system_style::read_preferences() else {
            return false;
        };
        // The language too: the person's list of display languages changes under a running app
        // (Settings > Time & language), and the system broadcasts it as `WM_SETTINGCHANGE` for the
        // regional format only. One adoption, one `SystemStyleChanged`.
        let language = system_style::reported_language(&self.common.languages_known());
        match self.adopt_reported_and_tell(reported, language) {
            Some(result) => {
                self.route_main_window_result(hwnd, result);
                true
            }
            None => false,
        }
    }

    /// Arm the modal-loop timer for `WM_ENTERSIZEMOVE` ... `WM_EXITSIZEMOVE`; see
    /// [`pump_modal_loop_work`].
    pub(crate) fn start_modal_loop_pump(&mut self) {
        let interval_ms = self.frame_interval_ms();
        unsafe {
            (self.win32.user32.SetTimer)(
                self.hwnd,
                Self::MODAL_LOOP_TIMER_ID,
                interval_ms,
                ptr::null(),
            );
        }
    }

    /// Disarm the modal-loop timer; `KillTimer` requires the same `nIDEvent` passed to
    /// `SetTimer` and is safe if never armed.
    pub(crate) fn stop_modal_loop_pump(&mut self) {
        unsafe {
            (self.win32.user32.KillTimer)(self.hwnd, Self::MODAL_LOOP_TIMER_ID);
        }
    }

    /// Start the thread-polling tick timer (delegates to the trait
    /// `start_thread_poll_timer` so external callers have a stable inherent API).
    pub fn start_thread_tick_timer(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        PlatformWindow::start_thread_poll_timer(self);
    }

    /// Stop the thread-polling tick timer.
    pub fn stop_thread_tick_timer(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        PlatformWindow::stop_thread_poll_timer(self);
    }

    /// Render and present a frame.
    ///
    /// If `layout_was_regenerated`, `regenerate_layout()` already sent the full WebRender
    /// transaction; otherwise sends a lightweight scroll, GPU-value, and image-callback update.
    pub fn render_and_present(&mut self, layout_was_regenerated: bool) -> Result<(), WindowError> {
        // CPU rendering path: skip WebRender, render directly via cpurender + StretchDIBits
        if let RenderMode::Cpu = &self.render_mode {
            // Tracks whether this frame blitted content so the first-frame `ShowWindow` below
            // avoids revealing an unpainted window.
            #[allow(unused_assignments)]
            let mut rendered = false;
            // Without `cpurender`, skip deferred rendering and show immediately.
            #[cfg(not(feature = "cpurender"))]
            {
                rendered = true;
            }
            #[cfg(feature = "cpurender")]
            {
                use azul_core::dom::DomId;

                // Synchronize window state to layout_window before rendering
                let window_state = self.common.current_window_state().clone();
                if let Some(ref mut layout_window) = self.common.layout_window {
                    layout_window.current_window_state = window_state;

                    // Advance easing-based scroll animations: one frame, on the engine's clock.
                    let _ = layout_window
                        .scroll_manager
                        .advance_easings(azul_core::task::Instant::now);
                }

                // Drain queued in-place VirtualView updates and rebuild the CPU hit-tester before
                // `render_frame` reads `layout_results`.
                self.common.drain_virtual_view_updates();

                // Shared per-frame content preparation (journal clock, image
                // callbacks through the content chokepoint, scrollbar cache).
                // The logic lives in LayoutWindow so no backend can skip a piece.
                if let Some(lw) = self.common.layout_window.as_mut() {
                    lw.prepare_frame_cpu();
                }
                // Like every pass, the content step may leave work: a
                // background whose callback draws its frame off the UI thread
                // is asked again on the frames the animation drivers bring.
                self.arm_animation_drivers_if_needed();

                let mut cpu_frame_rendered = false;
                if let Some(ref layout_window) = self.common.layout_window {
                    let dom_id = DomId { inner: 0 };
                    // render_frame looks up the layout result itself; we only need
                    // to know one exists before computing window dims.
                    if layout_window.layout_results.contains_key(&dom_id) {
                        let ws = &layout_window.current_window_state;
                        // THE factor of the window's frame (A10-17).
                        let dpi = layout_window.frame_scale();
                        // Derive logical dimensions from the rounded physical client-area pixel
                        // count so `ceil(logical * dpi)` inside the renderer matches `phys_w`/`phys_h`
                        // exactly instead of overshooting by 1 px (e.g. 1003 px at 175%).
                        let phys_w = azul_layout::window::present_geometry::surface_len_px(
                            ws.size.dimensions.width, dpi,
                        );
                        let phys_h = azul_layout::window::present_geometry::surface_len_px(
                            ws.size.dimensions.height, dpi,
                        );
                        let width = azul_layout::window::present_geometry::logical_len_for_px(
                            phys_w, dpi,
                        );
                        let height = azul_layout::window::present_geometry::logical_len_for_px(
                            phys_h, dpi,
                        );

                        if width > 0.0 && height > 0.0 {
                            // Persistent RGBA-mask DIB section used as the direct CPU render
                            // target, blitted synchronously via `BitBlt` (single-buffered, always
                            // holds frame N-1). A one-time red-pixel probe disables this path
                            // process-wide if GDI ignores `BI_BITFIELDS` masks.
                            let native_pw = (width * dpi).ceil() as i32;
                            let native_ph = (height * dpi).ceil() as i32;
                            if self.common.app.settings().shell.native_backbuffer
                                && NATIVE_DIB_SUPPORTED.load(core::sync::atomic::Ordering::Relaxed)
                                && native_pw > 0
                                && native_ph > 0
                            {
                                let needs_new = match self.native_dib {
                                    Some(ref d) => d.w != native_pw || d.h != native_ph,
                                    None => true,
                                };
                                if needs_new {
                                    if let Some(d) = self.native_dib.take() {
                                        unsafe {
                                            (self.win32.gdi32.SelectObject)(d.mem_dc, d.old_bitmap);
                                            (self.win32.gdi32.DeleteObject)(d.bitmap);
                                            (self.win32.gdi32.DeleteDC)(d.mem_dc);
                                        }
                                    }
                                    unsafe {
                                        let wnd_dc = (self.win32.user32.GetDC)(self.hwnd);
                                        if !wnd_dc.is_null() {
                                            let bmi = dlopen::BitmapInfoBitfields {
                                                header: dlopen::BitmapInfoHeader {
                                                    biSize: core::mem::size_of::<
                                                        dlopen::BitmapInfoHeader,
                                                    >(
                                                    )
                                                        as u32,
                                                    biWidth: native_pw,
                                                    // negative = top-down rows,
                                                    // matching the renderer.
                                                    biHeight: -native_ph,
                                                    biPlanes: 1,
                                                    biBitCount: 32,
                                                    biCompression: dlopen::BI_BITFIELDS,
                                                    biSizeImage: 0,
                                                    biXPelsPerMeter: 0,
                                                    biYPelsPerMeter: 0,
                                                    biClrUsed: 0,
                                                    biClrImportant: 0,
                                                },
                                                // R,G,B in the renderer's byte
                                                // order (alpha = remaining byte).
                                                masks: [0x0000_00FF, 0x0000_FF00, 0x00FF_0000],
                                            };
                                            let mut bits: *mut c_void = core::ptr::null_mut();
                                            let bitmap = (self.win32.gdi32.CreateDIBSection)(
                                                wnd_dc,
                                                &bmi as *const _ as *const dlopen::BitmapInfoHeader,
                                                dlopen::DIB_RGB_COLORS,
                                                &mut bits,
                                                core::ptr::null_mut(),
                                                0,
                                            );
                                            if !bitmap.is_null() && !bits.is_null() {
                                                let mem_dc =
                                                    (self.win32.gdi32.CreateCompatibleDC)(wnd_dc);
                                                if !mem_dc.is_null() {
                                                    let old = (self.win32.gdi32.SelectObject)(
                                                        mem_dc, bitmap,
                                                    );
                                                    // Probe: RGBA red at (0,0) must read back as
                                                    // `COLORREF` red (`0x000000FF`).
                                                    let p = bits as *mut u8;
                                                    *p.add(0) = 0xFF;
                                                    *p.add(1) = 0x00;
                                                    *p.add(2) = 0x00;
                                                    *p.add(3) = 0xFF;
                                                    let col =
                                                        (self.win32.gdi32.GetPixel)(mem_dc, 0, 0);
                                                    if col & 0x00FF_FFFF == 0x0000_00FF {
                                                        self.native_dib = Some(NativeDib {
                                                            mem_dc,
                                                            bitmap,
                                                            old_bitmap: old,
                                                            ptr: bits as *mut u8,
                                                            w: native_pw,
                                                            h: native_ph,
                                                            // New DIB has no rendered frame yet.
                                                            has_frame: false,
                                                        });
                                                    } else {
                                                        log_warn!(
                                                            LogCategory::Rendering,
                                                            "[native-bb] GDI ignores RGBA DIB \
                                                             masks (probe read {:#08x}) — legacy \
                                                             path for this process",
                                                            col
                                                        );
                                                        NATIVE_DIB_SUPPORTED.store(
                                                            false,
                                                            core::sync::atomic::Ordering::Relaxed,
                                                        );
                                                        (self.win32.gdi32.SelectObject)(
                                                            mem_dc, old,
                                                        );
                                                        (self.win32.gdi32.DeleteObject)(bitmap);
                                                        (self.win32.gdi32.DeleteDC)(mem_dc);
                                                    }
                                                } else {
                                                    (self.win32.gdi32.DeleteObject)(bitmap);
                                                }
                                            }
                                            (self.win32.user32.ReleaseDC)(self.hwnd, wnd_dc);
                                        }
                                    }
                                }
                                if let Some(ref d) = self.native_dib {
                                    // Newly allocated DIBs are zeroed (e.g. after window growth),
                                    // so `has_frame` stays false until a full frame is rendered.
                                    self.cpu_backend.native_target_holds_previous_frame =
                                        d.has_frame;
                                    self.cpu_backend.native_target = unsafe {
                                        azul_layout::cpurender::AzulPixmap::from_external(
                                            d.ptr, d.w as u32, d.h as u32,
                                        )
                                    };
                                }
                            }

                            // Render via shared `CpuBackend` (damage diff, scroll-shift, and
                            // offset-aware raster). Transparent material clears to alpha 0 for DWM
                            // composition.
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
                            // Dangle guard: render_frame's early returns must not
                            // leave a pointer into the DIB armed across frames.
                            self.cpu_backend.native_target = None;

                            // Present whenever the DIB holds a frame: an unchanged frame re-presents in full.
                            let dib_has_frame =
                                self.native_dib.as_ref().map_or(false, |d| d.has_frame);
                            let rendered_now = self.cpu_backend.rendered_native;
                            if rendered_now || dib_has_frame {
                                if let Some(ref d) = self.native_dib {
                                    let rects = if rendered_now {
                                        self.cpu_backend
                                            .last_present_damage
                                            .to_present_rects_physical(
                                                dpi, d.w as u32, d.h as u32, false,
                                            )
                                            .unwrap_or_else(|| vec![(0, 0, d.w as u32, d.h as u32)])
                                    } else {
                                        vec![(0, 0, d.w as u32, d.h as u32)]
                                    };
                                    unsafe {
                                        let hdc = (self.win32.user32.GetDC)(self.hwnd);
                                        if !hdc.is_null() {
                                            for (rx, ry, rw, rh) in rects {
                                                (self.win32.gdi32.BitBlt)(
                                                    hdc,
                                                    rx as i32,
                                                    ry as i32,
                                                    rw as i32,
                                                    rh as i32,
                                                    d.mem_dc,
                                                    rx as i32,
                                                    ry as i32,
                                                    dlopen::SRCCOPY,
                                                );
                                            }
                                            (self.win32.user32.ReleaseDC)(self.hwnd, hdc);
                                        }
                                    }
                                }
                                if rendered_now {
                                    if let Some(d) = self.native_dib.as_mut() {
                                        d.has_frame = true;
                                    }
                                }
                                rendered = true;
                            } else
                            // Swizzle and upload each damage rect as its own top-down DIB via
                            // `StretchDIBits` (avoiding top-down sub-rect `ySrc` quirks). Empty
                            // damage falls back to a full-window rect to repaint uncovered areas.
                            if let Some(ref pixmap) = self.cpu_backend.last_frame {
                                let pw = pixmap.width() as i32;
                                let ph = pixmap.height() as i32;
                                let data = pixmap.data();

                                let rects = self
                                    .cpu_backend
                                    .last_present_damage
                                    .to_present_rects_physical(
                                        dpi,
                                        pixmap.width(),
                                        pixmap.height(),
                                        false,
                                    )
                                    .unwrap_or_else(|| {
                                        vec![(0, 0, pixmap.width(), pixmap.height())]
                                    });

                                unsafe {
                                    let hdc = (self.win32.user32.GetDC)(self.hwnd);
                                    if !hdc.is_null() {
                                        let src_stride = (pw as usize) * 4;
                                        for (rx, ry, rw, rh) in rects {
                                            // Pack + swizzle ONLY this rect's rows
                                            // (RGBA → BGRA) into the reused buffer.
                                            let rect_bytes = (rw as usize) * (rh as usize) * 4;
                                            self.bgra_buffer.resize(rect_bytes, 0);
                                            for row in 0..rh as usize {
                                                let so = (ry as usize + row) * src_stride
                                                    + (rx as usize) * 4;
                                                let doff = row * (rw as usize) * 4;
                                                let n = (rw as usize) * 4;
                                                for (s, d) in data[so..so + n].chunks_exact(4).zip(
                                                    self.bgra_buffer[doff..doff + n]
                                                        .chunks_exact_mut(4),
                                                ) {
                                                    d[0] = s[2]; // B
                                                    d[1] = s[1]; // G
                                                    d[2] = s[0]; // R
                                                    d[3] = s[3]; // A
                                                }
                                            }

                                            let bmi = dlopen::BitmapInfoHeader {
                                                biSize: core::mem::size_of::<dlopen::BitmapInfoHeader>(
                                                )
                                                    as u32,
                                                biWidth: rw as i32,
                                                biHeight: -(rh as i32), // negative = top-down
                                                biPlanes: 1,
                                                biBitCount: 32,
                                                biCompression: 0, // BI_RGB
                                                biSizeImage: 0,
                                                biXPelsPerMeter: 0,
                                                biYPelsPerMeter: 0,
                                                biClrUsed: 0,
                                                biClrImportant: 0,
                                            };

                                            (self.win32.gdi32.StretchDIBits)(
                                                hdc,
                                                rx as i32,
                                                ry as i32,
                                                rw as i32,
                                                rh as i32, // dest rect
                                                0,
                                                0,
                                                rw as i32,
                                                rh as i32, // src rect (packed DIB)
                                                self.bgra_buffer.as_ptr() as *const c_void,
                                                &bmi,
                                                dlopen::DIB_RGB_COLORS,
                                                dlopen::SRCCOPY,
                                            );
                                        }
                                        (self.win32.user32.ReleaseDC)(self.hwnd, hdc);
                                    }
                                }
                                rendered = true;
                            }
                            // A transparent window's input + visual shape
                            // follows the frame's alpha (SetWindowRgn).
                            if let Some(rects) = self.cpu_backend.take_changed_shape() {
                                self.apply_window_shape(&rects);
                            }
                            // (previous-display-list tracking now lives inside
                            // CpuBackend::render_frame.)
                        }
                    }
                }
                // The frame goes on the window's frame report (the frames since the last counter reset and the
                // damage): the e2e counters read it, not the backend (`CpuBackend::record_last_frame_on`).
                if cpu_frame_rendered {
                    if let Some(lw) = self.common.layout_window.as_mut() {
                        self.cpu_backend.record_last_frame_on(lw);
                    }
                }

                if !rendered {
                    // Fallback: fill window with white if CPU rendering not yet available
                    log_trace!(
                        LogCategory::Rendering,
                        "[Win32 CPU] layout not ready, skipping render"
                    );
                }
            }

            self.common.display_list_initialized = true;

            // Defer `ShowWindow` until the first frame actually renders content so the window
            // never flashes blank; invisible windows still set `first_frame_shown`.
            if !self.first_frame_shown {
                if self.common.current_window_state().flags.is_visible && !rendered {
                    log_trace!(
                        LogCategory::Rendering,
                        "[Win32 CPU] first frame not rendered yet — deferring ShowWindow"
                    );
                    self.request_redraw();
                } else {
                    if self.common.current_window_state().flags.is_visible {
                        let show_cmd = self.show_command();
                        unsafe {
                            (self.win32.user32.ShowWindow)(self.hwnd, show_cmd);
                            (self.win32.user32.UpdateWindow)(self.hwnd);
                        }
                    }
                    self.first_frame_shown = true;
                }
            }

            // Scrollbar fade animation
            let needs_fade_frame = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| lw.gpu_state_manager.frames_owed())
                .unwrap_or(false);
            if needs_fade_frame {
                self.request_redraw();
            }

            // `<webview>`s where this frame put them (after its layout and
            // its scroll): placements and queued ops to WebView2.
            if crate::desktop::shell2::common::webview::sync(self) {
                self.request_redraw();
            }

            // The startup timeline (`AZ_STARTUP=1`): the first frame is on its way to the screen.
            self.common.app.startup().mark_first_present(|| String::from("windows"));
            self.common.app.gpu_did_not_end_the_app();

            // CI testing
            if self.common.app.settings().shell.exit_after_first_frame {
                std::process::exit(0);
            }

            return Ok(());
        }

        // GPU rendering path (WebRender)
        let RenderMode::Gpu {
            gl_context,
            hdc: stored_hdc,
        } = &self.render_mode
        else {
            return Err(WindowError::PlatformError("Invalid render mode".into()));
        };
        let hglrc = *gl_context;
        let stored_hdc = *stored_hdc;

        let renderer = self
            .common
            .renderer
            .as_mut()
            .ok_or_else(|| WindowError::PlatformError("No renderer available".into()))?;

        unsafe {
            let hdc = if !stored_hdc.is_null() {
                stored_hdc
            } else {
                let new_hdc = (self.win32.user32.GetDC)(self.hwnd);
                if new_hdc.is_null() {
                    return Err(WindowError::PlatformError("Failed to get HDC".into()));
                }
                new_hdc
            };

            // Make OpenGL context current
            if let Some(wgl) = self.win32.opengl32 {
                (wgl.wglMakeCurrent)(hdc, hglrc);
            }

            if !layout_was_regenerated {
                // Early-return optimization
                if self.common.display_list_initialized {
                    let scroll_active = self
                        .common
                        .layout_window
                        .as_ref()
                        .map(|lw| {
                            lw.scroll_manager.has_active_animations() || lw.needs_animation_frame()
                        })
                        .unwrap_or(false);
                    let scrollbar_fade = self
                        .common
                        .layout_window
                        .as_ref()
                        .map(|lw| lw.gpu_state_manager.frames_owed())
                        .unwrap_or(false);
                    let virtual_view_pending = self
                        .common
                        .layout_window
                        .as_ref()
                        .map(|lw| !lw.pending_virtual_view_updates.is_empty())
                        .unwrap_or(false);
                    // Never skip explicitly invalidated redraws (e.g. drag GPU transforms, GPU
                    // values, or display-list rebuilds).
                    let want_redraw = self.needs_gpu_present || self.common.display_list_dirty;
                    if !want_redraw && !scroll_active && !scrollbar_fade && !virtual_view_pending {
                        log_trace!(
                            LogCategory::Rendering,
                            "[Win32] No visual changes — skipping GPU render"
                        );
                        if stored_hdc.is_null() {
                            (self.win32.user32.ReleaseDC)(self.hwnd, hdc);
                        }
                        return Ok(());
                    }
                }
                // A present is happening — the explicit request is satisfied.
                self.needs_gpu_present = false;

                if let (Some(layout_window), Some(render_api)) = (
                    self.common.layout_window.as_mut(),
                    self.common.render_api.as_mut(),
                ) {
                    // Advance easing-based scroll animations: one frame, on the engine's clock.
                    let _ = layout_window
                        .scroll_manager
                        .advance_easings(azul_core::task::Instant::now);

                    let has_virtual_view_updates =
                        !layout_window.pending_virtual_view_updates.is_empty();
                    // Consume `display_list_dirty` so internal display-list rebuilds without a
                    // relayout (caret blink, selection, undo/redo, image updates) take the full
                    // scene-builder path instead of `submit_lightweight_frame`.
                    let display_list_dirty = self.common.display_list_dirty;
                    self.common.display_list_dirty = false;
                    if has_virtual_view_updates || display_list_dirty {
                        if let Some(document_id) = self.common.document_id {
                            crate::desktop::shell2::common::layout::generate_frame(
                                layout_window,
                                render_api,
                                document_id,
                                &self.common.gl_context_ptr,
                            );
                            render_api.flush_scene_builder();
                        }
                    } else if let Some(document_id) = self.common.document_id {
                        // No-op if the lightweight frame has no changes (see `submit_lightweight_frame`).
                        let _sent =
                            crate::desktop::shell2::common::layout::submit_lightweight_frame(
                                layout_window,
                                render_api,
                                document_id,
                                &self.common.gl_context_ptr,
                                true,
                                "Win32",
                            );
                    }
                }
            }

            // Flush the scene builder on the first content frame so WebRender finishes building the
            // initial display list before the window becomes visible.
            if layout_was_regenerated && !self.first_frame_shown {
                if let Some(render_api) = self.common.render_api.as_mut() {
                    render_api.flush_scene_builder();
                }
            }

            // Update WebRender using the window theme's clear color.
            self.common.sync_renderer_clear_color();
            let renderer = self
                .common
                .renderer
                .as_mut()
                .ok_or_else(|| WindowError::PlatformError("No renderer available".into()))?;
            renderer.update();

            let (width, height) = wcreate::get_client_rect(self.hwnd, &self.win32)?;
            let framebuffer_size =
                webrender::api::units::DeviceIntSize::new(width as i32, height as i32);

            let results = renderer
                .render(framebuffer_size, 0)
                .map_err(|e| WindowError::PlatformError(format!("Render error: {:?}", e)))?;

            // Store WebRender's dirty rects for per-rect InvalidateRect calls.
            let dpi_scale = self.common.current_window_state().size.dpi as f32 / 96.0;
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
            // The frame goes on the window's frame report, with what WebRender says it drew: the e2e counters read
            // the report (`LayoutWindow::record_frame`).
            let damage = azul_layout::window::FrameDamage::of_gpu_frame(
                results.stats.total_draw_calls > 0,
                &self.gpu_damage_rects,
            );
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.record_frame(damage.clone(), damage);
            }

            self.common.display_list_initialized = true;

            // Swap buffers
            #[cfg(target_os = "windows")]
            {
                if let Some(gl) = self.common.gl_context_ptr.as_ref() {
                    gl.finish();
                }
                (self.win32.gdi32.SwapBuffers)(hdc);
            }

            // Show window after first successful render
            if !self.first_frame_shown {
                if self.common.current_window_state().flags.is_visible {
                    if let Some(ref dwmapi) = self.win32.dwmapi_funcs {
                        (dwmapi.DwmFlush)();
                    }
                    let show_cmd = self.show_command();
                    (self.win32.user32.ShowWindow)(self.hwnd, show_cmd);
                    (self.win32.user32.UpdateWindow)(self.hwnd);
                }
                self.first_frame_shown = true;
            }

            if stored_hdc.is_null() {
                (self.win32.user32.ReleaseDC)(self.hwnd, hdc);
            }

            // Clean up old textures
            if let Some(ref layout_window) = self.common.layout_window {
                crate::desktop::gl_texture_integration::remove_old_gl_textures(
                    &layout_window.document_id,
                    layout_window.epoch,
                );
            }

            // Scrollbar fade animation
            let needs_fade_frame = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| lw.gpu_state_manager.frames_owed())
                .unwrap_or(false);
            if needs_fade_frame {
                self.request_redraw();
            }

            // `<webview>`s where this frame put them (after its layout and
            // its scroll): placements and queued ops to WebView2.
            if crate::desktop::shell2::common::webview::sync(self) {
                self.request_redraw();
            }

            // The startup timeline (`AZ_STARTUP=1`): the first frame is on its way to the screen.
            self.common.app.startup().mark_first_present(|| String::from("windows"));
            self.common.app.gpu_did_not_end_the_app();

            // CI testing
            if self.common.app.settings().shell.exit_after_first_frame {
                std::process::exit(0);
            }

            Ok(())
        }
    }

    /// Regenerate layout (called after DOM changes)
    pub fn regenerate_layout_inner(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // Consume the relayout reason tag before borrowing `layout_window`.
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
                crate::desktop::shell2::common::debug_server::log(
                    crate::desktop::shell2::common::debug_server::LogLevel::Debug,
                    crate::desktop::shell2::common::debug_server::LogCategory::Layout,
                    msg.message.as_str().to_string(),
                    None,
                );
            }
        }

        // Take pending a11y tree update so `flush_a11y_tree_update` does not re-drain it at
        // end-of-pass.
        #[cfg(feature = "a11y")]
        {
            // Scroll moved the content: throttled full rebuild into the slot
            // (bounds + scroll_x/y) before the slot is drained below.
            use crate::desktop::shell2::common::event::PlatformWindow;
            self.rebuild_a11y_after_scroll_if_due();
        }
        #[cfg(feature = "a11y")]
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            if let Some(tree_update) = layout_window.a11y_manager.take_pending() {
                self.accessibility_adapter.update_tree(tree_update);
            }
        }

        // Send frame to WebRender (GPU mode only - CPU mode reads display list directly)
        if let RenderMode::Gpu {
            gl_context: hglrc,
            hdc: stored_hdc,
        } = &self.render_mode
        {
            // Make OpenGL context current before `generate_frame`
            if let Some(wgl) = self.win32.opengl32 {
                unsafe {
                    let hdc = if !stored_hdc.is_null() {
                        *stored_hdc
                    } else {
                        (self.win32.user32.GetDC)(self.hwnd)
                    };
                    (wgl.wglMakeCurrent)(hdc, *hglrc);
                }
            }

            if let (Some(layout_window), Some(render_api), Some(document_id)) = (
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
                render_api.flush_scene_builder();
            }
        }

        // Rebuild the shared CPU hit-tester unconditionally so both CPU and GPU windows resolve
        // pointer events against the new layout.
        self.common.rebuild_cpu_hit_tester_after(&result);

        // Sync IME state after layout.
        self.sync_ime_state();

        Ok(result)
    }

    /// Send the WebRender frame (GPU) and rebuild the CPU hit-tester after `incremental_relayout()`.
    ///
    /// Unlike `regenerate_layout()`, `incremental_relayout()` does not submit a frame; the
    /// relayout-only `WM_PAINT` branch calls this to flush the updated layout.
    fn send_frame_after_incremental_relayout(&mut self) {
        // Send frame to WebRender (GPU mode only - CPU mode reads display list directly)
        if let RenderMode::Gpu {
            gl_context: hglrc,
            hdc: stored_hdc,
        } = &self.render_mode
        {
            // Make OpenGL context current before `generate_frame`
            if let Some(wgl) = self.win32.opengl32 {
                unsafe {
                    let hdc = if !stored_hdc.is_null() {
                        *stored_hdc
                    } else {
                        (self.win32.user32.GetDC)(self.hwnd)
                    };
                    (wgl.wglMakeCurrent)(hdc, *hglrc);
                }
            }

            if let (Some(layout_window), Some(render_api), Some(document_id)) = (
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
                render_api.flush_scene_builder();
            }
        }

        // Rebuild the shared CPU hit-tester unconditionally so pointer events match restyled rects.
        self.common.rebuild_cpu_hit_tester();
    }

    /// `ShowWindow` command for first display; non-activating popups (e.g. combobox lists) use
    /// `SW_SHOWNOACTIVATE` so the owner keeps keyboard focus (`WS_EX_NOACTIVATE`).
    fn show_command(&self) -> i32 {
        use azul_core::window::WindowFrame;
        use dlopen::constants::{SW_MAXIMIZE, SW_MINIMIZE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL};
        let state = self.common.current_window_state();
        match state.flags.frame {
            WindowFrame::Normal
                if !crate::desktop::shell2::common::transient::popup_takes_focus(state) =>
            {
                SW_SHOWNOACTIVATE
            }
            WindowFrame::Normal => SW_SHOWNORMAL,
            WindowFrame::Minimized => SW_MINIMIZE,
            WindowFrame::Maximized | WindowFrame::Fullscreen => SW_MAXIMIZE,
        }
    }

    /// Route a `ProcessEventResult` from a main-window input handler, matching `WM_COMMAND`:
    /// - `ShouldIncrementalRelayout`: restyle/relayout the existing `StyledDom` and invalidate.
    /// - `ShouldRegenerateDom*` / `UpdateHitTesterAndProcessAgain`: request full regeneration and invalidate.
    /// - `ShouldUpdateDisplayListCurrentWindow` / `ShouldReRenderCurrentWindow`: invalidate only.
    /// - `DoNothing`: no-op.
    fn route_main_window_result(
        &mut self,
        hwnd: HWND,
        result: azul_core::events::ProcessEventResult,
    ) {
        use azul_core::events::ProcessEventResult;
        match result {
            ProcessEventResult::ShouldIncrementalRelayout => {
                // Re-run layout on the existing `StyledDom` without rebuilding via
                // `layout_callback`; `WM_PAINT` sends only the updated display-list transaction.
                let mut debug_messages = None;
                if let Err(e) = self.incremental_relayout_dispatching(
                    crate::desktop::shell2::common::event::IncrementalRelayout::Restyle,
                    &mut debug_messages,
                ) {
                    log_warn!(LogCategory::Layout, "Incremental relayout failed: {}", e);
                }
                self.common.request_relayout_only();
                unsafe {
                    (self.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                }
            }
            ProcessEventResult::ShouldRegenerateDomCurrentWindow
            | ProcessEventResult::ShouldRegenerateDomAllWindows
            | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
                // `ShouldRegenerateDomAllWindows` invalidates all other registered windows too.
                if result == ProcessEventResult::ShouldRegenerateDomAllWindows {
                    for other_hwnd in registry::get_all_window_handles() {
                        if other_hwnd == hwnd {
                            continue;
                        }
                        if let Some(wptr) = registry::get_window(other_hwnd) {
                            let w = unsafe { &mut *wptr };
                            w.common.request_regeneration(
                                azul_core::callbacks::RelayoutReason::RefreshDom,
                            );
                            unsafe {
                                (w.win32.user32.InvalidateRect)(other_hwnd, ptr::null(), 0);
                            }
                        }
                    }
                }
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                unsafe {
                    (self.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                }
            }
            // ShouldUpdateDisplayListCurrentWindow: pending VirtualView updates are
            // queued in layout_window.pending_virtual_view_updates and processed in
            // the render path — no full layout regeneration needed.
            ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
            | ProcessEventResult::ShouldReRenderCurrentWindow => {
                // Mark the request so the GPU skip-heuristic can't drop it.
                self.needs_gpu_present = true;
                unsafe {
                    (self.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                }
            }
            ProcessEventResult::DoNothing => {
                // No action needed (matches the old `!DoNothing` no-op).
            }
        }

        // Sync OS IME association and caret rect after routing; gated internally on state change.
        self.sync_ime_state();

        // A close the pass raised (`close_window`, the CSD close button).
        self.post_app_close();
    }

    /// Post `WM_CLOSE` when the app requests window close so `CloseRequested` callbacks run
    /// with the same veto protocol as the title-bar close button.
    fn post_app_close(&mut self) {
        if self.common.take_close_unconfirmed() && self.is_open {
            self.close();
        }
    }

    /// Execute queued selections from window-drawn menus outside `window_proc` (called once per
    /// event-loop turn after menu dispatch); rebuilds and close requests follow on the next pass.
    pub(crate) fn run_menu_picks_from_loop(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        if self.common.menu_picks.is_empty() {
            return;
        }
        if PlatformWindow::run_menu_picks(self) != ProcessEventResult::DoNothing {
            self.request_redraw();
        }
        self.post_app_close();
    }

    // File drag-and-drop (OLE `IDropTarget`): `windows::dnd` forwards DragEnter/DragOver,
    // DragLeave, and Drop here to update `FileDropManager` and route the resulting event pass.

    /// Convert an OLE drag screen coordinate (`POINTL`) to logical window coordinates, update
    /// the cached cursor position, and refresh the hover hit-test (`WM_MOUSEMOVE` is suppressed
    /// during OS drags).
    fn set_drag_cursor_from_screen(&mut self, screen_x: i32, screen_y: i32) {
        use azul_core::window::CursorPosition;
        let mut pt = dlopen::POINT {
            x: screen_x,
            y: screen_y,
        };
        unsafe {
            (self.win32.user32.ScreenToClient)(self.hwnd, &mut pt);
        }
        let hf = azul_layout::window::present_geometry::frame_dpi_factor(
            self.common.current_window_state().size.dpi,
        );
        let pos = azul_core::geom::LogicalPosition::new(
            pt.x as f32 / hf,
            pt.y as f32 / hf,
        );
        self.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(pos);
    }

    /// Update cursor position and hit-test as an OLE drag moves over the window (`DragOver`).
    pub fn handle_file_drag_moved(&mut self, screen_pt: (i32, i32)) -> ProcessEventResult {
        self.snapshot_window_state_baseline("windows.handle_file_drag_moved");
        self.set_drag_cursor_from_screen(screen_pt.0, screen_pt.1);
        self.update_file_drag_hit_test();
        self.process_window_events(0)
    }

    fn update_file_drag_hit_test(&mut self) {
        use azul_core::window::CursorPosition;
        if let CursorPosition::InWindow(pos) = self
            .common
            .current_window_state()
            .mouse_state
            .cursor_position
        {
            self.update_hit_test_at(pos);
        }
    }

    /// Process a file drag entering / moving over the window (emits
    /// `EventType::FileHover`).
    pub fn handle_file_drag_entered(
        &mut self,
        paths: Vec<String>,
        screen_pt: (i32, i32),
    ) -> ProcessEventResult {
        self.snapshot_window_state_baseline("windows.handle_file_drag_entered");
        self.set_drag_cursor_from_screen(screen_pt.0, screen_pt.1);

        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                // Pass all dragged file paths, not just the first.
                layout_window
                    .file_drop_manager
                    .set_hovered_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }

        self.update_file_drag_hit_test();
        self.process_window_events(0)
    }

    /// Process a file drag leaving the window without a drop (emits
    /// `EventType::FileHoverCancel`).
    pub fn handle_file_drag_exited(&mut self) -> ProcessEventResult {
        self.snapshot_window_state_baseline("windows.handle_file_drag_exited");

        // The Some -> None transition latches the one-shot hover-cancel flag.
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_hovered_file(None);
        }

        let result = self.process_window_events(0);

        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.clear_hover_cancelled();
        }

        result
    }

    /// Process a file drop when dragged files are released over the window (`EventType::FileDrop`).
    pub fn handle_file_drop(
        &mut self,
        paths: Vec<String>,
        screen_pt: (i32, i32),
    ) -> ProcessEventResult {
        self.snapshot_window_state_baseline("windows.handle_file_drop");
        self.set_drag_cursor_from_screen(screen_pt.0, screen_pt.1);

        if !paths.is_empty() {
            if let Some(layout_window) = self.common.layout_window.as_mut() {
                // Pass all dropped file paths, not just the first.
                layout_window
                    .file_drop_manager
                    .set_dropped_files(paths.iter().map(|p| p.clone().into()).collect());
            }
        }

        self.update_file_drag_hit_test();
        let result = self.process_window_events(0);

        // Clear dropped file after processing (one-shot event).
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window.file_drop_manager.set_dropped_file(None);
        }

        result
    }

    /// Register this window as an OLE drop target and session-lock observer.
    ///
    /// Must be called after the window pointer is in the global registry so COM callbacks can
    /// resolve `Win32Window` from the HWND.
    pub fn register_drag_drop(&self) {
        dnd::register_drag_drop(self.hwnd);
        // The screen's lock and unlock reach this window too
        // (`WM_WTSSESSION_CHANGE`, `extra::session`).
        crate::desktop::extra::session::windows::register_window(self.hwnd as isize);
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

    /// Returns whether this window was created as an owned popup of another Azul window.
    const fn is_owned_popup(&self) -> bool {
        self.owned_popup
    }

    fn apply_initial_window_state(&mut self) {
        // is_always_on_top — except for an owned popup, which already orders
        // above its owner and must not float over other applications.
        if self.common.current_window_state().flags.is_always_on_top && !self.is_owned_popup() {
            use dlopen::constants::*;
            unsafe {
                (self.win32.user32.SetWindowPos)(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }

        // is_resizable (default is true via WS_THICKFRAME; apply if user wants non-resizable)
        if !self.common.current_window_state().flags.is_resizable {
            use dlopen::constants::*;
            unsafe {
                let style = (self.win32.user32.GetWindowLongPtrW)(self.hwnd, GWL_STYLE);
                let new_style = style & !((WS_THICKFRAME | WS_MAXIMIZEBOX) as isize);
                (self.win32.user32.SetWindowLongPtrW)(self.hwnd, GWL_STYLE, new_style);
                (self.win32.user32.SetWindowPos)(
                    self.hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            }
        }

        // is_top_level
        if self.common.current_window_state().flags.is_top_level {
            let _ = self.set_is_top_level(true);
        }

        // prevent_system_sleep
        if self
            .common
            .current_window_state()
            .flags
            .prevent_system_sleep
        {
            let _ = self.set_prevent_system_sleep(true);
        }

        // exclude_from_capture: a window that does not ask is left as the system made it.
        if let Some(excluded) = crate::desktop::shell2::common::capture_exclusion::exclusion_to_apply(
            None,
            &self.common.current_window_state().flags,
        ) {
            if let Err(e) = self.set_exclude_from_capture(excluded) {
                log_error!(LogCategory::Window, "Failed to set exclude_from_capture: {}", e);
            }
        }

        // Seed both event-diff and OS-sync baselines so `sync_window_state()` does not
        // re-push initial state back to the OS.
        self.seed_window_state_baseline("windows.apply_initial_window_state");
        self.common.mark_os_synced();
    }

    /// Confine (`ClipCursor`) and hide (`ShowCursor`) the cursor on pointer lock transitions.
    ///
    /// `ShowCursor` maintains an internal display counter, so calls only run on actual state
    /// transitions to keep hide/show calls balanced.
    fn handle_set_pointer_lock(&mut self, locked: bool) -> bool {
        use self::dlopen::{POINT, RECT};
        let was = self
            .common
            .current_window_state()
            .mouse_state
            .is_cursor_locked;
        unsafe {
            if !locked {
                (self.win32.user32.ClipCursor)(core::ptr::null());
                if was {
                    (self.win32.user32.ShowCursor)(1);
                }
                return false;
            }
            // Map both client-rect corners (origin 0,0) to screen coordinates for `ClipCursor`.
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if (self.win32.user32.GetClientRect)(self.hwnd, &mut rect) == 0 {
                return false;
            }
            let mut tl = POINT {
                x: rect.left,
                y: rect.top,
            };
            let mut br = POINT {
                x: rect.right,
                y: rect.bottom,
            };
            if (self.win32.user32.ClientToScreen)(self.hwnd, &mut tl) == 0
                || (self.win32.user32.ClientToScreen)(self.hwnd, &mut br) == 0
            {
                return false;
            }
            let screen = RECT {
                left: tl.x,
                top: tl.y,
                right: br.x,
                bottom: br.y,
            };
            if (self.win32.user32.ClipCursor)(&screen) == 0 {
                return false;
            }
            if !was {
                (self.win32.user32.ShowCursor)(0);
            }
            true
        }
    }

    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        const WM_NCLBUTTONDOWN: u32 = 0x00A1;
        const HTCAPTION: usize = 2;
        unsafe {
            (self.win32.user32.ReleaseCapture)();
            // Pass cursor screen coordinates in `lParam` per `WM_NCLBUTTONDOWN` contract.
            let mut pt = dlopen::POINT { x: 0, y: 0 };
            (self.win32.user32.GetCursorPos)(&mut pt);
            // Pack as `u16` halves so negative (left-of-primary) coordinates truncate rather
            // than sign-extend.
            let lparam = ((pt.y as u16 as usize) << 16) | (pt.x as u16 as usize);
            (self.win32.user32.PostMessageW)(
                self.hwnd,
                WM_NCLBUTTONDOWN,
                HTCAPTION,
                lparam as dlopen::LPARAM,
            );
        }
        WindowMove::BySystem
    }

    /// The system menu (Restore, Move, Size, Minimize, Maximize, Close) of a window that draws its own title bar.
    fn show_window_menu(&mut self, at: LogicalPosition) -> WindowMenu {
        let menu = unsafe { (self.win32.user32.GetSystemMenu)(self.hwnd, 0) };
        if menu.is_null() {
            return WindowMenu::None;
        }
        let scale = unsafe { self.dpi.hwnd_dpi(self.hwnd as _) } as f32 / 96.0;
        let mut at = dlopen::POINT {
            x: (at.x * scale) as i32,
            y: (at.y * scale) as i32,
        };
        unsafe {
            (self.win32.user32.ClientToScreen)(self.hwnd, &mut at);
        }
        self.park_native_menu(MenuOf::Window, menu, at.x, at.y);
        WindowMenu::Shown
    }

    /// Clear mouse buttons swallowed when USER32 breaks out of a modal size/move loop without
    /// dispatching `WM_LBUTTONUP`, gated on `GetKeyState` confirming the button is actually up.
    fn release_buttons_swallowed_by_modal_loop(&mut self, hwnd: HWND) {
        const VK_LBUTTON: i32 = 0x01;
        const VK_RBUTTON: i32 = 0x02;
        const VK_MBUTTON: i32 = 0x04;
        let up = |vk: i32| unsafe { (self.win32.user32.GetKeyState)(vk) } >= 0;
        let (left_up, right_up, middle_up) = (up(VK_LBUTTON), up(VK_RBUTTON), up(VK_MBUTTON));
        let latched = {
            let ms = self.common.mouse_state_mut();
            (ms.left_down && left_up)
                || (ms.right_down && right_up)
                || (ms.middle_down && middle_up)
        };
        if !latched {
            return;
        }
        let prev_snapshot = self.common.current_window_state().clone();
        {
            let ms = self.common.mouse_state_mut();
            if left_up {
                ms.left_down = false;
            }
            if right_up {
                ms.right_down = false;
            }
            if middle_up {
                ms.middle_down = false;
            }
        }
        self.set_previous_window_state(prev_snapshot);
        let r = self.process_window_events(0);
        self.route_main_window_result(hwnd, r);
    }

    /// Handle `WM_NCCALCSIZE` for frameless windows by turning the full window rect into client
    /// area while retaining frame styles for DWM shadow, rounded corners, and `SC_SIZE`.
    ///
    /// When maximized, clamps to the monitor work area so the invisible frame does not overhang.
    /// Returns `Some(lresult)` when handled, or `None` to fall back to `DefWindowProc`.
    fn handle_nccalcsize(
        &mut self,
        hwnd: HWND,
        wparam: dlopen::WPARAM,
        lparam: dlopen::LPARAM,
    ) -> Option<dlopen::LRESULT> {
        use azul_core::window::WindowDecorations;
        if !matches!(
            self.common.current_window_state().flags.decorations,
            WindowDecorations::None
        ) {
            return None;
        }
        // When `wParam` is `FALSE`, `lParam` is a `RECT`; when non-zero, `NCCALCSIZE_PARAMS`
        // starts with the same proposed window `RECT` at offset 0.
        if lparam == 0 {
            return Some(0);
        }
        if wparam != 0 {
            unsafe {
                let rect = lparam as *mut dlopen::RECT;
                if (self.win32.user32.IsZoomed)(hwnd) != 0 {
                    let monitor = (self.win32.user32.MonitorFromWindow)(
                        hwnd,
                        dlopen::MONITOR_DEFAULTTONEAREST,
                    );
                    if !monitor.is_null() {
                        let mut mi: dlopen::MONITORINFOEXW = core::mem::zeroed();
                        mi.cbSize = core::mem::size_of::<dlopen::MONITORINFOEXW>() as u32;
                        if (self.win32.user32.GetMonitorInfoW)(monitor, &mut mi) != 0 {
                            *rect = mi.rcWork;
                        }
                    }
                }
            }
        }
        Some(0)
    }

    /// Handle `WM_NCHITTEST` for frameless windows.
    ///
    /// `DefWindowProc` inspects window style rather than `WM_NCCALCSIZE` and would report a
    /// non-existent caption; returns native resize-band hit codes when resizable and unmaximized,
    /// and `HTCLIENT` elsewhere (`-azul-app-region: drag` handles moves separately).
    /// Returns `Some(hit_code)` when handled, or `None` for `DefWindowProc`.
    fn handle_nchittest(&mut self, hwnd: HWND, lparam: dlopen::LPARAM) -> Option<dlopen::LRESULT> {
        use azul_core::window::WindowDecorations;
        const HTCLIENT: isize = 1;
        const HTLEFT: isize = 10;
        const HTRIGHT: isize = 11;
        const HTTOP: isize = 12;
        const HTTOPLEFT: isize = 13;
        const HTTOPRIGHT: isize = 14;
        const HTBOTTOM: isize = 15;
        const HTBOTTOMLEFT: isize = 16;
        const HTBOTTOMRIGHT: isize = 17;

        let ws = self.common.current_window_state();
        if !matches!(ws.flags.decorations, WindowDecorations::None) {
            return None;
        }
        let resizable = ws.flags.is_resizable;
        let dpi_factor = dpi::dpi_to_scale_factor(ws.size.dpi);

        // `lParam`: cursor in screen coordinates (signed 16-bit halves).
        let x = (lparam & 0xFFFF) as u16 as i16 as i32;
        let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;

        let (maximized, rect) = unsafe {
            let mut wr = dlopen::RECT::default();
            let ok = (self.win32.user32.GetWindowRect)(hwnd, &mut wr) != 0;
            ((self.win32.user32.IsZoomed)(hwnd) != 0, ok.then_some(wr))
        };
        let Some(wr) = rect else {
            return Some(HTCLIENT);
        };
        if maximized || !resizable {
            return Some(HTCLIENT);
        }

        // Use shared `csd_resize_edge_at` classifier in physical screen pixels so band geometry
        // matches X11 and Wayland.
        use azul_core::geom::{LogicalPosition, LogicalSize};

        use crate::desktop::shell2::common::event::{
            csd_resize_edge_at, CsdResizeEdge, CSD_RESIZE_BAND_PX,
        };
        let band = libm::roundf(CSD_RESIZE_BAND_PX * dpi_factor).max(1.0);
        let edge = csd_resize_edge_at(
            LogicalPosition::new((x - wr.left) as f32, (y - wr.top) as f32),
            LogicalSize::new((wr.right - wr.left) as f32, (wr.bottom - wr.top) as f32),
            band,
        );
        Some(match edge {
            Some(CsdResizeEdge::TopLeft) => HTTOPLEFT,
            Some(CsdResizeEdge::TopRight) => HTTOPRIGHT,
            Some(CsdResizeEdge::BottomLeft) => HTBOTTOMLEFT,
            Some(CsdResizeEdge::BottomRight) => HTBOTTOMRIGHT,
            Some(CsdResizeEdge::Top) => HTTOP,
            Some(CsdResizeEdge::Bottom) => HTBOTTOM,
            Some(CsdResizeEdge::Left) => HTLEFT,
            Some(CsdResizeEdge::Right) => HTRIGHT,
            None => HTCLIENT,
        })
    }

    /// Recompute the frame and client size once `GWLP_USERDATA` is set so frameless windows
    /// drop the caption-sized non-client area produced before `window_proc` could handle
    /// `WM_NCCALCSIZE`.
    pub fn finish_frameless_frame(&mut self) {
        use azul_core::window::WindowDecorations;
        use dlopen::constants::*;
        if !matches!(
            self.common.current_window_state().flags.decorations,
            WindowDecorations::None
        ) {
            return;
        }
        let want = self.common.current_window_state().size.dimensions;
        let dpi_factor = dpi::dpi_to_scale_factor(self.common.current_window_state().size.dpi);
        unsafe {
            (self.win32.user32.SetWindowPos)(
                self.hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        let want_w = libm::roundf(want.width * dpi_factor).max(1.0) as i32;
        let want_h = libm::roundf(want.height * dpi_factor).max(1.0) as i32;
        if let Err(e) = wcreate::set_client_size(self.hwnd, want_w, want_h, &self.win32) {
            log_warn!(
                LogCategory::Window,
                "[Win32] frameless client-size correction failed: {:?}",
                e
            );
        }
    }

    /// The first frame was presented while hidden and before window_proc was reachable: repaint and resync the size.
    pub fn finish_first_frame(&mut self) {
        unsafe {
            let mut cr: dlopen::RECT = std::mem::zeroed();
            let replay = if (self.win32.user32.GetClientRect)(self.hwnd, &mut cr) != 0 {
                let (w, h) = (cr.right - cr.left, cr.bottom - cr.top);
                let ws = self.common.current_window_state();
                let hf = ws.size.get_hidpi_factor().inner.get();
                let laid_w = libm::roundf(ws.size.dimensions.width * hf) as i32;
                let laid_h = libm::roundf(ws.size.dimensions.height * hf) as i32;
                (w > 0 && h > 0 && (w != laid_w || h != laid_h)).then_some((w, h))
            } else {
                None
            };
            // The GPU swap went to a hidden window; the skip heuristic must not drop this repaint.
            self.needs_gpu_present = true;
            (self.win32.user32.InvalidateRect)(self.hwnd, ptr::null(), 0);
            if let Some((w, h)) = replay {
                const WM_SIZE: u32 = 0x0005;
                const SIZE_RESTORED: usize = 0;
                const SIZE_MAXIMIZED: usize = 2;
                let kind = if (self.win32.user32.IsZoomed)(self.hwnd) != 0 {
                    SIZE_MAXIMIZED
                } else {
                    SIZE_RESTORED
                };
                let lparam = (((h as u32) << 16) | (w as u32 & 0xFFFF)) as dlopen::LPARAM;
                // Last statement: window_proc re-borrows this window.
                (self.win32.user32.SendMessageW)(
                    self.hwnd,
                    WM_SIZE,
                    kind as dlopen::WPARAM,
                    lparam,
                );
            }
        }
    }

    /// Re-reads the panel's LCD stripe order when the window may have changed monitors.
    #[cfg(feature = "cpurender")]
    pub fn sync_panel_subpixel_order(&mut self, force: bool) {
        let monitor = subpixel::monitor_of(&self.win32.user32, self.hwnd);
        if monitor == self.panel_monitor && !force {
            return;
        }
        self.panel_monitor = monitor;
        let order = subpixel::subpixel_order_of(&self.win32, monitor);
        if self.cpu_backend.glyph_cache.set_lcd_subpixel_order(order) {
            log_debug!(
                LogCategory::Rendering,
                "[Win32] LCD subpixel order is now {:?} (monitor {:#x})",
                order,
                monitor
            );
            self.cpu_backend.force_full_repaint = true;
            unsafe {
                (self.win32.user32.InvalidateRect)(self.hwnd, ptr::null(), 0);
            }
        }
    }

    /// Dark caption for a dark theme (attribute 20, or 19 before Windows 10 20H1).
    pub fn apply_titlebar_theme(&self) {
        let Some(ref dwmapi) = self.win32.dwmapi_funcs else {
            return;
        };
        let dark: i32 = i32::from(matches!(
            self.common.current_window_state().mode,
            azul_core::window::DarkLightMode::Dark
        ));
        unsafe {
            let set = |attr: u32| {
                (dwmapi.DwmSetWindowAttribute)(
                    self.hwnd,
                    attr,
                    &dark as *const i32 as *const core::ffi::c_void,
                    core::mem::size_of::<i32>() as u32,
                )
            };
            if set(dlopen::DWMWA_USE_IMMERSIVE_DARK_MODE) != 0 {
                let _ = set(19);
            }
        }
    }

    /// Push changes from `current_window_state` to the Win32 HWND after callbacks run.
    fn sync_window_state(&mut self) {
        use std::{ffi::OsStr, os::windows::ffi::OsStrExt};

        // A close a timer, a thread writeback or a menu item raised.
        self.post_app_close();

        // Diff against the OS-sync baseline rather than `previous_window_state` so OS-reported
        // moves/resizes/focus changes are not echoed back to `SetWindowPos` or `SetFocus`.
        let (previous, current) = match self.common.take_os_sync_diff() {
            Some(pair) => pair,
            None => return, // Initial frame; no diff to sync
        };

        // App-driven theme change (system changes arrive via WM_SETTINGCHANGE).
        if previous.mode != current.mode {
            self.apply_titlebar_theme();
        }

        // Title changed?
        if previous.title != current.title {
            let wide_title: Vec<u16> = OsStr::new(current.title.as_str())
                .encode_wide()
                .chain(Some(0))
                .collect();
            unsafe {
                (self.win32.user32.SetWindowTextW)(self.hwnd, wide_title.as_ptr());
            }
        }

        // Size changed?
        if previous.size.dimensions != current.size.dimensions {
            // Scale logical client dimensions by DPI and add the current frame delta (outer - client)
            // because `SetWindowPos` expects physical outer-frame dimensions.
            let hf = current.size.get_hidpi_factor().inner.get();
            let client_w = libm::roundf(current.size.dimensions.width * hf) as i32;
            let client_h = libm::roundf(current.size.dimensions.height * hf) as i32;
            unsafe {
                use dlopen::constants::{SWP_NOMOVE, SWP_NOZORDER};
                let mut wr: dlopen::RECT = std::mem::zeroed();
                let mut cr: dlopen::RECT = std::mem::zeroed();
                (self.win32.user32.GetWindowRect)(self.hwnd, &mut wr);
                (self.win32.user32.GetClientRect)(self.hwnd, &mut cr);
                let frame_w = (wr.right - wr.left) - (cr.right - cr.left);
                let frame_h = (wr.bottom - wr.top) - (cr.bottom - cr.top);
                (self.win32.user32.SetWindowPos)(
                    self.hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    client_w + frame_w,
                    client_h + frame_h,
                    SWP_NOMOVE | SWP_NOZORDER,
                );
            }
        }

        // Position changed?
        if previous.position != current.position {
            use azul_core::window::WindowPosition;
            match current.position {
                WindowPosition::Initialized(pos) => unsafe {
                    use dlopen::constants::{SWP_NOSIZE, SWP_NOZORDER};
                    (self.win32.user32.SetWindowPos)(
                        self.hwnd,
                        std::ptr::null_mut(),
                        pos.x,
                        pos.y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER,
                    );
                },
                // A popup's offset from its owner changed (a
                // `<transient-window>` following its anchor, or its tear-off
                // drag): re-place it against the owner's live position.
                WindowPosition::RelativeToParentWindow(offset) => {
                    if let Some((px, py)) = resolve_windows_parent_origin(self.owner_id) {
                        unsafe {
                            use dlopen::constants::{SWP_NOSIZE, SWP_NOZORDER};
                            (self.win32.user32.SetWindowPos)(
                                self.hwnd,
                                std::ptr::null_mut(),
                                px + offset.x,
                                py + offset.y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER,
                            );
                        }
                    }
                }
                // Uninitialized lets the OS decide.
                WindowPosition::Uninitialized => {}
            }
        }

        // Visibility changed?
        if previous.flags.is_visible != current.flags.is_visible {
            unsafe {
                use dlopen::constants::{SW_HIDE, SW_SHOW};
                if current.flags.is_visible {
                    (self.win32.user32.ShowWindow)(self.hwnd, SW_SHOW);
                } else {
                    (self.win32.user32.ShowWindow)(self.hwnd, SW_HIDE);
                }
            }
        }

        // Window frame state changed? (Minimize/Maximize/Normal)
        if previous.flags.frame != current.flags.frame {
            use azul_core::window::WindowFrame;
            use dlopen::constants::{SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE};
            unsafe {
                match current.flags.frame {
                    WindowFrame::Minimized => {
                        (self.win32.user32.ShowWindow)(self.hwnd, SW_MINIMIZE);
                    }
                    WindowFrame::Maximized => {
                        (self.win32.user32.ShowWindow)(self.hwnd, SW_MAXIMIZE);
                    }
                    WindowFrame::Fullscreen => {
                        // Borderless fullscreen: remove WS_OVERLAPPEDWINDOW, resize to monitor
                        let style = (self.win32.user32.GetWindowLongPtrW)(
                            self.hwnd,
                            dlopen::constants::GWL_STYLE,
                        );
                        let new_style = style & !(dlopen::constants::WS_OVERLAPPEDWINDOW as isize);
                        (self.win32.user32.SetWindowLongPtrW)(
                            self.hwnd,
                            dlopen::constants::GWL_STYLE,
                            new_style,
                        );
                        (self.win32.user32.ShowWindow)(self.hwnd, SW_MAXIMIZE);
                    }
                    WindowFrame::Normal => {
                        if previous.flags.frame == WindowFrame::Fullscreen {
                            // Restore window style first
                            let style = (self.win32.user32.GetWindowLongPtrW)(
                                self.hwnd,
                                dlopen::constants::GWL_STYLE,
                            );
                            let new_style =
                                style | (dlopen::constants::WS_OVERLAPPEDWINDOW as isize);
                            (self.win32.user32.SetWindowLongPtrW)(
                                self.hwnd,
                                dlopen::constants::GWL_STYLE,
                                new_style,
                            );
                            (self.win32.user32.ShowWindow)(self.hwnd, SW_RESTORE);
                        } else if previous.flags.frame == WindowFrame::Minimized
                            || previous.flags.frame == WindowFrame::Maximized
                        {
                            (self.win32.user32.ShowWindow)(self.hwnd, SW_RESTORE);
                        }
                    }
                }
            }
        }

        // Decorations changed?
        if previous.flags.decorations != current.flags.decorations {
            use azul_core::window::WindowDecorations;
            use dlopen::constants::*;
            unsafe {
                let style = (self.win32.user32.GetWindowLongPtrW)(self.hwnd, GWL_STYLE);
                // Frameless keeps frame styles for DWM shadow/corners/snap/`SC_SIZE` while
                // `WM_NCCALCSIZE` gives the non-client area to the client under `WS_POPUP`.
                let new_style = match current.flags.decorations {
                    WindowDecorations::None => {
                        style
                            | (WS_POPUP
                                | WS_CAPTION
                                | WS_SYSMENU
                                | WS_THICKFRAME
                                | WS_MINIMIZEBOX
                                | WS_MAXIMIZEBOX) as isize
                    }
                    _ => {
                        // Normal, NoTitle, NoTitleAutoInject, NoControls all keep basic chrome
                        (style & !(WS_POPUP as isize))
                            | (WS_CAPTION
                                | WS_SYSMENU
                                | WS_THICKFRAME
                                | WS_MINIMIZEBOX
                                | WS_MAXIMIZEBOX) as isize
                    }
                };
                (self.win32.user32.SetWindowLongPtrW)(self.hwnd, GWL_STYLE, new_style);
                (self.win32.user32.SetWindowPos)(
                    self.hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );

                // Extend the DWM frame 1 px into the top of the client area so frameless `WS_POPUP`
                // windows keep Windows 11 drop shadow, rounded corners, and snap layouts without
                // triggering full-window "sheet of glass" (`-1`) alpha bleed.
                if matches!(current.flags.decorations, WindowDecorations::None) {
                    if let Some(ref dwm) = self.win32.dwmapi_funcs {
                        let margins = dlopen::MARGINS {
                            cxLeftWidth: 0,
                            cxRightWidth: 0,
                            cyTopHeight: 1,
                            cyBottomHeight: 0,
                        };
                        (dwm.DwmExtendFrameIntoClientArea)(self.hwnd, &margins);
                    }
                }
            }
        }

        // Resizable changed?
        if previous.flags.is_resizable != current.flags.is_resizable {
            use dlopen::constants::*;
            unsafe {
                let style = (self.win32.user32.GetWindowLongPtrW)(self.hwnd, GWL_STYLE);
                let new_style = if current.flags.is_resizable {
                    style | (WS_THICKFRAME | WS_MAXIMIZEBOX) as isize
                } else {
                    style & !((WS_THICKFRAME | WS_MAXIMIZEBOX) as isize)
                };
                (self.win32.user32.SetWindowLongPtrW)(self.hwnd, GWL_STYLE, new_style);
                (self.win32.user32.SetWindowPos)(
                    self.hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            }
        }

        // Focus changed?
        if !previous.flags.has_focus && current.flags.has_focus {
            unsafe {
                (self.win32.user32.SetForegroundWindow)(self.hwnd);
            }
        }

        // Always-on-top changed?
        if previous.flags.is_always_on_top != current.flags.is_always_on_top {
            use dlopen::constants::*;
            unsafe {
                let insert_after = if current.flags.is_always_on_top {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                };
                (self.win32.user32.SetWindowPos)(
                    self.hwnd,
                    insert_after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }

        // is_top_level flag changed?
        if previous.flags.is_top_level != current.flags.is_top_level {
            if let Err(e) = self.set_is_top_level(current.flags.is_top_level) {
                log_error!(LogCategory::Window, "Failed to set is_top_level: {}", e);
            }
        }

        // prevent_system_sleep flag changed?
        if previous.flags.prevent_system_sleep != current.flags.prevent_system_sleep {
            if let Err(e) = self.set_prevent_system_sleep(current.flags.prevent_system_sleep) {
                log_error!(
                    LogCategory::Window,
                    "Failed to set prevent_system_sleep: {}",
                    e
                );
            }
        }

        // exclude_from_capture flag changed?
        if let Some(excluded) = crate::desktop::shell2::common::capture_exclusion::exclusion_to_apply(
            Some(&previous.flags),
            &current.flags,
        ) {
            if let Err(e) = self.set_exclude_from_capture(excluded) {
                log_error!(LogCategory::Window, "Failed to set exclude_from_capture: {}", e);
            }
        }

        // Background material changed? (Windows 11 Mica/Acrylic effects)
        if previous.flags.background_material != current.flags.background_material {
            self.apply_background_material(current.flags.background_material);
        }

        // Mouse cursor synchronization - compute from current hit test
        if let Some(layout_window) = self.common.layout_window.as_ref() {
            if let Some(hit_test) = layout_window
                .hover_manager
                .get_current(&InputPointId::Mouse)
            {
                let cursor_test = layout_window.compute_cursor_type_hit_test(hit_test);
                self.set_cursor(cursor_test.cursor_icon);
            }
        }
    }

    /// Set the mouse cursor for this window
    fn set_cursor(&mut self, cursor_type: azul_core::window::MouseCursorType) {
        use dlopen::constants::*;

        // Map MouseCursorType to Windows cursor constants
        let cursor_id = match cursor_type {
            azul_core::window::MouseCursorType::Default
            | azul_core::window::MouseCursorType::Arrow => IDC_ARROW,
            azul_core::window::MouseCursorType::Crosshair => IDC_CROSS,
            azul_core::window::MouseCursorType::Hand => IDC_HAND,
            azul_core::window::MouseCursorType::Move => IDC_SIZEALL,
            azul_core::window::MouseCursorType::Text => IDC_IBEAM,
            azul_core::window::MouseCursorType::Wait => IDC_WAIT,
            azul_core::window::MouseCursorType::Progress => IDC_APPSTARTING,
            azul_core::window::MouseCursorType::NotAllowed
            | azul_core::window::MouseCursorType::NoDrop => IDC_NO,
            azul_core::window::MouseCursorType::EResize
            | azul_core::window::MouseCursorType::WResize
            | azul_core::window::MouseCursorType::EwResize
            | azul_core::window::MouseCursorType::ColResize => IDC_SIZEWE,
            azul_core::window::MouseCursorType::NResize
            | azul_core::window::MouseCursorType::SResize
            | azul_core::window::MouseCursorType::NsResize
            | azul_core::window::MouseCursorType::RowResize => IDC_SIZENS,
            azul_core::window::MouseCursorType::NeResize
            | azul_core::window::MouseCursorType::SwResize
            | azul_core::window::MouseCursorType::NeswResize => IDC_SIZENESW,
            azul_core::window::MouseCursorType::NwResize
            | azul_core::window::MouseCursorType::SeResize
            | azul_core::window::MouseCursorType::NwseResize => IDC_SIZENWSE,
            azul_core::window::MouseCursorType::Help => IDC_HELP,
            // Fallback to arrow for unsupported cursor types
            _ => IDC_ARROW,
        };

        unsafe {
            let cursor = (self.win32.user32.LoadCursorW)(std::ptr::null_mut(), cursor_id);
            (self.win32.user32.SetCursor)(cursor);
        }
    }

    /// Apply window background material (Mica, Acrylic, or `Transparent`) via DWM on Windows 11+.
    ///
    /// `Transparent` uses `DwmEnableBlurBehindWindow` with an empty blur region (requires an alpha
    /// pixel format and `glClearColor(0,0,0,0)`). Older Windows versions ignore the DWM error.
    fn apply_background_material(&mut self, material: azul_core::window::WindowBackgroundMaterial) {
        use azul_core::window::WindowBackgroundMaterial;
        use dlopen::{
            DWMWA_SYSTEMBACKDROP_TYPE, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
            DWM_SYSTEMBACKDROP_TYPE, MARGINS,
        };
        // `Opaque` while the user has the transparency effects off
        let material = self.common.effective_background_material(material);

        let dwmapi = match self.win32.dwmapi_funcs.as_ref() {
            Some(d) => d,
            None => {
                log_debug!(
                    LogCategory::Platform,
                    "[Windows] dwmapi not available, skipping background material"
                );
                return;
            }
        };

        unsafe {
            // Minimal blur region makes background transparent while keeping opaque UI content
            // (https://stackoverflow.com/a/12290229).
            if material == WindowBackgroundMaterial::Transparent {
                // Create a minimal region (0, 0, -1, -1) which effectively disables blur
                // but enables the transparent background compositing
                let hrgn = (self.win32.gdi32.CreateRectRgn)(0, 0, -1, -1);

                let bb = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                    fEnable: 1, // TRUE
                    hRgnBlur: hrgn as *mut core::ffi::c_void,
                    fTransitionOnMaximized: 0,
                };

                let result = (dwmapi.DwmEnableBlurBehindWindow)(self.hwnd, &bb);

                // Clean up the region handle
                if !hrgn.is_null() {
                    (self.win32.gdi32.DeleteObject)(hrgn as *mut core::ffi::c_void);
                }

                if result != 0 {
                    log_debug!(
                        LogCategory::Platform,
                        "[Windows] DwmEnableBlurBehindWindow failed with HRESULT 0x{:08X}",
                        result as u32
                    );
                } else {
                    log_debug!(
                        LogCategory::Platform,
                        "[Windows] Enabled transparent background via DwmEnableBlurBehindWindow"
                    );
                }
                return;
            }

            // For Opaque: disable blur-behind
            if material == WindowBackgroundMaterial::Opaque {
                let bb = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE,
                    fEnable: 0, // FALSE - disable blur
                    hRgnBlur: std::ptr::null_mut(),
                    fTransitionOnMaximized: 0,
                };
                let _ = (dwmapi.DwmEnableBlurBehindWindow)(self.hwnd, &bb);

                // Also reset backdrop type
                let value = DWM_SYSTEMBACKDROP_TYPE::DWMSBT_NONE as i32;
                let _ = (dwmapi.DwmSetWindowAttribute)(
                    self.hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &value as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<i32>() as u32,
                );

                log_debug!(
                    LogCategory::Platform,
                    "[Windows] Disabled transparency effects"
                );
                return;
            }

            // Map remaining WindowBackgroundMaterial values to DWM backdrop type
            // These are Windows 11 22H2+ Mica/Acrylic effects
            let backdrop_type = match material {
                WindowBackgroundMaterial::Sidebar
                | WindowBackgroundMaterial::Menu
                | WindowBackgroundMaterial::HUD => DWM_SYSTEMBACKDROP_TYPE::DWMSBT_TRANSIENTWINDOW, /* Acrylic */
                WindowBackgroundMaterial::Titlebar => DWM_SYSTEMBACKDROP_TYPE::DWMSBT_MAINWINDOW, /* Mica */
                WindowBackgroundMaterial::MicaAlt => DWM_SYSTEMBACKDROP_TYPE::DWMSBT_TABBEDWINDOW,
                _ => return, // Already handled above
            };

            // Set the system backdrop type
            let value = backdrop_type as i32;
            let result = (dwmapi.DwmSetWindowAttribute)(
                self.hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &value as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );

            if result != 0 {
                // HRESULT != S_OK - this is expected on Windows 10 or older Windows 11 versions
                log_debug!(
                    LogCategory::Platform,
                    "[Windows] DwmSetWindowAttribute failed with HRESULT 0x{:08X} - likely \
                     Windows 10 or pre-22H2 Windows 11",
                    result as u32
                );
                return;
            }

            // For Mica/Acrylic effects, extend frame into client area
            // This is required for the effect to be visible
            let margins = MARGINS::full_window();
            let extend_result = (dwmapi.DwmExtendFrameIntoClientArea)(self.hwnd, &margins);
            if extend_result != 0 {
                log_warn!(
                    LogCategory::Platform,
                    "[Windows] DwmExtendFrameIntoClientArea failed: 0x{:08X}",
                    extend_result as u32
                );
            }

            log_debug!(
                LogCategory::Platform,
                "[Windows] Applied background material {:?} (backdrop type {:?})",
                material,
                backdrop_type
            );
        }
    }

    // Scrollbar presses/drags use `PlatformWindow::{route_pointer_press, route_pointer_move,
    // end_scrollbar_drag}` (`LayoutWindow::route_press`), paired with `SetCapture` in `WM_LBUTTONDOWN`.

    /// Get raw window handle for callbacks
    pub fn get_raw_window_handle(&self) -> azul_core::window::RawWindowHandle {
        azul_core::window::RawWindowHandle::Windows(azul_core::window::WindowsHandle {
            hwnd: self.hwnd as *mut core::ffi::c_void,
            hinstance: self.hinstance as *mut core::ffi::c_void,
        })
    }

    /// Get HiDPI factor from current window
    pub fn get_hidpi_factor(&self) -> DpiScaleFactor {
        self.common.current_window_state().size.get_hidpi_factor()
    }

    /// Non-blocking event polling for Windows.
    /// Processes one event if available, returns immediately if not.
    pub fn poll_event_internal(&mut self) -> bool {
        // Check if a frame is ready without blocking
        let frame_ready = {
            let &(ref lock, _) = &*self.new_frame_ready;
            let mut ready_guard = lock.lock().unwrap();
            if *ready_guard {
                *ready_guard = false; // Consume the signal
                true
            } else {
                false
            }
        };

        if frame_ready {
            // Present a frame queued in WebRender's backbuffer (no-op if no transaction is pending).
            if let Err(e) = self.render_and_present(false) {
                log_error!(LogCategory::Rendering, "Failed to present frame: {:?}", e);
            }
        }

        // A close the app raised goes through WM_CLOSE (the protocol).
        self.post_app_close();

        // Check for close request
        if self.common.current_window_state().flags.close_requested {
            self.common
                .update_window_state(event::WindowStateSource::Os, |ws| {
                    ws.flags.close_requested = false;
                });
            // WM_CLOSE's pass already derived and delivered WindowClose; this is
            // the polling API consuming the flag afterwards, so the clear must
            // not read as a second, lost close event.
            self.discard_input_delta("windows.poll_event.close_consumed");
            // Close request will be handled by window_proc setting WM_QUIT
            return true;
        }

        // Poll Windows message queue (non-blocking)
        use self::dlopen::{MSG, PM_REMOVE};

        let mut msg: MSG = unsafe { std::mem::zeroed() };
        let has_message = unsafe {
            (self.win32.user32.PeekMessageW)(
                &mut msg, self.hwnd, // Filter for this window only
                0, 0, PM_REMOVE,
            )
        };

        if has_message != 0 {
            // Translate and dispatch message
            // window_proc will be called to handle it
            unsafe {
                (self.win32.user32.TranslateMessage)(&msg);
                (self.win32.user32.DispatchMessageW)(&msg);
            }
            return true;
        }

        // Drain thread-level messages (`hwnd = NULL`), including `WM_QUIT` and `PostThreadMessage`
        // messages that the `hwnd`-filtered `PeekMessageW` above cannot retrieve.
        let has_thread_message = unsafe {
            (self.win32.user32.PeekMessageW)(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE)
        };
        if has_thread_message != 0 {
            // Surface `WM_QUIT` by closing the window without setting `close_requested` (not
            // vetoable via `WM_CLOSE`).
            const WM_QUIT: u32 = 0x0012;
            if msg.message == WM_QUIT {
                self.is_open = false;
                return true;
            }
            unsafe {
                (self.win32.user32.TranslateMessage)(&msg);
                (self.win32.user32.DispatchMessageW)(&msg);
            }
            return true;
        }

        false
    }

    /// Show the context menu for the front-most node under `(client_x, client_y)` (walking out
    /// of `VirtualView` hosts via `LayoutWindow::context_menu_under_pointer`). Returns whether a
    /// menu was shown.
    fn try_show_context_menu(&mut self, client_x: i32, client_y: i32) -> bool {
        // A window with one surface shows its context menu inside itself: the engine opens it
        // from the long press / the secondary press the common event pass sees.
        if crate::desktop::shell2::common::event::PlatformWindow::has_one_surface(&*self) {
            return false;
        }
        let Some((owner, menu)) = self
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.context_menu_under_pointer())
        else {
            return false;
        };
        let Some(node_id) = owner.node.into_crate_internal() else {
            return false;
        };

        if self
            .common
            .current_window_state()
            .flags
            .use_native_context_menus
        {
            self.show_native_context_menu(&menu, client_x, client_y, owner.dom, node_id);
        } else {
            self.show_window_based_context_menu(&menu, client_x, client_y, owner.dom, node_id);
        }
        true
    }

    /// Show a context menu using native Win32 popup menu
    fn show_native_context_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        client_x: i32,
        client_y: i32,
        dom_id: azul_core::dom::DomId,
        node_id: azul_core::dom::NodeId,
    ) {
        use self::dlopen::POINT;

        // Create popup menu
        let mut hmenu = unsafe { (self.win32.user32.CreatePopupMenu)() };
        if hmenu.is_null() {
            return;
        }

        // Build menu items and collect callbacks
        let mut callbacks = BTreeMap::new();
        menu::WindowsMenuBar::recursive_construct_menu(
            &mut hmenu,
            menu.items.as_ref(),
            &mut callbacks,
            &mut Vec::new(),
            &self.win32,
        );

        // Convert client to screen coordinates
        let mut pt = POINT {
            x: client_x,
            y: client_y,
        };
        unsafe {
            (self.win32.user32.ClientToScreen)(self.hwnd, &mut pt);
        }

        // Store callbacks for WM_COMMAND
        self.context_menu = Some(callbacks);

        // Park the HMENU so `TrackPopupMenu` runs outside `window_proc` with no `&mut self` held.
        self.park_native_menu(MenuOf::Page, hmenu, pt.x, pt.y);
    }

    /// Queue an Azul window-based context menu at `(client_x, client_y)` (created in Phase 3 of
    /// the event loop).
    fn show_window_based_context_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        client_x: i32,
        client_y: i32,
        _dom_id: azul_core::dom::DomId,
        _node_id: azul_core::dom::NodeId,
    ) {
        // The menu is placed in this window's logical px: the client pixels
        // of the mouse message, scaled by the window's DPI.
        let opener = self.screen_mapping();
        #[allow(clippy::cast_precision_loss)] // client pixels
        let cursor_pos = opener.window_point_from_content_offset(client_x as f32, client_y as f32);

        // Create menu window options using the unified menu system
        // This is identical to how menu bar menus work, but with cursor_pos instead of trigger_rect
        let menu_options = crate::desktop::menu::show_menu(
            menu.clone(),
            self.common.system_style.clone(),
            Some(opener),
            None,             // No trigger rect for context menus (they spawn at cursor)
            Some(cursor_pos), // Cursor position for menu positioning
            None,             // No parent menu
            // Menu selections run in this parent window (`run_menu_picks_from_loop`).
            self.common.menu_picks.clone(),
        );

        // Queue window creation request for processing in Phase 3 of the event loop
        // The event loop will create the window with Win32Window::new()
        log_debug!(
            LogCategory::Window,
            "Queuing window-based context menu at client ({}, {}) - will be created in event loop \
             Phase 3",
            client_x,
            client_y
        );

        self.pending_window_creates.push(menu_options);
    }
}

/// Human-readable name for a Win32 window message (for raw-event tracing).
fn win32_msg_name(msg: u32) -> &'static str {
    match msg {
        0x0001 => "WM_CREATE",
        0x0002 => "WM_DESTROY",
        0x0003 => "WM_MOVE",
        0x0005 => "WM_SIZE",
        0x0007 => "WM_SETFOCUS",
        0x0008 => "WM_KILLFOCUS",
        0x000F => "WM_PAINT",
        0x0010 => "WM_CLOSE",
        0x0011 => "WM_QUERYENDSESSION",
        0x0016 => "WM_ENDSESSION",
        0x0014 => "WM_ERASEBKGND",
        0x0024 => "WM_GETMINMAXINFO",
        0x0046 => "WM_WINDOWPOSCHANGING",
        0x0047 => "WM_WINDOWPOSCHANGED",
        0x0084 => "WM_NCHITTEST",
        0x0100 => "WM_KEYDOWN",
        0x0101 => "WM_KEYUP",
        0x0102 => "WM_CHAR",
        0x0113 => "WM_TIMER",
        0x0200 => "WM_MOUSEMOVE",
        0x0201 => "WM_LBUTTONDOWN",
        0x0202 => "WM_LBUTTONUP",
        0x0204 => "WM_RBUTTONDOWN",
        0x0205 => "WM_RBUTTONUP",
        0x020A => "WM_MOUSEWHEEL",
        0x020B => "WM_XBUTTONDOWN",
        0x020C => "WM_XBUTTONUP",
        0x020E => "WM_MOUSEHWHEEL",
        0x0231 => "WM_ENTERSIZEMOVE",
        0x0232 => "WM_EXITSIZEMOVE",
        0x024C => "WM_POINTERCAPTURECHANGED",
        0x02E0 => "WM_DPICHANGED",
        _ => "WM_other",
    }
}

// Default processing for messages that arrive before WM_NCCREATE cached the window's tables.
#[inline]
unsafe fn default_window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: dlopen::WPARAM,
    lparam: dlopen::LPARAM,
) -> dlopen::LRESULT {
    match dlopen::Win32Libraries::shared() {
        Some(win32) => (win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam),
        None => 0,
    }
}

// Cached function pointers — set once during WM_NCCREATE so subsequent
// messages avoid a full Win32Libraries::load() (multiple dlopen calls) per call.
static CACHED_GET_WINDOW_LONG_PTR_W: std::sync::atomic::AtomicPtr<core::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
static CACHED_DEF_WINDOW_PROC_W: std::sync::atomic::AtomicPtr<core::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

// Win32 message handler
impl Win32Window {
    /// Feed a `WM_POINTER` pen/touch sample into pen and touch state (`phase`: it lifted with `WM_POINTERUP`, or the system called
    /// it off); no-op on pre-Windows 8 hosts lacking pointer APIs.
    ///
    /// Returns `true` if input state changed so the caller runs a state-diff pass.
    unsafe fn feed_pointer(&mut self, hwnd: HWND, pointer_id: u32, phase: TouchPhase) -> bool {
        use winapi::um::winuser::{
            PEN_FLAG_BARREL, PEN_FLAG_ERASER, POINTER_FLAG_INCONTACT, POINTER_FLAG_PRIMARY,
            POINTER_PEN_INFO, POINTER_TOUCH_INFO, PT_PEN, PT_TOUCH,
        };
        let get_type = match self.win32.user32.GetPointerType {
            Some(f) => f,
            None => return false,
        };
        let is_up = match phase {
            TouchPhase::Began | TouchPhase::Moved => false,
            TouchPhase::Ended | TouchPhase::Cancelled => true,
        };
        let mut ptype: u32 = 0;
        if get_type(pointer_id, &mut ptype) == 0 {
            return false;
        }
        let hf = azul_layout::window::present_geometry::frame_dpi_factor(
            self.common.current_window_state().size.dpi,
        );

        if ptype == PT_PEN {
            let get_pen = match self.win32.user32.GetPointerPenInfo {
                Some(f) => f,
                None => return false,
            };
            let mut pi: POINTER_PEN_INFO = core::mem::zeroed();
            if get_pen(pointer_id, &mut pi) == 0 {
                return false;
            }
            let mut pt = dlopen::POINT {
                x: pi.pointerInfo.ptPixelLocation.x,
                y: pi.pointerInfo.ptPixelLocation.y,
            };
            (self.win32.user32.ScreenToClient)(hwnd, &mut pt);
            let pos = azul_core::geom::LogicalPosition::new(pt.x as f32 / hf, pt.y as f32 / hf);
            let in_contact = !is_up && (pi.pointerInfo.pointerFlags & POINTER_FLAG_INCONTACT) != 0;
            if let Some(lw) = self.common.layout_window.as_mut() {
                // Windows pen: pressure 0..1024, tiltX/Y already in degrees, rotation degrees.
                lw.gesture_drag_manager.update_pen_state_full(
                    pos,
                    pi.pressure as f32 / 1024.0,
                    (pi.tiltX as f32, pi.tiltY as f32),
                    in_contact,
                    (pi.penFlags & PEN_FLAG_ERASER) != 0,
                    (pi.penFlags & PEN_FLAG_BARREL) != 0,
                    pointer_id as u64,
                    0.0,
                    (pi.rotation as f32) * core::f32::consts::PI / 180.0,
                    0,
                );
                // Update pen `tool_kind` from `PEN_FLAG_ERASER` (tracked separately from
                // `update_pen_state_full`'s per-sample `is_eraser` flag).
                lw.gesture_drag_manager.set_pen_tool_kind(
                    if (pi.penFlags & PEN_FLAG_ERASER) != 0 {
                        azul_layout::managers::gesture::TabletToolKind::Eraser
                    } else {
                        azul_layout::managers::gesture::TabletToolKind::Stylus
                    },
                );
            }
        } else if ptype == PT_TOUCH {
            let get_touch = match self.win32.user32.GetPointerTouchInfo {
                Some(f) => f,
                None => return false,
            };
            let mut ti: POINTER_TOUCH_INFO = core::mem::zeroed();
            if get_touch(pointer_id, &mut ti) == 0 {
                return false;
            }
            let mut pt = dlopen::POINT {
                x: ti.pointerInfo.ptPixelLocation.x,
                y: ti.pointerInfo.ptPixelLocation.y,
            };
            (self.win32.user32.ScreenToClient)(hwnd, &mut pt);
            let pos = azul_core::geom::LogicalPosition::new(pt.x as f32 / hf, pt.y as f32 / hf);
            let force = if ti.pressure > 0 {
                ti.pressure as f32 / 1024.0
            } else {
                0.5
            };
            use azul_core::window::{TouchPoint, TouchPointVec};
            let ts = self.common.touch_state_mut();
            let mut pts: Vec<TouchPoint> = ts.touch_points.clone().into_library_owned_vec();
            let was_present = pts.iter().any(|p| p.id == pointer_id as u64);
            pts.retain(|p| p.id != pointer_id as u64);
            if !is_up {
                // `rcContact` is a zero-size rect centered on the pointer when no area is
                // reported; keep `0.0 x 0.0` distinct from a real contact ellipse.
                let (major, minor) = {
                    let w = (ti.rcContact.right - ti.rcContact.left) as f32 / hf;
                    let h = (ti.rcContact.bottom - ti.rcContact.top) as f32 / hf;
                    if w > 0.0 && h > 0.0 {
                        (w.max(h), w.min(h))
                    } else {
                        (0.0, 0.0)
                    }
                };
                // `orientation` is degrees clockwise from the x-axis (0..359), matching `TouchPoint`.
                let orientation_rad = (ti.orientation as f32).to_radians();
                pts.push(TouchPoint {
                    seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
                    id: pointer_id as u64,
                    position: pos,
                    force,
                    major,
                    minor,
                    orientation_rad,
                    // WM_POINTER splits pen and touch into separate message
                    // families, and this is the touch one — a stylus arrives
                    // through the PT_PEN branch and feeds PenState instead.
                    tool_type: azul_core::window::TouchToolType::Finger,
                });
            }
            ts.touch_points = TouchPointVec::from_vec(pts);
            ts.num_touches = ts.touch_points.len();
            // Update per-finger gesture sessions (pinch/rotate require two active sessions).
            {
                let now = azul_core::task::Instant::from(std::time::Instant::now());
                let screen = azul_core::geom::LogicalPosition::new(
                    ti.pointerInfo.ptPixelLocation.x as f32 / hf,
                    ti.pointerInfo.ptPixelLocation.y as f32 / hf,
                );
                let window_position = self.common.current_window_state().position;
                if let Some(lw) = self.common.layout_window.as_mut() {
                    let gid = pointer_id as u64;
                    let gestures = &mut lw.gesture_drag_manager;
                    // The primary finger is the one that lands while no other is down. Windows does not tell every end: a touch
                    // that it takes over (a pan) can go without `WM_POINTERUP`.
                    let is_first = ti.pointerInfo.pointerFlags & POINTER_FLAG_PRIMARY != 0;
                    match phase {
                        TouchPhase::Ended => gestures.touch_up(gid, pos, now, screen),
                        TouchPhase::Cancelled => gestures.touch_cancel(gid),
                        TouchPhase::Began | TouchPhase::Moved if was_present => {
                            gestures.touch_move(gid, pos, now, screen);
                        }
                        TouchPhase::Began | TouchPhase::Moved if is_first => {
                            gestures.first_touch_down(gid, pos, now, window_position, screen)
                        }
                        TouchPhase::Began | TouchPhase::Moved => {
                            gestures.touch_down(gid, pos, now, window_position, screen)
                        }
                    }
                }
            }
        } else {
            return false;
        }

        true
    }

    /// Call [`Self::feed_pointer`] and run a state-diff pass before `DefWindowProc` promotes the
    /// pointer event to `WM_MOUSE`, which does not fire for secondary touch contacts.
    unsafe fn feed_pointer_and_dispatch(&mut self, hwnd: HWND, pointer_id: u32, phase: TouchPhase) {
        let prev_snapshot = self.common.current_window_state().clone();
        if !self.feed_pointer(hwnd, pointer_id, phase) {
            return;
        }
        self.set_previous_window_state(prev_snapshot);
        let r = self.process_window_events(0);
        self.route_main_window_result(hwnd, r);
    }

    /// A sample of the mouse for the gestures (`record_input_sample`). None for the mouse that Windows makes of a finger:
    /// `feed_pointer` has recorded the finger.
    fn record_mouse_sample(
        &mut self,
        at: LogicalPosition,
        button_state: u8,
        is_button_down: bool,
        is_button_up: bool,
        on_screen: LogicalPosition,
    ) {
        let user32 = &self.win32.user32;
        let tells_fingers = user32.GetPointerType.is_some() && user32.GetPointerTouchInfo.is_some();
        let extra = unsafe { (user32.GetMessageExtraInfo)() } as usize;
        let source = event::win32_pointer_source_from_extra_info(extra);
        if first_finger::is_recorded_as_a_finger(source, tells_fingers) {
            return;
        }
        self.record_input_sample(
            at,
            button_state,
            is_button_down,
            is_button_up,
            Some(on_screen),
        );
    }

    /// Whether a pointer is a finger (not a pen). `false` as well when the system does not know it any more.
    unsafe fn is_a_finger(&self, pointer_id: u32) -> bool {
        let Some(get_type) = self.win32.user32.GetPointerType else {
            return false;
        };
        let mut kind: u32 = 0;
        get_type(pointer_id, &mut kind) != 0 && kind == winapi::um::winuser::PT_TOUCH
    }

    /// The release of a held button will not come to this window (`first_finger::the_button_is_lost`).
    fn let_go_of_the_lost_button(&mut self, hwnd: HWND, site: &str) {
        let result = first_finger::the_button_is_lost(self, site);
        self.route_main_window_result(hwnd, result);
    }

    /// Arm one-shot `WM_MOUSELEAVE` tracking; re-armed after each move and after mouse capture
    /// ends so deferred leaves outside the client area are not lost.
    unsafe fn arm_mouse_leave(&self) {
        use self::dlopen::{TME_LEAVE, TRACKMOUSEEVENT};
        let mut tme = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        (self.win32.user32.TrackMouseEvent)(&mut tme);
    }

    /// Sync `pressed_virtual_keycodes` from `GetKeyboardState` to drop keys released while
    /// unfocused (e.g. Alt during Alt+Tab) and keep modifiers still held on focus gain.
    ///
    /// Mutates `current_window_state` only; the caller manages the diff snapshot and event pass.
    unsafe fn resync_keyboard_state_from_os(&mut self) {
        use azul_core::window::{
            OptionVirtualKeyCode, ScanCodeVec, VirtualKeyCode, VirtualKeyCodeVec,
        };

        let mut keys = [0u8; 256];
        let ok = (self.win32.user32.GetKeyboardState)(keys.as_mut_ptr()) != 0;

        let mut pressed: Vec<VirtualKeyCode> = Vec::new();
        if ok {
            // High bit indicates key down; skip mouse buttons (`VK_LBUTTON`..`VK_XBUTTON2`) and
            // deduplicate generic vs. side-specific modifier codes.
            for (vk, state) in keys.iter().enumerate() {
                if *state & 0x80 == 0 {
                    continue;
                }
                if let Some(k) = win_event::vkey_to_winit_vkey(vk as i32) {
                    if !pressed.contains(&k) {
                        pressed.push(k);
                    }
                }
            }
        }

        let ks = self.common.keyboard_state_mut();
        ks.current_virtual_keycode = OptionVirtualKeyCode::None;
        ks.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(pressed);
        ks.sync_modifiers();
        // Clear `pressed_scancodes` since physical scancodes cannot be recovered from a VK snapshot;
        // subsequent `WM_KEYDOWN` events refill them.
        ks.pressed_scancodes = ScanCodeVec::from_vec(Vec::new());
    }
}

thread_local! {
    /// Set while [`pump_modal_loop_work`] is running, so a nested message loop
    /// started from inside it cannot re-enter and alias a live borrow.
    static MODAL_PUMP_ACTIVE: std::cell::Cell<bool> = std::cell::Cell::new(false);
}

/// Run one event-loop pass (deferred window frees, pending creates, accessibility actions, and
/// cross-window layout regenerations) from inside a modal size/move loop via `WM_TIMER`.
///
/// Each window is borrowed briefly from the registry without holding `&mut Win32Window` across
/// window creation or destruction.
fn pump_modal_loop_work() {
    // Re-entrancy guard: `regenerate_layout()` runs user callbacks that can open another nested
    // modal loop and re-deliver this `WM_TIMER` while a `&mut Win32Window` borrow is held.
    if MODAL_PUMP_ACTIVE.with(|active| active.get()) {
        return;
    }
    MODAL_PUMP_ACTIVE.with(|active| active.set(true));

    // Windows destroyed during this modal loop parked their boxes; this is the
    // only place they are reclaimed while USER32 owns the loop.
    registry::drain_closed_windows();

    for hwnd in registry::get_all_window_handles() {
        // Pending window creates. Re-fetched every iteration: creating a window
        // runs a whole `Win32Window::new`, and the registry may have moved on.
        loop {
            let Some(wptr) = registry::get_window(hwnd) else {
                break;
            };
            let next = unsafe {
                let window = &mut *wptr;
                match window.pending_window_creates.pop() {
                    Some(options) => Some((
                        options,
                        window.app_config.clone(),
                        window.common.fc_cache.clone(),
                        window.font_registry.clone(),
                        window.common.app_data.clone(),
                        window.common.undo_manager.clone(),
                        window.common.app.clone(),
                    )),
                    None => None,
                }
            };
            let Some((options, config, fc_cache, font_registry, app_data, undo_manager, app_shared)) =
                next
            else {
                break;
            };

            match Win32Window::new(
                options,
                config,
                fc_cache,
                font_registry,
                app_data,
                undo_manager,
                app_shared,
                None,
            ) {
                Ok(new_window) => unsafe {
                    let new_window_ptr = Box::into_raw(Box::new(new_window));
                    let new_hwnd = (*new_window_ptr).hwnd;
                    ((*new_window_ptr).win32.user32.SetWindowLongPtrW)(
                        new_hwnd,
                        dlopen::constants::GWLP_USERDATA,
                        new_window_ptr as isize,
                    );
                    registry::register_window(new_hwnd, new_window_ptr);
                    (*new_window_ptr).register_drag_drop();
                    (*new_window_ptr).finish_frameless_frame();
                    (*new_window_ptr).finish_first_frame();
                },
                Err(e) => {
                    log_error!(
                        LogCategory::Window,
                        "[Windows] Failed to create window during a modal size/move loop: {:?}",
                        e
                    );
                }
            }
        }

        // Accessibility actions queued by the UI Automation adapter.
        #[cfg(feature = "a11y")]
        {
            if let Some(wptr) = registry::get_window(hwnd) {
                unsafe {
                    (*wptr).process_accessibility_actions();
                }
            }
        }

        // Cross-window regeneration sweep.
        if let Some(wptr) = registry::get_window(hwnd) {
            unsafe {
                let window = &mut *wptr;
                if window.common.regeneration_pending() {
                    // Capture epoch before regeneration so requests raised by lifecycle callbacks
                    // during the pass are not retired.
                    let regen_epoch_seen = window.common.regen_epoch();
                    if let Err(e) = window.regenerate_layout() {
                        log_error!(
                            LogCategory::Layout,
                            "[Windows] Layout regeneration error during a modal size/move loop: {}",
                            e
                        );
                    }
                    window
                        .common
                        .clear_regeneration_unless_reraised(regen_epoch_seen);
                    (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                }
            }
        }
    }

    // No early return above, and a panic out of a wndproc aborts, so this is
    // the only exit.
    MODAL_PUMP_ACTIVE.with(|active| active.set(false));
}

/// Return whether a `WM_SETTINGCHANGE` broadcast could affect `discover_system_style`.
///
/// Filters out noisy non-appearance broadcasts (e.g. `Environment`, `Policy`, `intl`, `Devices`)
/// to avoid running `reg query` subprocesses synchronously on the UI thread. Accepts:
/// - Known theme sections in `lParam` (such as `"ImmersiveColorSet"` for dark-mode/accent changes).
/// - Non-zero `wParam` (`SystemParametersInfo` `SPI_*` actions).
/// - Ambiguous broadcasts where `wParam == 0` and `lParam` is null.
unsafe fn settingchange_touches_appearance(wparam: dlopen::WPARAM, lparam: dlopen::LPARAM) -> bool {
    if wparam != 0 {
        return true;
    }
    if lparam == 0 {
        return true;
    }
    // `lParam` is a NUL-terminated UTF-16 string. Bounded so a non-string
    // lParam (a caller that passed a raw value with wParam 0) cannot walk off
    // into unmapped memory looking for a terminator that is not there.
    const MAX_SECTION_LEN: usize = 64;
    let mut section = [0u16; MAX_SECTION_LEN];
    let ptr = lparam as *const u16;
    let mut len = 0usize;
    while len < MAX_SECTION_LEN {
        let ch = *ptr.add(len);
        if ch == 0 {
            break;
        }
        section[len] = ch;
        len += 1;
    }
    let name = String::from_utf16_lossy(&section[..len]);
    matches!(
        name.as_str(),
        "ImmersiveColorSet" | "WindowsThemeElement" | "WindowMetrics"
    )
}

/// The buttons that a mouse message names as held (`MK_LBUTTON`, `MK_RBUTTON`, `MK_MBUTTON` in its `wParam`).
const fn held_buttons(wparam: dlopen::WPARAM) -> azul_core::events::MouseButtonState {
    azul_core::events::MouseButtonState {
        left_down: wparam & 0x0001 != 0,
        right_down: wparam & 0x0002 != 0,
        middle_down: wparam & 0x0010 != 0,
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: dlopen::WPARAM,
    lparam: dlopen::LPARAM,
) -> dlopen::LRESULT {
    // Message constants
    const WM_NCCREATE: u32 = 0x0081;
    const WM_NCDESTROY: u32 = 0x0082;
    const WM_CREATE: u32 = 0x0001;
    const WM_DESTROY: u32 = 0x0002;
    const WM_PAINT: u32 = 0x000F;
    const WM_CLOSE: u32 = 0x0010;
    const WM_QUERYENDSESSION: u32 = 0x0011;
    const WM_ENDSESSION: u32 = 0x0016;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_SIZE: u32 = 0x0005;
    const WM_MOVE: u32 = 0x0003;
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_RBUTTONDOWN: u32 = 0x0204;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_MBUTTONDOWN: u32 = 0x0207;
    const WM_MBUTTONUP: u32 = 0x0208;
    const WM_DEVICECHANGE: u32 = 0x0219;
    const WM_GESTURE: u32 = 0x0119;
    const WM_APPCOMMAND: u32 = 0x0319;
    const WM_XBUTTONDOWN: u32 = 0x020B;
    const WM_XBUTTONUP: u32 = 0x020C;
    const WM_ENTERSIZEMOVE: u32 = 0x0231;
    const WM_EXITSIZEMOVE: u32 = 0x0232;
    const WM_NCCALCSIZE: u32 = 0x0083;
    const WM_NCHITTEST: u32 = 0x0084;
    const WM_MOUSEWHEEL: u32 = 0x020A;
    const WM_APP_FRAME_READY_LOCAL: u32 = WM_APP_FRAME_READY;
    const WM_APP_SHOW_PENDING_MENU_LOCAL: u32 = WM_APP_SHOW_PENDING_MENU;
    const WM_MOUSEHWHEEL: u32 = 0x020E;
    const WM_INPUT: u32 = 0x00FF;
    const WM_GETMINMAXINFO: u32 = 0x0024;
    const WM_SETTINGCHANGE: u32 = 0x001A;
    const WM_THEMECHANGED: u32 = 0x031A;
    const WM_SYSCOLORCHANGE: u32 = 0x0015;
    const WM_SETCURSOR: u32 = 0x0020;
    const HTCLIENT: isize = 1;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_KEYUP: u32 = 0x0101;
    const WM_CHAR: u32 = 0x0102;
    const WM_SYSKEYDOWN: u32 = 0x0104;
    const WM_SYSKEYUP: u32 = 0x0105;
    const WM_SYSCHAR: u32 = 0x0106;
    const WM_SETFOCUS: u32 = 0x0007;
    const WM_KILLFOCUS: u32 = 0x0008;
    const WM_TIMER: u32 = 0x0113;
    const WM_COMMAND: u32 = 0x0111;
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const WM_DPICHANGED: u32 = 0x02E0;
    const WM_DROPFILES: u32 = 0x0233;
    const WM_DISPLAYCHANGE: u32 = 0x007E;
    const WM_POINTERUPDATE: u32 = 0x0245;
    const WM_POINTERDOWN: u32 = 0x0246;
    const WM_POINTERUP: u32 = 0x0247;
    const WM_POINTERCAPTURECHANGED: u32 = 0x024C;
    const WM_CANCELMODE: u32 = 0x001F;
    const WM_CAPTURECHANGED: u32 = 0x0215;

    // IME (Input Method Editor) messages
    const WM_IME_SETCONTEXT: u32 = 0x0281;
    const WM_IME_NOTIFY: u32 = 0x0282;
    const WM_IME_CONTROL: u32 = 0x0283;
    const WM_IME_COMPOSITIONFULL: u32 = 0x0284;
    const WM_IME_SELECT: u32 = 0x0285;
    const WM_IME_CHAR: u32 = 0x0286;
    const WM_IME_REQUEST: u32 = 0x0288;
    const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
    const WM_IME_COMPOSITION: u32 = 0x010F;
    const WM_IME_ENDCOMPOSITION: u32 = 0x010E;

    const GWLP_USERDATA: i32 = -21;
    const WHEEL_DELTA: i32 = 120;

    // For WM_NCCREATE, we need to load Win32 libraries temporarily just to set up window
    if msg == WM_NCCREATE {
        let win32 = match dlopen::Win32Libraries::load() {
            Ok(w) => w,
            Err(_) => return default_window_proc(hwnd, msg, wparam, lparam),
        };

        #[repr(C)]
        struct CREATESTRUCTW {
            lpCreateParams: *mut core::ffi::c_void,
            hInstance: HINSTANCE,
            hMenu: dlopen::HMENU,
            hwndParent: HWND,
            cy: i32,
            cx: i32,
            y: i32,
            x: i32,
            style: i32,
            lpszName: *const u16,
            lpszClass: *const u16,
            dwExStyle: u32,
        }

        let dpi = DpiFunctions::init();
        dpi.enable_non_client_dpi_scaling(hwnd as *mut _);

        let createstruct = lparam as *mut CREATESTRUCTW;
        let data_ptr = (*createstruct).lpCreateParams;
        (win32.user32.SetWindowLongPtrW)(hwnd, GWLP_USERDATA, data_ptr as isize);

        CACHED_GET_WINDOW_LONG_PTR_W.store(
            win32.user32.GetWindowLongPtrW as *mut core::ffi::c_void,
            std::sync::atomic::Ordering::Release,
        );
        CACHED_DEF_WINDOW_PROC_W.store(
            win32.user32.DefWindowProcW as *mut core::ffi::c_void,
            std::sync::atomic::Ordering::Release,
        );

        return (win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam);
    }

    // Use function pointers cached in `WM_NCCREATE` to avoid `Win32Libraries::load()` on every
    // high-frequency window message.
    let get_wlp = CACHED_GET_WINDOW_LONG_PTR_W.load(std::sync::atomic::Ordering::Acquire);
    let def_wp = CACHED_DEF_WINDOW_PROC_W.load(std::sync::atomic::Ordering::Acquire);

    if get_wlp.is_null() || def_wp.is_null() {
        return default_window_proc(hwnd, msg, wparam, lparam);
    }

    let get_window_long_ptr_w: unsafe extern "system" fn(HWND, i32) -> isize =
        core::mem::transmute(get_wlp);
    let def_window_proc_w: unsafe extern "system" fn(
        HWND,
        u32,
        dlopen::WPARAM,
        dlopen::LPARAM,
    ) -> dlopen::LRESULT = core::mem::transmute(def_wp);

    let window_ptr = get_window_long_ptr_w(hwnd, GWLP_USERDATA) as *mut Win32Window;

    if window_ptr.is_null() {
        // No user data yet, use default processing
        return def_window_proc_w(hwnd, msg, wparam, lparam);
    }

    let window = &mut *window_ptr;

    // Trace-level raw message log (no-op unless tracing is enabled).
    crate::plog_trace!("[win32 ev] raw {} (0x{:04X})", win32_msg_name(msg), msg);

    // Handle messages
    match msg {
        WM_CREATE => {
            log_debug!(LogCategory::Window, "[Win32] WM_CREATE - Window created");
            0
        }

        WM_DESTROY => {
            log_debug!(LogCategory::Window, "[Win32] WM_DESTROY - Window destroyed");
            // Revoke OLE drop target before the HWND is destroyed (`RevokeDragDrop` needs a live HWND).
            dnd::revoke_drag_drop(hwnd);
            // Fallback GPU teardown when destroyed without `WM_CLOSE`; no-op if already released.
            window.release_gpu_resources();
            // Window destroyed - unregister from global registry
            window.is_open = false;
            // Unregister and defer freeing the boxed `Win32Window` via `queue_window_free` because
            // `WM_DESTROY` runs while the event loop still holds a `&mut Win32Window`.
            if let Some(freed) = registry::unregister_window(hwnd) {
                registry::queue_window_free(freed);
            }
            log_debug!(
                LogCategory::Window,
                "[Win32] Window unregistered, remaining windows: {}",
                registry::window_count()
            );
            0
        }

        WM_NCDESTROY => {
            // Clear `GWLP_USERDATA` on the final message so straggler `SendMessage` calls exit early
            // instead of dereferencing a box reclaimed by `drain_closed_windows`; do not use
            // `window` after this.
            (window.win32.user32.SetWindowLongPtrW)(hwnd, GWLP_USERDATA, 0);
            def_window_proc_w(hwnd, msg, wparam, lparam)
        }

        WM_CLOSE => {
            log_debug!(LogCategory::Window, "[Win32] WM_CLOSE - Close requested");
            window.wm_close_posted = false;
            // Run close callbacks to allow vetoing or restyling (e.g. an unsaved-changes prompt),
            // then route the result so any UI update repaints if the close is cancelled.
            let outcome = window.run_close_protocol("windows.wm_close");
            window.route_main_window_result(hwnd, outcome.result);

            // Check if callback cancelled the close
            if outcome.confirmed {
                // Not cancelled - proceed with close
                window.is_open = false;
                // Release GPU/WebRender resources while the HWND and GL context are still alive.
                window.release_gpu_resources();
                (window.win32.user32.DestroyWindow)(hwnd);
            } else {
                // Callback cancelled close - clear flag and keep window open
                log_debug!(LogCategory::Callbacks, "WM_CLOSE cancelled by callback");
            }

            0
        }

        WM_QUERYENDSESSION => {
            // Run the close protocol for top-level windows before logout/shutdown; an agreeing
            // window stays open until `WM_ENDSESSION` confirms the session is actually ending.
            let window_type = window.common.current_window_state().flags.window_type;
            if !super::common::session_end::asks_before_session_end(window_type) {
                return 1;
            }
            let outcome = window.run_close_protocol("windows.wm_queryendsession");
            window.route_main_window_result(hwnd, outcome.result);
            if outcome.confirmed {
                // Agreed but not closed yet: the flag the protocol left up would close the
                // window in the loop's next turn.
                window
                    .common
                    .update_window_state(event::WindowStateSource::Os, |ws| {
                        ws.flags.close_requested = false;
                    });
                window.discard_input_delta("windows.wm_queryendsession.agreed");
                1
            } else {
                log_debug!(LogCategory::Callbacks, "WM_QUERYENDSESSION held by a callback");
                0
            }
        }

        WM_ENDSESSION => {
            // `wparam` is nonzero when the session really ends: every window agreed (or the
            // user ended it anyway), and the process may be ended any time after this
            // returns. The window closes as after an agreed WM_CLOSE.
            if wparam != 0 && window.is_open {
                window.is_open = false;
                window.release_gpu_resources();
                (window.win32.user32.DestroyWindow)(hwnd);
            }
            0
        }

        WM_ERASEBKGND => {
            // Don't erase background, we'll paint everything
            1
        }

        WM_PAINT => {
            // Validate the update region via `DefWindowProcW` before rendering so any
            // `InvalidateRect` triggered during render/layout stays pending for the next `WM_PAINT`.
            let def_result = (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam);

            // The first frame after a resume shows what the app made of the resume.
            let _ = window.hear_session_changes();

            // Coalesce pending `WM_SIZE` events into one incremental relayout of the existing
            // `StyledDom` at the latest size unless a full regeneration supersedes it.
            if window.common.take_resize_relayout() && !window.common.regeneration_pending() {
                let mut resize_relayout_failed = false;
                let mut debug_messages = None;
                if let Err(e) = window.incremental_relayout_dispatching(
                    crate::desktop::shell2::common::event::IncrementalRelayout::Resize,
                    &mut debug_messages,
                ) {
                    log_error!(
                        LogCategory::Layout,
                        "[Win32] resize fast-path relayout failed: {e} — falling back to a full \
                         regeneration"
                    );
                    resize_relayout_failed = true;
                }
                if resize_relayout_failed {
                    window
                        .common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
                } else {
                    window.common.request_relayout_only();
                }
            }

            let regen_epoch_seen = window.common.regen_epoch();
            let layout_was_regenerated = if window.common.take_relayout_only() {
                // Incremental relayout already ran in the event arm; rebuild/send the WebRender
                // frame and update the CPU hit-tester without calling `layout_callback`.
                window.send_frame_after_incremental_relayout();
                // Retire ONLY the request this frame observed: a lifecycle callback
                // running inside the render above can raise a new one, and a bare
                // `= false` here would erase it.
                window
                    .common
                    .clear_regeneration_unless_reraised(regen_epoch_seen);
                true
            } else if window.common.regeneration_pending() {
                if let Err(e) = window.regenerate_layout() {
                    log_error!(LogCategory::Layout, "Layout regeneration error: {:?}", e);
                }
                // Retire ONLY the request this frame observed: a lifecycle callback
                // running inside the render above can raise a new one, and a bare
                // `= false` here would erase it.
                window
                    .common
                    .clear_regeneration_unless_reraised(regen_epoch_seen);
                true
            } else {
                false
            };

            // Sync IME position across all paint paths (including relayout-only); gated internally
            // on caret/focus identity change.
            window.sync_ime_state();

            match window.render_and_present(layout_was_regenerated) {
                Ok(_) => {}
                Err(e) => {
                    log_error!(LogCategory::Rendering, "Render error: {:?}", e);
                }
            }
            // Update region was validated before rendering above so post-render invalidations stick.
            def_result
        }

        WM_SIZE => {
            // Window resized
            let width = (lparam & 0xFFFF) as u32;
            let height = ((lparam >> 16) & 0xFFFF) as u32;

            // Keep DirectManipulation viewport bounds in sync with client dimensions (skip 0x0 on minimize).
            if width > 0 && height > 0 {
                if let Some(ref dm) = window.direct_manipulation {
                    dm.resize(width as i32, height as i32);
                }
            }

            // `SIZE_MINIMIZED` sends 0x0; record `WindowFrame::Minimized` via the diff pipeline and
            // skip normal resize handling.
            const SIZE_MINIMIZED: usize = 1;
            if (wparam as usize) == SIZE_MINIMIZED {
                use azul_core::window::WindowFrame;
                let prev_snapshot = window.common.current_window_state().clone();
                window.common.update_window_state(
                    crate::desktop::shell2::common::event::WindowStateSource::Os,
                    |ws| ws.flags.frame = WindowFrame::Minimized,
                );
                window.set_previous_window_state(prev_snapshot);
                let r = window.process_window_events(0);
                window.route_main_window_result(hwnd, r);
                return 0;
            }

            if width > 0 && height > 0 {
                use azul_core::{geom::PhysicalSizeU32, window::WindowSize};

                // Resize census, matching the Wayland/X11 configure traces. A
                // drag delivers one WM_SIZE per frame, so per-event work runs at
                // frame rate — count them and time what they cause.
                crate::log_debug!(
                    LogCategory::Window,
                    "[Win32 WM_SIZE] #{} phys {}x{} wparam={}",
                    WM_SIZE_SEEN.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1,
                    width,
                    height,
                    wparam as usize
                );

                let physical_size = PhysicalSizeU32::new(width, height);
                let dpi = window.common.current_window_state().size.dpi;
                let hidpi_factor = dpi as f32 / 96.0;
                let logical_size = physical_size.to_logical(hidpi_factor);

                // Store old context for comparison
                let old_context = window.dynamic_selector_context.clone();

                // Update dynamic selector context with new viewport dimensions
                window.dynamic_selector_context.viewport_width = logical_size.width;
                window.dynamic_selector_context.viewport_height = logical_size.height;
                window.dynamic_selector_context.orientation =
                    if logical_size.width > logical_size.height {
                        azul_css::dynamic_selector::OrientationType::Landscape
                    } else {
                        azul_css::dynamic_selector::OrientationType::Portrait
                    };

                // Check if any CSS breakpoints were crossed
                if old_context.viewport_breakpoint_changed(
                    &window.dynamic_selector_context,
                    crate::desktop::shell2::common::CSS_BREAKPOINTS,
                ) {
                    log_debug!(
                        LogCategory::Layout,
                        "[WM_SIZE] Breakpoint crossed: {}x{} -> {}x{}",
                        old_context.viewport_width,
                        old_context.viewport_height,
                        window.dynamic_selector_context.viewport_width,
                        window.dynamic_selector_context.viewport_height
                    );
                }

                // Capture pre-resize state as the event-diff baseline for the pass below.
                let prev_snapshot = window.common.current_window_state().clone();

                // Determine window frame state
                use azul_core::window::WindowFrame;
                let frame = match wparam as u32 {
                    0x0002 => WindowFrame::Maximized, // SIZE_MAXIMIZED
                    0x0001 => WindowFrame::Minimized, // SIZE_MINIMIZED
                    _ => WindowFrame::Normal,         // SIZE_RESTORED
                };

                // Acknowledge OS-reported geometry into the OS-sync baseline (`Source = Os`) so
                // `sync_window_state()` does not echo it back via `SetWindowPos`/`ShowWindow`.
                window.common.update_window_state(
                    crate::desktop::shell2::common::event::WindowStateSource::Os,
                    |ws| {
                        ws.size.dimensions = logical_size;
                        ws.flags.frame = frame;
                    },
                );

                // Update WebRender document view
                use webrender::{
                    api::units::{DeviceIntRect, DeviceIntSize, DevicePixelScale},
                    Transaction as WrTransaction,
                };

                use crate::desktop::wr_translate2::wr_translate_document_id;

                let hidpi_factor = window.common.current_window_state().size.get_hidpi_factor();

                // Update WebRender document view (GPU mode only — CPU mode has no render_api)
                if let (Some(render_api), Some(document_id)) =
                    (window.common.render_api.as_mut(), window.common.document_id)
                {
                    let mut txn = WrTransaction::new();
                    // NOTE: azul_layout outputs coordinates in CSS pixels (logical pixels).
                    txn.set_document_view(
                        DeviceIntRect::from_size(DeviceIntSize::new(width as i32, height as i32)),
                        DevicePixelScale::new(hidpi_factor.inner.get()),
                    );
                    render_api.send_transaction(wr_translate_document_id(document_id), txn);
                }

                // Only trigger full regeneration when a size query or CSS breakpoint/orientation
                // flips; other resize frames coalesce into an incremental relayout in `WM_PAINT`.
                let old_logical = azul_core::geom::LogicalSize::new(
                    old_context.viewport_width,
                    old_context.viewport_height,
                );
                let full = window
                    .common
                    .request_regeneration_for_resize(old_logical, logical_size);
                if full {
                    log_debug!(
                        LogCategory::Layout,
                        "[WM_SIZE] boundary crossed — full regeneration at {}x{}",
                        logical_size.width,
                        logical_size.height
                    );
                }

                // Run the event pass so `WindowResize` fires from the `size.dimensions` delta;
                // `flags.frame` has no `EventType` and is excluded from the unconsumed-delta guard,
                // while still updating state and `os_synced_state` in lockstep.
                window.set_previous_window_state(prev_snapshot);
                let r = window.process_window_events(0);
                window.route_main_window_result(hwnd, r);

                // Request redraw (WM_PAINT consumes whichever path was chosen)
                (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
            }

            0
        }

        WM_MOVE => {
            // Update `position` from `GetWindowRect` (frame origin, matching `SetWindowPos`) rather
            // than `WM_MOVE`'s client-area `lParam`, falling back to `lParam` on failure.
            let (x, y) = {
                let mut rect = dlopen::RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if unsafe { (window.win32.user32.GetWindowRect)(hwnd, &mut rect) } != 0 {
                    (rect.left, rect.top)
                } else {
                    (
                        (lparam & 0xFFFF) as i16 as i32,
                        ((lparam >> 16) & 0xFFFF) as i16 as i32,
                    )
                }
            };
            let pos = azul_core::window::WindowPosition::Initialized(
                azul_core::geom::PhysicalPositionI32::new(x, y),
            );
            // Capture pre-move state as the event-diff baseline for the pass below.
            let prev_snapshot = window.common.current_window_state().clone();
            // Acknowledge OS-reported position into the OS-sync baseline (`Source = Os`) so
            // `sync_window_state()` does not echo it back.
            window.common.update_window_state(
                crate::desktop::shell2::common::event::WindowStateSource::Os,
                |ws| ws.position = pos,
            );

            // A move can land on a monitor with a different stripe order.
            #[cfg(feature = "cpurender")]
            window.sync_panel_subpixel_order(false);

            // Detect which monitor the window is on via MonitorFromWindow
            // This updates monitor_id so that DPI/MonitorChanged events can fire
            {
                use dlopen::{MONITORINFOEXW, MONITOR_DEFAULTTONEAREST};
                let hmonitor = unsafe {
                    (window.win32.user32.MonitorFromWindow)(hwnd, MONITOR_DEFAULTTONEAREST)
                };
                if !hmonitor.is_null() {
                    let mut mi = MONITORINFOEXW {
                        cbSize: core::mem::size_of::<MONITORINFOEXW>() as u32,
                        rcMonitor: dlopen::RECT::default(),
                        rcWork: dlopen::RECT::default(),
                        dwFlags: 0,
                        szDevice: [0u16; 32],
                    };
                    if unsafe { (window.win32.user32.GetMonitorInfoW)(hmonitor, &mut mi) } != 0 {
                        // Find matching monitor in cache by position
                        let found = window.common.layout_window.as_ref().and_then(|lw| {
                            let guard = lw.monitors.lock().ok()?;
                            guard
                                .as_ref()
                                .iter()
                                .find(|m| {
                                    m.position.x == mi.rcMonitor.left as isize
                                        && m.position.y == mi.rcMonitor.top as isize
                                })
                                .map(|m| m.monitor_id.index as u32)
                        });
                        if let Some(index) = found {
                            // Acknowledge OS-reported `monitor_id` through the same `Os` baseline.
                            window.common.update_window_state(
                                crate::desktop::shell2::common::event::WindowStateSource::Os,
                                |ws| {
                                    ws.monitor_id = azul_css::corety::OptionU32::Some(index);
                                },
                            );
                        }
                    }
                }
            }

            let monitor_id = window.common.current_window_state().monitor_id;
            if let Some(ref mut lw) = window.common.layout_window {
                lw.current_window_state.position = pos;
                lw.current_window_state.monitor_id = monitor_id;
            }

            // Dispatch `WindowMove`/`WindowMonitorChanged` immediately; the OS-sync baseline
            // prevents echoing an OS-equal position back via `sync_window_state()`.
            window.set_previous_window_state(prev_snapshot);
            let r = window.process_window_events(0);
            window.route_main_window_result(hwnd, r);
            move_attached_dialogs(hwnd);

            0
        }

        WM_MOUSEMOVE => {
            // Mouse moved - similar to macOS handle_mouse_move
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            // The message names the buttons that are held. A window without the keyboard focus (a list of a field) hears in no
            // other way that the person switched away with a button down.
            let known = window
                .common
                .current_window_state()
                .mouse_state
                .button_state();
            if first_finger::a_button_was_lost(known, held_buttons(wparam)) {
                window.let_go_of_the_lost_button(hwnd, "windows.wm_mousemove.lost_button");
            }

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // A held scrollbar thumb takes the move (not part of the normal
            // event system); the shared helper records the cursor and swallows
            // the delta.
            if let Some(r) = PlatformWindow::route_pointer_move(
                &mut *window,
                logical_pos,
                "windows.wm_mousemove.scrollbar_drag",
            ) {
                // Route scrollbar drag result so `ShouldReRenderCurrentWindow` invalidates immediately.
                window.route_main_window_result(hwnd, r);
                return 0;
            }

            // Save previous state before making changes
            window.snapshot_window_state_baseline("windows.wm_mousemove");

            // Classify pointer source (mouse vs. pen/touch-synthesized) from masked
            // `GetMessageExtraInfo` signature (low bits hold per-contact IDs).
            {
                let extra = unsafe { (window.win32.user32.GetMessageExtraInfo)() } as usize;
                window.common.mouse_state_mut().pointer_source =
                    crate::desktop::shell2::common::event::win32_pointer_source_from_extra_info(
                        extra,
                    );
            }
            // Stamp `pointer_device_id` from the preceding raw mouse input on motion events.
            {
                let device = window.last_raw_mouse_device;
                window.common.mouse_state_mut().pointer_device_id = device;
            }

            // Update mouse state
            window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);

            // Record input sample for gesture detection (movement during button press)
            let button_state = if window.common.current_window_state().mouse_state.left_down {
                BUTTON_STATE_LEFT
            } else {
                BUTTON_STATE_NONE
            };

            // Use GetCursorPos for accurate screen-absolute position (physical pixels → logical)
            let screen_pos = {
                let mut pt = dlopen::POINT { x: 0, y: 0 };
                unsafe {
                    (window.win32.user32.GetCursorPos)(&mut pt);
                }
                let hf = hidpi_factor;
                azul_core::geom::LogicalPosition::new(pt.x as f32 / hf, pt.y as f32 / hf)
            };
            window.record_mouse_sample(logical_pos, button_state, false, false, screen_pos);

            // Resolve hit-test via the shared CPU hit-tester for all render modes (pushed once below).
            let hit_test = window.common.perform_hit_test(logical_pos);

            // Update hit test (GPU mode only — CPU mode handled above)
            if let Some(ref mut layout_window) = window.common.layout_window {
                {
                    layout_window
                        .hover_manager
                        .push_hit_test(InputPointId::Mouse, hit_test.clone());

                    // Update CSS cursor before callbacks so callbacks can override it.
                    let cursor_type_hit_test =
                        layout_window.compute_cursor_type_hit_test(&hit_test);
                    let new_cursor_type = cursor_type_hit_test.cursor_icon;
                    let new = OptionMouseCursorType::Some(new_cursor_type);

                    // Update cursor type if changed
                    if window
                        .common
                        .current_window_state()
                        .mouse_state
                        .mouse_cursor_type
                        != new
                    {
                        window.common.mouse_state_mut().mouse_cursor_type = new;
                        window.set_cursor(new_cursor_type);
                    }
                }
            }

            // V2 system will detect MouseOver/MouseEnter/MouseLeave/Drag from state diff
            let result = window.process_window_events(0);

            // Request WM_MOUSELEAVE notification
            window.arm_mouse_leave();

            // Request redraw if needed
            window.route_main_window_result(hwnd, result);

            0
        }

        WM_MOUSELEAVE => {
            // Ignore `WM_MOUSELEAVE` while mouse capture is held (drags extending outside the
            // client area are still active); `WM_LBUTTONUP` re-arms `TME_LEAVE` after `ReleaseCapture`.
            if (window.win32.user32.GetCapture)() == hwnd {
                return 0;
            }

            // Save previous state
            window.snapshot_window_state_baseline("windows.wm_mouseleave");

            // Get last known position, or default
            let last_pos = match window
                .common
                .current_window_state()
                .mouse_state
                .cursor_position
            {
                CursorPosition::InWindow(pos) => pos,
                CursorPosition::OutOfWindow(pos) => pos,
                CursorPosition::Uninitialized => LogicalPosition::new(0.0, 0.0),
            };

            // Clear mouse position (mouse is outside window)
            use azul_core::{geom::LogicalPosition, window::CursorPosition};
            window.common.mouse_state_mut().cursor_position = CursorPosition::OutOfWindow(last_pos);

            // Push an empty hit-test on leave so hover state clears and `MouseLeave` fires.
            if let Some(ref mut layout_window) = window.common.layout_window {
                layout_window.hover_manager.push_hit_test(
                    InputPointId::Mouse,
                    azul_core::hit_test::FullHitTest::empty(None),
                );
            }

            // Process events - this will trigger MouseLeave callbacks
            let result = window.process_window_events(0);

            // Request redraw if needed to clear hover states
            window.route_main_window_result(hwnd, result);

            0
        }

        WM_POINTERCAPTURECHANGED => {
            // The system gave the finger to somebody else (DirectManipulation, for a pan). No `WM_POINTERUP` follows. The button
            // stays: a release that does not come is seen at the next `WM_MOUSEMOVE`.
            let result = first_finger::the_finger_is_lost(&mut *window, (wparam & 0xFFFF) as u64);
            window.route_main_window_result(hwnd, result);
            def_window_proc_w(hwnd, msg, wparam, lparam)
        }
        WM_POINTERDOWN | WM_POINTERUPDATE => {
            // Touch + pen (Win8+). Promoted WM_MOUSE messages still drive
            // cursor/click; this adds pressure/tilt + multi-touch state.
            const POINTER_MESSAGE_FLAG_PRIMARY: usize = 0x2000;
            let pointer_id = (wparam & 0xFFFF) as u32;
            if msg == WM_POINTERDOWN && window.is_a_finger(pointer_id) {
                let landing = if (wparam >> 16) & POINTER_MESSAGE_FLAG_PRIMARY != 0 {
                    first_finger::Landing::First
                } else {
                    first_finger::Landing::Another
                };
                let result =
                    first_finger::lost_fingers_end(&mut *window, pointer_id as u64, landing);
                window.route_main_window_result(hwnd, result);
            }
            // Pass new contact to DirectManipulation on pointer down so gesture recognition starts.
            if msg == WM_POINTERDOWN {
                if let Some(ref dm) = window.direct_manipulation {
                    dm.set_contact(pointer_id);
                }
            }
            // Capture active pointer ID for pen haptics (`PenDevice::GetFromPointerId` only
            // resolves while the pen is in range).
            crate::desktop::extra::haptics::windows::note_pen_pointer(pointer_id);
            let phase = if msg == WM_POINTERDOWN {
                TouchPhase::Began
            } else {
                TouchPhase::Moved
            };
            window.feed_pointer_and_dispatch(hwnd, pointer_id, phase);
            def_window_proc_w(hwnd, msg, wparam, lparam)
        }
        WM_POINTERUP => {
            const POINTER_MESSAGE_FLAG_PRIMARY: usize = 0x2000;
            const POINTER_MESSAGE_FLAG_CANCELED: usize = 0x8000;
            let pointer_id = (wparam & 0xFFFF) as u32;
            let flags = wparam >> 16;
            // The system called the touch off (a palm, a gesture of its own).
            let called_off = flags & POINTER_MESSAGE_FLAG_CANCELED != 0;
            let phase = if called_off {
                TouchPhase::Cancelled
            } else {
                TouchPhase::Ended
            };
            window.feed_pointer_and_dispatch(hwnd, pointer_id, phase);
            // The mouse it makes is of the primary finger: that one clicks and drops nothing, whether `WM_LBUTTONUP` still comes
            // or not.
            let source = window
                .common
                .current_window_state()
                .mouse_state
                .pointer_source;
            if called_off
                && flags & POINTER_MESSAGE_FLAG_PRIMARY != 0
                && source == azul_core::events::PointerSource::Touchscreen
            {
                window.let_go_of_the_lost_button(hwnd, "windows.wm_pointerup.called_off");
            }
            def_window_proc_w(hwnd, msg, wparam, lparam)
        }

        WM_CANCELMODE => {
            // A dialog came up, or this window was switched off: the release of a held button does not come here any more.
            window.let_go_of_the_lost_button(hwnd, "windows.wm_cancelmode");
            // It lets go of the capture.
            def_window_proc_w(hwnd, msg, wparam, lparam)
        }

        WM_CAPTURECHANGED => {
            // `lparam` is the window that has the mouse now. None, or this one: that is a `ReleaseCapture` or a `SetCapture` of
            // our own, which comes in the middle of a handler, and nothing is lost.
            if lparam != 0 && lparam != hwnd as dlopen::LPARAM {
                window.let_go_of_the_lost_button(hwnd, "windows.wm_capturechanged");
            }
            0
        }

        WM_LBUTTONDOWN => {
            // Left mouse button down - similar to macOS handle_mouse_down
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // Start native OS resize loop via `WM_NCLBUTTONDOWN` when pressing a frameless CSD border.
            if window.common.current_window_state().flags.decorations
                == azul_core::window::WindowDecorations::None
            {
                use crate::desktop::shell2::common::event::{
                    csd_resize_edge_at, CsdResizeEdge, CSD_RESIZE_BAND_PX,
                };
                let size = window.common.current_window_state().size.dimensions;
                if let Some(edge) = csd_resize_edge_at(logical_pos, size, CSD_RESIZE_BAND_PX) {
                    const WM_NCLBUTTONDOWN: u32 = 0x00A1;
                    let ht: usize = match edge {
                        CsdResizeEdge::Left => 10,        // HTLEFT
                        CsdResizeEdge::Right => 11,       // HTRIGHT
                        CsdResizeEdge::Top => 12,         // HTTOP
                        CsdResizeEdge::TopLeft => 13,     // HTTOPLEFT
                        CsdResizeEdge::TopRight => 14,    // HTTOPRIGHT
                        CsdResizeEdge::Bottom => 15,      // HTBOTTOM
                        CsdResizeEdge::BottomLeft => 16,  // HTBOTTOMLEFT
                        CsdResizeEdge::BottomRight => 17, // HTBOTTOMRIGHT
                    };
                    unsafe {
                        (window.win32.user32.ReleaseCapture)();
                        // `WM_NCLBUTTONDOWN` takes screen coordinates (`WM_LBUTTONDOWN` is client-relative).
                        let mut pt = dlopen::POINT { x: 0, y: 0 };
                        (window.win32.user32.GetCursorPos)(&mut pt);
                        let screen_lparam = (((pt.y as u16 as usize) << 16)
                            | (pt.x as u16 as usize))
                            as dlopen::LPARAM;
                        (window.win32.user32.SendMessageW)(
                            hwnd,
                            WM_NCLBUTTONDOWN,
                            ht as dlopen::WPARAM,
                            screen_lparam,
                        );
                    }
                    return 0;
                }
            }

            // Route press to scrollbars first; scrollbar presses are swallowed while the button
            // remains physically held during the drag.
            if let Some(r) = PlatformWindow::route_pointer_press(
                &mut *window,
                logical_pos,
                azul_core::events::MouseButton::Left,
                "windows.wm_lbuttondown.scrollbar_click",
            ) {
                // Capture mouse so thumb drags leaving the client area still receive `WM_MOUSEMOVE`,
                // and route the result so track-click jumps repaint immediately.
                unsafe {
                    (window.win32.user32.SetCapture)(hwnd);
                }
                window.route_main_window_result(hwnd, r);
                return 0;
            }

            // Save previous state before making changes
            window.snapshot_window_state_baseline("windows.wm_lbuttondown");

            // Update mouse state
            window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);
            window.common.mouse_state_mut().left_down = true;

            // Record input sample for gesture detection (button down starts new session)
            // Use GetCursorPos for accurate screen-absolute position (physical pixels → logical)
            let screen_pos = {
                let mut pt = dlopen::POINT { x: 0, y: 0 };
                unsafe {
                    (window.win32.user32.GetCursorPos)(&mut pt);
                }
                let hf = hidpi_factor;
                azul_core::geom::LogicalPosition::new(pt.x as f32 / hf, pt.y as f32 / hf)
            };
            window.record_mouse_sample(logical_pos, BUTTON_STATE_LEFT, true, false, screen_pos);

            // Resolve hit-test via the shared CPU hit-tester for all render modes (pushed once below).
            let hit_test = window.common.perform_hit_test(logical_pos);

            // Update hit test (GPU mode only — CPU mode handled above)
            if let Some(ref mut layout_window) = window.common.layout_window {
                {
                    layout_window
                        .hover_manager
                        .push_hit_test(InputPointId::Mouse, hit_test);
                }
            }

            // Capture mouse
            (window.win32.user32.SetCapture)(hwnd);

            // V2 system will detect MouseDown event
            let result = window.process_window_events(0);

            // Request redraw if needed
            window.route_main_window_result(hwnd, result);

            0
        }

        WM_LBUTTONUP => {
            // Left mouse button up - similar to macOS handle_mouse_up
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // End any active scrollbar drag before state changes; also clears the latched button state.
            let scrollbar_release = PlatformWindow::end_scrollbar_drag(
                &mut *window,
                logical_pos,
                azul_core::events::MouseButton::Left,
                "windows.wm_lbuttonup.scrollbar_drag",
            );
            if scrollbar_release.is_some() {
                unsafe {
                    (window.win32.user32.ReleaseCapture)();
                }
                // Re-arm the leave notification the capture suppressed: if the
                // thumb drag ended outside the client area, Win32 posts
                // WM_MOUSELEAVE right away and the hover state is cleaned up.
                window.arm_mouse_leave();
                return 0;
            }

            // Save previous state before making changes
            window.snapshot_window_state_baseline("windows.wm_lbuttonup");

            // Update mouse state
            window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);
            window.common.mouse_state_mut().left_down = false;

            // Record input sample for gesture detection (button up ends session)
            // Use GetCursorPos for accurate screen-absolute position (physical pixels → logical)
            let screen_pos = {
                let mut pt = dlopen::POINT { x: 0, y: 0 };
                unsafe {
                    (window.win32.user32.GetCursorPos)(&mut pt);
                }
                let hf = hidpi_factor;
                azul_core::geom::LogicalPosition::new(pt.x as f32 / hf, pt.y as f32 / hf)
            };
            window.record_mouse_sample(logical_pos, BUTTON_STATE_NONE, false, true, screen_pos);

            // Resolve hit-test via the shared CPU hit-tester for all render modes (pushed once below).
            let hit_test = window.common.perform_hit_test(logical_pos);

            // Update hit test (GPU mode only — CPU mode handled above)
            if let Some(ref mut layout_window) = window.common.layout_window {
                {
                    layout_window
                        .hover_manager
                        .push_hit_test(InputPointId::Mouse, hit_test);
                }
            }

            // Release mouse capture
            (window.win32.user32.ReleaseCapture)();
            // Re-arm the leave notification the capture suppressed: a
            // selection drag that ended outside the client area gets its
            // WM_MOUSELEAVE now instead of never.
            window.arm_mouse_leave();

            // V2 system will detect MouseUp event
            let result = window.process_window_events(0);

            // Request redraw if needed
            window.route_main_window_result(hwnd, result);

            0
        }

        WM_RBUTTONDOWN => {
            // Right mouse button down
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // Save previous state before making changes
            window.snapshot_window_state_baseline("windows.wm_rbuttondown");

            // Update mouse state
            window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);
            window.common.mouse_state_mut().right_down = true;

            // Resolve hit-test via the shared CPU hit-tester for all render modes (pushed once below).
            let hit_test = window.common.perform_hit_test(logical_pos);

            // Update hit test (GPU mode only — CPU mode handled above)
            if let Some(ref mut layout_window) = window.common.layout_window {
                {
                    layout_window
                        .hover_manager
                        .push_hit_test(InputPointId::Mouse, hit_test);
                }
            }

            // V2 system will detect MouseDown event
            let result = window.process_window_events(0);

            // Request redraw if needed
            window.route_main_window_result(hwnd, result);

            0
        }

        WM_RBUTTONUP => {
            // Right mouse button up - with context menu support
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // Save previous state before making changes
            window.snapshot_window_state_baseline("windows.wm_rbuttonup");

            // Update mouse state
            window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);
            window.common.mouse_state_mut().right_down = false;

            // Resolve hit-test via the shared CPU hit-tester for all render modes (pushed once below).
            let hit_test = window.common.perform_hit_test(logical_pos);

            // Update hit test (GPU mode only — CPU mode handled above)
            if let Some(ref mut layout_window) = window.common.layout_window {
                {
                    layout_window
                        .hover_manager
                        .push_hit_test(InputPointId::Mouse, hit_test);
                }
            }

            // Park any context menu before running the event pass so `MouseUp(Right)` and
            // `ContextMenu` callbacks still receive the `right_down` release transition.
            let _showed_context_menu = window.try_show_context_menu(x, y);

            // V2 system will detect MouseUp event
            let result = window.process_window_events(0);

            // Request redraw if needed
            window.route_main_window_result(hwnd, result);

            0
        }
        WM_MBUTTONDOWN => {
            // Middle mouse button down
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // Save previous state
            window.snapshot_window_state_baseline("windows.wm_mbuttondown");

            // Update mouse state
            window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);
            window.common.mouse_state_mut().middle_down = true;

            // V2 system will detect MouseDown event
            let result = window.process_window_events(0);

            window.route_main_window_result(hwnd, result);

            0
        }

        WM_MBUTTONUP => {
            // Middle mouse button up
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // Save previous state
            window.snapshot_window_state_baseline("windows.wm_mbuttonup");

            // Update mouse state
            window.common.mouse_state_mut().cursor_position = CursorPosition::InWindow(logical_pos);
            window.common.mouse_state_mut().middle_down = false;

            // V2 system will detect MouseUp event
            let result = window.process_window_events(0);

            window.route_main_window_result(hwnd, result);

            0
        }

        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            // Mouse buttons 4/5 (Back/Forward): button ID is in the high word of `wParam`, and
            // `WM_XBUTTON*` expects `TRUE` (`1`) rather than `0` when handled.
            let is_down = msg == WM_XBUTTONDOWN;
            let button = match crate::desktop::shell2::common::event::win32_xbutton_to_mouse_button(
                wparam,
            ) {
                Some(button) => button,
                None => return 1,
            };

            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;

            use azul_core::geom::LogicalPosition;

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // Save previous state
            window.snapshot_window_state_baseline(if is_down {
                "windows.wm_xbuttondown"
            } else {
                "windows.wm_xbuttonup"
            });

            // Record buttons 4/5 in `MouseState.other_down` so Back/Forward callbacks fire.
            crate::desktop::shell2::common::event::apply_pointer_button_state(
                window.common.mouse_state_mut(),
                logical_pos,
                button,
                is_down,
            );

            let result = window.process_window_events(0);

            window.route_main_window_result(hwnd, result);

            1
        }

        WM_ENTERSIZEMOVE => {
            // Start the modal-loop timer so `WM_TIMER` pumps pending creates, a11y, and
            // cross-window updates while USER32 owns the size/move loop.
            window.start_modal_loop_pump();
            0
        }

        WM_EXITSIZEMOVE => {
            // The outer loop is about to get control back, so the stand-in
            // timer must go — leaving it armed would run the sweep twice per
            // frame forever after the first resize.
            window.stop_modal_loop_pump();
            // The loop ate the button-up that ended it; release what is
            // latched (see the method for the symptom).
            window.release_buttons_swallowed_by_modal_loop(hwnd);
            0
        }

        WM_NCCALCSIZE => {
            // Frameless windows hand the frame's area to the client here;
            // everything else keeps DefWindowProc's answer.
            match window.handle_nccalcsize(hwnd, wparam, lparam) {
                Some(r) => r,
                None => def_window_proc_w(hwnd, msg, wparam, lparam),
            }
        }

        WM_NCHITTEST => {
            // Frameless windows: resize band or client, never `HTCAPTION`
            // from the style (see `handle_nchittest`).
            match window.handle_nchittest(hwnd, lparam) {
                Some(r) => r,
                None => def_window_proc_w(hwnd, msg, wparam, lparam),
            }
        }

        WM_INPUT => {
            // Process generic HID reports unconditionally (no desktop pointer position) and feed
            // relative raw mouse motion only while pointer-locked to avoid leaking global cursor input.
            let hid = window.common.undo_manager.services().hid.clone();
            crate::desktop::extra::hid::windows::handle_wm_input(&window.win32.user32, &hid, lparam);

            let locked = window
                .common
                .current_window_state()
                .mouse_state
                .is_cursor_locked;
            unsafe {
                let mut data = core::mem::zeroed::<dlopen::RAWINPUTMOUSE>();
                let mut size = core::mem::size_of::<dlopen::RAWINPUTMOUSE>() as u32;
                // `GetRawInputData` returns byte count or `u32::MAX` on error (not a `BOOL`).
                let written = (window.win32.user32.GetRawInputData)(
                    lparam,
                    dlopen::RID_INPUT,
                    (&raw mut data).cast(),
                    &mut size,
                    core::mem::size_of::<dlopen::RAWINPUTHEADER>() as u32,
                );
                if written != u32::MAX && data.header.dwType == dlopen::RIM_TYPEMOUSE {
                    // Record the physical mouse device handle even when unlocked; only motion
                    // deltas are gated by pointer lock.
                    window.last_raw_mouse_device = data.header.hDevice as u64;

                    // Skip devices (RDP, tablets, KVMs) that report absolute positions rather than deltas.
                    let absolute = (data.mouse.usFlags & dlopen::MOUSE_MOVE_ABSOLUTE) != 0;
                    let dx = data.mouse.lLastX;
                    let dy = data.mouse.lLastY;
                    if locked && !absolute && (dx != 0 || dy != 0) {
                        if let Some(lw) = window.common.layout_window.as_mut() {
                            // `hDevice` distinguishes physical mice, the
                            // same role X11's `sourceid` plays.
                            lw.device_event_manager.note_raw_motion(
                                f64::from(dx),
                                f64::from(dy),
                                data.header.hDevice as u64,
                            );
                        }
                    }
                }
            }
            if locked {
                let result = window.process_window_events(0);
                window.route_main_window_result(hwnd, result);
            }
            // WM_INPUT must reach DefWindowProc so the system can clean up the
            // raw-input buffer for this message.
            unsafe { (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam) }
        }

        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            // Handle vertical (`WM_MOUSEWHEEL`) and horizontal (`WM_MOUSEHWHEEL`) wheel input.
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            // Raw amount; direction sign is applied centrally in ScrollManager
            // (natural-scroll flag), not hardcoded here.
            let scroll_amount = delta as f32 / WHEEL_DELTA as f32;
            let horizontal = msg == WM_MOUSEHWHEEL;

            // Scale wheel notch distance from `SystemStyle.input.wheel_scroll_lines` (0 disables
            // wheel scrolling via `px_per_notch > 0.0`).
            let wheel_lines = window.common.system_style.input.wheel_scroll_lines;
            let dims = window.common.current_window_state().size.dimensions;
            let px_per_notch = crate::desktop::shell2::common::event::win32_wheel_pixels_per_notch(
                wheel_lines,
                if horizontal { dims.width } else { dims.height },
            );

            // Convert `WM_MOUSE*WHEEL` screen coordinates in `lParam` to client space before hit-testing.
            let mut wheel_pt = dlopen::POINT {
                x: (lparam & 0xFFFF) as i16 as i32,
                y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
            };
            unsafe {
                (window.win32.user32.ScreenToClient)(hwnd, &mut wheel_pt);
            }
            let (x, y) = (wheel_pt.x, wheel_pt.y);

            use azul_core::{geom::LogicalPosition, window::CursorPosition};

            let hidpi_factor = azul_layout::window::present_geometry::frame_dpi_factor(
                window.common.current_window_state().size.dpi,
            );
            let logical_pos = LogicalPosition::new(
                x as f32 / hidpi_factor,
                y as f32 / hidpi_factor,
            );

            // Save previous state
            window.snapshot_window_state_baseline("windows.wm_mousewheel");

            // Refresh the shared CPU hit-test at the wheel position before recording the scroll delta.
            let hit_test = window.common.perform_hit_test(logical_pos);
            if let Some(ref mut layout_window) = window.common.layout_window {
                {
                    layout_window
                        .hover_manager
                        .push_hit_test(InputPointId::Mouse, hit_test);
                }
            }

            // Synthesize pinch events from Ctrl+wheel (used by Windows precision touchpads) when
            // `synthesize_pinch_from_ctrl_wheel()` is enabled; the wheel event is still delivered.
            let ctrl_held = {
                let ks = &window.common.current_window_state().keyboard_state;
                ks.ctrl_down()
            };
            if ctrl_held
                && !horizontal
                && delta != 0
                && window.common.app.synthesize_pinch_from_ctrl_wheel()
            {
                use azul_layout::managers::gesture::{DetectedPinch, NativeGestureEvent};
                // One notch is a 10% step, the ratio browsers use for a zoom
                // level. Each notch is a pinch gesture of its own: one update,
                // `began`, its scale measured from 1.0.
                const PINCH_STEP_PER_NOTCH: f32 = 0.1;
                const PINCH_NOMINAL_DISTANCE: f32 = 100.0;
                let scale = 1.0 + scroll_amount * PINCH_STEP_PER_NOTCH;
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.gesture_drag_manager
                        .inject_native_gesture(NativeGestureEvent::Pinch(DetectedPinch {
                            scale,
                            center: logical_pos,
                            initial_distance: PINCH_NOMINAL_DISTANCE,
                            current_distance: PINCH_NOMINAL_DISTANCE * scale,
                            duration_ms: 0,
                            began: true,
                            ended: true,
                        }));
                }
            }

            // Queue scroll input for the physics timer instead of directly setting offsets.
            // The timer will consume these via ScrollInputQueue and push CallbackChange::ScrollTo.
            if delta.abs() > 0 && px_per_notch > 0.0 {
                let mut should_start_timer = false;
                let mut input_queue_clone = None;

                if let Some(ref mut layout_window) = window.common.layout_window {
                    use azul_core::task::Instant;
                    use azul_layout::managers::scroll_state::ScrollInputSource;

                    let now = Instant::from(std::time::Instant::now());

                    if let Some((_dom_id, _node_id, start_timer)) =
                        layout_window.scroll_manager.record_scroll_from_hit_test(
                            // Negate `WM_MOUSEHWHEEL` (MSDN positive = right, Azul positive = left).
                            if horizontal {
                                -scroll_amount * px_per_notch
                            } else {
                                0.0
                            },
                            if horizontal {
                                0.0
                            } else {
                                scroll_amount * px_per_notch
                            },
                            ScrollInputSource::WheelDiscrete,
                            // Default to `MouseWheel` since precision-touchpad wheel fallbacks are
                            // indistinguishable here without DirectManipulation.
                            azul_layout::managers::scroll_state::ScrollInputDevice::MouseWheel,
                            &layout_window.hover_manager,
                            &InputPointId::Mouse,
                            now,
                        )
                    {
                        // Guard against replacing an already-running `SCROLL_MOMENTUM_TIMER_ID`,
                        // which would reset velocity and tick phase mid-gesture.
                        should_start_timer = start_timer
                            && !layout_window
                                .timers
                                .contains_key(&azul_core::task::SCROLL_MOMENTUM_TIMER_ID);
                        if start_timer {
                            input_queue_clone =
                                Some(layout_window.scroll_manager.get_input_queue());
                        }
                    }
                }

                // Start the scroll momentum timer if this is the first input
                if should_start_timer {
                    if let Some(queue) = input_queue_clone {
                        let timer = azul_layout::scroll_timer::create_scroll_physics_timer(
                            queue,
                            window.common.system_style.scroll_physics.clone(),
                            window.common.frame_interval_nanos(),
                        );
                        window.start_timer(azul_core::task::SCROLL_MOMENTUM_TIMER_ID.id, timer);
                    }
                }
            }

            // (hit test already refreshed above, before the delta was recorded)

            // V2 system will detect Scroll event from ScrollManager state
            let result = window.process_window_events(0);

            window.route_main_window_result(hwnd, result);

            0
        }

        WM_KEYDOWN | WM_SYSKEYDOWN => {
            // Key pressed - similar to macOS handle_key_down
            let vk_code = wparam as u32;
            let scan_code = ((lparam >> 16) & 0xFF) as u32;
            let repeat_count = (lparam & 0xFFFF) as u16;
            let is_repeat = repeat_count > 1 || ((lparam >> 30) & 1) == 1; // bit 30 = previous key
                                                                           // state

            // Translate VK to Azul key; still run the pass if `None` so physical scancodes
            // (media/OEM keys) update `pressed_scancodes` and consume the state delta.
            let virtual_key = win_event::vkey_to_winit_vkey(vk_code as i32);

            // Save previous state. For key repeats, clear current_virtual_keycode
            // in the snapshot so the state-diff sees None → Some(key).
            let mut prev_snapshot = window.common.current_window_state().clone();
            if is_repeat {
                prev_snapshot.keyboard_state.current_virtual_keycode =
                    azul_core::window::OptionVirtualKeyCode::None;
            }
            window.set_previous_window_state(prev_snapshot);

            // Update keyboard state
            crate::desktop::shell2::common::event::apply_win32_key_state_change(
                window.common.keyboard_state_mut(),
                virtual_key,
                scan_code,
                true,
            );

            // Read lock toggle states from the low bit of `GetKeyState` (persists after key release).
            let toggled = |vk: i32| ((window.win32.user32.GetKeyState)(vk) & 1) != 0;
            const VK_CAPITAL: i32 = 0x14;
            const VK_NUMLOCK: i32 = 0x90;
            const VK_SCROLL: i32 = 0x91;
            {
                let ks = window.common.keyboard_state_mut();
                // Forward computed repeat flag to callbacks.
                ks.is_repeat = is_repeat;
                ks.locks.caps_lock = toggled(VK_CAPITAL);
                ks.locks.num_lock = toggled(VK_NUMLOCK);
                ks.locks.scroll_lock = toggled(VK_SCROLL);
                // Bit 24 is the extended (`E0`) scancode flag needed to distinguish Enter/Ctrl/arrows
                // from numpad keys.
                let extended = ((lparam >> 24) & 1) != 0;
                ks.current_physical_key = azul_core::window::OptionPhysicalKey::Some(
                    azul_core::window::PhysicalKey::from_windows_scancode(scan_code, extended),
                );
            }

            // V2 system will detect VirtualKeyDown event
            let result = window.process_window_events(0);

            window.route_main_window_result(hwnd, result);

            // Forward `WM_SYSKEYDOWN` to `DefWindowProc` for Alt+F4 (`SC_CLOSE`) and F10/Alt menu
            // mode; swallow plain `WM_KEYDOWN` (`TranslateMessage` still generates `WM_CHAR`).
            if msg == WM_SYSKEYDOWN {
                def_window_proc_w(hwnd, msg, wparam, lparam)
            } else {
                0
            }
        }

        WM_KEYUP | WM_SYSKEYUP => {
            // Key released - similar to macOS handle_key_up
            let vk_code = wparam as u32;
            let scan_code = ((lparam >> 16) & 0xFF) as u32;

            // Translate VK unconditionally so unmapped scancodes pressed on key-down also release.
            let virtual_key = win_event::vkey_to_winit_vkey(vk_code as i32);

            // Save previous state
            window.snapshot_window_state_baseline("windows.wm_keyup");

            // Update keyboard state
            crate::desktop::shell2::common::event::apply_win32_key_state_change(
                window.common.keyboard_state_mut(),
                virtual_key,
                scan_code,
                false,
            );

            // A release is never a repeat; leaving the last keydown's flag set
            // would make every later reader see one. The physical key clears
            // with it, matching `current_virtual_keycode`.
            {
                let ks = window.common.keyboard_state_mut();
                ks.is_repeat = false;
                ks.current_physical_key = azul_core::window::OptionPhysicalKey::None;
            }

            // V2 system will detect VirtualKeyUp event
            let result = window.process_window_events(0);

            window.route_main_window_result(hwnd, result);

            // Same as WM_SYSKEYDOWN: DefWindowProc completes the menu-mode
            // entry a bare Alt press starts (Alt down + up activates the menu
            // bar), so the SYS variant falls through.
            if msg == WM_SYSKEYUP {
                def_window_proc_w(hwnd, msg, wparam, lparam)
            } else {
                0
            }
        }

        WM_SYSCHAR => {
            // Forward Alt+key (`WM_SYSCHAR`) to `DefWindowProc` for system/HMENU mnemonics rather
            // than inserting text; AltGr characters arrive as plain `WM_CHAR`.
            (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
        }

        WM_CHAR => {
            // Character input - for text input
            let char_code = wparam as u32;

            // Pair UTF-16 surrogates via shared `common` helper.
            let char_opt = crate::desktop::shell2::common::event::win32_utf16_stream_char(
                &mut window.high_surrogate,
                char_code,
            );

            // Update keyboard state with character
            if let Some(chr) = char_opt {
                window.snapshot_window_state_baseline("windows.wm_char");

                // Record text input in the TextInputManager
                if let Some(ref mut layout_window) = window.common.layout_window {
                    let text_str = chr.to_string();
                    let _ = layout_window.record_text_input(&text_str);
                }

                // V2 system will detect TextInput event
                let result = window.process_window_events(0);

                window.route_main_window_result(hwnd, result);
            }

            0
        }

        WM_IME_STARTCOMPOSITION => {
            // IME composition started (e.g., user starts typing Japanese)
            // Phase 2: OnCompositionStart callback - sync IME position
            window.sync_ime_position_to_os();

            // Let Windows handle the composition window by default
            (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
        }

        WM_IME_COMPOSITION => {
            // IME composition flags: `GCS_RESULTSTR` (0x0800) commits final text;
            // `GCS_COMPSTR` (0x0008) updates intermediate preedit text.

            const GCS_RESULTSTR: isize = 0x0800;
            const GCS_COMPSTR: isize = 0x0008;

            if lparam & GCS_RESULTSTR != 0 {
                // Final composed string is ready - clear composition preview
                window.ime_composition = None;
                // Clear preedit in cursor manager
                if let Some(ref mut lw) = window.common.layout_window {
                    // Commit the preedit text for `CompositionEnd`; `DefWindowProc` then emits
                    // `WM_IME_CHAR` messages to insert the committed characters via `record_text_input`.
                    let committed = lw
                        .text_edit_manager
                        .preedit_text()
                        .map(String::from)
                        .unwrap_or_default();
                    lw.text_edit_manager.commit_composition(committed);
                    // Restore pre-preedit text cache (applying empty preedit reshapes without it).
                    if let Some((dom_id, node_id)) = lw
                        .text_edit_manager
                        .get_editing_dom_id()
                        .zip(lw.text_edit_manager.get_editing_node_id())
                    {
                        lw.apply_preedit_to_text_cache(dom_id, node_id);
                    }
                }
                // Redraw to clear preedit underline
                (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);

                // Let default processing handle it which will generate WM_IME_CHAR messages
                (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
            } else if lparam & GCS_COMPSTR != 0 {
                // Intermediate composition - extract and store it
                let mut composed = None;
                if let Some(ref imm32) = window.win32.imm32 {
                    unsafe {
                        // Get IME context
                        let himc = (imm32.ImmGetContext)(hwnd);
                        if !himc.is_null() {
                            // Get composition string length
                            let len = (imm32.ImmGetCompositionStringW)(
                                himc,
                                GCS_COMPSTR as u32,
                                ptr::null_mut(),
                                0,
                            );

                            if len > 0 {
                                // Allocate buffer (len is in bytes, need len/2 u16s)
                                let buf_len = (len as usize) / 2;
                                let mut buffer: Vec<u16> = vec![0; buf_len];

                                // Get the actual string
                                let result = (imm32.ImmGetCompositionStringW)(
                                    himc,
                                    GCS_COMPSTR as u32,
                                    buffer.as_mut_ptr() as *mut _,
                                    len as u32,
                                );

                                if result > 0 {
                                    // Convert to String and store
                                    let comp_str = String::from_utf16(&buffer).ok();
                                    window.ime_composition = comp_str.clone();
                                    composed = comp_str;
                                    log_trace!(
                                        LogCategory::Input,
                                        "IME Composition: letters={:?}",
                                        window.ime_composition.as_ref().map(|composed| composed.chars().count())
                                    );
                                }
                            }

                            // Release context
                            (imm32.ImmReleaseContext)(hwnd, himc);
                        }
                    }
                }

                // Shown in the text and told to the app; laid out again at least, so that the candidate window
                // tracks wrapped/growing preedit text.
                let result = match composed {
                    Some(text) => window.process_input_method_step("windows.wm_ime_composition", |lw| {
                        let end = i32::try_from(text.len()).unwrap_or(i32::MAX);
                        lw.ime_set_preedit(text, 0, end);
                    }),
                    None => azul_core::events::ProcessEventResult::DoNothing,
                };
                let result = result.max(azul_core::events::ProcessEventResult::ShouldIncrementalRelayout);
                window.route_main_window_result(hwnd, result);
                window.update_ime_position_from_cursor();
                window.sync_ime_position_to_os();

                // Trigger redraw so preedit indicator is rendered
                (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                // Let Windows show composition window by default
                (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
            } else {
                (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
            }
        }

        WM_IME_ENDCOMPOSITION => {
            // IME composition ended - clear composition preview
            window.ime_composition = None;
            let result = window.process_input_method_step("windows.wm_ime_endcomposition", LayoutWindow::ime_cancel);
            window.route_main_window_result(hwnd, result);
            // Redraw to clear preedit underline
            (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
            (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
        }

        WM_IME_CHAR => {
            // Double-byte character from IME (e.g., Japanese, Chinese, Korean)
            // The new V2 input system handles text input through a different mechanism
            // This character will be processed by the event system automatically
            let char_code = wparam as u32;

            // Pair UTF-16 surrogate halves from `WM_IME_CHAR` using `high_surrogate` for
            // supplementary-plane commits (does not interleave with `WM_CHAR`).
            let char_opt = crate::desktop::shell2::common::event::win32_utf16_stream_char(
                &mut window.high_surrogate,
                char_code,
            );

            if let Some(chr) = char_opt {
                window.snapshot_window_state_baseline("windows.wm_ime_char");

                // Record text input in the TextInputManager
                if let Some(ref mut layout_window) = window.common.layout_window {
                    let text_str = chr.to_string();
                    let _ = layout_window.record_text_input(&text_str);
                }

                // V2 system will detect TextInput event
                let result = window.process_window_events(0);

                window.route_main_window_result(hwnd, result);
            }

            0
        }

        WM_IME_REQUEST => {
            // Answer `IMR_QUERYCHARPOSITION` for TSF-based IMEs with the live caret rect in screen
            // coordinates so candidate windows anchor at the caret rather than the window origin.
            const IMR_QUERYCHARPOSITION: usize = 0x0006;

            if (wparam as usize) == IMR_QUERYCHARPOSITION && lparam != 0 {
                use azul_core::window::ImePosition;

                let cp = &mut *(lparam as *mut dlopen::IMECHARPOSITION);
                // The IME declares how much of the struct it allocated; a
                // smaller one is a different (older) layout and must not be
                // written through.
                let caret = match window.common.current_window_state().ime_position {
                    ImePosition::Initialized(r)
                        if cp.dwSize as usize
                            >= core::mem::size_of::<dlopen::IMECHARPOSITION>() =>
                    {
                        Some(r)
                    }
                    _ => None,
                };

                if let Some(rect) = caret {
                    let hf = window
                        .common
                        .current_window_state()
                        .size
                        .get_hidpi_factor()
                        .inner
                        .get();

                    // Caret origin: client (logical) -> client (physical) -> screen.
                    let mut pt = dlopen::POINT {
                        x: libm::roundf(rect.origin.x * hf) as i32,
                        y: libm::roundf(rect.origin.y * hf) as i32,
                    };
                    (window.win32.user32.ClientToScreen)(hwnd, &mut pt);

                    // Document area: the whole client rect, also in screen coords.
                    let mut client = dlopen::RECT::default();
                    (window.win32.user32.GetClientRect)(hwnd, &mut client);
                    let mut tl = dlopen::POINT {
                        x: client.left,
                        y: client.top,
                    };
                    let mut br = dlopen::POINT {
                        x: client.right,
                        y: client.bottom,
                    };
                    (window.win32.user32.ClientToScreen)(hwnd, &mut tl);
                    (window.win32.user32.ClientToScreen)(hwnd, &mut br);

                    cp.pt = pt;
                    cp.cLineHeight = (libm::roundf(rect.size.height * hf) as i32).max(1) as u32;
                    cp.rcDocument = dlopen::RECT {
                        left: tl.x,
                        top: tl.y,
                        right: br.x,
                        bottom: br.y,
                    };
                    return 1;
                }
            }

            (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
        }

        WM_IME_NOTIFY | WM_IME_SETCONTEXT => {
            // Other IME events - use default processing
            (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
        }

        WM_SETFOCUS => {
            // Window gained focus
            let prev_snapshot = window.common.current_window_state().clone();
            // Focus is OS-reported (source = Os): acknowledging it into the
            // sync baseline is what stops sync_window_state() from answering
            // with a SetFocus/SetForegroundWindow of its own.
            window.common.update_window_state(
                crate::desktop::shell2::common::event::WindowStateSource::Os,
                |ws| {
                    ws.flags.has_focus = true;
                    ws.window_focused = true;
                },
            );
            window.common.note_focus_gained();
            window.dynamic_selector_context.window_focused = true;
            // The user may have changed the wallpaper while away: the metals
            // read it again (one `stat` when it is the same).
            if window
                .common
                .layout_window
                .as_ref()
                .is_some_and(crate::desktop::wallpaper::refresh)
            {
                unsafe {
                    (window.win32.user32.InvalidateRect)(window.hwnd, ptr::null(), 0);
                }
            }

            // Resync pressed keys from OS to clear releases missed while unfocused (e.g. Alt+Tab).
            window.resync_keyboard_state_from_os();

            window.set_previous_window_state(prev_snapshot);

            // Phase 2: OnFocus callback - sync IME position after focus
            window.sync_ime_position_to_os();

            // Run the state-diff pass immediately so focus callbacks fire and focus styles repaint.
            let r = window.process_window_events(0);
            window.route_main_window_result(hwnd, r);

            0
        }

        WM_KILLFOCUS => {
            // Window lost focus
            let prev_snapshot = window.common.current_window_state().clone();
            window.common.update_window_state(
                crate::desktop::shell2::common::event::WindowStateSource::Os,
                |ws| {
                    ws.flags.has_focus = false;
                    ws.window_focused = false;
                },
            );
            window.dynamic_selector_context.window_focused = false;

            // Drop every held key on focus loss (key-up events go to the foreground window) so
            // modifiers like Alt do not stay latched; `current_virtual_keycode = None` emits `KeyUp`.
            {
                use azul_core::window::{OptionVirtualKeyCode, ScanCodeVec, VirtualKeyCodeVec};
                let ks = window.common.keyboard_state_mut();
                ks.current_virtual_keycode = OptionVirtualKeyCode::None;
                ks.pressed_virtual_keycodes = VirtualKeyCodeVec::from_vec(Vec::new());
                ks.pressed_scancodes = ScanCodeVec::from_vec(Vec::new());
                ks.sync_modifiers();
            }

            // Clear held mouse buttons on focus loss so `left_down` etc. do not stay latched as
            // drags; diffing emits the corresponding `MouseUp`.
            first_finger::buttons_go_with_the_focus(&mut window.common);

            // Release pointer lock on focus loss (Windows clears `ClipCursor`, and `ShowCursor`
            // counter state would otherwise stay hidden).
            window.release_pointer_lock_on_focus_loss();

            window.set_previous_window_state(prev_snapshot);

            // Same as WM_SETFOCUS: process + route so blur callbacks fire and
            // unfocused styling repaints.
            let r = window.process_window_events(0);
            window.route_main_window_result(hwnd, r);

            0
        }

        WM_TIMER => {
            // The window's own once-a-second read of the accessibility settings: not a user timer,
            // nothing below applies to it.
            if wparam == Win32Window::PREFERENCE_POLL_TIMER_ID {
                if window.poll_preferences(hwnd) {
                    (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                }
                return 0;
            }
            // Timer fired — process_timers_and_threads() handles both user timers
            // (invoke_expired_timers) and thread polling (invoke_thread_callbacks).
            use crate::desktop::shell2::common::event::PlatformWindow;
            // Pump `DirectManipulation` (`MANUALUPDATE` viewport requires periodic `update()` calls).
            if let Some(ref dm) = window.direct_manipulation {
                dm.update();
            }
            let modal_tick = wparam == Win32Window::MODAL_LOOP_TIMER_ID;
            if window.process_timers_and_threads() {
                (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
            }

            if modal_tick {
                // Pump modal-loop work; do not access `window` afterward because the pump
                // re-borrows and may free windows from the registry.
                pump_modal_loop_work();
            }

            0
        }

        WM_COMMAND => {
            // Menu command
            let command_id = (wparam & 0xFFFF) as u16;

            log_trace!(
                LogCategory::EventLoop,
                "WM_COMMAND received, command_id: {}",
                command_id
            );

            // Look up menu callback and invoke it
            let callback_opt = if let Some(menu_bar) = &window.menu_bar {
                menu_bar.callbacks.get(&command_id).cloned()
            } else if let Some(context_menu) = &window.context_menu {
                context_menu.get(&command_id).cloned()
            } else {
                None
            };

            if let Some(callback) = callback_opt {
                log_trace!(
                    LogCategory::Callbacks,
                    "Found menu callback for command_id: {}",
                    command_id
                );

                // Convert CoreMenuCallback to layout MenuCallback
                use azul_layout::callbacks::{Callback, MenuCallback};

                let layout_callback = Callback::from_core(callback.callback);
                let mut menu_callback = MenuCallback {
                    callback: layout_callback,
                    refany: callback.refany,
                };

                // Get layout window
                let borrows = window.common.layout_borrows();
                if let Some(layout_window) = borrows.layout_window {
                    use azul_core::window::RawWindowHandle;

                    let raw_handle = RawWindowHandle::Windows(azul_core::window::WindowsHandle {
                        hwnd: hwnd as *mut _,
                        hinstance: ptr::null_mut(), // Not needed for menu callbacks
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
                        event_result = event_result.max(window.apply_user_change(change));
                    }
                    use azul_core::callbacks::Update;
                    match update {
                        Update::RefreshDom | Update::RefreshDomAllWindows => {
                            event_result = event_result.max(azul_core::events::ProcessEventResult::ShouldRegenerateDomCurrentWindow);
                        }
                        Update::DoNothing => {}
                    }

                    // Sync window state changes to Win32 (title, position, size, etc.)
                    window.sync_window_state();

                    // Handle the event result
                    use azul_core::events::ProcessEventResult;
                    match event_result {
                        ProcessEventResult::ShouldIncrementalRelayout => {
                            // Re-run layout on the existing `StyledDom` without invoking
                            // `layout_callback`; `WM_PAINT` sends only the updated frame.
                            let mut debug_messages = None;
                            if let Err(e) = window.incremental_relayout_dispatching(
                                crate::desktop::shell2::common::event::IncrementalRelayout::Restyle,
                                &mut debug_messages,
                            ) {
                                log_warn!(
                                    LogCategory::Layout,
                                    "Incremental relayout failed: {}",
                                    e
                                );
                            }
                            window.common.request_relayout_only();
                            (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                        }
                        ProcessEventResult::ShouldRegenerateDomCurrentWindow
                        | ProcessEventResult::ShouldRegenerateDomAllWindows
                        | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
                            window.common.request_regeneration(
                                azul_core::callbacks::RelayoutReason::RefreshDom,
                            );
                            (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                        }
                        // Pending `VirtualView` updates are drained in the render path; no full
                        // layout regeneration needed.
                        ProcessEventResult::ShouldUpdateDisplayListCurrentWindow
                        | ProcessEventResult::ShouldReRenderCurrentWindow => {
                            (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                        }
                        ProcessEventResult::DoNothing => {
                            // No action needed
                        }
                    }
                } else {
                    log_warn!(
                        LogCategory::Callbacks,
                        "No layout window available for menu callback"
                    );
                }
            } else {
                log_debug!(
                    LogCategory::Callbacks,
                    "No callback found for command_id: {}",
                    command_id
                );
            }

            (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
        }

        WM_DPICHANGED => {
            // DPI changed
            let new_dpi = ((wparam >> 16) & 0xFFFF) as u32;
            let old_dpi = window.common.current_window_state().size.dpi;

            // Store the new DPI before `SetWindowPos` synchronously dispatches `WM_SIZE` (which
            // reads `size.dpi`); the `WindowDpiChanged` baseline is constructed after `WM_SIZE`
            // settles so the nested pass does not consume the DPI delta.
            window.common.update_window_state(
                crate::desktop::shell2::common::event::WindowStateSource::Os,
                |ws| ws.size.dpi = new_dpi,
            );
            // Force a full CPU repaint on DPI change since cached frames at the old scale do not match.
            #[cfg(feature = "cpurender")]
            {
                if new_dpi != old_dpi {
                    window.cpu_backend.force_full_repaint = true;
                }
            }

            // Apply MSDN's suggested outer window rect (frame-inclusive screen coords) via `SetWindowPos`.
            if lparam != 0 {
                let rect = unsafe { &*(lparam as *const dlopen::RECT) };
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;

                // `SetWindowPos` synchronously triggers `WM_SIZE`, which sets `size.dimensions` from
                // the client rect; do not overwrite dimensions with this outer window rect.
                unsafe {
                    (window.win32.user32.SetWindowPos)(
                        hwnd,
                        ptr::null_mut(),
                        rect.left,
                        rect.top,
                        width,
                        height,
                        0x0004 | 0x0002, // SWP_NOZORDER | SWP_NOACTIVATE
                    );
                }
            }

            // Re-derive logical dimensions from the actual client rect in case `SetWindowPos` did
            // not emit `WM_SIZE` (e.g. unchanged physical rect or `lParam == 0`).
            if let Ok((w, h)) = wcreate::get_client_rect(hwnd, &window.win32) {
                let physical_size = azul_core::geom::PhysicalSizeU32::new(w, h);
                let logical = physical_size.to_logical(new_dpi as f32 / 96.0);
                window.common.update_window_state(
                    crate::desktop::shell2::common::event::WindowStateSource::Os,
                    |ws| ws.size.dimensions = logical,
                );
            }

            // Tag DPI change as `RelayoutReason::Resize` for consistency across backends.
            window
                .common
                .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);

            // Construct the diff baseline with `old_dpi` after the nested `WM_SIZE` so only
            // `WindowDpiChanged` fires here without re-emitting `WindowResize`.
            {
                let mut baseline = window.common.current_window_state().clone();
                baseline.size.dpi = old_dpi;
                window.set_previous_window_state(baseline);
                let r = window.process_window_events(0);
                window.route_main_window_result(hwnd, r);
            }

            // Request redraw
            unsafe {
                (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
            }

            0
        }

        // Forward sleep/wake and session lock/unlock events (`extra::session`); power broadcasts
        // return `TRUE` (`1`).
        crate::desktop::extra::session::windows::WM_POWERBROADCAST
        | crate::desktop::extra::session::windows::WM_WTSSESSION_CHANGE => {
            crate::desktop::extra::session::windows::handle(
                msg,
                wparam as usize,
                &window.common.undo_manager.services().session,
            );
            crate::desktop::loop_waker::wake();
            if msg == crate::desktop::extra::session::windows::WM_POWERBROADCAST {
                1
            } else {
                0
            }
        }

        WM_DISPLAYCHANGE => {
            // Refresh monitor topology and panel subpixel order on `WM_DISPLAYCHANGE`; only
            // changes in monitor count emit `MonitorConnected`/`MonitorDisconnected` so mode changes
            // do not look like hotplugs.
            #[cfg(feature = "cpurender")]
            window.sync_panel_subpixel_order(true);
            if let Some(ref mut lw) = window.common.layout_window {
                let before = lw.monitors.lock().map(|g| g.len()).unwrap_or(0);
                let after = {
                    let refreshed = crate::desktop::display::refresh_monitors();
                    let n = refreshed.len();
                    if let Ok(mut guard) = lw.monitors.lock() {
                        *guard = refreshed;
                    }
                    n
                };
                lw.device_event_manager
                    .note_monitor_count_change(before, after);
            }
            0
        }

        WM_GESTURE => {
            // Touchscreen gestures synthesized by `DefWindowProc` from `WM_POINTER*` (precision
            // touchpads use `WM_MOUSEWHEEL` or DirectManipulation instead).
            let (Some(get_info), Some(close_info)) = (
                window.win32.user32.GetGestureInfo,
                window.win32.user32.CloseGestureInfoHandle,
            ) else {
                return def_window_proc_w(hwnd, msg, wparam, lparam);
            };

            let mut gi = dlopen::GESTUREINFO {
                cbSize: core::mem::size_of::<dlopen::GESTUREINFO>() as u32,
                ..Default::default()
            };
            if unsafe { get_info(lparam, &mut gi) } == 0 {
                return def_window_proc_w(hwnd, msg, wparam, lparam);
            }

            // `ptsLocation` is in screen coordinates, so convert via `ScreenToClient` and HiDPI.
            let center = {
                let mut pt = dlopen::POINT {
                    x: i32::from(gi.ptsLocation_x),
                    y: i32::from(gi.ptsLocation_y),
                };
                unsafe {
                    (window.win32.user32.ScreenToClient)(hwnd, &mut pt);
                }
                let hidpi = azul_layout::window::present_geometry::frame_dpi_factor(
                    window.common.current_window_state().size.dpi,
                );
                azul_core::geom::LogicalPosition::new(
                    pt.x as f32 / hidpi,
                    pt.y as f32 / hidpi,
                )
            };

            use azul_layout::managers::gesture::{
                DetectedLongPress, DetectedPinch, DetectedRotation, NativeGestureEvent,
            };
            const PINCH_NOMINAL_DISTANCE: f32 = 100.0;

            match gi.dwID {
                dlopen::GID_ZOOM => {
                    // `ullArguments` is contact distance in px; store the initial value as baseline.
                    let distance = gi.ullArguments as f32;
                    if gi.dwFlags & dlopen::GF_BEGIN != 0 || window.gesture_zoom_baseline <= 0.0 {
                        window.gesture_zoom_baseline = distance.max(1.0);
                        window.gesture_zoom_began = true;
                    } else if let Some(ref mut lw) = window.common.layout_window {
                        // Distance over the begin's baseline: cumulative, as
                        // `DetectedPinch` is defined.
                        let scale = distance / window.gesture_zoom_baseline;
                        let began = core::mem::replace(&mut window.gesture_zoom_began, false);
                        lw.gesture_drag_manager
                            .inject_native_gesture(NativeGestureEvent::Pinch(DetectedPinch {
                                scale,
                                center,
                                initial_distance: PINCH_NOMINAL_DISTANCE,
                                current_distance: PINCH_NOMINAL_DISTANCE * scale,
                                duration_ms: 0,
                                began,
                                ended: false,
                            }));
                    }
                }
                dlopen::GID_ROTATE => {
                    // The low 32 bits are a rotation angle encoded by
                    // GID_ROTATE_ANGLE_FROM_ARGUMENT: 0..=65535 maps onto
                    // -pi..=pi. As with zoom, the begin message is the origin.
                    if gi.dwFlags & dlopen::GF_BEGIN == 0 {
                        let raw = (gi.ullArguments & 0xFFFF) as f32;
                        let angle =
                            (raw / 65535.0) * (core::f32::consts::PI * 2.0) - core::f32::consts::PI;
                        if let Some(ref mut lw) = window.common.layout_window {
                            lw.gesture_drag_manager.inject_native_gesture(
                                NativeGestureEvent::Rotation(DetectedRotation {
                                    angle_radians: angle,
                                    center,
                                    duration_ms: 0,
                                }),
                            );
                        }
                    }
                }
                dlopen::GID_PRESSANDTAP | dlopen::GID_TWOFINGERTAP => {
                    // Both are the touch spelling of "secondary action" — the
                    // same reading the X11 pinch-with-no-movement gets.
                    if let Some(ref mut lw) = window.common.layout_window {
                        lw.gesture_drag_manager.inject_native_gesture(
                            NativeGestureEvent::LongPress(DetectedLongPress {
                                position: center,
                                duration_ms: 0,
                                callback_invoked: false,
                                session_id: 0,
                            }),
                        );
                    }
                }
                dlopen::GID_END => {
                    window.gesture_zoom_baseline = 0.0;
                }
                _ => {}
            }

            unsafe { close_info(lparam) };
            // Still hand it to DefWindowProc: it owns the inertia and the
            // panning fallback, and swallowing the message loses both.
            def_window_proc_w(hwnd, msg, wparam, lparam)
        }

        WM_APPCOMMAND => {
            // Handle media and browser keys (`WM_APPCOMMAND`); command ID is in the high word of
            // `lParam` masked by `FAPPCOMMAND_MASK`.
            const FAPPCOMMAND_MASK: u16 = 0xF000;
            let cmd = (((lparam >> 16) & 0xFFFF) as u16) & !FAPPCOMMAND_MASK;

            let Some(vk) =
                crate::desktop::shell2::common::event::win32_appcommand_to_virtual_key(cmd)
            else {
                return def_window_proc_w(hwnd, msg, wparam, lparam);
            };

            window.snapshot_window_state_baseline("windows.wm_appcommand");

            // Emit immediate press and release since `WM_APPCOMMAND` has no key-up message.
            {
                use azul_core::window::OptionVirtualKeyCode;
                let kb = window.common.keyboard_state_mut();
                kb.current_virtual_keycode = OptionVirtualKeyCode::Some(vk);
            }
            let result = window.process_window_events(0);
            window.route_main_window_result(hwnd, result);

            {
                use azul_core::window::OptionVirtualKeyCode;
                let kb = window.common.keyboard_state_mut();
                kb.current_virtual_keycode = OptionVirtualKeyCode::None;
            }
            let result = window.process_window_events(0);
            window.route_main_window_result(hwnd, result);

            // Returning non-zero says "handled"; DefWindowProc would
            // otherwise forward it to the shell and the OS would act on it
            // too, so a play/pause would toggle twice.
            1
        }

        WM_DEVICECHANGE => {
            // `DBT_DEVNODES_CHANGED` (0x0007) fires for any device change without registration;
            // report as an arrival so apps can re-enumerate (gamepads are handled separately by gilrs).
            const DBT_DEVNODES_CHANGED: usize = 0x0007;
            if wparam == DBT_DEVNODES_CHANGED {
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.device_event_manager.note_device(true);
                }
            }
            0
        }

        WM_APP_SHOW_PENDING_MENU_LOCAL => {
            // Take the menu and function pointers before dropping the `&mut Win32Window` borrow, as
            // `TrackPopupMenu` runs a modal loop that re-enters `window_proc`.
            let Some(pending) = window.pending_native_menu.take() else {
                return 0;
            };
            let hwnd_local = window.hwnd;
            let set_foreground = window.win32.user32.SetForegroundWindow;
            let track = window.win32.user32.TrackPopupMenu;
            let destroy = window.win32.user32.DestroyMenu;
            let post = window.win32.user32.PostMessageW;
            let buttons = dlopen::constants::TPM_RIGHTBUTTON | dlopen::constants::TPM_LEFTALIGN;
            let flags = match pending.of {
                MenuOf::Page => buttons,
                MenuOf::Window => buttons | dlopen::constants::TPM_RETURNCMD,
            };

            unsafe {
                set_foreground(hwnd_local);
                let chosen = track(
                    pending.hmenu,
                    flags,
                    pending.x,
                    pending.y,
                    0,
                    hwnd_local,
                    ptr::null(),
                );
                match pending.of {
                    MenuOf::Page => {
                        destroy(pending.hmenu);
                    }
                    MenuOf::Window => {
                        const WM_SYSCOMMAND: u32 = 0x0112;
                        if chosen > 0 {
                            post(hwnd_local, WM_SYSCOMMAND, chosen as usize, 0);
                        }
                    }
                }
            }
            0
        }

        WM_APP_FRAME_READY_LOCAL => {
            // WebRender finished an async frame build — consume the signal
            // and schedule the present (needs_gpu_present defeats the GPU
            // skip-heuristic; WM_PAINT renders + swaps the built frame).
            let ready = {
                let (lock, _) = &*window.new_frame_ready;
                let mut g = lock.lock().unwrap();
                std::mem::take(&mut *g)
            };
            if ready {
                window.needs_gpu_present = true;
                unsafe {
                    (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
                }
            }
            0
        }

        WM_GETMINMAXINFO => {
            // Enforce min/max size constraints from the window state. Without
            // this handler users could drag-resize below min_dimensions /
            // above max_dimensions (every other platform enforces them).
            #[repr(C)]
            struct MinMaxInfo {
                pt_reserved: dlopen::POINT,
                pt_max_size: dlopen::POINT,
                pt_max_position: dlopen::POINT,
                pt_min_track_size: dlopen::POINT,
                pt_max_track_size: dlopen::POINT,
            }
            let mmi = lparam as *mut MinMaxInfo;
            if !mmi.is_null() {
                let hidpi = window.common.current_window_state().size.get_hidpi_factor();
                let hf = hidpi.inner.get();
                // Add the outer-vs-client frame delta because min/max constraints are client-area
                // sizes while `MINMAXINFO` track sizes are outer window dimensions.
                let (frame_w, frame_h) = unsafe {
                    let mut wr: dlopen::RECT = std::mem::zeroed();
                    let mut cr: dlopen::RECT = std::mem::zeroed();
                    (window.win32.user32.GetWindowRect)(hwnd, &mut wr);
                    (window.win32.user32.GetClientRect)(hwnd, &mut cr);
                    (
                        (wr.right - wr.left) - (cr.right - cr.left),
                        (wr.bottom - wr.top) - (cr.bottom - cr.top),
                    )
                };
                if let Some(min) = window
                    .common
                    .current_window_state()
                    .size
                    .min_dimensions
                    .into_option()
                {
                    unsafe {
                        (*mmi).pt_min_track_size.x = (min.width * hf).round() as i32 + frame_w;
                        (*mmi).pt_min_track_size.y = (min.height * hf).round() as i32 + frame_h;
                    }
                }
                if let Some(max) = window
                    .common
                    .current_window_state()
                    .size
                    .max_dimensions
                    .into_option()
                {
                    unsafe {
                        (*mmi).pt_max_track_size.x = (max.width * hf).round() as i32 + frame_w;
                        (*mmi).pt_max_track_size.y = (max.height * hf).round() as i32 + frame_h;
                    }
                }
            }
            0
        }

        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            // Sync ClearType subpixel orientation on font-smoothing setting changes, and filter
            // `WM_SETTINGCHANGE` to appearance-related broadcasts before running `discover_system_style`
            // (which spawns `reg query` subprocesses synchronously on the UI thread).
            #[cfg(feature = "cpurender")]
            if msg == WM_SETTINGCHANGE {
                const SPI_SETFONTSMOOTHING: usize = 0x004B;
                const SPI_SETFONTSMOOTHINGTYPE: usize = 0x200B;
                const SPI_SETFONTSMOOTHINGORIENTATION: usize = 0x2013;
                if matches!(
                    wparam as usize,
                    SPI_SETFONTSMOOTHING
                        | SPI_SETFONTSMOOTHINGTYPE
                        | SPI_SETFONTSMOOTHINGORIENTATION
                ) {
                    window.sync_panel_subpixel_order(true);
                }
            }
            if msg == WM_SETTINGCHANGE && !settingchange_touches_appearance(wparam, lparam) {
                return 0;
            }
            window.snapshot_window_state_baseline("windows.wm_settingchange");
            // The app's known languages and the held one: they carry the RTL-ness the
            // app's known languages resolved at startup (see the macOS
            // `adopt_probed_theme`).
            let known_languages = window.common.languages_known();
            let new_style = std::sync::Arc::new(crate::desktop::app::discover_system_style(
                &known_languages,
                &window.common.app.settings().platform,
            ));
            let desktop_theme = new_style.mode;
            // Apply the desktop light/dark theme only when the window follows system mode.
            if let Some(new_theme) = window.common.adopt_desktop_theme(desktop_theme) {
                // OS-reported (source = Os): the theme is the system's
                // decision, so the OS-sync baseline advances with `current`
                // and only the event diff carries the transition.
                window.common.update_window_state(
                    crate::desktop::shell2::common::event::WindowStateSource::Os,
                    |ws| ws.mode = new_theme,
                );
            }
            window.apply_titlebar_theme();
            let r = window.process_window_events(0);
            window.route_main_window_result(hwnd, r);
            // Apply the new style (`RelayoutReason::ModeChange`); `adopt_system_style` is a no-op
            // if the discovered style did not change.
            if window.adopt_system_style(new_style) {
                // The style changed (an accessibility option, the accent, the fonts): the pass
                // that tells the window's `SystemStyleChanged` listeners. The adoption installs
                // the style and raises the notice; the pass above ran before it.
                let r = window.process_window_events(0);
                window.route_main_window_result(hwnd, r);
            }
            unsafe {
                (window.win32.user32.InvalidateRect)(hwnd, ptr::null(), 0);
            }
            0
        }

        WM_SETCURSOR => {
            // Re-assert the current CSS cursor in the client area because the window class
            // registers `hCursor = NULL`; let `DefWindowProc` handle non-client frame cursors.
            let hit = (lparam & 0xFFFF) as isize;
            if hit == HTCLIENT {
                let cursor_type = match window
                    .common
                    .current_window_state()
                    .mouse_state
                    .mouse_cursor_type
                {
                    azul_core::window::OptionMouseCursorType::Some(t) => t,
                    azul_core::window::OptionMouseCursorType::None => {
                        azul_core::window::MouseCursorType::Default
                    }
                };
                window.set_cursor(cursor_type);
                1
            } else {
                (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
            }
        }

        _ => {
            // Unknown message, use default processing
            (window.win32.user32.DefWindowProcW)(hwnd, msg, wparam, lparam)
        }
    }
}

// Helper functions for string encoding

/// Encode a string as null-terminated ASCII bytes
fn encode_ascii(s: &str) -> Vec<u8> {
    let mut bytes = s.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

/// Load a DLL by name, returns None if loading fails
fn load_dll(name: &str) -> Option<HINSTANCE> {
    azul_core::system_dll::load(name).ok().map(core::ptr::NonNull::as_ptr)
}

/// Returns a default PIXELFORMATDESCRIPTOR for OpenGL context creation
fn get_default_pfd() -> winapi::um::wingdi::PIXELFORMATDESCRIPTOR {
    use winapi::um::wingdi::*;

    winapi::um::wingdi::PIXELFORMATDESCRIPTOR {
        nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 32,
        cRedBits: 0,
        cRedShift: 0,
        cGreenBits: 0,
        cGreenShift: 0,
        cBlueBits: 0,
        cBlueShift: 0,
        cAlphaBits: 8,
        cAlphaShift: 0,
        cAccumBits: 0,
        cAccumRedBits: 0,
        cAccumGreenBits: 0,
        cAccumBlueBits: 0,
        cAccumAlphaBits: 0,
        cDepthBits: 24,
        cStencilBits: 8,
        cAuxBuffers: 0,
        iLayerType: PFD_MAIN_PLANE,
        bReserved: 0,
        dwLayerMask: 0,
        dwVisibleMask: 0,
        dwDamageMask: 0,
    }
}

/// Windows event type.
#[derive(Debug, Clone, Copy)]
pub enum Win32Event {
    /// Window close requested
    Close,
    /// Window resized
    Resize { width: u32, height: u32 },
    /// Mouse moved
    MouseMove { x: f64, y: f64 },
    /// Mouse button pressed
    MouseDown { button: u8, x: f64, y: f64 },
    /// Mouse button released
    MouseUp { button: u8, x: f64, y: f64 },
    /// Key pressed
    KeyDown { key_code: u16 },
    /// Key released
    KeyUp { key_code: u16 },
    /// DPI changed
    DpiChanged { new_dpi: u32 },
    /// Other event
    Other,
}

// Lifecycle methods (formerly on PlatformWindow V1 trait)

impl Win32Window {
    pub fn poll_event(&mut self) -> Option<Win32Event> {
        // The existing poll_event_internal returns bool
        // We need to convert this to return Option<Win32Event>
        // For now, return None - will be implemented in phase 1.2
        if self.poll_event_internal() {
            Some(Win32Event::Other)
        } else {
            None
        }
    }

    pub fn present(&mut self) -> Result<(), WindowError> {
        // present() is called from external code — always send lightweight transaction
        // to ensure any pending scroll/GPU changes are flushed
        self.render_and_present(false)
            .map_err(|e| WindowError::PlatformError(format!("Present failed: {}", e)))
    }

    /// Process pending accessibility actions from assistive technology (e.g. Narrator)
    #[cfg(feature = "a11y")]
    pub fn process_accessibility_actions(&mut self) {
        let mut actions = Vec::new();
        while let Some(action) = self.accessibility_adapter.poll_action() {
            actions.push(action);
        }
        if actions.is_empty() {
            return;
        }

        // Dispatch accessibility actions through the shared `PlatformWindow` implementation.
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.dispatch_accessibility_actions(actions);
        self.request_redraw();
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Release GPU resources (WebRender renderer, document textures, shader programs, and GL
    /// context) while the HWND and GL context are still alive, switching to that context first so
    /// deletions do not affect another window.
    ///
    /// Idempotent (`pub(crate)` so `shell2::run` can tear down windows on `WM_QUIT`).
    pub(crate) fn release_gpu_resources(&mut self) {
        // Close owned transient popups across all teardown paths (`WM_CLOSE`, `WM_DESTROY`, `WM_QUIT`).
        PlatformWindow::close_transient_windows(self);
        let gpu = match self.render_mode {
            RenderMode::Gpu { gl_context, hdc } => Some((gl_context, hdc)),
            RenderMode::Cpu => None,
        };
        let wgl = self.win32.opengl32;
        let mut previous = None;
        if let (Some((hglrc, stored_hdc)), Some(wgl)) = (gpu, wgl) {
            unsafe {
                previous = Some(((wgl.wglGetCurrentDC)(), (wgl.wglGetCurrentContext)()));
                let hdc = if !stored_hdc.is_null() {
                    stored_hdc
                } else {
                    (self.win32.user32.GetDC)(self.hwnd)
                };
                (wgl.wglMakeCurrent)(hdc, hglrc);
            }
        }
        self.common.deinit_renderer();
        if let Some(doc_id) = self.common.document_id {
            crate::desktop::gl_texture_integration::remove_document_textures(&doc_id);
        }
        self.common.gl_context_ptr = OptionGlContextPtr::None;
        if let (Some((hglrc, _)), Some(wgl)) = (gpu, wgl) {
            unsafe {
                (wgl.wglMakeCurrent)(ptr::null_mut(), ptr::null_mut());
                (wgl.wglDeleteContext)(hglrc);
                if let Some((previous_dc, previous_context)) = previous {
                    if !previous_context.is_null() && previous_context != hglrc {
                        (wgl.wglMakeCurrent)(previous_dc, previous_context);
                    }
                }
            }
            // Clear GL mode so subsequent calls find no context left to release.
            self.render_mode = RenderMode::Cpu;
        }
    }

    pub fn close(&mut self) {
        // Request close via `WM_CLOSE` so close callbacks can veto it; GPU teardown runs in
        // `WM_CLOSE` once confirmed, and `WM_DESTROY` clears `is_open`.
        self.wm_close_posted = true;
        unsafe {
            const WM_CLOSE: u32 = 0x0010;
            (self.win32.user32.PostMessageW)(self.hwnd, WM_CLOSE, 0, 0);
        }
    }

    /// Destroy a window whose close was already confirmed without `WM_CLOSE` (such as a popup
    /// dismissed via Escape, focus loss, or parent close).
    ///
    /// Called by the run loop between dispatches; leaves pending `WM_CLOSE` closes to `WM_CLOSE`.
    /// Returns whether the window closed.
    pub(crate) fn finish_confirmed_close(&mut self) -> bool {
        if !self.is_open
            || self.wm_close_posted
            || self.common.close_unconfirmed()
            || !self.common.current_window_state().flags.close_requested
        {
            return false;
        }
        self.is_open = false;
        self.release_gpu_resources();
        unsafe {
            (self.win32.user32.DestroyWindow)(self.hwnd);
        }
        true
    }

    /// One turn of the window's `<webview>`s (`common::webview::pump`):
    /// placements and ops to WebView2, its reports to the views' callbacks.
    /// Only while a web view exists or is owed something.
    pub(crate) fn pump_webviews_if_any(&mut self) {
        let busy = self.common.layout_window.as_ref().is_some_and(|lw| {
            !lw.webviews.views().is_empty() || lw.webviews.has_pending_work()
        });
        if !busy {
            return;
        }
        if PlatformWindow::pump_webviews(self) != azul_core::events::ProcessEventResult::DoNothing {
            self.request_redraw();
        }
    }

    pub fn request_redraw(&mut self) {
        // Use per-rect damage when available (reduces compositor work)
        if !self.gpu_damage_rects.is_empty() {
            let dpi = self.common.current_window_state().size.dpi as f32 / 96.0;
            let rects: Vec<_> = self.gpu_damage_rects.drain(..).collect();
            for dr in &rects {
                let rect = dlopen::RECT {
                    left: (dr.origin.x * dpi) as i32,
                    top: (dr.origin.y * dpi) as i32,
                    right: ((dr.origin.x + dr.size.width) * dpi) as i32 + 1,
                    bottom: ((dr.origin.y + dr.size.height) * dpi) as i32 + 1,
                };
                unsafe {
                    (self.win32.user32.InvalidateRect)(self.hwnd, &rect as *const _ as *const _, 0);
                }
            }
            return;
        }
        // Full-surface redraw fallback
        unsafe {
            (self.win32.user32.InvalidateRect)(self.hwnd, ptr::null(), 0);
        }
    }
}

impl Win32Window {
    /// Inject a native `HMENU` menu bar into the window, wired to trigger callbacks via `WM_COMMAND`.
    ///
    /// Returns `Ok(())` on success or `Err(String)` on failure.
    pub fn inject_menu_bar(&mut self) -> Result<(), String> {
        // Extract menu from current window state (clone since we can't return a reference)
        let menu_opt: Option<azul_core::menu::Menu> =
            if let Some(layout_window) = self.common.layout_window.as_ref() {
                // Get menu from layout_window's root DOM (dom_id 0, node_id 0)
                layout_window
                    .layout_results
                    .get(&DomId::ROOT_ID)
                    .and_then(|lr| {
                        let node_container = lr.styled_dom.node_data.as_container();
                        node_container
                            .get(NodeId::ZERO)
                            .and_then(|n| n.get_menu_bar())
                            .map(|boxed_menu| boxed_menu.clone())
                    })
            } else {
                None
            };

        // Update menu bar using the helper function from menu.rs
        // This handles creation, update (via hash diff), and removal
        menu::set_menu_bar(
            self.hwnd,
            &mut self.menu_bar,
            menu_opt.as_ref(),
            &self.win32,
        );

        // Force window to redraw with new menu
        unsafe {
            (self.win32.user32.DrawMenuBar)(self.hwnd);
        }

        Ok(())
    }

    /// Returns the DPI of the window.
    pub fn get_window_dpi(&self) -> u32 {
        unsafe { self.dpi.hwnd_dpi(self.hwnd as _) }
    }

    /// How this window's client area lies on the screen: its top-left in
    /// physical screen pixels (`ClientToScreen`), the unit monitors and
    /// `SetWindowPos` use, and the window's DPI scale.
    #[allow(clippy::cast_precision_loss)] // screen pixels and a DPI
    pub(crate) fn screen_mapping(&self) -> azul_layout::placement::WindowToScreen {
        let mut origin = dlopen::POINT { x: 0, y: 0 };
        unsafe {
            (self.win32.user32.ClientToScreen)(self.hwnd, &mut origin);
        }
        azul_layout::placement::WindowToScreen::new(
            azul_layout::placement::ScreenPoint::new(origin.x as f32, origin.y as f32),
            self.get_window_dpi() as f32 / 96.0,
        )
    }

    /// Show `tip`, placed in the client area's logical coordinates. The tooltip
    /// control is created on first use.
    pub fn show_tooltip(&mut self, tip: &azul_layout::tooltip::TooltipView) -> Result<(), String> {
        // Lazily create tooltip if needed
        if self.tooltip.is_none() {
            self.tooltip = Some(tooltip::TooltipWindow::new(self.hwnd, self.win32.clone())?);
        }

        let mapping = self.screen_mapping();
        if let Some(ref mut tooltip) = self.tooltip {
            tooltip.show(tip, mapping)?;
        }

        Ok(())
    }

    /// Hide the currently displayed tooltip (no-op if none is shown).
    pub fn hide_tooltip(&mut self) -> Result<(), String> {
        if let Some(ref mut tooltip) = self.tooltip {
            tooltip.hide()?;
        }
        Ok(())
    }

    /// Set the window to be always on top (or not)
    ///
    /// Uses SetWindowPos with HWND_TOPMOST/HWND_NOTOPMOST.
    pub fn set_is_top_level(&mut self, is_top_level: bool) -> Result<(), String> {
        const HWND_TOPMOST: HWND = -1isize as HWND;
        const HWND_NOTOPMOST: HWND = -2isize as HWND;
        const SWP_NOMOVE: u32 = 0x0002;
        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOACTIVATE: u32 = 0x0010;

        let hwnd_insert_after = if is_top_level {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };

        let result = unsafe {
            (self.win32.user32.SetWindowPos)(
                self.hwnd,
                hwnd_insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };

        if result == 0 {
            Err("SetWindowPos failed for is_top_level".to_string())
        } else {
            Ok(())
        }
    }

    /// Keep the window out of screen captures (or show it to them again): `SetWindowDisplayAffinity` with
    /// `WDA_EXCLUDEFROMCAPTURE`, which needs Windows 10 version 2004 (an older Windows refuses it).
    pub fn set_exclude_from_capture(&mut self, excluded: bool) -> Result<(), String> {
        let Some(set) = self.win32.user32.SetWindowDisplayAffinity else {
            return Err("SetWindowDisplayAffinity is not in this user32.dll".to_string());
        };
        let affinity = crate::desktop::shell2::common::capture_exclusion::windows_display_affinity(excluded);
        if unsafe { set(self.hwnd, affinity) } == 0 {
            Err(format!(
                "SetWindowDisplayAffinity({affinity:#x}) failed (WDA_EXCLUDEFROMCAPTURE needs Windows 10 version 2004)"
            ))
        } else {
            Ok(())
        }
    }

    /// Prevent the system from sleeping (or allow it to sleep)
    ///
    /// Uses SetThreadExecutionState with ES_CONTINUOUS and ES_DISPLAY_REQUIRED.
    pub fn set_prevent_system_sleep(&mut self, prevent: bool) -> Result<(), String> {
        const ES_CONTINUOUS: u32 = 0x80000000;
        const ES_DISPLAY_REQUIRED: u32 = 0x00000002;

        if let Some(ref kernel32) = self.win32.kernel32 {
            let flags = if prevent {
                ES_CONTINUOUS | ES_DISPLAY_REQUIRED
            } else {
                ES_CONTINUOUS
            };

            let result = unsafe { (kernel32.SetThreadExecutionState)(flags) };

            if result == 0 {
                Err("SetThreadExecutionState failed".to_string())
            } else {
                Ok(())
            }
        } else {
            Err("kernel32.dll not loaded - cannot set prevent_system_sleep".to_string())
        }
    }
}

// PlatformWindow Trait Implementation

impl PlatformWindow for Win32Window {
    /// The transparency effects were switched: the window's material is the one it asked for, or
    /// `Opaque` (`CommonWindowState::effective_background_material`).
    fn reapply_background_material(&mut self) {
        let requested = self.common.current_window_state().flags.background_material;
        self.apply_background_material(requested);
    }

    /// Microsoft Edge WebView2 (`webview::WebView2Views`), made at the first
    /// call.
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
        let user32 = webview::User32 {
            create_window_ex_w: self.win32.user32.CreateWindowExW,
            destroy_window: self.win32.user32.DestroyWindow,
            show_window: self.win32.user32.ShowWindow,
            set_window_pos: self.win32.user32.SetWindowPos,
        };
        let (hwnd, instance) = (self.hwnd, self.hinstance);
        let views = self
            .webviews
            .get_or_insert_with(|| webview::WebView2Views::new(hwnd, instance, user32, scale));
        views.set_scale(scale);
        Some(views as &mut dyn crate::desktop::shell2::common::webview::WebViewBackend)
    }

    /// Forward interactive window dragging to `Win32Window::handle_begin_interactive_move`.
    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        Win32Window::handle_begin_interactive_move(self)
    }

    fn show_window_menu(&mut self, at: LogicalPosition) -> WindowMenu {
        Win32Window::show_window_menu(self, at)
    }

    /// Return `true`: activating owned popups receive native keys while non-activating list popups
    /// forward navigation keys from their parent.
    fn popups_route_keys_natively(&self) -> bool {
        true
    }

    fn deliver_forwarded_keys(&mut self) {
        // Run event passes immediately for popups with forwarded keys (non-activating popups are
        // never foregrounded).
        let hwnd = self.hwnd;
        for other_hwnd in registry::get_all_window_handles() {
            if other_hwnd == hwnd {
                continue;
            }
            if let Some(wptr) = registry::get_window(other_hwnd) {
                let w = unsafe { &mut *wptr };
                if crate::desktop::shell2::common::transient::has_forwarded_keys(
                    w.common.current_window_state(),
                ) {
                    let r = w.process_window_events(0);
                    w.route_main_window_result(other_hwnd, r);
                }
            }
        }
    }

    fn capture_screen_for_eyedropper(&mut self) -> Option<crate::desktop::eyedropper::Screenshot> {
        crate::desktop::eyedropper::windows::capture(self)
    }

    /// Apply the union of `rects` in client coordinates via `SetWindowRgn` (borderless popups
    /// only; ownership of the region passes to the OS).
    fn apply_window_shape(&mut self, rects: &[azul_layout::cpurender::ShapeRect]) {
        const RGN_OR: i32 = 2;
        if rects.is_empty() {
            return;
        }
        unsafe {
            let gdi32 = &self.win32.gdi32;
            let region = (gdi32.CreateRectRgn)(0, 0, 0, 0);
            if region.is_null() {
                return;
            }
            #[allow(clippy::cast_possible_wrap)] // pixel coordinates
            for r in rects {
                let piece = (gdi32.CreateRectRgn)(
                    r.x as i32,
                    r.y as i32,
                    (r.x + r.width) as i32,
                    (r.y + r.height) as i32,
                );
                if piece.is_null() {
                    continue;
                }
                (gdi32.CombineRgn)(region, region, piece, RGN_OR);
                (gdi32.DeleteObject)(piece);
            }
            // Ownership of `region` passes to the window; no redraw needed,
            // the frame that produced the shape was just presented.
            (self.win32.user32.SetWindowRgn)(self.hwnd, region, 0);
        }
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
        RawWindowHandle::Windows(WindowsHandle {
            hwnd: self.hwnd as *mut std::ffi::c_void,
            hinstance: self.hinstance as *mut std::ffi::c_void,
        })
    }

    fn prepare_callback_invocation(&mut self) -> event::InvokeSingleCallbackBorrows {
        let borrows = self.common.layout_borrows();

        event::InvokeSingleCallbackBorrows {
            layout_window: borrows
                .layout_window
                .expect("Layout window must exist for callback invocation"),
            window_handle: RawWindowHandle::Windows(WindowsHandle {
                hwnd: self.hwnd as *mut std::ffi::c_void,
                hinstance: self.hinstance as *mut std::ffi::c_void,
            }),
            gl_context_ptr: borrows.gl_context_ptr,
            fc_cache_clone: (**borrows.fc_cache).clone(),
            system_style: borrows.system_style.clone(),
            previous_window_state: borrows.previous_window_state,
            current_window_state: borrows.current_window_state,
            renderer_resources: borrows.renderer_resources,
        }
    }

    fn flush_a11y_tree_update(&mut self) {
        // Push pending incremental accessibility tree updates (text edits, caret moves) to UIA.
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

    // Timer Management (Win32 Implementation)

    fn start_timer(&mut self, timer_id: usize, timer: azul_layout::timer::Timer) {
        let interval_ms = timer.tick_millis().min(u32::MAX as u64) as u32;

        // Start Win32 timer
        let win32_timer_id =
            unsafe { (self.win32.user32.SetTimer)(self.hwnd, timer_id, interval_ms, ptr::null()) };

        self.timers.insert(timer_id, win32_timer_id);

        // Also store in layout_window for tick_timers() to work
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .insert(azul_core::task::TimerId { id: timer_id }, timer);
        }
    }

    fn stop_timer(&mut self, timer_id: usize) {
        // Pass the original `nIDEvent` (`timer_id`) to `KillTimer` rather than `SetTimer`'s return
        // value, which is only specified as non-zero when `hwnd != NULL`.
        if self.timers.remove(&timer_id).is_some() {
            unsafe {
                (self.win32.user32.KillTimer)(self.hwnd, timer_id);
            };
        }

        // Remove from layout_window
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .remove(&azul_core::task::TimerId { id: timer_id });
        }
    }

    // Thread Management (Win32 Implementation)

    fn start_thread_poll_timer(&mut self) {
        if self.thread_timer_running.is_none() {
            let interval_ms = self.frame_interval_ms();
            let timer_id = unsafe {
                (self.win32.user32.SetTimer)(
                    self.hwnd,
                    Self::THREAD_POLL_TIMER_ID,
                    interval_ms,
                    ptr::null(),
                )
            };
            self.thread_timer_running = Some(timer_id);
        }
    }

    fn stop_thread_poll_timer(&mut self) {
        // Same nIDEvent contract as stop_timer: kill by the id we registered
        // (THREAD_POLL_TIMER_ID), not by SetTimer's return value.
        if self.thread_timer_running.take().is_some() {
            unsafe {
                (self.win32.user32.KillTimer)(self.hwnd, Self::THREAD_POLL_TIMER_ID);
            };
        }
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
        let hwnd = self.hwnd;
        for other_hwnd in registry::get_all_window_handles() {
            if other_hwnd == hwnd {
                continue;
            }
            if let Some(wptr) = registry::get_window(other_hwnd) {
                let w = unsafe { &mut *wptr };
                w.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                unsafe {
                    (w.win32.user32.InvalidateRect)(other_hwnd, ptr::null(), 0);
                }
            }
        }
    }

    fn adopt_app_mode_in_other_windows(&mut self) {
        // The same registry walk as above; each window adopts the app's
        // mode through its own trigger (restyle, or a rebuild where its
        // `layout()` read the mode), and its caption follows.
        let hwnd = self.hwnd;
        for other_hwnd in registry::get_all_window_handles() {
            if other_hwnd == hwnd {
                continue;
            }
            if let Some(wptr) = registry::get_window(other_hwnd) {
                let w = unsafe { &mut *wptr };
                if w.adopt_app_mode() {
                    w.apply_titlebar_theme();
                    unsafe {
                        (w.win32.user32.InvalidateRect)(other_hwnd, ptr::null(), 0);
                    }
                }
            }
        }
    }

    fn adopt_app_light_in_other_windows(&mut self) {
        let hwnd = self.hwnd;
        for other_hwnd in registry::get_all_window_handles() {
            if other_hwnd == hwnd {
                continue;
            }
            if let Some(wptr) = registry::get_window(other_hwnd) {
                let w = unsafe { &mut *wptr };
                let changed = w
                    .common
                    .layout_window
                    .as_mut()
                    .is_some_and(azul_layout::window::LayoutWindow::adopt_app_light);
                if changed {
                    unsafe {
                        (w.win32.user32.InvalidateRect)(other_hwnd, ptr::null(), 0);
                    }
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
            // Show native Win32 menu. Win32's TrackPopupMenu sizes itself
            // to its items and offers no minimum width short of owner-draw,
            // so `anchor` only reaches the fallback path here.
            self.show_native_menu_at_position(menu, position);
        } else {
            // Show fallback DOM-based menu
            self.show_fallback_menu(menu, position, anchor);
        }
    }

    fn fade_tooltip_window(&mut self, opacity: f32) {
        if let Some(tooltip) = self.tooltip.as_ref() {
            tooltip.set_opacity(opacity);
        }
    }

    fn show_tooltip_window(&mut self, tip: &azul_layout::tooltip::TooltipView) {
        if let Err(e) = self.show_tooltip(tip) {
            log_error!(LogCategory::Window, "Failed to show tooltip: {}", e);
        }
    }

    fn hide_tooltip_window(&mut self) {
        if let Err(e) = self.hide_tooltip() {
            log_error!(LogCategory::Window, "Failed to hide tooltip: {}", e);
        }
    }

    fn window_to_screen(&self) -> Option<azul_layout::placement::WindowToScreen> {
        Some(self.screen_mapping())
    }

    fn sync_window_state(&mut self) {
        Win32Window::sync_window_state(self);
    }
}

impl Win32Window {
    /// Park a built `HMENU` for presentation on a later turn of the message loop, destroying any
    /// already-parked menu so it cannot leak.
    fn park_native_menu(&mut self, of: MenuOf, hmenu: HMENU, screen_x: i32, screen_y: i32) {
        if let Some(stale) = self.pending_native_menu.take() {
            match stale.of {
                MenuOf::Page => unsafe {
                    (self.win32.user32.DestroyMenu)(stale.hmenu);
                },
                MenuOf::Window => {}
            }
        }
        self.pending_native_menu = Some(PendingNativeMenu {
            hmenu,
            of,
            x: screen_x,
            y: screen_y,
        });
        unsafe {
            (self.win32.user32.PostMessageW)(self.hwnd, WM_APP_SHOW_PENDING_MENU, 0, 0);
        }
    }

    /// Show a native Win32 popup menu at the given logical position using `TrackPopupMenu`.
    fn show_native_menu_at_position(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: azul_core::geom::LogicalPosition,
    ) {
        let mut hmenu = unsafe { (self.win32.user32.CreatePopupMenu)() };
        if hmenu.is_null() {
            // Fallback menus have no anchor control, so pass `None`.
            self.show_fallback_menu(menu, position, None);
            return;
        }

        let mut callbacks = BTreeMap::new();
        menu::WindowsMenuBar::recursive_construct_menu(
            &mut hmenu,
            menu.items.as_ref(),
            &mut callbacks,
            &mut Vec::new(),
            &self.win32,
        );

        let dpi_factor = unsafe { self.dpi.hwnd_dpi(self.hwnd as _) } as f32 / 96.0;
        let mut pt = dlopen::POINT {
            x: (position.x * dpi_factor) as i32,
            y: (position.y * dpi_factor) as i32,
        };
        unsafe {
            (self.win32.user32.ClientToScreen)(self.hwnd, &mut pt);
        }

        self.context_menu = Some(callbacks);

        // Park the menu rather than tracking inline so `TrackPopupMenu` runs without `&mut self` held.
        self.park_native_menu(MenuOf::Page, hmenu, pt.x, pt.y);
    }

    /// Show a fallback window-based menu at the given position
    fn show_fallback_menu(
        &mut self,
        menu: &azul_core::menu::Menu,
        position: azul_core::geom::LogicalPosition,
        anchor: Option<azul_core::geom::LogicalRect>,
    ) {
        // `position` and `anchor` are this window's logical px; the menu is
        // placed in them and reaches the screen through the window's mapping.
        let menu_options = crate::desktop::menu::show_menu(
            menu.clone(),
            self.common.system_style.clone(),
            Some(self.screen_mapping()),
            anchor,         // The node the menu was opened for (drives min-width)
            Some(position), // Position for menu
            None,           // No parent menu
            // Menu selections run in this parent window (`run_menu_picks_from_loop`).
            self.common.menu_picks.clone(),
        );

        // Queue window creation request
        log_debug!(
            LogCategory::Window,
            "Queuing fallback menu window at ({}, {}) - will be created in event loop",
            position.x,
            position.y
        );

        self.pending_window_creates.push(menu_options);
    }
}

/// Resolve a parent window's client-area top-left in physical screen pixels for
/// `WindowPosition::RelativeToParentWindow`, returning `None` if there is no parent.
#[allow(clippy::cast_possible_truncation)] // whole screen pixels
fn resolve_windows_parent_origin(parent_window_id: u64) -> Option<(i32, i32)> {
    if parent_window_id == 0 {
        return None;
    }
    let origin = unsafe {
        let wptr = registry::get_window(parent_window_id as usize as HWND)?;
        (*wptr).screen_mapping().content_origin
    };
    Some((origin.x.round() as i32, origin.y.round() as i32))
}

/// Takes the dialogs that hang on `owner` along when it moved: Windows keeps an owned window above
/// its owner, but leaves it where it is.
fn move_attached_dialogs(owner: HWND) {
    use dlopen::constants::{SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER};

    let owner_id = owner as usize as u64;
    for handle in registry::get_all_window_handles() {
        let Some(dialog) = registry::get_window(handle) else {
            continue;
        };
        // SAFETY: a window in the registry lives until it is taken out of it, on this thread.
        let (hangs_here, place, set_window_pos) = unsafe {
            (
                (*dialog).owner_id == owner_id,
                crate::desktop::shell2::common::transient::attached_dialog_position(
                    (*dialog).common.current_window_state(),
                ),
                (*dialog).win32.user32.SetWindowPos,
            )
        };
        if !hangs_here {
            continue;
        }
        let Some(azul_core::window::WindowPosition::RelativeToParentWindow(offset)) = place else {
            continue;
        };
        if let Some((x, y)) = resolve_windows_parent_origin(owner_id) {
            unsafe {
                set_window_pos(
                    handle,
                    ptr::null_mut(),
                    x + offset.x,
                    y + offset.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
}

fn position_window_on_monitor(
    hwnd: HWND,
    monitor_id: azul_core::window::MonitorId,
    position: azul_core::window::WindowPosition,
    size: azul_core::window::WindowSize,
    parent_window_id: u64,
    win32: &dlopen::Win32Libraries,
) {
    use azul_core::window::WindowPosition;

    use crate::desktop::display::get_monitors;

    // Get all available monitors
    let monitors = get_monitors();
    if monitors.len() == 0 {
        return; // No monitors available, use Windows default positioning
    }

    // Determine target monitor
    let target_monitor = monitors
        .as_slice()
        .iter()
        .find(|m| m.monitor_id.index == monitor_id.index)
        .or_else(|| {
            monitors
                .as_slice()
                .iter()
                .find(|m| m.monitor_id.hash == monitor_id.hash && monitor_id.hash != 0)
        })
        .unwrap_or(&monitors.as_slice()[0]); // Fallback to primary

    // Calculate window position
    let (x, y) = match position {
        // a place on the whole desktop, as the window's state reports it
        WindowPosition::Initialized(pos) => (pos.x, pos.y),
        WindowPosition::Uninitialized => {
            // Center on target monitor, scaling logical dimensions to physical monitor pixels.
            let hf = size.get_hidpi_factor().inner.get();
            let window_width = libm::roundf(size.dimensions.width * hf) as isize;
            let window_height = libm::roundf(size.dimensions.height * hf) as isize;

            let center_x =
                target_monitor.position.x + (target_monitor.size.width - window_width) / 2;
            let center_y =
                target_monitor.position.y + (target_monitor.size.height - window_height) / 2;

            (center_x as i32, center_y as i32)
        }
        WindowPosition::RelativeToParentWindow(offset) => {
            // Child window (menu/dropdown/popup): place at parent_top_left +
            // offset. Resolve the parent's absolute origin from the registry;
            // fall back to monitor-relative if the parent is unknown.
            match resolve_windows_parent_origin(parent_window_id) {
                Some((px, py)) => (px + offset.x, py + offset.y),
                None => (
                    (target_monitor.position.x + offset.x as isize) as i32,
                    (target_monitor.position.y + offset.y as isize) as i32,
                ),
            }
        }
    };

    // Move window to calculated position
    unsafe {
        use dlopen::constants::{SWP_NOSIZE, SWP_NOZORDER};
        (win32.user32.SetWindowPos)(
            hwnd,
            ptr::null_mut(), // No Z-order change
            x,
            y,
            0, // Width (ignored with SWP_NOSIZE)
            0, // Height (ignored with SWP_NOSIZE)
            SWP_NOZORDER | SWP_NOSIZE,
        );
    }
}

// IME Position Management

impl Win32Window {
    /// Set IME composition window position and area
    /// Called when ime_position is updated in window state
    pub fn set_ime_composition_window(&self, rect: azul_core::geom::LogicalRect) {
        if let Some(ref imm32) = self.win32.imm32 {
            unsafe {
                let hwnd = self.hwnd;
                let himc = (imm32.ImmGetContext)(hwnd);

                if !himc.is_null() {
                    use dlopen::{
                        CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_RECT, COMPOSITIONFORM, POINT, RECT,
                    };

                    // Scale logical layout caret rect to physical client pixels for `COMPOSITIONFORM`.
                    let hf = self
                        .common
                        .current_window_state()
                        .size
                        .get_hidpi_factor()
                        .inner
                        .get();
                    let left = libm::roundf(rect.origin.x * hf) as i32;
                    let top = libm::roundf(rect.origin.y * hf) as i32;
                    let right = libm::roundf((rect.origin.x + rect.size.width) * hf) as i32;
                    let bottom = libm::roundf((rect.origin.y + rect.size.height) * hf) as i32;
                    let comp_form = COMPOSITIONFORM {
                        dwStyle: CFS_RECT,
                        ptCurrentPos: POINT { x: left, y: top },
                        rcArea: RECT {
                            left,
                            top,
                            right,
                            bottom,
                        },
                    };

                    (imm32.ImmSetCompositionWindow)(himc, &comp_form);

                    // Anchor `CANDIDATEFORM` below the caret's bottom-left corner (`CFS_CANDIDATEPOS`).
                    let cand_form = CANDIDATEFORM {
                        dwIndex: 0,
                        dwStyle: CFS_CANDIDATEPOS,
                        ptCurrentPos: POINT { x: left, y: bottom },
                        rcArea: RECT::default(),
                    };
                    (imm32.ImmSetCandidateWindow)(himc, &cand_form);

                    (imm32.ImmReleaseContext)(hwnd, himc);
                }
            }
        }
    }

    /// Associate or dissociate the window's IME context based on whether an editable node is
    /// focused so the IME candidate window does not activate outside text inputs.
    pub fn sync_ime_enabled_state(&mut self) {
        let Some(ref imm32) = self.win32.imm32 else {
            return;
        };
        let want = self
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.text_edit_manager.has_active_editing());
        if want == self.ime_enabled {
            return;
        }
        unsafe {
            if want {
                // Re-associate the context we saved when disabling.
                (imm32.ImmAssociateContext)(self.hwnd, self.ime_saved_himc);
                self.ime_saved_himc = std::ptr::null_mut();
            } else {
                self.ime_saved_himc = (imm32.ImmAssociateContext)(self.hwnd, std::ptr::null_mut());
            }
        }
        self.ime_enabled = want;
    }

    pub fn sync_ime_position_to_os(&self) {
        use azul_core::window::ImePosition;

        if let ImePosition::Initialized(rect) = self.common.current_window_state().ime_position {
            self.set_ime_composition_window(rect);
        }
    }

    /// Sync the OS IME association and caret/candidate position with the current focus and editing state.
    ///
    /// Called from event routing, `WM_PAINT`, and `regenerate_layout_inner`. Association diffs against
    /// `ime_enabled`, and caret-rect updates are gated on [`event::ImeSyncKey`] changes.
    pub(crate) fn sync_ime_state(&mut self) {
        let key = event::ime_sync_key(
            self.common.current_window_state().window_focused,
            self.common.layout_window.as_ref(),
        );

        // Cheap: diffs against `ime_enabled` internally.
        self.sync_ime_enabled_state();

        if key != self.ime_sync_key {
            self.ime_sync_key = key;
            self.update_ime_position_from_cursor();
            self.sync_ime_position_to_os();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_win32window_struct_size() {
        // Just ensure the struct compiles
        let size = std::mem::size_of::<Win32Window>();
        assert!(size > 0);
    }

    /// Verify `MODAL_LOOP_TIMER_ID` and `THREAD_POLL_TIMER_ID` are distinct (`SetTimer` replaces
    /// existing timers with the same ID).
    #[test]
    fn reserved_win32_timer_ids_do_not_collide() {
        assert_ne!(
            Win32Window::MODAL_LOOP_TIMER_ID,
            Win32Window::THREAD_POLL_TIMER_ID,
            "the modal size/move pump and the thread poll need separate timers"
        );
        // the accessibility poll shares neither: its read must not be taken for a user timer, nor kill one
        assert_ne!(Win32Window::PREFERENCE_POLL_TIMER_ID, Win32Window::THREAD_POLL_TIMER_ID);
        assert_ne!(Win32Window::PREFERENCE_POLL_TIMER_ID, Win32Window::MODAL_LOOP_TIMER_ID);
    }

    /// Verify `win32_xbutton_to_mouse_button` maps the high word of `WM_XBUTTON*` `wParam` to
    /// buttons 4/5 (tested via `common` on all hosts).
    #[test]
    fn xbutton_wparam_names_the_thumb_buttons() {
        use azul_core::events::MouseButton;

        use crate::desktop::shell2::common::event::win32_xbutton_to_mouse_button;

        assert_eq!(
            win32_xbutton_to_mouse_button(0x0001 << 16),
            Some(MouseButton::Other(3))
        );
        assert_eq!(
            win32_xbutton_to_mouse_button(0x0002 << 16),
            Some(MouseButton::Other(4))
        );
    }
}

/// Build an `HICON` from straight-alpha RGBA8 pixels, or `None` if GDI allocation fails.
///
/// `CreateIconIndirect` copies both bitmaps (which are deleted before returning) and requires:
/// - Straight alpha (not premultiplied) in `B,G,R,A` byte order.
/// - Negative `biHeight` for top-down row order.
/// - An all-zero 1bpp AND mask alongside the 32bpp color bitmap.
unsafe fn hicon_from_rgba(
    win32: &dlopen::Win32Libraries,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Option<dlopen::HICON> {
    use dlopen::IconInfo;

    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }

    // BGRA, straight alpha.
    let mut bgra = alloc::vec::Vec::<u8>::with_capacity(w * h * 4);
    for px in rgba[..w * h * 4].chunks_exact(4) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }

    let header = dlopen::BitmapInfoHeader {
        biSize: core::mem::size_of::<dlopen::BitmapInfoHeader>() as u32,
        biWidth: width as i32,
        // Negative height indicates top-down row order.
        biHeight: -(height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: 0, // BI_RGB
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };

    let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
    let color = (win32.gdi32.CreateDIBSection)(
        core::ptr::null_mut(),
        &header,
        0, // DIB_RGB_COLORS
        &mut bits,
        core::ptr::null_mut(),
        0,
    );
    if color.is_null() || bits.is_null() {
        if !color.is_null() {
            (win32.gdi32.DeleteObject)(color);
        }
        return None;
    }
    core::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), bgra.len());

    // 1bpp AND mask, all zero.
    let mask_stride = ((w + 31) / 32) * 4; // 1bpp rows are DWORD-aligned
    let mask_bits = alloc::vec![0u8; mask_stride * h];
    let mask =
        (win32.gdi32.CreateBitmap)(width as i32, height as i32, 1, 1, mask_bits.as_ptr().cast());
    if mask.is_null() {
        (win32.gdi32.DeleteObject)(color);
        return None;
    }

    let info = IconInfo {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = (win32.user32.CreateIconIndirect)(&info);

    // `CreateIconIndirect` copies both bitmaps; delete our handles to avoid GDI leaks.
    (win32.gdi32.DeleteObject)(color);
    (win32.gdi32.DeleteObject)(mask);

    if icon.is_null() {
        None
    } else {
        Some(icon)
    }
}

/// Apply `WindowsWindowOptions::{window_icon, taskbar_icon}` to a live HWND via `WM_SETICON`.
///
/// Updates `ICON_SMALL` (title bar, Alt+Tab) and `ICON_BIG` (unpinned taskbar button); `WM_SETICON`
/// returns the prior icon handle, which is destroyed to prevent leaks.
unsafe fn apply_window_icons(
    win32: &dlopen::Win32Libraries,
    hwnd: HWND,
    options: &azul_core::window::WindowsWindowOptions,
) {
    use azul_core::window::WindowIcon;

    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;

    let mut set = |slot: usize, rgba: &[u8], w: u32, h: u32| {
        if let Some(icon) = hicon_from_rgba(win32, rgba, w, h) {
            let previous = (win32.user32.SendMessageW)(hwnd, WM_SETICON, slot, icon as isize);
            if previous != 0 {
                (win32.user32.DestroyIcon)(previous as dlopen::HICON);
            }
        }
    };

    if let Some(icon) = options.window_icon.as_ref() {
        match icon {
            WindowIcon::Small(i) => set(ICON_SMALL, i.rgba_bytes.as_ref(), 16, 16),
            WindowIcon::Large(i) => set(ICON_BIG, i.rgba_bytes.as_ref(), 32, 32),
        }
    }
    if let Some(t) = options.taskbar_icon.as_ref() {
        set(ICON_BIG, t.rgba_bytes.as_ref(), 256, 256);
    }
    // A window that names no icon has the one of `App::set_app_icon`. Without that one the window class gives it the
    // program's own (`register_window_class`).
    if options.window_icon.is_none() && options.taskbar_icon.is_none() {
        for (w, h, rgba) in crate::desktop::app_icon::default_window_icons().iter().flat_map(|icons| icons.iter()) {
            set(if *w <= 16 { ICON_SMALL } else { ICON_BIG }, rgba, *w, *h);
        }
    }
}

/// Gives every open window the icon of `App::set_app_icon`: `(width, height, RGBA8)`, 16 px for the title bar and one for the
/// taskbar. A window that named its own icon got it when it was made and takes this one now, as an X11 window does.
pub(crate) fn set_icons_of_live_windows(icons: &[(u32, u32, Vec<u8>)]) {
    const WM_SETICON: u32 = 0x0080;
    for hwnd in registry::get_all_window_handles() {
        // SAFETY: the registry holds the windows of this thread that are alive, as the event loop reads them; the handles are ours.
        unsafe {
            let Some(window) = registry::get_window(hwnd) else {
                continue;
            };
            let win32 = &(*window).win32;
            for (w, h, rgba) in icons {
                if let Some(icon) = hicon_from_rgba(win32, rgba, *w, *h) {
                    let slot = usize::from(*w > 16);
                    let previous = (win32.user32.SendMessageW)(hwnd, WM_SETICON, slot, icon as isize);
                    if previous != 0 {
                        (win32.user32.DestroyIcon)(previous as dlopen::HICON);
                    }
                }
            }
        }
    }
}
