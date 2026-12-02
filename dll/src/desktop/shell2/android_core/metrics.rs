//! Display density, logical pixel, and device pixel conversions matching the layout engine.
//!
//! Android reports `densityDpi` (`160` = mdpi). The shell derives `dpi = density * 96 / 160`
//! and applies one shared [`frame_factor`] (`dpi / 96`, matching `present_geometry::frame_dpi_factor`)
//! across window sizing, touch input, and insets so `ceil(logical * factor)` matches the surface
//! pixel size without compositor resampling or touch drift on non-multiple-of-5 densities.

/// Maximum accepted Android display density (`1280` dpi = `8x` mdpi); higher driver reports are capped and logged.
pub const MAX_DENSITY: u32 = 1280;

/// Converts Android `density` dpi to engine `dpi` (`density * 96 / 160`, rounded, min `1`),
/// treating `0` as mdpi (`160`) and clamping at [`MAX_DENSITY`] to prevent overflow.
#[must_use]
pub fn dpi_of_density(density: u32) -> u32 {
    let density = if density == 0 { 160 } else { density.min(MAX_DENSITY) };
    // 96 / 160 = 3 / 5, in integers: no float, no ulp
    let dpi = (density * 3 + 2) / 5;
    dpi.max(1)
}

/// The factor of a window's frame: `dpi / 96` (1.0 for a `dpi` of 0, a window that was never told).
#[must_use]
pub fn frame_factor(dpi: u32) -> f32 {
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

/// The frame's length in device pixels for `logical` logical pixels at `factor`: the engine's formula
/// (`CpuBackend::render_frame`).
#[must_use]
pub fn frame_len_px(logical: f32, factor: f32) -> u32 {
    (logical * factor).ceil() as u32
}

/// Returns the largest `f32` logical length at or below `px / factor` whose `ceil(len * factor)`
/// equals `px` (matching `present_geometry::logical_len_for_px`).
#[must_use]
pub fn logical_len_for_px(px: u32, factor: f32) -> f32 {
    if !(factor > 0.0) {
        return px as f32;
    }
    let mut len = px as f32 / factor;
    for _ in 0..4 {
        if !(len > 0.0) || frame_len_px(len, factor) <= px {
            break;
        }
        len = f32::from_bits(len.to_bits() - 1);
    }
    len
}

/// A window of `px_w` x `px_h` device pixels at `dpi`, as the logical size to store: every dimension
/// renders to exactly the pixels the window has.
#[must_use]
pub fn logical_size(px_w: i32, px_h: i32, dpi: u32) -> (f32, f32) {
    let factor = frame_factor(dpi);
    (
        logical_len_for_px(px_w.max(0) as u32, factor),
        logical_len_for_px(px_h.max(0) as u32, factor),
    )
}

/// A device pixel position or length as logical pixels (a touch, an inset, a gesture's centre).
#[must_use]
pub fn to_logical(px: f32, dpi: u32) -> f32 {
    px / frame_factor(dpi)
}

#[cfg(test)]
#[path = "metrics_test.rs"]
mod tests;

// Where the engine is built (the dll crate's own test run), the copies above are checked against it.
#[cfg(all(test, feature = "azul-layout"))]
#[path = "metrics_engine_test.rs"]
mod engine_tests;
