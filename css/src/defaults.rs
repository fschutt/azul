//! Aggregated const default values for typed CSS properties.
//!
//! Wraps raw scalar defaults (such as [`crate::props::basic::pixel::DEFAULT_FONT_SIZE`]) in
//! typed property structs (`StyleFontSize`, `StyleTextColor`) for reuse at const time.

use crate::props::{
    basic::{color::ColorU, font::StyleFontSize, pixel::PixelValue},
    style::StyleTextColor,
};

/// Default font size (`16px`) used when no explicit size is specified.
///
/// The numeric value matches [`crate::props::basic::pixel::DEFAULT_FONT_SIZE`].
pub static DEFAULT_FONT_SIZE: StyleFontSize = StyleFontSize {
    inner: PixelValue::const_px(16),
};

/// Default font family identifier used as a fallback.
pub const DEFAULT_FONT_ID: &str = "serif";

/// Default text color (opaque black).
pub static DEFAULT_TEXT_COLOR: StyleTextColor = StyleTextColor {
    inner: ColorU {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    },
};
