//! Surface Dial input via WinRT `RadialController`.
//!
//! Uses `IRadialControllerInterop::CreateForWindow(hwnd)` (requiring `Win32_UI_Input_Radial`)
//! instead of UWP's `CreateForCurrentView`. Reports real `RotationDeltaInDegrees` and screen
//! contact coordinates (when used on a Surface Studio display); returns `None` when Dial support
//! is absent.

use azul_core::geom::{LogicalPosition, OptionLogicalPosition};
use windows::{
    core::Interface,
    Foundation::TypedEventHandler,
    Win32::UI::Input::Radial::IRadialControllerInterop,
    UI::Input::{
        RadialController, RadialControllerButtonClickedEventArgs,
        RadialControllerRotationChangedEventArgs,
    },
};

use crate::{desktop::shell2::common::debug_server::LogCategory, log_debug};

/// Keeps the WinRT `RadialController` alive for the window's lifetime so the app stays registered in the Dial menu.
pub struct RadialControllerOwner {
    _controller: RadialController,
}

/// Push one dial update into the engine, resolving the window from its HWND
/// the way `dnd.rs` and `direct_manipulation.rs` do - the event handler
/// outlives any borrow the shell could hand it.
fn emit_dial(hwnd: isize, delta_rad: f32, pressed: bool, contact: OptionLogicalPosition) {
    let hwnd_t = hwnd as super::dlopen::HWND;
    let Some(window_ptr) = super::registry::get_window(hwnd_t) else {
        return;
    };
    // SAFETY: the registry holds the live `Box::into_raw` pointer, which is
    // how every other callback in this shell reaches its window.
    let window: &mut super::Win32Window = unsafe { &mut *window_ptr };

    if let Some(ref mut lw) = window.common.layout_window {
        lw.gesture_drag_manager
            .update_dial_state(azul_layout::managers::gesture::DialState {
                // Windows exposes no per-dial id; a machine pairs one Dial.
                device_id: 0,
                delta_rad,
                // API reports continuous angular deltas without discrete detent boundaries.
                detent_count: 0.0,
                pressed,
                contact_position: contact,
            });
    }
    let result = super::PlatformWindow::process_window_events(window, 0);
    window.route_main_window_result(hwnd_t, result);
}

impl RadialControllerOwner {
    /// Creates a `RadialController` for `hwnd` and subscribes to rotation and click events; returns `None` if unsupported.
    pub fn new(hwnd: isize) -> Option<Self> {
        let hwnd_t = windows::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void);

        // Use IRadialControllerInterop to bind a WinRT RadialController to a desktop HWND.
        let interop: IRadialControllerInterop =
            windows::core::factory::<RadialController, IRadialControllerInterop>().ok()?;
        let controller: RadialController = unsafe { interop.CreateForWindow(hwnd_t) }.ok()?;

        // Rotation. `RotationDeltaInDegrees` is a real angular delta, so this
        // is the one backend where `delta_rad` is honest rather than zero.
        let rotation_handler = TypedEventHandler::<
            RadialController,
            RadialControllerRotationChangedEventArgs,
        >::new(move |_sender, args| {
            if let Some(args) = args.as_ref() {
                let degrees = args.RotationDeltaInDegrees().unwrap_or(0.0);
                // A contact point only exists when the Dial is ON the screen -
                // a Surface Studio. Off-screen use has none, which is why the
                // field is an Option rather than a zero.
                let contact = args
                    .Contact()
                    .ok()
                    .and_then(|c| c.Position().ok())
                    .map_or(OptionLogicalPosition::None, |p| {
                        OptionLogicalPosition::Some(LogicalPosition::new(p.X, p.Y))
                    });
                emit_dial(hwnd, (degrees as f32).to_radians(), false, contact);
            }
            Ok(())
        });
        controller.RotationChanged(&rotation_handler).ok()?;

        // ButtonClicked is an edge event with no matching release; pressed=true triggers DialClick.
        let click_handler = TypedEventHandler::<
            RadialController,
            RadialControllerButtonClickedEventArgs,
        >::new(move |_sender, args| {
            if let Some(args) = args.as_ref() {
                let contact = args
                    .Contact()
                    .ok()
                    .and_then(|c| c.Position().ok())
                    .map_or(OptionLogicalPosition::None, |p| {
                        OptionLogicalPosition::Some(LogicalPosition::new(p.X, p.Y))
                    });
                emit_dial(hwnd, 0.0, true, contact);
            }
            Ok(())
        });
        controller.ButtonClicked(&click_handler).ok()?;

        log_debug!(LogCategory::Input, "[Win32] RadialController created");
        Some(Self {
            _controller: controller,
        })
    }
}
