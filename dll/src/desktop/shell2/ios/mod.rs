//! iOS backend.
//!
//! Mirrors `shell2/android/mod.rs`: `IOSWindow` holds [`CommonWindowState`], [`CpuBackend`], and
//! native `UIWindow` / `UIViewController` / `UIView` handles, blitting CPU-rendered `AzulPixmap`
//! frames via `CGImage` + `CALayer.contents`.
//!
//! Type-checks without the iOS SDK (`objc` macros check against the `objc` crate); linking
//! against UIKit/Foundation happens in `dll/build.rs::configure_ios`.

use std::{
    cell::RefCell,
    ffi::c_void,
    ptr,
    sync::{Arc, Once},
};

use azul_core::{
    callbacks::RelayoutReason,
    gl::OptionGlContextPtr,
    hit_test::DocumentId,
    icon::SharedIconProvider,
    refany::RefAny,
    resources::{AppConfig, IdNamespace, ImageCache, RendererResources},
    window::{IOSHandle, RawWindowHandle},
};
use azul_layout::{
    window::{LayoutWindow, ScrollbarDragState},
    window_state::{FullWindowState, WindowCreateOptions},
};
use objc::{
    class,
    declare::ClassDecl,
    msg_send,
    runtime::{Class, Object, Protocol, Sel},
    sel, sel_impl, Encode, Encoding,
};
use objc_id::Id;
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use crate::{
    desktop::shell2::{
        android_core::slop::{Lift as SlopLift, Move as SlopMove, TapSlop},
        common::{
            debug_server::LogCategory,
            event::{self, CommonWindowState, HitTestNode, PlatformWindow},
            ios_logic::{edge_pan_goes_back, mouse_plan, CursorPlan, HitPlan, TouchPhase, UIKIT_GESTURES},
            WindowError,
        },
        headless::CpuBackend,
    },
    impl_platform_window_getters,
};

pub mod accessibility;
pub mod clipboard;
/// OpenGL ES (`OpenGLES.framework`, opened at run time) under the GPU path.
mod gl;
/// The GPU path of a window: the lifecycle machine's executor and the frame.
mod gpu;
/// The phone's language (`NSLocale.preferredLanguages`).
pub(crate) mod locale;
/// `Url::open`: the iOS hook of the core crate's opener (`UIApplication openURL:options:completionHandler:`).
mod open_url;
/// The user's accessibility and display settings, read from UIKit and its siblings.
mod preferences;
/// Stubs for macOS-only `SystemConfiguration` symbols referenced by `iroh` dependencies that are
/// unavailable on iOS (excluded on Mac Catalyst, which provides the real framework).
#[cfg(not(target_abi = "macabi"))]
mod system_configuration;
/// The system UI font (San Francisco): CoreText's AvailableFonts, which the font scan reads, does not hold it.
mod system_font;
/// The system's chrome around the render view (`AzulViewController`: status bar, home indicator, deferred edges) and the
/// display features (cutout, corners, bars, fingerprint sensor) the engine is told.
mod system_ui;
mod text_input;
/// A second window of the app: a view pushed over the first, the surface being one.
mod views;
/// `<webview>`: `WKWebView`s, `WebKit.framework` loaded at the first one.
mod webview;

use crate::{
    desktop::{
        shell2::common::gpu_lifecycle,
        wr_translate2::{AsyncHitTester, WrRenderApi},
    },
    log_debug, log_error, log_info, log_warn,
};

// Core Graphics geometry types (FFI-safe; `Encode` impls allow `msg_send!` without `core_graphics_sys`).

#[repr(C)]
#[derive(Debug, Default, Copy, Clone)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Default, Copy, Clone)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Default, Copy, Clone)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

// Objective-C type encodings for Core Graphics structs (objc 0.2 uses `fn encode()`).
unsafe impl Encode for CGPoint {
    fn encode() -> Encoding {
        unsafe { Encoding::from_str("{CGPoint=dd}") }
    }
}
unsafe impl Encode for CGSize {
    fn encode() -> Encoding {
        unsafe { Encoding::from_str("{CGSize=dd}") }
    }
}
unsafe impl Encode for CGRect {
    fn encode() -> Encoding {
        unsafe { Encoding::from_str("{CGRect={CGPoint=dd}{CGSize=dd}}") }
    }
}

// FFI bindings

#[link(name = "Foundation", kind = "framework")]
extern "C" {
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    /// `NSRunLoopCommonModes`: the default mode AND the tracking mode (and every other mode a
    /// run loop owner has put in the common set).
    static NSRunLoopCommonModes: *mut Object;
}

#[link(name = "UIKit", kind = "framework")]
extern "C" {
    fn UIApplicationMain(
        argc: i32,
        argv: *mut *mut u8,
        principalClassName: *mut Object,
        delegateClassName: *mut Object,
    ) -> i32;
    /// The exported constants (iOS 2+), linked rather than rebuilt from their conventional
    /// values: the notification of the keyboard's frame and the keys of its user info.
    static UIKeyboardWillChangeFrameNotification: *mut Object;
    static UIKeyboardFrameEndUserInfoKey: *mut Object;
    static UIKeyboardIsLocalUserInfoKey: *mut Object;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    /// `kCGColorSpaceSRGB`: the name of the sRGB space (`CFStringRef`, iOS 9+).
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut c_void;
    fn CGColorSpaceRelease(cs: *mut c_void);
    fn CGDataProviderCreateWithData(
        info: *mut c_void,
        data: *const u8,
        size: usize,
        release: Option<extern "C" fn(*mut c_void, *const u8, usize)>,
    ) -> *mut c_void;
    fn CGDataProviderRelease(p: *mut c_void);
    fn CGImageCreate(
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
        intent: u32,
    ) -> *mut c_void;
    fn CGImageRelease(img: *mut c_void);
}

const K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
const K_CG_BITMAP_BYTE_ORDER_DEFAULT: u32 = 0;
const K_CG_RENDERING_INTENT_DEFAULT: u32 = 0;

/// `CGDataProviderReleaseDataCallback` for frame pixel buffers passed to
/// `CGDataProviderCreateWithData` in [`display_layer`].
///
/// Core Graphics retains the provider until the next layer contents commit (asynchronous at
/// run-loop end), so the buffer is released here rather than when `display_layer` returns.
#[cfg(feature = "cpurender")]
extern "C" fn release_frame_pixels(_info: *mut c_void, data: *const u8, size: usize) {
    // Reconstitute the `Box<[u8]>` leaked in `display_layer` and return it to `FRAME_COPIES`.
    // SAFETY: `data`/`size` are exactly the pointer + length of the boxed
    // slice passed to CGDataProviderCreateWithData below; CG invokes this
    // callback exactly once, when the last retain on the provider is gone.
    let buffer = unsafe {
        Box::from_raw(core::ptr::slice_from_raw_parts_mut(
            data as *mut u8,
            size,
        ))
    };
    // Core Graphics may call this from any thread: the pool is behind a lock.
    if let Ok(mut pool) = FRAME_COPIES.lock() {
        pool.give_back(buffer);
    }
}

/// Reusable frame pixel buffers handed to Core Graphics to avoid per-frame allocations.
#[cfg(feature = "cpurender")]
static FRAME_COPIES: std::sync::Mutex<azul_layout::window::FrameBufferPool> =
    std::sync::Mutex::new(azul_layout::window::FrameBufferPool::new());

/// The window's rendered-frame count at the last `setContents:`, plus one;
/// 0 = no frame was handed to the layer yet (A10-11).
#[cfg(feature = "cpurender")]
static FRAMES_AT_LAST_PRESENT: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(0);

// Global window pointer for static `extern "C"` Objective-C callbacks.
// Set in `application:didFinishLaunchingWithOptions:` and cleared in `applicationWillTerminate:` (TODO).

static mut AZUL_IOS_WINDOW: *mut IOSWindow = ptr::null_mut();

/// Borrow the singleton AndroidWindow-style. None until `did_finish_launching`.
#[inline]
unsafe fn azul_ios_window<'a>() -> Option<&'a mut IOSWindow> {
    AZUL_IOS_WINDOW.as_mut()
}

/// How the screen's content stands (`UIInterfaceOrientation`, 1 to 4; 0 while there is no window): what the camera turns
/// its pictures to.
///
/// # Safety
/// Main thread only, as everything that asks UIKit.
pub(crate) unsafe fn interface_orientation() -> i64 {
    azul_ios_window().map_or(0, |window| {
        system_ui::interface_orientation_of((&*window.ui_view as *const Object) as *mut Object)
    })
}

/// Retained `CADisplayLink` driving [`display_tick`] (main-thread only).
/// Stored so background lifecycle hooks can pause it before the app is suspended.
static mut AZUL_IOS_DISPLAY_LINK: *mut Object = ptr::null_mut();

/// Pause / resume the render tick. No-op before `install_display_link`.
unsafe fn set_display_link_paused(paused: bool) {
    let link = AZUL_IOS_DISPLAY_LINK;
    if !link.is_null() {
        let _: () = msg_send![link, setPaused: paused];
    }
}

/// Requests a Core Animation `displayLayer:` pass on `view`'s layer.
///
/// Targets the `CALayer` directly because this view implements `displayLayer:` instead of `drawRect:`.
unsafe fn request_display(view: *mut Object) {
    if view.is_null() {
        return;
    }
    let layer: *mut Object = msg_send![view, layer];
    if !layer.is_null() {
        let _: () = msg_send![layer, setNeedsDisplay];
    }
}

// AzulView (UIView subclass)

extern "C" fn display_layer(_this: &Object, _cmd: Sel, layer: *mut Object) {
    // `CALayerDelegate::displayLayer:` entry point (instead of `drawRect:`, which would allocate a
    // backing store and overwrite manual `layer.contents` assignments on return).
    let window = match unsafe { azul_ios_window() } {
        Some(w) => w,
        None => return,
    };
    // A GPU window shows what its `CAEAGLLayer` shows; this view's own layer has no content to set, and the
    // frame is drawn by the display tick (`gpu_tick`), not inside Core Animation's display pass.
    if window.backend == RenderBackend::Gpu {
        return;
    }
    present_pending_frame(window, layer);
}

/// Renders or repaints any pending frame for `window` and assigns the resulting `CGImage` to `layer.contents`.
/// Invoked from both `displayLayer:` and the `CADisplayLink` tick on the main thread.
fn present_pending_frame(window: &mut IOSWindow, layer: *mut Object) {
    // `<webview>`s first: their reports (a delegate asked for this pass) may
    // ask for a rebuild or a repaint, which this pass then makes.
    window.pump_webviews_if_any();

    // Check relayout-only before full regeneration (matches macOS/Wayland/Android) so incremental
    // edits are not overwritten by a full `layout()` rebuild when both flags are raised.
    if window.common.take_relayout_only() {
        window.needs_rerender = true;
        let epoch = window.common.regen_epoch();
        window.common.clear_regeneration_unless_reraised(epoch);
    }

    if window.common.regeneration_pending() {
        // A relayout re-rasters on its way through, so any pending
        // repaint-only request is satisfied by it.
        window.needs_rerender = false;
        if let Err(e) = window.regenerate_layout() {
            log_error!(LogCategory::Layout, "[iOS] regenerate_layout: {}", e);
        }
    } else if window.needs_rerender {
        // Repaint only: the pixels changed (a11y focus, a scroll, a hover
        // restyle), the layout did not. No app callback, no solve.
        window.needs_rerender = false;
        window.rerender_cpu();
    }

    // Where this frame put the `<webview>`s, and the ops queued for them.
    let _ = crate::desktop::shell2::common::webview::sync(window);

    blit_last_frame(window, layer);
}

/// Hands the CPU renderer's last frame (`cpu_backend.last_frame`) to `layer` as its contents, unless that frame is the one already shown.
///
/// The end of [`present_pending_frame`], on its own for the GPU path's start: while the programs of the GPU renderer compile, the window shows
/// the CPU renderer's picture of the same layout (`IOSWindow::gpu_warm_up_tick`).
fn blit_last_frame(window: &mut IOSWindow, layer: *mut Object) {
    #[cfg(feature = "cpurender")]
    {
        // Hands QuartzCore an owned buffer copy because Core Animation reads provider bytes
        // asynchronously on commit while the next `render_frame` may overwrite `last_frame`.
        let pixmap = match window.cpu_backend.last_frame.as_ref() {
            Some(p) => p,
            None => return,
        };
        let (pw, ph) = (pixmap.width() as usize, pixmap.height() as usize);
        if pw == 0 || ph == 0 {
            return;
        }
        // Skip copying and blitting if no new frame was rendered since the last present.
        let frames_now = window
            .common
            .layout_window
            .as_ref()
            .map_or(0, |lw| lw.frame_timings().frame_count);
        let frames_at_last_present =
            match FRAMES_AT_LAST_PRESENT.load(core::sync::atomic::Ordering::Relaxed) {
                0 => None,
                n => Some(n - 1),
            };
        let layer_has_contents = unsafe {
            let contents: *mut Object = msg_send![layer, contents];
            !contents.is_null()
        };
        if layer_has_contents
            && azul_layout::window::present_geometry::frame_already_shown(
                frames_now,
                frames_at_last_present,
                window.cpu_backend.last_present_damage.is_none(),
            )
        {
            // Record presented frame count so subsequent idle ticks skip redundant blits.
            FRAMES_AT_LAST_PRESENT.store(
                frames_now.saturating_add(1),
                core::sync::atomic::Ordering::Relaxed,
            );
            return;
        }
        // Lease a copy buffer from `FRAME_COPIES` so the `CGDataProvider` owns its bytes until
        // `release_frame_pixels` runs after the async Core Animation commit.
        let len = pixmap.data().len();
        let mut owned: Box<[u8]> = match FRAME_COPIES.lock() {
            Ok(mut pool) => pool.take(len),
            Err(_) => vec![0_u8; len].into_boxed_slice(),
        };
        owned.copy_from_slice(pixmap.data());
        let data_ptr = Box::into_raw(owned) as *mut u8;
        unsafe {
            // Use sRGB (matching CPU renderer output) rather than a device color space (e.g., Display P3).
            let cs = {
                let srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
                if srgb.is_null() {
                    CGColorSpaceCreateDeviceRGB()
                } else {
                    srgb
                }
            };
            let provider = CGDataProviderCreateWithData(
                core::ptr::null_mut(),
                data_ptr,
                len,
                Some(release_frame_pixels),
            );
            if provider.is_null() {
                // CG never took ownership -- reclaim the copy ourselves.
                drop(Box::from_raw(core::ptr::slice_from_raw_parts_mut(
                    data_ptr, len,
                )));
                CGColorSpaceRelease(cs);
                return;
            }
            let image = CGImageCreate(
                pw,
                ph,
                8,
                32,
                pw * 4,
                cs,
                K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST | K_CG_BITMAP_BYTE_ORDER_DEFAULT,
                provider,
                core::ptr::null(),
                false,
                K_CG_RENDERING_INTENT_DEFAULT,
            );
            if !image.is_null() {
                let _: () = msg_send![layer, setContents: image];
                CGImageRelease(image);
                FRAMES_AT_LAST_PRESENT.store(
                    frames_now.saturating_add(1),
                    core::sync::atomic::Ordering::Relaxed,
                );
                if frames_at_last_present.is_none() {
                    log_info!(
                        LogCategory::Window,
                        "[iOS] the first frame is handed to the layer: {}x{} pixels",
                        pw,
                        ph
                    );
                }
                // the frame times of a scroll are measured here and in the GPU path's present alike
                window.present_log.note(None);
                // The first frame is handed to the layer: marks `first_present` once and prints the table
                // when the timeline is on (AZ_STARTUP=1); a test of a bool otherwise.
                window
                    .common
                    .app
                    .startup()
                    .mark_first_present(|| String::from("ios"));
            }
            CGDataProviderRelease(provider);
            CGColorSpaceRelease(cs);
        }
    }
    // `window` and `layer` are only touched on the cpurender path.
    #[cfg(not(feature = "cpurender"))]
    let _ = (&window, layer);
}

/// Shared body for the four UITouch responder selectors. `phase`
/// follows UIKit semantics:
///   0 = began    (left_down=true, update cursor)
///   1 = moved    (update cursor only)
///   2 = ended    (left_down=false)
///   3 = cancelled
fn handle_touch(this: &Object, touches: *mut Object, event: *mut Object, phase: u8) {
    use azul_core::{
        geom::LogicalPosition,
        window::{CursorPosition, TouchPoint, TouchPointVec},
    };

    let window = match unsafe { azul_ios_window() } {
        Some(w) => w,
        None => return,
    };

    // Iterate every `UITouch` in the `NSSet` (supporting multi-touch and Apple Pencil state).
    struct PencilSample {
        position: LogicalPosition,
        pressure: f32,
        x_tilt_deg: f32,
        y_tilt_deg: f32,
        /// Apple Pencil Pro barrel roll (radians), from `UITouch.rollAngle`
        /// (iOS 17.5+). `0.0` when the OS / pencil doesn't report it.
        barrel_roll_rad: f32,
    }
    let mut points: Vec<TouchPoint> = Vec::new();
    // Gather per-touch coalesced (in-between) and predicted samples alongside the main walk.
    let mut coalesced: Vec<TouchPoint> = Vec::new();
    let mut predicted: Vec<TouchPoint> = Vec::new();
    let mut pencil: Option<PencilSample> = None;
    // `UITouch.type` of every touch of the set (0 direct finger, 1 indirect, 2 pencil, 3 pointer): the touch slop
    // applies to a finger only.
    let mut touch_types: Vec<(u64, i64)> = Vec::new();
    // `UITouch.timestamp` of every touch of the set, ms.
    let mut touch_times: Vec<(u64, f64)> = Vec::new();
    // Where each finger was since the event before, oldest first: a busy main thread hears of several samples at once.
    let mut trail: Vec<(u64, f64, LogicalPosition)> = Vec::new();
    let this_ptr = this as *const Object as *mut Object;

    unsafe {
        // [touches allObjects] -> NSArray; iterate by index. NSSet has no
        // stable ordering but the order is deterministic *within* a
        // single call, which is what the consumer expects.
        let arr: *mut Object = msg_send![touches, allObjects];
        if !arr.is_null() {
            let count: usize = msg_send![arr, count];
            points.reserve(count);
            for i in 0..count {
                let touch: *mut Object = msg_send![arr, objectAtIndex: i];
                if touch.is_null() {
                    continue;
                }

                let p: CGPoint = msg_send![touch, locationInView: this_ptr];
                let touch_pos = LogicalPosition::new(p.x as f32, p.y as f32);

                // `UITouch` pointer address is stable across a touch sequence (began -> moved -> ended/cancelled).
                let id_u64 = touch as usize as u64;
                let touch_type: i64 = msg_send![touch, type];
                touch_types.push((id_u64, touch_type));
                // Seconds since the phone started: when the finger was there, not when the app came to read it.
                let seconds: f64 = msg_send![touch, timestamp];
                touch_times.push((id_u64, seconds * 1000.0));

                // Normalize pressure; devices without 3D Touch / Pencil report `maximumPossibleForce == 0` -> fallback 0.5.
                let force: f64 = msg_send![touch, force];
                let max_force: f64 = msg_send![touch, maximumPossibleForce];
                let normalized = if max_force > 0.0 {
                    (force / max_force).clamp(0.0, 1.0) as f32
                } else {
                    0.5
                };

                points.push(TouchPoint {
                    seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
                    id: id_u64,
                    position: touch_pos,
                    force: normalized,
                    // Contact geometry: 0.0 = not reported by this backend.
                    major: 0.0,
                    minor: 0.0,
                    orientation_rad: 0.0,
                    tool_type: azul_core::window::TouchToolType::Unknown,
                });

                // Coalesced/predicted arrays are UIEvent methods (nil on older iOS/simulator/unmoved touch);
                // drop the final coalesced sample since UIKit includes the current touch itself.
                if !event.is_null() {
                    let mut gather =
                        |sel_result: *mut Object, out: &mut Vec<TouchPoint>, drop_last: bool, mut trail: Option<&mut Vec<(u64, f64, LogicalPosition)>>| {
                            if sel_result.is_null() {
                                return;
                            }
                            let count: usize = msg_send![sel_result, count];
                            let keep = if drop_last {
                                count.saturating_sub(1)
                            } else {
                                count
                            };
                            for idx in 0..keep {
                                let t: *mut Object = msg_send![sel_result, objectAtIndex: idx];
                                if t.is_null() {
                                    continue;
                                }
                                let p: CGPoint = msg_send![t, locationInView: this_ptr];
                                if let Some(trail) = trail.as_deref_mut() {
                                    let seconds: f64 = msg_send![t, timestamp];
                                    trail.push((id_u64, seconds * 1000.0, LogicalPosition::new(p.x as f32, p.y as f32)));
                                }
                                let f: f64 = msg_send![t, force];
                                let maxf: f64 = msg_send![t, maximumPossibleForce];
                                out.push(TouchPoint {
                                    seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
                                    id: id_u64,
                                    position: LogicalPosition::new(p.x as f32, p.y as f32),
                                    force: if maxf > 0.0 { (f / maxf) as f32 } else { 0.5 },
                                    major: 0.0,
                                    minor: 0.0,
                                    orientation_rad: 0.0,
                                    tool_type: azul_core::window::TouchToolType::Unknown,
                                });
                            }
                        };
                    let c: *mut Object = msg_send![event, coalescedTouchesForTouch: touch];
                    gather(c, &mut coalesced, true, Some(&mut trail));
                    let pr: *mut Object = msg_send![event, predictedTouchesForTouch: touch];
                    gather(pr, &mut predicted, false, None);
                }

                // Pencil sample -- first stylus wins (Apple Pencil is
                // single-instance; you can't pair two of them).
                if pencil.is_none() {
                    if touch_type == 2 {
                        let altitude: f64 = msg_send![touch, altitudeAngle];
                        let azimuth: f64 = msg_send![touch, azimuthAngleInView: this_ptr];
                        let tilt_rad = (core::f64::consts::FRAC_PI_2 - altitude) as f32;
                        let orientation = azimuth as f32;
                        let (sin_o, cos_o) = orientation.sin_cos();
                        let tan_tilt = tilt_rad.tan();
                        let x_tilt_deg = (sin_o * tan_tilt).atan().to_degrees();
                        let y_tilt_deg = (-cos_o * tan_tilt).atan().to_degrees();
                        // Apple Pencil Pro barrel roll (iOS 17.5+). Guard
                        // with respondsToSelector so older iOS doesn't hit
                        // an unrecognized-selector trap.
                        let barrel_roll_rad: f32 = {
                            let responds: bool =
                                msg_send![touch, respondsToSelector: sel!(rollAngle)];
                            if responds {
                                let r: f64 = msg_send![touch, rollAngle];
                                r as f32
                            } else {
                                0.0
                            }
                        };
                        pencil = Some(PencilSample {
                            position: touch_pos,
                            pressure: normalized,
                            x_tilt_deg,
                            y_tilt_deg,
                            barrel_roll_rad,
                        });
                    }
                }
            }
        }
    }

    // Emulated mouse follows the primary touch by `UITouch` identity (born on `Began`,
    // never inherited by later fingers, released when it lifts). `pos` is `None` for non-primary moves.
    let position_of = |id: u64| points.iter().find(|p| p.id == id).map(|p| p.position);
    if phase == 0 {
        // Only the first finger of a group becomes primary (`ios_logic::primary_after_began`).
        let fingers_before = window.common.touch_state_mut().num_touches;
        let landed: Vec<u64> = points.iter().map(|p| p.id).collect();
        window.primary_touch_id = crate::desktop::shell2::common::ios_logic::primary_after_began(
            window.primary_touch_id,
            fingers_before,
            &landed,
        );
    }
    let primary_in_set = window
        .primary_touch_id
        .is_some_and(|id| position_of(id).is_some());
    let pos: Option<LogicalPosition> = window.primary_touch_id.and_then(position_of);

    // Touch slop (`android_core::slop`) and mouse plan (`ios_logic::mouse_plan`):
    // a finger acts as a tap candidate (holding pointer position without scrolling) until it moves
    // past the slop threshold; crossing it transitions to a pan. Cancelled touches release without
    // clicking; Apple Pencil and pointer events bypass slop.
    let primary_pos = pos.map(|p| (p.x, p.y));
    let touch_phase = match phase {
        0 => TouchPhase::Began,
        1 => TouchPhase::Moved,
        2 => TouchPhase::Ended,
        _ => TouchPhase::Cancelled,
    };
    let mut slop_move: Option<SlopMove> = None;
    let mut slop_lift: Option<SlopLift> = None;
    // The finger stopped a list that was still rolling.
    let mut caught = false;
    if primary_in_set {
        match phase {
            0 => {
                let applies = window
                    .primary_touch_id
                    .and_then(|id| touch_types.iter().find(|(touch, _)| *touch == id))
                    .is_none_or(|(_, kind)| *kind == 0);
                match primary_pos {
                    Some(at) => window.tap.down(applies, at, UIKIT_GESTURES.pan_threshold_points),
                    None => window.tap.cancel(),
                }
                caught = window.common.layout_window.as_mut().is_some_and(|lw| {
                    lw.scroll_manager
                        .catch_fling(azul_core::task::Instant::from(std::time::Instant::now()))
                }) && window.tap.caught_a_roll();
            }
            1 => slop_move = primary_pos.map(|at| window.tap.moved(at)),
            2 => slop_lift = Some(window.tap.up()),
            3 => window.tap.cancel(),
            _ => {}
        }
    }
    // It presses nothing (what is under it was flying past), and it takes the list along from its first move.
    let mouse_phase = if caught { TouchPhase::Cancelled } else { touch_phase };
    let plan = mouse_plan(mouse_phase, primary_in_set, slop_move, slop_lift);
    // Release active engine gesture/drag/scroll state when UIKit cancels the touch.
    if touch_phase == TouchPhase::Cancelled {
        if let Some(lw) = window.common.layout_window.as_mut() {
            lw.cancel_touch_gestures();
        }
    }

    // Snapshot previous state for the diff pipeline; mirrors Android.
    window.snapshot_window_state_baseline("ios.handle_touch");

    {
        // Update `TouchState` first so mouse emulation sees the remaining finger count;
        // `touchesEnded:`/`touchesCancelled:` report only the ending touches, not active ones.
        let remaining = {
            let ts = window.common.touch_state_mut();
            match phase {
                0 | 1 => {
                    // Began / moved -> merge by ID. Replace existing entries
                    // with the new sample; append new IDs.
                    let mut existing: Vec<TouchPoint> =
                        ts.touch_points.clone().into_library_owned_vec();
                    for new_point in &points {
                        if let Some(slot) = existing.iter_mut().find(|p| p.id == new_point.id) {
                            *slot = *new_point;
                        } else {
                            existing.push(*new_point);
                        }
                    }
                    ts.touch_points = TouchPointVec::from_vec(existing);
                    // Coalesced and predicted samples are per-frame; replace rather than append.
                    ts.coalesced_points = TouchPointVec::from_vec(coalesced.clone());
                    ts.predicted_points = TouchPointVec::from_vec(predicted.clone());
                }
                2 | 3 => {
                    // Ended / cancelled -> drop the reported IDs.
                    let drop_ids: Vec<u64> = points.iter().map(|p| p.id).collect();
                    let mut existing: Vec<TouchPoint> =
                        ts.touch_points.clone().into_library_owned_vec();
                    existing.retain(|p| !drop_ids.contains(&p.id));
                    ts.touch_points = TouchPointVec::from_vec(existing);
                    // A finished touch has no future, so a prediction that
                    // outlived it would draw a stroke past where the user
                    // lifted.
                    ts.coalesced_points = TouchPointVec::from_vec(Vec::new());
                    ts.predicted_points = TouchPointVec::from_vec(Vec::new());
                }
                _ => {}
            }
            ts.num_touches = ts.touch_points.len();
            ts.num_touches
        };

        let ms = window.common.mouse_state_mut();
        match plan.cursor {
            CursorPlan::Follow => {
                if let Some(p) = pos {
                    ms.cursor_position = CursorPosition::InWindow(p);
                }
            }
            // Hold pointer at tap landing coordinates regardless of sub-slop jitter.
            CursorPlan::At((x, y)) => {
                ms.cursor_position = CursorPosition::InWindow(LogicalPosition::new(x, y));
            }
            // The gesture ended without a click (a pan, or a cancelled gesture): the pointer leaves.
            CursorPlan::Leave => {
                if let CursorPosition::InWindow(p) = ms.cursor_position {
                    ms.cursor_position = CursorPosition::OutOfWindow(p);
                }
            }
            CursorPlan::Stay => {}
        }
        // Only the primary touch's `Began`/`Ended` toggles `left_down` (secondary fingers are ignored).
        if let Some(down) = plan.left_down {
            ms.left_down = down;
        }
        if (matches!(phase, 2 | 3) && primary_in_set) || remaining == 0 {
            window.primary_touch_id = None;
        }
    }

    match plan.hit {
        HitPlan::AtCursor => {
            let at = match plan.cursor {
                CursorPlan::At((x, y)) => Some(LogicalPosition::new(x, y)),
                _ => pos,
            };
            if let Some(p) = at {
                window.update_hit_test_at(p);
            }
        }
        // Clear hover chain when the pointer leaves (prevents release from clicking a stale node).
        HitPlan::Nowhere => {
            if let Some(lw) = window.common.layout_window.as_mut() {
                lw.hover_manager.push_hit_test(
                    azul_layout::managers::hover::InputPointId::Mouse,
                    azul_core::hit_test::FullHitTest::empty(None),
                );
            }
        }
        HitPlan::Keep => {}
    }

    // Touch scrolling (runs after `update_hit_test_at` so `record_scroll_from_hit_test` resolves the
    // target container from the current hit test).
    {
        use azul_core::task::Instant;
        use azul_layout::managers::{
            hover::InputPointId,
            scroll_state::{ScrollInputDevice, ScrollInputSource},
        };

        // `remaining` above is scoped to the touch-state block; read the
        // count fresh rather than widening that binding's scope.
        let fingers_left = window.common.touch_state_mut().num_touches;

        let time_of = |id: u64| touch_times.iter().find(|(touch, _)| *touch == id).map(|(_, ms)| *ms);
        let mut lift_speed = LogicalPosition::zero();

        // The pan has its OWN active finger (U2-a-iii), and unlike the mouse
        // pipe it transfers: when the panning finger lifts while another is
        // down, the remaining one carries on from where it is.
        let (delta, source) = match phase {
            // Began: anchor only. There is no delta on the first sample, and
            // a second finger neither restarts nor steals the pan.
            0 => {
                window.pan_speed.clear();
                if window.pan_touch_id.is_none() {
                    window.pan_touch_id = points.first().map(|p| p.id);
                    window.touch_pan_last = window.pan_touch_id.and_then(position_of);
                    if let (Some(ms), Some(p)) = (window.pan_touch_id.and_then(time_of), window.touch_pan_last) {
                        window.pan_speed.add(ms, p);
                    }
                }
                (None, ScrollInputSource::TrackpadContinuous)
            }
            1 => {
                let cur = window.pan_touch_id.and_then(position_of);
                if let (Some(ms), Some(p)) = (window.pan_touch_id.and_then(time_of), cur) {
                    for (_, ms, p) in trail.iter().filter(|(id, ..)| Some(*id) == window.pan_touch_id) {
                        window.pan_speed.add(*ms, *p);
                    }
                    window.pan_speed.add(ms, p);
                }
                match (slop_move, cur) {
                    // Inside touch slop: suppress scrolling and keep `touch_pan_last` at landing.
                    (Some(SlopMove::Hold), Some(_)) => (None, ScrollInputSource::TrackpadContinuous),
                    // Slop threshold crossed: start pan with displacement beyond slop (matches `UIScrollView`).
                    (Some(SlopMove::Start { delta }), Some(cur)) => {
                        window.touch_pan_last = Some(cur);
                        (Some(delta), ScrollInputSource::TrackpadContinuous)
                    }
                    _ => {
                        let d = match (window.touch_pan_last, cur) {
                            // Finger delta (do not negate; `record_scroll_input` applies natural-scroll sign).
                            (Some(last), Some(cur)) => Some((cur.x - last.x, cur.y - last.y)),
                            _ => None,
                        };
                        if cur.is_some() {
                            window.touch_pan_last = cur;
                        }
                        (d, ScrollInputSource::TrackpadContinuous)
                    }
                }
            }
            // End pan only when the last finger lifts so rubber-band snap-back awaits full release.
            2 | 3 if fingers_left == 0 => {
                // One finger that was fast lets the list roll on; two that lift together have pinched, and a touch
                // the system took over ends where it is.
                if let (2, 1, Some(ms)) = (phase, points.len(), window.pan_touch_id.and_then(time_of)) {
                    lift_speed = window.pan_speed.at_lift(ms);
                }
                window.pan_speed.clear();
                window.pan_touch_id = None;
                window.touch_pan_last = None;
                (Some((0.0, 0.0)), ScrollInputSource::TrackpadEnd)
            }
            2 | 3 => {
                window.pan_speed.clear();
                let pan_lifted = window
                    .pan_touch_id
                    .is_some_and(|id| position_of(id).is_some());
                if pan_lifted {
                    // The panning finger lifted with others still down: the
                    // first remaining one takes over, re-seeded at its own
                    // position so the hand-over is not a jump.
                    let next = window
                        .common
                        .touch_state_mut()
                        .touch_points
                        .iter()
                        .next()
                        .map(|tp| (tp.id, tp.position));
                    window.pan_touch_id = next.map(|(id, _)| id);
                    window.touch_pan_last = next.map(|(_, p)| p);
                }
                (None, ScrollInputSource::TrackpadContinuous)
            }
            _ => (None, ScrollInputSource::TrackpadContinuous),
        };

        if let Some((dx, dy)) = delta {
            let ended = source == ScrollInputSource::TrackpadEnd;
            if ended || dx.abs() > 0.01 || dy.abs() > 0.01 {
                let now = Instant::from(std::time::Instant::now());
                if let Some(lw) = window.common.layout_window.as_mut() {
                    let _ = if ended {
                        lw.scroll_manager.record_touch_lift(
                            lift_speed,
                            azul_layout::managers::fling::FlingCurve::Ios,
                            &lw.gesture_drag_manager.config,
                            &lw.hover_manager,
                            &InputPointId::Mouse,
                            now,
                        )
                    } else {
                        lw.scroll_manager.record_scroll_from_hit_test(
                            dx,
                            dy,
                            source,
                            ScrollInputDevice::Touchscreen,
                            &lw.hover_manager,
                            &InputPointId::Mouse,
                            now,
                        )
                    };
                }
            }
        }
    }

    // Record Pencil state before dispatching callbacks so handlers see the current pressure, tilt,
    // and barrel roll (iOS 17.5+); Apple Pencil `UITouch` lacks eraser/barrel-button flags.
    if let Some(sample) = pencil.as_ref() {
        if let Some(lw) = window.common.layout_window.as_mut() {
            let in_contact = matches!(phase, 0 | 1);
            if in_contact {
                lw.gesture_drag_manager.update_pen_state_full(
                    sample.position,
                    sample.pressure,
                    (sample.x_tilt_deg, sample.y_tilt_deg),
                    true,
                    false, // is_eraser
                    false, // barrel_button_pressed
                    0,     // device_id (Apple Pencil has no public ID at this layer)
                    0.0,   // tangential_pressure (not reported by UITouch)
                    sample.barrel_roll_rad,
                    0, // tool_id (not reported by UITouch)
                );
            } else {
                lw.gesture_drag_manager.clear_pen_state();
            }
        }
        // A repaint (the stroke under the pen), not a rebuild of the DOM per sample.
        window.needs_rerender = true;
    }

    // The pass's result at the weight it was classified, not a rebuild of the DOM for everything.
    let r = window.process_window_events(0);
    settle(window, r);
    // TOUCH HAS NO HOVER. The finger that tapped is gone and leaves nothing under it, so the control it tapped must not
    // keep its hover face: the click has been delivered, the pointer leaves now (out of the window at its last position,
    // the hover chain cleared as for a cancelled gesture) and a pass of its own delivers the leave and its restyle.
    if plan.leaves_after {
        {
            let ms = window.common.mouse_state_mut();
            if let CursorPosition::InWindow(p) = ms.cursor_position {
                ms.cursor_position = CursorPosition::OutOfWindow(p);
            }
        }
        if let Some(lw) = window.common.layout_window.as_mut() {
            lw.hover_manager.push_hit_test(
                azul_layout::managers::hover::InputPointId::Mouse,
                azul_core::hit_test::FullHitTest::empty(None),
            );
        }
        let r = window.process_window_events(0);
        settle(window, r);
    }
    if let Some(lw) = window.common.layout_window.as_mut() {
        lw.gesture_drag_manager.clear_native_gesture();
        lw.gesture_drag_manager.note_pinch_dispatched();
    }

    // Ask for a frame - displayLayer: / the display tick will pick up the new layout.
    let view = this as *const Object as *mut Object;
    unsafe { request_display(view) };
}

extern "C" fn touches_began(this: &Object, _cmd: Sel, touches: *mut Object, event: *mut Object) {
    handle_touch(this, touches, event, 0);
}
extern "C" fn touches_moved(this: &Object, _cmd: Sel, touches: *mut Object, event: *mut Object) {
    handle_touch(this, touches, event, 1);
}
extern "C" fn touches_ended(this: &Object, _cmd: Sel, touches: *mut Object, event: *mut Object) {
    handle_touch(this, touches, event, 2);
}
extern "C" fn touches_cancelled(
    this: &Object,
    _cmd: Sel,
    touches: *mut Object,
    event: *mut Object,
) {
    handle_touch(this, touches, event, 3);
}

/// UIKit `layoutSubviews` callback: refreshes `current_window_state.size.dimensions` on bounds
/// changes (rotation, split-view resize, safe-area shifts) and requests relayout for the next tick.
extern "C" fn layout_subviews(this: &Object, _cmd: Sel) {
    use objc::sel;
    // Call `UIView.layoutSubviews` directly (not `[self superclass]`, which would recurse under KVO
    // dynamic subclasses) so subview constraints and `<webview>` frames update.
    let this_mut = this as *const Object as *mut Object;
    let _: () = unsafe { msg_send![super(this_mut, class!(UIView)), layoutSubviews] };
    unsafe { request_display(this as *const Object as *mut Object) };
    if let Some(window) = unsafe { azul_ios_window() } {
        let bounds: CGRect = unsafe { msg_send![this as *const Object as *mut Object, bounds] };
        let w = bounds.size.width as f32;
        let h = bounds.size.height as f32;
        if w > 0.0 && h > 0.0 {
            let dims = window.common.current_window_state().size.dimensions;
            if (dims.width - w).abs() > 0.5 || (dims.height - h).abs() > 0.5 {
                log_info!(
                    LogCategory::Window,
                    "[iOS] layoutSubviews: bounds {}x{} -> {}x{}",
                    dims.width,
                    dims.height,
                    w,
                    h,
                );
                window
                    .common
                    .update_window_state(event::WindowStateSource::Os, |ws| {
                        ws.size.dimensions.width = w;
                        ws.size.dimensions.height = h;
                    });
                // Report `RelayoutReason::Resize` (matching desktop backends) while preserving an
                // unconsumed `Initial` reason on the first `layoutSubviews` pass.
                let reason = if window.common.regeneration_pending()
                    && window.common.regeneration_reason() == RelayoutReason::Initial
                {
                    RelayoutReason::RefreshDom
                } else {
                    RelayoutReason::Resize
                };
                window.common.request_regeneration(reason);
                // a GPU window's drawable follows its view (the renderbuffer is allocated again once)
                window.gpu_resized();
            }
        }
        // Safe-area insets (notch / Dynamic Island / home indicator / rounded
        // corners) from the view, so get_safe_area_insets + CSS
        // env(safe-area-inset-*) reflect the device.
        let insets: UIEdgeInsets =
            unsafe { msg_send![this as *const Object as *mut Object, safeAreaInsets] };
        let inset_changed = window.common.layout_window.as_mut().is_some_and(|lw| {
            let after = crate::desktop::shell2::common::ios_logic::safe_area_after_layout(
                &lw.safe_area_insets,
                insets.top,
                insets.left,
                insets.bottom,
                insets.right,
            );
            let changed = after != lw.safe_area_insets;
            lw.set_safe_area_insets(after, azul_core::task::Instant::now(), false);
            changed
        });
        // Recompute display cutout / corner / system-bar features; changes require relayout.
        let features_changed = {
            let options = window.common.current_window_state().flags.system_bars;
            let (features, display) = unsafe {
                system_ui::display_features(
                    this as *const Object as *mut Object,
                    w,
                    h,
                    (insets.top as f32, insets.right as f32, insets.bottom as f32, insets.left as f32),
                    window.touch_id_hardware,
                    &options,
                )
            };
            // Update system gesture inset zones (no relayout required).
            let zones = crate::desktop::shell2::common::ios_display::gesture_zones(&display);
            let gesture_insets = azul_layout::managers::gesture::SystemGestureInsets {
                normal: azul_layout::managers::gesture::EdgeInsetsPx {
                    left: 0.0,
                    top: zones.top_normal,
                    right: 0.0,
                    bottom: zones.bottom_normal,
                },
                mandatory: azul_layout::managers::gesture::EdgeInsetsPx {
                    left: 0.0,
                    top: 0.0,
                    right: 0.0,
                    bottom: zones.bottom_mandatory,
                },
                tappable: azul_layout::managers::gesture::EdgeInsetsPx::default(),
            };
            window.common.layout_window.as_mut().is_some_and(|lw| {
                if *lw.system_gesture_insets() != gesture_insets {
                    lw.set_system_gesture_insets(gesture_insets);
                }
                lw.report_display_features(features)
            })
        };
        // Inset or feature changes alone (e.g., landscape-left vs. landscape-right with identical
        // bounds, or status bar toggle) still require a relayout.
        if (inset_changed || features_changed) && !window.common.regeneration_pending() {
            window
                .common
                .request_regeneration(RelayoutReason::Resize);
        }
    }
    let _ = sel!(layoutSubviews);
}

/// `UIEdgeInsets` `{ top, left, bottom, right }` (`CGFloat`) for `msg_send![view, safeAreaInsets]` without `UIKit-sys`.
#[repr(C)]
#[derive(Debug, Default, Copy, Clone)]
struct UIEdgeInsets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}
unsafe impl objc::Encode for UIEdgeInsets {
    fn encode() -> objc::Encoding {
        unsafe { objc::Encoding::from_str("{UIEdgeInsets=dddd}") }
    }
}

// UIKit gesture-recognizer action handlers `(target: &Object, _cmd: Sel, sender: *mut Object)`.
// Discrete recognizers inject on `Recognized` (3) / `Began` (1); continuous ones on `Changed` (2).

const UI_GESTURE_RECOGNIZER_STATE_RECOGNIZED: i64 = 3;
const UI_GESTURE_RECOGNIZER_STATE_BEGAN: i64 = 1;
const UI_GESTURE_RECOGNIZER_STATE_CHANGED: i64 = 2;

/// Latches a recognized native gesture and runs the event pass immediately so gesture callbacks
/// fire without waiting for an unrelated touch or DOM rebuild.
fn inject(window: &mut IOSWindow, gesture: azul_layout::managers::gesture::NativeGestureEvent) {
    if let Some(lw) = window.common.layout_window.as_mut() {
        lw.gesture_drag_manager.inject_native_gesture(gesture);
    } else {
        return;
    }
    window.snapshot_window_state_baseline("ios.native_gesture");
    let result = window.process_window_events(0);
    settle(window, result);
    // The recognizer's action runs outside every touch method: ask for the display pass itself.
    let _ = window.present();
}

extern "C" fn on_double_tap(_this: &Object, _cmd: Sel, sender: *mut Object) {
    use azul_layout::managers::gesture::NativeGestureEvent;
    let state: i64 = unsafe { msg_send![sender, state] };
    if state != UI_GESTURE_RECOGNIZER_STATE_RECOGNIZED {
        return;
    }
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(w, NativeGestureEvent::DoubleClick);
    }
}

extern "C" fn on_long_press(_this: &Object, _cmd: Sel, sender: *mut Object) {
    use azul_core::geom::LogicalPosition;
    use azul_layout::managers::gesture::{DetectedLongPress, NativeGestureEvent};
    let state: i64 = unsafe { msg_send![sender, state] };
    if state != UI_GESTURE_RECOGNIZER_STATE_BEGAN {
        return;
    }
    let p: CGPoint = unsafe { msg_send![sender, locationInView: ptr::null_mut::<Object>()] };
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(
            w,
            NativeGestureEvent::LongPress(DetectedLongPress {
                position: LogicalPosition {
                    x: p.x as f32,
                    y: p.y as f32,
                },
                duration_ms: 0,
                callback_invoked: false,
                session_id: 0,
            }),
        );
    }
}

extern "C" fn on_swipe_left(_t: &Object, _c: Sel, _s: *mut Object) {
    use azul_layout::managers::gesture::{GestureDirection, NativeGestureEvent};
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(w, NativeGestureEvent::Swipe(GestureDirection::Left));
    }
}
extern "C" fn on_swipe_right(_t: &Object, _c: Sel, _s: *mut Object) {
    use azul_layout::managers::gesture::{GestureDirection, NativeGestureEvent};
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(w, NativeGestureEvent::Swipe(GestureDirection::Right));
    }
}
extern "C" fn on_swipe_up(_t: &Object, _c: Sel, _s: *mut Object) {
    use azul_layout::managers::gesture::{GestureDirection, NativeGestureEvent};
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(w, NativeGestureEvent::Swipe(GestureDirection::Up));
    }
}
extern "C" fn on_swipe_down(_t: &Object, _c: Sel, _s: *mut Object) {
    use azul_layout::managers::gesture::{GestureDirection, NativeGestureEvent};
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(w, NativeGestureEvent::Swipe(GestureDirection::Down));
    }
}

/// BACK ([`PlatformWindow::press_back`]): a popup closes, a page of the app goes back (the app hears an Escape, as on Android), a view
/// goes. When nothing takes it nothing happens: an app does not leave an iPhone's screen by itself.
fn go_back(window: &mut IOSWindow) {
    let (_outcome, result) = window.press_back();
    settle(window, result);
    let _ = window.present();
}

/// The back swipe: a pan from the screen's left edge (`UIScreenEdgePanGestureRecognizer`), iOS's own gesture for "go back".
extern "C" fn on_edge_back(_this: &Object, _cmd: Sel, sender: *mut Object) {
    let state: i64 = unsafe { msg_send![sender, state] };
    if state != UI_GESTURE_RECOGNIZER_STATE_RECOGNIZED {
        return;
    }
    let view: *mut Object = unsafe { msg_send![sender, view] };
    if view.is_null() {
        return;
    }
    let moved: CGPoint = unsafe { msg_send![sender, translationInView: view] };
    let speed: CGPoint = unsafe { msg_send![sender, velocityInView: view] };
    let bounds: CGRect = unsafe { msg_send![view, bounds] };
    if !edge_pan_goes_back(moved.x as f64, speed.x as f64, bounds.size.width as f64) {
        return;
    }
    if let Some(window) = unsafe { azul_ios_window() } {
        go_back(window);
    }
}

extern "C" fn on_pinch(_this: &Object, _cmd: Sel, sender: *mut Object) {
    use azul_core::geom::LogicalPosition;
    use azul_layout::managers::gesture::{DetectedPinch, NativeGestureEvent};
    let state: i64 = unsafe { msg_send![sender, state] };
    // `scale` is cumulative from gesture start (matching `DetectedPinch`); `Began` starts the gesture.
    let began = state == UI_GESTURE_RECOGNIZER_STATE_BEGAN;
    if !began && state != UI_GESTURE_RECOGNIZER_STATE_CHANGED {
        return;
    }
    let scale: f64 = unsafe { msg_send![sender, scale] };
    let p: CGPoint = unsafe { msg_send![sender, locationInView: ptr::null_mut::<Object>()] };
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(
            w,
            NativeGestureEvent::Pinch(DetectedPinch {
                scale: scale as f32,
                center: LogicalPosition {
                    x: p.x as f32,
                    y: p.y as f32,
                },
                initial_distance: 0.0,
                current_distance: 0.0,
                duration_ms: 0,
                began,
                ended: false,
            }),
        );
    }
}

extern "C" fn on_rotation(_this: &Object, _cmd: Sel, sender: *mut Object) {
    use azul_core::geom::LogicalPosition;
    use azul_layout::managers::gesture::{DetectedRotation, NativeGestureEvent};
    let state: i64 = unsafe { msg_send![sender, state] };
    if state != UI_GESTURE_RECOGNIZER_STATE_CHANGED {
        return;
    }
    let rotation: f64 = unsafe { msg_send![sender, rotation] };
    let p: CGPoint = unsafe { msg_send![sender, locationInView: ptr::null_mut::<Object>()] };
    if let Some(w) = unsafe { azul_ios_window() } {
        inject(
            w,
            NativeGestureEvent::Rotation(DetectedRotation {
                angle_radians: rotation as f32,
                center: LogicalPosition {
                    x: p.x as f32,
                    y: p.y as f32,
                },
                duration_ms: 0,
            }),
        );
    }
}

/// How many names [`declare_class`] tries (`Name`, `Name_1`, ... ) before it gives up.
const CLASS_NAME_ATTEMPTS: u32 = 16;

/// Declares an Objective-C class, appending a numeric suffix if `name` is already registered
/// (e.g., when multiple copies of this library coexist in one process) instead of panicking.
pub(crate) fn declare_class(name: &str, superclass: &Class) -> Option<ClassDecl> {
    use crate::desktop::shell2::common::ios_logic::class_name_attempt;
    for attempt in 0..CLASS_NAME_ATTEMPTS {
        if let Some(decl) = ClassDecl::new(&class_name_attempt(name, attempt), superclass) {
            return Some(decl);
        }
    }
    log_error!(
        LogCategory::Platform,
        "[iOS] the Objective-C class {} could not be declared under any of {} names",
        name,
        CLASS_NAME_ATTEMPTS
    );
    None
}

/// Looks up a UIKit protocol by name or via classes that adopt it (`adopters`).
/// Falls back to `adopters` because `objc_getProtocol` omits protocols not adopted by loaded frameworks.
fn find_protocol(name: &str, adopters: &[&str]) -> Option<&'static Protocol> {
    fn within(
        protocol: &'static Protocol,
        name: &str,
        depth: u32,
    ) -> Option<&'static Protocol> {
        if protocol.name() == name {
            return Some(protocol);
        }
        if depth == 0 {
            return None;
        }
        protocol
            .adopted_protocols()
            .iter()
            .copied()
            .find_map(|inner| within(inner, name, depth - 1))
    }

    if let Some(found) = Protocol::get(name) {
        return Some(found);
    }
    adopters.iter().find_map(|adopter| {
        Class::get(adopter)?
            .adopted_protocols()
            .iter()
            .copied()
            .find_map(|protocol| within(protocol, name, 4))
    })
}

/// Registers an empty Objective-C protocol by `name` as a fallback when UIKit lookup fails
/// (runtime protocol conformance checks compare by name; returns `None` if already registered).
fn register_protocol_by_name(name: &str) -> Option<&'static Protocol> {
    let mut decl = objc::declare::ProtocolDecl::new(name)?;
    if let Some(root) = Protocol::get("NSObject") {
        decl.add_protocol(root);
    }
    log_info!(
        LogCategory::Platform,
        "[iOS] the protocol {} was not known to the runtime: registered by name",
        name
    );
    Some(decl.register())
}

/// Dynamically register an empty NSObject subclass whose only purpose
/// is to be the `target:` of every gesture recognizer. UIKit expects an
/// Objective-C object; an empty subclass is the cheapest legal one.
fn get_or_create_gesture_target_class() -> Option<&'static Class> {
    static ONCE: Once = Once::new();
    static mut CLS: *const Class = ptr::null();
    ONCE.call_once(|| unsafe {
        let Some(mut decl) = declare_class("AzulGestureTarget", class!(NSObject)) else {
            return;
        };
        decl.add_method(
            sel!(onDoubleTap:),
            on_double_tap as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onLongPress:),
            on_long_press as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onSwipeLeft:),
            on_swipe_left as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onSwipeRight:),
            on_swipe_right as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onSwipeUp:),
            on_swipe_up as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onSwipeDown:),
            on_swipe_down as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onEdgeBack:),
            on_edge_back as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onPinch:),
            on_pinch as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(onRotation:),
            on_rotation as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(displayTick:),
            display_tick as extern "C" fn(&Object, Sel, *mut Object),
        );
        CLS = decl.register();
    });
    // SAFETY: a registered class is never freed; null when it could not be declared.
    unsafe { CLS.as_ref() }
}

extern "C" fn display_tick(_this: &Object, _cmd: Sel, _link: *mut Object) {
    // Rate limit redraws; also pump timers/threads each display tick (60/120 Hz).
    if let Some(window) = unsafe { azul_ios_window() } {
        // The windows the app asked for are pushed over the one on screen, and the close it asked of the one on top runs
        // (`views.rs`): at this tick, outside any pass.
        window.apply_pending_views();
        // Repaint only (`needs_rerender`) rather than forcing `RefreshDom`; callbacks that modify
        // the DOM already request regeneration explicitly.
        if window.process_timers_and_threads() {
            window.needs_rerender = true;
        }
        // The first frame after a resume shows what the app made of the resume.
        let heard = window.hear_session_changes();
        window.apply_event_result(heard);
        // The windows under the one on screen keep their timers and threads.
        window.pump_suspended_views();
        // Sync `WindowFlags::system_bars` with the view controller when changed.
        window.sync_window_state();
        // Apply queued VoiceOver accessibility actions on the display tick to avoid UIKit re-entrancy.
        #[cfg(feature = "a11y")]
        window.process_accessibility_actions();
        // Flush queued local notifications and deliver tapped/dismissed callbacks on the display tick.
        let deliveries = crate::desktop::notifications::pump_notifications();
        if !deliveries.is_empty()
            && crate::desktop::notifications::invoke_deliveries(window, deliveries)
        {
            window.request_redraw();
        }
        // What another app or the system asked this one to open (`application:openURL:options:`, the worker that copied the
        // file): the app's open handler, once it has one.
        if !matches!(
            crate::desktop::extra::open_files::pump(window),
            azul_core::events::ProcessEventResult::DoNothing
        ) {
            window.request_redraw();
        }
        // Drain explicit `request_soft_keyboard()` requests after releasing any `LayoutWindow` borrow,
        // because `becomeFirstResponder`/`resignFirstResponder` query `UITextInput` synchronously via `azul_ios_window()`.
        let keyboard_request = window
            .common
            .layout_window
            .as_mut()
            .and_then(|lw| lw.text_edit_manager.take_soft_keyboard_request());
        if let Some(visible) = keyboard_request {
            log_debug!(
                LogCategory::Input,
                "[iOS] app requested soft keyboard visible={}",
                visible
            );
            set_soft_keyboard_visible(visible);
        }

        // Poll `UITraitCollection.userInterfaceStyle` on the main thread each display tick.
        #[cfg(target_os = "ios")]
        let view = (&*window.ui_view as *const Object) as *mut Object;
        #[cfg(target_os = "ios")]
        if unsafe { adopt_device_appearance(&mut window.common, view) } {
            let _ = window.process_window_events(0);
            window
                .common
                .request_regeneration(RelayoutReason::ModeChange);
        }
        // The user's accessibility settings (text size, bold text, contrast, reduced motion, ...): UIKit
        // answers a handful of flags, so the tick asks four times a second and the window adopts a
        // change through the one funnel (a restyle, or `layout()` again where it read them).
        if window.preference_watch.due() {
            let reported = window.preference_reader.read().into_preferences();
            // The language the person may have changed under the running app (the Simulator and an
            // app that is not ended by the change do not restart): one adoption with the settings.
            let language = locale::reported_language(window);
            if window.adopt_reported_and_tell(reported, language).is_some() {
                window.needs_rerender = true;
            }
        }
        if window.backend == RenderBackend::Gpu {
            // the GPU window's frame: what is owed is laid out, sent and drawn here, in the tick
            window.gpu_tick();
        } else if window.common.regeneration_pending() || window.needs_rerender {
            // Present owed frames directly from the display tick rather than waiting for Core Animation
            // to invoke `displayLayer:`.
            let layer: *mut Object = unsafe { msg_send![view, layer] };
            present_pending_frame(window, layer);
        }
    }
}

/// Returns the device's `UIUserInterfaceStyle` as a [`DarkLightMode`] (`None` when unspecified).
///
/// Queries `view.traitCollection` (not `UITraitCollection.currentTraitCollection`, which is only
/// defined inside UIKit trait/draw callbacks) on the main thread from the display tick.
#[cfg(target_os = "ios")]
unsafe fn probe_user_interface_style(
    view: *mut Object,
) -> Option<azul_core::window::DarkLightMode> {
    if view.is_null() {
        return None;
    }
    let traits: *mut Object = msg_send![view, traitCollection];
    if traits.is_null() {
        return None;
    }
    let style: i64 = msg_send![traits, userInterfaceStyle];
    match style {
        1 => Some(azul_core::window::DarkLightMode::Light),
        2 => Some(azul_core::window::DarkLightMode::Dark),
        _ => None,
    }
}

/// Adopts the device appearance into `common`, returning `true` if the effective theme changed.
#[cfg(target_os = "ios")]
unsafe fn adopt_device_appearance(
    common: &mut crate::desktop::shell2::common::event::CommonWindowState,
    view: *mut Object,
) -> bool {
    let Some(desktop) = probe_user_interface_style(view) else {
        return false;
    };
    // Remember device appearance even when the app pins its mode via `AppConfig`/`CallbackInfo`.
    let Some(theme) = common.adopt_desktop_theme(desktop) else {
        return false;
    };
    // The diff pipeline compares against previous_window_state to decide a
    // ThemeChanged event fired; without this snapshot no callback runs.
    common.snapshot_window_state_baseline("ios.adopt_device_appearance");
    common.write_shown_mode(theme);
    true
}

/// Construct a `CADisplayLink` that fires `display_tick:` on the shared
/// AzulGestureTarget every screen refresh and add it to the main run loop.
unsafe fn install_display_link(_view: *mut Object) {
    use objc::sel;
    // The gesture target class also carries the display tick selector --
    // one extra method, same shared NSObject instance (constructed in
    // install_gesture_recognizers ahead of this call).
    let Some(target_class) = get_or_create_gesture_target_class() else {
        log_error!(
            LogCategory::Window,
            "[iOS] no display link: the render target class could not be declared"
        );
        return;
    };
    let target_alloc: *mut Object = msg_send![target_class, alloc];
    let target: *mut Object = msg_send![target_alloc, init];

    let link: *mut Object = msg_send![
        class!(CADisplayLink),
        displayLinkWithTarget: target
                      selector: sel!(displayTick:)
    ];
    let main_loop: *mut Object = msg_send![class!(NSRunLoop), mainRunLoop];
    // Register on `NSRunLoopCommonModes` so the display link keeps ticking during scroll/drag tracking
    // (`UITrackingRunLoopMode`), rather than pausing timers and webview pumps.
    let mode: *mut Object = NSRunLoopCommonModes;
    let _: () = msg_send![link, addToRunLoop: main_loop forMode: mode];

    // Keep a (retained) handle so the background/foreground lifecycle hooks
    // can pause the tick -- `displayLinkWithTarget:` returns an autoreleased
    // object that only the run loop keeps alive otherwise.
    let _: *mut Object = msg_send![link, retain];
    AZUL_IOS_DISPLAY_LINK = link;
}

/// Attaches UITap / UILongPress / UISwipe (x4) / UIPinch / UIRotation recognizers to `view`.
/// The shared `target` object is leaked for the lifetime of the application.
unsafe fn install_gesture_recognizers(view: *mut Object) {
    use objc::sel;
    let Some(target_class) = get_or_create_gesture_target_class() else {
        log_error!(
            LogCategory::Input,
            "[iOS] no gesture recognizers: the target class could not be declared"
        );
        return;
    };
    let target_alloc: *mut Object = msg_send![target_class, alloc];
    let target: *mut Object = msg_send![target_alloc, init];

    // Configure every recognizer to observe only (`cancelsTouchesInView = NO`, `delaysTouchesEnded = NO`)
    // so native gestures do not cancel active touch pans/draws or delay taps by the double-tap timeout (~0.35s).
    let observe_only = |recognizer: *mut Object| {
        let _: () = msg_send![recognizer, setCancelsTouchesInView: false];
        let _: () = msg_send![recognizer, setDelaysTouchesEnded: false];
        let _: () = msg_send![recognizer, setDelaysTouchesBegan: false];
    };
    let attach_basic = |class_name: &Class, action: Sel| {
        let r_alloc: *mut Object = msg_send![class_name, alloc];
        let r: *mut Object = msg_send![r_alloc, initWithTarget: target action: action];
        observe_only(r);
        let _: () = msg_send![view, addGestureRecognizer: r];
        r
    };

    // Double-tap (UITapGestureRecognizer with numberOfTapsRequired = 2)
    let tap = attach_basic(class!(UITapGestureRecognizer), sel!(onDoubleTap:));
    let _: () = msg_send![tap, setNumberOfTapsRequired: 2i64];

    let _ = attach_basic(class!(UILongPressGestureRecognizer), sel!(onLongPress:));
    let _ = attach_basic(class!(UIPinchGestureRecognizer), sel!(onPinch:));
    let _ = attach_basic(class!(UIRotationGestureRecognizer), sel!(onRotation:));

    // Swipe recognizers need one instance per direction (UISwipeGestureRecognizer's
    // `direction` is a bitmask but UIKit fires the action once per direction).
    // direction enum values: Right=1, Left=2, Up=4, Down=8.
    let attach_swipe = |dir: u64, action: Sel| {
        let r_alloc: *mut Object = msg_send![class!(UISwipeGestureRecognizer), alloc];
        let r: *mut Object = msg_send![r_alloc, initWithTarget: target action: action];
        observe_only(r);
        let _: () = msg_send![r, setDirection: dir];
        let _: () = msg_send![view, addGestureRecognizer: r];
    };
    attach_swipe(1, sel!(onSwipeRight:));
    attach_swipe(2, sel!(onSwipeLeft:));
    attach_swipe(4, sel!(onSwipeUp:));
    attach_swipe(8, sel!(onSwipeDown:));

    // The back swipe from the screen's left edge (`UIRectEdgeLeft` = 2): the system's BACK for a pushed view or a popup.
    let edge_alloc: *mut Object = msg_send![class!(UIScreenEdgePanGestureRecognizer), alloc];
    let edge: *mut Object = msg_send![edge_alloc, initWithTarget: target action: sel!(onEdgeBack:)];
    observe_only(edge);
    let _: () = msg_send![edge, setEdges: 2u64];
    let _: () = msg_send![view, addGestureRecognizer: edge];
}

/// The classes UIKit itself declares that adopt the text-input protocols: where a protocol the
/// runtime cannot find by name is found instead (see [`find_protocol`]).
const TEXT_INPUT_ADOPTERS: &[&str] = &["UITextField", "UITextView"];

fn get_or_create_view_class() -> Option<&'static Class> {
    static ONCE: Once = Once::new();
    static mut AZUL_VIEW_CLASS: *const Class = ptr::null();
    ONCE.call_once(|| unsafe {
        let Some(mut decl) = declare_class("AzulView", class!(UIView)) else {
            return;
        };

        // Override `CALayerDelegate::displayLayer:` (not `drawRect:`) so UIView does not allocate a
        // backing store that overwrites `layer.contents` assignments.
        decl.add_method(
            sel!(displayLayer:),
            display_layer as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(touchesBegan:withEvent:),
            touches_began as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(touchesMoved:withEvent:),
            touches_moved as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(touchesEnded:withEvent:),
            touches_ended as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(touchesCancelled:withEvent:),
            touches_cancelled as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        // Declare first-responder eligibility so UIKit routes text input to this view.
        decl.add_method(
            sel!(canBecomeFirstResponder),
            ui_can_become_first_responder as extern "C" fn(&Object, Sel) -> bool,
        );
        // Registered on the view so the handler can convert keyboard frames into view coordinates.
        #[cfg(target_os = "ios")]
        decl.add_method(
            sel!(azulKeyboardFrameChanged:),
            ui_keyboard_frame_changed as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(hasText),
            ui_has_text as extern "C" fn(&Object, Sel) -> bool,
        );
        decl.add_method(
            sel!(insertText:),
            ui_insert_text as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(deleteBackward),
            ui_delete_backward as extern "C" fn(&Object, Sel),
        );
        // Hardware keys and TV-remote buttons -- a separate stream from both
        // touches and UIKeyInput.
        decl.add_method(
            sel!(pressesBegan:withEvent:),
            ui_presses_began as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(pressesEnded:withEvent:),
            ui_presses_ended as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(pressesCancelled:withEvent:),
            ui_presses_cancelled as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(layoutSubviews),
            layout_subviews as extern "C" fn(&Object, Sel),
        );

        // `UIAccessibilityContainer` is an informal protocol (NSObject category): implement its methods without `add_protocol`.
        #[cfg(feature = "a11y")]
        accessibility::install_container_methods(&mut decl);

        // Declare `UIKeyInput` conformance (checked/registered at runtime) so UIKit shows the keyboard.
        match find_protocol("UIKeyInput", TEXT_INPUT_ADOPTERS)
            .or_else(|| register_protocol_by_name("UIKeyInput"))
        {
            Some(p) => decl.add_protocol(p),
            None => log_error!(
                LogCategory::Input,
                "[iOS] UIKeyInput is not known to the runtime: the keyboard will not appear"
            ),
        }

        // Register all 27 `UITextInput` methods before adding protocol conformance so UIKit never sees a partial implementation.
        text_input::register(&mut decl);
        if let Some(p) = find_protocol("UITextInput", TEXT_INPUT_ADOPTERS)
            .or_else(|| register_protocol_by_name("UITextInput"))
        {
            decl.add_protocol(p);
        }

        // Register Apple Pencil barrel tap and squeeze delegate selectors.
        decl.add_method(
            sel!(pencilInteractionDidTap:),
            pencil_did_tap as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(pencilInteraction:didReceiveTap:),
            pencil_did_receive_tap as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(pencilInteraction:didReceiveSqueeze:),
            pencil_did_squeeze as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        // Optional, like UIKeyInput above: the protocol is absent from SDKs
        // older than iOS 12.1, and `Protocol::get` returning None there must
        // not abort class registration.
        if let Some(p) = find_protocol("UIPencilInteractionDelegate", &[]) {
            decl.add_protocol(p);
        }

        AZUL_VIEW_CLASS = decl.register();
    });
    // SAFETY: a registered class is never freed; null when it could not be declared.
    unsafe { AZUL_VIEW_CLASS.as_ref() }
}

// AppDelegate

extern "C" fn did_finish_launching(
    _this: &Object,
    _cmd: Sel,
    _app: *mut Object,
    _opts: *mut Object,
) -> bool {
    unsafe {
        let launch = match super::run::INITIAL_OPTIONS.take() {
            Some(launch) => launch,
            None => {
                log_error!(
                    LogCategory::EventLoop,
                    "[iOS] did_finish_launching: INITIAL_OPTIONS unset — azul_run() must run \
                     before UIApplicationMain"
                );
                return false;
            }
        };
        let super::run::IosLaunch {
            app_data,
            undo_manager,
            app_shared,
            config,
            fc_cache,
            font_registry,
            root_window,
            #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
            debug_channel,
        } = launch;
        // The app's startup timeline (AZ_STARTUP=1; free when off): the first mark of the app's own code on the phone.
        app_shared.startup().mark("ios:application_did_finish_launching");

        // Install `UNUserNotificationCenter` delegate before returning so cold-launch notification taps
        // are delivered, and read initial `Capability::Notifications` authorization status.
        crate::desktop::notifications::install_launch_hooks();

        #[cfg_attr(
            not(any(feature = "debug-server", feature = "e2e-scripting")),
            allow(unused_mut)
        )]
        let mut window = match IOSWindow::new(
            root_window,
            fc_cache,
            config,
            app_data,
            undo_manager,
            app_shared,
            font_registry,
        ) {
            Ok(w) => w,
            Err(e) => {
                // Said where it can be read: stderr of a phone app goes nowhere.
                let message = format!("[azul] the iOS window could not be created: {e:?}");
                log_error!(LogCategory::EventLoop, "{}", message);
                system_log(&message);
                return false;
            }
        };
        window.common.app.startup().mark("ios:window_created");
        // Drain the debug/E2E channel via the display-tick timer.
        #[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
        if let Some((rx, cm)) = debug_channel {
            crate::desktop::shell2::common::debug_server::register_debug_timer(&mut window, rx, cm);
        }
        AZUL_IOS_WINDOW = Box::into_raw(Box::new(window));
        // The window is the app's window now (UIKit's callbacks find it): the app's create callback runs
        // before the first layout, which the display link starts after this method returns.
        if let Some(window) = azul_ios_window() {
            window.fire_create_callback();
        }
        log_info!(
            LogCategory::EventLoop,
            "[iOS] application:didFinishLaunching: ok"
        );
    }
    true
}

// Lifecycle selectors (`UIApplicationDelegate` foreground/background hooks).

extern "C" fn app_did_become_active(_this: &Object, _cmd: Sel, _app: *mut Object) {
    log_info!(LogCategory::EventLoop, "[iOS] applicationDidBecomeActive:");
    // Re-read notification authorization and route active-state notification taps.
    crate::desktop::notifications::app_became_active();
    // a file or link that arrives from now on does not start the app
    crate::desktop::extra::open_files::apple::note_active();
    // Covers the resume path that skips willEnterForeground (first launch
    // does both; unpausing twice is a harmless idempotent setter).
    unsafe { set_display_link_paused(false) };
    if let Some(window) = unsafe { azul_ios_window() } {
        // The language the person may have changed meanwhile (Settings, the Simulator): the style
        // carries it and the engine translates again.
        locale::adopt_language(window);
        // A GPU window: the context is current again, the frames run, one full frame is drawn (a
        // rotation or a memory request that came while the app was away is applied first).
        window.gpu_event(gpu_lifecycle::Event::Resumed);
        let result = window.tell_in_front(true);
        window.apply_event_result(result);
        // The layer's contents are fresh after a trip to the background: the frame is drawn again from the layout the
        // window has and presented. NOT a new DOM: nothing the app's `layout()` reads changed because the app became
        // active (the language is adopted just above, the mode by the display tick's appearance probe), and the
        // request that stood here ran the app's whole layout a second time right after the first picture of every cold
        // start, for the same picture (E76; the QA's iOS Simulator timeline: `late: layout_begin #2 reason=RefreshDom`
        // 58 to 93 ms after `first_present`, right after the line of this handler).
        window.request_redraw();
    }
}

/// `application:openURL:options:` - another app or the system opens this one with a file ("Open in ..." of the Files app, Mail,
/// the share sheet) or a link of a scheme the app declared. Everything else is `extra::open_files::apple`.
extern "C" fn app_open_url(
    _this: &Object,
    _cmd: Sel,
    _app: *mut Object,
    url: *mut Object,
    options: *mut Object,
) -> bool {
    // SAFETY: the objects UIKit passes, live for the call; the same layout in objc 0.2's and objc2's `Object` / `AnyObject`.
    unsafe {
        crate::desktop::extra::open_files::apple::did_open_url(url.cast(), options.cast())
    }
}

extern "C" fn app_will_resign_active(_this: &Object, _cmd: Sel, _app: *mut Object) {
    log_info!(LogCategory::EventLoop, "[iOS] applicationWillResignActive:");
    // Clear pressed virtual keys on deactivation (`pressesCancelled:` omits keys pressed prior to interruption).
    if let Some(window) = unsafe { azul_ios_window() } {
        release_pressed_keys(window);
        // Another app, the lock screen, a call, the Control Centre: the person is not at this app.
        let result = window.tell_in_front(false);
        window.apply_event_result(result);
        // Flush and pause GPU rendering before entering background so no GL commands run after GPU ownership is revoked.
        window.gpu_event(gpu_lifecycle::Event::Paused);
    }
    // Keep the CPU display link running during transient overlays (control center, app switcher);
    // it is paused in `applicationDidEnterBackground:`.
}

extern "C" fn app_did_enter_background(_this: &Object, _cmd: Sel, _app: *mut Object) {
    log_info!(
        LogCategory::EventLoop,
        "[iOS] applicationDidEnterBackground:"
    );
    // Pause `CADisplayLink` on background entry (`CADisplayLink` does not auto-pause until process suspension).
    unsafe { set_display_link_paused(true) };
    // A GPU window: the last GL command the app may issue is in this handler (what was owed to the system,
    // then glFinish); after it every GL path of the shell asks the lifecycle machine first.
    if let Some(window) = unsafe { azul_ios_window() } {
        window.gpu_event(gpu_lifecycle::Event::Backgrounded);
        // Pause motion sensors and proximity monitoring in the background to save battery and avoid screen blanking.
        if let Some(lw) = window.common.layout_window.as_ref() {
            crate::desktop::extra::sensors::pause(&lw.app_services.sensors);
        }
        // Dispatch `LifecycleEvent::Paused` synchronously before iOS suspends the process.
        raise_lifecycle(window, azul_core::lifecycle::LifecycleEvent::Paused);
        let result = crate::desktop::lifecycle::background(window, true);
        window.apply_event_result(result);
    }
}

/// Tell the app of an event of its life (`CallbackInfo::set_lifecycle_handler`) and apply what its handler asked for.
fn raise_lifecycle(window: &mut IOSWindow, event: azul_core::lifecycle::LifecycleEvent) {
    let result = crate::desktop::lifecycle::raise(window, event);
    window.apply_event_result(result);
}

extern "C" fn app_will_enter_foreground(_this: &Object, _cmd: Sel, _app: *mut Object) {
    log_info!(
        LogCategory::EventLoop,
        "[iOS] applicationWillEnterForeground:"
    );
    unsafe { set_display_link_paused(false) };
    // The counterpart of `Paused`: only a return from the background (a cold start does not pass here).
    if let Some(window) = unsafe { azul_ios_window() } {
        raise_lifecycle(window, azul_core::lifecycle::LifecycleEvent::Resumed);
        let result = crate::desktop::lifecycle::background(window, false);
        window.apply_event_result(result);
    }
}

/// Handles `applicationDidReceiveMemoryWarning:` by clearing the cached frame buffer pool
/// (releasing up to ~38 MB of Core Graphics copy buffers; compositor-held buffers drain into the new pool).
extern "C" fn app_did_receive_memory_warning(_this: &Object, _cmd: Sel, _app: *mut Object) {
    log_info!(
        LogCategory::EventLoop,
        "[iOS] applicationDidReceiveMemoryWarning: releasing the frame pool"
    );
    #[cfg(feature = "cpurender")]
    if let Ok(mut pool) = FRAME_COPIES.lock() {
        *pool = azul_layout::window::FrameBufferPool::new();
    }
    // A GPU window: WebRender's caches go too (answered at once when the app is active, owed until it is
    // back when it is not: no GL command in the background).
    if let Some(window) = unsafe { azul_ios_window() } {
        window.gpu_memory_warning();
        // The app gives back what it can make again (caches, decoded pictures, tiles).
        raise_lifecycle(window, azul_core::lifecycle::LifecycleEvent::LowMemory);
    }
}

extern "C" fn app_will_terminate(_this: &Object, _cmd: Sel, _app: *mut Object) {
    log_info!(LogCategory::EventLoop, "[iOS] applicationWillTerminate:");
    unsafe {
        // The app's last chance to write, before anything is taken down (not a promise: a phone often ends a process
        // with no such call).
        if let Some(window) = azul_ios_window() {
            raise_lifecycle(window, azul_core::lifecycle::LifecycleEvent::WillTerminate);
        }
        // A GPU window comes down in order (surface, renderer, context) before the window is dropped.
        if let Some(window) = azul_ios_window() {
            window.gpu_event(gpu_lifecycle::Event::Shutdown);
        }
        if !AZUL_IOS_WINDOW.is_null() {
            // Drop the window in a controlled scope so its CommonWindowState
            // releases the RefAny + LayoutWindow before the process dies.
            let _ = Box::from_raw(AZUL_IOS_WINDOW);
            AZUL_IOS_WINDOW = core::ptr::null_mut();
        }
    }
}

fn get_or_create_app_delegate_class() -> Option<&'static Class> {
    static ONCE: Once = Once::new();
    static mut APP_DELEGATE_CLASS: *const Class = ptr::null();
    ONCE.call_once(|| unsafe {
        let Some(mut decl) = declare_class("AppDelegate", class!(NSObject)) else {
            return;
        };

        // `UIApplicationDelegate` conformance is optional (only apps adopt it, so `Protocol::get` may return `None`).
        if let Some(p) = find_protocol("UIApplicationDelegate", &[]) {
            decl.add_protocol(p);
        }

        decl.add_method(
            sel!(application:didFinishLaunchingWithOptions:),
            did_finish_launching as extern "C" fn(&Object, Sel, *mut Object, *mut Object) -> bool,
        );

        // Another app or the system opens this one with a file or a link.
        decl.add_method(
            sel!(application:openURL:options:),
            app_open_url as extern "C" fn(&Object, Sel, *mut Object, *mut Object, *mut Object) -> bool,
        );

        // Lifecycle hooks -- see comments on each function.
        decl.add_method(
            sel!(applicationDidBecomeActive:),
            app_did_become_active as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(applicationWillResignActive:),
            app_will_resign_active as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(applicationDidEnterBackground:),
            app_did_enter_background as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(applicationWillEnterForeground:),
            app_will_enter_foreground as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(applicationDidReceiveMemoryWarning:),
            app_did_receive_memory_warning as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(applicationWillTerminate:),
            app_will_terminate as extern "C" fn(&Object, Sel, *mut Object),
        );

        APP_DELEGATE_CLASS = decl.register();
    });
    // SAFETY: a registered class is never freed; null when it could not be declared.
    unsafe { APP_DELEGATE_CLASS.as_ref() }
}

/// Writes `message` via `NSLog("%@", ...)` in size-bounded chunks to the iOS unified log
/// (visible in Console.app, `simctl ... log stream`, and `idevicesyslog` when stderr is detached).
pub fn system_log(message: &str) {
    use crate::desktop::shell2::common::ios_logic::{log_pieces, SYSTEM_LOG_PIECE_BYTES};

    #[link(name = "Foundation", kind = "framework")]
    extern "C" {
        fn NSLog(format: *mut Object, ...);
    }
    for piece in log_pieces(message, SYSTEM_LOG_PIECE_BYTES) {
        // SAFETY: both strings are autoreleased `NSString`s made in a pool of our own; `NSLog`'s
        // one variadic argument is the object `%@` takes.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let format_cstr = b"%@\0".as_ptr() as *const i8;
            let format: *mut Object =
                msg_send![class!(NSString), stringWithUTF8String: format_cstr];
            let text: *mut Object = msg_send![
                class!(NSString),
                stringWithBytes: piece.as_ptr()
                         length: piece.len()
                       encoding: 4usize // NSUTF8StringEncoding
            ];
            if !format.is_null() && !text.is_null() {
                NSLog(format, text);
            }
            objc_autoreleasePoolPop(pool);
        }
    }
}

/// Bootstraps the UIKit run-loop. Never returns.
pub unsafe fn launch_app() {
    let pool = objc_autoreleasePoolPush();
    let Some(delegate_class) = get_or_create_app_delegate_class() else {
        // No delegate class, no `UIApplicationMain`: say so where it can be read and end the
        // process, instead of panicking (which is an abort with a crash report and no message).
        let message = "[azul] the iOS application delegate class could not be declared: the app \
                       cannot start";
        log_error!(LogCategory::EventLoop, "{}", message);
        system_log(message);
        std::process::exit(1);
    };

    // Pass `UIApplication` and the dynamically registered `delegate_class.name()` to `UIApplicationMain`.
    let principal_cstr = b"UIApplication\0".as_ptr() as *const i8;
    let delegate_cstr = match std::ffi::CString::new(delegate_class.name()) {
        Ok(name) => name,
        Err(_) => {
            system_log("[azul] the iOS application delegate class has a name with a NUL in it");
            std::process::exit(1);
        }
    };
    let principal_name: *mut Object =
        msg_send![class!(NSString), stringWithUTF8String: principal_cstr];
    let delegate_name: *mut Object =
        msg_send![class!(NSString), stringWithUTF8String: delegate_cstr.as_ptr()];

    UIApplicationMain(0, ptr::null_mut(), principal_name, delegate_name);

    objc_autoreleasePoolPop(pool);
}

// IOSWindow

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderBackend {
    /// The CPU renderer: a pixmap handed to Core Animation (`displayLayer:`).
    Cpu,
    /// WebRender on an OpenGL ES 3.0 context (`AZ_BACKEND=gpu|auto`; `gpu.rs`).
    Gpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IOSEvent {
    Close,
}

pub struct IOSWindow {
    /// Cross-platform window state.
    pub common: CommonWindowState,
    /// The UIKit flag functions of the user's accessibility settings, looked up once.
    preference_reader: preferences::PreferenceReader,
    /// When the settings are read again: every 250 ms in the display tick (UIKit documents no thread
    /// for its notifications, and a poll needs no observer object).
    preference_watch: crate::desktop::shell2::common::preference_watch::PreferenceWatch,
    /// CPU rendering backend (replaces WebRender).
    pub cpu_backend: CpuBackend,
    /// Marks that a frame must be re-rastered and presented without re-running layout
    /// (used for repaints like VoiceOver focus changes where the DOM is unchanged).
    needs_rerender: bool,
    /// Native UIWindow.
    ui_window: Id<Object>,
    /// Custom UIView (AzulView subclass).
    ui_view: Id<Object>,
    /// UIViewController.
    ui_view_controller: Id<Object>,
    /// Which renderer draws this window: the CPU's, or WebRender's on OpenGL ES (`gpu`).
    pub backend: RenderBackend,
    /// The GPU path's context, surface, lifecycle machine and renderer; `None` while the window draws on the CPU
    /// (and for good once a GPU window has fallen back).
    gpu: Option<gpu::IosGpu>,
    /// What this window says about its own presents (the frame times of a scroll), CPU and GPU alike.
    present_log: gpu::PresentLog,
    /// `false` after `applicationWillTerminate:`.
    pub is_open: bool,
    /// Shared icon provider -- needed by `regenerate_layout()`.
    pub icon_provider: SharedIconProvider,
    /// Optional shared font registry for async font discovery.
    pub font_registry: Option<Arc<FcFontRegistry>>,
    /// Hand-written UIKit accessibility bridge owning the `UIAccessibilityElement` list and queued actions (`accesskit` lacks a UIKit backend).
    pub accessibility_adapter: accessibility::IOSAccessibilityAdapter,
    /// Per-window anchor of the previous panning touch position (used to compute scroll deltas).
    pub touch_pan_last: Option<azul_core::geom::LogicalPosition>,
    /// `UITouch` identity of the primary touch followed by emulated mouse events (W3C pointer rules:
    /// assigned to the first touch in a group, never inherited, released when it lifts).
    pub primary_touch_id: Option<u64>,
    /// The touch slop of the primary finger (`android_core::slop`): a tap candidate until it has moved more than
    /// `UIKIT_GESTURES.pan_threshold_points`, then a pan for good.
    pub tap: TapSlop,
    /// `UITouch` identity driving one-finger panning; transfers to a remaining finger on lift
    /// (re-seeded to avoid position jumps, matching `UIScrollView`).
    pub pan_touch_id: Option<u64>,
    /// How fast the panning finger is: what a list rolls on with when it lifts.
    pub pan_speed: azul_layout::managers::fling::FingerSpeed,
    /// The window's `<webview>`s (`webview::IosWebViews`), made at the
    /// first one: an app without a web view never loads WebKit.
    webviews: Option<webview::IosWebViews>,
    /// The editable `UITextInteraction` (retained; null where UIKit has none, before iOS 13).
    /// Attached to the view only while an editable node has the focus.
    text_interaction: *mut Object,
    /// Whether [`Self::text_interaction`] is added to the view right now.
    text_interaction_attached: bool,
    /// Deferred `WindowCreateOptions::create_callback`, invoked once in `application:didFinishLaunching:` via [`Self::fire_create_callback`].
    create_callback: azul_layout::callbacks::OptionCallback,
    /// The windows of the app UNDER the one the user sees, oldest first: this shell has one surface, so a second window of the
    /// app is a VIEW pushed over the first (`views.rs`). `common` is always the window on top.
    views_below: Vec<CommonWindowState>,
    /// The windows the app asked for (`queue_window_create`) since the display tick last looked: pushed at the next tick,
    /// never in the middle of the pass that asked.
    pending_views: Vec<WindowCreateOptions>,
    /// The app asked to close the view on top (`CallbackInfo::close_window`): the tick runs the close protocol for it.
    view_close_owed: bool,
    /// What the app was configured with, for the views it opens later (`AppConfig::routes`, the bundled fonts).
    view_config: AppConfig,
    /// Last system-bar configuration sent to the view controller so `sync_window_state` only pushes diffs.
    applied_system_ui: crate::desktop::shell2::common::ios_display::IosSystemUi,
    /// Whether the device has Touch ID, asked once at creation (`canEvaluatePolicy` + `biometryType`, never a sheet): a
    /// fingerprint sensor of the display features.
    touch_id_hardware: bool,
}

/// The layout window of a window of the app, seeded from the app (its routes, bundled fonts, mode and language) and set up for
/// this shell (one surface, UIKit's gesture numbers, WKWebViews): the first window and every view pushed over it are made by it.
fn make_layout_window(
    full_window_state: &FullWindowState,
    fc_cache: &Arc<FcFontCache>,
    config: &AppConfig,
    app_shared: &Arc<crate::desktop::shell2::common::app_shared::AppShared>,
    font_registry: &Option<Arc<FcFontRegistry>>,
    first_window: bool,
) -> Result<LayoutWindow, WindowError> {
    let mut layout_window = LayoutWindow::new(fc_cache.as_ref().clone())
        .map_err(|e| WindowError::PlatformError(format!("Layout init failed: {:?}", e)))?;
    layout_window.current_window_state = full_window_state.clone();
    layout_window.routes = config.routes.clone();
    app_shared.seed_window(&mut layout_window, config);
    // This shell has ONE surface and cannot open another window (`queue_window_create` below opens none): the
    // engine shows every popup and dialog inside this window, over the page, and a second window of the app
    // as a view pushed over it (`azul_layout::transient::WindowPresentation`).
    layout_window
        .transient_windows
        .set_shell_presentation(azul_layout::transient::WindowPresentation::OneSurface);
    // The engine's gesture detection reads the numbers UIKit's own recognizers use (one table: `UIKIT_GESTURES`),
    // not its desktop defaults.
    let replaced = layout_window.set_gesture_config(azul_layout::managers::gesture::GestureConfig {
        drag_distance_threshold: UIKIT_GESTURES.pan_threshold_points,
        touch_slop: UIKIT_GESTURES.pan_threshold_points,
        double_click_time_threshold_ms: UIKIT_GESTURES.double_tap_ms,
        double_tap_timeout_ms: UIKIT_GESTURES.double_tap_ms,
        long_press_time_threshold_ms: UIKIT_GESTURES.long_press_ms,
        long_press_timeout_ms: UIKIT_GESTURES.long_press_ms,
        long_press_distance_threshold: UIKIT_GESTURES.long_press_movement_points,
        ..azul_layout::managers::gesture::GestureConfig::default()
    });
    if !replaced.is_empty() {
        log_error!(LogCategory::Platform, "[iOS] gesture configuration: {:?} were not usable and were replaced", replaced);
    }
    // The faces the app ships (`AppConfig::add_font`): this shell has no app-level font
    // manager to take them from, so the window registers them itself.
    layout_window
        .font_manager
        .register_app_fonts(config.bundled_fonts.as_ref());
    // The marks of this function split the step between `ios:application_did_finish_launching` and `render_backend`
    // (1332 ms on a start without a font cache, 74 ms on a start with one: the iOS Simulator of 2026-11-28). The
    // start-up timeline is the first window's: a view pushed later marks nothing.
    if first_window {
        app_shared.startup().mark("ios:layout_window");
    }
    // `<webview>`s are WKWebViews (`webview::IosWebViews`).
    layout_window
        .webviews
        .set_platform(azul_layout::managers::webview::WebViewPlatform::Backend);
    // The system UI font: the scan of an iOS app does not list it (`system_font`), so the family the `system-ui`
    // chain starts with is registered here when the registry does not know it.
    if let Some(registry) = font_registry.as_ref() {
        system_font::ensure_system_ui_font(registry);
    }
    if first_window {
        app_shared.startup().mark("ios:system_ui_font");
    }
    Ok(layout_window)
}

/// The platform state around a layout window, with no UIKit object: the window's state, the style it follows, the app's shared data
/// and the hit tester.
#[allow(clippy::too_many_arguments)]
fn make_common(
    full_window_state: FullWindowState,
    appearance: (
        azul_core::window::OptionDarkLightMode,
        azul_css::props::basic::OptionColorU,
        azul_css::props::basic::OptionColorU,
    ),
    fc_cache: Arc<FcFontCache>,
    system_style: Arc<azul_css::system::SystemStyle>,
    app_data: Arc<RefCell<RefAny>>,
    undo_manager: event::SharedUndoManager,
    app_shared: Arc<crate::desktop::shell2::common::app_shared::AppShared>,
    layout_window: LayoutWindow,
) -> CommonWindowState {
    let (mode, background_color_light, background_color_dark) = appearance;
    let mut common = CommonWindowState::new(
        full_window_state,
        mode,
        background_color_light,
        background_color_dark,
        fc_cache,
        system_style,
        app_data,
        undo_manager,
        app_shared,
    );
    common.set_layout_window(layout_window);
    common.cpu_hit_tester = Some(azul_layout::headless::CpuHitTester::new());
    common
}

impl IOSWindow {
    pub fn new(
        mut options: WindowCreateOptions,
        fc_cache: Arc<FcFontCache>,
        mut config: AppConfig,
        app_data: RefAny,
        undo_manager: event::SharedUndoManager,
        app_shared: Arc<crate::desktop::shell2::common::app_shared::AppShared>,
        font_registry: Option<Arc<FcFontRegistry>>,
    ) -> Result<Self, WindowError> {
        // The phone's own language, before the window takes its style: the style `App::create` made of
        // the platform defaults says en-US for every phone, and a German phone showed English.
        if let Some(language) =
            locale::language_of_phone(config.localization.known_languages.as_slice())
        {
            config.system_style.language = language;
        }
        crate::desktop::shell2::common::resolve_initial_background_color(
            &mut options,
            &config.system_style,
            app_shared.mode(),
        );
        let mut full_window_state = options.window_state;
        let create_callback = options.create_callback;

        let icon_provider_handle = core::mem::take(&mut config.icon_provider);
        let icon_provider = SharedIconProvider::from_handle(icon_provider_handle);

        let layout_window = make_layout_window(
            &full_window_state,
            &fc_cache,
            &config,
            &app_shared,
            &font_registry,
            true,
        )?;

        // The editable `UITextInteraction`, made below and attached while a node is being edited.
        let mut text_interaction: *mut Object = ptr::null_mut();

        // Build the native UI tree. Bounds come from `[[UIScreen mainScreen] bounds]`.
        // What the app's window options ask of the system's chrome, from the first frame on.
        let system_ui_at_start = system_ui::ui_of_options(&full_window_state.flags.system_bars);
        // Touch ID hardware, asked once (a quiet `canEvaluatePolicy`): a sensor of the display features.
        let touch_id_hardware = matches!(
            crate::desktop::extra::biometric::probe_availability(),
            azul_core::biometric::BiometricKind::Fingerprint
        );
        let (ui_window, ui_view_controller, ui_view) = unsafe {
            let screen: *mut Object = msg_send![class!(UIScreen), mainScreen];
            let bounds: CGRect = msg_send![screen, bounds];
            // Convert `[screen scale]` (1/2/3 px/pt) to `azul-layout`'s 96 DPI baseline; `bounds.size` is in points.
            let scale: f64 = msg_send![screen, scale];
            let dpi = (scale * 96.0).round() as u32;
            full_window_state.size.dpi = dpi.max(1);
            full_window_state.size.dimensions.width = bounds.size.width as f32;
            full_window_state.size.dimensions.height = bounds.size.height as f32;
            log_info!(
                LogCategory::Window,
                "[iOS] screen scale={} -> dpi={} bounds={}x{}",
                scale,
                dpi,
                bounds.size.width,
                bounds.size.height,
            );

            let window_alloc: *mut Object = msg_send![class!(UIWindow), alloc];
            let window: *mut Object = msg_send![window_alloc, initWithFrame: bounds];

            // `AzulViewController`: the one place UIKit asks about the status bar, the home indicator and the edges
            // that defer a system gesture (a plain view controller answers "as ever" to all of them).
            let vc_class = system_ui::declare_view_controller().unwrap_or_else(|| class!(UIViewController));
            let vc_alloc: *mut Object = msg_send![vc_class, alloc];
            let vc: *mut Object = msg_send![vc_alloc, init];
            system_ui::apply(vc, system_ui_at_start);

            let Some(view_class) = get_or_create_view_class() else {
                return Err(WindowError::PlatformError(String::from(
                    "the render view's Objective-C class could not be declared",
                )));
            };
            let view_alloc: *mut Object = msg_send![view_class, alloc];
            let view: *mut Object = msg_send![view_alloc, initWithFrame: bounds];

            let _: () = msg_send![vc, setView: view];
            let _: () = msg_send![window, setRootViewController: vc];
            let _: () = msg_send![window, makeKeyAndVisible];

            // Attach UIKit gesture recognizers forwarding to `gesture_drag_manager.inject_native_gesture`.
            install_gesture_recognizers(view);

            // Attach `UIPencilInteraction` (iOS 12.1+; probed via `Class::get` rather than version-checked)
            // so Apple Pencil 2 double-tap and Pencil Pro squeeze reach the view delegate selectors.
            if let Some(pencil_cls) = Class::get("UIPencilInteraction") {
                let interaction: *mut Object = msg_send![pencil_cls, alloc];
                let interaction: *mut Object = msg_send![interaction, init];
                if !interaction.is_null() {
                    let _: () = msg_send![interaction, setDelegate: view];
                    let _: () = msg_send![view, addInteraction: interaction];
                    log_info!(
                        LogCategory::Input,
                        "[iOS] UIPencilInteraction attached (barrel tap + squeeze)"
                    );
                }
            }

            // Create `UITextInteraction` (editable mode, iOS 13+) for native caret/loupe/selection handles
            // (so `selection_handles` stays false). Attached only while an editable node has focus
            // (`set_soft_keyboard_visible`) so its recognizers do not intercept non-editable taps.
            if let Some(interaction_cls) = Class::get("UITextInteraction") {
                let mode_editable: isize = 0;
                let interaction: *mut Object =
                    msg_send![interaction_cls, textInteractionForMode: mode_editable];
                if !interaction.is_null() {
                    let _: () = msg_send![interaction, setTextInput: view];
                    // The factory returns an autoreleased object: this window keeps it.
                    let _: *mut Object = msg_send![interaction, retain];
                    text_interaction = interaction;
                }
            }

            // Subscribe to keyboard frame changes to update `SafeAreaInsets::keyboard`.
            {
                let center: *mut Object = msg_send![class!(NSNotificationCenter), defaultCenter];
                let name: *mut Object = UIKeyboardWillChangeFrameNotification;
                let _: () = msg_send![
                    center,
                    addObserver: view
                       selector: sel!(azulKeyboardFrameChanged:)
                           name: name
                         object: ptr::null_mut::<Object>()
                ];
            }

            // Attach `CADisplayLink` (`display_tick:` on `AzulGestureTarget`) for 60/120 Hz animation ticks.
            install_display_link(view);

            // `Id::from_ptr` retains the object; balanced by Drop.
            (Id::from_ptr(window), Id::from_ptr(vc), Id::from_ptr(view))
        };
        app_shared.startup().mark("ios:uikit_window");

        let preference_reader = preferences::PreferenceReader::new();
        let common = make_common(
            full_window_state,
            (options.mode, options.background_color_light, options.background_color_dark),
            fc_cache,
            // Pass `config.system_style` (not `SystemStyle::default()`, whose `Platform::Unknown` misses `@os(...)` rules).
            // The user's accessibility settings (the text size above all) ARE part of the style the
            // first layout is made in: read here, with the environment's pins laid over them.
            Arc::new({
                let mut style = config.system_style.clone();
                style.set_preferences(preference_reader.read().into_preferences());
                style.overlay_preferences(&app_shared.settings().css.accessibility);
                style
            }),
            Arc::new(RefCell::new(app_data)),
            undo_manager,
            app_shared,
            layout_window,
        );

        let mut window = Self {
            common,
            preference_reader,
            preference_watch: crate::desktop::shell2::common::preference_watch::PreferenceWatch::every(
                core::time::Duration::from_millis(250),
            ),
            cpu_backend: CpuBackend::for_config(&config),
            needs_rerender: false,
            ui_window,
            ui_view,
            ui_view_controller,
            backend: RenderBackend::Cpu,
            gpu: None,
            present_log: gpu::PresentLog::new(),
            is_open: true,
            icon_provider,
            font_registry,
            accessibility_adapter: accessibility::IOSAccessibilityAdapter::new(),
            touch_pan_last: None,
            pan_speed: azul_layout::managers::fling::FingerSpeed::default(),
            tap: TapSlop::default(),
            primary_touch_id: None,
            pan_touch_id: None,
            webviews: None,
            text_interaction,
            text_interaction_attached: false,
            create_callback,
            views_below: Vec::new(),
            pending_views: Vec::new(),
            view_close_owed: false,
            view_config: config.clone(),
            applied_system_ui: system_ui_at_start,
            touch_id_hardware,
        };
        // The renderer of this window: `AZ_BACKEND` / `hw_accel` decide, the CPU one unless the GPU was
        // asked for and came up (a fallback names its stage in one line). The line the QA harness reads
        // is written here, once.
        window.gpu_start();
        Ok(window)
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }
    pub fn close(&mut self) {
        // Shut down GPU resources in lifecycle order (surface, renderer, context; no-op when backgrounded).
        self.gpu_event(gpu_lifecycle::Event::Shutdown);
        // WebRender's Renderer must be deinit()'d, not dropped -- texture
        // deletion has to happen inside a frame. Never doing so crashed debug
        // builds on close and leaked GPU resources in release.
        self.common.deinit_renderer();
        self.is_open = false;
    }

    pub fn poll_event(&mut self) -> Option<IOSEvent> {
        None
    }

    pub fn present(&mut self) -> Result<(), WindowError> {
        // A GPU window is drawn by the display tick (`gpu_tick`), outside Core Animation's display pass:
        // the owed work is in `regeneration_pending()` / `needs_rerender`, and the next tick takes it.
        if self.backend == RenderBackend::Gpu {
            return Ok(());
        }
        let view = &*self.ui_view as *const Object as *mut Object;
        unsafe { request_display(view) };
        Ok(())
    }
    /// Re-rasters the current layout into `cpu_backend.last_frame` without re-running the app's
    /// `layout()` callback (mirrors `AndroidWindow::rerender_cpu`).
    pub fn rerender_cpu(&mut self) {
        #[cfg(feature = "cpurender")]
        {
            // Drain queued VirtualView updates (e.g., async map tiles) and rebuild the CPU hit tester.
            self.common.drain_virtual_view_updates();
            let ws = self.common.current_window_state();
            let width = ws.size.dimensions.width;
            let height = ws.size.dimensions.height;
            // THE factor of the window's frame (A10-17), not get_hidpi_factor().
            let dpi = azul_layout::window::present_geometry::frame_dpi_factor(ws.size.dpi);
            // Shared per-frame content preparation (journal clock, image
            // callbacks through the content chokepoint, scrollbar cache).
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.prepare_frame_cpu();
            }
            if let Some(lw) = self.common.layout_window.as_ref() {
                self.cpu_backend.render_frame(
                    lw,
                    &self.common.renderer_resources,
                    width,
                    height,
                    dpi,
                );
            }
            // The frame goes on the window's frame report (`CpuBackend::record_last_frame_on`): the e2e
            // counters read it, not the backend.
            if let Some(lw) = self.common.layout_window.as_mut() {
                self.cpu_backend.record_last_frame_on(lw);
            }
        }
    }

    pub fn request_redraw(&mut self) {
        // The pixels changed even if the DOM did not: mark it, so
        // `displayLayer:` re-rasters instead of blitting the previous frame.
        self.needs_rerender = true;
        let _ = self.present();
    }

    /// Invokes `WindowCreateOptions::create_callback` once after window creation (before initial layout).
    pub(crate) fn fire_create_callback(&mut self) {
        let callback = core::mem::replace(
            &mut self.create_callback,
            azul_layout::callbacks::OptionCallback::None,
        );
        if callback.is_none() {
            log_info!(
                LogCategory::Callbacks,
                "[iOS] create_callback: none set for this window"
            );
            return;
        }
        log_info!(LogCategory::Callbacks, "[iOS] create_callback called");
        // snapshot -> mutate -> pass, the contract of every shell's window-state change
        self.snapshot_window_state_baseline("ios.create_callback");
        crate::desktop::shell2::common::create_callback::invoke_create_callback(self, callback);
        let result = self.process_window_events(0);
        self.apply_event_result(result);
    }

    /// Applies the `ProcessEventResult` returned by `process_window_events` at the matching step
    /// granularity (`ios_logic::frame_step`: repaint, incremental relayout, or full DOM regeneration).
    pub(crate) fn apply_event_result(&mut self, result: azul_core::events::ProcessEventResult) {
        use crate::desktop::shell2::common::ios_logic::{frame_step, FrameStep};
        match frame_step(result) {
            FrameStep::Nothing => {}
            FrameStep::Repaint => self.needs_rerender = true,
            FrameStep::IncrementalRelayout => {
                // Run the incremental relayout classified by `frame_step`.
                let mut debug_messages = None;
                if let Err(e) = self.incremental_relayout_dispatching(
                    event::IncrementalRelayout::Restyle,
                    &mut debug_messages,
                ) {
                    log_error!(LogCategory::Layout, "[iOS] incremental relayout failed: {}", e);
                }
                self.common.request_relayout_only();
                self.needs_rerender = true;
            }
            FrameStep::Regenerate => {
                self.common
                    .request_regeneration(RelayoutReason::RefreshDom);
            }
        }
    }

    /// Pumps active `<webview>` delegates and queued operations when any webview is present.
    pub(crate) fn pump_webviews_if_any(&mut self) {
        let busy = self.common.layout_window.as_ref().is_some_and(|lw| {
            !lw.webviews.views().is_empty() || lw.webviews.has_pending_work()
        });
        if busy
            && PlatformWindow::pump_webviews(self)
                != azul_core::events::ProcessEventResult::DoNothing
        {
            self.needs_rerender = true;
        }
    }

    /// Drains queued UIKit VoiceOver actions and dispatches their callbacks (`LayoutWindow::process_accessibility_action`).
    /// Executed on the `CADisplayLink` tick rather than inline in UIKit callbacks to avoid mutating the tree mid-traversal.
    #[cfg(feature = "a11y")]
    pub fn process_accessibility_actions(&mut self) {
        if self.accessibility_adapter.take_escape() {
            go_back(self);
        }
        let mut actions = Vec::new();
        while let Some(action) = self.accessibility_adapter.poll_action() {
            actions.push(action);
        }
        if actions.is_empty() {
            return;
        }
        self.dispatch_accessibility_actions(actions);
        // Unconditional, like every desktop backend: Focus / Blur / the Scroll*
        // family map to no callback and return an empty affected set while
        // having genuinely changed what is on screen.
        self.request_redraw();
    }

    /// Rebuilds the UIKit `UIAccessibilityElement` list from the current layout (`accesskit` lacks a UIKit backend).
    #[cfg(feature = "a11y")]
    fn refresh_accessibility_tree(&mut self) {
        let Some(lw) = self.common.layout_window.as_ref() else {
            return;
        };
        // Skip rebuilding the UIKit element list when `update_a11y_tree` published no visible changes and `a11y_dirty` is unset.
        if !lw.a11y_manager.last_pass.published && !self.common.a11y_dirty {
            return;
        }
        let snapshot = lw.build_a11y_snapshot();
        let view = (&*self.ui_view as *const Object) as *mut Object;
        self.accessibility_adapter.update_snapshot(snapshot, view);
        self.common.a11y_dirty = false;
    }

    /// Runs a full layout regeneration and CPU render pass (mirrors `AndroidWindow::regenerate_layout()`).
    pub fn regenerate_layout_inner(
        &mut self,
    ) -> Result<crate::desktop::shell2::common::layout::LayoutRegenerateResult, String> {
        // Capture epoch before the pass so any `Update::RefreshDom` raised by lifecycle callbacks during the pass stays pending.
        let regen_epoch_seen = self.common.regen_epoch();

        // Take the relayout reason before borrowing `layout_window`.
        let relayout_reason = self.common.take_relayout_reason();

        let borrows = self.common.layout_borrows();
        let layout_window = borrows.layout_window.ok_or("No layout window")?;

        let debug_enabled = crate::desktop::shell2::common::debug_server::layout_trace_enabled(
            &borrows.settings.shell,
        );
        let mut debug_messages = if debug_enabled {
            Some(Vec::new())
        } else {
            None
        };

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

        if let Some(lw) = self.common.layout_window.as_ref() {
            self.cpu_backend
                .hit_tester
                .set_trace(lw.settings.window.trace_hit);
            self.cpu_backend
                .hit_tester
                .rebuild_from_layout_with_gpu(&lw.layout_results, Some(&lw.gpu_state_manager));
        }

        // Repopulate `common.cpu_hit_tester` so pointer events resolve targets against the new layout.
        self.common.rebuild_cpu_hit_tester();

        // A GPU window sends the display list to WebRender here; the next display tick draws it.
        if self.backend == RenderBackend::Gpu {
            self.gpu_send_frame();
        }

        // CPU-render the frame -- populates `self.cpu_backend.last_frame`,
        // ready for `displayLayer:` to blit into the layer (Sprint C-iOS).
        #[cfg(feature = "cpurender")]
        if self.backend == RenderBackend::Cpu {
            // Drain queued VirtualView updates (e.g., async map tiles) and rebuild the CPU hit tester.
            self.common.drain_virtual_view_updates();
            let ws = self.common.current_window_state();
            let width = ws.size.dimensions.width;
            let height = ws.size.dimensions.height;
            // THE factor of the window's frame (A10-17), not get_hidpi_factor().
            let dpi = azul_layout::window::present_geometry::frame_dpi_factor(ws.size.dpi);
            // Run per-frame content preparation (journal clock, image callbacks, scrollbar cache).
            if let Some(lw) = self.common.layout_window.as_mut() {
                lw.prepare_frame_cpu();
            }
            if let Some(lw) = self.common.layout_window.as_ref() {
                self.cpu_backend.render_frame(
                    lw,
                    &self.common.renderer_resources,
                    width,
                    height,
                    dpi,
                );
            }
            // As in `rerender_cpu`: the frame goes on the window's frame report.
            if let Some(lw) = self.common.layout_window.as_mut() {
                self.cpu_backend.record_last_frame_on(lw);
            }
        }

        // Refresh cached VoiceOver element list after layout/bounds updates.
        #[cfg(feature = "a11y")]
        self.refresh_accessibility_tree();

        self.common
            .clear_regeneration_unless_reraised(regen_epoch_seen);
        Ok(result)
    }
}

impl PlatformWindow for IOSWindow {
    /// Mobile windows are managed by the system shell and are never dragged
    /// by the application.
    fn handle_begin_interactive_move(&mut self) {}

    /// `WKWebView`s in the render view (`webview::IosWebViews`), made at the
    /// first call.
    fn webview_backend(
        &mut self,
    ) -> Option<&mut dyn crate::desktop::shell2::common::webview::WebViewBackend> {
        if self.webviews.is_none() {
            let view = &*self.ui_view as *const Object as *mut objc2::runtime::AnyObject;
            // SAFETY: the window's live render view; the retain keeps it for
            // the web views that are its subviews.
            let parent = unsafe { objc2::rc::Retained::retain(view) }?;
            self.webviews = Some(webview::IosWebViews::new(parent));
        }
        self.webviews
            .as_mut()
            .map(|views| views as &mut dyn crate::desktop::shell2::common::webview::WebViewBackend)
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
        RawWindowHandle::IOS(IOSHandle {
            ui_window: (&*self.ui_window as *const Object) as *mut c_void,
            ui_view: (&*self.ui_view as *const Object) as *mut c_void,
            ui_view_controller: (&*self.ui_view_controller as *const Object) as *mut c_void,
        })
    }

    fn prepare_callback_invocation(&mut self) -> event::InvokeSingleCallbackBorrows<'_> {
        // Pass the real `UIWindow` handle into `CallbackInfo` (needed by web-auth, document picker, and share sheets).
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

    /// The phone has one surface, so a second window of the app is a VIEW pushed over the first (`views.rs`), made at the
    /// next display tick - never in the middle of the pass that asked.
    fn queue_window_create(&mut self, options: WindowCreateOptions) {
        // A menu or a tooltip window is a popup of the desktop: here the app shows it as a popup of its own
        // page (`<transient-window>`) or opens a menu (`CallbackInfo::open_menu`); a view that covers the
        // screen would be the wrong answer to it.
        if matches!(
            options.window_state.flags.window_type,
            azul_core::window::WindowType::Menu | azul_core::window::WindowType::Tooltip
        ) {
            log_warn!(
                LogCategory::Window,
                "[iOS] a {:?} window cannot be opened on a phone: show the menu with CallbackInfo::open_menu and the rest \
                 as a <transient-window>",
                options.window_state.flags.window_type
            );
            return;
        }
        self.pending_views.push(options);
    }

    /// The back swipe closes the window on top when the app has one pushed (its `CloseRequested` callbacks may veto, as for
    /// a window of its own).
    fn pop_view(&mut self) -> bool {
        if !self.is_pushed_view() {
            return false;
        }
        let outcome = self.run_close_protocol("ios.back");
        if outcome.confirmed {
            self.pop_view_now();
        }
        true
    }

    /// The app asked to close the window it is in (`close_window()`): the tick runs the close protocol at its next turn.
    fn close_owed(&mut self) {
        self.view_close_owed = true;
    }

    /// Never reached: a window with one surface opens its menus INSIDE itself (`open_menu_inside_window`, the
    /// `CallbackChange::OpenMenu` arm), there is no OS menu window to show.
    fn show_menu_from_callback(
        &mut self,
        _menu: &azul_core::menu::Menu,
        _position: azul_core::geom::LogicalPosition,
        _anchor: Option<azul_core::geom::LogicalRect>,
    ) {
    }

    /// No tooltip window, on purpose: a tooltip is what a pointer resting over a control shows, and a touch screen has
    /// none (a finger held down is a long press, which opens the context menu).
    fn show_tooltip_window(&mut self, _tip: &azul_layout::tooltip::TooltipView) {}

    fn fade_tooltip_window(&mut self, _opacity: f32) {}

    fn hide_tooltip_window(&mut self) {}

    /// Syncs `WindowFlags::system_bars` with the view controller on change (UIKit owns window geometry).
    fn sync_window_state(&mut self) {
        let wanted = system_ui::ui_of_options(&self.common.current_window_state().flags.system_bars);
        if wanted != self.applied_system_ui {
            self.applied_system_ui = wanted;
            let view_controller = &*self.ui_view_controller as *const Object as *mut Object;
            // SAFETY: the shell's own view controller, on the main thread (window state is only written from there).
            unsafe { system_ui::apply(view_controller, wanted) };
        }
    }
}

// Text input and hardware keys
//
// Implements `UIKeyInput` (`hasText`, `insertText:`, `deleteBackward`) rather than `UITextInput`
// until full marked-text/preedit support is wired (partial `UITextInput` conformance crashes UIKit).

/// `UIKeyInput.hasText` -- whether there is text to delete.
extern "C" fn ui_has_text(_this: &Object, _cmd: Sel) -> bool {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return false;
    };
    window
        .common
        .layout_window
        .as_ref()
        .is_some_and(|lw| lw.text_edit_manager.get_editing_node_id().is_some())
}

/// `UIKeyInput.insertText:` -- committed text from the keyboard or IME.
extern "C" fn ui_insert_text(_this: &Object, _cmd: Sel, text: *mut Object) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    let s = unsafe { ns_string_to_rust(text) };
    if s.is_empty() {
        return;
    }
    if let Some(lw) = window.common.layout_window.as_mut() {
        // Use `commit_composition` so `CompositionEnd` carries the string (`UIKeyInput` lacks marked text).
        lw.text_edit_manager.commit_composition(s.clone());
        let _ = lw.record_text_input(&s);
    }
    let result = window.process_window_events(0);
    settle(window, result);
}

/// `UIKeyInput.deleteBackward` -- backspace (UIKit does not deliver backspace via key events).
extern "C" fn ui_delete_backward(_this: &Object, _cmd: Sel) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    if let Some(lw) = window.common.layout_window.as_mut() {
        if let Some(focused) = lw.focus_manager.get_focused_node().copied() {
            // `forward = false` deletes backward before the caret.
            lw.delete_selection(focused, false);
        }
    }
    let result = window.process_window_events(0);
    settle(window, result);
}

/// Plays a haptic request via `UIFeedbackGenerator` (main-thread only).
///
/// Reuses seven cached generators (five impact styles plus notification and selection) to avoid
/// Taptic Engine spin-up latency; omits `prepare()` since requests play immediately on arrival.
#[cfg(target_os = "ios")]
pub fn play_haptic(request: &azul_core::haptics::HapticRequest) {
    use azul_core::haptics::{HapticPattern, HapticTarget};

    // Route gamepad haptics to `GCController.haptics` (CoreHaptics), using motor locality and resolved duration.
    if let HapticTarget::Gamepad(pad) = request.target {
        crate::desktop::extra::gamepad::apple::rumble(
            pad,
            request.intensity_clamped(),
            request.rumble_duration_ms(),
            request.wants_strong_motor(),
        );
        return;
    }
    // The pen has no public actuator API on iOS (Apple Pencil Pro's is not
    // exposed), so anything else that is not the system target is skipped -
    // the documented contract on `HapticTarget`.
    if request.target != HapticTarget::System {
        return;
    }

    // UIImpactFeedbackStyle
    const STYLE_LIGHT: i64 = 0;
    const STYLE_MEDIUM: i64 = 1;
    const STYLE_HEAVY: i64 = 2;
    const STYLE_SOFT: i64 = 3;
    const STYLE_RIGID: i64 = 4;
    // UINotificationFeedbackType
    const NOTIFY_SUCCESS: i64 = 0;
    const NOTIFY_WARNING: i64 = 1;
    const NOTIFY_ERROR: i64 = 2;

    enum Play {
        Impact(i64),
        Notify(i64),
        Selection,
    }

    let play = match request.pattern {
        // Selection is its own generator, and the light discrete UI events
        // are what it is for.
        HapticPattern::Selection
        | HapticPattern::KeyPress
        | HapticPattern::KeyRelease
        | HapticPattern::TextHandleMove
        | HapticPattern::GestureStart
        | HapticPattern::GestureEnd => Play::Selection,
        // The five impact weights map 1:1 - the only platform where they do.
        HapticPattern::ImpactLight => Play::Impact(STYLE_LIGHT),
        HapticPattern::ImpactMedium => Play::Impact(STYLE_MEDIUM),
        HapticPattern::ImpactHeavy => Play::Impact(STYLE_HEAVY),
        HapticPattern::ImpactSoft => Play::Impact(STYLE_SOFT),
        HapticPattern::ImpactRigid => Play::Impact(STYLE_RIGID),
        // Notifications map 1:1 too.
        HapticPattern::Success => Play::Notify(NOTIFY_SUCCESS),
        HapticPattern::Warning => Play::Notify(NOTIFY_WARNING),
        HapticPattern::Error => Play::Notify(NOTIFY_ERROR),
        // No native equivalent: these degrade to an impact of matching
        // weight, which is what `HapticPattern::fallback` would reach anyway.
        HapticPattern::LongPress | HapticPattern::ContextClick | HapticPattern::Spin => {
            Play::Impact(STYLE_MEDIUM)
        }
        HapticPattern::Rise | HapticPattern::Fall => Play::Impact(STYLE_LIGHT),
    };

    unsafe {
        let generator = match play {
            Play::Impact(style) => impact_generator(style),
            Play::Notify(kind) => {
                let g = notification_generator();
                if !g.is_null() {
                    let _: () = msg_send![g, notificationOccurred: kind];
                }
                return;
            }
            Play::Selection => {
                let g = selection_generator();
                if !g.is_null() {
                    let _: () = msg_send![g, selectionChanged];
                }
                return;
            }
        };
        if generator.is_null() {
            return;
        }
        // Probe `impactOccurredWithIntensity:` (iOS 13+) before falling back to intensity-less impact.
        if msg_send![generator, respondsToSelector: sel!(impactOccurredWithIntensity:)] {
            let intensity = f64::from(request.intensity_clamped());
            let _: () = msg_send![generator, impactOccurredWithIntensity: intensity];
        } else {
            let _: () = msg_send![generator, impactOccurred];
        }
    }
}

/// One cached `UIImpactFeedbackGenerator` per style. Indexed by the
/// `UIImpactFeedbackStyle` value, which is why the array is 5 long.
#[cfg(target_os = "ios")]
unsafe fn impact_generator(style: i64) -> *mut Object {
    static mut IMPACT: [*mut Object; 5] = [ptr::null_mut(); 5];
    let Ok(idx) = usize::try_from(style) else {
        return ptr::null_mut();
    };
    if idx >= 5 {
        return ptr::null_mut();
    }
    if IMPACT[idx].is_null() {
        let Some(cls) = Class::get("UIImpactFeedbackGenerator") else {
            return ptr::null_mut();
        };
        let g: *mut Object = msg_send![cls, alloc];
        let g: *mut Object = msg_send![g, initWithStyle: style];
        IMPACT[idx] = g;
    }
    IMPACT[idx]
}

#[cfg(target_os = "ios")]
unsafe fn notification_generator() -> *mut Object {
    static mut NOTIFY: *mut Object = ptr::null_mut();
    if NOTIFY.is_null() {
        let Some(cls) = Class::get("UINotificationFeedbackGenerator") else {
            return ptr::null_mut();
        };
        let g: *mut Object = msg_send![cls, alloc];
        NOTIFY = msg_send![g, init];
    }
    NOTIFY
}

#[cfg(target_os = "ios")]
unsafe fn selection_generator() -> *mut Object {
    static mut SELECTION: *mut Object = ptr::null_mut();
    if SELECTION.is_null() {
        let Some(cls) = Class::get("UISelectionFeedbackGenerator") else {
            return ptr::null_mut();
        };
        let g: *mut Object = msg_send![cls, alloc];
        SELECTION = msg_send![g, init];
    }
    SELECTION
}

/// No-op off-device: the simulator targets build this file, but a host build
/// has no UIKit to talk to.
#[cfg(not(target_os = "ios"))]
pub fn play_haptic(_request: &azul_core::haptics::HapticRequest) {}

/// `UIKeyboardWillChangeFrameNotification` handler updating `SafeAreaInsets::keyboard`.
///
/// Observes `WillChangeFrame` (rather than `WillShow`/`WillHide`) to cover hardware-keyboard attach,
/// floating iPad keyboards, and language-bar height changes.
#[cfg(target_os = "ios")]
extern "C" fn ui_keyboard_frame_changed(this: &Object, _cmd: Sel, notification: *mut Object) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    let view = this as *const Object as *mut Object;

    let covered = unsafe {
        let info: *mut Object = msg_send![notification, userInfo];
        if info.is_null() {
            return;
        }
        let key: *mut Object = UIKeyboardFrameEndUserInfoKey;
        let value: *mut Object = msg_send![info, objectForKey: key];
        if value.is_null() {
            return;
        }
        // Ignore notifications from other apps' keyboards during iPad split-view multitasking.
        let local_key: *mut Object = UIKeyboardIsLocalUserInfoKey;
        let local_value: *mut Object = msg_send![info, objectForKey: local_key];
        let is_local: Option<bool> = if local_value.is_null() {
            None
        } else {
            let flag: bool = msg_send![local_value, boolValue];
            Some(flag)
        };
        if !crate::desktop::shell2::common::ios_logic::keyboard_event_is_ours(is_local) {
            return;
        }
        let frame_screen: CGRect = msg_send![value, CGRectValue];

        // Convert keyboard end frame from screen coordinates -> window -> view coordinates
        // (`fromWindow:nil` then `fromView:nil`) so split-view / Slide Over bounds compute accurately.
        let nil_object = ptr::null_mut::<Object>();
        let window_object: *mut Object = msg_send![view, window];
        let frame_in_window: CGRect = if window_object.is_null() {
            frame_screen
        } else {
            msg_send![window_object, convertRect: frame_screen fromWindow: nil_object]
        };
        let frame_local: CGRect =
            msg_send![view, convertRect: frame_in_window fromView: nil_object];
        let bounds: CGRect = msg_send![view, bounds];

        // Clamp overlap height to `[0, bounds.size.height]` (dismissed keyboards sit below the view).
        crate::desktop::shell2::common::ios_logic::keyboard_cover(
            bounds.origin.y + bounds.size.height,
            frame_local.origin.y,
            bounds.size.height,
        )
    };

    if let Some(lw) = window.common.layout_window.as_mut() {
        let previous = lw.safe_area_insets.keyboard;
        // Store `None` (not `Some(0)`) when uncovered so callers can distinguish absent keyboards.
        let mut after = lw.safe_area_insets;
        after.keyboard = crate::desktop::shell2::common::ios_logic::keyboard_inset(covered);
        if previous == after.keyboard {
            return;
        }
        // The one writer of the insets: it also scrolls the focused field above a keyboard that comes up.
        lw.set_safe_area_insets(after, azul_core::task::Instant::now(), true);
        log_debug!(
            LogCategory::Input,
            "[iOS] keyboard inset -> {:?}",
            lw.safe_area_insets.keyboard
        );
    }
    // The inset is layout input, so a change has to reach layout.
    window
        .common
        .request_regeneration(RelayoutReason::ModeChange);
}

/// `canBecomeFirstResponder` -- required for UIKit text input.
extern "C" fn ui_can_become_first_responder(_this: &Object, _cmd: Sel) -> bool {
    true
}

/// Shows or hides the software keyboard by requesting or resigning first responder (main-thread only).
/// Called from focus-driven input handling and the `CADisplayLink` explicit-request drain.
#[cfg(target_os = "ios")]
pub fn set_soft_keyboard_visible(visible: bool) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    let view = (&*window.ui_view as *const Object) as *mut Object;
    unsafe {
        // Attach editable `UITextInteraction` only while an editable node has focus.
        let interaction = window.text_interaction;
        if visible && !interaction.is_null() && !window.text_interaction_attached {
            let _: () = msg_send![view, addInteraction: interaction];
            window.text_interaction_attached = true;
            log_info!(
                LogCategory::Input,
                "[iOS] UITextInteraction attached (selection handles + loupe)"
            );
        }
        // Advisory request (responder chain may decline, e.g., during a system alert); bind bool for typed `msg_send!`.
        let accepted: bool = if visible {
            msg_send![view, becomeFirstResponder]
        } else {
            msg_send![view, resignFirstResponder]
        };
        if !visible && !interaction.is_null() && window.text_interaction_attached {
            let _: () = msg_send![view, removeInteraction: interaction];
            window.text_interaction_attached = false;
        }
        if !accepted {
            log_debug!(
                LogCategory::Input,
                "[iOS] soft keyboard visible={} refused by the responder chain",
                visible
            );
        }
    }
}

/// No-op off-device: the simulator targets build this file, but a host build
/// has no UIKit to talk to.
#[cfg(not(target_os = "ios"))]
pub fn set_soft_keyboard_visible(_visible: bool) {}

/// `pressesBegan:withEvent:` -- hardware keyboard (arrows, Escape, function keys) and tvOS remote input.
extern "C" fn ui_presses_began(this: &Object, _cmd: Sel, presses: *mut Object, event: *mut Object) {
    handle_presses(this, presses, true);
    // Still call super: UIKit routes unhandled presses up the responder chain
    // to the system, and swallowing them breaks the remote's Menu button.
    unsafe { forward_presses_to_super(this, PressPhase::Began, presses, event) };
}

extern "C" fn ui_presses_ended(this: &Object, _cmd: Sel, presses: *mut Object, event: *mut Object) {
    handle_presses(this, presses, false);
    unsafe { forward_presses_to_super(this, PressPhase::Ended, presses, event) };
}

/// `pressesCancelled:withEvent:` -- clears pressed key state when UIKit interrupts an active press sequence.
extern "C" fn ui_presses_cancelled(
    this: &Object,
    _cmd: Sel,
    presses: *mut Object,
    event: *mut Object,
) {
    handle_presses(this, presses, false);
    unsafe { forward_presses_to_super(this, PressPhase::Cancelled, presses, event) };
}

/// Copies an `NSString` into an owned `String` (UIKit `UTF8String` pointers expire with the autorelease pool).
unsafe fn ns_string_to_rust(s: *mut Object) -> String {
    if s.is_null() {
        return String::new();
    }
    let utf8: *const core::ffi::c_char = msg_send![s, UTF8String];
    if utf8.is_null() {
        return String::new();
    }
    core::ffi::CStr::from_ptr(utf8)
        .to_string_lossy()
        .into_owned()
}

/// Maps a USB HID usage code (`UIPress.key.keyCode`) to `VirtualKeyCode`.
fn ios_hid_keycode_to_virtual(code: i64) -> Option<azul_core::window::VirtualKeyCode> {
    use azul_core::window::VirtualKeyCode as V;
    Some(match code {
        0x4F => V::Right,
        0x50 => V::Left,
        0x51 => V::Down,
        0x52 => V::Up,
        0x28 => V::Return,
        0x29 => V::Escape,
        0x2A => V::Back,
        0x2B => V::Tab,
        0x2C => V::Space,
        0x4A => V::Home,
        0x4D => V::End,
        0x4B => V::PageUp,
        0x4E => V::PageDown,
        0x49 => V::Insert,
        0x4C => V::Delete,
        0x3A..=0x45 => match code {
            0x3A => V::F1,
            0x3B => V::F2,
            0x3C => V::F3,
            0x3D => V::F4,
            0x3E => V::F5,
            0x3F => V::F6,
            0x40 => V::F7,
            0x41 => V::F8,
            0x42 => V::F9,
            0x43 => V::F10,
            0x44 => V::F11,
            _ => V::F12,
        },
        _ => return None,
    })
}

/// `UIKeyModifierAlphaShift` (Caps Lock; UIKit modifier flags start at `1 << 16`, followed by Shift/Control/Alternate/Command/NumericPad).
const UI_KEY_MODIFIER_ALPHA_SHIFT: u64 = 1 << 16;

fn handle_presses(_this: &Object, presses: *mut Object, is_down: bool) {
    use azul_core::window::OptionVirtualKeyCode;

    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    unsafe {
        let enumerator: *mut Object = msg_send![presses, objectEnumerator];
        loop {
            let press: *mut Object = msg_send![enumerator, nextObject];
            if press.is_null() {
                break;
            }
            // `key` is nil for non-keyboard presses (e.g., remote Select or Menu buttons).
            let key: *mut Object = msg_send![press, key];
            if key.is_null() {
                continue;
            }
            // Read live `modifierFlags` from `key` (covers modifiers changed while backgrounded).
            let flags: u64 = msg_send![key, modifierFlags];

            let code: i64 = msg_send![key, keyCode];
            let Some(vk) = ios_hid_keycode_to_virtual(code) else {
                continue;
            };
            let ks = window.common.keyboard_state_mut();
            if is_down {
                ks.current_virtual_keycode = OptionVirtualKeyCode::Some(vk);
                // Maintain `pressed_virtual_keycodes` so `sync_modifiers()` updates modifier flags for shortcuts.
                let mut v = ks.pressed_virtual_keycodes.clone().into_library_owned_vec();
                if !v.iter().any(|c| *c == vk) {
                    v.push(vk);
                }
                ks.pressed_virtual_keycodes = v.into();
            } else {
                ks.current_virtual_keycode = OptionVirtualKeyCode::None;
                let mut v = ks.pressed_virtual_keycodes.clone().into_library_owned_vec();
                v.retain(|c| *c != vk);
                ks.pressed_virtual_keycodes = v.into();
            }

            // Caps lock is NOT derivable from the pressed set - a lock is a
            // toggle that no key event describes - so it comes from the OS,
            // exactly as it does on macOS, X11 and Windows.
            ks.locks.caps_lock = flags & UI_KEY_MODIFIER_ALPHA_SHIFT != 0;

            ks.sync_modifiers();
        }
    }
    let result = window.process_window_events(0);
    settle(window, result);
}

/// Applies the `ProcessEventResult` returned by input handlers via [`IOSWindow::apply_event_result`].
fn settle(window: &mut IOSWindow, result: azul_core::events::ProcessEventResult) {
    window.apply_event_result(result);
}

/// Release every key the shell holds down (the app went inactive): snapshot, empty the pressed
/// set, one pass so the callbacks see the key-ups.
fn release_pressed_keys(window: &mut IOSWindow) {
    let held = {
        let ks = window.common.keyboard_state_mut();
        !ks.pressed_virtual_keycodes.is_empty()
    };
    if !held {
        return;
    }
    window.snapshot_window_state_baseline("ios.release_pressed_keys");
    {
        let ks = window.common.keyboard_state_mut();
        ks.current_virtual_keycode = azul_core::window::OptionVirtualKeyCode::None;
        ks.pressed_virtual_keycodes = Vec::<azul_core::window::VirtualKeyCode>::new().into();
        ks.sync_modifiers();
    }
    let result = window.process_window_events(0);
    settle(window, result);
}

/// Forwards unhandled key presses up the responder chain to `super` (preserving tvOS Menu button navigation).
unsafe fn forward_presses_to_super(
    this: &Object,
    phase: PressPhase,
    presses: *mut Object,
    event: *mut Object,
) {
    // UIView itself (a constant), not `[self superclass]`: see `layout_subviews`.
    let this_mut = this as *const Object as *mut Object;
    match phase {
        PressPhase::Began => {
            let _: () =
                msg_send![super(this_mut, class!(UIView)), pressesBegan: presses withEvent: event];
        }
        PressPhase::Ended => {
            let _: () =
                msg_send![super(this_mut, class!(UIView)), pressesEnded: presses withEvent: event];
        }
        PressPhase::Cancelled => {
            let _: () = msg_send![
                super(this_mut, class!(UIView)),
                pressesCancelled: presses
                       withEvent: event
            ];
        }
    }
}

/// Which `UIResponder` press method is being forwarded to `super`.
#[derive(Clone, Copy)]
enum PressPhase {
    Began,
    Ended,
    Cancelled,
}

// Apple Pencil interactions (squeeze and double-tap arrive via `UIPencilInteraction`, not touches)

/// `UIPencilInteractionDelegate.pencilInteractionDidTap:` -- Pencil 2+ barrel double-tap.
extern "C" fn pencil_did_tap(_this: &Object, _cmd: Sel, _interaction: *mut Object) {
    inject_pen_gesture(false);
}

/// `UIPencilInteractionDelegate.pencilInteraction:didReceiveTap:` -- iOS 17.5+ replacement for `pencilInteractionDidTap:`.
extern "C" fn pencil_did_receive_tap(
    _this: &Object,
    _cmd: Sel,
    _interaction: *mut Object,
    _tap: *mut Object,
) {
    inject_pen_gesture(false);
}

/// `UIPencilInteractionDelegate.pencilInteraction:didReceiveSqueeze:` -- Pencil Pro squeeze (acts only on `Ended`).
extern "C" fn pencil_did_squeeze(
    _this: &Object,
    _cmd: Sel,
    _interaction: *mut Object,
    squeeze: *mut Object,
) {
    // UIPencilInteraction.Squeeze.Phase: 0 = began, 1 = changed, 2 = ended,
    // 3 = cancelled.
    let phase: i64 = unsafe { msg_send![squeeze, phase] };
    if phase != 2 {
        return;
    }
    inject_pen_gesture(true);
}

/// Dispatches an Apple Pencil barrel gesture through the pen input state.
fn inject_pen_gesture(is_squeeze: bool) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    if let Some(lw) = window.common.layout_window.as_mut() {
        lw.gesture_drag_manager.note_pen_barrel_gesture(is_squeeze);
    }
    let result = window.process_window_events(0);
    settle(window, result);
}
