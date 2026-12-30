//! macOS windowing and rendering backend built on AppKit/Cocoa.
//!
//! Implements `PlatformWindow` using `NSWindow`, dual `GLView`/`CPUView` render views,
//! `NSMenu`, `NSTextInputClient` IME support, and `CVDisplayLink` vsync pacing.
//!
//! AppKit calls must run on the main thread, and global screen/window coordinates use
//! a bottom-left origin anchored to the primary screen.

use crate::desktop::shell2::common::gpu_trial::Verdict;
use crate::desktop::shell2::common::window_top::{MoveRefusal, WindowMove};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
};

use azul_core::{
    callbacks::LayoutCallbackInfo,
    dom::{DomId, NodeId},
    gl::{GlContextPtr, OptionGlContextPtr},
    hit_test::DocumentId,
    menu::Menu,
    refany::RefAny,
    resources::{DpiScaleFactor, IdNamespace, ImageCache, RendererResources},
    window::{
        HwAcceleration, MacOSHandle, MouseCursorType, RawWindowHandle, RendererType,
        WindowBackgroundMaterial, WindowDecorations, WindowFrame, WindowPosition, WindowSize,
    },
};
use azul_css::corety::OptionU32;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    hit_test::FullHitTest,
    window::{LayoutWindow, ScrollbarDragState},
    window_state::{FullWindowState, WindowCreateOptions},
};
use objc2::{
    define_class,
    msg_send,
    msg_send_id,
    rc::{Allocated, Retained},
    runtime::{Bool, NSObjectProtocol, ProtocolObject, YES},
    AnyThread, // For alloc() method
    ClassType,
    DeclaredClass,
    MainThreadMarker,
    MainThreadOnly,
};
use objc2_app_kit::{
    NSAppKitVersionNumber, NSAppKitVersionNumber10_12, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationTerminateReply,
    NSBackingStoreType, NSBitmapImageRep,
    NSColor, NSCompositingOperation, NSDragOperation, NSDraggingContext, NSDraggingInfo,
    NSDraggingSession, NSDraggingSource, NSEvent, NSEventMask,
    NSEventType, NSFilenamesPboardType, NSMenu, NSMenuItem, NSOpenGLContext, NSOpenGLPixelFormat,
    NSOpenGLPixelFormatAttribute, NSOpenGLView, NSResponder, NSScreen, NSTextInputClient,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSVisualEffectView, NSWindow, NSWindowDelegate,
    NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{
    ns_string, NSAttributedString, NSNotification, NSObject, NSPoint, NSRange, NSRect, NSSize,
    NSString, NSTimer, NSUndoManager,
};
use rust_fontconfig::FcFontCache;

use super::common::debug_server::LogCategory;
use super::common::zoom::{ScreenFrame, Zoom};

/// Number of `windowDidResize:` notifications observed across macOS windows.
pub(super) static WINDOW_DID_RESIZE_SEEN: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
use crate::desktop::{
    shell2::common::{
        self,
        event::{self, PlatformWindow}, // Import event module AND trait
        Compositor,
        CompositorError,
        WindowError,
    },
    wr_translate2::{
        create_program_cache, default_renderer_options, translate_document_id_wr,
        translate_id_namespace_wr, wr_translate_document_id, wr_translate_pipeline_id,
        AsyncHitTester, Compositor as WrCompositor, Notifier, WrRenderApi, WrTransaction,
    },
};
use crate::{impl_platform_window_getters, log_debug, log_error, log_info, log_trace, log_warn};

pub mod accessibility;
pub mod clipboard;
mod color_space;
pub(crate) mod coregraphics;
mod corevideo;
mod events;
mod gl;
#[cfg(test)]
pub(crate) mod headless_gpu;
/// What the active keyboard layout prints on a key: the meaning of a keycode.
pub(crate) mod keyboard_layout;
/// The layer-backed present of the CPU view (A10-06, `AZ_CPU_PRESENT=layer`).
#[cfg_attr(not(feature = "cpurender"), allow(dead_code))]
pub(crate) mod layer_present;
/// A node drag that leaves the window runs on as the system's drag session.
mod os_drag;
pub(crate) mod menu;
pub mod registry;
pub(crate) mod system_style;
mod title_bar;
mod tooltip;
pub mod vsync_ticks;
pub mod after_turn;
/// `<webview>`: `WKWebView`s, `WebKit.framework` loaded at the first one.
mod webview;

use coregraphics::CoreGraphicsFunctions;
use corevideo::CoreVideoFunctions;
use events::HitTestNode;
use gl::GlFunctions;

// IOKit FFI - Power Management (IOPMAssertion)

type IOPMAssertionID = u32;
type IOReturn = i32;

const K_IORETURN_SUCCESS: IOReturn = 0;

// IOPMAssertion types
#[allow(non_upper_case_globals)]
const kIOPMAssertionTypeNoDisplaySleep: &str = "PreventUserIdleDisplaySleep";

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: *const NSString,
        assertion_level: u32,
        assertion_name: *const NSString,
        assertion_id: *mut IOPMAssertionID,
    ) -> IOReturn;

    fn IOPMAssertionRelease(assertion_id: IOPMAssertionID) -> IOReturn;
}

const K_IOPMASSERTION_LEVEL_ON: u32 = 255;

/// Base DPI value (1x scale = 96 DPI on macOS/Windows).
const BASE_DPI: f32 = 96.0;

/// Minimum cursor height for IME candidate window positioning.
const MIN_IME_CURSOR_HEIGHT: f32 = 16.0;

/// The shadow of a borderless dialog: the system casts it from the painted content, once.
#[derive(Clone, Copy, PartialEq, Debug)]
enum DialogShadow {
    /// Any other window: its shadow is the system's own business.
    NoDialog,
    /// A dialog that has not shown its content yet.
    Stale,
    /// Cast for a window of this size.
    CastFor { width: f64, height: f64 },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RenderBackend {
    OpenGL,
    CPU,
}

define_class!(
    // Borderless `NSWindow` defaults to `canBecomeKeyWindow = NO`. Allow popups
    // (color picker, menus) to become key while keeping the parent as main,
    // and attach them via `addChildWindow` so they order with the parent.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulPopupWindow"]
    pub struct PopupWindow;

    impl PopupWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

define_class!(
    // List popup (e.g., WAI-ARIA combobox dropdown) that leaves keyboard focus on
    // its parent field: `canBecomeKeyWindow = NO` prevents `makeKeyAndOrderFront`
    // or clicks from stealing focus; navigation keys forward via `parent_key_route`.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulListPopupWindow"]
    pub struct ListPopupWindow;

    impl ListPopupWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            false
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

/// Logs frame-pacing timestamps (monotonic us from process start) when `AZ_PACE_TRACE=1`
/// across display-link fire, main-queue dirty-marking, `drawRect`, and redraw requests.
#[inline]
fn pace_trace(on: bool, station: &str) {
    if on {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let t0 = START.get_or_init(std::time::Instant::now);
        eprintln!("[pace] {:>10}us {station}", t0.elapsed().as_micros());
    }
}

/// `AZ_PACE_TRACE` of the window a view draws for: a view only knows the pointer back to it.
fn pace_trace_of_window(window_ptr: Option<*mut std::ffi::c_void>) -> bool {
    // SAFETY: the pointer is set while its MacOSWindow lives (the window takes it back before it
    // closes or is freed), and a view draws on the main thread.
    window_ptr.is_some_and(|ptr| unsafe { (*(ptr as *const MacOSWindow)).pace_trace_on() })
}

struct DisplayLinkTarget {
    lock: Mutex<()>,
    alive: std::sync::atomic::AtomicBool,
    window: *mut std::ffi::c_void,
    /// `AZ_PACE_TRACE` of the window's app: the tick runs on CoreVideo's thread, which has no
    /// window to ask.
    pace_trace: bool,
}

// SAFETY: the raw window pointer is only dereferenced under `lock` while
// `alive` is set, by the callback's retain — the main thread flips `alive`
// under the same lock before it releases the window.
unsafe impl Send for DisplayLinkTarget {}
unsafe impl Sync for DisplayLinkTarget {}

/// Wake every registered window (regenerate + redraw) from a context that
/// is not a window - an AppKit completion block, say. Main thread only
/// (the registry is).
pub fn wake_all_windows() {
    for wptr in registry::get_all_window_ptrs() {
        if wptr.is_null() {
            continue;
        }
        let w = unsafe { &mut *wptr };
        w.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        w.request_redraw();
    }
}

/// Queues [`poll_threads_on_main`] on the main dispatch queue when a worker notifies its window.
extern "C" fn wake_main_for_threads() {
    extern "C" {
        static _dispatch_main_q: std::ffi::c_void;
        fn dispatch_async_f(
            queue: *const std::ffi::c_void,
            context: *mut std::ffi::c_void,
            work: extern "C" fn(*mut std::ffi::c_void),
        );
    }
    // SAFETY: libdispatch's main queue lives for the whole process, and the work
    // function takes no context.
    unsafe {
        dispatch_async_f(
            std::ptr::addr_of!(_dispatch_main_q),
            std::ptr::null_mut(),
            poll_threads_on_main,
        );
    }
}

/// The main queue's half of [`wake_main_for_threads`]: every window with workers runs
/// their write-backs now, as its poll timer's tick does.
extern "C" fn poll_threads_on_main(_context: *mut std::ffi::c_void) {
    use crate::desktop::shell2::common::event::PlatformWindow;

    // Taken first: a worker that sends while the windows are polled wakes again.
    let _ = azul_layout::thread::take_thread_wake();
    for wptr in registry::get_all_window_ptrs() {
        if wptr.is_null() {
            continue;
        }
        // SAFETY: the registry holds live windows only, and this runs on the main
        // thread from the run loop, outside every window method.
        let window = unsafe { &mut *wptr };
        let has_threads = window
            .common
            .layout_window
            .as_ref()
            .is_some_and(|lw| !lw.threads.is_empty());
        if !has_threads {
            continue;
        }
        if window.process_timers_and_threads() {
            window.request_redraw();
        }
        window.request_frame_if_pending();
    }
}

/// Arms a fallback timer for an async WebRender scene in flight so [`open_scene_valves_on_main`]
/// triggers a synchronous pass if the renderer wake does not arrive in time.
fn arm_scene_valve() {
    extern "C" {
        static _dispatch_main_q: std::ffi::c_void;
        /// `dispatch_time_t dispatch_time(dispatch_time_t when, int64_t delta)`
        fn dispatch_time(when: u64, delta: i64) -> u64;
        fn dispatch_after_f(
            when: u64,
            queue: *const std::ffi::c_void,
            context: *mut std::ffi::c_void,
            work: extern "C" fn(*mut std::ffi::c_void),
        );
    }
    /// `DISPATCH_TIME_NOW`
    const NOW: u64 = 0;
    // A little past the valve's time, so that the valve is due when this runs.
    let delay = crate::desktop::shell2::common::frame_schedule::FrameSchedule::VALVE
        + std::time::Duration::from_millis(50);
    let delay_ns = i64::try_from(delay.as_nanos()).unwrap_or(i64::MAX);
    // SAFETY: libdispatch's main queue lives for the whole process, and the work
    // function takes no context.
    unsafe {
        dispatch_after_f(
            dispatch_time(NOW, delay_ns),
            std::ptr::addr_of!(_dispatch_main_q),
            std::ptr::null_mut(),
            open_scene_valves_on_main,
        );
    }
}

/// Main-queue callback for [`arm_scene_valve`]: requests a pass on windows whose in-flight
/// scene exceeded the valve timeout, skipping windows whose scene already landed.
extern "C" fn open_scene_valves_on_main(_context: *mut std::ffi::c_void) {
    let now = std::time::Instant::now();
    for wptr in registry::get_all_window_ptrs() {
        if wptr.is_null() {
            continue;
        }
        // SAFETY: the registry holds live windows only, and this runs on the main
        // thread from the run loop, outside every window method.
        let window = unsafe { &mut *wptr };
        if window.frame_schedule.valve_due(now) {
            window.frame_waiting = true;
            window.request_redraw();
        }
    }
}

/// `rect` as the arithmetic of [`Zoom`] takes it.
fn frame_of(rect: NSRect) -> ScreenFrame {
    ScreenFrame { x: rect.origin.x, y: rect.origin.y, width: rect.size.width, height: rect.size.height }
}

/// `frame` as AppKit takes it.
fn ns_rect_of(frame: ScreenFrame) -> NSRect {
    NSRect::new(NSPoint::new(frame.x, frame.y), NSSize::new(frame.width, frame.height))
}

/// The usable part of the screen `window` is on: without the menu bar and the Dock. A window that is
/// not on a screen yet counts for the main one.
fn usable_frame(window: &NSWindow, mtm: MainThreadMarker) -> Option<ScreenFrame> {
    let screen = window.screen().or_else(|| NSScreen::mainScreen(mtm))?;
    Some(frame_of(screen.visibleFrame()))
}

fn primary_screen_height() -> Option<f64> {
    let mtm = MainThreadMarker::new()?;
    unsafe {
        NSScreen::screens(mtm)
            .iter()
            .next()
            .map(|s| s.frame().size.height)
    }
}

mod view_handlers {
    use super::*;
    // Same import the per-method bodies used inline; hoisted here so the shared
    // bodies read identically to the originals.
    use crate::desktop::shell2::macos::events::EventProcessResult;

    pub(super) fn mouse_down(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let loc = unsafe { event.locationInWindow() };
        crate::log_debug!(
            LogCategory::Input,
            "[mouseDown] LEFT at AppKit ({:.1}, {:.1}) (y from the window's bottom edge)",
            loc.x,
            loc.y
        );
        if let Some(window_ptr) = window_ptr {
            // Map Control+click to right-button press and latch so the matching
            // release follows even if Control is released before mouse-up.
            let control_held = unsafe { event.modifierFlags() }
                .contains(objc2_app_kit::NSEventModifierFlags::Control);
            let ctrl_click = azul_layout::context_menu::is_secondary_press(
                &azul_css::system::Platform::MacOs,
                azul_core::events::MouseButton::Left,
                control_held,
            );
            if ctrl_click {
                unsafe {
                    (*(window_ptr as *mut MacOSWindow)).ctrl_click_as_right = true;
                }
                return right_mouse_down(Some(window_ptr), event);
            }
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result =
                    macos_window.handle_mouse_down(event, azul_core::events::MouseButton::Left);
                crate::log_debug!(
                    LogCategory::Input,
                    "[mouseDown] result={:?}, focused={:?}",
                    result,
                    macos_window
                        .common
                        .layout_window
                        .as_ref()
                        .and_then(|lw| lw.focus_manager.get_focused_node().copied())
                );
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn mouse_up(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let loc = unsafe { event.locationInWindow() };
        crate::log_debug!(
            LogCategory::Input,
            "[mouseUp] LEFT at AppKit ({:.1}, {:.1}) (y from the window's bottom edge)",
            loc.x,
            loc.y
        );
        if let Some(window_ptr) = window_ptr {
            // The release of a Control+click (see `mouse_down`): finish it as
            // the right-button release, which presents the context menu the
            // press resolved.
            let latched = unsafe {
                core::mem::take(&mut (*(window_ptr as *mut MacOSWindow)).ctrl_click_as_right)
            };
            if latched {
                return right_mouse_up(Some(window_ptr), event);
            }
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result =
                    macos_window.handle_mouse_up(event, azul_core::events::MouseButton::Left);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn mouse_dragged(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_mouse_move(event);
                macos_window.start_os_drag_if_it_left(event);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn right_mouse_down(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result =
                    macos_window.handle_mouse_down(event, azul_core::events::MouseButton::Right);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    /// Synthesizes a release pass for any mouse buttons still marked down after a native menu
    /// tracking loop exits (which consumes the OS mouse-up event).
    pub(super) fn release_buttons_after_menu(window_ptr: Option<*mut std::ffi::c_void>) {
        let Some(window_ptr) = window_ptr else {
            return;
        };
        unsafe {
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let held = macos_window.common.current_window_state().mouse_state;
            let pressed = NSEvent::pressedMouseButtons() as u64;
            let released =
                crate::desktop::shell2::common::event::buttons_released_meanwhile(&held, pressed);
            if released.is_empty() {
                return;
            }
            for button in released {
                let result = macos_window.release_button_taken_by_menu(button);
                route_result(macos_window, result);
            }
            macos_window.sync_window_state();
        }
    }

    pub(super) fn right_mouse_up(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            // Drop the `&mut MacOSWindow` borrow before calling `popUpMenuPositioningItem:`,
            // because its nested tracking run loop fires common-mode timers that re-borrow the window.
            let pending_menu = unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result =
                    macos_window.handle_mouse_up(event, azul_core::events::MouseButton::Right);
                route_result(macos_window, result);
                macos_window.sync_window_state();
                macos_window.take_pending_context_menu()
            };
            if let Some(pending_menu) = pending_menu {
                present_pending_context_menu(&pending_menu);
                // Drain the picked menu item on a fresh borrow because the nested tracking
                // loop consumed the click and no further `NSEvent` is guaranteed.
                unsafe {
                    (*(window_ptr as *mut MacOSWindow)).drain_loop_work();
                }
                release_buttons_after_menu(Some(window_ptr));
            }
        }
    }

    /// Maps `NSEvent::buttonNumber` (0 = left, 1 = right, 2 = middle, 3+ = extra) to `MouseButton`.
    fn other_mouse_button(event: &NSEvent) -> azul_core::events::MouseButton {
        use azul_core::events::MouseButton;
        match unsafe { event.buttonNumber() } {
            2 => MouseButton::Middle,
            n => MouseButton::Other(n.clamp(0, u8::MAX as isize) as u8),
        }
    }

    pub(super) fn other_mouse_down(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let button = other_mouse_button(event);
                let result = macos_window.handle_mouse_down(event, button);
                route_result(macos_window, result);
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn other_mouse_up(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let button = other_mouse_button(event);
                let result = macos_window.handle_mouse_up(event, button);
                route_result(macos_window, result);
                macos_window.sync_window_state();
            }
        }
    }

    /// Handles non-left mouse drags using the cursor delta and button flags in `mouse_state`.
    pub(super) fn non_left_mouse_dragged(
        window_ptr: Option<*mut std::ffi::c_void>,
        event: &NSEvent,
    ) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_mouse_move(event);
                route_result(macos_window, result);
                macos_window.sync_window_state();
            }
        }
    }

    /// Edit-menu command carried by a responder-chain selector.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum EditCommand {
        Copy,
        Cut,
        Paste,
        SelectAll,
        Undo,
        Redo,
    }

    impl EditCommand {
        /// Returns the shortcut key sequence (primary modifier first, key last) for this command.
        pub(super) fn keys(self) -> Vec<azul_core::window::VirtualKeyCode> {
            use azul_core::window::VirtualKeyCode as K;
            let primary = if azul_core::window::mac_shortcut_conventions() {
                K::LWin
            } else {
                K::LControl
            };
            match self {
                Self::Undo => vec![primary, K::Z],
                Self::Redo => vec![primary, K::LShift, K::Z],
                Self::Cut => vec![primary, K::X],
                Self::Copy => vec![primary, K::C],
                Self::Paste => vec![primary, K::V],
                Self::SelectAll => vec![primary, K::A],
            }
        }
    }

    /// Dispatches an Edit-menu command as its corresponding keystroke (press + release) so user key
    /// handlers can intercept or `prevent_default` before default text-edit actions run.
    ///
    /// AppKit routes menu key equivalents before `keyDown:` and omits `keyUp:` while Cmd is held,
    /// so this releases the letter key immediately while preserving any held Cmd modifier.
    pub(super) fn edit_command(window_ptr: Option<*mut std::ffi::c_void>, cmd: EditCommand) {
        let Some(window_ptr) = window_ptr else { return };
        unsafe {
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let result = macos_window.press_shortcut_keys(&cmd.keys(), "macos.edit_command");
            macos_window.apply_activation_pass_result(result);
            macos_window.sync_window_state();
        }
    }

    /// Forwards trackpad pinch (`magnifyWithEvent:`) into the gesture manager's native override
    /// and runs an event pass.
    ///
    /// `NSEvent::magnification` is a per-event delta; the manager accumulates it across the
    /// gesture phase into a cumulative scale factor.
    pub(super) fn magnify(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let Some(window_ptr) = window_ptr else { return };
        unsafe {
            use azul_layout::managers::gesture::{NativeGestureEvent, TrackpadGesturePhase};
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let magnification = event.magnification() as f32;
            let phase = event.phase();
            let phase = if phase == objc2_app_kit::NSEventPhase::Began {
                TrackpadGesturePhase::Began
            } else if phase == objc2_app_kit::NSEventPhase::Ended
                || phase == objc2_app_kit::NSEventPhase::Cancelled
            {
                TrackpadGesturePhase::Ended
            } else {
                // Changed, Stationary - and a device that reports no phase,
                // whose updates then add up into one long gesture.
                TrackpadGesturePhase::Changed
            };
            let center = macos_window
                .common
                .current_window_state()
                .mouse_state
                .cursor_position
                .get_position()
                .unwrap_or(azul_core::geom::LogicalPosition { x: 0.0, y: 0.0 });
            if let Some(lw) = macos_window.common.layout_window.as_mut() {
                if let Some(pinch) =
                    lw.gesture_drag_manager
                        .trackpad_magnify(phase, magnification, center)
                {
                    lw.gesture_drag_manager
                        .inject_native_gesture(NativeGestureEvent::Pinch(pinch));
                }
            }
            macos_window.snapshot_window_state_baseline("macos.magnify");
            let result = macos_window.process_window_events(0);
            macos_window.apply_activation_pass_result(result);
        }
    }

    /// Handles three-finger `swipeWithEvent:` (`deltaX`/`deltaY` of +-1), applying the same
    /// natural-scrolling sign inversion as scroll-wheel events.
    pub(super) fn swipe(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let Some(window_ptr) = window_ptr else { return };
        unsafe {
            use azul_layout::managers::gesture::{GestureDirection, NativeGestureEvent};
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let to_fingers = if event.isDirectionInvertedFromDevice() {
                1.0
            } else {
                -1.0
            };
            let (dx, dy) = (event.deltaX() * to_fingers, event.deltaY() * to_fingers);
            if dx == 0.0 && dy == 0.0 {
                return;
            }
            let dir = if dx.abs() >= dy.abs() {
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
            if let Some(lw) = macos_window.common.layout_window.as_mut() {
                lw.gesture_drag_manager
                    .inject_native_gesture(NativeGestureEvent::Swipe(dir));
            }
            macos_window.snapshot_window_state_baseline("macos.swipe");
            let result = macos_window.process_window_events(0);
            macos_window.apply_activation_pass_result(result);
        }
    }

    /// Forwards trackpad rotation (`rotateWithEvent:`), converting counterclockwise degrees
    /// from `NSEvent` to clockwise radians for `DetectedRotation`.
    pub(super) fn rotate(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let Some(window_ptr) = window_ptr else { return };
        unsafe {
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let degrees_ccw = event.rotation();
            let center = macos_window
                .common
                .current_window_state()
                .mouse_state
                .cursor_position
                .get_position()
                .unwrap_or(azul_core::geom::LogicalPosition { x: 0.0, y: 0.0 });
            if let Some(lw) = macos_window.common.layout_window.as_mut() {
                use azul_layout::managers::gesture::{DetectedRotation, NativeGestureEvent};
                lw.gesture_drag_manager
                    .inject_native_gesture(NativeGestureEvent::Rotation(DetectedRotation {
                        angle_radians: -degrees_ccw.to_radians(),
                        center,
                        duration_ms: 0, // per-event delta from the OS recognizer
                    }));
            }
            macos_window.snapshot_window_state_baseline("macos.rotate");
            let result = macos_window.process_window_events(0);
            macos_window.apply_activation_pass_result(result);
        }
    }

    /// Handles Force Touch `pressureChangeWithEvent:`, recording `pressure` (0..1 within stage)
    /// and discrete `stage` (0 = none, 1 = click, 2 = force click) on `PenState` (read via `get_pen_pressure`).
    pub(super) fn pressure_change(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let Some(window_ptr) = window_ptr else { return };
        unsafe {
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let pressure = event.pressure();
            let stage = event.stage();
            let position = macos_window
                .common
                .current_window_state()
                .mouse_state
                .cursor_position
                .get_position()
                .unwrap_or(azul_core::geom::LogicalPosition { x: 0.0, y: 0.0 });
            if let Some(lw) = macos_window.common.layout_window.as_mut() {
                lw.gesture_drag_manager
                    .update_trackpad_pressure(position, pressure, stage as i32);
            }
            macos_window.snapshot_window_state_baseline("macos.pressure_change");
            let result = macos_window.process_window_events(0);
            macos_window.apply_activation_pass_result(result);
        }
    }

    /// `tabletPoint:` - see `MacOSWindow::handle_tablet_point`.
    pub(super) fn tablet_point(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let Some(window_ptr) = window_ptr else { return };
        unsafe {
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let result = macos_window.handle_tablet_point(event);
            route_result(macos_window, result);
            macos_window.sync_window_state();
        }
    }

    /// `tabletProximity:` - see `MacOSWindow::handle_tablet_proximity`.
    pub(super) fn tablet_proximity(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let Some(window_ptr) = window_ptr else { return };
        unsafe {
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let result = macos_window.handle_tablet_proximity(event);
            route_result(macos_window, result);
            macos_window.sync_window_state();
        }
    }

    pub(super) fn scroll_wheel(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        let (dx, dy) = unsafe { (event.scrollingDeltaX(), event.scrollingDeltaY()) };
        crate::log_debug!(
            LogCategory::Input,
            "[scrollWheel] dx={:.2}, dy={:.2}",
            dx,
            dy
        );
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_scroll_wheel(event);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                // Sync window title/size/position changed by event callbacks immediately.
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn key_up(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        // Forward to MacOSWindow for handling
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_key_up(event);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn flags_changed(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        // Forward to MacOSWindow for handling
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_flags_changed(event);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn mouse_entered(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_mouse_entered(event);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn mouse_exited(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_mouse_exited(event);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {}
                }
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn mouse_moved(window_ptr: Option<*mut std::ffi::c_void>, event: &NSEvent) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_mouse_move(event);
                match result {
                    EventProcessResult::RegenerateDisplayList => {
                        macos_window
                            .common
                            .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                        macos_window.request_redraw();
                    }
                    EventProcessResult::UpdateDisplayList => {
                        macos_window.common.display_list_dirty = true;
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RequestRedraw => {
                        macos_window.request_redraw();
                    }
                    EventProcessResult::RegenerateLayoutIncremental => {
                        macos_window.apply_incremental_relayout_result();
                    }
                    _ => {} // DoNothing: no redraw needed for move within same node
                }
                macos_window.sync_window_state();
            }
        }
    }

    // `undo:`/`redo:` are handled by the Edit-menu selectors (`edit_command`).

    // File drag-and-drop (`NSDraggingDestination`): extracts `NSFilenamesPboardType`
    // paths and forwards to `MacOSWindow::handle_file_*` for `FileDropManager` updates.

    /// Read the dragged file paths from the drag operation's pasteboard.
    fn extract_dragged_paths(info: &ProtocolObject<dyn NSDraggingInfo>) -> Vec<String> {
        let pasteboard = info.draggingPasteboard();
        let mut paths = Vec::new();
        unsafe {
            // `NSFilenamesPboardType` yields an `NSArray` of `NSString` file paths.
            // Downcast to the base array (the generic `NSArray<NSString>` is not a
            // `DowncastTarget`), then downcast each element individually.
            if let Some(plist) = pasteboard.propertyListForType(NSFilenamesPboardType) {
                if let Ok(array) = plist.downcast::<objc2_foundation::NSArray>() {
                    for element in array.iter() {
                        if let Ok(s) = element.downcast::<NSString>() {
                            paths.push(s.to_string());
                        }
                    }
                }
            }
        }
        paths
    }

    /// Route an `EventProcessResult` to the appropriate redraw/relayout, matching
    /// the inline handling in the mouse/key handlers above.
    unsafe fn route_result(macos_window: &mut MacOSWindow, result: EventProcessResult) {
        match result {
            EventProcessResult::RegenerateDisplayList => {
                macos_window
                    .common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                macos_window.request_redraw();
            }
            EventProcessResult::UpdateDisplayList => {
                macos_window.common.display_list_dirty = true;
                macos_window.request_redraw();
            }
            EventProcessResult::RequestRedraw => {
                macos_window.request_redraw();
            }
            EventProcessResult::RegenerateLayoutIncremental => {
                macos_window.apply_incremental_relayout_result();
            }
            _ => {}
        }
    }

    /// Whether the system's drag session over this window is the one this
    /// window started for its own node drag. Dropped back where it came from
    /// it is no file drop: the in-app drag ended where it left.
    unsafe fn own_os_drag(window_ptr: Option<*mut std::ffi::c_void>) -> bool {
        window_ptr.is_some_and(|ptr| (*(ptr as *const MacOSWindow)).os_drag_running)
    }

    pub(super) fn dragging_entered(
        window_ptr: Option<*mut std::ffi::c_void>,
        info: &ProtocolObject<dyn NSDraggingInfo>,
    ) -> NSDragOperation {
        if unsafe { own_os_drag(window_ptr) } {
            return NSDragOperation::None;
        }
        let paths = extract_dragged_paths(info);
        if paths.is_empty() {
            return NSDragOperation::None;
        }
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                // `draggingLocation` is the live pointer coordinate during an OS drag, a point of
                // the window like a mouse event's.
                let location = info.draggingLocation();
                let position = macos_window.content_point(location);
                let result = macos_window.handle_file_drag_entered(position, paths);
                route_result(macos_window, result);
                macos_window.sync_window_state();
            }
        }
        NSDragOperation::Copy
    }

    pub(super) fn dragging_exited(window_ptr: Option<*mut std::ffi::c_void>) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.handle_file_drag_exited();
                route_result(macos_window, result);
                macos_window.sync_window_state();
            }
        }
    }

    pub(super) fn perform_drag(
        window_ptr: Option<*mut std::ffi::c_void>,
        info: &ProtocolObject<dyn NSDraggingInfo>,
    ) -> bool {
        if unsafe { own_os_drag(window_ptr) } {
            return false;
        }
        let paths = extract_dragged_paths(info);
        if paths.is_empty() {
            return false;
        }
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let location = info.draggingLocation();
                let position = macos_window.content_point(location);
                let result = macos_window.handle_file_drop(position, paths);
                route_result(macos_window, result);
                macos_window.sync_window_state();
            }
            return true;
        }
        false
    }

    /// What the window's node drag lets the drop do, for the system's drag
    /// session it runs as (`draggingSession:sourceOperationMaskForDraggingContext:`).
    pub(super) fn os_drag_operations(window_ptr: Option<*mut std::ffi::c_void>) -> NSDragOperation {
        let Some(window_ptr) = window_ptr else {
            return NSDragOperation::None;
        };
        // SAFETY: the view's back-pointer, valid while the view lives.
        let macos_window = unsafe { &*(window_ptr as *const MacOSWindow) };
        macos_window.os_drag_operations()
    }

    /// The system's drag session ended (dropped on Finder or another app,
    /// refused, or cancelled with Escape): the node drag ends with what the
    /// drop did.
    pub(super) fn os_drag_ended(window_ptr: Option<*mut std::ffi::c_void>, operation: NSDragOperation) {
        if let Some(window_ptr) = window_ptr {
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                let result = macos_window.os_drag_ended(operation);
                route_result(macos_window, result);
                macos_window.sync_window_state();
            }
        }
    }

    /// Responds to `NSView::viewDidChangeEffectiveAppearance` on the main thread, re-reading
    /// system style via `adopt_announced_theme` (bypassing poll throttling) and pumping events.
    pub(super) fn effective_appearance_changed(window_ptr: Option<*mut std::ffi::c_void>) {
        use crate::desktop::shell2::common::event::PlatformWindow;

        let Some(window_ptr) = window_ptr else {
            return;
        };
        unsafe {
            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
            let Some(new_style) = system_style::adopt_announced_theme(&mut macos_window.common)
            else {
                return;
            };
            let _ = macos_window.process_window_events(0);
            macos_window.adopt_system_style(new_style);
            macos_window.request_redraw();
        }
    }
}

// GLView - OpenGL rendering view

/// Instance variables for GLView
pub struct GLViewIvars {
    gl_functions: RefCell<Option<Rc<gl_context_loader::GenericGlContext>>>,
    needs_reshape: Cell<bool>,
    tracking_area: RefCell<Option<Retained<NSTrackingArea>>>,
    mtm: MainThreadMarker,
    window_ptr: Cell<Option<*mut std::ffi::c_void>>,
    /// Set to true by setMarkedText / insertText to prevent handle_key_down
    /// from double-processing the same key event during IME composition.
    ime_key_handled: Cell<bool>,
    /// True when the window background material is non-opaque so AppKit composites GL alpha.
    transparent: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSOpenGLView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulGLView"]
    #[ivars = GLViewIvars]
    pub struct GLView;

    impl GLView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _rect: NSRect) {
            pace_trace(pace_trace_of_window(self.get_window_ptr()), "drawrect-gl-enter");
            log_trace!(LogCategory::Rendering, "[GLView] drawRect: called - this is where ALL rendering happens");

            // Get the back-pointer to our MacOSWindow
            let window_ptr = match self.get_window_ptr() {
                Some(ptr) => ptr,
                None => {
                    log_debug!(LogCategory::Rendering, "[GLView] drawRect: no window (not set up yet, or closed), nothing to draw");
                    return;
                }
            };

            // SAFETY: the pointer is set while its MacOSWindow lives: the window
            // takes it back (`forget_window`) before it closes or is freed,
            // since AppKit may keep the view alive longer.
            unsafe {
                let macos_window = &mut *(window_ptr as *mut MacOSWindow);

                // Make GL context current, update/render WebRender scene, and flushBuffer.
                log_debug!(LogCategory::Rendering, "[GLView] drawRect: render_and_present_in_draw_rect will be called");
                if let Err(e) = macos_window.render_and_present_in_draw_rect() {
                    log_error!(LogCategory::Rendering, "[GLView] drawRect: Error during rendering: {:?}", e);
                }
                let shows_document = macos_window.gpu_shows_document();
                macos_window.reveal_after_first_frame(shows_document);
            }
        }

        #[unsafe(method(prepareOpenGL))]
        fn prepare_opengl(&self) {
            log_debug!(LogCategory::Rendering, "[GLView] prepareOpenGL called!");
            // Load GL functions via dlopen
            match GlFunctions::initialize() {
                Ok(functions) => {
                    log_debug!(LogCategory::Rendering, "[GLView] prepareOpenGL: GL functions loaded successfully");
                    *self.ivars().gl_functions.borrow_mut() = Some(functions.get_context());
                    self.ivars().needs_reshape.set(true);
                }
                Err(e) => {
                    log_error!(LogCategory::Rendering, "Failed to load GL functions: {}", e);
                }
            }
            log_debug!(LogCategory::Rendering, "[GLView] prepareOpenGL done");
        }

        #[unsafe(method(reshape))]
        fn reshape(&self) {
            log_trace!(LogCategory::Rendering, "[GLView] reshape called!");
            let mtm = self.ivars().mtm;

            // Update GL context drawable metrics on resize.
            unsafe {
                if let Some(context) = self.openGLContext() {
                    context.update(mtm);
                }
            }

            // `glViewport` is set per frame during rendering rather than in `reshape`.

            self.ivars().needs_reshape.set(false);
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            !self.ivars().transparent.get()
        }

        /// Never: the view answers every press, and the engine says which one moves the window
        /// (`azul_layout::window_top`). AppKit asks this below a transparent title bar, and its own answer for a view
        /// that is not opaque is yes, which moves the window with a press on a button.
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        // Event Handling

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            view_handlers::mouse_down(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            view_handlers::mouse_up(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            view_handlers::mouse_dragged(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            view_handlers::right_mouse_down(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            view_handlers::right_mouse_up(self.ivars().window_ptr.get(), event);
        }

        // Middle/extra mouse buttons and non-left drags dispatched via NSView responder chain.
        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, event: &NSEvent) {
            view_handlers::other_mouse_down(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            view_handlers::other_mouse_up(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, event: &NSEvent) {
            view_handlers::non_left_mouse_dragged(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, event: &NSEvent) {
            view_handlers::non_left_mouse_dragged(self.ivars().window_ptr.get(), event);
        }

        /// Handles `viewDidChangeEffectiveAppearance` by delegating to `view_handlers::effective_appearance_changed`.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            view_handlers::effective_appearance_changed(self.ivars().window_ptr.get());
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            view_handlers::scroll_wheel(self.ivars().window_ptr.get(), event);
        }

        // Trackpad pinch and rotate gestures injected into the native gesture override.
        #[unsafe(method(magnifyWithEvent:))]
        fn magnify_with_event(&self, event: &NSEvent) {
            view_handlers::magnify(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rotateWithEvent:))]
        fn rotate_with_event(&self, event: &NSEvent) {
            view_handlers::rotate(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(swipeWithEvent:))]
        fn swipe_with_event(&self, event: &NSEvent) {
            view_handlers::swipe(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(pressureChangeWithEvent:))]
        fn pressure_change_with_event(&self, event: &NSEvent) {
            view_handlers::pressure_change(self.ivars().window_ptr.get(), event);
        }

        // Tablet point (pressure/tilt/rotation while stationary) and proximity events.
        #[unsafe(method(tabletPoint:))]
        fn tablet_point(&self, event: &NSEvent) {
            view_handlers::tablet_point(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(tabletProximity:))]
        fn tablet_proximity(&self, event: &NSEvent) {
            view_handlers::tablet_proximity(self.ivars().window_ptr.get(), event);
        }

        // Standard Edit-menu nil-target actions routed through `edit_command`.
        #[unsafe(method(copy:))]
        fn edit_copy(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Copy,
            );
        }

        #[unsafe(method(cut:))]
        fn edit_cut(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Cut,
            );
        }

        #[unsafe(method(paste:))]
        fn edit_paste(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Paste,
            );
        }

        #[unsafe(method(selectAll:))]
        fn edit_select_all(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::SelectAll,
            );
        }

        #[unsafe(method(undo:))]
        fn edit_undo(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Undo,
            );
        }

        #[unsafe(method(redo:))]
        fn edit_redo(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Redo,
            );
        }

        // NSDraggingDestination — file drag-and-drop

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            view_handlers::dragging_entered(self.ivars().window_ptr.get(), info)
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            view_handlers::dragging_entered(self.ivars().window_ptr.get(), info)
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            view_handlers::dragging_exited(self.ivars().window_ptr.get());
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            view_handlers::perform_drag(self.ivars().window_ptr.get(), info)
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // how many letters, never which: they can be those of a password (the key code would name them too)
            let letters = unsafe { event.characters() }.map_or(0, |chars| chars.to_string().chars().count());
            log_trace!(LogCategory::Input, "[IME keyDown] letters={} has_editing={}", letters,
                self.ivars().window_ptr.get().and_then(|ptr| unsafe {
                    let w = &*(ptr as *const MacOSWindow);
                    w.common.layout_window.as_ref()
                }).map(|lw| lw.text_edit_manager.has_active_editing()).unwrap_or(false));

            let has_editing = self.ivars().window_ptr.get().and_then(|ptr| unsafe {
                let w = &*(ptr as *const MacOSWindow);
                w.common.layout_window.as_ref()
            }).map(|lw| lw.text_edit_manager.has_active_editing()).unwrap_or(false);

            if has_editing {
                self.ivars().ime_key_handled.set(false);
                // Route through `inputContext.handleEvent` rather than `interpretKeyEvents` so
                // modern marked-text IME composition runs instead of falling through to `doCommandBySelector`.
                let ime_handled_by_context = unsafe {
                    if let Some(ctx) = self.inputContext() {
                        log_trace!(LogCategory::Input, "[IME keyDown] calling inputContext.handleEvent...");
                        ctx.handleEvent(event)
                    } else {
                        log_warn!(LogCategory::Input, "[IME keyDown] inputContext() returned None!");
                        false
                    }
                };
                // Only skip `handle_key_down` when IME actually invoked `setMarkedText` or `insertText`;
                // `handleEvent` also returns true for arrow keys during non-composing navigation.
                let ime_consumed = self.ivars().ime_key_handled.get();
                log_trace!(LogCategory::Input, "[IME keyDown] inputContext returned, ime_handled_by_context={}, ime_key_handled={}", ime_handled_by_context, ime_consumed);
                if ime_consumed {
                    if let Some(window_ptr) = self.ivars().window_ptr.get() {
                        unsafe {
                            use crate::desktop::shell2::common::event::PlatformWindow;
                            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                            macos_window.common.display_list_dirty = true;
                            macos_window.request_redraw();
                            // Run the event pass so focus finalize, window-state sync, and
                            // text-input callbacks execute immediately (`insertText:`/`setMarkedText:`
                            // already captured their baseline snapshot).
                            let result = macos_window.process_window_events(0);
                            macos_window.apply_activation_pass_result(result);
                            macos_window.sync_window_state();
                        }
                    }
                    return;
                }
            }

            log_trace!(LogCategory::Input, "[IME keyDown] falling through to handle_key_down");
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    use crate::desktop::shell2::macos::events::EventProcessResult;
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    let result = macos_window.handle_key_down(event);
                    match result {
                        EventProcessResult::RegenerateDisplayList => {
                            macos_window.common.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                            macos_window.request_redraw();
                        }
                        EventProcessResult::UpdateDisplayList => {
                            macos_window.common.display_list_dirty = true;
                            macos_window.request_redraw();
                        }
                        EventProcessResult::RequestRedraw => {
                            macos_window.request_redraw();
                        }
                        EventProcessResult::RegenerateLayoutIncremental => {
                            macos_window.apply_incremental_relayout_result();
                        }
                        _ => {}
                    }
                    // Same trailing sync the mouse handlers perform: a key
                    // callback that changes title / size / position otherwise
                    // reached the NSWindow only on the next mouse event.
                    macos_window.sync_window_state();
                }
            }
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            view_handlers::key_up(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            view_handlers::flags_changed(self.ivars().window_ptr.get(), event);
        }

        // `undo:`/`redo:` are already registered on `edit_undo`/`edit_redo` above;
        // duplicate registrations in `define_class!` abort class registration in `objc2`.

        #[unsafe(method(validateUserInterfaceItem:))]
        fn validate_user_interface_item(&self, item: &ProtocolObject<dyn NSObjectProtocol>) -> Bool {
            // Check if we can undo/redo and enable/disable menu items accordingly
            use objc2::sel;
            use objc2::runtime::{AnyObject, Sel};

            // Try to get the action from the item (if it's an NSMenuItem)
            let action: Option<Sel> = unsafe {
                let obj = item as *const _ as *const AnyObject;
                objc2::msg_send![obj, action]
            };

            if action == Some(sel!(undo:)) {
                if let Some(window_ptr) = self.ivars().window_ptr.get() {
                    unsafe {
                        let macos_window = &*(window_ptr as *const MacOSWindow);
                        return Bool::from(macos_window.can_undo());
                    }
                }
                return Bool::from(false);
            } else if action == Some(sel!(redo:)) {
                if let Some(window_ptr) = self.ivars().window_ptr.get() {
                    unsafe {
                        let macos_window = &*(window_ptr as *const MacOSWindow);
                        return Bool::from(macos_window.can_redo());
                    }
                }
                return Bool::from(false);
            }

            Bool::from(true) // Default: enable other items
        }

        /// Timer tick method - called by NSTimer with repeats:true
        /// This method invokes expired timers and thread callbacks via the stored MacOSWindow pointer.
        #[unsafe(method(tickTimers:))]
        fn tick_timers(&self, _sender: Option<&NSObject>) {
            use crate::desktop::shell2::common::event::PlatformWindow;

            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    // Backstop poll for appearance facets without a view callback (accent color,
                    // UI font, reduce transparency). Main-thread-only because `NSApp.effectiveAppearance`
                    // is read here; self-throttled so unchanged frames skip work.
                    let new_style =
                        system_style::adopt_observed_theme(
                            &mut macos_window.common,
                        );
                    let theme_changed = new_style.is_some();
                    if let Some(new_style) = new_style {
                        let _ = macos_window.process_window_events(0);
                        // Full rebuild or restyle, decided from what the app's
                        // `layout()` declared it reads — see
                        // `PlatformWindow::adopt_system_style`.
                        if macos_window.adopt_system_style(new_style) {
                            // The adoption raised the notice: the pass that tells the window's
                            // `SystemStyleChanged` listeners (the one above ran before it).
                            let _ = macos_window.process_window_events(0);
                        }
                    }
                    let needs_redraw = macos_window.process_timers_and_threads();
                    if needs_redraw || theme_changed {
                        // Use `request_redraw()` so `redraw_requested` survives to `drawRect`
                        // (otherwise timer-driven scroll updates hit the early-return gate).
                        macos_window.request_redraw();
                    }
                    // Whatever else the pass left owed (the display link no
                    // longer polls for it).
                    macos_window.request_frame_if_pending();
                }
            }
            // Note: NSTimer with repeats:true automatically reschedules itself
        }

        /// Presents a queued context menu on a later run-loop turn after all `&mut MacOSWindow`
        /// borrows have ended (the tracking loop fires common-mode timers that re-borrow the window).
        #[unsafe(method(presentPendingMenu:))]
        fn present_pending_menu(&self, _sender: Option<&NSObject>) {
            let pending = {
                let window_ptr = self.ivars().window_ptr.get();
                window_ptr.and_then(|window_ptr| unsafe {
                    (*(window_ptr as *mut MacOSWindow)).take_pending_context_menu()
                })
            };
            if let Some(pending) = pending {
                present_pending_context_menu(&pending);
                // Drain menu action immediately on a fresh short-lived borrow because the
                // modal tracking loop consumed the click and no follow-up `NSEvent` is guaranteed.
                let window_ptr = self.ivars().window_ptr.get();
                if let Some(window_ptr) = window_ptr {
                    unsafe {
                        (*(window_ptr as *mut MacOSWindow)).drain_loop_work();
                    }
                }
                view_handlers::release_buttons_after_menu(window_ptr);
            }
        }

        #[unsafe(method_id(initWithFrame:pixelFormat:))]
        fn init_with_frame_pixel_format(
            this: Allocated<Self>,
            frame: NSRect,
            pixel_format: Option<&NSOpenGLPixelFormat>,
        ) -> Option<Retained<Self>> {
            // Get MainThreadMarker - we're guaranteed to be on main thread in init
            let mtm = MainThreadMarker::new().expect("init must be called on main thread");

            let this = this.set_ivars(GLViewIvars {
                gl_functions: RefCell::new(None),
                needs_reshape: Cell::new(true),
                tracking_area: RefCell::new(None),
                mtm,
                window_ptr: Cell::new(None),
                ime_key_handled: Cell::new(false),
                transparent: Cell::new(false),
            });
            unsafe {
                msg_send_id![super(this), initWithFrame: frame, pixelFormat: pixel_format]
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            // Remove old tracking area if exists
            if let Some(old_area) = self.ivars().tracking_area.borrow_mut().take() {
                unsafe {
                    self.removeTrackingArea(&old_area);
                }
            }

            // Create new tracking area for mouse enter/exit/move events
            let bounds = unsafe { self.bounds() };
            // `ListPopupWindow` is never key, so track while app-active instead of key-only.
            let list_popup = self
                .window()
                .is_some_and(|w| w.isKindOfClass(ListPopupWindow::class()));
            let activity = if list_popup {
                NSTrackingAreaOptions::ActiveInActiveApp
            } else {
                NSTrackingAreaOptions::ActiveInKeyWindow
            };
            let options = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::MouseMoved
                | activity
                | NSTrackingAreaOptions::InVisibleRect;

            let tracking_area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    bounds,
                    options,
                    Some(self),
                    None,
                )
            };

            unsafe {
                self.addTrackingArea(&tracking_area);
            }

            *self.ivars().tracking_area.borrow_mut() = Some(tracking_area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            view_handlers::mouse_entered(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, event: &NSEvent) {
            view_handlers::mouse_exited(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            view_handlers::mouse_moved(self.ivars().window_ptr.get(), event);
        }

    }

    // `NSTextInputClient` protocol impl for IME Unicode composition.
    // Methods must live inside this protocol impl block for `objc2` validation; bodies
    // delegate to shared `ime_*` helpers with this view's window pointer, height, and latch.
    unsafe impl NSTextInputClient for GLView {
        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            let has = self
                .get_window_ptr()
                .is_some_and(|ptr| unsafe { ime_has_marked_text(ptr as *const MacOSWindow) });
            log_trace!(LogCategory::Input, "[IME hasMarkedText] -> {}", has);
            has
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            match self.get_window_ptr() {
                Some(ptr) => unsafe { ime_marked_range(ptr as *const MacOSWindow) },
                None => ns_range_not_found(),
            }
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            match self.get_window_ptr() {
                Some(ptr) => unsafe { ime_selected_range(ptr as *const MacOSWindow) },
                // A real insertion point rather than NSNotFound: "no insertion
                // point" stops AppKit sending insertText: at all.
                None => NSRange { location: 0, length: 0 },
            }
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(
            &self,
            string: &NSObject,
            selected_range: NSRange,
            replacement_range: NSRange,
        ) {
            self.ivars().ime_key_handled.set(true);
            if let Some(ptr) = self.get_window_ptr() {
                unsafe {
                    ime_set_marked_text(ptr as *mut MacOSWindow, string, selected_range, replacement_range);
                }
            }
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            log_trace!(LogCategory::Input, "[IME unmarkText] composition cancelled");
            if let Some(ptr) = self.get_window_ptr() {
                unsafe { ime_unmark_text(ptr as *mut MacOSWindow) };
            }
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes_for_marked_text(&self) -> Retained<objc2_foundation::NSArray> {
            log_trace!(LogCategory::Input, "[IME validAttributesForMarkedText] called");
            unsafe { objc2_foundation::NSArray::new() }
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn attributed_substring_for_proposed_range(
            &self,
            range: NSRange,
            actual_range: *mut NSRange,
        ) -> Option<Retained<NSAttributedString>> {
            // No `?`: define_class! wraps this return in its own type.
            match self.get_window_ptr() {
                Some(ptr) => unsafe {
                    ime_attributed_substring(ptr as *const MacOSWindow, range, actual_range)
                },
                None => None,
            }
        }

        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, string: &NSObject, replacement_range: NSRange) {
            self.ivars().ime_key_handled.set(true);
            if let Some(ptr) = self.get_window_ptr() {
                unsafe { ime_insert_text(ptr as *mut MacOSWindow, string, replacement_range) };
            }
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index_for_point(&self, point: NSPoint) -> usize {
            match self.get_window_ptr() {
                Some(ptr) => unsafe {
                    ime_character_index_for_point(
                        ptr as *const MacOSWindow,
                        self.frame().size.height,
                        point,
                    )
                },
                None => objc2_foundation::NSNotFound as usize,
            }
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect_for_character_range(
            &self,
            range: NSRange,
            actual_range: *mut NSRange,
        ) -> NSRect {
            match self.get_window_ptr() {
                Some(ptr) => unsafe {
                    ime_first_rect_for_character_range(
                        ptr as *const MacOSWindow,
                        self.frame().size.height,
                        range,
                        actual_range,
                    )
                },
                None => {
                    log_trace!(LogCategory::Input, "[IME firstRect] no window_ptr");
                    NSRect::ZERO
                }
            }
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command_by_selector(&self, selector: objc2::runtime::Sel) {
            log_trace!(LogCategory::Input, "[IME doCommandBySelector] selector={:?}", selector.name());
            // Don't call super — prevents NSBeep for "unhandled" commands.
            // Don't set ime_key_handled — arrow keys / backspace / enter should
            // still fall through to handle_key_down for processing.
        }
    }

    // `NSDraggingSource` for OS drag sessions (`start_os_drag_if_it_left`), delegating to
    // shared `view_handlers::os_drag_*` helpers.
    unsafe impl NSObjectProtocol for GLView {}

    unsafe impl NSDraggingSource for GLView {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn dragging_source_operations(
            &self,
            _session: &NSDraggingSession,
            _context: NSDraggingContext,
        ) -> NSDragOperation {
            view_handlers::os_drag_operations(self.ivars().window_ptr.get())
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn dragging_session_ended(
            &self,
            _session: &NSDraggingSession,
            _screen_point: NSPoint,
            operation: NSDragOperation,
        ) {
            view_handlers::os_drag_ended(self.ivars().window_ptr.get(), operation);
        }
    }
);

// CPUView - CPU rendering view

/// Instance variables for CPUView
pub struct CPUViewIvars {
    framebuffer: RefCell<Vec<u8>>,
    width: Cell<usize>,
    height: Cell<usize>,
    /// Whether `framebuffer` holds the last presented frame. Resizing clears/reallocates
    /// the buffer; while false, `native_target_ptr` refuses direct rendering and
    /// `update_framebuffer` requires a full copy to revalidate.
    fb_content_valid: Cell<bool>,
    needs_redraw: Cell<bool>,
    tracking_area: RefCell<Option<Retained<NSTrackingArea>>>,
    mtm: MainThreadMarker,
    window_ptr: Cell<Option<*mut std::ffi::c_void>>,
    /// Set to true by setMarkedText / insertText during IME composition.
    ime_key_handled: Cell<bool>,
    /// Cached NSBitmapImageRep reused across frames (only reallocated on resize).
    /// Eliminates ~1.8 MB/frame allocation churn at 800x600.
    cached_bitmap: RefCell<Option<Retained<NSBitmapImageRep>>>,
    cached_bitmap_w: Cell<usize>,
    cached_bitmap_h: Cell<usize>,
    /// `true` until the first full copy into a (re)allocated `cached_bitmap`:
    /// after that only the dirty rows are copied per `drawRect` (see
    /// `dirty_rows_to_copy`).
    cached_bitmap_stale: Cell<bool>,
    /// Non-opaque flag for transparent background materials; draws with Copy compositing
    /// so stale pixels do not accumulate under transparent regions.
    transparent: Cell<bool>,
    /// Clear color (RGB) used to fill a newly resized framebuffer before rendering.
    blank_rgb: Cell<[u8; 3]>,
    /// True when the framebuffer holds only the resize blank fill rather than a rendered frame;
    /// forces the next present to copy in full (`CPUView::shows_blank`).
    fb_blank: Cell<bool>,
    /// Backing pixels per point the framebuffer was last sized with (`0.0`
    /// before the first `drawRect:`): pixels kept across a resize are only
    /// the frame before while this stays the same.
    backing_scale: Cell<f64>,
    /// Top-down `(x0, x1, y0, y1)` spans currently being drawn inside `drawRect:`;
    /// frames rendered during `drawRect:` skip re-invalidating covered rects.
    drawing_spans: RefCell<Vec<(usize, usize, usize, usize)>>,
    /// Latched true if Core Graphics retains the `CGImage` data provider after drawing,
    /// permanently switching this view to the safe bitmap-copy path.
    cg_tripped: Cell<bool>,
    /// Core Animation layer state for `AZ_CPU_PRESENT=layer` (`layer_present::LayerHost`).
    layer_host: RefCell<layer_present::LayerHost>,
}

/// Returns the RGBA resize-fill pixel for `CPUView` (`[0, 0, 0, 0]` when transparent).
fn blank_frame_pixel(transparent: bool, clear: [u8; 3]) -> [u8; 4] {
    if transparent {
        [0, 0, 0, 0]
    } else {
        [clear[0], clear[1], clear[2], 255]
    }
}

#[cfg(test)]
mod blank_frame_tests {
    use super::blank_frame_pixel;

    /// A see-through window (a popup with rounded corners) shows what lies
    /// behind it until its first frame is in: a white fill would flash a
    /// white box where the popup opens.
    #[test]
    fn a_see_through_windows_blank_frame_is_clear_not_white() {
        assert_eq!(blank_frame_pixel(true, [32, 33, 36]), [0, 0, 0, 0]);
    }

    /// Verifies an opaque window's blank resize fill uses its background clear color instead of white.
    #[test]
    fn an_opaque_windows_blank_frame_is_its_background() {
        assert_eq!(blank_frame_pixel(false, [32, 33, 36]), [32, 33, 36, 255]);
        assert_eq!(blank_frame_pixel(false, [255, 255, 255]), [255, 255, 255, 255]);
    }
}

/// Converts a bottom-left backing-pixel dirty rect into top-down `(x0, x1, y0, y1)` copy spans.
///
/// Returns the full framebuffer bounds when `full` is true or the dirty rect is degenerate.
fn dirty_rows_to_copy(
    full: bool,
    dirty: (f64, f64, f64, f64),
    width: usize,
    height: usize,
) -> (usize, usize, usize, usize) {
    // bottom-left origin -> top-down rows: the arithmetic is shared (and
    // tested on every platform) in `present_geometry`.
    azul_layout::window::present_geometry::rows_of_bottom_left_rect(full, dirty, width, height)
}

/// Computes the `CPUView` framebuffer size in backing pixels using [`frame_size_px`]
/// (`ceil(points * scale)` in `f32`) so it matches the renderer output without rescaling.
///
/// [`frame_size_px`]: azul_layout::window::present_geometry::frame_size_px
pub(crate) fn cpu_view_framebuffer_size(bounds_pt: (f64, f64), scale: f64) -> (usize, usize) {
    let (w, h) = azul_layout::window::present_geometry::frame_size_px(
        bounds_pt.0 as f32,
        bounds_pt.1 as f32,
        scale as f32,
    );
    (w as usize, h as usize)
}

/// Converts a top-down buffer-pixel present rect into bottom-left view points for
/// `setNeedsDisplayInRect:` (`x' = x / s`, `y' = (fb_h - (y + h)) / s`), matching [`dirty_rows_to_copy`].
pub(crate) fn present_rect_in_view_points(
    rect: (u32, u32, u32, u32),
    fb_h: usize,
    scale: f64,
) -> (f64, f64, f64, f64) {
    let fb_h = u32::try_from(fb_h).unwrap_or(u32::MAX);
    let (x, y, w, h) = azul_layout::window::present_geometry::flip_rect_y(rect, fb_h);
    let s = if scale > 0.0 { scale } else { 1.0 };
    (
        f64::from(x) / s,
        f64::from(y) / s,
        f64::from(w) / s,
        f64::from(h) / s,
    )
}

/// Converts a top-down half-open span `(x0, x1, y0, y1)` into bottom-left bitmap coordinates
/// for `NSBitmapImageRep` (`height` is the bitmap/frame height).
pub(crate) fn bitmap_source_rect(
    span: (usize, usize, usize, usize),
    height: usize,
) -> (f64, f64, f64, f64) {
    let (x0, x1, y0, y1) = span;
    (
        x0 as f64,
        height.saturating_sub(y1) as f64,
        x1.saturating_sub(x0) as f64,
        y1.saturating_sub(y0) as f64,
    )
}

/// CPU presentation flags parsed from the comma-separated `AZ_CPU_PRESENT` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CpuPresentOptions {
    /// Draw directly from the framebuffer via `CGImage` without copying rows (default true;
    /// `AZ_CPU_PRESENT=bitmap` falls back to copying into `NSBitmapImageRep`).
    pub cgimage: bool,
    /// Re-invalidate rects even when already covered by the active `drawRect:` (`twice`; default false).
    pub twice: bool,
    /// Enable Core Animation layer-backed presentation for pan/zoom reference frames (`layer`; default false).
    pub layer: bool,
}

impl Default for CpuPresentOptions {
    fn default() -> Self {
        Self {
            cgimage: true,
            twice: false,
            layer: false,
        }
    }
}

/// `AZ_CPU_PRESENT=bitmap,twice,layer` as options.
pub(crate) fn parse_cpu_present_options(value: &str) -> CpuPresentOptions {
    let mut options = CpuPresentOptions::default();
    for word in value.split(',') {
        match word.trim() {
            "bitmap" => options.cgimage = false,
            "cgimage" => options.cgimage = true,
            "twice" => options.twice = true,
            "layer" => options.layer = true,
            _ => {}
        }
    }
    options
}

/// Returns the number of frame-sized buffers retained by `CPUView` (1 for `cgimage`, 2 for `bitmap`).
pub(crate) fn view_frame_buffers(options: CpuPresentOptions) -> usize {
    if options.cgimage {
        1
    } else {
        2
    }
}

/// The [`CpuPresentOptions`] of an app: `AZ_CPU_PRESENT` as its environment asked at its start
/// (`ShellSettings::cpu_present`), parsed once for each window it opens.
fn cpu_present_options_of(shell: &crate::desktop::shell_settings::ShellSettings) -> CpuPresentOptions {
    shell
        .cpu_present
        .as_deref()
        .map(parse_cpu_present_options)
        .unwrap_or_default()
}

/// Returns the top-down span `(x0, x1, y0, y1)` wholly inside a bottom-left backing-pixel rect,
/// forming the inward counterpart of [`dirty_rows_to_copy`].
pub(crate) fn rows_inside_backing_rect(
    rect: (f64, f64, f64, f64),
    width: usize,
    height: usize,
) -> (usize, usize, usize, usize) {
    let (x, y, w, h) = rect;
    if !(w > 0.0 && h > 0.0) || width == 0 || height == 0 {
        return (0, 0, 0, 0);
    }
    let fw = width as f64;
    let fh = height as f64;
    let x0 = x.ceil().clamp(0.0, fw) as usize;
    let x1 = (x + w).floor().clamp(0.0, fw) as usize;
    let y0 = (fh - (y + h)).ceil().clamp(0.0, fh) as usize;
    let y1 = (fh - y).floor().clamp(0.0, fh) as usize;
    (x0, x1.max(x0), y0, y1.max(y0))
}

/// Filters `rects` down to those not wholly covered by any single span in `being_drawn`,
/// preventing double-presentation when rendering inside `drawRect:` (e.g. live resize).
pub(crate) fn rects_left_to_invalidate(
    rects: &[(u32, u32, u32, u32)],
    being_drawn: &[(usize, usize, usize, usize)],
) -> Vec<(u32, u32, u32, u32)> {
    rects
        .iter()
        .copied()
        .filter(|&(x, y, w, h)| {
            let (x0, y0) = (x as usize, y as usize);
            let (x1, y1) = (x0 + w as usize, y0 + h as usize);
            !being_drawn
                .iter()
                .any(|&(dx0, dx1, dy0, dy1)| dx0 <= x0 && x1 <= dx1 && dy0 <= y0 && y1 <= dy1)
        })
        .collect()
}

/// Resizes the top-down RGBA8 framebuffer in place from `old` to `new` pixels.
///
/// When `keep` is true, preserves the shared top-left region (moving rows forward when
/// shrinking width, or backward when growing) and fills newly exposed areas with `blank`.
pub(crate) fn resize_framebuffer(
    fb: &mut Vec<u8>,
    old: (usize, usize),
    new: (usize, usize),
    keep: bool,
    blank: [u8; 4],
) {
    fn fill(pixels: &mut [u8], blank: [u8; 4]) {
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.copy_from_slice(&blank);
        }
    }
    let (old_w, old_h) = old;
    let (new_w, new_h) = new;
    let new_len = new_w * new_h * 4;
    if !(keep && old_w > 0 && old_h > 0 && fb.len() >= old_w * old_h * 4) {
        fb.clear();
        fb.resize(new_len, 0);
        fill(fb, blank);
        return;
    }
    let (kept_w, kept_h) = (old_w.min(new_w), old_h.min(new_h));
    let (old_stride, new_stride) = (old_w * 4, new_w * 4);
    let kept_bytes = kept_w * 4;
    if new_w <= old_w {
        // Shorter (or equal) rows: every row moves towards the start, and a
        // row's new place ends before the next row's old place begins.
        if new_w < old_w {
            for row in 0..kept_h {
                fb.copy_within(row * old_stride..row * old_stride + kept_bytes, row * new_stride);
            }
        }
        fb.resize(new_len, 0);
    } else {
        // Longer rows: grow first, then move from the last row backwards, so
        // a row's new place never covers a row that has not moved yet.
        if fb.len() < new_len {
            fb.resize(new_len, 0);
        }
        for row in (0..kept_h).rev() {
            fb.copy_within(row * old_stride..row * old_stride + kept_bytes, row * new_stride);
        }
        fb.truncate(new_len);
    }
    // What the kept part does not cover: right of it, and below it.
    if kept_w < new_w {
        for row in 0..kept_h {
            fill(&mut fb[row * new_stride + kept_bytes..(row + 1) * new_stride], blank);
        }
    }
    fill(&mut fb[kept_h * new_stride..], blank);
}

/// Returns a 256 px-aligned staging bitmap size for `width` x `height`, or `None` if `have`
/// already fits without exceeding twice the target area (reducing live-resize allocations).
pub(crate) fn bitmap_size_to_allocate(
    width: usize,
    height: usize,
    have: Option<(usize, usize)>,
) -> Option<(usize, usize)> {
    const STEP: usize = 256;
    let want = (
        width.div_ceil(STEP).max(1) * STEP,
        height.div_ceil(STEP).max(1) * STEP,
    );
    match have {
        Some((w, h)) if w >= width && h >= height && w * h <= 2 * want.0 * want.1 => None,
        _ => Some(want),
    }
}

/// How many bytes the view copies out of the framebuffer to present the span
/// `(x0, x1, y0, y1)`: all of the span's with the bitmap in between, none
/// when AppKit draws from the framebuffer itself (`cgimage`).
pub(crate) fn present_copy_bytes(options: CpuPresentOptions, span: (usize, usize, usize, usize)) -> usize {
    let (x0, x1, y0, y1) = span;
    if options.cgimage {
        0
    } else {
        x1.saturating_sub(x0) * y1.saturating_sub(y0) * 4
    }
}

/// Why a window gives its regenerable memory back (A9-09, A10-26).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemoryRelease {
    /// Nobody sees the window: it is in the Dock, or the app is hidden (Cmd-H).
    NotShown,
    /// The system warns that memory is getting short (the window may be on
    /// screen).
    PressureWarn,
    /// The system is critically short of memory.
    PressureCritical,
}

/// What one release gives back. Everything in it is made again by the frames
/// that follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReleasePlan {
    /// Release `CpuBackend` caches (kept group surfaces, halos, turned text pictures, compositor layers).
    pub compositor: bool,
    /// The glyph cache's older generation.
    pub glyph_generation: bool,
    /// The CPU view's staging bitmap (only there with `AZ_CPU_PRESENT=bitmap`).
    pub staging_bitmap: bool,
    /// WebRender's caches (textures, glyphs, GPU cache: uploaded again from
    /// the templates it keeps).
    pub webrender_caches: bool,
    /// The allocator's free pages, back to the system.
    pub free_pages: bool,
}

/// Computes the [`ReleasePlan`] for `reason`; returns an empty plan when `keep` is true.
///
/// Hidden windows and critical pressure flush all caches; memory warnings keep WebRender
/// caches on potentially visible windows to avoid texture re-upload hitches.
pub(crate) fn release_plan(reason: MemoryRelease, keep: bool) -> ReleasePlan {
    if keep {
        return ReleasePlan {
            compositor: false,
            glyph_generation: false,
            staging_bitmap: false,
            webrender_caches: false,
            free_pages: false,
        };
    }
    ReleasePlan {
        compositor: true,
        glyph_generation: true,
        staging_bitmap: true,
        webrender_caches: reason != MemoryRelease::PressureWarn,
        free_pages: true,
    }
}

/// Maps macOS memory-pressure flags (`DISPATCH_MEMORYPRESSURE_WARN` 0x02, `_CRITICAL` 0x04;
/// ignores `_NORMAL` 0x01) to `MemoryRelease`.
pub(crate) fn memory_release_for_pressure(flags: usize) -> Option<MemoryRelease> {
    if flags & memory_pressure::CRITICAL != 0 {
        Some(MemoryRelease::PressureCritical)
    } else if flags & memory_pressure::WARN != 0 {
        Some(MemoryRelease::PressureWarn)
    } else {
        None
    }
}

impl MacOSWindow {
    /// What the environment asked of this window's app, read once at its start
    /// (`AppShared::settings`).
    fn shell_settings(&self) -> &crate::desktop::shell_settings::ShellSettings {
        &self.common.app.settings().shell
    }

    /// `AZ_PACE_TRACE=1`: the timeline of the frame-pacing pipeline ([`pace_trace`]).
    fn pace_trace_on(&self) -> bool {
        self.shell_settings().pace_trace
    }

    /// `AZ_KEEP_CACHES_MINIMIZED=1`: A9-09's switch, for every release (the Dock,
    /// Cmd-H, memory pressure).
    fn keep_caches(&self) -> bool {
        self.shell_settings().keep_caches_minimized
    }

    /// Returns whether hidden windows release all text halo pictures (`true` by default;
    /// `AZ_HALO_RELEASE=lists` retains halos still referenced by display lists).
    fn halo_release_is_full(&self) -> bool {
        self.shell_settings().halo_release_full
    }

    /// Returns whether `set_cursor` calls `-[NSCursor set]` unconditionally (`AZ_CURSOR_SET_ALWAYS=1`)
    /// instead of skipping when `NSCursor::currentCursor` already matches.
    fn cursor_is_set_on_every_call(&self) -> bool {
        self.shell_settings().cursor_set_always
    }
}

/// Every open window gives back what `reason` asks for. Main thread.
fn release_memory_of_every_window(reason: MemoryRelease) {
    for window in registry::get_all_window_ptrs() {
        // SAFETY: a registered window is alive; this runs on the main thread,
        // from an AppKit delegate callback or from the main queue (the
        // precedent of `windowDidMiniaturize:` and of the vsync tick).
        unsafe { (*window).release_regenerable_memory(reason) };
    }
}

/// The system's memory-pressure events, delivered on the main queue (A10-26).
mod memory_pressure {
    use std::ffi::c_void;

    /// `DISPATCH_MEMORYPRESSURE_WARN`.
    pub const WARN: usize = 0x02;
    /// `DISPATCH_MEMORYPRESSURE_CRITICAL`.
    pub const CRITICAL: usize = 0x04;

    extern "C" {
        static _dispatch_source_type_memorypressure: c_void;
        static _dispatch_main_q: c_void;
        fn dispatch_source_create(
            source_type: *const c_void,
            handle: usize,
            mask: usize,
            queue: *const c_void,
        ) -> *mut c_void;
        fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
        fn dispatch_source_set_event_handler_f(
            source: *mut c_void,
            handler: Option<extern "C" fn(*mut c_void)>,
        );
        fn dispatch_source_get_data(source: *mut c_void) -> usize;
        fn dispatch_resume(object: *mut c_void);
    }

    /// The handler: its context is the source itself, which says the level.
    extern "C" fn on_memory_pressure(source: *mut c_void) {
        // SAFETY: `source` is the live source this handler was installed on.
        let flags = unsafe { dispatch_source_get_data(source) };
        if let Some(reason) = super::memory_release_for_pressure(flags) {
            // A panic must not cross into libdispatch.
            let _ = crate::desktop::recoverable_panic::catch(|| {
                super::release_memory_of_every_window(reason);
            });
        }
    }

    /// Ask the system, once per process, to say when memory gets short
    /// (warning and critical). The source lives as long as the process.
    pub fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // SAFETY: the documented way to make and start a dispatch source;
            // the type and the main queue are process-wide statics.
            unsafe {
                let source = dispatch_source_create(
                    core::ptr::addr_of!(_dispatch_source_type_memorypressure),
                    0,
                    WARN | CRITICAL,
                    core::ptr::addr_of!(_dispatch_main_q),
                );
                if source.is_null() {
                    return;
                }
                dispatch_set_context(source, source);
                dispatch_source_set_event_handler_f(source, Some(on_memory_pressure));
                dispatch_resume(source);
            }
        });
    }
}

/// Returns whether the accessibility tree is built eagerly after every layout
/// (`AZ_A11Y_EAGER=1`, debug server, or E2E runner attached).
#[cfg(feature = "a11y")]
impl MacOSWindow {
    fn a11y_eager(&self) -> bool {
        a11y_eager_for(
            self.shell_settings().a11y_eager.as_deref(),
            crate::desktop::shell2::common::debug_server::is_debug_enabled(),
        )
    }
}

/// The rule of [`a11y_eager`]: `AZ_A11Y_EAGER` set to anything but `0`, or a
/// debug / E2E reader attached.
#[cfg(feature = "a11y")]
pub(crate) fn a11y_eager_for(env: Option<&str>, debug_reader: bool) -> bool {
    debug_reader || env.is_some_and(|value| value != "0" && !value.is_empty())
}

/// Computes `(paint, present)` frame damage for a flushed GPU frame.
///
/// When WebRender receives a zero partial-present budget and returns no `dirty` rects,
/// paint damage is `Full`; `flushBuffer` always presents the full surface (`Full`).
fn gpu_frame_damage(
    dirty: &[azul_core::geom::LogicalRect],
) -> (
    crate::desktop::shell2::headless::FrameDamage,
    crate::desktop::shell2::headless::FrameDamage,
) {
    use crate::desktop::shell2::headless::FrameDamage;
    let paint = if dirty.is_empty() {
        FrameDamage::Full
    } else {
        FrameDamage::Rects(dirty.to_vec())
    };
    (paint, FrameDamage::Full)
}

/// Logs persistent size mismatches between rendered CPU frames and the `CPUView` framebuffer
/// (after 3 consecutive mismatched frames, then every 600 frames), which force slow rescaling.
fn note_cpu_frame_size(frame: (usize, usize), view: (usize, usize)) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static MISMATCHED_IN_A_ROW: AtomicU32 = AtomicU32::new(0);
    if frame == view {
        MISMATCHED_IN_A_ROW.store(0, Ordering::Relaxed);
        return;
    }
    let n = MISMATCHED_IN_A_ROW.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if n == 3 || n % 600 == 0 {
        log_error!(
            LogCategory::Rendering,
            "[CPUView] the frame is {}x{} px and the view's framebuffer {}x{} px, {} frames in a \
             row: every present rescales the whole frame (slow, and not pixel-exact)",
            frame.0,
            frame.1,
            view.0,
            view.1,
            n
        );
    }
}

/// Copies top-down RGBA8 span `(x0..x1, y0..y1)` into `bitmap` and draws it 1:1 into `to`
/// in the current graphics context. Returns false without reading out of bounds if sizes mismatch.
///
/// # Safety
/// Must run on the main thread with a current `NSGraphicsContext` (`drawRect:` or test bitmap context).
pub(crate) unsafe fn draw_framebuffer_span(
    bitmap: &NSBitmapImageRep,
    framebuffer: &[u8],
    width: usize,
    height: usize,
    span: (usize, usize, usize, usize),
    from: NSRect,
    to: NSRect,
) -> bool {
    let (x0, x1, y0, y1) = span;
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    // Read AppKit's `bytesPerRow` rather than assuming `width * 4` since the sRGB bitmap may pad rows.
    let stride = width * 4;
    let dst_stride = usize::try_from(bitmap.bytesPerRow()).unwrap_or(0);
    let dst_rows = usize::try_from(bitmap.pixelsHigh()).unwrap_or(0);
    let dst = bitmap.bitmapData();
    let fits = x1 <= width
        && y1 <= height
        && height <= dst_rows
        && stride <= dst_stride
        && framebuffer.len() >= stride * height;
    if dst.is_null() || !fits {
        log_error!(
            LogCategory::Rendering,
            "[CPUView] not presenting rows {}..{} x columns {}..{} of a {}x{} frame: framebuffer \
             {} bytes, bitmap {} rows of {} bytes (null: {})",
            y0,
            y1,
            x0,
            x1,
            width,
            height,
            framebuffer.len(),
            dst_rows,
            dst_stride,
            dst.is_null()
        );
        return false;
    }
    {
        // Our own part of a present: the framebuffer rows into the bitmap.
        let _rows = azul_layout::probe::Probe::span("draw_rect_cpu_rows");
        let n = (x1 - x0) * 4;
        for row in y0..y1 {
            // In bounds: `row < height`, `x1 <= width`, so the source ends at
            // most at `stride * height <= framebuffer.len()` and the
            // destination at most at `dst_stride * dst_rows`.
            std::ptr::copy_nonoverlapping(
                framebuffer.as_ptr().add(row * stride + x0 * 4),
                dst.add(row * dst_stride + x0 * 4),
                n,
            );
        }
    }
    // AppKit's part: the bitmap's span into the view's backing store.
    let _draw = azul_layout::probe::Probe::span("draw_rect_cpu_appkit");
    bitmap.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
        to,
        from,
        NSCompositingOperation::Copy,
        1.0,
        false,
        None,
    )
}

/// Core Graphics and Core Foundation, as far as the `cgimage` present needs
/// them (A10-06). Opaque pointers: the types are never looked into.
mod cg_present {
    use std::ffi::c_void;

    use objc2_foundation::NSRect;

    /// `kCGImageAlphaPremultipliedLast | kCGBitmapByteOrderDefault`: the bytes
    /// of a pixel in memory are R, G, B, A, alpha premultiplied: the
    /// renderer's layout.
    pub const RGBA8_PREMULTIPLIED: u32 = 1;
    /// `kCGRenderingIntentDefault`.
    pub const INTENT_DEFAULT: i32 = 0;
    /// `kCGBlendModeCopy`: the source replaces the destination, alpha and all
    /// (what `NSCompositingOperation::Copy` is on the bitmap path).
    pub const BLEND_COPY: i32 = 17;
    /// `kCGInterpolationNone`: one frame pixel is one backing pixel.
    pub const INTERPOLATION_NONE: i32 = 1;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        pub static kCGColorSpaceSRGB: *const c_void;
        pub fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut c_void;
        pub fn CGColorSpaceRelease(space: *mut c_void);
        pub fn CGDataProviderCreateWithData(
            info: *mut c_void,
            data: *const c_void,
            size: usize,
            release: Option<extern "C" fn(*mut c_void, *const c_void, usize)>,
        ) -> *mut c_void;
        pub fn CGDataProviderRelease(provider: *mut c_void);
        pub fn CGImageCreate(
            width: usize,
            height: usize,
            bits_per_component: usize,
            bits_per_pixel: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
            provider: *mut c_void,
            decode: *const f64,
            should_interpolate: bool,
            intent: i32,
        ) -> *mut c_void;
        pub fn CGImageCreateWithImageInRect(image: *mut c_void, rect: NSRect) -> *mut c_void;
        pub fn CGImageRelease(image: *mut c_void);
        pub fn CGContextSaveGState(context: *mut c_void);
        pub fn CGContextRestoreGState(context: *mut c_void);
        pub fn CGContextSetBlendMode(context: *mut c_void, mode: i32);
        pub fn CGContextSetInterpolationQuality(context: *mut c_void, quality: i32);
        pub fn CGContextDrawImage(context: *mut c_void, rect: NSRect, image: *mut c_void);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub fn CFGetRetainCount(object: *const c_void) -> isize;
    }
}

/// What [`draw_framebuffer_span_cg`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CgDraw {
    /// Span was drawn and no external reference retained the framebuffer's `CGImage` provider.
    Drawn,
    /// The span is drawn, but something kept the image's data provider after
    /// our own references were released: it may read the framebuffer later.
    DrawnButHeld,
    /// Span was not drawn (missing context, out-of-bounds span, or image creation failure).
    NotDrawn,
}

/// Draws top-down RGBA8 span `(x0..x1, y0..y1)` directly from `framebuffer` via `CGImage`
/// (`CGImageCreateWithImageInRect` + `CGContextDrawImage` in copy mode) without copying rows.
///
/// Checks the data provider's retain count after releasing local references so callers detect
/// if Core Graphics held onto the buffer ([`CgDraw::DrawnButHeld`]).
///
/// # Safety
/// Must run on the main thread with a current `NSGraphicsContext`; `framebuffer` must not be mutated during the call.
pub(crate) unsafe fn draw_framebuffer_span_cg(
    framebuffer: &[u8],
    width: usize,
    height: usize,
    span: (usize, usize, usize, usize),
    to: NSRect,
) -> CgDraw {
    use std::ffi::c_void;

    let (x0, x1, y0, y1) = span;
    let stride = width * 4;
    if x1 <= x0 || y1 <= y0 || x1 > width || y1 > height || framebuffer.len() < stride * height {
        return CgDraw::NotDrawn;
    }
    let Some(ns_context) = objc2_app_kit::NSGraphicsContext::currentContext() else {
        return CgDraw::NotDrawn;
    };
    // The context as an opaque pointer (whatever smart pointer holds it).
    let cg_context = ns_context.CGContext();
    let context = (&*cg_context) as *const _ as *mut c_void;

    let _draw = azul_layout::probe::Probe::span("draw_rect_cpu_cgimage");
    let space = cg_present::CGColorSpaceCreateWithName(cg_present::kCGColorSpaceSRGB);
    if space.is_null() {
        return CgDraw::NotDrawn;
    }
    let provider = cg_present::CGDataProviderCreateWithData(
        std::ptr::null_mut(),
        framebuffer.as_ptr().cast::<c_void>(),
        stride * height,
        None,
    );
    if provider.is_null() {
        cg_present::CGColorSpaceRelease(space);
        return CgDraw::NotDrawn;
    }
    let image = cg_present::CGImageCreate(
        width,
        height,
        8,
        32,
        stride,
        space,
        cg_present::RGBA8_PREMULTIPLIED,
        provider,
        std::ptr::null(),
        false,
        cg_present::INTENT_DEFAULT,
    );
    let part = if image.is_null() {
        std::ptr::null_mut()
    } else {
        cg_present::CGImageCreateWithImageInRect(
            image,
            NSRect::new(
                NSPoint::new(x0 as f64, y0 as f64),
                NSSize::new((x1 - x0) as f64, (y1 - y0) as f64),
            ),
        )
    };
    let drawn = !part.is_null();
    if drawn {
        cg_present::CGContextSaveGState(context);
        cg_present::CGContextSetBlendMode(context, cg_present::BLEND_COPY);
        cg_present::CGContextSetInterpolationQuality(context, cg_present::INTERPOLATION_NONE);
        cg_present::CGContextDrawImage(context, to, part);
        cg_present::CGContextRestoreGState(context);
        cg_present::CGImageRelease(part);
    }
    if !image.is_null() {
        cg_present::CGImageRelease(image);
    }
    cg_present::CGColorSpaceRelease(space);
    // Ours is the one reference left, unless the context kept the image.
    let held = cg_present::CFGetRetainCount(provider.cast_const()) > 1;
    cg_present::CGDataProviderRelease(provider);
    match (drawn, held) {
        (true, false) => CgDraw::Drawn,
        (true, true) => CgDraw::DrawnButHeld,
        (false, false) => CgDraw::NotDrawn,
        // Not drawn and still held: treated as held, the caller keeps the
        // framebuffer alive either way.
        (false, true) => CgDraw::DrawnButHeld,
    }
}

/// Computes layout safe-area insets (`top, left, bottom, right` in points) by subtracting
/// `titlebar_band` from the top inset so `FullSizeContentView` titlebars remain usable.
fn layout_safe_area_insets(
    view: (f64, f64, f64, f64),
    titlebar_band: f64,
) -> (f64, f64, f64, f64) {
    let (top, left, bottom, right) = view;
    ((top - titlebar_band).max(0.0), left, bottom, right)
}

/// Computes `NSTitlebarContainerView` frame and close/minimize/zoom button origins (bottom-left
/// coordinates) from a top-left `traffic_light_position` and AppKit's `pitch` (LTR only).
fn traffic_light_frames(
    window_height: f64,
    container_width: f64,
    position: (f64, f64),
    button: (f64, f64),
    pitch: f64,
) -> ((f64, f64, f64, f64), [(f64, f64); 3]) {
    let x = position.0.max(0.0);
    let y = position.1.max(0.0);
    let height = button.1 + 2.0 * y;
    let container = (0.0, window_height - height, container_width, height);
    let origins = [(x, y), (x + pitch, y), (x + 2.0 * pitch, y)];
    (container, origins)
}

/// Computes [`TitlebarGeometry::around_controls`] from the content-view titlebar band,
/// content dimensions, and visible standard button frames (bottom-left coordinates).
///
/// [`TitlebarGeometry::around_controls`]: azul_css::system::TitlebarGeometry::around_controls
fn titlebar_report(
    band: f64,
    content: (f64, f64),
    buttons: &[(f64, f64, f64, f64)],
) -> azul_css::system::TitlebarReport {
    use azul_css::system::{TitlebarControls, TitlebarGeometry, TitlebarReport};

    if band < 0.5 {
        return TitlebarReport::NoArea;
    }
    let (width, height) = content;
    let controls = buttons.iter().fold(None, |all: Option<TitlebarControls>, &(x, y, w, h)| {
        // From the content's top, as CSS measures.
        let top = (height - (y + h)) as f32;
        let button = TitlebarControls {
            left: x as f32,
            top,
            right: (x + w) as f32,
            bottom: top + h as f32,
        };
        Some(all.map_or(button, |all| TitlebarControls {
            left: all.left.min(button.left),
            top: all.top.min(button.top),
            right: all.right.max(button.right),
            bottom: all.bottom.max(button.bottom),
        }))
    });
    let band = band as f32;
    TitlebarReport::Measured(controls.map_or(
        TitlebarGeometry {
            height: band,
            left: 0.0,
            right: 0.0,
        },
        |controls| TitlebarGeometry::around_controls(band, width as f32, controls),
    ))
}

/// Returns true when the window background material is non-opaque so the GL surface composites alpha.
fn gl_surface_see_through(material: WindowBackgroundMaterial) -> bool {
    material != WindowBackgroundMaterial::Opaque
}

#[cfg(test)]
mod gl_surface_tests {
    //! Verifies which background materials enable transparent GL/CPU surface compositing.

    use azul_core::window::WindowBackgroundMaterial as Material;

    use super::gl_surface_see_through;

    #[test]
    fn every_window_that_is_not_opaque_shows_the_desktop_through_its_gl_surface() {
        for material in [
            Material::Opaque,
            Material::Transparent,
            Material::Sidebar,
            Material::Menu,
            Material::HUD,
            Material::Titlebar,
            Material::MicaAlt,
        ] {
            assert_eq!(
                gl_surface_see_through(material),
                material != Material::Opaque,
                "{material:?}"
            );
        }
    }

    /// A non-modal `Dialog` is a popup window with the Transparent
    /// material, so its rounded corners are real corners. (A modal one is an
    /// opaque framed dialog window.)
    #[test]
    fn a_popup_dialogs_window_shows_the_app_through_its_corners_on_the_gpu() {
        assert!(gl_surface_see_through(Material::Transparent));
        assert!(!gl_surface_see_through(Material::Opaque));
    }
}

#[cfg(test)]
mod traffic_light_tests {
    use super::traffic_light_frames;

    /// Verifies traffic-light container sizing and bottom-left button origins in a 600pt window.
    #[test]
    fn the_traffic_lights_sit_where_the_window_option_puts_them() {
        let (container, origins) =
            traffic_light_frames(600.0, 800.0, (20.0, 18.0), (14.0, 16.0), 20.0);
        assert_eq!(
            container,
            (0.0, 548.0, 800.0, 52.0),
            "the container: pinned to the window's top, 16 + 2 * 18 tall, as wide as it was"
        );
        assert_eq!(
            origins,
            [(20.0, 18.0), (40.0, 18.0), (60.0, 18.0)],
            "close at x 20, minimize and zoom at AppKit's own pitch"
        );
        let close_top_from_window_top = container.3 - (origins[0].1 + 16.0);
        assert_eq!(close_top_from_window_top, 18.0, "the close button's top is 18pt down");
    }

    /// The lights cannot leave the window: a position above or left of its
    /// corner is the corner.
    #[test]
    fn a_traffic_light_position_outside_the_window_is_its_corner() {
        let (container, origins) =
            traffic_light_frames(600.0, 800.0, (-5.0, -3.0), (14.0, 16.0), 20.0);
        assert_eq!(container, (0.0, 584.0, 800.0, 16.0));
        assert_eq!(origins, [(0.0, 0.0), (20.0, 0.0), (40.0, 0.0)]);
    }
}

#[cfg(test)]
mod titlebar_report_tests {
    use azul_css::system::{TitlebarGeometry, TitlebarReport};

    use super::titlebar_report;

    /// Verifies measured titlebar geometry matches the centered 52pt row model for `(20, 18)`.
    #[test]
    fn measured_traffic_lights_take_the_room_the_engine_models_for_them() {
        let buttons = [
            (20.0, 566.0, 14.0, 16.0),
            (40.0, 566.0, 14.0, 16.0),
            (60.0, 566.0, 14.0, 16.0),
        ];
        assert_eq!(
            titlebar_report(28.0, (800.0, 600.0), &buttons),
            TitlebarReport::Measured(TitlebarGeometry {
                height: 52.0,
                left: 94.0,
                right: 0.0,
            })
        );
    }

    /// Full screen hides the title bar, and a standard one sits above the
    /// content: no band, no area.
    #[test]
    fn no_band_is_no_area() {
        let buttons = [(12.0, 578.0, 14.0, 16.0)];
        assert_eq!(
            titlebar_report(0.0, (800.0, 600.0), &buttons),
            TitlebarReport::NoArea
        );
    }

    /// A title bar whose buttons are all hidden is the band alone.
    #[test]
    fn a_band_without_buttons_takes_no_room() {
        assert_eq!(
            titlebar_report(28.0, (800.0, 600.0), &[]),
            TitlebarReport::Measured(TitlebarGeometry {
                height: 28.0,
                left: 0.0,
                right: 0.0,
            })
        );
    }
}

#[cfg(test)]
mod safe_area_tests {
    use super::layout_safe_area_insets;

    /// `NoTitle` and `NoTitleAutoInject` run the content under a transparent
    /// titlebar so the app can draw its own title row there; the content
    /// view reports that 28pt band as its top safe-area inset.
    #[test]
    fn a_window_drawn_under_its_titlebar_is_not_inset_by_it() {
        assert_eq!(
            layout_safe_area_insets((28.0, 0.0, 0.0, 0.0), 28.0),
            (0.0, 0.0, 0.0, 0.0)
        );
    }

    /// Verifies fullscreen notch safe-area insets are preserved when the titlebar band is zero.
    #[test]
    fn the_camera_housing_still_insets_a_fullscreen_window() {
        assert_eq!(
            layout_safe_area_insets((32.0, 0.0, 0.0, 0.0), 0.0),
            (32.0, 0.0, 0.0, 0.0)
        );
    }

    /// A band can never make an inset negative.
    #[test]
    fn a_band_larger_than_the_inset_leaves_zero() {
        assert_eq!(
            layout_safe_area_insets((10.0, 0.0, 0.0, 0.0), 28.0),
            (0.0, 0.0, 0.0, 0.0)
        );
    }
}

#[cfg(test)]
mod dirty_rows_tests {
    use super::dirty_rows_to_copy;

    #[test]
    fn only_the_dirty_rows_are_copied_flipped_from_the_views_bottom_left_origin() {
        // 100x80 buffer: bottom-left y 20..50 maps to top-down rows 30..60.
        assert_eq!(
            dirty_rows_to_copy(false, (10.0, 20.0, 20.0, 30.0), 100, 80),
            (10, 30, 30, 60)
        );
        // Fractional edges widen outward (floor/ceil), never inward.
        assert_eq!(
            dirty_rows_to_copy(false, (10.5, 20.5, 19.0, 29.0), 100, 80),
            (10, 30, 30, 60)
        );
        // A rect beyond the framebuffer is clamped, not out-of-bounds.
        assert_eq!(
            dirty_rows_to_copy(false, (90.0, -5.0, 50.0, 20.0), 100, 80),
            (90, 100, 65, 80)
        );
    }

    #[test]
    fn a_fresh_bitmap_or_an_empty_rect_copies_everything_once() {
        assert_eq!(
            dirty_rows_to_copy(true, (10.0, 20.0, 20.0, 30.0), 100, 80),
            (0, 100, 0, 80)
        );
        assert_eq!(
            dirty_rows_to_copy(false, (0.0, 0.0, 0.0, 0.0), 100, 80),
            (0, 100, 0, 80)
        );
        assert_eq!(
            dirty_rows_to_copy(false, (0.0, 0.0, 5.0, 5.0), 0, 0),
            (0, 0, 0, 0)
        );
    }
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulCPUView"]
    #[ivars = CPUViewIvars]
    pub struct CPUView;

    impl CPUView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty_rect: NSRect) {
            pace_trace(pace_trace_of_window(self.get_window_ptr()), "drawrect-cpu-enter");
            // The whole draw of a CPU frame (AZ_PROFILE=cpu), next to its relayout.
            let _probe = azul_layout::probe::Probe::span("draw_rect_cpu");
            let bounds = unsafe { self.bounds() };
            // Convert to backing pixels (2x on Retina)
            let backing = unsafe { self.convertRectToBacking(bounds) };
            // Backing pixels per point, and the framebuffer's size from it:
            // the renderer's own rounding (`cpu_view_framebuffer_size`).
            let scale = if bounds.size.width > 0.0 {
                backing.size.width / bounds.size.width
            } else {
                1.0
            };
            let (width, height) =
                cpu_view_framebuffer_size((bounds.size.width, bounds.size.height), scale);

            let ivars = self.ivars();

            // Scale changed (moved to another display): previous framebuffer content cannot be kept.
            let previous_scale = ivars.backing_scale.get();
            let scale_changed = previous_scale > 0.0 && (previous_scale - scale).abs() > 1e-6;
            ivars.backing_scale.set(scale);

            // Resize framebuffer if view bounds changed
            let current_width = ivars.width.get();
            let current_height = ivars.height.get();

            // Resizing refills newly exposed pixels with `blank`; record `size_changed` so
            // the frame repaints rather than blitting an empty resize fill.
            let size_changed = current_width != width || current_height != height;
            if size_changed {
                ivars.width.set(width);
                ivars.height.set(height);
                let blank = blank_frame_pixel(ivars.transparent.get(), ivars.blank_rgb.get());
                let mut fb = ivars.framebuffer.borrow_mut();
                // Keep the top-left region across resizes so only newly exposed strips repaint.
                let kept = current_width > 0
                    && current_height > 0
                    && fb.len() >= current_width * current_height * 4
                    && ivars.fb_content_valid.get()
                    && !scale_changed;
                // In place, each kept pixel written once (A10-14).
                resize_framebuffer(
                    &mut fb,
                    (current_width, current_height),
                    (width, height),
                    kept,
                    blank,
                );
                // Without a frame to keep (none drawn yet), a partial present
                // against this buffer would leave everything outside its rects
                // blank: the next present goes through a full copy.
                ivars.fb_content_valid.set(kept);
                if !kept {
                    // Buffer holds only the blank fill; force the next present to copy in full.
                    ivars.fb_blank.set(true);
                }
            }

            // What this very pass draws (A10-13): a frame rendered below does
            // not have to mark it as needing display again.
            // The window this view draws for says how it presents (`AZ_CPU_PRESENT`).
            let present = ivars
                .window_ptr
                .get()
                // SAFETY: as `pace_trace_of_window`.
                .map_or_else(CpuPresentOptions::default, |ptr| unsafe {
                    (*(ptr as *const MacOSWindow)).cpu_present
                });
            if !present.twice {
                *ivars.drawing_spans.borrow_mut() = self.spans_being_drawn(dirty_rect, width, height);
            }

            // Render CPU frames when dirty or `redraw_requested` is set (covers physics-timer
            // scroll offsets that do not toggle layout dirty flags).
            if let Some(window_ptr) = ivars.window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut std::ffi::c_void as *mut MacOSWindow);
                    // Force repaint on resize so `render_and_present_in_draw_rect` does not
                    // skip rendering and leave the blank fill visible.
                    if size_changed {
                        macos_window.redraw_requested = true;
                    }
                    if size_changed
                        || !macos_window.common.display_list_initialized
                        || macos_window.common.regeneration_pending()
                        || macos_window.common.display_list_dirty
                        || macos_window.redraw_requested
                    {
                        let _ = macos_window.render_and_present_in_draw_rect();
                    }
                }
            }

            // Blit only the dirty region; rects marked from here onward belong to the next frame.
            ivars.drawing_spans.borrow_mut().clear();

            // A10-06 (the default; `AZ_CPU_PRESENT=bitmap` is the other): AppKit draws the dirty part
            // straight from the framebuffer (a `CGImage` over its memory): no
            // rows are copied, and no bitmap is kept beside the framebuffer.
            let mut drawn_from_framebuffer = false;
            if present.cgimage && !ivars.cg_tripped.get() {
                let framebuffer = ivars.framebuffer.borrow();
                let dirty_px = unsafe { self.convertRectToBacking(dirty_rect) };
                let span = dirty_rows_to_copy(
                    false,
                    (
                        dirty_px.origin.x,
                        dirty_px.origin.y,
                        dirty_px.size.width,
                        dirty_px.size.height,
                    ),
                    width,
                    height,
                );
                let (fx, fy, fw, fh) = bitmap_source_rect(span, height);
                let to_pt = unsafe {
                    self.convertRectFromBacking(NSRect::new(NSPoint::new(fx, fy), NSSize::new(fw, fh)))
                };
                match unsafe { draw_framebuffer_span_cg(&framebuffer, width, height, span, to_pt) } {
                    CgDraw::Drawn => drawn_from_framebuffer = true,
                    CgDraw::DrawnButHeld => {
                        drawn_from_framebuffer = true;
                        ivars.cg_tripped.set(true);
                    }
                    CgDraw::NotDrawn => {}
                }
            }
            if ivars.cg_tripped.get() && drawn_from_framebuffer {
                // Core Graphics retained the framebuffer provider; leak it and switch to a
                // fresh copy on the bitmap path so future mutations remain safe.
                let mut fb = ivars.framebuffer.borrow_mut();
                let copy = fb.clone();
                core::mem::forget(core::mem::replace(&mut *fb, copy));
                log_error!(
                    LogCategory::Rendering,
                    "[CPUView] present from the framebuffer: Core Graphics held the framebuffer's image \
                     after the draw; presenting through the bitmap from now on"
                );
            }

            if !drawn_from_framebuffer {
            unsafe {
                let framebuffer = ivars.framebuffer.borrow();

                // Reuse the cached bitmap while the frame fits it (it may be
                // larger: `bitmap_size_to_allocate`, A10-14), otherwise
                // allocate a new one.
                let mut cached = ivars.cached_bitmap.borrow_mut();
                let have = cached
                    .is_some()
                    .then(|| (ivars.cached_bitmap_w.get(), ivars.cached_bitmap_h.get()));
                if let Some((bitmap_w, bitmap_h)) = bitmap_size_to_allocate(width, height, have) {
                    *cached = color_space::cpu_frame_bitmap(bitmap_w, bitmap_h);
                    ivars.cached_bitmap_w.set(bitmap_w);
                    ivars.cached_bitmap_h.set(bitmap_h);
                    ivars.cached_bitmap_stale.set(true);
                }
                // The bitmap's own height: its space is measured from ITS
                // bottom edge, and the frame's rows are its top rows.
                let bitmap_h = ivars.cached_bitmap_h.get();

                if let Some(ref bitmap) = *cached {
                    let dirty_px = self.convertRectToBacking(dirty_rect);
                    let span = dirty_rows_to_copy(
                        ivars.cached_bitmap_stale.get(),
                        (
                            dirty_px.origin.x,
                            dirty_px.origin.y,
                            dirty_px.size.width,
                            dirty_px.size.height,
                        ),
                        width,
                        height,
                    );
                    ivars.cached_bitmap_stale.set(false);

                    // Map the copied top-down span to bottom-left view/bitmap coordinates.
                    let (vx, vy, vw, vh) = bitmap_source_rect(span, height);
                    let to_pt = self.convertRectFromBacking(NSRect::new(
                        NSPoint::new(vx, vy),
                        NSSize::new(vw, vh),
                    ));
                    let (fx, fy, fw, fh) = bitmap_source_rect(span, bitmap_h);
                    let from_px = NSRect::new(NSPoint::new(fx, fy), NSSize::new(fw, fh));
                    let _drawn: bool = draw_framebuffer_span(
                        bitmap,
                        &framebuffer,
                        width,
                        height,
                        span,
                        from_px,
                        to_pt,
                    );
                }
            }
            }

            if let Some(window_ptr) = ivars.window_ptr.get() {
                unsafe {
                    // The CPU renderer drew the document in this very pass.
                    (*(window_ptr as *mut MacOSWindow)).reveal_after_first_frame(true);
                }
            }
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            !self.ivars().transparent.get()
        }

        /// Never: the view answers every press, and the engine says which one moves the window
        /// (`azul_layout::window_top`). AppKit asks this below a transparent title bar, and its own answer for a view
        /// that is not opaque is yes, which moves the window with a press on a button.
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        // Event Handling

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            view_handlers::mouse_down(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            view_handlers::mouse_up(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            view_handlers::mouse_dragged(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            view_handlers::right_mouse_down(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            view_handlers::right_mouse_up(self.ivars().window_ptr.get(), event);
        }

        // Middle/extra mouse buttons and non-left drags dispatched via NSView responder chain.
        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, event: &NSEvent) {
            view_handlers::other_mouse_down(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            view_handlers::other_mouse_up(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, event: &NSEvent) {
            view_handlers::non_left_mouse_dragged(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, event: &NSEvent) {
            view_handlers::non_left_mouse_dragged(self.ivars().window_ptr.get(), event);
        }

        /// Handles `viewDidChangeEffectiveAppearance` by delegating to `view_handlers::effective_appearance_changed`.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            view_handlers::effective_appearance_changed(self.ivars().window_ptr.get());
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            view_handlers::scroll_wheel(self.ivars().window_ptr.get(), event);
        }

        // Trackpad pinch and rotate gestures injected into the native gesture override.
        #[unsafe(method(magnifyWithEvent:))]
        fn magnify_with_event(&self, event: &NSEvent) {
            view_handlers::magnify(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(rotateWithEvent:))]
        fn rotate_with_event(&self, event: &NSEvent) {
            view_handlers::rotate(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(swipeWithEvent:))]
        fn swipe_with_event(&self, event: &NSEvent) {
            view_handlers::swipe(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(pressureChangeWithEvent:))]
        fn pressure_change_with_event(&self, event: &NSEvent) {
            view_handlers::pressure_change(self.ivars().window_ptr.get(), event);
        }

        // Tablet point (pressure/tilt/rotation while stationary) and proximity events.
        #[unsafe(method(tabletPoint:))]
        fn tablet_point(&self, event: &NSEvent) {
            view_handlers::tablet_point(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(tabletProximity:))]
        fn tablet_proximity(&self, event: &NSEvent) {
            view_handlers::tablet_proximity(self.ivars().window_ptr.get(), event);
        }

        // Standard Edit-menu nil-target actions routed through `edit_command`.
        #[unsafe(method(copy:))]
        fn edit_copy(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Copy,
            );
        }

        #[unsafe(method(cut:))]
        fn edit_cut(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Cut,
            );
        }

        #[unsafe(method(paste:))]
        fn edit_paste(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Paste,
            );
        }

        #[unsafe(method(selectAll:))]
        fn edit_select_all(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::SelectAll,
            );
        }

        #[unsafe(method(undo:))]
        fn edit_undo(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Undo,
            );
        }

        #[unsafe(method(redo:))]
        fn edit_redo(&self, _sender: Option<&objc2::runtime::AnyObject>) {
            view_handlers::edit_command(
                self.ivars().window_ptr.get(),
                view_handlers::EditCommand::Redo,
            );
        }

        // NSDraggingDestination — file drag-and-drop

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            view_handlers::dragging_entered(self.ivars().window_ptr.get(), info)
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            view_handlers::dragging_entered(self.ivars().window_ptr.get(), info)
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            view_handlers::dragging_exited(self.ivars().window_ptr.get());
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            view_handlers::perform_drag(self.ivars().window_ptr.get(), info)
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // how many letters, never which: they can be those of a password (the key code would name them too)
            let letters = unsafe { event.characters() }.map_or(0, |chars| chars.to_string().chars().count());
            log_trace!(LogCategory::Input, "[IME keyDown] letters={} has_editing={}", letters,
                self.ivars().window_ptr.get().and_then(|ptr| unsafe {
                    let w = &*(ptr as *const MacOSWindow);
                    w.common.layout_window.as_ref()
                }).map(|lw| lw.text_edit_manager.has_active_editing()).unwrap_or(false));

            let has_editing = self.ivars().window_ptr.get().and_then(|ptr| unsafe {
                let w = &*(ptr as *const MacOSWindow);
                w.common.layout_window.as_ref()
            }).map(|lw| lw.text_edit_manager.has_active_editing()).unwrap_or(false);

            if has_editing {
                self.ivars().ime_key_handled.set(false);
                // Route through `inputContext.handleEvent` rather than `interpretKeyEvents` so
                // modern marked-text IME composition runs instead of falling through to `doCommandBySelector`.
                let ime_handled_by_context = unsafe {
                    if let Some(ctx) = self.inputContext() {
                        log_trace!(LogCategory::Input, "[IME keyDown] calling inputContext.handleEvent...");
                        ctx.handleEvent(event)
                    } else {
                        log_warn!(LogCategory::Input, "[IME keyDown] inputContext() returned None!");
                        false
                    }
                };
                // Only skip `handle_key_down` when IME actually invoked `setMarkedText` or `insertText`;
                // `handleEvent` also returns true for arrow keys during non-composing navigation.
                let ime_consumed = self.ivars().ime_key_handled.get();
                log_trace!(LogCategory::Input, "[IME keyDown] inputContext returned, ime_handled_by_context={}, ime_key_handled={}", ime_handled_by_context, ime_consumed);
                if ime_consumed {
                    if let Some(window_ptr) = self.ivars().window_ptr.get() {
                        unsafe {
                            use crate::desktop::shell2::common::event::PlatformWindow;
                            let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                            macos_window.common.display_list_dirty = true;
                            macos_window.request_redraw();
                            // Run the event pass so focus finalize, window-state sync, and
                            // text-input callbacks execute immediately (`insertText:`/`setMarkedText:`
                            // already captured their baseline snapshot).
                            let result = macos_window.process_window_events(0);
                            macos_window.apply_activation_pass_result(result);
                            macos_window.sync_window_state();
                        }
                    }
                    return;
                }
            }

            log_trace!(LogCategory::Input, "[IME keyDown] falling through to handle_key_down");
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    use crate::desktop::shell2::macos::events::EventProcessResult;
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    let result = macos_window.handle_key_down(event);
                    match result {
                        EventProcessResult::RegenerateDisplayList => {
                            macos_window.common.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                            macos_window.request_redraw();
                        }
                        EventProcessResult::UpdateDisplayList => {
                            macos_window.common.display_list_dirty = true;
                            macos_window.request_redraw();
                        }
                        EventProcessResult::RequestRedraw => {
                            macos_window.request_redraw();
                        }
                        EventProcessResult::RegenerateLayoutIncremental => {
                            macos_window.apply_incremental_relayout_result();
                        }
                        _ => {}
                    }
                    // Same trailing sync the mouse handlers perform: a key
                    // callback that changes title / size / position otherwise
                    // reached the NSWindow only on the next mouse event.
                    macos_window.sync_window_state();
                }
            }
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            view_handlers::key_up(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            view_handlers::flags_changed(self.ivars().window_ptr.get(), event);
        }

        // `undo:`/`redo:` are already registered on `edit_undo`/`edit_redo` above;
        // duplicate registrations in `define_class!` abort class registration in `objc2`.

        /// Timer tick method - called by NSTimer with repeats:true
        /// This method invokes expired timers and thread callbacks via the stored MacOSWindow pointer.
        #[unsafe(method(tickTimers:))]
        fn tick_timers(&self, _sender: Option<&NSObject>) {
            use crate::desktop::shell2::common::event::PlatformWindow;

            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    // Backstop poll for appearance facets without a view callback (accent color,
                    // UI font, reduce transparency). Main-thread-only because `NSApp.effectiveAppearance`
                    // is read here; self-throttled so unchanged frames skip work.
                    let new_style =
                        system_style::adopt_observed_theme(
                            &mut macos_window.common,
                        );
                    let theme_changed = new_style.is_some();
                    if let Some(new_style) = new_style {
                        let _ = macos_window.process_window_events(0);
                        // Full rebuild or restyle, decided from what the app's
                        // `layout()` declared it reads — see
                        // `PlatformWindow::adopt_system_style`.
                        if macos_window.adopt_system_style(new_style) {
                            // The adoption raised the notice: the pass that tells the window's
                            // `SystemStyleChanged` listeners (the one above ran before it).
                            let _ = macos_window.process_window_events(0);
                        }
                    }
                    let needs_redraw = macos_window.process_timers_and_threads();
                    // Flag the frame for `CVDisplayLink` vsync pacing rather than rendering inside
                    // the timer tick; `request_redraw()` delivers immediately when the link is stopped.
                    if needs_redraw || macos_window.common.regeneration_pending() {
                        macos_window.request_redraw();
                    }
                    // Whatever else the pass left owed (the display link no
                    // longer polls for it).
                    macos_window.request_frame_if_pending();
                }
            }
            // Note: NSTimer with repeats:true automatically reschedules itself
        }

        /// Presents a queued context menu on a later run-loop turn after all `&mut MacOSWindow`
        /// borrows have ended (the tracking loop fires common-mode timers that re-borrow the window).
        #[unsafe(method(presentPendingMenu:))]
        fn present_pending_menu(&self, _sender: Option<&NSObject>) {
            let pending = {
                let window_ptr = self.ivars().window_ptr.get();
                window_ptr.and_then(|window_ptr| unsafe {
                    (*(window_ptr as *mut MacOSWindow)).take_pending_context_menu()
                })
            };
            if let Some(pending) = pending {
                present_pending_context_menu(&pending);
                // Same as the GLView twin: the selected item's tag is queued by
                // the time the pop-up returns — drain it now so the callback
                // and its redraw do not wait for the next unrelated event.
                let window_ptr = self.ivars().window_ptr.get();
                if let Some(window_ptr) = window_ptr {
                    unsafe {
                        (*(window_ptr as *mut MacOSWindow)).drain_loop_work();
                    }
                }
                view_handlers::release_buttons_after_menu(window_ptr);
            }
        }

        #[unsafe(method(validateUserInterfaceItem:))]
        fn validate_user_interface_item(&self, item: &ProtocolObject<dyn NSObjectProtocol>) -> Bool {
            // Check if we can undo/redo and enable/disable menu items accordingly
            use objc2::sel;
            use objc2::runtime::{AnyObject, Sel};

            // Try to get the action from the item (if it's an NSMenuItem)
            let action: Option<Sel> = unsafe {
                let obj = item as *const _ as *const AnyObject;
                objc2::msg_send![obj, action]
            };

            if action == Some(sel!(undo:)) {
                if let Some(window_ptr) = self.ivars().window_ptr.get() {
                    unsafe {
                        let macos_window = &*(window_ptr as *const MacOSWindow);
                        return Bool::from(macos_window.can_undo());
                    }
                }
                return Bool::from(false);
            } else if action == Some(sel!(redo:)) {
                if let Some(window_ptr) = self.ivars().window_ptr.get() {
                    unsafe {
                        let macos_window = &*(window_ptr as *const MacOSWindow);
                        return Bool::from(macos_window.can_redo());
                    }
                }
                return Bool::from(false);
            }

            Bool::from(true) // Default: enable other items
        }

        #[unsafe(method_id(initWithFrame:))]
        fn init_with_frame(
            this: Allocated<Self>,
            frame: NSRect,
        ) -> Option<Retained<Self>> {
            // Get MainThreadMarker - we're guaranteed to be on main thread in init
            let mtm = MainThreadMarker::new().expect("init must be called on main thread");

            let this = this.set_ivars(CPUViewIvars {
                framebuffer: RefCell::new(Vec::new()),
                width: Cell::new(0),
                height: Cell::new(0),
                fb_content_valid: Cell::new(false),
                needs_redraw: Cell::new(true),
                tracking_area: RefCell::new(None),
                mtm,
                window_ptr: Cell::new(None),
                ime_key_handled: Cell::new(false),
                cached_bitmap: RefCell::new(None),
                cached_bitmap_w: Cell::new(0),
                cached_bitmap_h: Cell::new(0),
            cached_bitmap_stale: Cell::new(true),
                transparent: Cell::new(false),
                blank_rgb: Cell::new([255, 255, 255]),
                fb_blank: Cell::new(true),
                backing_scale: Cell::new(0.0),
                drawing_spans: RefCell::new(Vec::new()),
                cg_tripped: Cell::new(false),
                layer_host: RefCell::new(layer_present::LayerHost::default()),
            });
            unsafe {
                msg_send_id![super(this), initWithFrame: frame]
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            // Remove old tracking area if exists
            if let Some(old_area) = self.ivars().tracking_area.borrow_mut().take() {
                unsafe {
                    self.removeTrackingArea(&old_area);
                }
            }

            // Create new tracking area for mouse enter/exit/move events
            let bounds = unsafe { self.bounds() };
            // `ListPopupWindow` is never key, so track while app-active instead of key-only.
            let list_popup = self
                .window()
                .is_some_and(|w| w.isKindOfClass(ListPopupWindow::class()));
            let activity = if list_popup {
                NSTrackingAreaOptions::ActiveInActiveApp
            } else {
                NSTrackingAreaOptions::ActiveInKeyWindow
            };
            let options = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::MouseMoved
                | activity
                | NSTrackingAreaOptions::InVisibleRect;

            let tracking_area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    bounds,
                    options,
                    Some(self),
                    None,
                )
            };

            unsafe {
                self.addTrackingArea(&tracking_area);
            }

            *self.ivars().tracking_area.borrow_mut() = Some(tracking_area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            view_handlers::mouse_entered(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, event: &NSEvent) {
            view_handlers::mouse_exited(self.ivars().window_ptr.get(), event);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            view_handlers::mouse_moved(self.ivars().window_ptr.get(), event);
        }

    }

    // `NSTextInputClient` protocol impl for IME Unicode composition (mirrors `GLView`).
    // Methods must live inside this protocol impl block for `objc2` validation; bodies
    // delegate to shared `ime_*` helpers with this view's window pointer, height, and latch.
    unsafe impl NSTextInputClient for CPUView {
        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            let has = self
                .get_window_ptr()
                .is_some_and(|ptr| unsafe { ime_has_marked_text(ptr as *const MacOSWindow) });
            log_trace!(LogCategory::Input, "[IME hasMarkedText] -> {}", has);
            has
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            match self.get_window_ptr() {
                Some(ptr) => unsafe { ime_marked_range(ptr as *const MacOSWindow) },
                None => ns_range_not_found(),
            }
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            match self.get_window_ptr() {
                Some(ptr) => unsafe { ime_selected_range(ptr as *const MacOSWindow) },
                // A real insertion point rather than NSNotFound: "no insertion
                // point" stops AppKit sending insertText: at all.
                None => NSRange { location: 0, length: 0 },
            }
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(
            &self,
            string: &NSObject,
            selected_range: NSRange,
            replacement_range: NSRange,
        ) {
            self.ivars().ime_key_handled.set(true);
            if let Some(ptr) = self.get_window_ptr() {
                unsafe {
                    ime_set_marked_text(ptr as *mut MacOSWindow, string, selected_range, replacement_range);
                }
            }
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            log_trace!(LogCategory::Input, "[IME unmarkText] composition cancelled");
            if let Some(ptr) = self.get_window_ptr() {
                unsafe { ime_unmark_text(ptr as *mut MacOSWindow) };
            }
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes_for_marked_text(&self) -> Retained<objc2_foundation::NSArray> {
            log_trace!(LogCategory::Input, "[IME validAttributesForMarkedText] called");
            unsafe { objc2_foundation::NSArray::new() }
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn attributed_substring_for_proposed_range(
            &self,
            range: NSRange,
            actual_range: *mut NSRange,
        ) -> Option<Retained<NSAttributedString>> {
            // No `?`: define_class! wraps this return in its own type.
            match self.get_window_ptr() {
                Some(ptr) => unsafe {
                    ime_attributed_substring(ptr as *const MacOSWindow, range, actual_range)
                },
                None => None,
            }
        }

        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, string: &NSObject, replacement_range: NSRange) {
            self.ivars().ime_key_handled.set(true);
            if let Some(ptr) = self.get_window_ptr() {
                unsafe { ime_insert_text(ptr as *mut MacOSWindow, string, replacement_range) };
            }
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index_for_point(&self, point: NSPoint) -> usize {
            match self.get_window_ptr() {
                Some(ptr) => unsafe {
                    ime_character_index_for_point(
                        ptr as *const MacOSWindow,
                        self.frame().size.height,
                        point,
                    )
                },
                None => objc2_foundation::NSNotFound as usize,
            }
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect_for_character_range(
            &self,
            range: NSRange,
            actual_range: *mut NSRange,
        ) -> NSRect {
            match self.get_window_ptr() {
                Some(ptr) => unsafe {
                    ime_first_rect_for_character_range(
                        ptr as *const MacOSWindow,
                        self.frame().size.height,
                        range,
                        actual_range,
                    )
                },
                None => {
                    log_trace!(LogCategory::Input, "[IME firstRect] no window_ptr");
                    NSRect::ZERO
                }
            }
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command_by_selector(&self, selector: objc2::runtime::Sel) {
            log_trace!(LogCategory::Input, "[IME doCommandBySelector] selector={:?}", selector.name());
            // Don't call super — prevents NSBeep for "unhandled" commands.
            // Don't set ime_key_handled — arrow keys / backspace / enter should
            // still fall through to handle_key_down for processing.
        }
    }

    // `NSDraggingSource` for OS drag sessions (`start_os_drag_if_it_left`), delegating to
    // shared `view_handlers::os_drag_*` helpers.
    unsafe impl NSObjectProtocol for CPUView {}

    unsafe impl NSDraggingSource for CPUView {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn dragging_source_operations(
            &self,
            _session: &NSDraggingSession,
            _context: NSDraggingContext,
        ) -> NSDragOperation {
            view_handlers::os_drag_operations(self.ivars().window_ptr.get())
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn dragging_session_ended(
            &self,
            _session: &NSDraggingSession,
            _screen_point: NSPoint,
            operation: NSDragOperation,
        ) {
            view_handlers::os_drag_ended(self.ivars().window_ptr.get(), operation);
        }
    }
);

/// Clears the view's `window_ptr` and cancels queued `performSelector:` requests so AppKit calls
/// arriving while the closed `NSView` remains retained in an autorelease pool become safe no-ops.
fn forget_window(view: &NSView, window_ptr: &Cell<Option<*mut std::ffi::c_void>>) {
    window_ptr.set(None);
    unsafe {
        let _: () = msg_send![
            objc2::class!(NSObject),
            cancelPreviousPerformRequestsWithTarget: view
        ];
    }
}

// GLView Helper Methods (outside define_class!)

impl GLView {
    /// Set the back-pointer to the owning MacOSWindow
    /// SAFETY: Caller must ensure the pointer remains valid for the lifetime of the view
    pub unsafe fn set_window_ptr(&self, window_ptr: *mut std::ffi::c_void) {
        self.ivars().window_ptr.set(Some(window_ptr));

        // One-shot initial `tickTimers:` kick to drain timers/threads registered during window creation.
        use objc2::sel;
        // The next run-loop turn: window creation has finished by then. (Not
        // a frame length - this is no pacing, and the window behind
        // `window_ptr` is still borrowed by the caller.)
        let delay: f64 = 0.0;
        let _: () = msg_send![self, performSelector: sel!(tickTimers:), withObject: std::ptr::null::<NSObject>(), afterDelay: delay];
    }

    /// Get the back-pointer to the owning MacOSWindow
    fn get_window_ptr(&self) -> Option<*mut std::ffi::c_void> {
        self.ivars().window_ptr.get()
    }

    /// The window this view draws for is going away: see [`forget_window`].
    pub fn forget_window(&self) {
        forget_window(self, &self.ivars().window_ptr);
    }

    /// Whether the view composites the GL surface's alpha (see the ivar).
    pub fn set_transparent(&self, transparent: bool) {
        self.ivars().transparent.set(transparent);
    }
}

// CPUView Helper Methods (outside define_class!)

impl CPUView {
    /// The window this view draws for is going away: see [`forget_window`].
    pub fn forget_window(&self) {
        forget_window(self, &self.ivars().window_ptr);
    }

    /// Set the back-pointer to the owning MacOSWindow
    /// SAFETY: Caller must ensure the pointer remains valid for the lifetime of the view
    pub unsafe fn set_window_ptr(&self, window_ptr: *mut std::ffi::c_void) {
        self.ivars().window_ptr.set(Some(window_ptr));

        // One-shot initial `tickTimers:` kick to drain timers/threads registered during window creation.
        use objc2::sel;
        // The next run-loop turn: window creation has finished by then. (Not
        // a frame length - this is no pacing, and the window behind
        // `window_ptr` is still borrowed by the caller.)
        let delay: f64 = 0.0;
        let _: () = msg_send![self, performSelector: sel!(tickTimers:), withObject: std::ptr::null::<NSObject>(), afterDelay: delay];
    }

    /// Get the back-pointer to the owning MacOSWindow
    fn get_window_ptr(&self) -> Option<*mut std::ffi::c_void> {
        self.ivars().window_ptr.get()
    }

    /// Copies an RGBA pixmap into `CPUView`'s retained framebuffer and invalidates the view.
    ///
    /// With `Some(damage)` in physical pixels and matching size, copies and invalidates only
    /// changed rows; `None` performs a full copy and full invalidation (first frame or rescale).
    pub fn update_framebuffer(
        &self,
        pixmap_data: &[u8],
        pixmap_w: usize,
        pixmap_h: usize,
        damage: Option<&[(u32, u32, u32, u32)]>,
    ) {
        // The engine-pixmap -> NSView-framebuffer copy, as a phase: together
        // with scroll_shift_memmove and the AppKit dirty-rect draw this is
        // the whole per-frame present cost of the CPU backend.
        let _p = azul_layout::probe::Probe::span("present_view_blit");

        let ivars = self.ivars();
        let mut view_w = ivars.width.get();
        let mut view_h = ivars.height.get();

        // If drawRect hasn't run yet, use the pixmap dimensions
        if view_w == 0 || view_h == 0 {
            view_w = pixmap_w;
            view_h = pixmap_h;
            ivars.width.set(view_w);
            ivars.height.set(view_h);
        }

        let mut fb = ivars.framebuffer.borrow_mut();

        if view_w == 0 || view_h == 0 {
            return;
        }

        fb.resize(view_w * view_h * 4, 255);

        // Force a full copy when the retained framebuffer is unvalidated (first frame or resize fill).
        let content_valid = self.ivars().fb_content_valid.get();

        // Partial path: copy only the damaged rows, invalidate only the
        // damaged rects (converted physical px → points, Y-flipped: the view
        // is NOT `isFlipped`, so view coords are bottom-left-origin).
        if let Some(rects) = damage.filter(|_| content_valid) {
            if pixmap_w == view_w && pixmap_h == view_h && !rects.is_empty() {
                let stride = view_w * 4;
                for (rx, ry, rw, rh) in rects {
                    for row in 0..*rh as usize {
                        let y = *ry as usize + row;
                        let off = y * stride + (*rx as usize) * 4;
                        let n = (*rw as usize) * 4;
                        if off + n <= pixmap_data.len() && off + n <= fb.len() {
                            fb[off..off + n].copy_from_slice(&pixmap_data[off..off + n]);
                        }
                    }
                }
                drop(fb);
                self.invalidate_px_rects(rects, view_w, view_h);
                return;
            }
        }

        // Every branch below rewrites the whole buffer.
        note_cpu_frame_size((pixmap_w, pixmap_h), (view_w, view_h));
        if pixmap_w == view_w && pixmap_h == view_h {
            let len = (view_w * view_h * 4).min(pixmap_data.len()).min(fb.len());
            fb[..len].copy_from_slice(&pixmap_data[..len]);
            // The framebuffer is this frame, pixel for pixel: the next one
            // may be rendered into it, or copied into it rect by rect.
            self.ivars().fb_content_valid.set(true);
            self.ivars().fb_blank.set(false);
        } else if pixmap_w > 0 && pixmap_h > 0 {
            // Rescaled buffer is not a valid base for partial updates; next matching frame copies in full.
            self.ivars().fb_content_valid.set(false);
            self.ivars().fb_blank.set(false);
            // Nearest-neighbor scale for DPI mismatch
            let sx = pixmap_w as f32 / view_w as f32;
            let sy = pixmap_h as f32 / view_h as f32;
            for y in 0..view_h {
                for x in 0..view_w {
                    let src_x = ((x as f32 * sx) as usize).min(pixmap_w - 1);
                    let src_y = ((y as f32 * sy) as usize).min(pixmap_h - 1);
                    let si = (src_y * pixmap_w + src_x) * 4;
                    let di = (y * view_w + x) * 4;
                    if si + 3 < pixmap_data.len() && di + 3 < fb.len() {
                        fb[di] = pixmap_data[si];
                        fb[di + 1] = pixmap_data[si + 1];
                        fb[di + 2] = pixmap_data[si + 2];
                        fb[di + 3] = pixmap_data[si + 3];
                    }
                }
            }
        }

        drop(fb);
        // The whole view, unless the `drawRect:` that is running draws the
        // whole frame itself (A10-13).
        let whole = [(0_u32, 0_u32, view_w as u32, view_h as u32)];
        if !rects_left_to_invalidate(&whole, &self.ivars().drawing_spans.borrow()).is_empty() {
            unsafe {
                self.setNeedsDisplay(true);
            }
        }
    }

    /// Sets whether the view composites frame alpha (when the window background material is non-opaque).
    pub fn set_transparent(&self, transparent: bool) {
        self.ivars().transparent.set(transparent);
    }

    /// The window's background, for the fill of a resized framebuffer.
    pub fn set_blank_fill(&self, rgb: [u8; 3]) {
        self.ivars().blank_rgb.set(rgb);
    }

    pub fn native_target_ptr(&self, w: usize, h: usize) -> Option<*mut u8> {
        if w == 0 || h == 0 {
            return None;
        }
        let ivars = self.ivars();
        // Fall back to the copy path when a rescale is in flight (view size differs from render size).
        let (vw, vh) = (ivars.width.get(), ivars.height.get());
        if (vw != 0 || vh != 0) && (vw != w || vh != h) {
            // Counted in `update_framebuffer`, where this frame ends up.
            return None;
        }
        // Refuse direct rendering after a resize invalidated the buffer so a full copy revalidates it.
        if !ivars.fb_content_valid.get() {
            return None;
        }
        ivars.width.set(w);
        ivars.height.set(h);
        note_cpu_frame_size((w, h), (w, h));
        let mut fb = ivars.framebuffer.borrow_mut();
        fb.resize(w * h * 4, 255);
        Some(fb.as_mut_ptr())
    }

    /// Returns the top-down pixel spans currently drawn inside `drawRect:`, snapping AppKit's
    /// `getRectsBeingDrawn:count:` rects inward (or falling back to `dirty_rect`).
    fn spans_being_drawn(
        &self,
        dirty_rect: NSRect,
        width: usize,
        height: usize,
    ) -> Vec<(usize, usize, usize, usize)> {
        let mut rects: *const NSRect = std::ptr::null();
        let mut count: isize = 0;
        // SAFETY: both are valid out-pointers; AppKit owns the list it
        // returns, which lives for the duration of this `drawRect:`.
        unsafe { self.getRectsBeingDrawn_count(&mut rects, &mut count) };
        let being_drawn: Vec<NSRect> = if rects.is_null() || count <= 0 {
            vec![dirty_rect]
        } else {
            // SAFETY: `rects` points at `count` rects (above).
            (0..count as usize).map(|i| unsafe { *rects.add(i) }).collect()
        };
        being_drawn
            .into_iter()
            .map(|rect| {
                let px = unsafe { self.convertRectToBacking(rect) };
                rows_inside_backing_rect(
                    (px.origin.x, px.origin.y, px.size.width, px.size.height),
                    width,
                    height,
                )
            })
            .filter(|&(x0, x1, y0, y1)| x1 > x0 && y1 > y0)
            .collect()
    }

    /// Let go of the staging bitmap (A10-26). It is only a copy of rows of
    /// the framebuffer on their way to AppKit: the next `drawRect:` that
    /// needs one makes it again.
    pub fn release_staging_bitmap(&self) {
        let ivars = self.ivars();
        if let Ok(mut cached) = ivars.cached_bitmap.try_borrow_mut() {
            *cached = None;
            ivars.cached_bitmap_w.set(0);
            ivars.cached_bitmap_h.set(0);
            ivars.cached_bitmap_stale.set(true);
        }
    }

    /// Returns true when the framebuffer holds only the resize blank fill, requiring a full copy.
    pub fn shows_blank(&self) -> bool {
        self.ivars().fb_blank.get()
    }

    /// Returns whether a `w` x `h` frame can be presented via `layer_present` before rendering.
    #[cfg_attr(not(feature = "cpurender"), allow(dead_code))]
    pub(crate) fn layer_present_usable(&self, w: usize, h: usize) -> bool {
        let ivars = self.ivars();
        let failed = ivars.layer_host.try_borrow().map_or(true, |host| host.failed);
        !failed && layer_present::layer_present_fits((w, h), (ivars.width.get(), ivars.height.get()))
    }

    /// Updates the Core Animation picture layer (`PresentLayer`) for a `frame_h`-tall frame,
    /// returning false and hiding layers on allocation failure so the caller falls back.
    #[cfg_attr(not(feature = "cpurender"), allow(dead_code))]
    pub(crate) fn present_layer(
        &self,
        layer: Option<layer_present::LayerInput>,
        frame_h: u32,
        surface: impl FnOnce() -> Option<(Vec<u8>, usize, usize)>,
    ) -> bool {
        let ivars = self.ivars();
        let Ok(mut host) = ivars.layer_host.try_borrow_mut() else {
            return false;
        };
        // The scale `drawRect:` sized the framebuffer with; before the first
        // one, the frame's own pixels per point.
        let mut scale = ivars.backing_scale.get();
        if !(scale > 0.0) {
            scale = f64::from(frame_h) / unsafe { self.bounds() }.size.height.max(1.0);
        }
        let (ops, next) = layer_present::layer_transaction(&host.shown, layer.as_ref(), frame_h, scale);
        let view: &NSView = self;
        // SAFETY: the CPU view is main-thread-only.
        unsafe { host.apply(view, &ops, next, surface) }
    }

    /// (A10-06) Hide the layers and let go of the copy of the surface they
    /// hold (a window that is not shown, memory pressure, the view going
    /// away). The next frame that reports a layer shows them again.
    #[cfg_attr(not(feature = "cpurender"), allow(dead_code))]
    pub(crate) fn hide_present_layer(&self) {
        let _ = self.present_layer(None, 0, || None);
    }

    /// Invalidates top-down buffer-pixel `rects` by flipping to bottom-left view points.
    fn invalidate_px_rects(&self, rects: &[(u32, u32, u32, u32)], fb_w: usize, fb_h: usize) {
        // The scale `drawRect:` sized the framebuffer with; before the first
        // one, the framebuffer's own pixels per point.
        let mut scale = self.ivars().backing_scale.get();
        if !(scale > 0.0) {
            scale = fb_w as f64 / self.bounds().size.width.max(1.0);
        }
        // Skip invalidating rects already covered by the active `drawRect:`.
        let rects = rects_left_to_invalidate(rects, &self.ivars().drawing_spans.borrow());
        for rect in &rects {
            let (x, y, w, h) = present_rect_in_view_points(*rect, fb_h, scale);
            let dirty = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
            unsafe {
                let _: () = objc2::msg_send![self, setNeedsDisplayInRect: dirty];
            }
        }
    }

    /// Invalidates physical-pixel dirty rects after direct backbuffer rendering without copying.
    pub fn invalidate_present_rects(&self, rects: &[(u32, u32, u32, u32)]) {
        let ivars = self.ivars();
        let (view_w, view_h) = (ivars.width.get(), ivars.height.get());
        if view_w == 0 || view_h == 0 {
            return;
        }
        self.invalidate_px_rects(rects, view_w, view_h);
    }
}

// WindowDelegate - Handles window lifecycle events (close, resize, etc.)

/// Instance variables for WindowDelegate
pub struct WindowDelegateIvars {
    /// Back-pointer to the owning MacOSWindow for handling close callbacks
    /// This is set after window creation via set_window_ptr()
    window_ptr: Cell<Option<*mut std::ffi::c_void>>,
}

/// Set up the main menu bar with a Quit item bound to Cmd+Q.
/// The Quit item sends `terminate:` to NSApp, which stops the run loop.
pub fn setup_main_menu(app: &NSApplication, mtm: MainThreadMarker) {
    // Install launch-time menu bar with app and Edit submenus; DOM `menu_bar` replaces it later.
    let menubar = NSMenu::new(mtm);
    menu::build_app_submenu(&menubar, mtm);
    // Standard Edit submenu with Cmd key equivalents available from launch.
    menu::build_edit_submenu(&menubar, mtm);
    app.setMainMenu(Some(&menubar));
}

// AppDelegate: application-level activation and dock-reopen handling

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulAppDelegate"]
    pub struct AppDelegate;

    impl AppDelegate {
        /// Brings registered windows to the front when the application becomes active.
        #[unsafe(method(applicationDidBecomeActive:))]
        fn application_did_become_active(&self, _notification: Option<&objc2::runtime::AnyObject>) {
            Self::order_front_registered_windows();
            // The user may have turned this app's notifications on or off in
            // System Settings while it was in the background.
            crate::desktop::notifications::app_became_active();
        }

        /// Records any launch notification (`NSApplicationLaunchUserNotificationKey`) and installs memory-pressure handling.
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn application_did_finish_launching(
            &self,
            notification: Option<&objc2::runtime::AnyObject>,
        ) {
            let ptr = notification.map_or(core::ptr::null_mut(), |n| {
                (n as *const objc2::runtime::AnyObject)
                    .cast_mut()
                    .cast::<core::ffi::c_void>()
            });
            // SAFETY: null or the live NSNotification AppKit hands this method.
            unsafe { crate::desktop::notifications::note_launch_notification(ptr) };
            // A10-26: from here on the system can say when memory gets short.
            memory_pressure::install();
        }

        /// The app was hidden (Cmd-H, "Hide" in the app menu): none of its
        /// windows shows anything until it is shown again. Each gives back
        /// what a window in the Dock gives back (A9-09, A10-26).
        #[unsafe(method(applicationDidHide:))]
        fn application_did_hide(&self, _notification: Option<&objc2::runtime::AnyObject>) {
            release_memory_of_every_window(MemoryRelease::NotShown);
        }

        /// Queries all top-level windows via `ask_every_window_to_close` before terminating,
        /// returning `TerminateCancel` if any window vetoes close (preventing AppKit from exiting directly).
        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(
            &self,
            _sender: Option<&objc2::runtime::AnyObject>,
        ) -> NSApplicationTerminateReply {
            if Self::ask_every_window_to_close() {
                NSApplicationTerminateReply::TerminateNow
            } else {
                NSApplicationTerminateReply::TerminateCancel
            }
        }

        /// Dock icon clicked while the app runs with no visible window:
        /// standard macOS behavior is to re-show the window.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn application_should_handle_reopen(
            &self,
            _sender: Option<&objc2::runtime::AnyObject>,
            has_visible_windows: Bool,
        ) -> Bool {
            if !has_visible_windows.as_bool() {
                Self::order_front_registered_windows();
            }
            Bool::YES
        }
    }
);

unsafe impl NSObjectProtocol for AppDelegate {}
unsafe impl NSApplicationDelegate for AppDelegate {}

impl AppDelegate {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let result: Option<Retained<Self>> = unsafe { msg_send_id![Self::alloc(mtm), init] };
        result.expect("Failed to initialize AppDelegate")
    }

    /// Runs `windowShouldClose:` on all top-level windows (skipping child popups) and returns
    /// whether every window agreed to close.
    fn ask_every_window_to_close() -> bool {
        let mut all_agreed = true;
        for wptr in registry::get_all_window_ptrs() {
            // SAFETY: registered pointers are valid until windowWillClose
            // unregisters them; AppKit calls the delegate on the main thread,
            // between events, as it calls windowShouldClose:.
            let window = unsafe { &mut *wptr };
            if !window.is_open || window.child_of != 0 {
                continue;
            }
            match window.handle_window_should_close() {
                Ok(true) => {}
                Ok(false) => {
                    all_agreed = false;
                    // The vetoing callback rebuilt the window: the question.
                    window.request_redraw();
                }
                Err(e) => {
                    // As windowShouldClose: an error lets the window close.
                    log_error!(LogCategory::Window, "[AppDelegate] quit: closing a window failed: {}", e);
                }
            }
        }
        all_agreed
    }

    /// Orders all registered windows front in creation order so the most recent becomes key.
    fn order_front_registered_windows() {
        let ns_windows = registry::all_ns_windows();
        log_debug!(
            LogCategory::Window,
            "[AppDelegate] activation/reopen - ordering {} window(s) front",
            ns_windows.len()
        );
        for ptr in ns_windows {
            // SAFETY: registered pointers are valid until windowWillClose
            // unregisters them; we are on the main thread.
            unsafe {
                let win: &NSWindow = &*(ptr.cast::<NSWindow>());
                win.makeKeyAndOrderFront(None);
            }
        }
    }
}

// WindowDelegate: per-window close, resize, focus, and move handling

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulWindowDelegate"]
    #[ivars = WindowDelegateIvars]
    pub struct WindowDelegate;

    impl WindowDelegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _sender: Option<&NSWindow>) -> Bool {
            let window_ptr = self.ivars().window_ptr.get();

            if let Some(window_ptr) = window_ptr {
                log_debug!(LogCategory::Window, "[WindowDelegate] Close requested, invoking callback");

                // SAFETY: set while the MacOSWindow that owns this delegate lives;
                // it takes the pointer back (`forget_window`) before it goes.
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);

                    // Call the MacOSWindow method to handle close
                    // This will invoke callbacks and determine if close should proceed
                    match macos_window.handle_window_should_close() {
                        Ok(should_close) => {
                            if should_close {
                                log_debug!(LogCategory::Window, "[WindowDelegate] Allowing close");
                                Bool::YES
                            } else {
                                log_debug!(LogCategory::Window, "[WindowDelegate] Preventing close (callback cancelled)");
                                Bool::NO
                            }
                        }
                        Err(e) => {
                            log_error!(LogCategory::Window, "[WindowDelegate] Error handling close: {}, allowing close", e);
                            Bool::YES // Allow close on error to avoid stuck window
                        }
                    }
                }
            } else {
                // No window pointer, allow close by default
                log_debug!(LogCategory::Window, "[WindowDelegate] No window pointer, allowing close");
                Bool::YES
            }
        }

        /// Detaches native resources and unregisters the window on AppKit close, parking the
        /// `Box` for deferred drop in `drain_closed_windows` (safe outside the delegate self-borrow).
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    macos_window.closed_by_appkit();
                }
                log_debug!(LogCategory::Window, "[WindowDelegate] Window closed by AppKit, remaining windows: {}", registry::window_count());
            }
        }

        /// Called when the window is minimized to the Dock
        #[unsafe(method(windowDidMiniaturize:))]
        fn window_did_miniaturize(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    set_window_frame_and_dispatch(macos_window, WindowFrame::Minimized);
                    macos_window.set_display_link_paused(true);
                    // Release regenerable caches while minimized unless `AZ_KEEP_CACHES_MINIMIZED=1`.
                    macos_window.release_regenerable_memory(MemoryRelease::NotShown);
                }
                log_debug!(LogCategory::Window, "[WindowDelegate] Window minimized");
            }
        }

        /// Called when the window is restored from the Dock
        #[unsafe(method(windowDidDeminiaturize:))]
        fn window_did_deminiaturize(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    set_window_frame_and_dispatch(macos_window, WindowFrame::Normal);
                    macos_window.set_display_link_paused(false);
                    // A5-20: the pass this asks for finds the window shown and
                    // brings back the text halos it gave back in the Dock.
                    macos_window.request_redraw();
                }
                log_debug!(LogCategory::Window, "[WindowDelegate] Window deminiaturized");
            }
        }

        /// Pauses or resumes the `CVDisplayLink` and animation culling when occlusion state changes.
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn window_did_change_occlusion_state(&self, notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    use objc2::msg_send;
                    let ns_window: *mut NSObject = msg_send![notification, object];
                    let occlusion: usize = msg_send![&*ns_window, occlusionState];
                    // NSWindowOcclusionStateVisible = 1 << 1
                    let visible = occlusion & (1 << 1) != 0;
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    macos_window.set_display_link_paused(!visible);
                    // Cull animations while occluded; re-armed when uncovered.
                    if let Some(lw) = macos_window.common.layout_window.as_mut() {
                        lw.window_occluded = !visible;
                    }
                    {
                        use crate::desktop::shell2::common::event::PlatformWindow;
                        macos_window.arm_animation_drivers_if_needed();
                    }
                    if visible {
                        // Content may be stale after a Space switch — repaint.
                        macos_window.request_redraw();
                    }
                }
            }
        }

        /// Called when the window enters fullscreen mode
        #[unsafe(method(windowDidEnterFullScreen:))]
        fn window_did_enter_fullscreen(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    set_window_frame_and_dispatch(macos_window, WindowFrame::Fullscreen);
                    // Full screen hides the title bar.
                    macos_window.sync_titlebar_report();
                }
                log_debug!(LogCategory::Window, "[WindowDelegate] Window entered fullscreen");
            }
        }

        /// Called when the window exits fullscreen mode
        #[unsafe(method(windowDidExitFullScreen:))]
        fn window_did_exit_fullscreen(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    // Return to normal frame, will be updated by resize check if maximized
                    set_window_frame_and_dispatch(macos_window, WindowFrame::Normal);
                    // AppKit put the traffic lights back in its own place.
                    macos_window.apply_traffic_light_position();
                    macos_window.sync_titlebar_report();
                }
                log_debug!(LogCategory::Window, "[WindowDelegate] Window exited fullscreen");
            }
        }

        /// The green button, a double click on the title bar or the menu's "Zoom": the engine sets the
        /// frame itself, so that whoever asks, one frame is kept to go back to.
        #[unsafe(method(windowShouldZoom:toFrame:))]
        fn window_should_zoom(&self, _window: &NSWindow, _new_frame: NSRect) -> bool {
            let ours = self.ivars().window_ptr.get();
            if let Some(window_ptr) = ours {
                let macos_window = unsafe { &mut *(window_ptr as *mut MacOSWindow) };
                macos_window.zoom_with(Zoom::toggle);
                macos_window.check_maximized_state();
            }
            // AppKit zooms only a window the engine does not hold yet
            ours.is_none()
        }

        /// Called when the window is resized
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    use crate::desktop::shell2::macos::events::EventProcessResult;
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);

                    // Get new logical size from content view
                    if let Some(content_view) = macos_window.window.contentView() {
                        let bounds = content_view.bounds();
                        let new_width = bounds.size.width;
                        let new_height = bounds.size.height;

                        // Resize census, matching the Wayland/X11/Win32 traces.
                        // A live-resize drag delivers one windowDidResize per
                        // frame, so per-event work runs at frame rate.
                        crate::log_debug!(
                            LogCategory::Window,
                            "[macOS windowDidResize] #{} logical {:.0}x{:.0}",
                            WINDOW_DID_RESIZE_SEEN
                                .fetch_add(1, core::sync::atomic::Ordering::Relaxed)
                                + 1,
                            new_width,
                            new_height
                        );

                        let result = macos_window.handle_resize(new_width, new_height);
                        match result {
                            EventProcessResult::RegenerateDisplayList => {
                                macos_window.common.request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                                macos_window.surface_needs_update = true;
                                macos_window.request_redraw();
                            }
                            EventProcessResult::UpdateDisplayList => {
                                macos_window.common.display_list_dirty = true;
                                macos_window.surface_needs_update = true;
                                macos_window.request_redraw();
                            }
                            EventProcessResult::RequestRedraw => {
                                macos_window.surface_needs_update = true;
                                macos_window.request_redraw();
                            }
                            EventProcessResult::RegenerateLayoutIncremental => {
                                macos_window.surface_needs_update = true;
                                macos_window.apply_incremental_relayout_result();
                            }
                            _ => {}
                        }

                        // Force synchronous `display()` during live resize so AppKit paints
                        // the grown framebuffer immediately rather than flashing the backdrop;
                        // outside live resize, async `setNeedsDisplay:` coalesces frames.
                        if content_view.inLiveResize() {
                            content_view.display();
                        }
                    }

                    // Only check for maximized state if not in fullscreen
                    let frame = macos_window.common.current_window_state().flags.frame;
                    if frame != WindowFrame::Fullscreen {
                        // Check maximized state will be done in event loop
                    }

                    // A resize lays the titlebar out again: the traffic
                    // lights back where the window's options put them.
                    macos_window.apply_traffic_light_position();
                    macos_window.sync_titlebar_report();
                }
            }
        }

        /// Called when the window becomes the key window (receives focus)
        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    // Snapshot baseline before mutating so `WindowFocusReceived` diffs fire.
                    macos_window.snapshot_window_state_baseline("macos.window_did_become_key");
                    macos_window.common.update_unsynced_state(|ws| ws.window_focused = true);
                    macos_window.common.note_focus_gained();
                    // The user may have changed the wallpaper while away: the
                    // metals read it again (one `stat` when it is the same)
                    // and the window redraws when it changed.
                    if macos_window
                        .common
                        .layout_window
                        .as_ref()
                        .is_some_and(crate::desktop::wallpaper::refresh)
                    {
                        macos_window.request_redraw();
                    }
                    macos_window.dynamic_selector_context.window_focused = true;

                    // Phase 2: OnFocus callback - sync IME position after focus
                    macos_window.sync_ime_position_to_os();

                    // A key change can lay the titlebar out again.
                    macos_window.apply_traffic_light_position();
                    macos_window.sync_titlebar_report();

                    // Notify accessibility adapter that the view is focused
                    #[cfg(feature = "a11y")]
                    {
                        if let Some(adapter) = macos_window.accessibility_adapter.as_mut() {
                            adapter.update_view_focus_state(true);
                        }
                        macos_window.common.a11y_dirty = true;
                    }

                    // Dispatch focus transition immediately so the next event's snapshot does not overwrite it.
                    let result = macos_window.process_window_events(0);
                    macos_window.apply_activation_pass_result(result);
                }
            }
        }

        /// Called when the window resigns key window status (loses focus)
        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    // Snapshot baseline before mutating so `WindowFocusLost` diffs fire.
                    macos_window.snapshot_window_state_baseline("macos.window_did_resign_key");
                    // A permission sheet can take the focus mid-click and consume the mouse-up of the system. The state
                    // diff emits `MouseUp`.
                    crate::desktop::shell2::common::first_finger::buttons_go_with_the_focus(
                        &mut macos_window.common,
                    );
                    macos_window.common.update_unsynced_state(|ws| {
                        ws.window_focused = false;
                        // Clear held keys on focus loss (e.g. Cmd-Tab leaves Cmd's key-up with
                        // the newly focused app) so modifiers do not stay latched.
                        ws.keyboard_state.current_virtual_keycode =
                        azul_core::window::OptionVirtualKeyCode::None;
                        ws.keyboard_state.pressed_virtual_keycodes =
                        azul_core::window::VirtualKeyCodeVec::from_vec(Vec::new());
                        ws.keyboard_state.pressed_scancodes =
                        azul_core::window::ScanCodeVec::from_vec(Vec::new());
                    });

                    // Release CG pointer lock on focus loss so the cursor does not remain
                    // frozen/hidden inside another application.
                    macos_window.release_pointer_lock_on_focus_loss();

                    macos_window.dynamic_selector_context.window_focused = false;

                    // Notify accessibility adapter that the view lost focus
                    #[cfg(feature = "a11y")]
                    if let Some(adapter) = macos_window.accessibility_adapter.as_mut() {
                        adapter.update_view_focus_state(false);
                    }

                    // Dispatch focus-loss transition immediately.
                    let result = macos_window.process_window_events(0);
                    macos_window.apply_activation_pass_result(result);
                }
            }
        }

        /// Called when the window is moved
        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, _notification: &NSNotification) {
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let macos_window = &mut *(window_ptr as *mut MacOSWindow);
                    let frame = macos_window.window.frame();
                    // Snapshot event baseline before mutating (`WindowStateSource::Os` only
                    // advances the OS-sync baseline).
                    macos_window.snapshot_window_state_baseline("macos.window_did_move");
                    // Flip against the primary screen height so coordinates stay consistent across monitors.
                    if let Some(primary_height) = primary_screen_height() {
                        let top_left_x = frame.origin.x as i32;
                        let top_left_y =
                            (primary_height - frame.origin.y - frame.size.height) as i32;
                        let pos = WindowPosition::Initialized(
                            azul_core::geom::PhysicalPositionI32::new(top_left_x, top_left_y),
                        );
                        // Update with `WindowStateSource::Os` so `sync_window_state()` does not echo `setFrameTopLeftPoint`.
                        macos_window.common.update_window_state(
                            event::WindowStateSource::Os,
                            |ws| ws.position = pos,
                        );
                        if let Some(ref mut lw) = macos_window.common.layout_window {
                            lw.current_window_state.position = pos;
                        }
                    }
                    // GL surface may have moved to a different screen
                    macos_window.surface_needs_update = true;
                    // Under a point light, or reflecting the wallpaper behind
                    // it, the window's materials change as it moves.
                    let relight = macos_window
                        .common
                        .layout_window
                        .as_ref()
                        .is_some_and(azul_layout::window::LayoutWindow::materials_follow_window_position);
                    if relight {
                        macos_window.request_redraw();
                    }
                    // Dispatch the move delta immediately.
                    let result = macos_window.process_window_events(0);
                    macos_window.apply_activation_pass_result(result);
                }
            }
        }

        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn window_did_change_backing_properties(&self, _notification: &NSNotification) {
            // DPI/scale factor changed (e.g., moved to different display)
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let window = &mut *(window_ptr as *mut MacOSWindow);
                    if let Err(e) = window.handle_dpi_change() {
                        log_error!(LogCategory::Platform, "[macOS] DPI change error: {}", e);
                    }
                }
            }
        }

        #[unsafe(method(windowDidChangeScreen:))]
        fn window_did_change_screen(&self, _notification: &NSNotification) {
            // Window moved to another screen (not a monitor hotplug; config changes arrive in
            // `windowDidChangeScreenProfile:`).
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let window = &mut *(window_ptr as *mut MacOSWindow);
                    window.surface_needs_update = true;
                    if let Some(ref lw) = window.common.layout_window {
                        if let Ok(mut guard) = lw.monitors.lock() {
                            *guard = crate::desktop::display::refresh_monitors();
                        }
                    }
                    // Update current monitor, display link, and frame pacing even when backing
                    // scale is unchanged (e.g. moving between 2x 60 Hz and 2x 120 Hz displays).
                    if let Err(e) = window.handle_dpi_change() {
                        log_error!(LogCategory::Platform, "[macOS] monitor change error: {}", e);
                    }
                }
            }
        }

        #[unsafe(method(windowDidChangeScreenProfile:))]
        fn window_did_change_screen_profile(&self, _notification: &NSNotification) {
            // Screen configuration changed; compare monitor counts to distinguish hotplug from mode changes.
            if let Some(window_ptr) = self.ivars().window_ptr.get() {
                unsafe {
                    let window = &mut *(window_ptr as *mut MacOSWindow);
                    if let Some(ref mut lw) = window.common.layout_window {
                        let before = lw.monitors.lock().map(|g| g.len()).unwrap_or(0);
                        let refreshed = crate::desktop::display::refresh_monitors();
                        let after = refreshed.len();
                        if let Ok(mut guard) = lw.monitors.lock() {
                            *guard = refreshed;
                        }
                        lw.device_event_manager
                            .note_monitor_count_change(before, after);
                    }
                }
            }
        }

        #[unsafe(method_id(init))]
        fn init(this: Allocated<Self>) -> Option<Retained<Self>> {
            let this = this.set_ivars(WindowDelegateIvars {
                window_ptr: Cell::new(None),
            });
            unsafe { msg_send_id![super(this), init] }
        }
    }
);

// SAFETY: NSObjectProtocol has no safety requirements
unsafe impl NSObjectProtocol for WindowDelegate {}

// SAFETY: NSWindowDelegate has no safety requirements, and WindowDelegate is MainThreadOnly
unsafe impl NSWindowDelegate for WindowDelegate {}

impl WindowDelegate {
    /// Create a new WindowDelegate
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let result: Option<Retained<Self>> = unsafe { msg_send_id![Self::alloc(mtm), init] };
        result.expect("Failed to initialize WindowDelegate")
    }

    /// Set the window pointer for this delegate
    ///
    /// SAFETY: Caller must ensure the pointer remains valid for the lifetime of the delegate
    pub unsafe fn set_window_ptr(&self, window_ptr: *mut std::ffi::c_void) {
        self.ivars().window_ptr.set(Some(window_ptr));
    }

    /// The window is going away: a notification AppKit still sends finds no window.
    pub fn forget_window(&self) {
        self.ivars().window_ptr.set(None);
    }
}

// Helper Functions

/// Create OpenGL pixel format with proper attributes
fn create_opengl_pixel_format(
    mtm: MainThreadMarker,
) -> Result<Retained<NSOpenGLPixelFormat>, WindowError> {
    // OpenGL 3.2 Core Profile attributes
    let attrs: Vec<u32> = vec![
        5, // NSOpenGLPFADoubleBuffer
        12, 24, // NSOpenGLPFADepthSize(24)
        99, 0x3200, // NSOpenGLPFAOpenGLProfile(3.2 Core)
        8, 24, // NSOpenGLPFAColorSize(24)
        11, 8,  // NSOpenGLPFAAlphaSize(8)
        73, // NSOpenGLPFAAccelerated
        0,  // Null terminator
    ];

    // Note: NSOpenGLPixelFormat::initWithAttributes expects NonNull<u32> in objc2-app-kit 0.3.2
    unsafe {
        let attrs_ptr = std::ptr::NonNull::new_unchecked(attrs.as_ptr() as *mut u32);
        NSOpenGLPixelFormat::initWithAttributes(NSOpenGLPixelFormat::alloc(), attrs_ptr)
            .ok_or(WindowError::ContextCreationFailed)
    }
}

/// Makes `view`, the one the renderer draws into, the content of `window`: tagged sRGB, so that wide-gamut displays do
/// not oversaturate the colours, and first responder, so that the keyboard reaches it from the start.
fn put_render_view_into(window: &NSWindow, view: &NSView) {
    #[allow(unused_unsafe)] // (safe in some versions of objc2-app-kit)
    unsafe {
        window.setContentView(Some(view));
    }
    let tags = color_space::tag_window_srgb(window, view);
    log_info!(LogCategory::Rendering, "[MacOSWindow::new] {}", tags);
    unsafe {
        window.setInitialFirstResponder(Some(view));
        let responder: *const NSResponder = (view as *const NSView).cast();
        let _accepted = window.makeFirstResponder(Some(&*responder));
    }
}

// MacOSWindow - Main window implementation

/// Deferred native context menu queued until all `&mut MacOSWindow` borrows are dropped.
///
/// `popUpMenuPositioningItem:atLocation:inView:` spins a synchronous nested tracking run loop
/// where common-mode timers (`tickTimers:`) re-borrow the window, so callers park the menu
/// here and present it outside any window borrow (`right_mouse_up` or `presentPendingMenu:`).
pub(crate) struct PendingContextMenu {
    menu: Retained<NSMenu>,
    view: Retained<NSView>,
    /// Where it opens, logical px of the window's content.
    position: azul_core::geom::LogicalPosition,
}

/// Applies an OS-reported frame transition (minimize, restore, fullscreen) in lockstep with
/// `os_synced_state` and dispatches any accompanying size/position changes.
fn set_window_frame_and_dispatch(window: &mut MacOSWindow, frame: WindowFrame) {
    if window.common.current_window_state().flags.frame == frame {
        return;
    }
    window.snapshot_window_state_baseline("macos.set_window_frame_and_dispatch");
    // Advance `os_synced_state` via `WindowStateSource::Os` so `sync_window_state()` does not
    // echo `toggleFullScreen` back and cause a fullscreen toggle loop.
    window
        .common
        .update_window_state(event::WindowStateSource::Os, |ws| ws.flags.frame = frame);
    let result = window.process_window_events(0);
    window.apply_activation_pass_result(result);
}

// NSTextInputClient helpers shared by GLView and CPUView.
// AppKit measures ranges in UTF-16 units over `LayoutWindow::ime_document` (committed text
// with preedit spliced at the caret), bridged to engine bytes via `utf16_range_to_bytes` / `byte_range_to_utf16`.

fn ns_range_not_found() -> NSRange {
    NSRange {
        location: objc2_foundation::NSNotFound as usize,
        length: 0,
    }
}

fn ns_range_is_not_found(range: NSRange) -> bool {
    // AppKit passes `NSNotFound` (`NSIntegerMax`); also accept `usize::MAX`.
    range.location == objc2_foundation::NSNotFound as usize || range.location == usize::MAX
}

fn ns_object_to_string(string: &NSObject) -> String {
    // macOS sends either NSString or NSAttributedString — handle both.
    if let Some(ns_string) = string.downcast_ref::<NSString>() {
        ns_string.to_string()
    } else if let Some(attr_string) = string.downcast_ref::<NSAttributedString>() {
        unsafe { attr_string.string() }.to_string()
    } else {
        String::new()
    }
}

/// Converts an explicit `replacementRange` into a byte range of `document`, or `None` if `NSNotFound`.
fn ime_explicit_replacement(document: &str, range: NSRange) -> Option<(usize, usize)> {
    if ns_range_is_not_found(range) {
        return None;
    }
    Some(azul_layout::window::utf16_range_to_bytes(
        document,
        range.location,
        range.length,
    ))
}

/// The IME document and its marked byte range for this window.
unsafe fn ime_document_of(window: *const MacOSWindow) -> (String, Option<(usize, usize)>) {
    unsafe {
        let w = &*window;
        w.common
            .layout_window
            .as_ref()
            .map_or((String::new(), None), |lw| lw.ime_document())
    }
}

unsafe fn ime_has_marked_text(window: *const MacOSWindow) -> bool {
    unsafe {
        let w = &*window;
        w.common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.text_edit_manager.preedit_text().is_some())
    }
}

unsafe fn ime_marked_range(window: *const MacOSWindow) -> NSRange {
    unsafe {
        let (doc, marked) = ime_document_of(window);
        match marked {
            Some(range) => {
                let (location, length) = azul_layout::window::byte_range_to_utf16(&doc, range);
                NSRange { location, length }
            }
            None => ns_range_not_found(),
        }
    }
}

/// See `azul_layout::window::ime_selected_byte_range` for the rule.
unsafe fn ime_selected_range(window: *const MacOSWindow) -> NSRange {
    unsafe {
        let w = &*window;
        let (doc, marked) = ime_document_of(window);
        let (preedit_selection, committed_selection) =
            w.common.layout_window.as_ref().map_or((None, None), |lw| {
                let te = &lw.text_edit_manager;
                let preedit_selection = te.preedit().and_then(|composition| composition.cursor()).map(|(begin, end)| (begin, end.max(begin)));
                (preedit_selection, lw.focused_selection_byte_range())
            });
        let bytes = azul_layout::window::ime_selected_byte_range(
            doc.len(),
            marked,
            preedit_selection,
            committed_selection,
        );
        let (location, length) = azul_layout::window::byte_range_to_utf16(&doc, bytes);
        NSRange { location, length }
    }
}

unsafe fn ime_set_marked_text(
    window: *mut MacOSWindow,
    string: &NSObject,
    selected_range: NSRange,
    replacement_range: NSRange,
) {
    unsafe {
        let preedit = ns_object_to_string(string);
        log_trace!(
            LogCategory::Input,
            "[IME setMarkedText] letters={} selectedRange=({},{})",
            preedit.chars().count(),
            selected_range.location,
            selected_range.length
        );
        let (doc, marked) = ime_document_of(window);
        let macos_window = &mut *window;
        // Replace the explicit `replacementRange` (or live selection) by selecting and deleting it
        // before shaping the new preedit at the caret.
        if !preedit.is_empty() {
            if let Some(ref mut lw) = macos_window.common.layout_window {
                let selection = lw.focused_selection_byte_range();
                let action = azul_layout::window::ime_replacement_action(
                    ime_explicit_replacement(&doc, replacement_range),
                    marked,
                    selection,
                );
                let to_delete = match action {
                    azul_layout::window::ImeReplacement::ReplaceCommitted { start, end } => {
                        Some((start, end))
                    }
                    // No composition open and a live selection: the composition
                    // replaces it, whether the IME named it or not.
                    azul_layout::window::ImeReplacement::Implicit => {
                        selection.filter(|(a, b)| a != b && marked.is_none())
                    }
                    azul_layout::window::ImeReplacement::NotHonoured { start, end } => {
                        // Un-shape the current preedit, rebase `start..end` onto committed text
                        // (overlapping ranges collapse to the caret), delete it, then compose.
                        lw.end_preedit_shaping();
                        let rebased =
                            azul_layout::managers::text_edit::rebase_ime_range_onto_committed(
                                Some((start, end)),
                                marked,
                            )
                            .filter(|(a, b)| a != b);
                        log_debug!(
                        LogCategory::Input,
                        "[IME setMarkedText] replacementRange {}..{} (bytes) during a composition \
                         rebased onto the committed text as {:?} (10b-i-b-i-b)",
                        start,
                        end,
                        rebased
                    );
                        rebased
                    }
                };
                if let Some((start, end)) = to_delete {
                    if lw.set_focused_selection_from_byte_range(start, end) {
                        if let Some(focused) = lw.focus_manager.get_focused_node().copied() {
                            lw.delete_selection(focused, false);
                        }
                    } else {
                        log_debug!(
                            LogCategory::Input,
                            "[IME setMarkedText] replacementRange {}..{}: no focused editable to \
                         select in",
                            start,
                            end
                        );
                    }
                }
            }
        }
        if preedit.is_empty() {
            // AppKit clears marked text by passing an empty string; cancel composition and un-shape glyphs.
            if let Some(ref mut lw) = macos_window.common.layout_window {
                lw.text_edit_manager.clear_preedit();
                lw.end_preedit_shaping();
            }
            macos_window.request_redraw();
            return;
        }
        // Convert `selected_range` (UTF-16 units relative to `preedit`) to bytes for `set_preedit`.
        let (begin, end) = azul_layout::window::utf16_range_to_bytes(
            &preedit,
            selected_range.location,
            selected_range.length,
        );
        // Get the editing node before borrowing layout_window mutably
        let editing_info = macos_window.common.layout_window.as_ref().and_then(|lw| {
            let dom_id = lw.text_edit_manager.get_editing_dom_id()?;
            let node_id = lw.text_edit_manager.get_editing_node_id()?;
            Some((dom_id, node_id))
        });
        if let Some(ref mut lw) = macos_window.common.layout_window {
            lw.text_edit_manager.set_preedit(
                preedit,
                i32::try_from(begin).unwrap_or(i32::MAX),
                i32::try_from(end).unwrap_or(i32::MAX),
            );
            // Inject preedit into text cache and re-shape
            if let Some((dom_id, node_id)) = editing_info {
                lw.apply_preedit_to_text_cache(dom_id, node_id);
            }
        }
        macos_window.sync_ime_position_to_os();
        macos_window.request_redraw();
    }
}

unsafe fn ime_unmark_text(window: *mut MacOSWindow) {
    unsafe {
        let macos_window = &mut *window;
        // Per AppKit's contract, `unmarkText` commits the marked text rather than canceling it
        // (e.g. on focus loss); explicit cancellation arrives as empty `setMarkedText:`.
        let preedit = macos_window
            .common
            .layout_window
            .as_ref()
            .and_then(|lw| lw.text_edit_manager.preedit_text().map(String::from))
            .unwrap_or_default();
        if preedit.is_empty() {
            if let Some(ref mut lw) = macos_window.common.layout_window {
                lw.text_edit_manager.clear_preedit();
                lw.end_preedit_shaping();
            }
            macos_window.request_redraw();
            return;
        }
        if let Some(ref mut lw) = macos_window.common.layout_window {
            // The same two steps `insertText:` takes before inserting: un-shape
            // the composed glyphs (or the commit lands beside them) and end the
            // composition with the committed string on the `CompositionEnd`.
            lw.text_edit_manager.commit_composition(preedit.clone());
            lw.end_preedit_shaping();
        }
        macos_window.handle_text_input(&preedit);
    }
}

/// Returns the attributed substring of the IME document for `range` (used for reconversion and spell checking).
unsafe fn ime_attributed_substring(
    window: *const MacOSWindow,
    range: NSRange,
    actual_range: *mut NSRange,
) -> Option<Retained<NSAttributedString>> {
    unsafe {
        if ns_range_is_not_found(range) {
            return None;
        }
        let (doc, _) = ime_document_of(window);
        let (start, end) =
            azul_layout::window::utf16_range_to_bytes(&doc, range.location, range.length);
        if start >= end {
            return None;
        }
        if !actual_range.is_null() {
            let (location, length) = azul_layout::window::byte_range_to_utf16(&doc, (start, end));
            *actual_range = NSRange { location, length };
        }
        Some(NSAttributedString::from_nsstring(&NSString::from_str(
            &doc[start..end],
        )))
    }
}

unsafe fn ime_insert_text(window: *mut MacOSWindow, string: &NSObject, replacement_range: NSRange) {
    unsafe {
        let committed_text = ns_object_to_string(string);
        log_trace!(
            LogCategory::Input,
            "[IME insertText] letters={}",
            committed_text.chars().count()
        );
        if committed_text.is_empty() {
            return;
        }
        let (doc, marked) = ime_document_of(window);
        let macos_window = &mut *window;
        if let Some(ref mut lw) = macos_window.common.layout_window {
            // Apply explicit `replacementRange` (autocorrect/dictation): select and delete before inserting.
            let to_delete = match azul_layout::window::ime_replacement_action(
                ime_explicit_replacement(&doc, replacement_range),
                marked,
                lw.focused_selection_byte_range(),
            ) {
                azul_layout::window::ImeReplacement::Implicit => None,
                azul_layout::window::ImeReplacement::ReplaceCommitted { start, end } => {
                    Some((start, end))
                }
                azul_layout::window::ImeReplacement::NotHonoured { start, end } => {
                    // Commit any active composition first, rebase `start..end` onto committed text,
                    // delete the replaced span, and insert the new text at the resulting caret.
                    lw.text_edit_manager
                        .commit_composition(committed_text.clone());
                    lw.end_preedit_shaping();
                    let rebased =
                        azul_layout::managers::text_edit::rebase_ime_range_onto_committed(
                            Some((start, end)),
                            marked,
                        )
                        .filter(|(a, b)| a != b);
                    log_debug!(
                        LogCategory::Input,
                        "[IME insertText] replacementRange {}..{} (bytes) during a composition \
                     rebased onto the committed text as {:?} (10b-i-b-i-b)",
                        start,
                        end,
                        rebased
                    );
                    rebased
                }
            };
            if let Some((start, end)) = to_delete {
                if lw.set_focused_selection_from_byte_range(start, end) {
                    if let Some(focused) = lw.focus_manager.get_focused_node().copied() {
                        lw.delete_selection(focused, false);
                    }
                } else {
                    log_debug!(
                    LogCategory::Input,
                    "[IME insertText] replacementRange {}..{}: no focused editable to select in",
                    start,
                    end
                );
                }
            }
            // Commit composition and un-shape preedit glyphs before inserting so committed text
            // does not duplicate the preedit on screen.
            lw.text_edit_manager
                .commit_composition(committed_text.clone());
            lw.end_preedit_shaping();
        }
        macos_window.handle_text_input(&committed_text);
    }
}

/// Maps a screen point to a UTF-16 index in the IME document (`NSNotFound` if out of bounds).
unsafe fn ime_character_index_for_point(
    window: *const MacOSWindow,
    view_height: f64,
    point: NSPoint,
) -> usize {
    unsafe {
        let w = &*window;
        let Some(lw) = w.common.layout_window.as_ref() else {
            return objc2_foundation::NSNotFound as usize;
        };
        // Screen (bottom-left) -> window content (bottom-left) -> azul (top-left).
        let local = w.window.convertRectFromScreen(NSRect {
            origin: point,
            size: NSSize {
                width: 0.0,
                height: 0.0,
            },
        });
        let azul_point = azul_core::geom::LogicalPosition::new(
            local.origin.x as f32,
            (view_height - local.origin.y) as f32,
        );
        let Some(byte) = lw.focused_byte_offset_for_point(azul_point) else {
            return objc2_foundation::NSNotFound as usize;
        };
        let (doc, _) = ime_document_of(window);
        azul_layout::window::byte_offset_to_utf16(&doc, byte.min(doc.len()))
    }
}

/// Returns the screen rect for a UTF-16 character range of the IME document (candidate window placement),
/// falling back to the live caret rect or cached IME position.
unsafe fn ime_first_rect_for_character_range(
    window: *const MacOSWindow,
    view_height: f64,
    range: NSRange,
    actual_range: *mut NSRange,
) -> NSRect {
    unsafe {
        let w = &*window;
        let (doc, _) = ime_document_of(window);
        let from_range = if ns_range_is_not_found(range) {
            None
        } else {
            let (start, end) =
                azul_layout::window::utf16_range_to_bytes(&doc, range.location, range.length);
            w.common
                .layout_window
                .as_ref()
                .and_then(|lw| lw.focused_rect_for_byte_range(start, end))
                .map(|r| (r, (start, end)))
        };
        let rect = match from_range {
            Some((rect, bytes)) => {
                if !actual_range.is_null() {
                    let (location, length) = azul_layout::window::byte_range_to_utf16(&doc, bytes);
                    *actual_range = NSRange { location, length };
                }
                rect
            }
            None => {
                // Try live cursor rect from layout
                let cursor_rect = w
                    .common
                    .layout_window
                    .as_ref()
                    .and_then(|lw| lw.get_focused_cursor_rect_viewport());
                match cursor_rect {
                    Some(r) => r,
                    None => {
                        // Fallback: cached ime_position
                        use azul_core::window::ImePosition;
                        match w.common.current_window_state().ime_position {
                            ImePosition::Initialized(r) => r,
                            _ => {
                                log_trace!(
                                    LogCategory::Input,
                                    "[IME firstRect] no cursor rect, no ime_position"
                                );
                                return NSRect::ZERO;
                            }
                        }
                    }
                }
            }
        };

        log_trace!(
            LogCategory::Input,
            "[IME firstRect] rect at ({}, {}) size ({}, {})",
            rect.origin.x,
            rect.origin.y,
            rect.size.width,
            rect.size.height
        );

        // Convert from top-left (azul) to bottom-left (macOS) view coordinates
        let window_local = NSRect {
            origin: NSPoint {
                x: rect.origin.x as f64,
                y: view_height
                    - rect.origin.y as f64
                    - rect.size.height.max(MIN_IME_CURSOR_HEIGHT) as f64,
            },
            size: NSSize {
                width: rect.size.width.max(1.0) as f64,
                height: rect.size.height.max(MIN_IME_CURSOR_HEIGHT) as f64,
            },
        };
        // Convert from view-local to screen coordinates
        w.window.convertRectToScreen(window_local)
    }
}

/// Presents a [`PendingContextMenu`] synchronously; callers must drop all `&mut MacOSWindow` borrows first.
pub(crate) fn present_pending_context_menu(pending: &PendingContextMenu) {
    // The point is turned here, not when the menu was queued: the view may have another size now.
    let [x, y] = events::space_of(&pending.view).view_point(pending.position);
    MENUS_TRACKING.with(|n| n.set(n.get() + 1));
    // Typed binding matches the `BOOL` return signature (`msg_send!` void mismatch panics in debug);
    // activation is delivered via item target/action.
    let _selected: bool = pending.menu.popUpMenuPositioningItem_atLocation_inView(
        None,
        NSPoint::new(x, y),
        Some(&*pending.view),
    );
    MENUS_TRACKING.with(|n| n.set(n.get() - 1));
}

thread_local! {
    /// Active native context-menu tracking loop count; prevents deferred window frees while non-zero.
    static MENUS_TRACKING: Cell<u32> = const { Cell::new(0) };
}

pub struct MacOSWindow {
    /// The NSWindow instance
    window: Retained<NSWindow>,
    /// Window delegate for handling window events
    window_delegate: Retained<WindowDelegate>,
    /// Selected rendering backend
    backend: RenderBackend,
    /// OpenGL rendering components (if backend == OpenGL)
    gl_view: Option<Retained<GLView>>,
    /// OpenGL context
    gl_context: Option<Retained<NSOpenGLContext>>,
    /// OpenGL function loader
    gl_functions: Option<Rc<GlFunctions>>,
    /// CPU rendering components (if backend == CPU)
    cpu_view: Option<Retained<CPUView>>,
    /// Shared CPU rendering backend owning the retained pixmap, compositor, glyph cache, and damage diff.
    #[cfg(feature = "cpurender")]
    cpu_backend: crate::desktop::shell2::headless::CpuBackend,
    /// Window is open flag
    is_open: bool,
    /// The frame the window goes back to when it stops filling its screen.
    zoom: Zoom,
    /// The parent this window was attached to with `addChildWindow` (its
    /// registry key), so `close_window` can detach it again. 0 = none.
    child_of: u64,
    /// Main thread marker (required for AppKit)
    mtm: MainThreadMarker,
    /// Menu state (for hash-based diff updates)
    menu_state: menu::MenuState,

    /// Common window state (layout, resources, WebRender, etc.)
    pub common: event::CommonWindowState,

    /// Async font registry for background font scanning
    font_registry: Option<Arc<rust_fontconfig::registry::FcFontRegistry>>,
    /// Dynamic selector context for evaluating conditional CSS properties
    /// (viewport size, OS, theme, etc.) - updated on resize and theme change
    dynamic_selector_context: azul_css::dynamic_selector::DynamicSelectorContext,
    /// Icon provider for resolving icon names to renderable content
    icon_provider: azul_core::icon::SharedIconProvider,
    /// Synchronization for frame readiness (signals when WebRender has a new frame ready)
    new_frame_ready: Arc<(Mutex<bool>, Condvar)>,

    // Accessibility support
    /// Accessibility adapter for NSAccessibility integration (macOS screen readers)
    #[cfg(feature = "a11y")]
    accessibility_adapter: Option<accessibility::MacOSAccessibilityAdapter>,

    // Multi-window support
    /// Pending window creation requests (for popup menus, dialogs, etc.)
    /// Processed in Phase 3 of the event loop
    pub pending_window_creates: Vec<WindowCreateOptions>,

    /// Native context menu resolved by the last right-click, awaiting
    /// presentation outside the `&mut MacOSWindow` borrow (see
    /// [`PendingContextMenu`]).
    pending_context_menu: Option<PendingContextMenu>,
    /// Latches Control+click as a secondary click on `mouseDown:` so the matching `mouseUp:` dispatches
    /// right-button release even if Control is released first.
    ctrl_click_as_right: bool,

    // Tooltip
    /// Tooltip panel (for programmatic tooltip display)
    tooltip: Option<tooltip::TooltipWindow>,

    /// GPU damage rects from the last layout pass. When available,
    /// `request_redraw_in_rect` uses `setNeedsDisplayInRect:` instead of
    /// `setNeedsDisplay:` so macOS only redraws the changed regions.
    gpu_damage_rects: Vec<azul_core::geom::LogicalRect>,

    // Power Management
    /// IOPMAssertion ID for preventing system sleep (video playback)
    pm_assertion_id: Option<IOPMAssertionID>,

    // Timers and threads
    /// Active timers (TimerId -> NSTimer object)
    timers: std::collections::HashMap<usize, Retained<NSTimer>>,
    /// Thread timer (for polling thread messages every 16ms)
    thread_timer_running: Option<Retained<NSTimer>>,

    // VSync and display management
    /// `CVDisplayLink` handle for vsync synchronization (loaded via dlopen).
    display_link: Option<corevideo::DisplayLink>,
    /// The display link's callback context: the NSWindow behind a liveness
    /// flag. Intentionally leaked (see `retire_display_link`).
    display_link_target: Option<*const DisplayLinkTarget>,
    /// Controls starting and stopping the `CVDisplayLink` around active frame requests.
    frame_pacer: crate::desktop::shell2::common::frame_pacer::FramePacer,
    /// CoreVideo functions (loaded via dlopen for backward compatibility)
    cv_functions: Option<Arc<CoreVideoFunctions>>,
    /// Core Graphics functions (for display enumeration)
    cg_functions: Option<Arc<CoreGraphicsFunctions>>,
    /// Current display ID (CGDirectDisplayID) for this window
    current_display_id: Option<u32>,
    /// Whether the GL surface geometry changed (resize, move between screens)
    /// and `NSOpenGLContext::update()` needs to be called before the next frame.
    surface_needs_update: bool,
    /// Explicit redraw flag set by `request_redraw()` and consumed by `render_and_present_in_draw_rect()`,
    /// ensuring scroll-position updates bypass the no-visual-changes early return without waking idle vsync ticks.
    redraw_requested: bool,
    /// Last `NSWindow.backgroundColor` RGB applied for opaque windows, or `None` if unset.
    backdrop_rgb: Option<[u8; 3]>,
    /// Last `NSWindow.appearance` forced by `sync_native_appearance`, or `None` when inheriting system appearance.
    applied_chrome_mode: Option<azul_core::window::DarkLightMode>,
    /// The window's `<webview>`s (`webview::MacWebViews`), made at the first
    /// one: an app without a web view never loads WebKit.
    webviews: Option<webview::MacWebViews>,
    /// True while the window is kept transparent until `reveal_after_first_frame` reveals its first drawn document.
    awaiting_first_frame: bool,
    /// What the shadow of a borderless dialog was last cast for (`refresh_dialog_shadow`).
    dialog_shadow: DialogShadow,
    /// The draws since the window was ordered in that did not show its
    /// document yet (WebRender builds a frame after the pass that sent it).
    blank_first_draws: u32,
    /// True when WebRender published a frame after the last draw so the next pass presents it.
    frame_waiting: bool,
    /// Tracks in-flight async WebRender scenes and wait/render decisions (`common::frame_schedule`).
    frame_schedule: crate::desktop::shell2::common::frame_schedule::FrameSchedule,
    /// How the CPU view presents (`AZ_CPU_PRESENT`, parsed once from the app's settings).
    cpu_present: CpuPresentOptions,
    /// The physical size of the last frame the GPU path drew. A pass at
    /// another size (a resize, another screen's factor) is drawn in step with
    /// its transaction, whatever it sends.
    last_gpu_frame_size: Option<(u32, u32)>,
    /// True while an OS drag session initiated by `start_os_drag_if_it_left` is active.
    os_drag_running: bool,
    /// True after `release_native` has cleared native back-pointers and GPU resources prior to deferred drop.
    released: bool,
}

// Implement PlatformWindow trait for cross-platform event processing

// CoreGraphics pointer-lock primitives. AppKit has no equivalent: hiding and
// freezing the cursor are CG-level operations, and `NSCursor.hide` alone
// leaves the pointer moving (and still hitting screen edges).
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    /// `false` disconnects the physical mouse from the cursor position, so the
    /// cursor freezes while deltas keep flowing. Returns a `CGError` (0 = ok).
    fn CGAssociateMouseAndMouseCursorPosition(connected: u8) -> i32;
    fn CGDisplayHideCursor(display: u32) -> i32;
    fn CGDisplayShowCursor(display: u32) -> i32;
}

impl PlatformWindow for MacOSWindow {
    /// The transparency effects were switched: the window's material is the one it asked for, or
    /// `Opaque` (`CommonWindowState::effective_background_material`).
    fn reapply_background_material(&mut self) {
        let requested = self.common.current_window_state().flags.background_material;
        self.apply_background_material(requested);
    }

    fn start_native_eyedropper(
        &mut self,
        request_id: u64,
        channel: &azul_layout::managers::eyedropper::EyedropperChannel,
    ) -> bool {
        crate::desktop::eyedropper::macos::start(request_id, channel)
    }

    fn webview_backend(
        &mut self,
    ) -> Option<&mut dyn crate::desktop::shell2::common::webview::WebViewBackend> {
        self.webviews_mut()
            .map(|views| views as &mut dyn crate::desktop::shell2::common::webview::WebViewBackend)
    }

    fn regenerate_layout_once(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // The single pass. The bounded lifecycle loop lives in the trait
        // default `regenerate_layout`, which is what frame paths call.
        self.regenerate_layout_inner()
    }

    // 28 getter/setter methods generated by macro
    impl_platform_window_getters!(common);

    fn get_raw_window_handle(&self) -> RawWindowHandle {
        MacOSWindow::get_raw_window_handle(self)
    }

    fn prepare_callback_invocation(&mut self) -> event::InvokeSingleCallbackBorrows<'_> {
        // A callback may make a texture: with two windows on the GPU the context that is current can be the other one's.
        if let Some(own) = self.gl_context.as_ref() {
            unsafe {
                own.makeCurrentContext();
            }
        }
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

    // Timer Management (macOS/NSTimer Implementation)

    /// Enables or disables CoreGraphics pointer lock via `CGAssociateMouseAndMouseCursorPosition`
    /// and `CGDisplayHideCursor`/`CGDisplayShowCursor`.
    fn handle_set_pointer_lock(&mut self, locked: bool) -> bool {
        // kCGNullDirectDisplay: the hide/show calls are process-global, so the
        // display argument is not meaningful for them.
        const NULL_DISPLAY: u32 = 0;
        unsafe {
            if !locked {
                let _ = CGAssociateMouseAndMouseCursorPosition(1);
                let _ = CGDisplayShowCursor(NULL_DISPLAY);
                return false;
            }
            // 0 = success (CGError kCGErrorSuccess).
            if CGAssociateMouseAndMouseCursorPosition(0) != 0 {
                return false;
            }
            let _ = CGDisplayHideCursor(NULL_DISPLAY);
            true
        }
    }

    fn handle_begin_interactive_move(&mut self) -> WindowMove {
        // Delegate interactive window drag to AppKit's `performWindowDragWithEvent:` using `currentEvent`.
        let event = MainThreadMarker::new()
            .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent());
        // AppKit moves a window with the button that is down, so a key, a timer or a script starts nothing.
        let Some(event) = event.filter(|event| {
            matches!(event.r#type(), NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged)
        }) else {
            return WindowMove::Refused(MoveRefusal::NoPress);
        };
        self.window.performWindowDragWithEvent(&event);
        WindowMove::BySystem
    }

    fn titlebar_double_click(&self) -> azul_layout::window_top::TitlebarDoubleClick {
        title_bar::double_click_setting()
    }

    fn flush_a11y_tree_update(&mut self) {
        // Coalesce parked accessibility updates for end-of-turn delivery (`schedule_a11y_delivery`).
        #[cfg(feature = "a11y")]
        self.schedule_a11y_delivery();
    }

    fn start_timer(&mut self, timer_id: usize, timer: azul_layout::timer::Timer) {
        use super::common::event::PlatformWindow;

        let interval: f64 = timer.tick_millis() as f64 / 1000.0;

        // Store the timer in layout_window first
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .insert(azul_core::task::TimerId { id: timer_id }, timer);
        }

        // Invalidate any existing NSTimer for this ID before creating a new one.
        if let Some(old_timer) = self.timers.remove(&timer_id) {
            unsafe {
                old_timer.invalidate();
            }
        }

        // Schedule `tickTimers:` on the render view; `stop_timer()` invalidates before view release
        // and `tickTimers:` checks `window_ptr` validity before dereferencing.
        let timer_obj: Retained<NSTimer> = if let Some(ref gl_view) = self.gl_view {
            unsafe {
                msg_send_id![
                    NSTimer::class(),
                    scheduledTimerWithTimeInterval: interval,
                    target: &**gl_view,
                    selector: objc2::sel!(tickTimers:),
                    userInfo: std::ptr::null::<NSObject>(),
                    repeats: true
                ]
            }
        } else if let Some(ref cpu_view) = self.cpu_view {
            // CPU mode: schedule timer on CPUView instead of GLView
            unsafe {
                msg_send_id![
                    NSTimer::class(),
                    scheduledTimerWithTimeInterval: interval,
                    target: &**cpu_view,
                    selector: objc2::sel!(tickTimers:),
                    userInfo: std::ptr::null::<NSObject>(),
                    repeats: true
                ]
            }
        } else {
            return; // No view at all
        };

        // Register in `kCFRunLoopCommonModes` so timers keep firing during live resize and menu tracking.
        unsafe {
            let run_loop: *mut NSObject = msg_send![objc2::class!(NSRunLoop), currentRunLoop];
            let mode = objc2_foundation::ns_string!("kCFRunLoopCommonModes");
            let _: () = msg_send![&*run_loop, addTimer: &*timer_obj, forMode: mode];
        }

        self.timers.insert(timer_id, timer_obj);
    }

    fn stop_timer(&mut self, timer_id: usize) {
        // Invalidate NSTimer
        if let Some(timer) = self.timers.remove(&timer_id) {
            unsafe {
                timer.invalidate();
            }
        }

        // Remove from layout_window
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            layout_window
                .timers
                .remove(&azul_core::task::TimerId { id: timer_id });
        }
    }

    // Thread Management (macOS/NSTimer Implementation)

    fn start_thread_poll_timer(&mut self) {
        if self.thread_timer_running.is_some() {
            log_debug!(
                LogCategory::Timer,
                "[start_thread_poll_timer] Timer already running, skipping"
            );
            return; // Already running
        }

        log_debug!(
            LogCategory::Timer,
            "[start_thread_poll_timer] Starting thread poll timer (16ms interval)"
        );

        // Poll background thread writebacks via `tickTimers:` on the render view at the display refresh rate
        // so both GL and CPU backends run `process_timers_and_threads()`.
        let interval: f64 = self.frame_interval_secs();
        let timer: Retained<NSTimer> = if let Some(ref gl_view) = self.gl_view {
            unsafe {
                msg_send_id![
                    NSTimer::class(),
                    scheduledTimerWithTimeInterval: interval,
                    target: &**gl_view,
                    selector: objc2::sel!(tickTimers:),
                    userInfo: std::ptr::null::<NSObject>(),
                    repeats: true
                ]
            }
        } else if let Some(ref cpu_view) = self.cpu_view {
            unsafe {
                msg_send_id![
                    NSTimer::class(),
                    scheduledTimerWithTimeInterval: interval,
                    target: &**cpu_view,
                    selector: objc2::sel!(tickTimers:),
                    userInfo: std::ptr::null::<NSObject>(),
                    repeats: true
                ]
            }
        } else {
            return; // No view at all
        };

        // Keep polling during live resize / menu tracking (common modes; see
        // the identical registration in start_timer).
        unsafe {
            let run_loop: *mut NSObject = msg_send![objc2::class!(NSRunLoop), currentRunLoop];
            let mode = objc2_foundation::ns_string!("kCFRunLoopCommonModes");
            let _: () = msg_send![&*run_loop, addTimer: &*timer, forMode: mode];
        }

        self.thread_timer_running = Some(timer);
    }

    fn stop_thread_poll_timer(&mut self) {
        if let Some(timer) = self.thread_timer_running.take() {
            unsafe {
                timer.invalidate();
            }
        }
    }

    fn add_threads(
        &mut self,
        threads: std::collections::BTreeMap<azul_core::task::ThreadId, azul_layout::thread::Thread>,
    ) {
        log_debug!(
            LogCategory::Timer,
            "[add_threads] Adding {} threads",
            threads.len()
        );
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
        let me: *mut Self = self;
        for wptr in registry::get_all_window_ptrs() {
            if wptr.is_null() || core::ptr::eq(wptr, me) {
                continue;
            }
            let w = unsafe { &mut *wptr };
            w.common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            w.request_redraw();
        }
    }

    fn adopt_app_mode_in_other_windows(&mut self) {
        // The same registry walk as above; each window adopts the app's
        // mode through its own trigger (restyle, or a rebuild where its
        // `layout()` read the mode).
        let me: *mut Self = self;
        for wptr in registry::get_all_window_ptrs() {
            if wptr.is_null() || core::ptr::eq(wptr, me) {
                continue;
            }
            let w = unsafe { &mut *wptr };
            if w.adopt_app_mode() {
                w.request_redraw();
            }
            // Even when its mode did not move: a pin forces the chrome.
            w.sync_native_appearance();
        }
    }

    fn adopt_app_light_in_other_windows(&mut self) {
        let me: *mut Self = self;
        for wptr in registry::get_all_window_ptrs() {
            if wptr.is_null() || core::ptr::eq(wptr, me) {
                continue;
            }
            let w = unsafe { &mut *wptr };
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

    fn queue_window_create(&mut self, options: WindowCreateOptions) {
        self.pending_window_creates.push(options);
    }

    /// Wakes the main run loop so `drain_loop_work` executes pending window closes promptly.
    fn close_owed(&mut self) {
        crate::desktop::loop_waker::wake();
    }

    fn set_window_mouse_transparent(&mut self, transparent: bool) {
        // A following drag proxy lets clicks through to the parent that owns
        // the gesture; a borderless window already answers NO to
        // canBecomeKeyWindow, so it never steals focus either.
        self.window.setIgnoresMouseEvents(transparent);
    }

    fn popups_route_keys_natively(&self) -> bool {
        // `AzulPopupWindow` becomes key and receives its own keys; `AzulListPopupWindow` stays non-key
        // and receives forwarded navigation keys from its parent.
        true
    }

    fn deliver_forwarded_keys(&mut self) {
        // Immediately run an event pass on child windows that received forwarded keys from this parent.
        let me: *mut Self = self;
        for wptr in registry::get_all_window_ptrs() {
            if wptr.is_null() || core::ptr::eq(wptr, me) {
                continue;
            }
            let w = unsafe { &mut *wptr };
            if crate::desktop::shell2::common::transient::has_forwarded_keys(
                w.common.current_window_state(),
            ) {
                let r = w.process_window_events(0);
                w.apply_activation_pass_result(r);
            }
        }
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
            // Queue the native menu for presentation on a later turn (`presentPendingMenu:`) because
            // synchronous popup tracking spins a nested run loop while `&mut self` is live.
            self.queue_native_context_menu_at_position(menu, position, anchor);
            self.schedule_pending_menu_presentation();
        } else {
            // Show fallback DOM-based menu
            // Make show_window_based_context_menu public or inline its logic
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
            log_error!(
                LogCategory::Platform,
                "[macOS] Failed to show tooltip: {}",
                e
            );
        }
    }

    fn hide_tooltip_window(&mut self) {
        if let Err(e) = self.hide_tooltip() {
            log_error!(
                LogCategory::Platform,
                "[macOS] Failed to hide tooltip: {}",
                e
            );
        }
    }

    fn window_to_screen(&self) -> Option<azul_layout::placement::WindowToScreen> {
        Some(self.screen_mapping())
    }

    /// Returns true so shared key dispatch skips menu-bar accelerators already handled by AppKit;
    /// context menus still use the shared path.
    fn native_menu_bar_accelerators(&self) -> bool {
        true
    }

    fn sync_window_state(&mut self) {
        MacOSWindow::sync_window_state(self);
    }
}

impl MacOSWindow {
    /// Updates `NSWindow.appearance` to match `CommonWindowState::native_chrome_mode` (`Aqua`,
    /// `DarkAqua`, or `nil` to inherit desktop appearance), without altering `NSApp.appearance`.
    fn sync_native_appearance(&mut self) {
        use azul_core::window::DarkLightMode;

        let wanted = self.common.native_chrome_mode();
        if wanted == self.applied_chrome_mode {
            return;
        }
        unsafe {
            let appearance: *mut NSObject = match wanted {
                None => core::ptr::null_mut(),
                Some(mode) => {
                    let name = match mode {
                        DarkLightMode::Dark => ns_string!("NSAppearanceNameDarkAqua"),
                        DarkLightMode::Light => ns_string!("NSAppearanceNameAqua"),
                    };
                    let named: *mut NSObject =
                        msg_send![objc2::class!(NSAppearance), appearanceNamed: name];
                    if named.is_null() {
                        // Unknown to this AppKit: leave the chrome as it is
                        // rather than reset it to inherit.
                        return;
                    }
                    named
                }
            };
            let _: () = msg_send![&*self.window, setAppearance: appearance];
        }
        self.applied_chrome_mode = wanted;
    }

    /// Resolves the rendering backend, mapping `Auto` to OpenGL with CPU fallback.
    ///
    /// A window that asks for nothing gets `Auto`: the GPU, and the CPU renderer where there is no
    /// usable OpenGL. A menu keeps the CPU renderer: it is small, is up for a moment, and making a GL
    /// context would be most of the time until it shows. (Tests run headless, on the CPU renderer.)
    fn determine_backend(
        options: &WindowCreateOptions,
        shell: &crate::desktop::shell_settings::ShellSettings,
    ) -> RenderBackend {
        use crate::desktop::shell2::AzBackend;
        let hw_accel = options
            .renderer
            .as_option()
            .map(|r| r.hw_accel)
            .or(Some(options.window_state.renderer_options.hw_accel));
        let default = match options.window_state.flags.window_type {
            azul_core::window::WindowType::Normal => AzBackend::Auto,
            _ => AzBackend::Cpu,
        };
        match AzBackend::resolve_or(shell.backend.as_deref(), hw_accel, default) {
            AzBackend::Gpu => RenderBackend::OpenGL,
            AzBackend::Cpu | AzBackend::Headless => RenderBackend::CPU,
            #[cfg(feature = "web")]
            AzBackend::Web(_) => RenderBackend::CPU,
            // A menu is small and up for a moment, and making a GL context would be most of the time until it
            // shows: `auto` draws it on the CPU.
            AzBackend::Auto if options.window_state.flags.window_type != azul_core::window::WindowType::Normal => {
                RenderBackend::CPU
            }
            AzBackend::Auto => RenderBackend::OpenGL, // caller handles fallback
        }
    }

    /// Create OpenGL view with context and functions
    fn create_gl_view(
        frame: NSRect,
        mtm: MainThreadMarker,
    ) -> Result<(Retained<GLView>, Retained<NSOpenGLContext>, Rc<GlFunctions>), WindowError> {
        // Create pixel format
        let pixel_format = create_opengl_pixel_format(mtm)?;

        // Create GLView
        let gl_view: Option<Retained<GLView>> = unsafe {
            msg_send_id![
                GLView::alloc(mtm),
                initWithFrame: frame,
                pixelFormat: &*pixel_format,
            ]
        };

        let gl_view =
            gl_view.ok_or_else(|| WindowError::PlatformError("Failed to create GLView".into()))?;

        // Enable high-resolution backing store for Retina displays
        unsafe {
            let _: () = msg_send![&*gl_view, setWantsBestResolutionOpenGLSurface: YES];
        }

        // On macOS 10.13+, enable `wantsLayer` up front so AppKit does not later convert the view
        // and break its OpenGL context association.
        if unsafe { NSAppKitVersionNumber }.floor() > NSAppKitVersionNumber10_12 {
            let _: () = unsafe { msg_send![&*gl_view, setWantsLayer: YES] };
        }

        // Register for file drag-and-drop so the NSDraggingDestination methods fire.
        unsafe {
            let types = objc2_foundation::NSArray::from_slice(&[NSFilenamesPboardType]);
            gl_view.registerForDraggedTypes(&types);
        }

        // Get OpenGL context
        let gl_context =
            unsafe { gl_view.openGLContext() }.ok_or(WindowError::ContextCreationFailed)?;

        // Load GL functions
        let gl_functions = GlFunctions::initialize()
            .map_err(|e| WindowError::PlatformError(format!("Failed to load GL: {}", e)))?;

        Ok((gl_view, gl_context, Rc::new(gl_functions)))
    }

    /// Create CPU view
    fn create_cpu_view(frame: NSRect, mtm: MainThreadMarker) -> Retained<CPUView> {
        let view: Option<Retained<CPUView>> =
            unsafe { msg_send_id![CPUView::alloc(mtm), initWithFrame: frame] };
        let view = view.expect("Failed to create CPUView");
        // Register for file drag-and-drop so the NSDraggingDestination methods fire.
        unsafe {
            let types = objc2_foundation::NSArray::from_slice(&[NSFilenamesPboardType]);
            view.registerForDraggedTypes(&types);
        }
        view
    }

    /// Configures VSync on an OpenGL context (stubbed; frame pacing uses `CVDisplayLink`).
    fn configure_vsync(_gl_context: &NSOpenGLContext, vsync: azul_core::window::Vsync) {
        use azul_core::window::Vsync;

        // Disabled due to `msg_send!` type-encoding mismatch with `NSOpenGLContextParameter`;
        // `CVDisplayLink` drives frame pacing instead.

        let swap_interval = match vsync {
            Vsync::Enabled => 1,
            Vsync::Disabled => 0,
            Vsync::DontCare => 1,
        };

        log_debug!(
            LogCategory::Rendering,
            "[MacOSWindow::configure_vsync] VSync {} requested (swap interval: {}), using \
             CVDisplayLink instead",
            if swap_interval == 1 {
                "enabled"
            } else {
                "disabled"
            },
            swap_interval
        );
    }

    /// Updates `ws.monitor_id` and `current_display_id` from the window's current `NSScreen`.
    fn detect_current_monitor(&mut self) {
        use azul_core::window::MonitorId;

        // Get the screen the window is currently on
        let screen = unsafe { self.window.screen() };

        if let Some(screen) = screen {
            // Try to get CGDirectDisplayID from screen
            if let Some(display_id) = coregraphics::get_display_id_from_screen(&screen) {
                self.current_display_id = Some(display_id);

                // Get display bounds for hash computation
                let bounds = unsafe { screen.frame() };

                // Compute stable hash
                let hash = coregraphics::compute_monitor_hash(display_id, bounds);

                // Match `CGDirectDisplayID` against `NSScreen::screens` order so `ws.monitor_id`
                // stores the 0-based index expected by `display::get_monitors()` (works for mirrored displays too).
                let index = MainThreadMarker::new().and_then(|mtm| {
                    NSScreen::screens(mtm).iter().position(|s| {
                        coregraphics::get_display_id_from_screen(&s) == Some(display_id)
                    })
                });
                let Some(index) = index else {
                    log_warn!(
                        LogCategory::Window,
                        "[MacOSWindow] display_id={} not found in NSScreen::screens; leaving \
                         monitor_id unchanged",
                        display_id
                    );
                    return;
                };
                let monitor_id = MonitorId { index, hash };

                self.common.update_unsynced_state(|ws| {
                    ws.monitor_id = OptionU32::Some(monitor_id.index as u32);
                });

                log_debug!(
                    LogCategory::Window,
                    "[MacOSWindow] Monitor detected: display_id={}, index={}, hash={:x}",
                    display_id,
                    monitor_id.index,
                    hash
                );
            } else {
                log_warn!(
                    LogCategory::Window,
                    "[MacOSWindow] Failed to get CGDirectDisplayID from screen"
                );
                // Fallback: Use index 0 (main display)
                self.common
                    .update_unsynced_state(|ws| ws.monitor_id = OptionU32::Some(0));
            }
        } else {
            log_warn!(
                LogCategory::Window,
                "[MacOSWindow] No screen associated with window"
            );
            // Fallback: Use index 0 (main display)
            self.common
                .update_unsynced_state(|ws| ws.monitor_id = OptionU32::Some(0));
        }
    }

    /// Initializes `CVDisplayLink` for display-synchronized VSync pacing.
    fn initialize_display_link(&mut self) -> Result<(), String> {
        use azul_core::window::Vsync;

        // Skip setup if VSync is disabled.
        let vsync = self.common.current_window_state().renderer_options.vsync;
        if vsync == Vsync::Disabled {
            log_debug!(
                LogCategory::Rendering,
                "[CVDisplayLink] VSYNC disabled, skipping CVDisplayLink"
            );
            return Ok(());
        }

        // Check if CoreVideo functions are available
        let cv_functions = match &self.cv_functions {
            Some(funcs) => funcs.clone(),
            None => {
                log_debug!(
                    LogCategory::Rendering,
                    "[CVDisplayLink] CoreVideo not available, using fallback VSync"
                );
                // Try traditional VSync as fallback
                if let Some(ref gl_context) = self.gl_context {
                    Self::configure_vsync(gl_context, vsync);
                }
                return Ok(());
            }
        };

        // Get the display ID for this window
        let display_id = self.current_display_id.unwrap_or_else(|| {
            // Fallback to main display
            if let Some(ref cg_funcs) = self.cg_functions {
                cg_funcs.main_display_id()
            } else {
                coregraphics::CG_MAIN_DISPLAY_ID
            }
        });

        log_debug!(
            LogCategory::Rendering,
            "[CVDisplayLink] Creating display link for display {}",
            display_id
        );

        // Create CVDisplayLink for this display
        let display_link = corevideo::DisplayLink::new(display_id, cv_functions.clone())
            .map_err(|code| format!("CVDisplayLinkCreateWithCGDisplays failed: {}", code))?;

        // Route display-link ticks onto the main thread via `vsync_ticks` because AppKit is not thread-safe.
        vsync_ticks::install();

        extern "C" fn mark_views_dirty_on_main(context: *mut std::ffi::c_void) {
            // Main-thread vsync tick (`context` is a retained `NSWindow` pointer). Coalesces
            // pending frame requests per refresh interval while leaving idle windows as no-ops.
            unsafe {
                if !context.is_null() {
                    let ns_window = context as *const NSWindow;
                    if let Some(win) =
                        registry::get_window(ns_window as *mut objc2::runtime::AnyObject)
                    {
                        let win = &mut *win;
                        pace_trace(win.pace_trace_on(), "mark-dirty-on-main");
                        let pending = win.frame_pending();
                        // Let `frame_pacer` render pending frames, idle, or stop the display link.
                        use crate::desktop::shell2::common::frame_pacer::TickAction;
                        match win.frame_pacer.on_tick(pending) {
                            TickAction::Render if win.backend == RenderBackend::CPU => {
                                // Render CPU frames directly on the main-queue tick rather than inside
                                // `drawRect:` so damage marks display in the same run-loop cycle without 1-frame lag.
                                pace_trace(win.pace_trace_on(), "vsync-render");
                                let _ = win.render_and_present_in_draw_rect();
                            }
                            TickAction::Render => {
                                // GL (and any backend that must render inside
                                // drawRect): deliver the invalidation and let
                                // drawRect do the work, still vsync-aligned.
                                pace_trace(win.pace_trace_on(), "vsync-deliver");
                                win.deliver_invalidation_now();
                            }
                            TickAction::Idle => {}
                            TickAction::Stop => {
                                pace_trace(win.pace_trace_on(), "display-link-stop");
                                win.stop_display_link();
                                // The frames are over: what their layouts
                                // freed goes back to the system now.
                                azul_layout::probe::return_freed_memory();
                            }
                        }
                    }
                    // Balance the retain taken in display_link_callback.
                    objc2::ffi::objc_release(context.cast());
                }
            }
        }

        extern "C" fn display_link_callback(
            _display_link: corevideo::CVDisplayLinkRef,
            _in_now: *const corevideo::CVTimeStamp,
            _in_output_time: *const corevideo::CVTimeStamp,
            _flags_in: u64,
            _flags_out: *mut u64,
            display_link_context: *mut std::ffi::c_void,
        ) -> corevideo::CVReturn {
            // SAFETY: display_link_context is a leaked `DisplayLinkTarget`.
            // Retain the window under its lock while `alive` is true so cross-thread dispatch
            // never touches a freed `NSWindow`.
            unsafe {
                if display_link_context.is_null() {
                    return corevideo::K_CV_RETURN_SUCCESS;
                }
                let target = &*(display_link_context as *const DisplayLinkTarget);
                let Ok(_guard) = target.lock.lock() else {
                    return corevideo::K_CV_RETURN_SUCCESS;
                };
                if target.alive.load(std::sync::atomic::Ordering::Acquire)
                    && !target.window.is_null()
                {
                    pace_trace(target.pace_trace, "cvdisplaylink-fire");
                    objc2::ffi::objc_retain(target.window.cast());
                    vsync_ticks::deliver(target.window, mark_views_dirty_on_main);
                }
            }
            corevideo::K_CV_RETURN_SUCCESS
        }

        // The context: the NSWindow behind a liveness flag (leaked, see the type).
        let target: *const DisplayLinkTarget = Box::into_raw(Box::new(DisplayLinkTarget {
            lock: Mutex::new(()),
            alive: std::sync::atomic::AtomicBool::new(true),
            window: &*self.window as *const NSWindow as *mut std::ffi::c_void,
            pace_trace: self.pace_trace_on(),
        }));
        self.display_link_target = Some(target);
        let result = display_link
            .set_output_callback(display_link_callback, target as *mut std::ffi::c_void);

        if result != corevideo::K_CV_RETURN_SUCCESS {
            return Err(format!("CVDisplayLinkSetOutputCallback failed: {}", result));
        }

        // Leave the display link stopped until `request_frame()` starts it; `frame_pacer` stops it when idle.
        log_info!(
            LogCategory::Rendering,
            "[CVDisplayLink] Display link ready (started on demand)"
        );
        self.display_link = Some(display_link);
        self.frame_pacer.reset();
        self.request_frame_if_pending();

        Ok(())
    }

    /// Creates a `MacOSWindow`, optionally sharing `parent_lw`'s warmed font pool for child popups.
    pub fn new_with_fc_cache(
        options: WindowCreateOptions,
        app_data: RefAny,
        undo_manager: event::SharedUndoManager,
        app_shared: Arc<crate::desktop::shell2::common::app_shared::AppShared>,
        config: azul_core::resources::AppConfig,
        shared_icon_provider: azul_core::icon::SharedIconProvider,
        fc_cache: Arc<FcFontCache>,
        font_registry: Option<Arc<rust_fontconfig::registry::FcFontRegistry>>,
        // THE app-level font manager. A top-level window shares it rather than
        // building a private one; see `layout_window_sharing_fonts`.
        app_font_manager: Option<
            Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
        >,
        parent_lw: Option<&LayoutWindow>,
        mtm: MainThreadMarker,
    ) -> Result<Self, WindowError> {
        Self::new_with_options_internal(
            options,
            app_data,
            undo_manager,
            app_shared,
            config,
            shared_icon_provider,
            Some(fc_cache),
            font_registry,
            app_font_manager,
            parent_lw,
            mtm,
        )
    }

    /// Create a new macOS window with given options.
    pub fn new_with_options(
        options: WindowCreateOptions,
        app_data: RefAny,
        undo_manager: event::SharedUndoManager,
        app_shared: Arc<crate::desktop::shell2::common::app_shared::AppShared>,
        config: azul_core::resources::AppConfig,
        shared_icon_provider: azul_core::icon::SharedIconProvider,
        mtm: MainThreadMarker,
    ) -> Result<Self, WindowError> {
        Self::new_with_options_internal(
            options,
            app_data,
            undo_manager,
            app_shared,
            config,
            shared_icon_provider,
            None,
            None,
            None,
            None,
            mtm,
        )
    }

    /// Internal constructor with optional fc_cache parameter
    fn new_with_options_internal(
        mut options: WindowCreateOptions,
        app_data: RefAny,
        undo_manager: event::SharedUndoManager,
        app_shared: Arc<crate::desktop::shell2::common::app_shared::AppShared>,
        config: azul_core::resources::AppConfig,
        shared_icon_provider: azul_core::icon::SharedIconProvider,
        fc_cache_opt: Option<Arc<FcFontCache>>,
        font_registry: Option<Arc<rust_fontconfig::registry::FcFontRegistry>>,
        app_font_manager: Option<
            Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>,
        >,
        parent_lw: Option<&LayoutWindow>,
        mtm: MainThreadMarker,
    ) -> Result<Self, WindowError> {
        // A worker wakes the main queue when it has something to say, so no window
        // polls its workers every frame (`wake_main_for_threads`).
        azul_layout::thread::set_thread_wake(Some(wake_main_for_threads));
        // The marks of the app's start (`AZ_STARTUP=1`): a handle of its own, the window moves out of here.
        let startup = app_shared.startup_handle();
        startup.mark("window:new_begin");

        // If background_color is None and no material effect, use system window background
        // Note: When a material is set, the renderer will use transparent clear color automatically
        crate::desktop::shell2::common::resolve_initial_background_color(
            &mut options,
            &config.system_style,
            app_shared.mode(),
        );
        // For materials, leave background_color as None - renderer handles transparency

        log_debug!(
            LogCategory::Window,
            "[MacOSWindow::new] Starting window creation"
        );

        // Initialize NSApplication if needed
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Getting NSApplication..."
        );
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] NSApplication configured"
        );

        // Get screen dimensions for window positioning
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Getting main screen..."
        );
        let screen = NSScreen::mainScreen(mtm)
            .ok_or_else(|| WindowError::PlatformError("No main screen".into()))?;

        let screen_frame = screen.frame();
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Screen frame: {}x{}",
            screen_frame.size.width,
            screen_frame.size.height
        );

        // AppKit counts in points: one unit of a position is one logical px.
        super::common::opening::fit_new_window(&mut options, crate::desktop::display::get_monitors().as_ref(), |_| 1.0);

        // Determine window size from options
        let window_size = options.window_state.size.dimensions;
        let width = window_size.width as f64;
        let height = window_size.height as f64;

        // Center window on screen
        let x = (screen_frame.size.width - width) / 2.0;
        let y = (screen_frame.size.height - height) / 2.0;

        let content_rect = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));

        // Determine rendering backend
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Determining rendering backend..."
        );
        let requested_backend =
            match Self::determine_backend(&options, &app_shared.settings().shell) {
                RenderBackend::OpenGL => match app_shared.may_try_the_gpu() {
                    Verdict::TryTheGpu => RenderBackend::OpenGL,
                    Verdict::DrawOnTheCpu => RenderBackend::CPU,
                },
                RenderBackend::CPU => RenderBackend::CPU,
            };
        log_debug!(
            LogCategory::Window,
            "[MacOSWindow::new] Backend: {:?}",
            requested_backend
        );

        // Create content view based on backend
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Creating content view..."
        );
        let (backend, gl_view, gl_context, gl_functions, cpu_view) = match requested_backend {
            RenderBackend::OpenGL => {
                let made = Self::create_gl_view(content_rect, mtm).map_err(|e| e.to_string());
                // The driver's strings go through `check_gpu_blacklist`.
                let tried = match &made {
                    Ok((_, ctx, funcs)) => Ok(unsafe {
                        ctx.makeCurrentContext();
                        crate::desktop::shell2::common::compositor::query_gpu_info(&*funcs.functions)
                    }),
                    Err(e) => Err(e.clone()),
                };
                match (crate::desktop::shell2::common::compositor::gpu_or_why_the_cpu(tried), made) {
                    (Ok(info), Ok((view, ctx, funcs))) => {
                        log_debug!(
                            LogCategory::Rendering,
                            "[MacOSWindow::new] GPU OK: vendor={:?} renderer={:?} version={:?} glsl={:?}",
                            info.vendor,
                            info.renderer,
                            info.version,
                            info.glsl_version
                        );
                        let vsync = options.window_state.renderer_options.vsync;
                        Self::configure_vsync(&ctx, vsync);
                        (RenderBackend::OpenGL, Some(view), Some(ctx), Some(funcs), None)
                    }
                    (outcome, made) => {
                        log_warn!(
                            LogCategory::Rendering,
                            "[MacOSWindow::new] the CPU draws this window: {}",
                            outcome.err().unwrap_or_default()
                        );
                        // Drop the GL context/view/functions to tear down the GL state.
                        if let Ok((view, ctx, funcs)) = made {
                            drop(funcs);
                            drop(ctx);
                            drop(view);
                        }
                        let cpu = Self::create_cpu_view(content_rect, mtm);
                        (RenderBackend::CPU, None, None, None, Some(cpu))
                    }
                }
            }
            RenderBackend::CPU => {
                let view = Self::create_cpu_view(content_rect, mtm);
                (RenderBackend::CPU, None, None, None, Some(view))
            }
        };
        log_debug!(
            LogCategory::Window,
            "[MacOSWindow::new] Content view created, backend: {:?}",
            backend
        );
        startup.mark_with("window:content_view_created", || format!("backend={backend:?}"));

        // Create window style mask
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Creating window with style mask..."
        );
        // A parent-owned dialog with a titlebar has a close box, and no minimize or resize controls.
        let is_dialog_child = options.window_state.flags.window_type
            == azul_core::window::WindowType::Dialog
            && options.parent_window_id != 0;
        // A dialog that hangs on its parent has none of it: its content is the whole window.
        let is_attached_dialog = is_dialog_child
            && crate::desktop::shell2::common::transient::is_attached_dialog(
                &options.window_state,
            );
        // An owned top-level window (`WindowCreateOptions::owned`): a full window,
        // ordered with its owner like a dialog - above it, minimised with it.
        let is_owned_window = options.owned && options.parent_window_id != 0;
        let style_mask = if is_dialog_child {
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable
        } else {
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable
        };

        // Create the window
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Allocating NSWindow..."
        );
        let is_popup_child = options.window_state.flags.window_type
            == azul_core::window::WindowType::Menu
            && options.parent_window_id != 0;
        // A popup that leaves focus on its invoker (a combobox's list) is
        // never the key window - see `ListPopupWindow`.
        let keeps_invoker_focus = is_popup_child
            && !crate::desktop::shell2::common::transient::popup_takes_focus(
                &options.window_state,
            );
        let window: Retained<NSWindow> =
            if keeps_invoker_focus {
                let popup: Option<Retained<ListPopupWindow>> = unsafe {
                    msg_send_id![
                        mtm.alloc::<ListPopupWindow>(),
                        initWithContentRect: content_rect,
                        styleMask: style_mask,
                        backing: NSBackingStoreType::Buffered,
                        defer: false,
                    ]
                };
                Retained::into_super(popup.ok_or_else(|| {
                    WindowError::PlatformError("AzulListPopupWindow init failed".into())
                })?)
            } else if is_popup_child || is_attached_dialog {
                // A plain borderless window is never the key window, and a dialog has fields.
                let popup: Option<Retained<PopupWindow>> = unsafe {
                    msg_send_id![
                        mtm.alloc::<PopupWindow>(),
                        initWithContentRect: content_rect,
                        styleMask: style_mask,
                        backing: NSBackingStoreType::Buffered,
                        defer: false,
                    ]
                };
                Retained::into_super(popup.ok_or_else(|| {
                    WindowError::PlatformError("AzulPopupWindow init failed".into())
                })?)
            } else {
                unsafe {
                    NSWindow::initWithContentRect_styleMask_backing_defer(
                        mtm.alloc(),
                        content_rect,
                        style_mask,
                        NSBackingStoreType::Buffered,
                        false,
                    )
                }
            };
        log_trace!(LogCategory::Window, "[MacOSWindow::new] NSWindow created");
        startup.mark("window:nswindow_allocated");
        // Disable `releasedWhenClosed` because `Retained<NSWindow>` owns the reference and drops it in `Drop`.
        unsafe {
            window.setReleasedWhenClosed(false);
        }

        // Set window title
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Setting window title..."
        );
        let title = NSString::from_str(&options.window_state.title);
        window.setTitle(&title);
        log_trace!(LogCategory::Window, "[MacOSWindow::new] Window title set");

        // Upcast GLView/CPUView to NSView for contentView assignment.
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Setting content view..."
        );
        match (&gl_view, &cpu_view) {
            // Both views are subclasses of NSView.
            (Some(gl), _) => put_render_view_into(&window, unsafe { &*Retained::as_ptr(gl).cast::<NSView>() }),
            (None, Some(cpu)) => put_render_view_into(&window, unsafe { &*Retained::as_ptr(cpu).cast::<NSView>() }),
            (None, None) => return Err(WindowError::PlatformError("No content view created".into())),
        }

        // The decorations come before the place and the size: a changed style mask keeps the size of the
        // content, not of the window, so a window that filled the screen would end a title bar short of it.
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Applying window decorations: {:?}",
            options.window_state.flags.decorations
        );
        {
            let mut style_mask = window.styleMask();
            match options.window_state.flags.decorations {
                WindowDecorations::Normal => {
                    // Keep default decorations.
                }
                WindowDecorations::NoTitle | WindowDecorations::NoTitleAutoInject => {
                    // Extended frame: controls visible but no title
                    style_mask.insert(NSWindowStyleMask::FullSizeContentView);
                    window.setStyleMask(style_mask);
                    unsafe {
                        window.setTitlebarAppearsTransparent(true);
                        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
                    }
                }
                WindowDecorations::NoControls => {
                    // Title bar but no controls
                    style_mask.remove(NSWindowStyleMask::Closable);
                    style_mask.remove(NSWindowStyleMask::Miniaturizable);
                    window.setStyleMask(style_mask);
                }
                WindowDecorations::None => {
                    // Keep `Resizable` on borderless windows so AppKit preserves native edge-drag resizing.
                    style_mask.remove(NSWindowStyleMask::Titled);
                    style_mask.remove(NSWindowStyleMask::Closable);
                    style_mask.remove(NSWindowStyleMask::Miniaturizable);
                    window.setStyleMask(style_mask);
                }
            }
        }
        window.setContentSize(content_rect.size);

        // DO NOT show the window yet - we will show it after the first frame
        // is ready to prevent white flash
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Positioning window..."
        );
        {
            let monitor_index = options.window_state.monitor_id.into_option().unwrap_or(0);
            let target_monitor_id = azul_core::window::MonitorId {
                index: monitor_index as usize,
                hash: 0,
            };
            position_window_on_monitor(
                &window,
                target_monitor_id,
                options.window_state.position,
                options.window_state.size,
                options.parent_window_id,
                mtm,
            );
        }
        log_trace!(LogCategory::Window, "[MacOSWindow::new] Window positioned");

        // Attach child popups and dialogs via `addChildWindow` so they order with their parent
        // instead of floating above other applications.
        if is_popup_child || is_dialog_child || is_owned_window {
            if let Some(parent) = unsafe {
                registry::get_window(
                    options.parent_window_id as usize as *mut objc2::runtime::AnyObject,
                )
            } {
                unsafe {
                    (*parent).window.addChildWindow_ordered(
                        &window,
                        objc2_app_kit::NSWindowOrderingMode::Above,
                    );
                }
            }
        }

        // Apply initial window state based on options.window_state.flags.frame
        // Note: These will be applied before window is visible
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::new] Applying window frame state..."
        );
        let mut zoom = Zoom::default();
        unsafe {
            match options.window_state.flags.frame {
                WindowFrame::Fullscreen => {
                    window.toggleFullScreen(None);
                }
                WindowFrame::Maximized => {
                    if let Some(usable) = usable_frame(&window, mtm) {
                        zoom = Zoom::filled_at_start(frame_of(window.frame()), usable);
                        window.setFrame_display(ns_rect_of(usable), false);
                        // the first layout is made for the size the window has, not for the one it goes back to
                        if let Some(view) = window.contentView() {
                            let size = view.bounds().size;
                            options.window_state.size.dimensions =
                                azul_core::geom::LogicalSize::new(size.width as f32, size.height as f32);
                        }
                    }
                }
                WindowFrame::Minimized => {
                    window.miniaturize(None);
                }
                WindowFrame::Normal => {
                    // Window is already in normal state
                }
            }
        }

        // Save initial background material to apply after `MacOSWindow` is constructed.
        let initial_background_material = options.window_state.flags.background_material;

        // Create and set window delegate for handling window events
        let window_delegate = WindowDelegate::new(mtm);
        unsafe {
            let delegate_obj = ProtocolObject::from_ref(&*window_delegate);
            window.setDelegate(Some(delegate_obj));

            // Enable mouse moved events - required for cursor updates on hover
            // Without this, macOS only sends mouse events when a button is pressed
            window.setAcceptsMouseMovedEvents(true);
        }

        // Query actual HiDPI factor from NSWindow's screen
        let actual_hidpi_factor = unsafe {
            window
                .screen()
                .map(|screen| screen.backingScaleFactor() as f32)
                .unwrap_or(1.0)
        };

        // Make OpenGL context current before initializing WebRender
        if let Some(ref ctx) = gl_context {
            unsafe {
                ctx.makeCurrentContext();
            }
        }

        // Initialize GPU (WebRender + GL) or CPU rendering backend.
        let new_frame_ready = Arc::new((Mutex::new(false), Condvar::new()));
        let (
            wr_renderer,
            wr_render_api,
            wr_document_id,
            wr_id_namespace,
            wr_hit_tester,
            gl_context_ptr,
            renderer_type,
        ) = 'gpu: {
            // CPU backend: skip all WebRender/GL initialization entirely.
            if backend != RenderBackend::OpenGL {
                log_info!(
                    LogCategory::Rendering,
                    "[Window Init] CPU backend — skipping WebRender/GL initialization"
                );
                break 'gpu (
                    None,
                    None,
                    None,
                    None,
                    None,
                    OptionGlContextPtr::None,
                    RendererType::Software,
                );
            }
            let gl_funcs = match &gl_functions {
                Some(f) => f.functions.clone(),
                None => {
                    // Defensive: OpenGL backend selected but GL functions missing.
                    // Never dead-end to no-window — fall back to CPU rendering.
                    crate::plog_warn!(
                        "[macOS] OpenGL backend but no GL functions — falling back to CPU \
                         rendering"
                    );
                    break 'gpu (
                        None,
                        None,
                        None,
                        None,
                        None,
                        OptionGlContextPtr::None,
                        RendererType::Software,
                    );
                }
            };

            log_debug!(
                LogCategory::Rendering,
                "[Window Init] Creating WebRender instance (GPU)"
            );

            let notifier = Notifier {
                new_frame_ready: new_frame_ready.clone(),
                // Wake the event loop when WebRender finishes a frame while the display link is stopped.
                wake: Some(Arc::new(crate::desktop::loop_waker::wake)),
            };

            let (mut renderer, sender) = match webrender::create_webrender_instance(
                gl_funcs.clone(),
                Box::new(notifier),
                // NSOpenGLContext has no buffer-age query — no partial present.
                default_renderer_options(&options, create_program_cache(&gl_funcs), None),
                None,
            ) {
                Ok(rs) => rs,
                Err(e) => {
                    // WebRender failed to initialize on a context we thought was good.
                    // Never dead-end to no-window — fall back to CPU rendering.
                    crate::plog_warn!(
                        "[macOS] WebRender initialization failed: {:?} — falling back to CPU \
                         rendering for this window",
                        e
                    );
                    break 'gpu (
                        None,
                        None,
                        None,
                        None,
                        None,
                        OptionGlContextPtr::None,
                        RendererType::Software,
                    );
                }
            };

            startup.mark("webrender_ready");
            renderer.set_external_image_handler(Box::new(WrCompositor::default()));

            let render_api = sender.create_api();
            // Round initial document physical size to match `WindowSize::get_physical_size()`.
            let physical_size = options
                .window_state
                .size
                .dimensions
                .to_physical(actual_hidpi_factor);
            let framebuffer_size = webrender::api::units::DeviceIntSize::new(
                physical_size.width as i32,
                physical_size.height as i32,
            );

            let document_id = translate_document_id_wr(render_api.add_document(framebuffer_size));
            let id_namespace = translate_id_namespace_wr(render_api.get_namespace_id());
            // Skip WebRender's hit tester unless `AZ_WR_HIT_TESTER=1`; hit testing uses the layout tester.
            let hit_tester = app_shared.settings().webrender.hit_tester.then(|| {
                AsyncHitTester::Resolved(
                    render_api
                        .request_hit_tester(wr_translate_document_id(document_id))
                        .resolve(),
                )
            });
            let gl_ctx_inner = gl_context
                .as_ref()
                .map(|_| GlContextPtr::new(RendererType::Hardware, gl_funcs.clone()));
            // Verify shader compilation; drop GPU resources and fall back to CPU if GLSL fails.
            let gl_usable = gl_ctx_inner
                .as_ref()
                .map(|p| p.is_gl_usable())
                .unwrap_or(false);
            if gl_usable {
                (
                    Some(renderer),
                    Some(render_api),
                    Some(document_id),
                    Some(id_namespace),
                    hit_tester,
                    gl_ctx_inner.into(),
                    RendererType::Hardware,
                )
            } else {
                crate::plog_warn!(
                    "[macOS] GL context unusable (azul shaders failed to compile at any GLSL \
                     version) -- falling back to CPU rendering for this window"
                );
                // (WebRender stops a debug build whose renderer is dropped without it.)
                renderer.deinit();
                (
                    None,
                    None,
                    None,
                    None,
                    None,
                    OptionGlContextPtr::None,
                    RendererType::Software,
                )
            }
        };

        // The context was good and the renderer did not start on it: the window gets the view of the CPU renderer. (It
        // kept the one of the GPU, which nothing draws into.)
        let (backend, gl_view, gl_context, gl_functions, cpu_view) =
            if backend == RenderBackend::OpenGL && renderer_type == RendererType::Software {
                let cpu = Self::create_cpu_view(content_rect, mtm);
                put_render_view_into(&window, unsafe { &*Retained::as_ptr(&cpu).cast::<NSView>() });
                drop(gl_functions);
                drop(gl_context);
                drop(gl_view);
                (RenderBackend::CPU, None, None, None, Some(cpu))
            } else {
                (backend, gl_view, gl_context, gl_functions, cpu_view)
            };

        startup.mark_with("render_backend", || {
            format!(
                "backend={} requested={requested_backend:?} device=macos {renderer_type:?}",
                if renderer_type == RendererType::Hardware { "gpu" } else { "cpu" }
            )
        });
        // Initialize window state with actual HiDPI factor from screen
        let actual_dpi = (actual_hidpi_factor * BASE_DPI) as u32; // Convert scale factor to DPI
        // Read before the window state takes its fields out of `options`.
        let owner_window_id = crate::desktop::shell2::common::owned_window::owner_of(&options);
        let current_window_state = FullWindowState {
            window_id: options.window_state.window_id.clone(),
            title: options.window_state.title.clone(),
            size: WindowSize {
                dimensions: options.window_state.size.dimensions,
                dpi: actual_dpi, // Use actual DPI from screen
                min_dimensions: options.window_state.size.min_dimensions,
                max_dimensions: options.window_state.size.max_dimensions,
            },
            position: options.window_state.position,
            flags: options.window_state.flags,
            mode: options.window_state.mode,
            debug_state: options.window_state.debug_state,
            keyboard_state: Default::default(),
            mouse_state: Default::default(),
            touch_state: Default::default(),
            ime_position: options.window_state.ime_position,
            platform_specific_options: options.window_state.platform_specific_options.clone(),
            renderer_options: options.window_state.renderer_options,
            background_color: options.window_state.background_color,
            layout_callback: options.window_state.layout_callback,
            monitor_id: OptionU32::None, // Monitor ID will be set when we detect the actual monitor
            window_focused: true,
            active_route: azul_core::resources::OptionRouteMatch::None,
            pointer_seats: azul_core::window::PointerSeatVec::from_const_slice(&[]),
            keyboard_seats: azul_core::window::KeyboardSeatVec::from_const_slice(&[]),
        };

        // Initialize resource caches
        let renderer_resources = RendererResources::default();

        // Child windows share the parent's warmed font pool so text and icons resolve immediately.
        let fc_cache = fc_cache_opt.unwrap_or_else(|| Arc::new(FcFontCache::build()));
        let mut layout_window = match parent_lw {
            Some(parent) => {
                let child = LayoutWindow::from_font_manager(parent.font_manager.clone_shared());
                // Its metals read the desktop's wallpaper like any window's.
                crate::desktop::wallpaper::install(&child);
                child
            }
            // Shares the app-level manager's font pools instead of starting a
            // private universe; falls back to a fresh one when there is none.
            None => crate::desktop::shell2::common::layout::layout_window_sharing_fonts(
                app_font_manager.as_ref(),
                &fc_cache,
            )
            .map_err(|e| {
                WindowError::PlatformError(format!("Failed to create LayoutWindow: {:?}", e))
            })?,
        };

        startup.mark("window:layout_window_built");
        // Set document_id and id_namespace for this window (if GPU path)
        if let Some(did) = wr_document_id {
            layout_window.document_id = did;
        }
        if let Some(ns) = wr_id_namespace {
            layout_window.id_namespace = ns;
        }
        layout_window.current_window_state = current_window_state.clone();
        layout_window.renderer_type = Some(renderer_type);
        layout_window.routes = config.routes.clone();
        app_shared.seed_window(&mut layout_window, &config);
        // `<webview>`s are WKWebViews (`webview::MacWebViews`).
        layout_window
            .webviews
            .set_platform(azul_layout::managers::webview::WebViewPlatform::Backend);

        // Initialize monitor cache once at window creation
        if let Ok(mut guard) = layout_window.monitors.lock() {
            *guard = crate::desktop::display::get_monitors();
        }

        log_debug!(
            LogCategory::Layout,
            "[Window Init] LayoutWindow configured with document_id: {:?}",
            wr_document_id
        );

        // Keep OpenGL context current for WebRender rendering.

        // Initialize shared application data from the provided app_data
        let app_data_arc = Arc::new(RefCell::new(app_data));

        // Defer setting window state pointer until `MacOSWindow` is moved into its final address.

        log_info!(
            LogCategory::Window,
            "[Window Init] Window created successfully"
        );
        log_debug!(LogCategory::Window, "[Window Init] Backend: {:?}", backend);
        log_debug!(
            LogCategory::Rendering,
            "[Window Init] Renderer initialized: true"
        );
        log_debug!(
            LogCategory::Rendering,
            "[Window Init] GL Context: {}",
            if gl_context.is_some() { "Some" } else { "None" }
        );

        // Load CoreVideo and CoreGraphics functions for VSync and monitor detection.
        let cv_functions = match CoreVideoFunctions::load() {
            Ok(funcs) => {
                log_debug!(
                    LogCategory::Platform,
                    "[Window Init] CoreVideo loaded successfully"
                );
                Some(funcs)
            }
            Err(e) => {
                log_debug!(
                    LogCategory::Platform,
                    "[Window Init] CoreVideo not available: {} - VSYNC will use fallback",
                    e
                );
                None
            }
        };

        let cg_functions = match CoreGraphicsFunctions::load() {
            Ok(funcs) => {
                log_debug!(
                    LogCategory::Platform,
                    "[Window Init] Core Graphics loaded successfully"
                );
                Some(funcs)
            }
            Err(e) => {
                log_debug!(
                    LogCategory::Platform,
                    "[Window Init] Core Graphics not available: {} - monitor detection will use \
                     fallback",
                    e
                );
                None
            }
        };

        // Create dynamic selector context before moving current_window_state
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

        let mut common = event::CommonWindowState::new(
            current_window_state,
            options.mode,
            options.background_color_light,
            options.background_color_dark,
            fc_cache,
            system_style,
            app_data_arc,
            undo_manager,
            app_shared,
        );
        common.set_layout_window(layout_window);
        common.owner_window_id = owner_window_id;
        common.renderer_resources = renderer_resources;
        common.render_api = wr_render_api;
        common.renderer = wr_renderer;
        common.hit_tester = wr_hit_tester;
        // Always initialize `cpu_hit_tester` since `perform_hit_test` uses it in both CPU and GPU modes.
        common.cpu_hit_tester = Some(azul_layout::headless::CpuHitTester::new());
        common.document_id = wr_document_id;
        common.id_namespace = wr_id_namespace;
        common.gl_context_ptr = gl_context_ptr;
        common.regen = event::RegenerationState::idle_initial();

        let cpu_present = cpu_present_options_of(&common.app.settings().shell);
        let mut window = Self {
            window,
            window_delegate,
            backend,
            gl_view,
            gl_context,
            gl_functions,
            cpu_view,
            #[cfg(feature = "cpurender")]
            cpu_backend: crate::desktop::shell2::headless::CpuBackend::for_config(&config),
            is_open: true,
            zoom,
            child_of: if is_popup_child || is_dialog_child {
                options.parent_window_id
            } else {
                0
            },
            mtm,
            menu_state: menu::MenuState::new(), // TODO: build initial menu state from layout_window
            common,
            font_registry,
            dynamic_selector_context,
            icon_provider: shared_icon_provider,
            new_frame_ready,
            #[cfg(feature = "a11y")]
            accessibility_adapter: None, // Will be initialized after first layout
            pending_window_creates: Vec::new(),
            pending_context_menu: None,
            ctrl_click_as_right: false,
            tooltip: None, // Created lazily when first needed
            gpu_damage_rects: Vec::new(),
            pm_assertion_id: None, // No sleep prevention by default
            timers: std::collections::HashMap::new(),
            thread_timer_running: None,
            display_link: None, // Will be initialized when VSYNC is enabled
            display_link_target: None,
            frame_pacer: crate::desktop::shell2::common::frame_pacer::FramePacer::new(),
            cv_functions,
            cg_functions,
            current_display_id: None, // Will be set after monitor detection
            surface_needs_update: true, // First frame always needs update
            redraw_requested: true,   // First frame must not be skipped
            backdrop_rgb: None,
            applied_chrome_mode: None, // a fresh NSWindow inherits its appearance
            webviews: None,            // made (and WebKit loaded) at the first web view
            awaiting_first_frame: false,
            dialog_shadow: if is_attached_dialog {
                DialogShadow::Stale
            } else {
                DialogShadow::NoDialog
            },
            blank_first_draws: 0,
            frame_waiting: false,
            frame_schedule: crate::desktop::shell2::common::frame_schedule::FrameSchedule::new(),
            cpu_present,
            last_gpu_frame_size: None, // the first frame is drawn in step
            os_drag_running: false,
            released: false,
        };

        startup.mark("window:struct_built");
        // Set on-demand accessibility mode before initial layout to avoid eagerly building unused trees.
        #[cfg(feature = "a11y")]
        {
            if !window.a11y_eager() {
                if let Some(lw) = window.common.layout_window.as_mut() {
                    lw.a11y_manager.on_demand = true;
                }
            }
        }
        // The titlebar in the mode the window will show, before it is ever
        // drawn: a window opened under a dark pin on a light desktop must not
        // flash a light titlebar.
        window.sync_native_appearance();

        // Defer delegate back-pointer setup to `finalize_delegate_pointer()` after returning `MacOSWindow`.

        // Set up WebRender document with root pipeline and viewport
        // This only needs to be done once at initialization

        // Defer the first WebRender transaction to `drawRect:`.

        // Invoke `create_callback` after GL context setup and before initial layout.
        if let Some(mut callback) = options.create_callback.into_option() {
            log_debug!(
                LogCategory::Callbacks,
                "[Window Init] Invoking create_callback..."
            );

            use std::ptr;

            use azul_core::window::RawWindowHandle;

            let raw_handle = RawWindowHandle::MacOS(MacOSHandle {
                ns_window: Retained::as_ptr(&window.window) as *mut _,
                ns_view: ptr::null_mut(),
            });

            // Get mutable references needed for invoke_single_callback
            let app_data = window.common.app_data.clone();
            let borrows = window.common.layout_borrows();
            let layout_window = borrows
                .layout_window
                .expect("LayoutWindow should exist at this point");
            let fc_cache_clone = (**borrows.fc_cache).clone();

            // Get app_data for callback
            let mut app_data_ref = app_data.borrow_mut();

            let callback_result = layout_window.invoke_single_callback(
                &mut callback,
                &mut app_data_ref,
                &raw_handle,
                borrows.gl_context_ptr,
                borrows.system_style.clone(),
                &azul_layout::callbacks::ExternalSystemCallbacks::rust_internal(),
                borrows.previous_window_state,
                borrows.current_window_state,
                borrows.renderer_resources,
            );

            // Process callback changes via apply_user_change
            drop(app_data_ref); // Release borrow before apply_user_change
            use crate::desktop::shell2::common::event::PlatformWindow;
            window.seed_window_state_baseline("macos.new_with_options.create_callback");
            let (changes, _update) = callback_result;
            for change in &changes {
                let r = window.apply_user_change(change);
                if r != azul_core::events::ProcessEventResult::DoNothing {
                    window
                        .common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                }
            }
            // Sync window state to OS (handles close_requested, title, size, etc.)
            window.sync_window_state();

            log_debug!(
                LogCategory::Callbacks,
                "[Window Init] create_callback completed"
            );
            startup.mark("window:create_callback_done");
        }

        // Register debug timer is now done from run() with explicit channel + component map

        // Perform initial layout
        log_debug!(
            LogCategory::Layout,
            "[Window Init] Performing initial layout"
        );
        // Run the initial layout pass with `create_callback` changes applied and retire initial requests.
        let initial_layout_epoch = window.common.regen_epoch();
        if let Err(e) = window.regenerate_layout() {
            log_warn!(
                LogCategory::Layout,
                "[Window Init] WARNING: Initial layout failed: {}",
                e
            );
        }
        window
            .common
            .clear_regeneration_unless_reraised(initial_layout_epoch);

        startup.mark("window:initial_layout_done");
        // A window created to fit its content (a window-drawn menu) takes the size
        // its first layout measured, before it is ever shown.
        if options.size_to_content {
            window.fit_to_content();
        }

        // Install the application menu bar from the root DOM's menu_bar (if any).
        window.apply_menu_bar_from_dom();
        startup.mark("window:menu_bar_applied");

        // Initialize accessibility adapter after first layout
        #[cfg(feature = "a11y")]
        {
            log_debug!(
                LogCategory::Platform,
                "[Window Init] Initializing accessibility support"
            );
            window.init_accessibility();
            startup.mark("window:a11y_initialized");
        }

        // `display_list_initialized` remains false so the first `drawRect:` builds and submits the transaction.

        // Detect current monitor and set monitor_id
        window.detect_current_monitor();
        startup.mark("window:monitor_detected");

        // Initialize `CVDisplayLink` for VSync if enabled.
        if let Err(e) = window.initialize_display_link() {
            log_warn!(
                LogCategory::Rendering,
                "[Window Init] CVDisplayLink initialization failed: {}",
                e
            );
            // Non-fatal: continue without VSync.
        }
        startup.mark("window:display_link_ready");

        // Apply initial background material if not Opaque
        // This must be done after the window struct is built but before showing
        if !matches!(
            initial_background_material,
            WindowBackgroundMaterial::Opaque
        ) {
            log_trace!(
                LogCategory::Window,
                "[Window Init] Applying initial background material: {:?}",
                initial_background_material
            );
            window.apply_background_material(initial_background_material);
        }

        // Set opaque window background to the clear color before the first frame to prevent white flash.
        if matches!(initial_background_material, WindowBackgroundMaterial::Opaque) {
            let c = window.common.clear_color();
            unsafe {
                let backdrop = NSColor::colorWithRed_green_blue_alpha(
                    f64::from(c.r) / 255.0,
                    f64::from(c.g) / 255.0,
                    f64::from(c.b) / 255.0,
                    1.0,
                );
                window.window.setBackgroundColor(Some(&backdrop));
            }
        }

        // Apply initial window state for fields not set during window creation
        // (title, size, frame, decorations, background_material are set above)
        window.apply_initial_window_state();
        // The traffic lights where the window's options put them (after the
        // decorations, which decide the titlebar AppKit lays them out in).
        window.apply_traffic_light_position();

        // Show window - drawRect will handle the first frame rendering
        if window.common.current_window_state().flags.is_visible {
            log_debug!(
                LogCategory::Window,
                "[Window Init] Making window visible (first frame will be rendered in drawRect)..."
            );
            // Order non-key list popups front without `makeKeyAndOrderFront`, keeping window
            // transparent until `awaiting_first_frame` clears on the first drawn document.
            window.window.setAlphaValue(0.0);
            window.awaiting_first_frame = true;
            if crate::desktop::shell2::common::transient::popup_takes_focus(
                window.common.current_window_state(),
            ) {
                window.window.makeKeyAndOrderFront(None);
            } else {
                window.window.orderFront(None);
            }
            // Ordering the window in lays its titlebar out: again.
            window.apply_traffic_light_position();
            startup.mark("window:ordered_in");
        } else {
            log_debug!(
                LogCategory::Window,
                "[Window Init] Window created hidden (is_visible=false)"
            );
            // Its first picture may come in an hour, and the renderer is made.
            window.common.app.gpu_did_not_end_the_app();
        }

        // Read back the actual window position from the OS and store it
        // so that titlebar drag callbacks can compute correct new positions.
        {
            let frame = window.window.frame();
            // Convert bottom-left global coordinates anchored to the primary screen into top-left state coordinates.
            if let Some(primary_height) = primary_screen_height() {
                let top_left_x = frame.origin.x as i32;
                let top_left_y = (primary_height - frame.origin.y - frame.size.height) as i32;
                let pos = WindowPosition::Initialized(azul_core::geom::PhysicalPositionI32::new(
                    top_left_x, top_left_y,
                ));
                window
                    .common
                    .update_window_state(event::WindowStateSource::Os, |ws| ws.position = pos);
                if let Some(ref mut lw) = window.common.layout_window {
                    lw.current_window_state.position = pos;
                }
            }
        }

        // Seed both event-diff and OS-sync baselines after creation-time setup so the first frame
        // does not echo geometry or emit phantom move events.
        window.seed_window_state_baseline("macos.new_with_options.seed_baseline");
        window.common.mark_os_synced();

        log_info!(
            LogCategory::Window,
            "[Window Init] Window initialization complete"
        );
        startup.mark("window:new_done");
        Ok(window)
    }

    /// Regenerates layout and display list for the current window on resize, DOM updates, or layout changes.
    pub fn regenerate_layout_inner(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // Populate safe-area insets (notch / rounded corners) from the content
        // view so `CallbackInfo::get_safe_area_insets` + CSS env(safe-area-inset-*)
        // reflect the display. NSView is main-thread-only, so the read is safe.
        let safe_area = self.window.contentView().map(|cv| {
            let i = cv.safeAreaInsets();
            // Height of the content view covered by a full-size titlebar (0 for plain or fullscreen windows).
            let titlebar_band =
                (cv.frame().size.height - self.window.contentLayoutRect().size.height).max(0.0);
            layout_safe_area_insets((i.top, i.left, i.bottom, i.right), titlebar_band)
        });
        // The title bar as it stands now, for `env(titlebar-area-*)`.
        let titlebar = self.measure_titlebar();
        // Take the relayout reason tag before borrowing `layout_window`.
        let relayout_reason = self.common.take_relayout_reason();

        let borrows = self.common.layout_borrows();
        let layout_window = borrows.layout_window.ok_or("No layout window")?;
        layout_window.frame_titlebar = titlebar;
        if let Some((top, left, bottom, right)) = safe_area {
            let mk = |v: f64| {
                if v > 0.5 {
                    azul_css::props::basic::OptionPixelValue::Some(
                        azul_css::props::basic::PixelValue::px(v as f32),
                    )
                } else {
                    azul_css::props::basic::OptionPixelValue::None
                }
            };
            layout_window.safe_area_insets = azul_css::system::SafeAreaInsets {
                top: mk(top),
                bottom: mk(bottom),
                left: mk(left),
                right: mk(right),
                // No keyboard inset at this site: a titlebar/desktop
                // surface never has an on-screen keyboard over it.
                keyboard: azul_css::props::basic::pixel::OptionPixelValue::None,
            };
        }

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
                    LogCategory::Layout,
                    msg.message.as_str().to_string(),
                    None,
                );
            }
        }

        // Leave regeneration flag management to `render_and_present_in_draw_rect`.

        // Rebuild the hit tester from the new layout results (a GPU window
        // needs it exactly as much as a CPU one: it is the only one), unless
        // the layout did not change.
        self.common.rebuild_cpu_hit_tester_after(&result);

        // Mark accessibility tree for update after layout
        #[cfg(feature = "a11y")]
        {
            self.common.a11y_dirty = true;
        }

        // Drain Mount/AfterMount/Unmount lifecycle events produced by reconciliation.

        // Sync IME position after layout.
        self.update_ime_position_from_cursor();
        self.sync_ime_position_to_os();

        // Re-apply the menu bar in case a DOM regeneration changed the root
        // menu_bar (hash-guarded, so a no-op when unchanged).
        self.apply_menu_bar_from_dom();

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

    /// Returns the current HiDPI backing scale factor from the window's `NSScreen`.
    pub fn get_hidpi_factor(&self) -> DpiScaleFactor {
        use azul_css::props::basic::FloatValue;
        DpiScaleFactor {
            inner: FloatValue::new(unsafe {
                self.window
                    .screen()
                    .map(|screen| screen.backingScaleFactor() as f32)
                    .unwrap_or(1.0)
            }),
        }
    }

    /// Get the raw window handle for this window
    pub fn get_raw_window_handle(&self) -> RawWindowHandle {
        let ns_window_ptr = &*self.window as *const NSWindow as *mut std::ffi::c_void;
        let ns_view_ptr = if let Some(ref gl_view) = self.gl_view {
            &**gl_view as *const GLView as *mut std::ffi::c_void
        } else if let Some(ref cpu_view) = self.cpu_view {
            &**cpu_view as *const CPUView as *mut std::ffi::c_void
        } else {
            std::ptr::null_mut()
        };

        RawWindowHandle::MacOS(MacOSHandle {
            ns_window: ns_window_ptr,
            ns_view: ns_view_ptr,
        })
    }

    /// Handles display scale or monitor changes (`NSWindowDidChangeBackingPropertiesNotification`).
    pub fn handle_dpi_change(&mut self) -> Result<(), String> {
        let new_hidpi = self.get_hidpi_factor();
        let old_hidpi = self.common.current_window_state().size.get_hidpi_factor();

        // Snapshot baseline before `detect_current_monitor()` so `WindowMonitorChanged` diffs are preserved.
        let old_display_id = self.current_display_id;
        self.snapshot_window_state_baseline("macos.handle_dpi_change");
        self.detect_current_monitor();
        let new_display_id = self.current_display_id;

        // If display changed, we may need to recreate CVDisplayLink
        if old_display_id != new_display_id {
            log_debug!(
                LogCategory::Window,
                "[DPI Change] Display changed: {:?} -> {:?}",
                old_display_id,
                new_display_id
            );

            // Stop old display link
            if let Some(old_link) = self.display_link.take() {
                if old_link.is_running() {
                    old_link.stop();
                }
                // DisplayLink will be dropped here
            }
            // Whatever the pacer thought ran is gone with it.
            self.frame_pacer.reset();

            // Recreate display link for new display
            if let Err(e) = self.initialize_display_link() {
                log_warn!(
                    LogCategory::Rendering,
                    "[DPI Change] Failed to recreate CVDisplayLink: {}",
                    e
                );
                // Not fatal - continue without display link
            }
        }

        // Only process if DPI actually changed. Two same-DPI displays still
        // move the window between monitors, and that delta is already
        // snapshotted, so it is dispatched here rather than left live.
        if (new_hidpi.inner.get() - old_hidpi.inner.get()).abs() < 0.001 {
            let result = self.process_window_events(0);
            self.apply_activation_pass_result(result);
            return Ok(());
        }

        log_debug!(
            LogCategory::Window,
            "[DPI Change] {} -> {}",
            old_hidpi.inner.get(),
            new_hidpi.inner.get()
        );

        // Update DPI in window state and dispatch events against the baseline captured above.
        self.common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dpi = (new_hidpi.inner.get() * BASE_DPI) as u32
            });
        // Invalidate retained CPU pixels since logical display lists are unchanged across scale changes.
        self.cpu_frame_scale_changed();
        let result = self.process_window_events(0);
        self.apply_activation_pass_result(result);

        // Regenerate layout with new DPI
        self.regenerate_layout()?;

        // Mark display list dirty and schedule redraw so the new backing scale renders.
        self.common.display_list_dirty = true;
        self.request_redraw();

        Ok(())
    }

    /// Applies remaining startup window state fields not handled during construction
    /// (position, min/max size, cursor, IME, drag/always-on-top flags) and seeds sync baselines.
    fn apply_initial_window_state(&mut self) {
        use azul_core::{geom::OptionLogicalSize, window::WindowPosition};

        // Min dimensions
        if let OptionLogicalSize::Some(dims) =
            self.common.current_window_state().size.min_dimensions
        {
            let min_size = NSSize::new(dims.width as f64, dims.height as f64);
            unsafe {
                self.window.setContentMinSize(min_size);
            }
        }

        // Max dimensions
        if let OptionLogicalSize::Some(dims) =
            self.common.current_window_state().size.max_dimensions
        {
            let max_size = NSSize::new(dims.width as f64, dims.height as f64);
            unsafe {
                self.window.setContentMaxSize(max_size);
            }
        }

        // Position (if explicitly set — overrides center()); a window that fills its screen is where it belongs
        let fills = self.common.current_window_state().flags.frame == WindowFrame::Maximized;
        if let (WindowPosition::Initialized(pos), false) = (self.common.current_window_state().position, fills) {
            unsafe {
                // Flip Y against the primary screen height (Cocoa's global bottom-left origin).
                if let Some(primary_height) = primary_screen_height() {
                    let macos_y = primary_height - pos.y as f64;
                    let origin = NSPoint::new(pos.x as f64, macos_y);
                    self.window.setFrameTopLeftPoint(origin);
                }
            }
        }

        // Always-on-top — except for a parent-owned popup, which is a child
        // window and stays with its parent instead of floating over everything.
        if self.common.current_window_state().flags.is_always_on_top && self.child_of == 0 {
            unsafe {
                self.window.setLevel(objc2_app_kit::NSFloatingWindowLevel);
            }
        }

        // Resizable (macOS default has Resizable in styleMask; apply if user wants non-resizable)
        if !self.common.current_window_state().flags.is_resizable {
            self.apply_resizable(false);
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
            self.set_exclude_from_capture(excluded);
        }

        // Seed both `previous_window_state` and `os_synced_state` so `take_os_sync_diff()` skips
        // redundant startup frame updates.
        self.seed_window_state_baseline("macos.apply_initial_window_state");
        self.common.mark_os_synced();
    }

    fn sync_window_state(&mut self) {
        // The native chrome follows the window's mode; sync even when window state fields are unchanged.
        self.sync_native_appearance();

        // Diff against the OS-sync baseline (`take_os_sync_diff` advances it) rather than
        // `previous_window_state` so unconsumed event geometry is not echoed to AppKit.
        let (previous, current) = match self.common.take_os_sync_diff() {
            Some(pair) => pair,
            None => return, // First frame: no prior state to diff
        };

        // Skip syncing remaining changes when a close is already confirmed (`drain_loop_work` closes it);
        // unconfirmed app closes still run their close protocol and sync other state changes.
        if !previous.flags.close_requested
            && current.flags.close_requested
            && !self.common.close_unconfirmed()
        {
            return;
        }

        // Title changed?
        if previous.title != current.title {
            let title = NSString::from_str(&current.title);
            self.window.setTitle(&title);
        }

        // Size changed?
        if previous.size.dimensions != current.size.dimensions {
            let size = NSSize::new(
                current.size.dimensions.width as f64,
                current.size.dimensions.height as f64,
            );
            unsafe {
                self.window.setContentSize(size);
            }
        }

        // Min dimensions changed?
        if previous.size.min_dimensions != current.size.min_dimensions {
            use azul_core::geom::OptionLogicalSize;
            let min_size = match current.size.min_dimensions {
                OptionLogicalSize::Some(dims) => NSSize::new(dims.width as f64, dims.height as f64),
                OptionLogicalSize::None => NSSize::new(0.0, 0.0),
            };
            unsafe {
                self.window.setContentMinSize(min_size);
            }
        }

        // Max dimensions changed?
        if previous.size.max_dimensions != current.size.max_dimensions {
            use azul_core::geom::OptionLogicalSize;
            let max_size = match current.size.max_dimensions {
                OptionLogicalSize::Some(dims) => NSSize::new(dims.width as f64, dims.height as f64),
                OptionLogicalSize::None => NSSize::new(f64::MAX, f64::MAX),
            };
            unsafe {
                self.window.setContentMaxSize(max_size);
            }
        }

        // Position changed?
        if previous.position != current.position {
            match current.position {
                WindowPosition::Initialized(pos) => {
                    // Convert top-left screen coordinates to bottom-left global coordinates using the primary screen height.
                    unsafe {
                        if let Some(primary_height) = primary_screen_height() {
                            let macos_y = primary_height - pos.y as f64;
                            let origin = NSPoint::new(pos.x as f64, macos_y);
                            self.window.setFrameTopLeftPoint(origin);
                        }
                    }
                }
                // Re-position borderless child popup relative to the parent's live content origin.
                WindowPosition::RelativeToParentWindow(offset) => {
                    if let (Some((cx, cy)), Some(primary_height)) = (
                        resolve_macos_parent_content_origin(self.child_of),
                        primary_screen_height(),
                    ) {
                        let top_left_y = cy + f64::from(offset.y);
                        let origin =
                            NSPoint::new(cx + f64::from(offset.x), primary_height - top_left_y);
                        unsafe { self.window.setFrameTopLeftPoint(origin) };
                    }
                }
                // Uninitialized lets the OS decide.
                WindowPosition::Uninitialized => {}
            }
        }

        // The app moved the traffic lights (`MacWindowOptions`, through
        // `modify_window_state`).
        if previous.platform_specific_options.mac_options.traffic_light_position
            != current.platform_specific_options.mac_options.traffic_light_position
        {
            self.apply_traffic_light_position();
            self.sync_titlebar_report();
        }

        // Window flags changed?
        if previous.flags != current.flags {
            // Check decorations
            if previous.flags.decorations != current.flags.decorations {
                self.apply_decorations(current.flags.decorations);
                // Another titlebar: AppKit lays its buttons out anew.
                self.apply_traffic_light_position();
                self.sync_titlebar_report();
            }

            // Check resizable
            if previous.flags.is_resizable != current.flags.is_resizable {
                self.apply_resizable(current.flags.is_resizable);
            }

            // Check background material
            if previous.flags.background_material != current.flags.background_material {
                self.apply_background_material(current.flags.background_material);
            }

            // Window frame state changed? (Minimize/Maximize/Normal/Fullscreen)
            if previous.flags.frame != current.flags.frame {
                use azul_core::window::WindowFrame;
                unsafe {
                    match current.flags.frame {
                        WindowFrame::Minimized => {
                            self.window.miniaturize(None);
                        }
                        // it goes back to the frame it had before the full screen
                        WindowFrame::Maximized if previous.flags.frame == WindowFrame::Fullscreen => {
                            self.window.toggleFullScreen(None);
                        }
                        WindowFrame::Maximized => self.zoom_with(Zoom::fill),
                        WindowFrame::Normal => {
                            // Restore from whatever state we were in.
                            if previous.flags.frame == WindowFrame::Minimized {
                                self.window.deminiaturize(None);
                            } else if previous.flags.frame == WindowFrame::Maximized {
                                self.zoom_with(|zoom, now, usable| if now.fills(&usable) { zoom.go_back(usable) } else { now });
                            } else if previous.flags.frame == WindowFrame::Fullscreen {
                                self.window.toggleFullScreen(None);
                            }
                        }
                        WindowFrame::Fullscreen => {
                            self.window.toggleFullScreen(None);
                        }
                    }
                }
            }

            // Focus changed?
            if !previous.flags.has_focus && current.flags.has_focus {
                self.window.makeKeyAndOrderFront(None);
            }

            // Always-on-top changed?
            if previous.flags.is_always_on_top != current.flags.is_always_on_top {
                unsafe {
                    if current.flags.is_always_on_top {
                        self.window.setLevel(objc2_app_kit::NSFloatingWindowLevel);
                    } else {
                        self.window.setLevel(objc2_app_kit::NSNormalWindowLevel);
                    }
                }
            }
        }

        // Visibility changed?
        if previous.flags.is_visible != current.flags.is_visible {
            if current.flags.is_visible {
                self.window.makeKeyAndOrderFront(None);
            } else {
                self.window.orderOut(None);
            }
        }

        // is_top_level flag changed?
        if previous.flags.is_top_level != current.flags.is_top_level {
            if let Err(e) = self.set_is_top_level(current.flags.is_top_level) {
                log_error!(
                    LogCategory::Platform,
                    "[macOS] Failed to set is_top_level: {}",
                    e
                );
            }
        }

        // prevent_system_sleep flag changed?
        if previous.flags.prevent_system_sleep != current.flags.prevent_system_sleep {
            if let Err(e) = self.set_prevent_system_sleep(current.flags.prevent_system_sleep) {
                log_error!(
                    LogCategory::Platform,
                    "[macOS] Failed to set prevent_system_sleep: {}",
                    e
                );
            }
        }

        // exclude_from_capture flag changed?
        if let Some(excluded) = crate::desktop::shell2::common::capture_exclusion::exclusion_to_apply(
            Some(&previous.flags),
            &current.flags,
        ) {
            self.set_exclude_from_capture(excluded);
        }

        // Mouse cursor synchronization - compute from current hit test
        use azul_layout::managers::hover::InputPointId;
        if let Some(layout_window) = self.common.layout_window.as_ref() {
            if let Some(hit_test) = layout_window
                .hover_manager
                .get_current(&InputPointId::Mouse)
            {
                let cursor_test = layout_window.compute_cursor_type_hit_test(hit_test);
                let cursor_name = self.map_cursor_type_to_macos(cursor_test.cursor_icon);
                self.set_cursor(cursor_name);
            }
        }
    }

    /// Map MouseCursorType to macOS cursor name
    fn map_cursor_type_to_macos(&self, cursor_type: MouseCursorType) -> &'static str {
        match cursor_type {
            MouseCursorType::Default | MouseCursorType::Arrow => "arrow",
            MouseCursorType::Crosshair => "crosshair",
            MouseCursorType::Hand => "pointing_hand",
            MouseCursorType::Move => "open_hand",
            MouseCursorType::Text => "ibeam",
            MouseCursorType::Wait | MouseCursorType::Progress => "arrow",
            MouseCursorType::Help => "arrow",
            MouseCursorType::NotAllowed | MouseCursorType::NoDrop => "operation_not_allowed",
            MouseCursorType::ContextMenu => "arrow",
            MouseCursorType::Cell => "crosshair",
            MouseCursorType::VerticalText => "ibeam",
            MouseCursorType::Alias => "drag_link",
            MouseCursorType::Copy => "drag_copy",
            MouseCursorType::Grab => "open_hand",
            MouseCursorType::Grabbing => "closed_hand",
            MouseCursorType::AllScroll => "open_hand",
            MouseCursorType::ZoomIn | MouseCursorType::ZoomOut => "arrow",
            MouseCursorType::EResize
            | MouseCursorType::WResize
            | MouseCursorType::EwResize
            | MouseCursorType::ColResize => "resize_left_right",
            MouseCursorType::NResize
            | MouseCursorType::SResize
            | MouseCursorType::NsResize
            | MouseCursorType::RowResize => "resize_up_down",
            MouseCursorType::NeResize
            | MouseCursorType::NwResize
            | MouseCursorType::SeResize
            | MouseCursorType::SwResize
            | MouseCursorType::NeswResize
            | MouseCursorType::NwseResize => "arrow",
        }
    }

    /// Snapshots current window state as `previous` and applies `new_state`.
    pub fn update_window_state(&mut self, new_state: FullWindowState) {
        // Save current state as previous for next frame's diff
        self.snapshot_window_state_baseline("macos.update_window_state");

        // Update current state with the new full state
        self.common
            .update_window_state(event::WindowStateSource::App, |ws| {
                *ws = new_state.clone();
            });

        // Synchronize with OS
        self.sync_window_state();
    }

    /// Process close event: save state, set flag, run callbacks, handle result.
    /// Returns true if the close was confirmed (callback did not clear the flag).
    fn process_close_event(&mut self) -> bool {
        // Against the DOM the app's state describes now (a rebuild its last
        // callback asked for is built first).
        let outcome = self.run_close_protocol("macos.process_close_event");

        match outcome.result {
            azul_core::events::ProcessEventResult::ShouldRegenerateDomCurrentWindow => {
                if let Err(e) = self.regenerate_layout() {
                    log_warn!(
                        LogCategory::Layout,
                        "[process_close_event] Layout regeneration failed: {}",
                        e
                    );
                }
            }
            azul_core::events::ProcessEventResult::ShouldIncrementalRelayout => {
                let mut debug_messages = None;
                if let Err(e) = self.incremental_relayout_dispatching(
                    event::IncrementalRelayout::Restyle,
                    &mut debug_messages,
                ) {
                    log_warn!(
                        LogCategory::Layout,
                        "[process_close_event] Incremental relayout failed: {}",
                        e
                    );
                }
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            }
            azul_core::events::ProcessEventResult::ShouldReRenderCurrentWindow => {
                self.request_redraw();
            }
            _ => {}
        }

        outcome.confirmed
    }

    /// Takes any pending context menu; callers must end `&mut MacOSWindow` borrows before presenting.
    pub(crate) fn take_pending_context_menu(&mut self) -> Option<PendingContextMenu> {
        self.pending_context_menu.take()
    }

    /// Runs incremental relayout on the existing `StyledDom` (`EventProcessResult::RegenerateLayoutIncremental`),
    /// arms `request_relayout_only()` so `build_atomic_txn` skips full regeneration, and requests a redraw.
    pub(crate) fn apply_incremental_relayout_result(&mut self) {
        let mut debug_messages = None;
        if let Err(e) = self.incremental_relayout_dispatching(
            event::IncrementalRelayout::Restyle,
            &mut debug_messages,
        ) {
            log_warn!(LogCategory::Layout, "Incremental relayout failed: {}", e);
        }
        self.common.request_relayout_only();
        self.request_redraw();
    }

    /// Handles `windowShouldClose:` synchronously, returning `Ok(true)` if close is allowed.
    fn handle_window_should_close(&mut self) -> Result<bool, String> {
        log_debug!(LogCategory::Window, "[handle_window_should_close] START");

        let should_close = self.process_close_event();

        if should_close {
            log_debug!(
                LogCategory::Window,
                "[handle_window_should_close] Close confirmed"
            );
            self.is_open = false;
        } else {
            log_debug!(
                LogCategory::Window,
                "[handle_window_should_close] Close prevented by callback"
            );
        }

        Ok(should_close)
    }

    /// Starts the thread-polling tick timer by delegating to `PlatformWindow::start_thread_poll_timer`.
    pub fn start_thread_tick_timer(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        PlatformWindow::start_thread_poll_timer(self);
    }

    /// Stop the thread polling timer
    pub fn stop_thread_tick_timer(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        PlatformWindow::stop_thread_poll_timer(self);
    }

    /// Detach a child popup from the parent it was added to, if that parent
    /// is still around. AppKit keeps child windows ordered with the parent;
    /// a closed child must leave that list first.
    fn detach_from_parent(&mut self) {
        if self.child_of == 0 {
            return;
        }
        let parent_key = core::mem::replace(&mut self.child_of, 0);
        if let Some(parent) =
            unsafe { registry::get_window(parent_key as usize as *mut objc2::runtime::AnyObject) }
        {
            unsafe {
                (*parent).window.removeChildWindow(&self.window);
            }
        }
    }

    /// Stops the display link and marks `DisplayLinkTarget` dead before closing or releasing the window.
    fn retire_display_link(&mut self) {
        if let Some(target) = self.display_link_target.take() {
            // SAFETY: the target is leaked and therefore always valid.
            let target = unsafe { &*target };
            let guard = target.lock.lock();
            target
                .alive
                .store(false, std::sync::atomic::Ordering::Release);
            drop(guard);
        }
        if let Some(link) = self.display_link.take() {
            if link.is_running() {
                let _ = link.stop();
            }
            drop(link); // CVDisplayLinkRelease
        }
    }

    /// Releases native resources, closes the `NSWindow`, and parks the window for deferred drop
    /// in `drain_closed_windows` (safe to call from `drain_loop_work`).
    fn close_window(&mut self) {
        if self.released {
            return;
        }
        self.release_native();
        self.detach_from_parent();
        self.unregister_and_park();
        // The delegate let go above, so the windowWillClose: this sends finds
        // no window to close a second time.
        unsafe {
            self.window.close();
        }
        self.is_open = false;
    }

    /// Performs teardown when AppKit closes the window (`windowWillClose:`) without calling `close()` again.
    fn closed_by_appkit(&mut self) {
        self.release_native();
        self.detach_from_parent();
        self.unregister_and_park();
        self.is_open = false;
    }

    /// Leave the registry, and park the box for `drain_closed_windows`, once.
    fn unregister_and_park(&mut self) {
        if let Some(freed) = registry::unregister_window(self.get_ns_window_ptr()) {
            queue_window_free(freed);
        }
    }

    /// Clears native back-pointers and releases GPU resources while the `NSWindow` and GL context
    /// remain valid so late AppKit callbacks become safe no-ops. Idempotent across all close/drop paths.
    fn release_native(&mut self) {
        use crate::desktop::shell2::common::event::PlatformWindow;
        if self.released {
            return;
        }
        self.released = true;
        // The display link first: its callback retains the window on another
        // thread.
        self.retire_display_link();
        for (_, timer) in self.timers.drain() {
            unsafe {
                timer.invalidate();
            }
        }
        if let Some(timer) = self.thread_timer_running.take() {
            unsafe {
                timer.invalidate();
            }
        }
        self.window_delegate.forget_window();
        unsafe {
            self.window.setDelegate(None);
        }
        if let Some(view) = self.gl_view.as_ref() {
            view.forget_window();
        }
        if let Some(view) = self.cpu_view.as_ref() {
            view.forget_window();
        }
        // The popups this window opened close with it: a popup's own popup has
        // no other parent to close it.
        PlatformWindow::close_transient_windows(self);
        self.release_gpu_resources();
    }

    /// Deinitializes WebRender and frees this document's GL textures inside this window's own GL context
    /// so texture IDs from another window's context are not deleted.
    fn release_gpu_resources(&mut self) {
        let document = self.common.document_id;
        self.with_own_gl_context(|window| {
            window.common.deinit_renderer();
            if let Some(document) = document {
                crate::desktop::gl_texture_integration::remove_document_textures(&document);
            }
        });
    }

    /// Run `f` with this window's GL context current, and give the thread back
    /// the context that was current before (none, if that was this one). The
    /// CPU backend has no context: `f` just runs.
    fn with_own_gl_context(&mut self, f: impl FnOnce(&mut Self)) {
        let Some(own) = self.gl_context.clone() else {
            f(self);
            return;
        };
        unsafe {
            let current: *mut NSOpenGLContext =
                msg_send![objc2::class!(NSOpenGLContext), currentContext];
            let previous = Retained::retain(current);
            own.makeCurrentContext();
            f(self);
            match previous {
                Some(previous)
                    if !core::ptr::eq(Retained::as_ptr(&previous), Retained::as_ptr(&own)) =>
                {
                    previous.makeCurrentContext();
                }
                _ => {
                    let _: () = msg_send![objc2::class!(NSOpenGLContext), clearCurrentContext];
                }
            }
        }
    }

    /// Check if the window is still open
    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Returns the raw `NSWindow` pointer used to key this window in the registry.
    pub fn get_ns_window_ptr(&self) -> *mut objc2::runtime::AnyObject {
        Retained::as_ptr(&self.window) as *mut objc2::runtime::AnyObject
    }

    /// Repositions close/minimize/zoom buttons per `traffic_light_position` ([`traffic_light_frames`]);
    /// re-applied after resize, fullscreen exit, and key changes (no-op in fullscreen or without buttons).
    fn apply_traffic_light_position(&self) {
        use azul_core::geom::OptionLogicalPosition;

        let state = self.common.current_window_state();
        let OptionLogicalPosition::Some(position) =
            state.platform_specific_options.mac_options.traffic_light_position
        else {
            return;
        };
        if state.flags.frame == WindowFrame::Fullscreen {
            return;
        }
        unsafe {
            // NSWindowCloseButton = 0, NSWindowMiniaturizeButton = 1,
            // NSWindowZoomButton = 2 (an NSUInteger enum).
            let close: Option<Retained<NSView>> =
                msg_send_id![&*self.window, standardWindowButton: 0usize];
            let minimize: Option<Retained<NSView>> =
                msg_send_id![&*self.window, standardWindowButton: 1usize];
            let zoom: Option<Retained<NSView>> =
                msg_send_id![&*self.window, standardWindowButton: 2usize];
            let (Some(close), Some(minimize), Some(zoom)) = (close, minimize, zoom) else {
                return;
            };
            // The titlebar container is the close button's grandparent (the
            // lookup Electron makes); a view tree AppKit changed in some
            // release finds none and leaves the buttons alone.
            let Some(container) = close.superview().and_then(|bar| bar.superview()) else {
                return;
            };
            let close_frame = close.frame();
            let pitch = minimize.frame().origin.x - close_frame.origin.x;
            let ((cx, cy, cw, ch), origins) = traffic_light_frames(
                self.window.frame().size.height,
                container.frame().size.width,
                (f64::from(position.x), f64::from(position.y)),
                (close_frame.size.width, close_frame.size.height),
                pitch,
            );
            container.setFrame(NSRect::new(NSPoint::new(cx, cy), NSSize::new(cw, ch)));
            for (button, (x, y)) in [&close, &minimize, &zoom].into_iter().zip(origins) {
                button.setFrameOrigin(NSPoint::new(x, y));
            }
        }
    }

    /// Measures the titlebar band and visible standard button frames from AppKit ([`titlebar_report`]; main-thread-only).
    fn measure_titlebar(&self) -> azul_css::system::TitlebarReport {
        let Some(cv) = self.window.contentView() else {
            return azul_css::system::TitlebarReport::Unmeasured;
        };
        let size = cv.frame().size;
        let band = (size.height - self.window.contentLayoutRect().size.height).max(0.0);
        let mut buttons = Vec::with_capacity(3);
        unsafe {
            // NSWindowCloseButton = 0, NSWindowMiniaturizeButton = 1,
            // NSWindowZoomButton = 2 (an NSUInteger enum).
            for kind in 0usize..3 {
                let button: Option<Retained<NSView>> =
                    msg_send_id![&*self.window, standardWindowButton: kind];
                let Some(button) = button else {
                    continue;
                };
                let hidden: bool = msg_send![&*button, isHidden];
                if hidden {
                    continue;
                }
                let bounds: NSRect = msg_send![&*button, bounds];
                let frame: NSRect = msg_send![&*button, convertRect: bounds, toView: &*cv];
                buttons.push((frame.origin.x, frame.origin.y, frame.size.width, frame.size.height));
            }
        }
        titlebar_report(band, (size.width, size.height), &buttons)
    }

    /// Re-measures the titlebar report after AppKit layout changes and triggers relayout if `env(titlebar-area-*)` changed.
    fn sync_titlebar_report(&mut self) {
        let report = self.measure_titlebar();
        let Some(layout_window) = self.common.layout_window.as_mut() else {
            return;
        };
        if layout_window.frame_titlebar == report {
            return;
        }
        layout_window.frame_titlebar = report;
        self.common
            .request_regeneration(azul_core::callbacks::RelayoutReason::Other);
        self.request_redraw();
    }

    /// Apply window decorations changes
    fn apply_decorations(&mut self, decorations: WindowDecorations) {
        let mut style_mask = self.window.styleMask();

        match decorations {
            WindowDecorations::Normal => {
                // Full decorations with title and controls
                style_mask.insert(NSWindowStyleMask::Titled);
                style_mask.insert(NSWindowStyleMask::Closable);
                style_mask.insert(NSWindowStyleMask::Miniaturizable);
                style_mask.insert(NSWindowStyleMask::Resizable);
                unsafe {
                    self.window.setTitlebarAppearsTransparent(false);
                    self.window
                        .setTitleVisibility(NSWindowTitleVisibility::Visible);
                }
            }
            WindowDecorations::NoTitle | WindowDecorations::NoTitleAutoInject => {
                // Extended frame: controls visible but no title
                style_mask.insert(NSWindowStyleMask::Titled);
                style_mask.insert(NSWindowStyleMask::Closable);
                style_mask.insert(NSWindowStyleMask::Miniaturizable);
                style_mask.insert(NSWindowStyleMask::Resizable);
                style_mask.insert(NSWindowStyleMask::FullSizeContentView);
                unsafe {
                    self.window.setTitlebarAppearsTransparent(true);
                    self.window
                        .setTitleVisibility(NSWindowTitleVisibility::Hidden);
                }
            }
            WindowDecorations::NoControls => {
                // Title bar but no controls
                style_mask.insert(NSWindowStyleMask::Titled);
                style_mask.remove(NSWindowStyleMask::Closable);
                style_mask.remove(NSWindowStyleMask::Miniaturizable);
                unsafe {
                    self.window.setTitlebarAppearsTransparent(false);
                    self.window
                        .setTitleVisibility(NSWindowTitleVisibility::Visible);
                }
            }
            WindowDecorations::None => {
                // Borderless window
                style_mask.remove(NSWindowStyleMask::Titled);
                style_mask.remove(NSWindowStyleMask::Closable);
                style_mask.remove(NSWindowStyleMask::Miniaturizable);
                style_mask.remove(NSWindowStyleMask::Resizable);
            }
        }

        self.window.setStyleMask(style_mask);
    }

    /// Apply window visibility
    fn apply_visibility(&mut self, visible: bool) {
        if visible {
            unsafe {
                self.window.makeKeyAndOrderFront(None);
            }
        } else {
            unsafe {
                self.window.orderOut(None);
            }
        }
    }

    /// Apply window resizable state
    fn apply_resizable(&mut self, resizable: bool) {
        let mut style_mask = self.window.styleMask();
        if resizable {
            style_mask.insert(NSWindowStyleMask::Resizable);
        } else {
            style_mask.remove(NSWindowStyleMask::Resizable);
        }
        self.window.setStyleMask(style_mask);
    }

    /// Check if NSVisualEffectView is available (macOS 10.10+).
    /// Returns false on older macOS versions where the class doesn't exist.
    fn has_visual_effect_view() -> bool {
        objc2::runtime::AnyClass::get(c"NSVisualEffectView").is_some()
    }

    /// Apply window background material (`Opaque` while the user has the transparency effects off)
    fn apply_background_material(&mut self, material: WindowBackgroundMaterial) {
        use objc2_app_kit::{
            NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
            NSVisualEffectView,
        };
        let material = self.common.effective_background_material(material);

        match material {
            WindowBackgroundMaterial::Opaque => {
                // Remove any effect view and restore normal window
                if let Some(content_view) = self.window.contentView() {
                    // Check if content view is an effect view
                    unsafe {
                        if Self::has_visual_effect_view() {
                            let content_ptr = Retained::as_ptr(&content_view);
                            let is_effect_view: bool =
                                msg_send![content_ptr, isKindOfClass: NSVisualEffectView::class()];

                            if is_effect_view {
                                // Get the original view (first subview)
                                let subviews = content_view.subviews();
                                if subviews.count() > 0 {
                                    let original_view = subviews.objectAtIndex(0);
                                    self.window.setContentView(Some(&original_view));
                                }
                            }
                        }

                        self.window.setOpaque(true);
                        // The window's own background, set again by the next
                        // frame (`sync_window_backdrop`), not the system's.
                        self.window.setBackgroundColor(None);
                        self.backdrop_rgb = None;
                        self.window.setTitlebarAppearsTransparent(false);
                    }
                }
                self.set_gl_surface_see_through(gl_surface_see_through(material));
            }
            WindowBackgroundMaterial::Transparent => {
                // Transparent window without blur: a modal dialog's dimmed
                // backdrop, a popup with real rounded corners.
                unsafe {
                    self.window.setOpaque(false);
                    self.window.setBackgroundColor(Some(&NSColor::clearColor()));
                }
                self.set_gl_surface_see_through(gl_surface_see_through(material));
            }
            WindowBackgroundMaterial::Sidebar
            | WindowBackgroundMaterial::Menu
            | WindowBackgroundMaterial::HUD
            | WindowBackgroundMaterial::Titlebar
            | WindowBackgroundMaterial::MicaAlt => {
                // NSVisualEffectView requires macOS 10.10+. On older versions,
                // the blur material is unavailable — leave the window opaque
                // (same behavior as Windows without dwmapi.dll).
                if !Self::has_visual_effect_view() {
                    return;
                }

                // Create or update NSVisualEffectView
                let content_view = match self.window.contentView() {
                    Some(view) => view,
                    None => return,
                };

                let ns_material = match material {
                    WindowBackgroundMaterial::Sidebar => NSVisualEffectMaterial::Sidebar,
                    WindowBackgroundMaterial::Menu => NSVisualEffectMaterial::Menu,
                    WindowBackgroundMaterial::HUD => NSVisualEffectMaterial::HUDWindow,
                    WindowBackgroundMaterial::Titlebar => NSVisualEffectMaterial::Titlebar,
                    WindowBackgroundMaterial::MicaAlt => NSVisualEffectMaterial::Titlebar, /* Closest match on macOS */
                    _ => unreachable!(),
                };

                unsafe {
                    let content_ptr = Retained::as_ptr(&content_view);
                    let is_effect_view: bool =
                        msg_send![content_ptr, isKindOfClass: NSVisualEffectView::class()];

                    if is_effect_view {
                        // Update existing effect view
                        let effect_view: *const NSVisualEffectView =
                            content_ptr as *const NSVisualEffectView;
                        (*effect_view).setMaterial(ns_material);
                    } else {
                        // Create new effect view
                        let frame = content_view.frame();
                        let effect_view: Option<Retained<NSVisualEffectView>> =
                            msg_send_id![NSVisualEffectView::alloc(self.mtm), initWithFrame: frame];

                        if let Some(effect_view) = effect_view {
                            effect_view.setMaterial(ns_material);
                            effect_view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
                            effect_view.setState(NSVisualEffectState::Active);

                            // Set autoresizing mask on effect view so IT resizes with window
                            use objc2_app_kit::NSAutoresizingMaskOptions;
                            effect_view.setAutoresizingMask(
                                NSAutoresizingMaskOptions::ViewWidthSizable
                                    | NSAutoresizingMaskOptions::ViewHeightSizable,
                            );

                            // Set autoresizing mask on original view so it resizes with effect view
                            content_view.setAutoresizingMask(
                                NSAutoresizingMaskOptions::ViewWidthSizable
                                    | NSAutoresizingMaskOptions::ViewHeightSizable,
                            );

                            // Set frame to match effect view
                            content_view.setFrame(frame);

                            // Add original view as subview
                            effect_view.addSubview(&content_view);

                            // Set effect view as content view
                            let effect_view_ptr = Retained::as_ptr(&effect_view) as *const NSView;
                            let effect_view_ref = &*effect_view_ptr;
                            self.window.setContentView(Some(effect_view_ref));
                        }
                    }

                    // Make the GL surface, or the CPU view's layer, non-opaque
                    // so the blur shows through.
                    if self.gl_view.is_some() {
                        self.set_gl_surface_see_through(gl_surface_see_through(material));
                    } else if let Some(ref cpu_view) = self.cpu_view {
                        unsafe {
                            let view_ptr = Retained::as_ptr(cpu_view) as *const NSView;
                            if let Some(layer) = (*view_ptr).layer() {
                                let _: () = msg_send![&*layer, setOpaque: false];
                            }
                        }
                    }

                    self.window.setOpaque(false);
                    self.window.setBackgroundColor(Some(&NSColor::clearColor()));
                    self.window.setTitlebarAppearsTransparent(true);
                }
            }
        }
    }

    /// Sets `NSOpenGLCPSurfaceOpacity` and view/layer opacity so transparent materials composite over desktop content.
    fn set_gl_surface_see_through(&self, see_through: bool) {
        const NS_OPENGL_CP_SURFACE_OPACITY: i64 = 236;
        let opacity: i32 = i32::from(!see_through);
        if let Some(ref gl_context) = self.gl_context {
            unsafe {
                let _: () = msg_send![
                    &**gl_context,
                    setValues: &opacity as *const i32
                    forParameter: NS_OPENGL_CP_SURFACE_OPACITY
                ];
            }
        }
        if let Some(ref gl_view) = self.gl_view {
            // AppKit sets a layer-backed view's layer from `isOpaque` again
            // when it updates the layer, so the view has to answer too.
            gl_view.set_transparent(see_through);
            unsafe {
                let view_ptr = Retained::as_ptr(gl_view) as *const NSView;
                if let Some(layer) = (*view_ptr).layer() {
                    let _: () = msg_send![&*layer, setOpaque: !see_through];
                }
            }
        }
    }

    /// Suspends or resumes `CVDisplayLink` pacing when the window is occluded or minimized.
    pub(super) fn set_display_link_paused(&mut self, paused: bool) {
        if paused {
            let _ = self.frame_pacer.suspend();
            self.stop_display_link();
        } else {
            self.frame_pacer.resume();
            self.request_frame_if_pending();
        }
    }

    /// This window's frame interval in seconds - the one source,
    /// `LayoutWindow::frame_interval_nanos` (the refresh rate of the monitor
    /// the window is on, capped by `RendererOptions::max_frame_rate`).
    fn frame_interval_secs(&self) -> f64 {
        self.common.frame_interval().as_secs_f64()
    }

    /// Stop the display link if it runs. The pacer already recorded the
    /// stop (or never ran it); the next frame request starts it again.
    fn stop_display_link(&mut self) {
        if let Some(ref link) = self.display_link {
            if link.is_running() {
                let _ = link.stop();
            }
        }
    }

    /// Is a frame owed? A redraw was requested, the display list is dirty,
    /// or a DOM regeneration is queued - the display-link tick renders
    /// exactly when this holds.
    fn frame_pending(&self) -> bool {
        self.redraw_requested
            || self.common.display_list_dirty
            || self.common.regeneration_pending()
    }

    /// Calls `request_frame()` if a frame is pending and the pacer is stopped, ensuring queued
    /// updates render before the run loop parks or inside nested tracking loops.
    pub fn request_frame_if_pending(&mut self) {
        if self.frame_pending() && !self.frame_pacer.is_running() {
            self.request_frame();
        }
    }

    /// Handle a menu action from a menu item click
    fn handle_menu_action(&mut self, tag: isize) {
        use azul_core::events::ProcessEventResult;

        use crate::desktop::shell2::common::event::PlatformWindow;

        log_trace!(
            LogCategory::Callbacks,
            "[MacOSWindow] Handling menu action for tag: {}",
            tag
        );

        // Look up callback from tag
        let callback = match self.menu_state.get_callback_for_tag(tag) {
            Some(cb) => cb.clone(),
            None => {
                log_warn!(
                    LogCategory::Callbacks,
                    "[MacOSWindow] No callback found for tag: {}",
                    tag
                );
                return;
            }
        };

        log_debug!(
            LogCategory::Callbacks,
            "[MacOSWindow] Menu item clicked (tag {})",
            tag
        );

        // Invoke native menu click through `PlatformWindow::invoke_menu_callback` and request redraw.
        match self.invoke_menu_callback(
            callback,
            event::MenuInvocation::Native {
                site: "macos.handle_menu_action",
            },
        ) {
            ProcessEventResult::DoNothing => {}
            _ => self.request_redraw(),
        }
    }

    /// Returns true when the window is minimized or the application is hidden.
    fn is_not_shown(&self) -> bool {
        if self.common.current_window_state().flags.frame == WindowFrame::Minimized {
            return true;
        }
        let app = NSApplication::sharedApplication(self.mtm);
        let hidden: bool = unsafe { msg_send![&*app, isHidden] };
        hidden
    }

    /// Deletes kept text-halo image templates from WebRender and marks the window `HaloRelease::Hidden`
    /// while hidden, waiting synchronously for completion.
    fn release_halo_images_of_a_hidden_window(&mut self) {
        if !matches!(self.backend, RenderBackend::OpenGL) {
            return;
        }
        let (Some(layout_window), Some(render_api)) =
            (self.common.layout_window.as_mut(), self.common.render_api.as_mut())
        else {
            return;
        };
        let mut txn = WrTransaction::new();
        if crate::desktop::wr_translate2::release_text_halo_images(layout_window, &mut txn) == 0 {
            return;
        }
        let doc_id = wr_translate_document_id(layout_window.document_id);
        render_api.send_transaction(doc_id, txn);
        render_api.flush_scene_builder();
    }

    /// Releases regenerable caches according to [`release_plan`] while preserving the displayed frame.
    pub(crate) fn release_regenerable_memory(&mut self, reason: MemoryRelease) {
        let plan = release_plan(reason, self.keep_caches());
        #[cfg(feature = "cpurender")]
        {
            if plan.compositor {
                // Release CPU compositor layers, kept group surfaces, and thread-local text halos.
                self.cpu_backend.release_caches();
                // Hide any `layer_present` layer whose backing surface was released.
                if self.cpu_present.layer {
                    if let Some(ref cpu_view) = self.cpu_view {
                        cpu_view.hide_present_layer();
                    }
                    if reason == MemoryRelease::NotShown {
                        self.redraw_requested = true;
                    } else {
                        self.request_redraw();
                    }
                }
            }
            if plan.glyph_generation {
                self.cpu_backend.glyph_cache.gc();
            }
        }
        if !self.keep_caches() {
            // Flush unreferenced GPU text halos; when `NotShown` and `halo_release_is_full()`,
            // also clear renderer keys and drop this window's retained halos.
            let full = reason == MemoryRelease::NotShown && self.halo_release_is_full();
            if full {
                self.release_halo_images_of_a_hidden_window();
                if let Some(layout_window) = self.common.layout_window.as_ref() {
                    layout_window.text_halo_store.text_halos_forget_use();
                }
            }
            if let Some(layout_window) = self.common.layout_window.as_ref() {
                // A GPU window whose pictures were not given back paints from them.
                if self.common.render_api.is_some()
                    && layout_window.gpu_state_manager.halo_release
                        == azul_layout::managers::gpu_state::HaloRelease::Kept
                {
                    let dpi =
                        layout_window.current_window_state.size.get_hidpi_factor().inner.get();
                    layout_window.text_halo_store.text_halos_in_use(
                        layout_window.layout_results.values().map(|result| &result.display_list),
                        dpi,
                    );
                }
                // The halos' glyphs and the shadows kept per list only make the next
                // halo cheaper: they go when nobody sees the window.
                let not_shown = reason == MemoryRelease::NotShown;
                let _ = layout_window.text_halo_store.release_text_halos(not_shown);
            }
        }
        if plan.staging_bitmap {
            if let Some(ref cpu_view) = self.cpu_view {
                cpu_view.release_staging_bitmap();
            }
        }
        if plan.webrender_caches {
            if let Some(api) = self.common.render_api.as_ref() {
                api.notify_memory_pressure();
            }
        }
        if plan.free_pages {
            azul_layout::probe::hint_purge_allocator();
        }
    }

    /// Forces a full CPU repaint on the next frame whenever `size.dpi` changes (since logical
    /// display lists stay identical while backing pixels rescale).
    pub(super) fn cpu_frame_scale_changed(&mut self) {
        #[cfg(feature = "cpurender")]
        {
            self.cpu_backend.force_full_repaint = true;
        }
    }

    /// Syncs window logical size from AppKit's content-view bounds before rendering.
    fn sync_window_size_from_content_view(&mut self) {
        let content_view = match unsafe { self.window.contentView() } {
            Some(view) => view,
            None => return,
        };

        let bounds = unsafe { content_view.bounds() };
        let new_logical_width = bounds.size.width as f32;
        let new_logical_height = bounds.size.height as f32;

        let old_dims = self.common.current_window_state().size.dimensions;

        // Keep window state aligned whenever `frame_size_px(state)` differs from `frame_size_px(view)`
        // (e.g. fractional points clamped by AppKit) to avoid per-frame CPU rescaling.
        let dpi = self.common.current_window_state().size.dpi as f32 / BASE_DPI;
        let frame_differs = azul_layout::window::present_geometry::frame_size_px(
            old_dims.width,
            old_dims.height,
            dpi,
        ) != azul_layout::window::present_geometry::frame_size_px(
            new_logical_width,
            new_logical_height,
            dpi,
        );

        // Only update if dimensions actually changed (with small tolerance for float comparison)
        if (old_dims.width - new_logical_width).abs() > 0.5
            || (old_dims.height - new_logical_height).abs() > 0.5
            || frame_differs
        {
            // Snapshot event baseline before mutating so resize events dispatch (`WindowStateSource::Os`
            // advances the OS-sync baseline separately).
            self.snapshot_window_state_baseline("macos.sync_window_size_from_content_view");

            // Update with `WindowStateSource::Os` so `sync_window_state()` does not echo `setFrame`.
            let new_dims = azul_core::geom::LogicalSize {
                width: new_logical_width,
                height: new_logical_height,
            };
            self.common
                .update_window_state(event::WindowStateSource::Os, |ws| {
                    ws.size.dimensions = new_dims
                });

            // Also update the DPI in case it changed (e.g., window moved to different display)
            let scale_factor = unsafe {
                self.window
                    .screen()
                    .map(|screen| screen.backingScaleFactor() as f32)
                    .unwrap_or(1.0)
            };
            // Os-source for the same reason as the dimension write above: the
            // scale is an OS fact, keep the OS-sync baseline in lockstep.
            let new_dpi = (scale_factor * BASE_DPI) as u32;
            if new_dpi != self.common.current_window_state().size.dpi {
                self.cpu_frame_scale_changed();
            }
            self.common
                .update_window_state(event::WindowStateSource::Os, |ws| ws.size.dpi = new_dpi);

            // Report `RelayoutReason::Resize` when dimensions or backing scale change.
            self.common
                .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);

            log_debug!(
                LogCategory::Window,
                "[sync_window_size_from_content_view] Size updated: {}x{} -> {}x{} (dpi={})",
                old_dims.width,
                old_dims.height,
                new_logical_width,
                new_logical_height,
                self.common.current_window_state().size.dpi
            );

            // Dispatch the size transition and consume the delta, exactly as
            // handle_resize does on the notification path.
            let result = self.process_window_events(0);
            self.apply_activation_pass_result(result);
        }
    }

    /// Sets the frame that `next` answers for the window's frame now and the usable part of its screen.
    fn zoom_with(&mut self, next: impl FnOnce(&mut Zoom, ScreenFrame, ScreenFrame) -> ScreenFrame) {
        let Some(usable) = usable_frame(&self.window, self.mtm) else {
            return;
        };
        let now = frame_of(self.window.frame());
        let frame = next(&mut self.zoom, now, usable);
        if frame != now {
            let window = self.window.clone();
            // AppKit answers with `windowDidResize:` while this runs
            window.setFrame_display_animate(ns_rect_of(frame), true, true);
        }
    }

    /// Updates window frame state by comparing window bounds against the screen's visible frame.
    fn check_maximized_state(&mut self) {
        // Skip check if in fullscreen mode
        if self.common.current_window_state().flags.frame == WindowFrame::Fullscreen {
            return;
        }

        // The visible frame of the screen excludes the menu bar and the Dock.
        let Some(screen) = self.window.screen() else {
            return;
        };
        let is_maximized = frame_of(self.window.frame()).fills(&frame_of(screen.visibleFrame()));

        let new_frame = if is_maximized {
            WindowFrame::Maximized
        } else {
            WindowFrame::Normal
        };

        if new_frame != self.common.current_window_state().flags.frame {
            log_debug!(
                LogCategory::Window,
                "[MacOSWindow] Window frame changed to: {:?}",
                new_frame
            );
            // Dispatch OS-initiated zoom state transitions through `set_window_frame_and_dispatch`.
            set_window_frame_and_dispatch(self, new_frame);
        }
    }

    /// Updates the macOS menu bar from `menu`, skipping rebuilds when the menu hash matches.
    pub fn set_application_menu(&mut self, menu: &azul_core::menu::Menu) {
        let rebuilt = self.menu_state.update_menubar_if_changed(menu, self.mtm);
        let Some(ns_menu) = self.menu_state.get_nsmenu() else {
            return;
        };
        let app = NSApplication::sharedApplication(self.mtm);
        // Verify both menu hash and `NSApp.mainMenu` pointer identity in case another window
        // or the launch stub replaced the active menu bar.
        let installed = app
            .mainMenu()
            .is_some_and(|current| core::ptr::eq(&*current, &**ns_menu));
        if rebuilt || !installed {
            log_debug!(
                LogCategory::Platform,
                "[MacOSWindow] Application menu installed (rebuilt: {rebuilt})"
            );
            app.setMainMenu(Some(ns_menu));
        }
    }

    /// Reads the root DOM node's `menu_bar` after layout and installs it via `set_application_menu`.
    pub fn apply_menu_bar_from_dom(&mut self) {
        let menu = {
            let layout_window = match self.common.layout_window.as_ref() {
                Some(lw) => lw,
                None => return,
            };
            let layout_result = match layout_window.layout_results.get(&DomId::ROOT_ID) {
                Some(lr) => lr,
                None => return,
            };
            let binding = layout_result.styled_dom.node_data.as_container();
            let root = match binding.get(azul_core::id::NodeId::ZERO) {
                Some(nd) => nd,
                None => return,
            };
            match root.get_menu_bar() {
                Some(m) => m.clone(),
                None => return,
            }
        };

        self.set_application_menu(&menu);
    }

    /// Returns the content area's top-left origin in global top-down points (primary screen origin).
    #[allow(clippy::cast_possible_truncation)] // screen points
    pub(crate) fn screen_mapping(&self) -> azul_layout::placement::WindowToScreen {
        let content = unsafe { self.window.contentRectForFrameRect(self.window.frame()) };
        let primary_h = primary_screen_height().unwrap_or(0.0);
        azul_layout::placement::WindowToScreen::new(
            azul_layout::placement::ScreenPoint::new(
                content.origin.x as f32,
                (primary_h - content.origin.y - content.size.height) as f32,
            ),
            1.0,
        )
    }

    /// Show `tip`, placed in this window's logical coordinates (top-left origin).
    /// The tooltip panel is created on first use.
    pub fn show_tooltip(&mut self, tip: &azul_layout::tooltip::TooltipView) -> Result<(), String> {
        // Lazily create tooltip if needed
        if self.tooltip.is_none() {
            self.tooltip = Some(tooltip::TooltipWindow::new(self.mtm)?);
        }
        let mapping = self.screen_mapping();
        if let Some(ref mut tooltip) = self.tooltip {
            tooltip.show(tip, mapping)?;
        }

        Ok(())
    }

    /// Resizes and repositions a `size_to_content` popup window to its measured layout size,
    /// flipping above its anchor or clamping to screen bounds as needed.
    fn fit_to_content(&mut self) {
        let Some(measured) = self
            .common
            .layout_window
            .as_ref()
            .and_then(azul_layout::window::LayoutWindow::size_of_the_page)
        else {
            return;
        };
        let ctx = self
            .common
            .current_window_state()
            .layout_callback
            .ctx
            .clone();
        let placed = crate::desktop::menu::place_measured_menu(&ctx, measured);
        let size = placed.map_or(measured, |p| p.size);
        let frame = placed.map(|p| p.frame);
        unsafe {
            self.window.setContentSize(NSSize::new(
                f64::from(size.width),
                f64::from(size.height),
            ));
            // AppKit takes the top-left in bottom-up coordinates of the primary screen.
            if let (Some(frame), Some(primary_height)) = (frame, primary_screen_height()) {
                self.window.setFrameTopLeftPoint(NSPoint::new(
                    f64::from(frame.origin.x),
                    primary_height - f64::from(frame.origin.y),
                ));
            }
        }
        self.common
            .update_window_state(event::WindowStateSource::Os, |ws| {
                ws.size.dimensions = size;
            });
    }

    /// Hides the active tooltip if one is shown.
    pub fn hide_tooltip(&mut self) -> Result<(), String> {
        if let Some(ref mut tooltip) = self.tooltip {
            tooltip.hide()?;
        }
        Ok(())
    }

    /// Set the window to be always on top (or not)
    ///
    /// Uses setLevel with NSFloatingWindowLevel or NSNormalWindowLevel.
    pub fn set_is_top_level(&mut self, is_top_level: bool) -> Result<(), String> {
        unsafe {
            if is_top_level {
                self.window.setLevel(objc2_app_kit::NSFloatingWindowLevel);
            } else {
                self.window.setLevel(objc2_app_kit::NSNormalWindowLevel);
            }
        }
        Ok(())
    }

    /// Sets `NSWindow.sharingType` to `NSWindowSharingNone` when `excluded` is true or `NSWindowSharingReadOnly` otherwise.
    pub fn set_exclude_from_capture(&mut self, excluded: bool) {
        self.window.setSharingType(objc2_app_kit::NSWindowSharingType(
            crate::desktop::shell2::common::capture_exclusion::macos_sharing_type(excluded),
        ));
    }

    /// Prevent the system from sleeping (or allow it to sleep)
    ///
    /// Uses IOPMAssertionCreateWithName to create a power assertion.
    pub fn set_prevent_system_sleep(&mut self, prevent: bool) -> Result<(), String> {
        unsafe {
            if prevent {
                // Already have an assertion?
                if self.pm_assertion_id.is_some() {
                    return Ok(());
                }

                // Create assertion
                let assertion_type = NSString::from_str(kIOPMAssertionTypeNoDisplaySleep);
                let assertion_name = NSString::from_str("Azul GUI - Video Playback");
                let mut assertion_id: IOPMAssertionID = 0;

                let result = IOPMAssertionCreateWithName(
                    assertion_type.as_ref(),
                    K_IOPMASSERTION_LEVEL_ON,
                    assertion_name.as_ref(),
                    &mut assertion_id,
                );

                if result == K_IORETURN_SUCCESS {
                    self.pm_assertion_id = Some(assertion_id);
                    log_debug!(
                        LogCategory::Platform,
                        "[macOS] System sleep prevented (assertion: {})",
                        assertion_id
                    );
                    Ok(())
                } else {
                    Err(format!("IOPMAssertionCreateWithName failed: {}", result))
                }
            } else {
                // Release assertion
                if let Some(assertion_id) = self.pm_assertion_id.take() {
                    let result = IOPMAssertionRelease(assertion_id);
                    if result == K_IORETURN_SUCCESS {
                        log_debug!(
                            LogCategory::Platform,
                            "[macOS] System sleep allowed (assertion: {})",
                            assertion_id
                        );
                        Ok(())
                    } else {
                        Err(format!("IOPMAssertionRelease failed: {}", result))
                    }
                } else {
                    Ok(()) // No assertion to release
                }
            }
        }
    }

    /// Enqueues `presentPendingMenu:` via `performSelector:withObject:afterDelay:` so presentation
    /// runs on a later turn after all `&mut MacOSWindow` borrows are released.
    fn schedule_pending_menu_presentation(&self) {
        use objc2::sel;

        let delay: f64 = 0.0;
        unsafe {
            if let Some(ref gl_view) = self.gl_view {
                let _: () = msg_send![
                    &**gl_view,
                    performSelector: sel!(presentPendingMenu:),
                    withObject: std::ptr::null::<NSObject>(),
                    afterDelay: delay
                ];
            } else if let Some(ref cpu_view) = self.cpu_view {
                let _: () = msg_send![
                    &**cpu_view,
                    performSelector: sel!(presentPendingMenu:),
                    withObject: std::ptr::null::<NSObject>(),
                    afterDelay: delay
                ];
            }
        }
    }

    /// Show a fallback window-based menu at the given position
    ///
    /// This uses the same unified menu system as regular menus but for callback-triggered menus.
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
            // Route picked menu items back to this window in `drain_loop_work`.
            self.common.menu_picks.clone(),
        );

        // Queue window creation request
        log_debug!(
            LogCategory::Platform,
            "[macOS] Queuing fallback menu window at screen ({}, {}) - will be created in event \
             loop",
            position.x,
            position.y
        );

        self.pending_window_creates.push(menu_options);
    }

    /// Handles non-responder `NSEvent` updates and requests a redraw if regeneration is pending.
    ///
    /// Mouse and key events are handled exclusively by the `NSView` responder chain via `sendEvent()`.
    pub fn process_event(&mut self, event: &NSEvent, macos_event: &MacOSEvent) {
        use azul_core::events::MouseButton;

        let event_type = event.r#type();

        // Raw-event trace: every NSEvent reaching the app, mirroring the X11
        // [x11 ev] / Win32 [win32 ev] traces — shows how raw system events map to
        // app actions per OS. Trace-level, no-op unless logging enabled.
        crate::plog_trace!(
            "[macos ev] raw {} (#{})",
            macos_event_name(event_type.0 as usize),
            event_type.0 as usize
        );

        match event_type {
            // Mouse events are handled by NSView's responder methods (mouseDown:, etc.)
            // They will be dispatched to our handlers via sendEvent() -> NSView -> handle_mouse_*
            // Do NOT process them here to avoid double-processing.
            NSEventType::LeftMouseDown
            | NSEventType::LeftMouseUp
            | NSEventType::RightMouseDown
            | NSEventType::RightMouseUp
            | NSEventType::OtherMouseDown
            | NSEventType::OtherMouseUp
            | NSEventType::MouseMoved
            | NSEventType::LeftMouseDragged
            | NSEventType::RightMouseDragged
            | NSEventType::MouseEntered
            | NSEventType::MouseExited
            | NSEventType::ScrollWheel => {
                // These events are processed by the NSView responder chain
                // via app.sendEvent() -> NSView.mouseDown:/mouseUp:/etc.
            }
            // Key events dispatch exclusively through the `NSView` responder chain (`keyDown:`/`keyUp:`/`flagsChanged:`)
            // so IME runs and multi-window runs do not duplicate input.
            NSEventType::KeyDown | NSEventType::KeyUp | NSEventType::FlagsChanged => {}
            _ => {
                // Other events not handled yet
            }
        }

        // After processing event, just request a redraw if needed
        // The atomic transaction will be built in drawRect
        if self.common.regeneration_pending() {
            log_trace!(
                LogCategory::EventLoop,
                "[handle_event] Frame needs regeneration, requesting redraw"
            );
            // Do not clear `regeneration_pending` here: `request_redraw()` schedules an async
            // `drawRect:` which performs the actual regeneration (clearing here drops burst edits).
            self.request_redraw();
        }

        // Process a11y actions from VoiceOver (sets a11y_dirty if needed)
        #[cfg(feature = "a11y")]
        self.process_accessibility_actions();

        // The tree update of this event, with every other one of the burst,
        // after this run-loop turn (`schedule_a11y_delivery`).
        #[cfg(feature = "a11y")]
        self.schedule_a11y_delivery();
    }

    /// Sets the system mouse cursor by name (`"arrow"`, `"ibeam"`, `"crosshair"`, `"pointing_hand"`,
    /// `"resize_left_right"`, `"resize_up_down"`, `"open_hand"`, `"closed_hand"`, `"disappearing_item"`).
    pub fn set_cursor(&self, cursor_type: &str) {
        use objc2_app_kit::NSCursor;

        unsafe {
            let cursor = match cursor_type {
                "arrow" => NSCursor::arrowCursor(),
                "ibeam" | "text" => NSCursor::IBeamCursor(),
                "crosshair" => NSCursor::crosshairCursor(),
                "pointing_hand" | "pointer" | "hand" => NSCursor::pointingHandCursor(),
                "resize_left_right" | "ew-resize" => NSCursor::resizeLeftRightCursor(),
                "resize_up_down" | "ns-resize" => NSCursor::resizeUpDownCursor(),
                "open_hand" | "grab" => NSCursor::openHandCursor(),
                "closed_hand" | "grabbing" => NSCursor::closedHandCursor(),
                "disappearing_item" | "no-drop" => NSCursor::disappearingItemCursor(),
                "drag_copy" | "copy" => NSCursor::dragCopyCursor(),
                "drag_link" | "alias" => NSCursor::dragLinkCursor(),
                "operation_not_allowed" | "not-allowed" => NSCursor::operationNotAllowedCursor(),
                _ => NSCursor::arrowCursor(), // Default fallback
            };
            // Skip `-[NSCursor set]` if `NSCursor::currentCursor` already matches unless `AZ_CURSOR_SET_ALWAYS=1`.
            if !self.cursor_is_set_on_every_call()
                && core::ptr::eq::<NSCursor>(&*NSCursor::currentCursor(), &*cursor)
            {
                return;
            }
            cursor.set();
        }
    }

    /// Hide the mouse cursor
    pub fn hide_cursor(&self) {
        use objc2_app_kit::NSCursor;
        unsafe {
            NSCursor::hide();
        }
    }

    /// Show the mouse cursor
    pub fn show_cursor(&self) {
        use objc2_app_kit::NSCursor;
        unsafe {
            NSCursor::unhide();
        }
    }

    /// Reset cursor to default arrow
    pub fn reset_cursor(&self) {
        self.set_cursor("arrow");
    }

    // Rendering integration (macOS drawing model)

    /// Sets `GLView`'s back-pointer to this `MacOSWindow` after construction so `drawRect:` can render.
    ///
    /// # Safety
    /// Creates a self-referential pointer; the window must stay pinned in memory and outlive the view.
    pub unsafe fn setup_gl_view_back_pointer(&mut self) {
        unsafe {
            // Get the window pointer first, before borrowing gl_view
            let window_ptr = self as *mut MacOSWindow as *mut std::ffi::c_void;

            if let Some(ref gl_view) = self.gl_view {
                gl_view.set_window_ptr(window_ptr);
                log_trace!(
                    LogCategory::Platform,
                    "[setup_gl_view_back_pointer] GLView back pointer set"
                );
            }
        }
    }

    /// Reveals an initially transparent window (`awaiting_first_frame`) once a frame renders its
    /// document or after [`BLANK_DRAWS_BEFORE_SHOWN`] draws.
    pub(super) fn reveal_after_first_frame(&mut self, shows_document: bool) {
        if shows_document {
            self.refresh_dialog_shadow();
        }
        if !self.awaiting_first_frame {
            return;
        }
        if shown_after_draw(shows_document, self.blank_first_draws) {
            self.awaiting_first_frame = false;
            self.window.setAlphaValue(1.0);
            self.mark_first_present(shows_document);
            self.exit_after_first_frame_if_asked();
        } else {
            // The frame WebRender is building asks for the draw that shows
            // it; the request keeps a window whose frame never comes on its
            // way to being shown anyway.
            self.blank_first_draws += 1;
            self.request_redraw();
        }
    }

    /// Lets the window server cast the shadow of a borderless dialog again when what it was cast for is
    /// gone: it follows the painted content, rounded corners and all, and is kept from the first size the
    /// window had.
    fn refresh_dialog_shadow(&mut self) {
        let size = self.window.frame().size;
        let now = DialogShadow::CastFor {
            width: size.width,
            height: size.height,
        };
        if self.dialog_shadow == DialogShadow::NoDialog || self.dialog_shadow == now {
            return;
        }
        self.dialog_shadow = now;
        self.window.setHasShadow(true);
        unsafe { self.window.invalidateShadow() };
    }

    /// Exits with code 0 after the first presented frame when `AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER` is set.
    fn exit_after_first_frame_if_asked(&self) {
        if self.common.app.settings().shell.exit_after_first_frame {
            log_info!(
                LogCategory::General,
                "[CI] AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER set - exiting"
            );
            std::process::exit(0);
        }
    }

    /// The first frame is on its way to the screen: the startup timeline (`AZ_STARTUP=1`) marks the first
    /// present and prints its table (the later marks print as lines of their own).
    fn mark_first_present(&self, shows_document: bool) {
        self.common.app.startup().mark_first_present(|| {
            format!("shows_document={shows_document} blank_draws_before={}", self.blank_first_draws)
        });
        self.common.app.gpu_did_not_end_the_app();
    }

    /// Whether the GPU renderer's current frame holds this window's
    /// document. A window without one (the CPU backend) answers `true`.
    pub(super) fn gpu_shows_document(&self) -> bool {
        match (self.common.renderer.as_ref(), self.common.layout_window.as_ref()) {
            (Some(renderer), Some(lw)) => {
                crate::desktop::wr_translate2::renderer_shows_document(renderer, lw.document_id)
            }
            _ => true,
        }
    }

    /// Sets the delegate's and `CPUView`'s back-pointers once `MacOSWindow` is at its final address.
    ///
    /// # Safety
    /// The window must not move in memory after this call and must outlive the delegate.
    pub unsafe fn finalize_delegate_pointer(&mut self) {
        // A10-26: also for an app whose delegate is not azul's (once per process).
        memory_pressure::install();
        unsafe {
            let window_ptr = self as *mut MacOSWindow as *mut std::ffi::c_void;
            let delegate_ptr = &*self.window_delegate as *const WindowDelegate;
            (*delegate_ptr).set_window_ptr(window_ptr);
            // Set `CPUView`'s back-pointer via `set_window_ptr` so it schedules the initial `tickTimers:` kick.
            if let Some(ref cpu_view) = self.cpu_view {
                cpu_view.set_window_ptr(window_ptr);
            }
            // Request an initial redraw so `awaiting_first_frame` reveals the window now that views have pointers.
            if self.awaiting_first_frame {
                let view: Option<&NSView> = match (&self.gl_view, &self.cpu_view) {
                    (Some(gl), _) => Some(&*(Retained::as_ptr(gl) as *const NSView)),
                    (None, Some(cpu)) => Some(&*(Retained::as_ptr(cpu) as *const NSView)),
                    (None, None) => None,
                };
                if let Some(view) = view {
                    view.setNeedsDisplay(true);
                }
            }
            log_trace!(
                LogCategory::Platform,
                "[finalize_delegate_pointer] WindowDelegate + CPUView back pointers set"
            );
        }
    }

    /// Renders and presents the current frame; called from `drawRect:` (or CPU vsync tick).
    pub fn render_and_present_in_draw_rect(&mut self) -> Result<(), WindowError> {
        use super::common::event::PlatformWindow;

        // The whole draw of a frame, one per drawRect: what AZ_PROFILE=cpu
        // reports as a frame's render cost next to its relayout.
        let _probe = azul_layout::probe::Probe::span("draw_rect_render_present");
        log_trace!(LogCategory::Rendering, "[render_and_present] START");
        // The startup timeline (`AZ_STARTUP=1`): where the first frame's render begins and ends (the layout, the
        // display list and the raster or the WebRender transaction), so the blit to the window is what is left.
        self.common.app.startup().mark_once("frame:first_render_begin");
        self.sync_window_backdrop();

        // The first frame after a resume shows what the app made of the resume.
        let _ = self.hear_session_changes();

        // Timers run exclusively in `tickTimers:` to avoid double invocation per frame.

        // Poll background threads and apply writeback callbacks (`invoke_thread_callbacks` applies changes).
        if let Some((thread_changes_result, thread_update)) = self.invoke_thread_callbacks() {
            use azul_core::callbacks::Update;
            // Only regenerate layout when DOM actually changed, not for mere re-renders
            match thread_update {
                Update::RefreshDom | Update::RefreshDomAllWindows => {
                    self.common
                        .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                }
                _ => {}
            }
            // Dispatch `ProcessEventResult` from thread writebacks (e.g. display-list or relayout updates).
            {
                use azul_core::events::ProcessEventResult;
                match thread_changes_result {
                    ProcessEventResult::ShouldRegenerateDomCurrentWindow
                    | ProcessEventResult::ShouldRegenerateDomAllWindows
                    | ProcessEventResult::ShouldIncrementalRelayout
                    | ProcessEventResult::UpdateHitTesterAndProcessAgain => {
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
            }
            self.sync_window_state();
        }

        // Step 0: Update window size from current content view bounds
        // This ensures we always have the latest size, even if resize notifications were missed
        self.sync_window_size_from_content_view();
        self.common.app.startup().mark_once("frame:first_render_prepared");

        // Step 1: Prepare OpenGL context (if using OpenGL backend)
        if self.backend == RenderBackend::OpenGL {
            let gl_context = self
                .gl_context
                .as_ref()
                .ok_or_else(|| WindowError::PlatformError("OpenGL context is missing".into()))?;

            let gl_fns = self
                .gl_functions
                .as_ref()
                .ok_or_else(|| WindowError::PlatformError("OpenGL functions are missing".into()))?;

            unsafe {
                log_trace!(LogCategory::Rendering, "[GL] makeCurrentContext()");
                // Make context current before any GL operations
                gl_context.makeCurrentContext();

                // Call `gl_context.update()` only when `surface_needs_update` is set to avoid per-frame stalls.
                if self.surface_needs_update {
                    log_trace!(LogCategory::Rendering, "[GL] context.update()");
                    gl_context.update(self.mtm);
                    self.surface_needs_update = false;
                }

                // Set GL viewport to current physical dimensions.
                let physical_size = self.common.current_window_state().size.get_physical_size();
                log_trace!(
                    LogCategory::Rendering,
                    "[GL] glViewport(0, 0, {}, {})",
                    physical_size.width,
                    physical_size.height
                );
                gl_fns.functions.viewport(
                    0,
                    0,
                    physical_size.width as i32,
                    physical_size.height as i32,
                );
            }
        }

        // Build and submit a single atomic WebRender transaction for this frame.
        log_trace!(
            LogCategory::Rendering,
            "[WebRender] Creating atomic transaction"
        );

        let mut txn = WrTransaction::new();

        // Build everything into this transaction (resources, display lists, etc.)

        log_trace!(LogCategory::Rendering, "[build_atomic_txn] START");

        // Timer callbacks run in `tickTimers:`, not here.

        // Run initial layout only if `layout_results` is still empty.
        if crate::desktop::shell2::common::first_frame::first_frame_owes_layout(
            self.common.display_list_initialized,
            self.common
                .layout_window
                .as_ref()
                .is_some_and(|lw| !lw.layout_results.is_empty()),
        ) {
            self.common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
        }

        // Coalesce pending resize events into an incremental relayout unless superseded by a full regeneration.
        if self.common.take_resize_relayout() && !self.common.regeneration_pending() {
            let mut resize_relayout_failed = false;
            let mut debug_messages = None;
            if let Err(e) = self.incremental_relayout_dispatching(
                event::IncrementalRelayout::Resize,
                &mut debug_messages,
            ) {
                log_error!(
                    LogCategory::Layout,
                    "[macOS] resize fast-path relayout failed: {e} — falling back to a full \
                     regeneration"
                );
                resize_relayout_failed = true;
            }
            if resize_relayout_failed {
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::Resize);
            } else {
                self.common.request_relayout_only();
            }
        }

        let regen_epoch_seen = self.common.regen_epoch();
        let display_list_needs_rebuild = if self.common.take_relayout_only() {
            // Relayout-only fast path: skip `regenerate_layout()` and rebuild the display list from
            // the already-updated layout, retiring only the regeneration epoch observed here.
            log_trace!(
                LogCategory::Layout,
                "[build_atomic_txn] Relayout-only: skipping regenerate_layout()"
            );
            // Retire ONLY the request this frame observed: a lifecycle callback
            // running inside the render above can raise a new one, and a bare
            // `= false` here would erase it.
            self.common
                .clear_regeneration_unless_reraised(regen_epoch_seen);
            self.common.display_list_dirty = false;
            true
        } else if self.common.regeneration_pending() {
            log_trace!(
                LogCategory::Layout,
                "[build_atomic_txn] Regenerating layout"
            );
            let result = match self.regenerate_layout() {
                Ok(r) => r,
                Err(e) => {
                    log_error!(
                        LogCategory::Layout,
                        "[build_atomic_txn] Layout failed: {}",
                        e
                    );
                    return Err(WindowError::PlatformError(format!("Layout failed: {}", e)));
                }
            };
            // Retire ONLY the request this frame observed: a lifecycle callback
            // running inside the render above can raise a new one, and a bare
            // `= false` here would erase it.
            self.common
                .clear_regeneration_unless_reraised(regen_epoch_seen);
            // Layout was regenerated — rebuild display list unless layout result is identical
            let mut needs_rebuild = result
                != crate::desktop::shell2::common::layout::LayoutRegenerateResult::LayoutUnchanged;
            // If layout is unchanged but display_list_dirty is set (e.g. cursor blink
            // toggled the display list without changing the DOM structure), we still
            // need to rebuild the display list so the visual change reaches WebRender.
            if !needs_rebuild && self.common.display_list_dirty {
                if let Some(ref mut lw) = self.common.layout_window {
                    let dom_id = DomId { inner: 0 };
                    lw.regenerate_display_list_for_dom(dom_id);
                }
                needs_rebuild = true;
            }
            self.common.display_list_dirty = false;
            needs_rebuild
        } else if self.common.display_list_dirty {
            log_trace!(
                LogCategory::Rendering,
                "[RENDER] display_list_dirty=true, regenerating display list. preedit letters={:?}",
                self.common
                    .layout_window
                    .as_ref()
                    .and_then(|lw| lw.text_edit_manager.preedit_text().map(|preedit| preedit.chars().count()))
            );
            // Regenerate the display list from the layout tree so it picks up
            // preedit text, cursor changes, selection changes, etc.
            if let Some(ref mut lw) = self.common.layout_window {
                let dom_id = DomId { inner: 0 };
                lw.regenerate_display_list_for_dom(dom_id);
            }
            self.common.display_list_dirty = false;
            true
        } else {
            // No layout regeneration needed (e.g. scroll-only update) —
            // use lightweight transaction (scroll offsets + GPU values only)
            false
        };

        // Force a full display-list build on the first frame since WebRender has not received one yet.
        let display_list_needs_rebuild = if !self.common.display_list_initialized {
            true
        } else {
            display_list_needs_rebuild
        };

        // Schedule deferred end-of-turn accessibility delivery after layout updates.
        #[cfg(feature = "a11y")]
        self.schedule_a11y_delivery();

        // Capture state flags before mutably borrowing `self.common.layout_window` below.
        let regen_pending_at_entry = self.common.regeneration_pending();
        // (A5-20, read here for the same reason.)
        let window_is_not_shown = self.is_not_shown();
        let display_list_initialized_at_entry = self.common.display_list_initialized;

        // Get layout_window
        let window_state = self.common.current_window_state().clone();
        let layout_window = self
            .common
            .layout_window
            .as_mut()
            .ok_or_else(|| WindowError::PlatformError("No layout window".into()))?;

        // Sync `current_window_state` to `layout_window` so WebRender receives updated sizes.
        layout_window.current_window_state = window_state;

        // Advance easing-based scroll animations: one frame, on the engine's clock. The scrollbar geometry
        // is built again for the new offsets, so that the press router (`LayoutWindow::route_press`)
        // finds the thumb where it is painted.
        let scroll_needs_repaint = layout_window
            .scroll_manager
            .advance_easings(azul_core::task::Instant::now);
        if scroll_needs_repaint {
            log_trace!(
                LogCategory::Rendering,
                "[build_atomic_txn] Scroll animation active, repaint needed"
            );
        }

        // Skip WebRender work when idle; `redraw_was_requested` ensures physics-timer scroll
        // updates still render even when `scroll_manager.tick()` returns false.
        let redraw_was_requested = std::mem::take(&mut self.redraw_requested);
        // Re-materialize text halos if the window was previously `HaloRelease::Hidden` and is now visible.
        if !window_is_not_shown {
            let _ = layout_window.gpu_state_manager.halos_return();
        }
        let halos_return_in_this_pass = layout_window.gpu_state_manager.halo_release
            == azul_layout::managers::gpu_state::HaloRelease::Returning;
        // The frames the engine itself owes: a fading scrollbar, text halos left
        // for a later frame.
        let frames_owed = layout_window.gpu_state_manager.frames_owed();
        let has_virtual_view_updates = !layout_window.pending_virtual_view_updates.is_empty();
        if self.common.display_list_initialized
            && !display_list_needs_rebuild
            && !scroll_needs_repaint
            && !frames_owed
            && !has_virtual_view_updates
            && !redraw_was_requested
        {
            log_trace!(
                LogCategory::Rendering,
                "[render_and_present] No visual changes — skipping GPU render"
            );
            return Ok(());
        }

        log_trace!(
            LogCategory::Rendering,
            "[build_atomic_txn] Building transaction"
        );

        // Drain pending VirtualView callbacks before building the display list.
        if has_virtual_view_updates {
            log_trace!(
                LogCategory::Rendering,
                "[build_atomic_txn] Processing {} pending VirtualView update(s)",
                layout_window.pending_virtual_view_updates.len()
            );
            // Re-invoke VirtualView callbacks and rebuild `cpu_hit_tester` (disjoint field borrow).
            crate::desktop::shell2::common::layout::drain_virtual_view_updates(
                layout_window,
                self.common.cpu_hit_tester.as_mut(),
            );
        }

        // If VirtualView updates produced new child DOMs, we need a full display list
        // rebuild (not just scroll offsets). Override the lightweight path.
        let display_list_needs_rebuild = display_list_needs_rebuild || has_virtual_view_updates;

        // ─── CPU backend: render via cpurender and blit to CPUView ───
        #[cfg(feature = "cpurender")]
        if self.backend == RenderBackend::CPU {
            use azul_core::dom::DomId;

            // (A10-06) Set when the view could not show a frame's layer.
            let mut layer_present_failed = false;
            let dom_id = DomId { inner: 0 };
            // render_frame looks up the layout result itself; we only need to know
            // one exists before computing window dims.
            if layout_window.layout_results.contains_key(&dom_id) {
                let ws = &layout_window.current_window_state;
                let width = ws.size.dimensions.width;
                let height = ws.size.dimensions.height;
                // THE factor of the window's frame (A10-17).
                let dpi = layout_window.frame_scale();

                if width > 0.0 && height > 0.0 {
                    // Shared per-frame content preparation (journal clock, image
                    // callbacks through the content chokepoint, scrollbar cache).
                    // The logic lives in LayoutWindow so no backend can skip a piece.
                    layout_window.prepare_frame_cpu();
                    self.common.app.startup().mark_once("frame:first_render_content_prepared");

                    // Render via shared `CpuBackend`, targeting `CPUView`'s retained backbuffer directly
                    // when dimensions match (falling back to owned pixmap copy during rescales).
                    let (native_pw, native_ph) =
                        azul_layout::window::present_geometry::frame_size_px(width, height, dpi);
                    // Transparent material: the frame clears to alpha 0
                    // and the view composites it (macOS shapes the window's
                    // hit-testing by that alpha on its own).
                    self.cpu_backend
                        .sync_window_flags(&layout_window.current_window_state);
                    if let Some(ref cpu_view) = self.cpu_view {
                        cpu_view.set_transparent(self.cpu_backend.transparent);
                    }

                    // (a field path: `layout_window` borrows `self.common.layout_window`)
                    if self.common.app.settings().shell.native_backbuffer {
                        if let Some(ref cpu_view) = self.cpu_view {
                            if let Some(ptr) =
                                cpu_view.native_target_ptr(native_pw as usize, native_ph as usize)
                            {
                                // `native_target_ptr` only returns a pointer when the backbuffer holds frame N-1.
                                self.cpu_backend.native_target_holds_previous_frame = true;
                                self.cpu_backend.native_target = unsafe {
                                    azul_layout::cpurender::AzulPixmap::from_external(
                                        ptr, native_pw, native_ph,
                                    )
                                };
                            }
                        }
                    }

                    // Promote eligible map/reference layers when `AZ_CPU_PRESENT=layer` is enabled.
                    self.cpu_backend.promote_for_present = self.cpu_present.layer
                        && self.cpu_view.as_ref().is_some_and(|cpu_view| {
                            cpu_view.layer_present_usable(native_pw as usize, native_ph as usize)
                        });

                    self.cpu_backend.render_frame(
                        layout_window,
                        &layout_window.renderer_resources,
                        width,
                        height,
                        dpi,
                    );
                    // Dangle guard: an early return inside render_frame must
                    // not leave a pointer into the view framebuffer armed
                    // across frames.
                    self.cpu_backend.native_target = None;
                    self.common.app.startup().mark_once("frame:first_render_rasterized");

                    let paint = self.cpu_backend.last_frame_damage.clone();
                    let present = self.cpu_backend.last_present_damage.clone();
                    layout_window.record_frame(paint, present);

                    if self.cpu_backend.rendered_native {
                        // Pixels are already in the view framebuffer —
                        // present = invalidate-only.
                        if let Some(ref cpu_view) = self.cpu_view {
                            match &self.cpu_backend.last_present_damage {
                                crate::desktop::shell2::headless::FrameDamage::None => {}
                                damage => {
                                    if let Some(rects) = damage
                                        .to_present_rects_physical(dpi, native_pw, native_ph, false)
                                    {
                                        cpu_view.invalidate_present_rects(&rects);
                                    }
                                }
                            }
                        }
                    } else
                    // Blit rendered pixmap to `CPUView` by damage (`None` skips work unless buffer is blank).
                    if let Some(ref pixmap) = self.cpu_backend.last_frame {
                        if let Some(ref cpu_view) = self.cpu_view {
                            match &self.cpu_backend.last_present_damage {
                                // Skip blit when damage is `None` unless the view still holds a resize blank fill.
                                crate::desktop::shell2::headless::FrameDamage::None
                                    if !cpu_view.shows_blank() => {}
                                crate::desktop::shell2::headless::FrameDamage::None => {
                                    cpu_view.update_framebuffer(
                                        pixmap.data(),
                                        pixmap.width() as usize,
                                        pixmap.height() as usize,
                                        None,
                                    );
                                }
                                damage => {
                                    let rects = damage.to_present_rects_physical(
                                        dpi,
                                        pixmap.width(),
                                        pixmap.height(),
                                        false,
                                    );
                                    match rects {
                                        Some(rects)
                                            if rects.len() != 1
                                                || rects[0]
                                                    != (0, 0, pixmap.width(), pixmap.height()) =>
                                        {
                                            cpu_view.update_framebuffer(
                                                pixmap.data(),
                                                pixmap.width() as usize,
                                                pixmap.height() as usize,
                                                Some(&rects),
                                            );
                                        }
                                        _ => {
                                            cpu_view.update_framebuffer(
                                                pixmap.data(),
                                                pixmap.width() as usize,
                                                pixmap.height() as usize,
                                                None,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // (previous-display-list tracking now lives inside render_frame.)

                    // Commit `PresentLayer` Core Animation updates in the same run-loop turn.
                    if self.cpu_present.layer {
                        if let Some(ref cpu_view) = self.cpu_view {
                            let backend = &self.cpu_backend;
                            let layer = backend.last_present_layer.as_ref().map(|layer| {
                                layer_present::LayerInput {
                                    surface_id: layer.surface_id,
                                    generation: layer.generation,
                                    surface_size: layer.surface_size,
                                    scale: (layer.matrix.xx, layer.matrix.yy),
                                    offset: (layer.matrix.tx, layer.matrix.ty),
                                    clip: layer.clip,
                                }
                            });
                            layer_present_failed = !cpu_view.present_layer(layer, native_ph, || {
                                backend.with_present_layer_surface(|surface| {
                                    (
                                        surface.data().to_vec(),
                                        surface.width() as usize,
                                        surface.height() as usize,
                                    )
                                })
                            });
                        }
                    }
                }
            }

            // (A10-06) The view could not show the layer the frame reported:
            // the picture is in no buffer. One full frame without a layer
            // (`layer_present_usable` answers no from now on).
            if layer_present_failed {
                log_error!(
                    LogCategory::Rendering,
                    "[CPUView] layer present: the layers could not be made; presenting without them"
                );
                self.cpu_backend.force_full_repaint = true;
                self.request_redraw();
            }

            self.common.display_list_initialized = true;
            // Like every pass, the frame's content step may leave work: a
            // background whose callback draws its frame off the UI thread is
            // asked again on the frames the animation drivers bring.
            self.arm_animation_drivers_if_needed();
            // The CPU frame is rendered and handed to the view (the startup timeline's split of the first frame:
            // the pixels are on the screen once the view's `drawRect:` returns).
            self.common.app.startup().mark_once("frame:first_render_done");
            return Ok(());
        }

        // ─── GPU backend: WebRender transaction ───

        // Build transaction: full rebuild if display list changed, lightweight otherwise
        log_trace!(
            LogCategory::Rendering,
            "[RENDER] display_list_needs_rebuild={} frame_needs_regen={} initialized={}",
            display_list_needs_rebuild,
            regen_pending_at_entry,
            display_list_initialized_at_entry
        );
        if display_list_needs_rebuild {
            // Full rebuild: fonts, images, display lists, everything
            crate::desktop::wr_translate2::build_webrender_transaction(
                &mut txn,
                layout_window,
                self.common.render_api.as_mut().unwrap(),
                &self.common.gl_context_ptr,
            )
            .map_err(|e| {
                WindowError::PlatformError(format!("Failed to build transaction: {}", e))
            })?;
            // Mark that WebRender now has a valid display list
            self.common.display_list_initialized = true;
        } else {
            // Lightweight: re-invoke image callbacks, update scroll offsets + GPU values
            // Skips scene builder (display lists haven't changed)
            let frame = crate::desktop::wr_translate2::build_image_only_transaction(
                &mut txn,
                layout_window,
                self.common.render_api.as_mut().unwrap(),
                &self.common.gl_context_ptr,
            )
            .map_err(|e| {
                WindowError::PlatformError(format!("Failed to build image-only transaction: {}", e))
            })?;

            // Drop empty lightweight transactions when no change or published frame awaits presentation.
            if !frame.changed && !self.frame_waiting {
                log_trace!(
                    LogCategory::Rendering,
                    "[macOS] Lightweight pass: nothing changed, transaction dropped"
                );
                // Keep requesting frames during scrollbar fade-delay phases even before opacity changes.
                let needs_fade_frame = self
                    .common
                    .layout_window
                    .as_ref()
                    .map(|lw| lw.gpu_state_manager.frames_owed())
                    .unwrap_or(false);
                if needs_fade_frame {
                    self.request_redraw();
                }
                return Ok(());
            }
        }

        log_trace!(LogCategory::Rendering, "[build_atomic_txn] COMPLETE");

        // Send atomic transaction unless this pass only presents an already-published frame.
        let frame_waiting = std::mem::take(&mut self.frame_waiting);
        let only_shows_a_published_frame =
            frame_waiting && !display_list_needs_rebuild && txn.is_empty();

        // Determine whether to wait for scene build / render via `frame_schedule`; display-list
        // rebuilds run async unless first frame, size mismatch, live resize, or `AZ_WR_SYNC_SCENE=1`.
        let frame_size = {
            let size = self.common.current_window_state().size.get_physical_size();
            (size.width, size.height)
        };
        let forced_sync = self.common.app.settings().webrender.sync_scene
            || !display_list_initialized_at_entry
            || self.last_gpu_frame_size != Some(frame_size)
            || halos_return_in_this_pass
            || unsafe { self.window.contentView() }
                .is_some_and(|view| unsafe { view.inLiveResize() });
        let frame_send = self.frame_schedule.on_send(
            crate::desktop::shell2::common::frame_schedule::FrameShape::of(
                &txn,
                only_shows_a_published_frame,
            ),
            crate::desktop::shell2::common::frame_schedule::FramePass {
                forced_sync,
                frame_waiting,
                now: std::time::Instant::now(),
            },
        );

        // From here to the flush's return the UI thread waits for the scene
        // builder and the render backend: the frame's `gpu_blocked_us`.
        let blocked_started = std::time::Instant::now();
        if let Some(layout_window) = self
            .common
            .layout_window
            .as_ref()
            .filter(|_| frame_send.send)
        {
            // Behind whatever is still on its way, if anything is.
            frame_send.route(&mut txn);
            crate::desktop::wr_translate2::count_transaction(&txn);
            let doc_id = wr_translate_document_id(layout_window.document_id);
            log_trace!(
                LogCategory::Rendering,
                "[WebRender] send_transaction({:?})",
                doc_id
            );
            self.common
                .render_api
                .as_mut()
                .unwrap()
                .send_transaction(doc_id, txn);
        }
        if frame_send.flush {
            if let Some(render_api) = self.common.render_api.as_mut() {
                render_api.flush_scene_builder();
            }
        }
        log_trace!(LogCategory::Rendering, "[WebRender] Transaction sent");
        let blocked_us = crate::desktop::wr_translate2::elapsed_us(blocked_started);

        // A scene went out without the wait: should no wake come for its
        // frame, a pass comes by itself once the valve's time has gone by,
        // and that pass waits.
        if frame_send.arm_valve {
            arm_scene_valve();
        }

        if !frame_send.render {
            // Scene is still building asynchronously; defer `flushBuffer` and timing publication until its wake arrives.
            crate::desktop::wr_translate2::gpu_frame_is_drawn_later();
            log_trace!(
                LogCategory::Rendering,
                "[render_and_present] Sent without the wait - the frame is drawn when it is built"
            );
            // The rest of a pass, as below: the frames the engine owes (a
            // scrollbar's fade, halos left for later - their pictures queue
            // behind the scene), and the web views where this layout put them.
            let needs_fade_frame = self
                .common
                .layout_window
                .as_ref()
                .map(|lw| lw.gpu_state_manager.frames_owed())
                .unwrap_or(false);
            if needs_fade_frame {
                self.request_redraw();
            }
            if crate::desktop::shell2::common::webview::sync(self) {
                self.request_redraw();
            }
            return Ok(());
        }

        // Step 2: Call WebRender to composite the scene
        let render_started = std::time::Instant::now();
        let mut draw_calls = 0u64;
        let physical_size = self.common.current_window_state().size.get_physical_size();
        // Sync renderer clear color with current theme/window background.
        self.common.sync_renderer_clear_color();
        if let Some(ref mut renderer) = self.common.renderer {
            log_trace!(LogCategory::Rendering, "[WebRender] renderer.update()");
            // Every frame published so far is taken in now: a signal still
            // pending is for one this pass shows, not one still waiting.
            if let Ok(mut ready) = self.new_frame_ready.0.lock() {
                *ready = false;
            }
            renderer.update();

            // If the in-flight scene landed in this frame, invalidate cached GPU value/scroll digests
            // so the next pass sends fresh state.
            if self.frame_schedule.scene_in_flight().is_some() {
                if let Some(layout_window) = self.common.layout_window.as_mut() {
                    let document_id = wr_translate_document_id(layout_window.document_id);
                    let landed = self
                        .frame_schedule
                        .on_published(|pipeline| renderer.current_epoch(document_id, pipeline));
                    if landed {
                        layout_window
                            .gpu_state_manager
                            .invalidate_submitted_digests();
                    }
                }
            }

            let device_size = webrender::api::units::DeviceIntSize::new(
                physical_size.width as i32,
                physical_size.height as i32,
            );

            log_trace!(
                LogCategory::Rendering,
                "[WebRender] renderer.render({:?})",
                device_size
            );

            match renderer.render(device_size, 0) {
                Ok(results) => {
                    log_trace!(
                        LogCategory::Rendering,
                        "[WebRender] Render successful: {:?}",
                        results.stats
                    );
                    draw_calls = results.stats.total_draw_calls as u64;

                    // Store WebRender's dirty rects for per-rect compositor invalidation.
                    // request_redraw() uses these to call setNeedsDisplayInRect: instead
                    // of setNeedsDisplay: so macOS only recomposites changed regions.
                    let dpi_scale = self.common.current_window_state().size.dpi as f32 / BASE_DPI;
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
                    // Hit testing uses `cpu_hit_tester`; skip fetching WebRender's async hit tester.
                }
                Err(errors) => {
                    log_error!(
                        LogCategory::Rendering,
                        "[WebRender] Render errors: {:?}",
                        errors
                    );
                    return Err(WindowError::PlatformError(format!(
                        "WebRender render failed: {:?}",
                        errors
                    )));
                }
            }
        } else {
            log_warn!(
                LogCategory::Rendering,
                "[render_and_present] No renderer available!"
            );
            return Ok(());
        }

        // Update frame report for E2E tests
        if let Some(layout_window) = self.common.layout_window.as_mut() {
            // Preserve WebRender dirty rects for frame timing damage reports.
            let (paint, present) = gpu_frame_damage(&self.gpu_damage_rects);
            // What the GPU path did for this frame, for the frame report and
            // `get_frame_timings` (the swap below is not in `render_us`).
            crate::desktop::wr_translate2::publish_gpu_frame(
                layout_window,
                blocked_us,
                crate::desktop::wr_translate2::elapsed_us(render_started),
                draw_calls,
            );
            layout_window.record_frame(paint, present);
        }

        // Step 3: Swap buffers to show the rendered frame
        match self.backend {
            RenderBackend::OpenGL => {
                // Do not present frames whose text halos are stripped while hidden (`HaloRelease::Hidden`).
                let halos_hidden = self.common.layout_window.as_ref().is_some_and(|lw| {
                    lw.gpu_state_manager.halo_release
                        == azul_layout::managers::gpu_state::HaloRelease::Hidden
                });
                if let Some(ref gl_context) = self.gl_context {
                    if !halos_hidden {
                        log_trace!(LogCategory::Rendering, "[GL] flushBuffer()");
                        unsafe {
                            gl_context.flushBuffer();
                        }
                    }
                }
            }
            RenderBackend::CPU => {
                // CPU backend doesn't need explicit buffer swap
                // The drawRect: itself updates the view
            }
        }

        // The frame was drawn at this size: a pass at another one is drawn in
        // step with its transaction (A4-31, `forced_sync` above).
        self.last_gpu_frame_size = Some(frame_size);

        // Free old epoch textures after `render()` and `flushBuffer`, skipping cleanup while an
        // async scene is in flight so the currently displayed frame's textures stay alive.
        if let Some(ref layout_window) = self
            .common
            .layout_window
            .as_ref()
            .filter(|_| self.frame_schedule.scene_in_flight().is_none())
        {
            crate::desktop::gl_texture_integration::remove_old_gl_textures(
                &layout_window.document_id,
                layout_window.epoch,
            );
        }

        // Schedule next frame while scrollbars remain visible or fading (including initial delay).
        let needs_fade_frame = self
            .common
            .layout_window
            .as_ref()
            .map(|lw| lw.gpu_state_manager.frames_owed())
            .unwrap_or(false);
        if needs_fade_frame {
            self.request_redraw();
        }

        log_trace!(
            LogCategory::Rendering,
            "[render_and_present] FRAME COMPLETE"
        );
        self.common.app.startup().mark_once("frame:first_render_done");

        // `<webview>`s where this frame put them (after its layout and its
        // scroll): placements and queued ops to WebKit. No callback runs
        // inside a frame; the reports wait for `drain_loop_work`.
        if crate::desktop::shell2::common::webview::sync(self) {
            self.request_redraw();
        }

        // CI testing: Exit successfully after first frame render if env var is set
        self.exit_after_first_frame_if_asked();

        Ok(())
    }
}

thread_local! {
    /// Closed windows parked for deferred drop by [`drain_closed_windows`] outside `windowWillClose:`
    /// delegate calls and `&mut MacOSWindow` borrows.
    static PENDING_WINDOW_FREES: RefCell<Vec<*mut MacOSWindow>> =
        RefCell::new(Vec::new());
}

/// Park a window pointer (already removed from the registry) for deferred drop.
fn queue_window_free(window_ptr: *mut MacOSWindow) {
    PENDING_WINDOW_FREES.with(|q| q.borrow_mut().push(window_ptr));
}

/// Returns true while inside a nested tracking or modal run loop (`MENUS_TRACKING > 0` or `modalWindow`).
fn inside_nested_run_loop() -> bool {
    if MENUS_TRACKING.with(Cell::get) > 0 {
        return true;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let modal: *mut objc2::runtime::AnyObject = unsafe { msg_send![&*app, modalWindow] };
    !modal.is_null()
}

/// Drops windows parked via [`queue_window_free`] when the event loop is outside nested run loops
/// and window borrows.
pub(crate) fn drain_closed_windows() {
    use crate::desktop::shell2::common::event::PlatformWindow;

    if inside_nested_run_loop() {
        return;
    }
    let pending: Vec<*mut MacOSWindow> =
        PENDING_WINDOW_FREES.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for window_ptr in pending {
        // SAFETY: each pointer came from `Box::into_raw(Box::new(MacOSWindow))`
        // (run.rs) and was removed from the registry exactly once before being
        // queued, so this is its sole owner and the box is freed exactly once.
        // The registry no longer holds it, so no heir below is the same window.
        unsafe {
            // The windows it owns (`WindowCreateOptions::owned`) are asked to close
            // with it, each through its own close guard.
            let closing_id = (*window_ptr).registry_window_id();
            if closing_id != 0 {
                for owned in registry::get_all_window_ptrs() {
                    if owned != window_ptr && (*owned).common.owner_window_id == closing_id {
                        (*owned).request_close_by_app();
                        (*owned).request_redraw();
                    }
                }
            }
            // The app's threads and keyring ops go on in a window that stays open (a compose
            // window whose main window closed), not stopped with this one.
            for heir in registry::get_all_window_ptrs() {
                if heir != window_ptr
                    && crate::desktop::shell2::common::thread_handover::hand_over_background_work(
                        &mut *window_ptr,
                        &mut *heir,
                    )
                {
                    break;
                }
            }
            drop(Box::from_raw(window_ptr));
        }
    }
}

impl Drop for MacOSWindow {
    fn drop(&mut self) {
        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::drop] Cleaning up window resources"
        );

        // The web views first: their pending decisions are answered and
        // their views leave the render view before it goes.
        drop(self.webviews.take());

        // A window dropped without a close (the end of the run loop) lets go of
        // everything native here; a closed one did when it closed.
        self.release_native();

        // Release power management assertion if active
        if let Some(assertion_id) = self.pm_assertion_id.take() {
            log_trace!(
                LogCategory::Window,
                "[MacOSWindow::drop] Releasing IOPMAssertion"
            );
            unsafe {
                IOPMAssertionRelease(assertion_id);
            }
        }

        // Drop `layout_window` and `gl_context_ptr` inside this window's own GL context
        // so cached textures and shader programs delete in the right context.
        self.with_own_gl_context(|window| {
            drop(window.common.layout_window.take());
            window.common.gl_context_ptr = OptionGlContextPtr::None;
        });

        log_trace!(
            LogCategory::Window,
            "[MacOSWindow::drop] Window cleanup complete"
        );
    }
}

/// The draws a new window waits for its document before it is shown anyway.
const BLANK_DRAWS_BEFORE_SHOWN: u32 = 30;

/// Returns true when an initially hidden window should reveal (`shows_document` or
/// `blank_draws_before >= BLANK_DRAWS_BEFORE_SHOWN`).
const fn shown_after_draw(shows_document: bool, blank_draws_before: u32) -> bool {
    shows_document || blank_draws_before >= BLANK_DRAWS_BEFORE_SHOWN
}

#[cfg(test)]
mod first_frame_tests {
    use super::{shown_after_draw, BLANK_DRAWS_BEFORE_SHOWN};

    #[test]
    fn a_new_window_is_shown_by_the_first_draw_that_showed_its_document() {
        assert!(!shown_after_draw(false, 0), "a draw without the document keeps it invisible");
        assert!(shown_after_draw(true, 0));
        assert!(shown_after_draw(true, 3));
    }

    #[test]
    fn a_window_whose_document_never_comes_is_shown_anyway() {
        assert!(!shown_after_draw(false, BLANK_DRAWS_BEFORE_SHOWN - 1));
        assert!(shown_after_draw(false, BLANK_DRAWS_BEFORE_SHOWN));
    }
}

// Lifecycle methods (formerly on PlatformWindow V1 trait)
impl MacOSWindow {
    /// Drains non-NSEvent per-window loop work: async WebRender frames ready for display,
    /// confirmed close requests, pending native/window-drawn menu actions, and `<webview>` pumps.
    pub(crate) fn drain_loop_work(&mut self) {
        // Check if a frame is ready without blocking
        let frame_ready = {
            let (lock, _) = &*self.new_frame_ready;
            let mut ready_guard = lock.lock().unwrap();
            if *ready_guard {
                *ready_guard = false; // Consume the signal
                true
            } else {
                false
            }
        };

        if frame_ready {
            log_trace!(
                LogCategory::Rendering,
                "[drain_loop_work] Frame ready signal - requesting redraw"
            );
            // Schedule a `drawRect:` to present the newly published WebRender frame.
            self.frame_waiting = true;
            self.request_redraw();
        }

        // Execute `close_requested` safely outside window callbacks/borrows, running close-confirmation
        // protocol for app-initiated closes.
        if self.common.current_window_state().flags.close_requested && !self.released {
            use crate::desktop::shell2::common::event::PlatformWindow;
            if let Some(outcome) = PlatformWindow::confirm_app_close(self, "macos.drain_loop_work") {
                if !outcome.confirmed {
                    self.request_redraw();
                }
            }
            if self.common.current_window_state().flags.close_requested {
                self.close_window();
                return;
            }
        }

        // Drain only pending menu actions belonging to this window's `menu_state`.
        let pending_actions = {
            let ms = &self.menu_state;
            menu::take_pending_menu_actions_matching(|t| ms.get_callback_for_tag(t).is_some())
        };
        for tag in pending_actions {
            self.handle_menu_action(tag);
        }

        // Dispatch item picks from fallback window-drawn menus (`MenuPicks`).
        if !self.common.menu_picks.is_empty() {
            use crate::desktop::shell2::common::event::PlatformWindow;
            if PlatformWindow::run_menu_picks(self)
                != azul_core::events::ProcessEventResult::DoNothing
            {
                self.request_redraw();
            }
        }

        // Pump `<webview>` navigation/load callbacks and frame updates when web views are active.
        let has_webviews = self.common.layout_window.as_ref().is_some_and(|lw| {
            !lw.webviews.views().is_empty() || lw.webviews.has_pending_work()
        });
        if has_webviews {
            let result = self.pump_webviews();
            if !matches!(result, azul_core::events::ProcessEventResult::DoNothing) {
                self.request_redraw();
            }
        }
    }

    /// Lazily initializes `MacWebViews` (WebKit loads on the first view), or `None` without a render view.
    fn webviews_mut(&mut self) -> Option<&mut webview::MacWebViews> {
        if self.webviews.is_none() {
            let parent = self.render_view_object()?;
            self.webviews = Some(webview::MacWebViews::new(parent));
        }
        self.webviews.as_mut()
    }

    /// The view azul renders into (`GLView` / `CPUView`), as an object.
    fn render_view_object(&self) -> Option<Retained<objc2::runtime::AnyObject>> {
        let view: *mut objc2::runtime::AnyObject = if let Some(gl) = self.gl_view.as_ref() {
            Retained::as_ptr(gl) as *mut objc2::runtime::AnyObject
        } else if let Some(cpu) = self.cpu_view.as_ref() {
            Retained::as_ptr(cpu) as *mut objc2::runtime::AnyObject
        } else {
            return None;
        };
        // SAFETY: a live view this window owns; the retain keeps it for the
        // web views that are its subviews.
        unsafe { Retained::retain(view) }
    }

    /// Restores first-responder keyboard focus to the render view when clicking outside a `WKWebView`.
    pub(crate) fn reclaim_keyboard_from_webviews(&self) {
        if self
            .webviews
            .as_ref()
            .is_none_or(webview::MacWebViews::is_empty)
        {
            return;
        }
        let Some(view) = self.render_view_object() else {
            return;
        };
        unsafe {
            let first: *mut objc2::runtime::AnyObject = msg_send![&*self.window, firstResponder];
            if first != Retained::as_ptr(&view) as *mut objc2::runtime::AnyObject {
                let _: Bool = msg_send![&*self.window, makeFirstResponder: &*view];
            }
        }
    }

    pub fn poll_event(&mut self) -> Option<MacOSEvent> {
        self.drain_loop_work();
        // Closed by the work above: it takes no more events, and asks for no
        // more frames.
        if !self.is_open {
            return None;
        }

        let app = NSApplication::sharedApplication(self.mtm);

        // Poll event (non-blocking)
        let event = unsafe {
            app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                None, // No wait time = non-blocking
                objc2_foundation::NSDefaultRunLoopMode,
                true,
            )
        };

        if let Some(event) = event {
            // Convert and process event
            let macos_event = MacOSEvent::from_nsevent(&event);

            // Dispatch event to handlers
            self.process_event(&event, &macos_event);

            // Check for maximized state after processing events
            // This handles window resize/zoom events
            self.check_maximized_state();

            // Forward event to system
            unsafe {
                app.sendEvent(&event);
            }

            // Atomic transaction will be built in drawRect if needed
            // Just request redraw here if layout changed
            if self.common.regeneration_pending() {
                // Keep `regeneration_pending` set until `drawRect:` performs the layout.
                self.request_redraw();
            }

            Some(macos_event)
        } else {
            None
        }
    }

    pub fn present(&mut self) -> Result<(), WindowError> {
        // For macOS, presentation is handled by the compositor/NSOpenGLContext
        // The present() method is called by the rendering backend (WebRender)
        // or directly after CPU rendering
        match &self.backend {
            RenderBackend::OpenGL => {
                // Flush OpenGL context unless text halos are stripped while hidden (`HaloRelease::Hidden`).
                let halos_hidden = self.common.layout_window.as_ref().is_some_and(|lw| {
                    lw.gpu_state_manager.halo_release
                        == azul_layout::managers::gpu_state::HaloRelease::Hidden
                });
                if let Some(ref gl_context) = self.gl_context {
                    if !halos_hidden {
                        unsafe {
                            let _: () = msg_send![gl_context, flushBuffer];
                        }
                    }
                }
            }
            RenderBackend::CPU => {
                // CPU present is handled by `drawRect:`.
            }
        }
        Ok(())
    }

    /// Closes the window immediately via [`Self::close_window`]; must not be called from inside
    /// this window's own callbacks (set `flags.close_requested` instead).
    pub fn close(&mut self) {
        self.close_window();
    }

    /// Applies an `EventProcessResult` returned by `process_window_events` in delegate or
    /// forwarded-key paths.
    fn apply_activation_pass_result(&mut self, result: azul_core::events::ProcessEventResult) {
        use azul_core::events::ProcessEventResult as PER;
        match result {
            PER::DoNothing => {}
            PER::ShouldReRenderCurrentWindow => self.request_redraw(),
            PER::ShouldUpdateDisplayListCurrentWindow => {
                self.common.display_list_dirty = true;
                self.request_redraw();
            }
            PER::ShouldIncrementalRelayout => {
                self.apply_incremental_relayout_result();
            }
            _ => {
                self.common
                    .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
                self.request_redraw();
            }
        }
    }

    /// Syncs `CPUView`'s resize blank fill and opaque `NSWindow.backgroundColor` to `clear_color()`
    /// so newly exposed areas during resize match the window backdrop.
    fn sync_window_backdrop(&mut self) {
        let c = self.common.clear_color();
        if let Some(ref cpu_view) = self.cpu_view {
            cpu_view.set_blank_fill([c.r, c.g, c.b]);
        }
        if !matches!(
            self.common.current_window_state().flags.background_material,
            WindowBackgroundMaterial::Opaque
        ) {
            self.backdrop_rgb = None;
            return;
        }
        let rgb = [c.r, c.g, c.b];
        if self.backdrop_rgb == Some(rgb) {
            return;
        }
        self.backdrop_rgb = Some(rgb);
        unsafe {
            let backdrop = NSColor::colorWithRed_green_blue_alpha(
                f64::from(c.r) / 255.0,
                f64::from(c.g) / 255.0,
                f64::from(c.b) / 255.0,
                1.0,
            );
            self.window.setBackgroundColor(Some(&backdrop));
        }
    }

    pub fn request_redraw(&mut self) {
        pace_trace(self.pace_trace_on(), "request-redraw");
        log_trace!(
            LogCategory::Rendering,
            "[request_redraw] Marking view as needing display"
        );

        // Record that a frame was explicitly requested so the drawRect-side
        // "No visual changes" early-return does not discard it (scroll offsets
        // moved by the physics timer are otherwise invisible to that check).
        self.redraw_requested = true;
        self.request_frame();
    }

    /// Routes frame requests through `frame_pacer`: coalesces requests onto the next `CVDisplayLink`
    /// vsync tick when running, starts the link on demand, or delivers immediately when unpaced.
    pub(super) fn request_frame(&mut self) {
        use crate::desktop::shell2::common::frame_pacer::FrameRequest;
        match self.frame_pacer.on_request() {
            FrameRequest::AlreadyRunning => {
                pace_trace(self.pace_trace_on(), "request-redraw-deferred");
            }
            FrameRequest::Start => {
                let started = self.display_link.as_ref().is_some_and(|link| {
                    link.is_running() || link.start() == corevideo::K_CV_RETURN_SUCCESS
                });
                if started {
                    pace_trace(self.pace_trace_on(), "display-link-start");
                } else {
                    self.frame_pacer.reset();
                    self.deliver_invalidation_now();
                }
            }
            FrameRequest::DeliverNow => self.deliver_invalidation_now(),
        }
    }

    /// Pushes pending `gpu_damage_rects` via `setNeedsDisplayInRect:` or falls back to full `setNeedsDisplay`.
    pub(super) fn deliver_invalidation_now(&mut self) {
        // If we have damage rects, use setNeedsDisplayInRect: for each one
        // so macOS only redraws the changed regions.
        if !self.gpu_damage_rects.is_empty() {
            let rects: Vec<_> = self.gpu_damage_rects.drain(..).collect();
            // Resolve the target view once (when using materials, contentView
            // is the effect view — invalidate the render view directly).
            let content_view_fallback;
            let view_ptr: Option<*const NSView> = if let Some(ref gl_view) = self.gl_view {
                Some(Retained::as_ptr(gl_view) as *const NSView)
            } else if let Some(ref cpu_view) = self.cpu_view {
                Some(Retained::as_ptr(cpu_view) as *const NSView)
            } else {
                content_view_fallback = self.window.contentView();
                content_view_fallback.as_deref().map(|v| v as *const NSView)
            };
            if let Some(view_ptr) = view_ptr {
                // Flip top-down logical damage rects to bottom-left view coordinates for `setNeedsDisplayInRect:`.
                let bounds_h = unsafe { (*view_ptr).bounds() }.size.height;
                for dr in &rects {
                    let ns_rect = NSRect::new(
                        NSPoint::new(
                            dr.origin.x as f64,
                            bounds_h - (dr.origin.y as f64 + dr.size.height as f64),
                        ),
                        NSSize::new(dr.size.width as f64, dr.size.height as f64),
                    );
                    unsafe {
                        let _: () = objc2::msg_send![&*view_ptr, setNeedsDisplayInRect: ns_rect];
                    }
                }
            }
            return;
        }

        // Tell macOS to schedule a drawRect: call (full surface)
        // Use the GL view directly if available (when using materials, contentView is the effect
        // view)
        if let Some(ref gl_view) = self.gl_view {
            unsafe {
                let view_ptr = Retained::as_ptr(gl_view) as *const NSView;
                let view_ref = &*view_ptr;
                view_ref.setNeedsDisplay(true);
            }
        } else if let Some(ref cpu_view) = self.cpu_view {
            unsafe {
                let view_ptr = Retained::as_ptr(cpu_view) as *const NSView;
                let view_ref = &*view_ptr;
                view_ref.setNeedsDisplay(true);
            }
        } else if let Some(view) = unsafe { self.window.contentView() } {
            // Fallback to content view
            unsafe {
                view.setNeedsDisplay(true);
            }
        }
    }
}

/// macOS event type.
#[derive(Debug, Clone, Copy)]
pub enum MacOSEvent {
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
    /// Other event
    Other,
}

impl MacOSEvent {
    /// Convert NSEvent to MacOSEvent.
    pub fn from_nsevent(event: &NSEvent) -> Self {
        match event.r#type() {
            NSEventType::LeftMouseDown => {
                let loc = event.locationInWindow();
                MacOSEvent::MouseDown {
                    button: 0,
                    x: loc.x,
                    y: loc.y,
                }
            }
            NSEventType::LeftMouseUp => {
                let loc = event.locationInWindow();
                MacOSEvent::MouseUp {
                    button: 0,
                    x: loc.x,
                    y: loc.y,
                }
            }
            NSEventType::RightMouseDown => {
                let loc = event.locationInWindow();
                MacOSEvent::MouseDown {
                    button: 1,
                    x: loc.x,
                    y: loc.y,
                }
            }
            NSEventType::RightMouseUp => {
                let loc = event.locationInWindow();
                MacOSEvent::MouseUp {
                    button: 1,
                    x: loc.x,
                    y: loc.y,
                }
            }
            NSEventType::MouseMoved => {
                let loc = event.locationInWindow();
                MacOSEvent::MouseMove { x: loc.x, y: loc.y }
            }
            NSEventType::KeyDown => MacOSEvent::KeyDown {
                key_code: event.keyCode(),
            },
            NSEventType::KeyUp => MacOSEvent::KeyUp {
                key_code: event.keyCode(),
            },
            _ => MacOSEvent::Other,
        }
    }
}

impl MacOSWindow {
    // NSResponder Undo/Redo validation (`undo:`/`redo:` dispatch via `view_handlers::edit_command`).

    /// Whether the focus is a text-editing host: its editor may keep an undo
    /// history of its own that the engine cannot see (the rich-text editor
    /// does), and takes Undo / Redo in its key handler.
    fn focus_is_editing(&self) -> bool {
        self.common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.text_edit_manager.has_active_editing())
    }

    /// Returns true for Edit > Undo menu validation when the engine has undoable edits or the
    /// focused node is an editing host ([`Self::focus_is_editing`]).
    pub fn can_undo(&self) -> bool {
        if self.focus_is_editing() {
            return true;
        }
        if let Some(layout_window) = self.common.layout_window.as_ref() {
            if let Some(focused_node) = layout_window.focus_manager.get_focused_node() {
                if let Some(node_id) = focused_node.node.into_crate_internal() {
                    return layout_window.undo_redo_manager.next_undo(node_id).is_some();
                }
            }
        }
        false
    }

    /// Whether Edit > Redo is enabled (menu validation): see [`Self::can_undo`].
    pub fn can_redo(&self) -> bool {
        if self.focus_is_editing() {
            return true;
        }
        if let Some(layout_window) = self.common.layout_window.as_ref() {
            if let Some(focused_node) = layout_window.focus_manager.get_focused_node() {
                if let Some(node_id) = focused_node.node.into_crate_internal() {
                    return layout_window.undo_redo_manager.next_redo(node_id).is_some();
                }
            }
        }
        false
    }

    // Accessibility Support

    /// Initializes the `accesskit_macos` adapter after the first layout pass.
    #[cfg(feature = "a11y")]
    fn init_accessibility(&mut self) {
        if self.accessibility_adapter.is_some() {
            return; // Already initialized
        }

        let layout_window = match self.common.layout_window.as_ref() {
            Some(lw) => lw,
            None => {
                log_warn!(
                    LogCategory::Platform,
                    "[a11y] Cannot initialize: no layout window"
                );
                return;
            }
        };

        // Get the root NSView (either GL or CPU view)
        let view_ptr = if let Some(gl_view) = self.gl_view.as_ref() {
            Retained::<GLView>::as_ptr(gl_view) as *mut std::ffi::c_void
        } else if let Some(cpu_view) = self.cpu_view.as_ref() {
            Retained::<CPUView>::as_ptr(cpu_view) as *mut std::ffi::c_void
        } else {
            log_warn!(
                LogCategory::Platform,
                "[a11y] Cannot initialize: no view available"
            );
            return;
        };

        // Override `NSWindow.accessibilityFocusedUIElement` to forward focus queries to `contentView`.
        unsafe {
            extern "C" fn focus_forwarder(
                this: &NSWindow,
                _cmd: objc2::runtime::Sel,
            ) -> *mut objc2::runtime::AnyObject {
                unsafe {
                    this.contentView().map_or_else(std::ptr::null_mut, |view| {
                        objc2::msg_send![&*view, accessibilityFocusedUIElement]
                    })
                }
            }

            // Use the raw C function directly
            extern "C" {
                fn class_replaceMethod(
                    cls: *mut std::ffi::c_void,
                    name: *const std::ffi::c_void,
                    imp: *const std::ffi::c_void,
                    types: *const std::ffi::c_char,
                ) -> *const std::ffi::c_void;
            }

            let cls = objc2::runtime::AnyClass::get(c"NSWindow").unwrap();
            let sel = objc2::sel!(accessibilityFocusedUIElement);
            class_replaceMethod(
                cls as *const _ as *mut _,
                std::mem::transmute(sel),
                focus_forwarder as *const std::ffi::c_void,
                c"@@:".as_ptr(),
            );
        }

        // Use on-demand accessibility tree construction unless `a11y_eager()` requests eager mode.
        let on_demand = !self.a11y_eager();
        let window_token = if on_demand {
            core::ptr::addr_of_mut!(*self) as usize
        } else {
            0
        };

        // Create the adapter
        let adapter = accessibility::MacOSAccessibilityAdapter::new(view_ptr, window_token);
        self.accessibility_adapter = Some(adapter);

        if on_demand {
            // Defer tree creation until an assistive client activates the adapter.
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.a11y_manager.on_demand = true;
            }
            if let Some(adapter) = self.accessibility_adapter.as_mut() {
                adapter.update_view_focus_state(true);
            }
            log_debug!(
                LogCategory::Platform,
                "[a11y] Accessibility adapter initialized (tree built on demand)"
            );
            return;
        }

        // Query `accessibilityChildren` to transition Inactive -> Placeholder before updating to Active
        // so VoiceOver receives `AXFocusedUIElementChanged` focus events.
        unsafe {
            let view = view_ptr as *const NSView;
            let _: Option<Retained<objc2_foundation::NSArray>> =
                objc2::msg_send_id![&*view, accessibilityChildren];
        }

        // Transition Placeholder -> Active and resend the full tree to emit initial VoiceOver focus events.
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.a11y_manager.resend_full_tree();
        }
        self.update_accessibility();

        // Set focus state after tree is active.
        if let Some(adapter) = self.accessibility_adapter.as_mut() {
            adapter.update_view_focus_state(true);
        }

        log_debug!(
            LogCategory::Platform,
            "[a11y] Accessibility adapter initialized"
        );
    }

    /// Rebuilds the accessibility tree via `LayoutWindow::update_a11y_tree()` and submits updates.
    #[cfg(feature = "a11y")]
    fn update_accessibility(&mut self) {
        if self.a11y_on_demand() {
            self.deliver_a11y_on_demand(true);
            return;
        }

        let adapter = match self.accessibility_adapter.as_mut() {
            Some(a) => a,
            None => return,
        };

        // Rebuild tree (stores result in layout_window.a11y_manager.last_tree_update)
        if let Some(lw) = self.common.layout_window.as_mut() {
            lw.update_a11y_tree();
        }

        // Take the tree update and submit to OS
        let tree_update = self
            .common
            .layout_window
            .as_mut()
            .and_then(|lw| lw.a11y_manager.take_pending());
        if let Some(tree_update) = tree_update {
            adapter.update_tree(tree_update);
        }
    }

    /// Coalesces accessibility updates for once-per-turn delivery via [`after_turn::a11y_delivery`].
    #[cfg(feature = "a11y")]
    fn schedule_a11y_delivery(&mut self) {
        if self.accessibility_adapter.is_none() {
            return;
        }
        after_turn::a11y_delivery().request(core::ptr::addr_of_mut!(*self) as usize);
    }

    /// The parked accessibility work, now: a rebuild when the tree is
    /// dirty, the throttled rebuild after a scroll, then the one parked
    /// update to the adapter.
    #[cfg(feature = "a11y")]
    pub(crate) fn deliver_a11y_now(&mut self) {
        use super::common::event::PlatformWindow;
        if self.common.a11y_dirty {
            self.update_accessibility();
            self.common.a11y_dirty = false;
            return;
        }
        self.rebuild_a11y_after_scroll_if_due();
        if self.a11y_on_demand() {
            self.deliver_a11y_on_demand(false);
            return;
        }
        let pending = self
            .common
            .layout_window
            .as_mut()
            .and_then(|lw| lw.a11y_manager.take_pending());
        if let (Some(update), Some(adapter)) = (pending, self.accessibility_adapter.as_mut()) {
            adapter.update_tree(update);
        }
    }

    /// Whether this window builds its accessibility tree on demand (A10-19).
    #[cfg(feature = "a11y")]
    fn a11y_on_demand(&self) -> bool {
        self.common
            .layout_window
            .as_ref()
            .is_some_and(|lw| lw.a11y_manager.on_demand)
    }

    /// Marks an accessibility pass due and builds the tree inside `update_if_active` only when
    /// an assistive client is active.
    #[cfg(feature = "a11y")]
    fn deliver_a11y_on_demand(&mut self, note_pass: bool) {
        let (Some(adapter), Some(lw)) = (
            self.accessibility_adapter.as_mut(),
            self.common.layout_window.as_mut(),
        ) else {
            return;
        };
        if note_pass {
            // On demand this only notes that a pass is due.
            lw.update_a11y_tree();
        }
        if lw.a11y_update_pending() || adapter.awaiting_tree() {
            adapter.update_tree_on_demand(|full| lw.a11y_update_on_demand(full));
        }
    }

    /// Polls accessibility actions and dispatches them through `PlatformWindow::dispatch_accessibility_actions`.
    #[cfg(feature = "a11y")]
    pub fn process_accessibility_actions(&mut self) {
        let actions = self.poll_accessibility_actions();
        if actions.is_empty() {
            return;
        }

        // Dispatch actions via shared `PlatformWindow::dispatch_accessibility_actions`.
        use crate::desktop::shell2::common::event::PlatformWindow as _;
        self.dispatch_accessibility_actions(actions);
        self.request_redraw();
    }

    /// Polls pending accessibility action requests from the `accesskit` queue.
    #[cfg(feature = "a11y")]
    pub fn poll_accessibility_actions(
        &mut self,
    ) -> Vec<(
        DomId,
        azul_core::dom::NodeId,
        azul_core::dom::AccessibilityAction,
    )> {
        let adapter = match self.accessibility_adapter.as_ref() {
            Some(a) => a,
            None => return Vec::new(),
        };

        let mut actions = Vec::new();
        while let Some(action) = adapter.poll_action() {
            actions.push(action);
        }
        actions
    }

    /// Returns the frame of the window in screen coordinates.
    fn get_window_frame(&self) -> NSRect {
        self.window.frame()
    }

    /// Returns the DPI scale factor for the window.
    fn get_backing_scale_factor(&self) -> f64 {
        self.window.backingScaleFactor()
    }
}

/// [`after_turn::a11y_delivery`]'s hand-over: the window at `token` (a
/// `MacOSWindow` address) delivers its parked accessibility work, if it is
/// still open.
#[cfg(feature = "a11y")]
fn deliver_parked_a11y(token: usize) {
    let window = token as *mut MacOSWindow;
    if registry::get_all_window_ptrs().contains(&window) {
        // SAFETY: a registered window is alive, and this runs on the main
        // thread at the start of a run-loop turn, where no other borrow of
        // it is live (the vsync tick's precedent).
        unsafe { (*window).deliver_a11y_now() };
    }
}

/// No-op when the `a11y` feature is disabled.
#[cfg(not(feature = "a11y"))]
fn deliver_parked_a11y(_token: usize) {}

/// Resolves a parent window's content-area top-left in global top-down points (primary screen
/// origin) from its live `NSWindow` frame via `contentRectForFrameRect`, or `None` if no parent.
fn resolve_macos_parent_content_origin(parent_window_id: u64) -> Option<(f64, f64)> {
    if parent_window_id == 0 {
        return None;
    }
    let primary_height = primary_screen_height()?;
    unsafe {
        let wptr =
            registry::get_window(parent_window_id as usize as *mut objc2::runtime::AnyObject)?;
        let parent = &(*wptr).window;
        let content = parent.contentRectForFrameRect(parent.frame());
        let top_left_y = primary_height - (content.origin.y + content.size.height);
        Some((content.origin.x, top_left_y))
    }
}

fn position_window_on_monitor(
    window: &Retained<NSWindow>,
    monitor_id: azul_core::window::MonitorId,
    position: WindowPosition,
    size: WindowSize,
    parent_window_id: u64,
    mtm: MainThreadMarker,
) {
    use azul_core::window::WindowPosition;
    use objc2_app_kit::NSScreen;

    use crate::desktop::display::get_monitors;

    // Get all available monitors
    let monitors = get_monitors();
    if monitors.is_empty() {
        unsafe {
            window.center();
        }
        return; // No monitors available, use default centering
    }

    // Get all NSScreens
    let screens = unsafe { NSScreen::screens(mtm) };
    if screens.is_empty() {
        unsafe {
            window.center();
        }
        return;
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

    // Find matching NSScreen by bounds
    let target_screen = unsafe {
        screens
            .iter()
            .find(|screen| {
                let frame = screen.frame();
                (frame.origin.x as isize - target_monitor.position.x).abs() < 10
                    && (frame.origin.y as isize - target_monitor.position.y).abs() < 10
            })
            .unwrap_or_else(|| screens.objectAtIndex(0))
    };

    // Calculate window position
    let screen_frame = unsafe { target_screen.frame() };
    let window_frame = unsafe { window.frame() };

    let (x, y) = match position {
        WindowPosition::Initialized(pos) => {
            // `Initialized` is global top-down coordinates; convert to AppKit bottom-left anchored
            // to the primary screen height.
            primary_screen_height().map_or((f64::from(pos.x), f64::from(pos.y)), |primary_height| {
                (
                    f64::from(pos.x),
                    primary_height - f64::from(pos.y) - window_frame.size.height,
                )
            })
        }
        WindowPosition::Uninitialized => {
            // No explicit position: the middle of what the menu bar and the Dock leave of the monitor
            let usable = target_screen.visibleFrame();
            (
                usable.origin.x + (usable.size.width - window_frame.size.width) / 2.0,
                usable.origin.y + (usable.size.height - window_frame.size.height) / 2.0,
            )
        }
        WindowPosition::RelativeToParentWindow(offset) => {
            // Convert parent content top-left + offset to AppKit bottom-left coordinates using primary screen height.
            match (
                resolve_macos_parent_content_origin(parent_window_id),
                primary_screen_height(),
            ) {
                (Some((cx, cy)), Some(primary_height)) => {
                    let top_left_y = cy + f64::from(offset.y);
                    // The content's height: a parent's offset is the top of the content.
                    let content_height = unsafe { window.contentRectForFrameRect(window_frame) }
                        .size
                        .height;
                    (
                        cx + f64::from(offset.x),
                        primary_height - top_left_y - content_height,
                    )
                }
                _ => (
                    screen_frame.origin.x + f64::from(offset.x),
                    screen_frame.origin.y + f64::from(offset.y),
                ),
            }
        }
    };

    // Set window frame with new position
    use objc2_foundation::NSRect;
    let new_frame = NSRect {
        origin: NSPoint { x, y },
        size: window_frame.size,
    };

    unsafe {
        window.setFrame_display(new_frame, false);
    }
}

// IME Position Management

impl MacOSWindow {
    /// Records `ime_position` in window state; AppKit queries it lazily via `firstRectForCharacterRange:`.
    pub fn sync_ime_position_to_os(&self) {
        use azul_core::window::ImePosition;

        // On macOS, no explicit API call needed
        // The system will call firstRectForCharacterRange: when it needs
        // the IME candidate window position, and we return ime_position there

        // However, we can invalidate the marked text to trigger a refresh
        // if we want to force the IME window to update immediately
        if matches!(
            self.common.current_window_state().ime_position,
            ImePosition::Initialized(_)
        ) {
            // TODO: Could call invalidateMarkable or similar if needed
            // For now, passive approach is sufficient
        }
    }
}

/// Human-readable name for an `NSEventType` raw value (for raw-event tracing).
fn macos_event_name(t: usize) -> &'static str {
    match t {
        1 => "LeftMouseDown",
        2 => "LeftMouseUp",
        3 => "RightMouseDown",
        4 => "RightMouseUp",
        5 => "MouseMoved",
        6 => "LeftMouseDragged",
        7 => "RightMouseDragged",
        8 => "MouseEntered",
        9 => "MouseExited",
        10 => "KeyDown",
        11 => "KeyUp",
        12 => "FlagsChanged",
        13 => "AppKitDefined",
        14 => "SystemDefined",
        15 => "ApplicationDefined",
        16 => "Periodic",
        17 => "CursorUpdate",
        22 => "ScrollWheel",
        23 => "TabletPoint",
        24 => "TabletProximity",
        25 => "OtherMouseDown",
        26 => "OtherMouseUp",
        27 => "OtherMouseDragged",
        _ => "Other",
    }
}

#[cfg(test)]
mod objc_class_registration_tests {
    /// Forces registration of `GLView`, `CPUView`, and `WindowDelegate` so duplicate selector
    /// declarations in `define_class!` abort during unit tests instead of only at runtime.
    #[test]
    fn objc_view_classes_register_without_abort() {
        use objc2::ClassType;
        let _ = super::GLView::class();
        let _ = super::CPUView::class();
        let _ = super::WindowDelegate::class();
    }

    /// Verifies that both `GLView` and `CPUView` declare every routed mouse responder selector.
    #[test]
    fn objc_view_classes_declare_every_routed_mouse_selector() {
        use objc2::{sel, ClassType};

        let selectors = [
            sel!(mouseDown:),
            sel!(mouseUp:),
            sel!(mouseDragged:),
            sel!(rightMouseDown:),
            sel!(rightMouseUp:),
            sel!(rightMouseDragged:),
            sel!(otherMouseDown:),
            sel!(otherMouseUp:),
            sel!(otherMouseDragged:),
            sel!(scrollWheel:),
            // Invoked via `performSelector:afterDelay:` to present parked context menus outside borrows.
            sel!(presentPendingMenu:),
            sel!(tickTimers:),
        ];

        for (name, class) in [
            ("GLView", super::GLView::class()),
            ("CPUView", super::CPUView::class()),
        ] {
            // Inspect `instance_methods()` directly (`class_getInstanceMethod` would match inherited
            // `NSResponder` stubs even when a class fails to override them).
            let declared: Vec<_> = class
                .instance_methods()
                .iter()
                .map(|method| method.name())
                .collect();
            for selector in selectors {
                assert!(
                    declared.contains(&selector),
                    "{name} does not declare {selector:?}"
                );
            }
        }
    }

    /// Verifies both render views declare `isOpaque` directly so non-opaque materials composite alpha.
    #[test]
    fn both_render_views_say_for_themselves_whether_they_are_opaque() {
        use objc2::{sel, ClassType};

        for (name, class) in [
            ("GLView", super::GLView::class()),
            ("CPUView", super::CPUView::class()),
        ] {
            let declared: Vec<_> = class
                .instance_methods()
                .iter()
                .map(|method| method.name())
                .collect();
            assert!(
                declared.contains(&sel!(isOpaque)),
                "{name} inherits isOpaque instead of answering it"
            );
            assert!(
                declared.contains(&sel!(mouseDownCanMoveWindow)),
                "{name} lets AppKit decide which press moves the window"
            );
        }
    }

    /// Verifies `AppDelegate` declares `applicationShouldTerminate:` so Cmd+Q checks window close guards.
    #[test]
    fn a_quit_asks_the_app_delegate_before_the_app_ends() {
        use objc2::{sel, ClassType};

        let declared: Vec<_> = super::AppDelegate::class()
            .instance_methods()
            .iter()
            .map(|method| method.name())
            .collect();
        assert!(
            declared.contains(&sel!(applicationShouldTerminate:)),
            "the app delegate does not answer applicationShouldTerminate:"
        );
    }
}

/// Triggers trackpad haptic feedback via `NSHapticFeedbackManager` (no-op for gamepad/pen targets).
///
/// Maps engine patterns onto `Generic`/`Alignment`/`LevelChange`, ignores unsupported `intensity`,
/// and uses `msg_send!` to avoid an extra `objc2-app-kit` feature dependency.
pub fn play_haptic(request: &azul_core::haptics::HapticRequest) {
    use azul_core::haptics::{HapticPattern, HapticTarget};

    // Only the trackpad exists here. Anything else is silently ignored, which
    // is the documented contract on `HapticTarget`.
    if request.target != HapticTarget::System {
        return;
    }

    // NSHapticFeedbackPattern
    const GENERIC: isize = 0;
    const ALIGNMENT: isize = 1;
    const LEVEL_CHANGE: isize = 2;
    // Use `Now` (`1`) because drain runs at pass end and `DrawCompleted` skips non-redraw passes.
    const PERFORM_NOW: usize = 1;

    let pattern = match request.pattern {
        // The lightest tap the hardware has.
        HapticPattern::Selection
        | HapticPattern::ImpactLight
        | HapticPattern::ImpactSoft
        | HapticPattern::KeyPress
        | HapticPattern::KeyRelease
        | HapticPattern::TextHandleMove
        | HapticPattern::GestureStart
        | HapticPattern::GestureEnd
        | HapticPattern::Rise
        | HapticPattern::Fall
        | HapticPattern::Spin => ALIGNMENT,
        // The middle weight — a discrete thing committed.
        HapticPattern::ImpactMedium
        | HapticPattern::ImpactRigid
        | HapticPattern::Success
        | HapticPattern::LongPress
        | HapticPattern::ContextClick => LEVEL_CHANGE,
        // The heaviest the API offers.
        HapticPattern::ImpactHeavy | HapticPattern::Warning | HapticPattern::Error => GENERIC,
    };

    unsafe {
        let performer: *mut objc2::runtime::AnyObject =
            msg_send![objc2::class!(NSHapticFeedbackManager), defaultPerformer];
        if performer.is_null() {
            // No Force Touch trackpad on this Mac.
            return;
        }
        let _: () = msg_send![
            performer,
            performFeedbackPattern: pattern,
            performanceTime: PERFORM_NOW
        ];
    }
}

#[cfg(test)]
mod audit_a10_tests {
    //! Offscreen unit tests for `CPUView` coordinate flips, partial presents, and buffer sizing.

    use objc2_app_kit::{NSColorSpace, NSGraphicsContext};

    use super::*;

    /// Verifies `present_rect_in_view_points` flips Y to bottom-left points at 1x and 2x scale.
    #[test]
    fn a_present_rect_is_invalidated_flipped_and_in_points() {
        assert_eq!(
            present_rect_in_view_points((1267, 20, 13, 1402), 1440, 1.0),
            (1267.0, 18.0, 13.0, 1402.0)
        );
        assert_eq!(
            present_rect_in_view_points((2534, 40, 26, 2804), 2880, 2.0),
            (1267.0, 18.0, 13.0, 1402.0)
        );
        // An odd pixel rect at 2x is a half-point rect, still exact.
        assert_eq!(
            present_rect_in_view_points((2535, 41, 25, 2803), 2880, 2.0),
            (1267.5, 18.0, 12.5, 1401.5)
        );
        // The whole buffer is the whole view.
        assert_eq!(
            present_rect_in_view_points((0, 0, 2560, 2880), 2880, 2.0),
            (0.0, 0.0, 1280.0, 1440.0)
        );
    }

    /// Verifies `dirty_rows_to_copy` and `bitmap_source_rect` round-trip invalidated rects at 1x and 2x scale.
    #[test]
    fn the_rows_drawn_are_the_rows_invalidated() {
        for (rect, (fb_w, fb_h), scale) in [
            ((1267_u32, 20_u32, 13_u32, 1402_u32), (1280_usize, 1440_usize), 1.0_f64),
            ((2534, 40, 26, 2804), (2560, 2880), 2.0),
            ((0, 0, 1, 1), (2560, 2880), 2.0),
            ((2559, 2879, 1, 1), (2560, 2880), 2.0),
            ((2535, 41, 25, 2803), (2560, 2880), 2.0),
            ((0, 0, 2560, 2880), (2560, 2880), 2.0),
        ] {
            let (x, y, w, h) = present_rect_in_view_points(rect, fb_h, scale);
            // What `convertRectToBacking:` does to the dirty rect.
            let dirty_px = (x * scale, y * scale, w * scale, h * scale);
            let span = dirty_rows_to_copy(false, dirty_px, fb_w, fb_h);
            let (rx, ry, rw, rh) = rect;
            assert_eq!(
                span,
                (
                    rx as usize,
                    (rx + rw) as usize,
                    ry as usize,
                    (ry + rh) as usize
                ),
                "{rect:?} at {scale}x"
            );
            // And the bitmap's part that is drawn is that span, flipped back.
            assert_eq!(bitmap_source_rect(span, fb_h), dirty_px, "{rect:?} at {scale}x");
        }
        assert_eq!(
            dirty_rows_to_copy(false, (1267.0, 18.0, 13.0, 1402.0), 1280, 1440),
            (1267, 1280, 20, 1422)
        );
        assert_eq!(
            bitmap_source_rect((1267, 1280, 20, 1422), 1440),
            (1267.0, 18.0, 13.0, 1402.0)
        );
        assert_eq!(
            dirty_rows_to_copy(false, (2534.0, 36.0, 26.0, 2804.0), 2560, 2880),
            (2534, 2560, 40, 2844)
        );
    }

    /// Verifies outward-rounded AppKit dirty rects cover a superset of the original damage rows.
    #[test]
    fn a_dirty_rect_rounded_outward_by_appkit_still_covers_the_damage() {
        // (2535, 41, 25, 2803) px at 2x = (1267.5, 18, 12.5, 1401.5) pt,
        // rounded outward to whole points: (1267, 18, 13, 1402) pt.
        let span = dirty_rows_to_copy(false, (2534.0, 36.0, 26.0, 2804.0), 2560, 2880);
        let (x0, x1, y0, y1) = span;
        assert!(x0 <= 2535 && x1 >= 2560 && y0 <= 41 && y1 >= 2844, "{span:?}");
    }

    /// Verifies `cpu_view_framebuffer_size` matches `frame_size_px` (`ceil(points * scale)` in `f32`).
    #[test]
    fn the_views_framebuffer_is_the_size_of_the_renderers_frame() {
        use azul_layout::window::present_geometry::frame_size_px;
        assert_eq!(cpu_view_framebuffer_size((1280.0, 1440.0), 1.0), (1280, 1440));
        assert_eq!(cpu_view_framebuffer_size((1280.0, 1440.0), 2.0), (2560, 2880));
        assert_eq!(cpu_view_framebuffer_size((1280.5, 720.5), 2.0), (2561, 1441));
        assert_eq!(cpu_view_framebuffer_size((1280.3, 720.0), 2.0), (2561, 1440));
        for bounds in [(1280.3_f64, 719.9_f64), (1.0, 1.0), (2559.999_999_9, 1440.000_000_1)] {
            for scale in [1.0_f64, 2.0] {
                let (w, h) = frame_size_px(bounds.0 as f32, bounds.1 as f32, scale as f32);
                assert_eq!(
                    cpu_view_framebuffer_size(bounds, scale),
                    (w as usize, h as usize),
                    "{bounds:?} at {scale}x"
                );
            }
        }
    }

    /// An sRGB surface AppKit can draw into, `width` x `height`, every pixel
    /// `fill`: the stand-in for the view's backing store.
    fn surface(width: usize, height: usize, fill: [u8; 4]) -> Retained<NSBitmapImageRep> {
        let plain = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                width as isize,
                height as isize,
                8,
                4,
                true,
                false,
                ns_string!("NSDeviceRGBColorSpace"),
                (width * 4) as isize,
                32,
            )
        }
        .expect("a bitmap");
        let surface = plain
            .bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())
            .expect("an RGB bitmap takes the sRGB colour space");
        let data = surface.bitmapData();
        assert!(!data.is_null(), "the surface has a pixel buffer");
        let stride = surface.bytesPerRow() as usize;
        for row in 0..height {
            for x in 0..width {
                // SAFETY: `row < height` rows of `stride >= width * 4` bytes.
                unsafe {
                    std::ptr::copy_nonoverlapping(fill.as_ptr(), data.add(row * stride + x * 4), 4);
                }
            }
        }
        surface
    }

    /// The pixel of `surface` in column `x` of the row `row` from the TOP.
    fn pixel(surface: &NSBitmapImageRep, x: usize, row: usize) -> [u8; 3] {
        let data = surface.bitmapData();
        let stride = surface.bytesPerRow() as usize;
        let mut px = [0_u8; 4];
        // SAFETY: the callers stay inside the surface.
        unsafe { std::ptr::copy_nonoverlapping(data.add(row * stride + x * 4), px.as_mut_ptr(), 4) };
        [px[0], px[1], px[2]]
    }

    /// Generates distinct test pixel colors by column `x` and top-down `row`.
    fn frame_pixel(x: usize, row: usize) -> [u8; 4] {
        [20 + 25 * x as u8, 20 + 35 * row as u8, 90, 255]
    }

    /// Verifies `draw_framebuffer_span` blits only the requested dirty region into an offscreen bitmap context.
    #[test]
    fn appkit_shows_the_copied_rows_where_the_frame_has_them() {
        const W: usize = 8;
        const H: usize = 6;
        const FILL: [u8; 4] = [3, 5, 7, 255];
        let mut frame = vec![0_u8; W * H * 4];
        for row in 0..H {
            for x in 0..W {
                frame[(row * W + x) * 4..][..4].copy_from_slice(&frame_pixel(x, row));
            }
        }
        let bitmap = color_space::cpu_frame_bitmap(W, H).expect("the view's bitmap");
        let target = surface(W, H, FILL);

        let dirty = (2.0, 1.0, 3.0, 2.0);
        let span = dirty_rows_to_copy(false, dirty, W, H);
        assert_eq!(span, (2, 5, 3, 5), "columns 2..5, rows 3..5 from the top");
        let (fx, fy, fw, fh) = bitmap_source_rect(span, H);
        assert_eq!((fx, fy, fw, fh), dirty);
        let from = NSRect::new(NSPoint::new(fx, fy), NSSize::new(fw, fh));

        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&target)
            .expect("a graphics context on the surface");
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        // One point is one pixel in a bitmap context: the destination is the
        // source rect, as it is in a view at scale 1.
        let drawn = unsafe { draw_framebuffer_span(&bitmap, &frame, W, H, span, from, from) };
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        assert!(drawn, "AppKit drew the span");

        for row in 0..H {
            for x in 0..W {
                let inside = (2..5).contains(&x) && (3..5).contains(&row);
                let want = if inside { frame_pixel(x, row) } else { FILL };
                let got = pixel(&target, x, row);
                assert!(
                    got.iter().zip(&want[..3]).all(|(a, b)| a.abs_diff(*b) <= 2),
                    "column {x}, row {row} from the top: {got:?}, expected {:?} ({})",
                    &want[..3],
                    if inside { "the frame's pixel" } else { "untouched" }
                );
            }
        }
    }

    /// Verifies `release_plan` across hidden, memory-warning, critical-pressure, and `keep = true` cases.
    #[test]
    fn a_window_gives_back_its_regenerable_memory_when_hidden_or_under_pressure() {
        let everything = ReleasePlan {
            compositor: true,
            glyph_generation: true,
            staging_bitmap: true,
            webrender_caches: true,
            free_pages: true,
        };
        assert_eq!(release_plan(MemoryRelease::NotShown, false), everything);
        assert_eq!(
            release_plan(MemoryRelease::PressureWarn, false),
            ReleasePlan { webrender_caches: false, ..everything }
        );
        assert_eq!(release_plan(MemoryRelease::PressureCritical, false), everything);
        let nothing = ReleasePlan {
            compositor: false,
            glyph_generation: false,
            staging_bitmap: false,
            webrender_caches: false,
            free_pages: false,
        };
        for reason in [
            MemoryRelease::NotShown,
            MemoryRelease::PressureWarn,
            MemoryRelease::PressureCritical,
        ] {
            assert_eq!(release_plan(reason, true), nothing, "AZ_KEEP_CACHES_MINIMIZED=1: {reason:?}");
        }
    }

    /// A10-26. The dispatch source reports the pressure level as flags:
    /// warning 0x02, critical 0x04 (normal, 0x01, is not asked for).
    #[test]
    fn a_memory_pressure_event_names_its_release() {
        assert_eq!(memory_release_for_pressure(0x02), Some(MemoryRelease::PressureWarn));
        assert_eq!(memory_release_for_pressure(0x04), Some(MemoryRelease::PressureCritical));
        assert_eq!(memory_release_for_pressure(0x06), Some(MemoryRelease::PressureCritical));
        assert_eq!(memory_release_for_pressure(0x01), None);
        assert_eq!(memory_release_for_pressure(0), None);
    }

    /// Verifies accessibility defaults to on-demand and switches to eager when `AZ_A11Y_EAGER=1` or debug/E2E is active.
    #[cfg(feature = "a11y")]
    #[test]
    fn the_accessibility_tree_is_eager_only_when_asked_for_or_read_by_a_debug_reader() {
        assert!(!a11y_eager_for(None, false), "the default: on demand");
        assert!(a11y_eager_for(Some("1"), false));
        assert!(!a11y_eager_for(Some("0"), false));
        assert!(!a11y_eager_for(Some(""), false));
        assert!(a11y_eager_for(None, true), "an E2E script reads the tree itself");
    }

    /// The switch of the CPU present: words of `AZ_CPU_PRESENT`.
    #[test]
    fn the_cpu_present_switch_is_a_list_of_words() {
        assert_eq!(parse_cpu_present_options(""), CpuPresentOptions::default());
        assert_eq!(
            CpuPresentOptions::default(),
            CpuPresentOptions { cgimage: true, twice: false, layer: false },
            "the defaults: straight from the framebuffer, each frame presented once, no layer"
        );
        assert_eq!(
            parse_cpu_present_options("bitmap"),
            CpuPresentOptions { cgimage: false, twice: false, layer: false }
        );
        assert_eq!(
            parse_cpu_present_options(" twice , bitmap,nonsense"),
            CpuPresentOptions { cgimage: false, twice: true, layer: false }
        );
        assert_eq!(parse_cpu_present_options("bitmap,cgimage").cgimage, true);
        assert_eq!(
            parse_cpu_present_options("layer"),
            CpuPresentOptions { cgimage: true, twice: false, layer: true },
            "the layer present is a word of its own; the frame is still presented from the framebuffer"
        );
    }

    /// Verifies `view_frame_buffers` retains 1 buffer in default `cgimage` mode vs. 2 in `bitmap` mode.
    #[test]
    fn the_cpu_view_keeps_the_frame_once() {
        assert_eq!(view_frame_buffers(CpuPresentOptions::default()), 1);
        assert_eq!(view_frame_buffers(parse_cpu_present_options("bitmap")), 2);
        let frame_bytes = 2940_usize * 1912 * 4;
        assert_eq!(frame_bytes, 22_485_120);
        // The view's buffers plus AppKit's backing store.
        assert_eq!((view_frame_buffers(CpuPresentOptions::default()) + 1) * frame_bytes, 44_970_240);
        assert_eq!((view_frame_buffers(parse_cpu_present_options("bitmap")) + 1) * frame_bytes, 67_455_360);
    }

    /// Verifies `rects_left_to_invalidate` skips rects wholly covered by an active `drawRect:` span.
    #[test]
    fn a_frame_rendered_inside_draw_rect_is_presented_once() {
        let strip = (2914_u32, 76_u32, 26_u32, 1800_u32);
        let clip = (100, 76, 2840, 1800);
        let whole_view = [(0_usize, 2940_usize, 0_usize, 1912_usize)];
        assert_eq!(rects_left_to_invalidate(&[strip, clip], &whole_view), Vec::new());
        assert_eq!(rects_left_to_invalidate(&[strip, clip], &[]), vec![strip, clip]);
        // AppKit asked for the sidebar only: the map's rects are not drawn by
        // this pass and stay marked.
        let sidebar = [(0_usize, 100_usize, 0_usize, 1912_usize)];
        assert_eq!(rects_left_to_invalidate(&[strip, clip], &sidebar), vec![strip, clip]);
        // A rect that sticks out of what is being drawn by one pixel stays.
        let almost = [(100_usize, 2939_usize, 76_usize, 1876_usize)];
        assert_eq!(rects_left_to_invalidate(&[strip, clip], &almost), vec![strip, clip]);
        // Covered only by two rects together: kept (the proven side).
        let halves = [(0_usize, 1500_usize, 0_usize, 1912_usize), (1500, 2940, 0, 1912)];
        assert_eq!(rects_left_to_invalidate(&[strip, clip], &halves), vec![clip]);
    }

    /// A10-13. What AppKit certainly draws of a rect being drawn is the
    /// pixels wholly inside it: a fractional rect is cut inward.
    #[test]
    fn the_span_inside_a_rect_being_drawn_is_cut_inward() {
        // A 100 x 80 frame; x 10.5..29.5, y 20.5..49.5 from the bottom:
        // columns 11..29, rows 80 - 49.5 = 30.5 -> 31 to 80 - 20.5 = 59.5 -> 59.
        assert_eq!(rows_inside_backing_rect((10.5, 20.5, 19.0, 29.0), 100, 80), (11, 29, 31, 59));
        assert_eq!(rows_inside_backing_rect((0.0, 0.0, 100.0, 80.0), 100, 80), (0, 100, 0, 80));
        // The outward span of the same rect contains the inward one.
        assert_eq!(dirty_rows_to_copy(false, (10.5, 20.5, 19.0, 29.0), 100, 80), (10, 30, 30, 60));
        let (x0, x1, y0, y1) = rows_inside_backing_rect((0.2, 0.2, 0.5, 0.5), 100, 80);
        assert!(x1 == x0 || y1 == y0, "no whole pixel inside");
        assert_eq!(rows_inside_backing_rect((0.0, 0.0, 0.0, 5.0), 100, 80), (0, 0, 0, 0));
    }

    /// What `drawRect:` did on a resize before A10-14: a new buffer, blank
    /// all over, the kept top-left part copied on top.
    fn resized_by_the_old_recipe(
        old: &[u8],
        (old_w, old_h): (usize, usize),
        (new_w, new_h): (usize, usize),
        keep: bool,
        blank: [u8; 4],
    ) -> Vec<u8> {
        let mut out = Vec::with_capacity(new_w * new_h * 4);
        for _ in 0..new_w * new_h {
            out.extend_from_slice(&blank);
        }
        if keep && old_w > 0 && old_h > 0 {
            let n = old_w.min(new_w) * 4;
            for row in 0..old_h.min(new_h) {
                out[row * new_w * 4..row * new_w * 4 + n]
                    .copy_from_slice(&old[row * old_w * 4..row * old_w * 4 + n]);
            }
        }
        out
    }

    /// Exhaustively verifies `resize_framebuffer` in-place row moves across all sizes up to 5 x 5.
    #[test]
    fn a_framebuffer_resized_in_place_is_the_one_the_old_recipe_made() {
        const BLANK: [u8; 4] = [9, 8, 7, 255];
        for old_w in 0..=5_usize {
            for old_h in 0..=5_usize {
                let mut old = Vec::new();
                for row in 0..old_h {
                    for x in 0..old_w {
                        old.extend_from_slice(&[10 + x as u8, 100 + row as u8, 3, 255]);
                    }
                }
                for new_w in 0..=5_usize {
                    for new_h in 0..=5_usize {
                        for keep in [true, false] {
                            let mut fb = old.clone();
                            resize_framebuffer(&mut fb, (old_w, old_h), (new_w, new_h), keep, BLANK);
                            assert_eq!(
                                fb,
                                resized_by_the_old_recipe(&old, (old_w, old_h), (new_w, new_h), keep, BLANK),
                                "{old_w}x{old_h} -> {new_w}x{new_h}, keep {keep}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Verifies `resize_framebuffer` performs zero reallocations while staying within prior capacity.
    #[test]
    fn a_resize_inside_the_buffers_capacity_allocates_nothing() {
        const BLANK: [u8; 4] = [0, 0, 0, 255];
        let mut fb = Vec::new();
        resize_framebuffer(&mut fb, (0, 0), (300, 200), false, BLANK);
        let (buffer, capacity) = (fb.as_ptr(), fb.capacity());
        let mut size = (300, 200);
        for next in [(250, 200), (250, 150), (300, 200), (280, 190), (300, 200)] {
            resize_framebuffer(&mut fb, size, next, true, BLANK);
            size = next;
            assert_eq!(fb.len(), next.0 * next.1 * 4);
            assert_eq!((fb.as_ptr(), fb.capacity()), (buffer, capacity), "reallocated at {next:?}");
        }
    }

    /// Verifies `bitmap_size_to_allocate` rounds up in 256 px steps and shrinks when area drops below half.
    #[test]
    fn a_live_resize_makes_a_bitmap_every_256_pixels() {
        let mut have = None;
        let mut made = Vec::new();
        for width in 1000..=1300_usize {
            if let Some(size) = bitmap_size_to_allocate(width, 800, have) {
                made.push(size);
                have = Some(size);
            }
            let (w, h) = have.expect("a bitmap");
            assert!(w >= width && h >= 800, "the frame fits its bitmap");
        }
        assert_eq!(made, vec![(1024, 1024), (1280, 1024), (1536, 1024)]);
        // Back to a small window: the large bitmap is let go.
        assert_eq!(bitmap_size_to_allocate(600, 400, have), Some((768, 512)));
        // The user's display: 2940 x 1912 px in a 3072 x 2048 bitmap.
        assert_eq!(bitmap_size_to_allocate(2940, 1912, None), Some((3072, 2048)));
        assert_eq!(bitmap_size_to_allocate(2940, 1912, Some((3072, 2048))), None);
        assert_eq!(bitmap_size_to_allocate(0, 0, None), Some((256, 256)));
    }

    /// Verifies `draw_framebuffer_span` reads top rows correctly when the staging bitmap is larger than the frame.
    #[test]
    fn appkit_shows_the_rows_of_a_frame_smaller_than_its_bitmap() {
        const W: usize = 8;
        const H: usize = 6;
        const FILL: [u8; 4] = [3, 5, 7, 255];
        let mut frame = vec![0_u8; W * H * 4];
        for row in 0..H {
            for x in 0..W {
                frame[(row * W + x) * 4..][..4].copy_from_slice(&frame_pixel(x, row));
            }
        }
        let bitmap = color_space::cpu_frame_bitmap(16, 8).expect("the view's bitmap");
        let target = surface(W, H, FILL);
        let span = (2, 5, 3, 5);
        let (vx, vy, vw, vh) = bitmap_source_rect(span, H);
        assert_eq!((vx, vy, vw, vh), (2.0, 1.0, 3.0, 2.0));
        let (fx, fy, fw, fh) = bitmap_source_rect(span, 8);
        assert_eq!((fx, fy, fw, fh), (2.0, 3.0, 3.0, 2.0));
        let to = NSRect::new(NSPoint::new(vx, vy), NSSize::new(vw, vh));
        let from = NSRect::new(NSPoint::new(fx, fy), NSSize::new(fw, fh));

        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&target)
            .expect("a graphics context on the surface");
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        let drawn = unsafe { draw_framebuffer_span(&bitmap, &frame, W, H, span, from, to) };
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        assert!(drawn, "AppKit drew the span");
        for row in 0..H {
            for x in 0..W {
                let inside = (2..5).contains(&x) && (3..5).contains(&row);
                let want = if inside { frame_pixel(x, row) } else { FILL };
                let got = pixel(&target, x, row);
                assert!(
                    got.iter().zip(&want[..3]).all(|(a, b)| a.abs_diff(*b) <= 2),
                    "column {x}, row {row} from the top: {got:?}, expected {:?}",
                    &want[..3]
                );
            }
        }
    }

    /// Verifies `draw_framebuffer_span_cg` draws directly from memory into an offscreen bitmap context without retaining the provider.
    #[test]
    fn core_graphics_draws_the_span_straight_from_the_frame() {
        const W: usize = 8;
        const H: usize = 6;
        const FILL: [u8; 4] = [3, 5, 7, 255];
        let mut frame = vec![0_u8; W * H * 4];
        for row in 0..H {
            for x in 0..W {
                frame[(row * W + x) * 4..][..4].copy_from_slice(&frame_pixel(x, row));
            }
        }
        let target = surface(W, H, FILL);
        let span = dirty_rows_to_copy(false, (2.0, 1.0, 3.0, 2.0), W, H);
        assert_eq!(span, (2, 5, 3, 5));
        let (vx, vy, vw, vh) = bitmap_source_rect(span, H);
        let to = NSRect::new(NSPoint::new(vx, vy), NSSize::new(vw, vh));

        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&target)
            .expect("a graphics context on the surface");
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        let result = unsafe { draw_framebuffer_span_cg(&frame, W, H, span, to) };
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        assert_eq!(result, CgDraw::Drawn);
        for row in 0..H {
            for x in 0..W {
                let inside = (2..5).contains(&x) && (3..5).contains(&row);
                let want = if inside { frame_pixel(x, row) } else { FILL };
                let got = pixel(&target, x, row);
                assert!(
                    got.iter().zip(&want[..3]).all(|(a, b)| a.abs_diff(*b) <= 2),
                    "column {x}, row {row} from the top: {got:?}, expected {:?}",
                    &want[..3]
                );
            }
        }
        // Out-of-bounds spans or missing contexts return `NotDrawn` safely.
        unsafe {
            assert_eq!(draw_framebuffer_span_cg(&frame, W, H, (0, W + 1, 0, H), to), CgDraw::NotDrawn);
            assert_eq!(draw_framebuffer_span_cg(&frame[..8], W, H, span, to), CgDraw::NotDrawn);
        }
    }

    /// Verifies `cgimage` avoids row copies compared to the bitmap path (`2840 x 1800` clip = 20,448,000 bytes).
    #[test]
    fn a_pan_frame_copies_the_clip_through_the_bitmap_and_nothing_with_cgimage() {
        let clip = (100, 2940, 76, 1876);
        assert_eq!(present_copy_bytes(parse_cpu_present_options("bitmap"), clip), 20_448_000);
        assert_eq!(present_copy_bytes(CpuPresentOptions::default(), clip), 0);
    }

    /// Verifies `gpu_frame_damage` treats empty WebRender dirty rects as full paint and full present.
    #[test]
    fn a_rendered_gpu_frame_is_recorded_as_presented_in_full() {
        use crate::desktop::shell2::headless::FrameDamage;
        assert_eq!(gpu_frame_damage(&[]), (FrameDamage::Full, FrameDamage::Full));
        let tile = azul_core::geom::LogicalRect {
            origin: azul_core::geom::LogicalPosition { x: 10.0, y: 20.0 },
            size: azul_core::geom::LogicalSize {
                width: 256.0,
                height: 256.0,
            },
        };
        assert_eq!(
            gpu_frame_damage(&[tile]),
            (FrameDamage::Rects(vec![tile]), FrameDamage::Full)
        );
    }

    /// Verifies `draw_framebuffer_span` returns false for out-of-bounds spans or truncated framebuffers.
    #[test]
    fn a_span_outside_the_frame_is_not_presented() {
        const W: usize = 4;
        const H: usize = 4;
        let bitmap = color_space::cpu_frame_bitmap(W, H).expect("the view's bitmap");
        let frame = vec![9_u8; W * H * 4];
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(W as f64, H as f64));
        unsafe {
            // Rows 0..5 of a 4-row frame.
            assert!(!draw_framebuffer_span(&bitmap, &frame, W, H, (0, W, 0, H + 1), rect, rect));
            // Columns 0..5 of a 4-column frame.
            assert!(!draw_framebuffer_span(&bitmap, &frame, W, H, (0, W + 1, 0, H), rect, rect));
            // A framebuffer of 3 rows presented as 4.
            assert!(!draw_framebuffer_span(&bitmap, &frame[..W * 3 * 4], W, H, (0, W, 0, H), rect, rect));
            // A frame larger than the bitmap.
            let big = vec![9_u8; W * (H + 2) * 4];
            assert!(!draw_framebuffer_span(&bitmap, &big, W, H + 2, (0, W, 0, H + 2), rect, rect));
            // An empty span.
            assert!(!draw_framebuffer_span(&bitmap, &frame, W, H, (2, 2, 0, H), rect, rect));
        }
    }
}

#[cfg(test)]
#[path = "first_present_exit_test.rs"]
mod first_present_exit_test;

#[cfg(test)]
#[path = "a11y_first_layout_test.rs"]
mod a11y_first_layout_test;
