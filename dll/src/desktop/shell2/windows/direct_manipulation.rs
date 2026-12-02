//! Precision-touchpad pinch and pan via Windows DirectManipulation.
//!
//! Coexists with Ctrl+wheel pinch synthesis: DirectManipulation provides continuous two-finger
//! scale and pan deltas exclusively from touchpads (Ctrl+wheel is quantized to 10% steps and
//! indistinguishable from Ctrl+mouse-wheel). Uses `MANUALUPDATE` so the shell's frame loop pumps
//! `Update()` rather than DirectManipulation driving its own clock/thread. Returns `None`/no-ops
//! quietly on Server SKUs or hardware without DirectManipulation so Ctrl+wheel continues working.

use windows::{
    core::{implement, Interface, Ref, Result as WinResult},
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::DirectManipulation::{
            DirectManipulationManager, IDirectManipulationContent, IDirectManipulationManager,
            IDirectManipulationUpdateManager, IDirectManipulationViewport,
            IDirectManipulationViewportEventHandler, IDirectManipulationViewportEventHandler_Impl,
            DIRECTMANIPULATION_CONFIGURATION_INTERACTION, DIRECTMANIPULATION_CONFIGURATION_SCALING,
            DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X,
            DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y, DIRECTMANIPULATION_STATUS,
            DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE,
        },
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    },
};

use crate::{desktop::shell2::common::debug_server::LogCategory, log_debug};

/// Cumulative scale last reported for the active gesture, or `0.0` between gestures (distinguishes
/// the initial `began` update from settling noise). Process-global because DirectManipulation
/// drives one desktop gesture at a time and callbacks only receive the window `HWND`.
static LAST_SCALE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0); // 0.0f32 bits

/// `Some(began)` for an absolute scale worth reporting; `None` for a change
/// under a per-mille against the last report (DirectManipulation settling, or
/// a two-finger pan that does not zoom at all).
fn note_scale(absolute: f32) -> Option<bool> {
    let prev = f32::from_bits(LAST_SCALE.load(core::sync::atomic::Ordering::Relaxed));
    let began = prev <= 0.0;
    let base = if began { 1.0 } else { prev };
    if (absolute / base - 1.0).abs() < 0.001 {
        return None;
    }
    LAST_SCALE.store(absolute.to_bits(), core::sync::atomic::Ordering::Relaxed);
    Some(began)
}

fn reset_scale() {
    LAST_SCALE.store(0, core::sync::atomic::Ordering::Relaxed);
}

/// The COM callback object. Holds only the HWND and resolves the owning window
/// lazily, exactly as `dnd.rs`'s `FileDropTarget` does - a COM object outlives
/// any borrow the shell could hand it.
#[implement(IDirectManipulationViewportEventHandler)]
struct DmEventHandler {
    hwnd: isize,
}

#[allow(non_snake_case)]
impl IDirectManipulationViewportEventHandler_Impl for DmEventHandler_Impl {
    fn OnViewportStatusChanged(
        &self,
        _viewport: Ref<IDirectManipulationViewport>,
        current: DIRECTMANIPULATION_STATUS,
        _previous: DIRECTMANIPULATION_STATUS,
    ) -> WinResult<()> {
        // Any transition out of `RUNNING` ends the gesture so the next update starts a new one.
        const RUNNING: i32 = 4;
        if current.0 != RUNNING {
            reset_scale();
        }
        Ok(())
    }

    fn OnViewportUpdated(&self, _viewport: Ref<IDirectManipulationViewport>) -> WinResult<()> {
        Ok(())
    }

    fn OnContentUpdated(
        &self,
        _viewport: Ref<IDirectManipulationViewport>,
        content: Ref<IDirectManipulationContent>,
    ) -> WinResult<()> {
        let Some(content) = content.as_ref() else {
            return Ok(());
        };
        // A 3x2 affine: [scale_x, shear_y, shear_x, scale_y, dx, dy].
        let mut transform = [0.0f32; 6];
        unsafe { content.GetContentTransform(&mut transform)? };
        let absolute = transform[0];
        if absolute <= 0.0 {
            return Ok(());
        }
        // Sub-per-mille changes are DirectManipulation settling, not the user
        // pinching; forwarding them would emit a pinch per frame while a
        // finger rests on the pad.
        let Some(began) = note_scale(absolute) else {
            return Ok(());
        };
        emit_pinch(self.hwnd, absolute, began);
        Ok(())
    }
}

/// Per-window DirectManipulation COM state; dropping detaches and releases the viewport.
pub struct DirectManipulationOwner {
    manager: IDirectManipulationManager,
    update_manager: IDirectManipulationUpdateManager,
    viewport: IDirectManipulationViewport,
    hwnd: HWND,
    cookie: u32,
}

impl DirectManipulationOwner {
    /// Creates and enables a viewport for `hwnd`, returning `None` on systems without
    /// DirectManipulation (e.g. Server SKUs or no touchpad stack) so Ctrl+wheel remains active.
    pub fn new(hwnd: isize, width: i32, height: i32) -> Option<Self> {
        let hwnd_t = HWND(hwnd as *mut core::ffi::c_void);
        unsafe {
            let manager: IDirectManipulationManager =
                CoCreateInstance(&DirectManipulationManager, None, CLSCTX_INPROC_SERVER).ok()?;
            let update_manager: IDirectManipulationUpdateManager =
                manager.GetUpdateManager().ok()?;
            // `MANUALUPDATE` drives the clock manually, so no frame-info provider is needed.
            let viewport: IDirectManipulationViewport =
                manager.CreateViewport(None, hwnd_t).ok()?;

            let config = DIRECTMANIPULATION_CONFIGURATION_INTERACTION
                | DIRECTMANIPULATION_CONFIGURATION_SCALING
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y;
            viewport.ActivateConfiguration(config).ok()?;
            viewport
                .SetViewportOptions(DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE)
                .ok()?;

            let handler: IDirectManipulationViewportEventHandler = DmEventHandler { hwnd }.into();
            let cookie = viewport.AddEventHandler(Some(hwnd_t), &handler).ok()?;

            let rect = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            viewport.SetViewportRect(&rect).ok()?;
            manager.Activate(hwnd_t).ok()?;
            viewport.Enable().ok()?;
            reset_scale();

            log_debug!(
                LogCategory::Input,
                "[Win32] DirectManipulation viewport enabled ({}x{})",
                width,
                height
            );
            Some(Self {
                manager,
                update_manager,
                viewport,
                hwnd: hwnd_t,
                cookie,
            })
        }
    }

    /// Registers a `WM_POINTERDOWN` contact ID so the viewport begins tracking the gesture.
    pub fn set_contact(&self, pointer_id: u32) {
        unsafe {
            let _ = self.viewport.SetContact(pointer_id);
        }
    }

    /// Advances the DirectManipulation state machine (required each frame under `MANUALUPDATE`).
    pub fn update(&self) {
        unsafe {
            // `MANUALUPDATE` drives the clock manually, so pass `None` frame info.
            let _ = self.update_manager.Update(None);
        }
    }

    /// Updates the viewport hit-test bounds after a window resize.
    pub fn resize(&self, width: i32, height: i32) {
        let rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        unsafe {
            let _ = self.viewport.SetViewportRect(&rect);
        }
    }
}

impl Drop for DirectManipulationOwner {
    fn drop(&mut self) {
        unsafe {
            let _ = self.viewport.RemoveEventHandler(self.cookie);
            let _ = self.viewport.Disable();
            let _ = self.viewport.Abandon();
            let _ = self.manager.Deactivate(self.hwnd);
        }
    }
}

/// Dispatches a pinch event to the window looked up from `hwnd` (COM objects outlive shell
/// borrows, matching `dnd.rs`).
fn emit_pinch(hwnd: isize, scale: f32, began: bool) {
    use azul_layout::managers::gesture::{DetectedPinch, NativeGestureEvent};

    let hwnd_t = hwnd as super::dlopen::HWND;
    let Some(window_ptr) = super::registry::get_window(hwnd_t) else {
        return;
    };
    // SAFETY: the registry holds the live `Box::into_raw` pointer for the
    // window, which is how every other callback in this shell reaches it.
    let window: &mut super::Win32Window = unsafe { &mut *window_ptr };

    // DirectManipulation reports only the transform, so use the cursor position (or window origin
    // if outside the window) as the pinch center.
    let center = window
        .common
        .current_window_state()
        .mouse_state
        .cursor_position
        .get_position()
        .unwrap_or(azul_core::geom::LogicalPosition::zero());

    const PINCH_NOMINAL_DISTANCE: f32 = 100.0;
    if let Some(ref mut lw) = window.common.layout_window {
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
    let result = super::PlatformWindow::process_window_events(window, 0);
    window.route_main_window_result(hwnd_t, result);
}
