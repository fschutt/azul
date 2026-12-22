//! Platform camera-capture backend registration. The capture seam
//! (`azul_layout::widgets::capture_common`) calls the registered backend;
//! without one, `CameraWidget` shows a test pattern.
//!
//! Linux registers a v4l2 backend (libv4l2 dlopen'd at runtime - no static
//! link, so it cross-compiles and only fails gracefully at runtime if libv4l2
//! is absent), macOS AVFoundation, Windows Media Foundation, Android Camera2.

#[cfg(all(target_os = "android", feature = "ndk-sys"))]
mod android;
/// Which camera, which size, how far to turn: the arithmetic of a phone's camera.
#[cfg(any(
    test,
    all(target_os = "android", feature = "ndk-sys"),
    all(target_os = "ios", feature = "objc2-av-foundation")
))]
// The iPhone turns its pictures itself: it needs the choice of the camera only.
#[cfg_attr(target_os = "ios", allow(dead_code))]
mod geometry;
/// TCC authorization gate shared by the AVFoundation camera + mic backends
/// and the macOS permission manager (`extra/permission/macos.rs`).
#[cfg(all(
    any(target_os = "macos", target_os = "ios"),
    feature = "objc2-av-foundation"
))]
pub mod avf_auth;
/// `pub(crate)`: the ScreenCaptureKit backend publishes its pixel buffers
/// through the same `publish_pixel_buffer`.
#[cfg(all(
    any(target_os = "macos", target_os = "ios"),
    feature = "objc2-av-foundation"
))]
pub(crate) mod avfoundation;
#[cfg(target_os = "linux")]
mod v4l2;
#[cfg(target_os = "windows")]
mod windows;

/// Registers the platform camera backend with the capture seam once (`OnceLock`),
/// called by `App::run` with the App's services (`extra::ensure_platform_backends`), before the first window.
/// Without a registered backend, `CameraWidget` shows its test pattern.
pub fn ensure_camera_backend() {
    #[cfg(target_os = "linux")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!("[camera] registering v4l2 backend (libv4l2 → RGB24 → RGBA)");
            azul_layout::widgets::capture_common::register_camera_backend(
                azul_layout::widgets::capture_common::CaptureVTable {
                    open: v4l2::open,
                    read: v4l2::read,
                    close: v4l2::close,
                    reconfigure: None,
                },
            );
        });
    }
    #[cfg(target_os = "windows")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!("[camera] registering Windows Media Foundation backend → RGBA");
            azul_layout::widgets::capture_common::register_camera_backend(
                azul_layout::widgets::capture_common::CaptureVTable {
                    open: windows::open,
                    read: windows::read,
                    close: windows::close,
                    reconfigure: None,
                },
            );
        });
    }
    #[cfg(all(
        any(target_os = "macos", target_os = "ios"),
        feature = "objc2-av-foundation"
    ))]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!("[camera] registering AVFoundation backend (NV12 / BGRA as captured)");
            azul_layout::widgets::capture_common::register_camera_backend(
                azul_layout::widgets::capture_common::CaptureVTable {
                    open: avfoundation::open,
                    read: avfoundation::read,
                    close: avfoundation::close,
                    reconfigure: Some(avfoundation::reconfigure),
                },
            );
        });
    }
    #[cfg(all(target_os = "android", feature = "ndk-sys"))]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            // Registration line for parity with the other arms — this was the
            // only backend that registered without announcing itself.
            crate::plog_info!("[camera] registering Android NDK Camera2 backend → RGBA");
            azul_layout::widgets::capture_common::register_camera_backend(
                azul_layout::widgets::capture_common::CaptureVTable {
                    open: android::open,
                    read: android::read,
                    close: android::close,
                    reconfigure: None,
                },
            );
        });
    }
}
