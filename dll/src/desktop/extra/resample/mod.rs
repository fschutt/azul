//! Platform-accelerated whole-frame resampling behind `capture_common::register_frame_resampler`.
//!
//! Backends must be pure, thread-safe functions producing output matching
//! `azul_layout::image_scale::resample_rgba` within rounding error so capture fan-out can invoke
//! them concurrently. macOS uses Accelerate's vectorized `vImageScale_ARGB8888`; other platforms
//! currently use the portable fallback.

#[cfg(target_os = "macos")]
pub mod macos;

/// Register the platform scaler once (`OnceLock`-guarded like the capture
/// backends). A no-op where no backend exists.
pub fn ensure_frame_resampler() {
    #[cfg(target_os = "macos")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!("[resample] registering Accelerate/vImage frame scaler");
            azul_layout::widgets::capture_common::register_frame_resampler(macos::resample_frame_rect);
        });
    }
}
