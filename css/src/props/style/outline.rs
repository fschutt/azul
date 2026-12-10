//! CSS properties for the outline of a box.
//!
//! Covers `outline-width`, `outline-style`, `outline-color` and `outline-offset`. The `outline`
//! shorthand sets the first three. An outline is drawn around the border edge of a box and takes
//! no room: it never moves a box, so none of these properties asks for a layout pass.
//!
//! `outline-style` has the styles of `border-style`, and `auto`, which is drawn as `solid`. An
//! `outline-color` with the value `currentcolor` (or none at all) is drawn in the text colour as it
//! is when painted. Types are consumed via the `CssProperty` enum in the CSS property system.

use alloc::string::String;

#[cfg(feature = "parser")]
use crate::props::{
    basic::{
        color::{parse_color_or_system_token, CssColorParseError, CssColorParseErrorOwned},
        pixel::{parse_pixel_value, CssPixelValueParseError, CssPixelValueParseErrorOwned},
    },
    style::border::{
        parse_border_style, parse_border_width_value, CssBorderStyleParseError,
        CssBorderStyleParseErrorOwned,
    },
};
use crate::props::{
    basic::{color::ColorU, pixel::PixelValue},
    formatter::PrintAsCssValue,
    style::border::BorderStyle,
};

// --- outline-width ---

/// CSS `outline-width` property: the thickness of the ring drawn around a box.
///
/// Defaults to `medium` (3px).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct OutlineWidth {
    /// Wrapped inner value for `OutlineWidth`.
    pub inner: PixelValue,
}

impl Default for OutlineWidth {
    fn default() -> Self {
        Self {
            inner: PixelValue::const_px(3),
        }
    }
}

impl PrintAsCssValue for OutlineWidth {
    fn print_as_css_value(&self) -> String {
        self.inner.print_as_css_value()
    }
}

// --- outline-style ---

/// CSS `outline-style` property: the line style of the ring drawn around a box.
///
/// Uses `BorderStyle` values (e.g. `none`, `solid`, `dotted`). `auto` is drawn as `solid`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct OutlineStyle {
    /// Wrapped inner value for `OutlineStyle`.
    pub inner: BorderStyle,
}

impl Default for OutlineStyle {
    fn default() -> Self {
        Self {
            inner: BorderStyle::None,
        }
    }
}

impl PrintAsCssValue for OutlineStyle {
    fn print_as_css_value(&self) -> String {
        self.inner.print_as_css_value()
    }
}

// --- outline-color ---

/// CSS `outline-color` property: the colour of the ring drawn around a box.
///
/// The initial value is `currentcolor`, which the property does not hold: a box with no
/// `outline-color` (or the value `currentcolor`, which the parser keeps as `initial`) draws its
/// outline in its text colour. The default of this type is only the value an `Exact` one starts
/// from.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct OutlineColor {
    /// Wrapped inner value for `OutlineColor`.
    pub inner: ColorU,
}

impl Default for OutlineColor {
    fn default() -> Self {
        Self {
            inner: ColorU::BLACK,
        }
    }
}

impl PrintAsCssValue for OutlineColor {
    fn print_as_css_value(&self) -> String {
        self.inner.to_css_value()
    }
}

// --- outline-offset ---

/// CSS `outline-offset` property: the gap between the border edge of a box and its outline.
///
/// Defaults to `0`. A negative offset draws the outline inside the border edge.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct OutlineOffset {
    /// Wrapped inner value for `OutlineOffset`.
    pub inner: PixelValue,
}

impl Default for OutlineOffset {
    fn default() -> Self {
        Self {
            inner: PixelValue::const_px(0),
        }
    }
}

impl PrintAsCssValue for OutlineOffset {
    fn print_as_css_value(&self) -> String {
        self.inner.print_as_css_value()
    }
}

// Formatting to Rust code
#[cfg(feature = "codegen")]
impl crate::codegen::format::FormatAsRustCode for OutlineWidth {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        format!(
            "OutlineWidth {{ inner: {} }}",
            crate::codegen::format::format_pixel_value(&self.inner)
        )
    }
}

#[cfg(feature = "codegen")]
impl crate::codegen::format::FormatAsRustCode for OutlineStyle {
    fn format_as_rust_code(&self, tabs: usize) -> String {
        format!(
            "OutlineStyle {{ inner: {} }}",
            self.inner.format_as_rust_code(tabs)
        )
    }
}

#[cfg(feature = "codegen")]
impl crate::codegen::format::FormatAsRustCode for OutlineColor {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        format!(
            "OutlineColor {{ inner: {} }}",
            crate::codegen::format::format_color_value(&self.inner)
        )
    }
}

#[cfg(feature = "codegen")]
impl crate::codegen::format::FormatAsRustCode for OutlineOffset {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        format!(
            "OutlineOffset {{ inner: {} }}",
            crate::codegen::format::format_pixel_value(&self.inner)
        )
    }
}

// Parsers

#[cfg(feature = "parser")]
pub mod parser {
    #[allow(clippy::wildcard_imports)]
    // parser submodule reuses the parent module's value types
    use super::*;

    /// Error returned when parsing a CSS `outline-width` value fails.
    #[derive(Clone, PartialEq, Eq)]
    pub enum OutlineWidthParseError<'a> {
        Pixel(CssPixelValueParseError<'a>),
    }
    impl_debug_as_display!(OutlineWidthParseError<'a>);
    impl_display! { OutlineWidthParseError<'a>, { Pixel(e) => format!("{}", e) }}
    impl_from! { CssPixelValueParseError<'a>, OutlineWidthParseError::Pixel }
    /// Owned parse error returned when parsing a CSS `outline width` value fails.
    #[derive(Debug, Clone, PartialEq, Eq)]
    #[repr(C, u8)]
    pub enum OutlineWidthParseErrorOwned {
        /// Parse error `pixel` while parsing `outline width`.
        Pixel(CssPixelValueParseErrorOwned),
    }
    impl OutlineWidthParseError<'_> {
        #[must_use]
        pub fn to_contained(&self) -> OutlineWidthParseErrorOwned {
            match self {
                OutlineWidthParseError::Pixel(e) => {
                    OutlineWidthParseErrorOwned::Pixel(e.to_contained())
                }
            }
        }
    }
    impl OutlineWidthParseErrorOwned {
        #[must_use]
        pub fn to_shared(&self) -> OutlineWidthParseError<'_> {
            match self {
                Self::Pixel(e) => OutlineWidthParseError::Pixel(e.to_shared()),
            }
        }
    }
    /// # Errors
    ///
    /// Returns an error if `input` is not a valid CSS `outline-width` value: a length, or one of
    /// `thin`, `medium` and `thick`.
    pub fn parse_outline_width(input: &str) -> Result<OutlineWidth, OutlineWidthParseError<'_>> {
        Ok(OutlineWidth {
            inner: parse_border_width_value(input)?,
        })
    }

    /// Error returned when parsing a CSS `outline-style` value fails.
    #[derive(Clone, PartialEq, Eq)]
    pub enum OutlineStyleParseError<'a> {
        Style(CssBorderStyleParseError<'a>),
    }
    impl_debug_as_display!(OutlineStyleParseError<'a>);
    impl_display! { OutlineStyleParseError<'a>, { Style(e) => format!("{}", e) }}
    impl_from! { CssBorderStyleParseError<'a>, OutlineStyleParseError::Style }
    /// Owned parse error returned when parsing a CSS `outline style` value fails.
    #[derive(Debug, Clone, PartialEq, Eq)]
    #[repr(C, u8)]
    pub enum OutlineStyleParseErrorOwned {
        /// Parse error `style` while parsing `outline style`.
        Style(CssBorderStyleParseErrorOwned),
    }
    impl OutlineStyleParseError<'_> {
        #[must_use]
        pub fn to_contained(&self) -> OutlineStyleParseErrorOwned {
            match self {
                OutlineStyleParseError::Style(e) => {
                    OutlineStyleParseErrorOwned::Style(e.to_contained())
                }
            }
        }
    }
    impl OutlineStyleParseErrorOwned {
        #[must_use]
        pub fn to_shared(&self) -> OutlineStyleParseError<'_> {
            match self {
                Self::Style(e) => OutlineStyleParseError::Style(e.to_shared()),
            }
        }
    }
    /// # Errors
    ///
    /// Returns an error if `input` is not a valid CSS `outline-style` value: a `border-style`
    /// value, or `auto`, which is drawn as `solid`.
    pub fn parse_outline_style(input: &str) -> Result<OutlineStyle, OutlineStyleParseError<'_>> {
        if input.trim().eq_ignore_ascii_case("auto") {
            return Ok(OutlineStyle {
                inner: BorderStyle::Solid,
            });
        }
        let style = parse_border_style(input)?;
        // `hidden` is a style of borders only (CSS UI 4 s4.2).
        if style == BorderStyle::Hidden {
            return Err(CssBorderStyleParseError::InvalidStyle(input).into());
        }
        Ok(OutlineStyle { inner: style })
    }

    /// Error returned when parsing a CSS `outline-color` value fails.
    #[derive(Clone, PartialEq)]
    pub enum OutlineColorParseError<'a> {
        Color(CssColorParseError<'a>),
    }
    impl_debug_as_display!(OutlineColorParseError<'a>);
    impl_display! { OutlineColorParseError<'a>, { Color(e) => format!("{}", e) }}
    impl_from! { CssColorParseError<'a>, OutlineColorParseError::Color }
    /// Owned parse error returned when parsing a CSS `outline color` value fails.
    #[derive(Debug, Clone, PartialEq)]
    #[repr(C, u8)]
    pub enum OutlineColorParseErrorOwned {
        /// Parse error `color` while parsing `outline color`.
        Color(CssColorParseErrorOwned),
    }
    impl OutlineColorParseError<'_> {
        #[must_use]
        pub fn to_contained(&self) -> OutlineColorParseErrorOwned {
            match self {
                OutlineColorParseError::Color(e) => {
                    OutlineColorParseErrorOwned::Color(e.to_contained())
                }
            }
        }
    }
    impl OutlineColorParseErrorOwned {
        #[must_use]
        pub fn to_shared(&self) -> OutlineColorParseError<'_> {
            match self {
                Self::Color(e) => OutlineColorParseError::Color(e.to_shared()),
            }
        }
    }
    /// # Errors
    ///
    /// Returns an error if `input` is not a valid CSS `outline-color` value.
    ///
    /// Accepts the `system:` color keywords. `currentcolor` is not a colour of its own: the
    /// property parser keeps it as `initial` (see `parse_css_property`).
    pub fn parse_outline_color(input: &str) -> Result<OutlineColor, OutlineColorParseError<'_>> {
        Ok(OutlineColor {
            inner: parse_color_or_system_token(input)?,
        })
    }

    /// Error returned when parsing a CSS `outline-offset` value fails.
    #[derive(Clone, PartialEq, Eq)]
    pub enum OutlineOffsetParseError<'a> {
        Pixel(CssPixelValueParseError<'a>),
    }
    impl_debug_as_display!(OutlineOffsetParseError<'a>);
    impl_display! { OutlineOffsetParseError<'a>, { Pixel(e) => format!("{}", e) }}
    impl_from! { CssPixelValueParseError<'a>, OutlineOffsetParseError::Pixel }
    /// Owned parse error returned when parsing a CSS `outline offset` value fails.
    #[derive(Debug, Clone, PartialEq, Eq)]
    #[repr(C, u8)]
    pub enum OutlineOffsetParseErrorOwned {
        /// Parse error `pixel` while parsing `outline offset`.
        Pixel(CssPixelValueParseErrorOwned),
    }
    impl OutlineOffsetParseError<'_> {
        #[must_use]
        pub fn to_contained(&self) -> OutlineOffsetParseErrorOwned {
            match self {
                OutlineOffsetParseError::Pixel(e) => {
                    OutlineOffsetParseErrorOwned::Pixel(e.to_contained())
                }
            }
        }
    }
    impl OutlineOffsetParseErrorOwned {
        #[must_use]
        pub fn to_shared(&self) -> OutlineOffsetParseError<'_> {
            match self {
                Self::Pixel(e) => OutlineOffsetParseError::Pixel(e.to_shared()),
            }
        }
    }
    /// # Errors
    ///
    /// Returns an error if `input` is not a valid CSS `outline-offset` value.
    pub fn parse_outline_offset(input: &str) -> Result<OutlineOffset, OutlineOffsetParseError<'_>> {
        Ok(OutlineOffset {
            inner: parse_pixel_value(input)?,
        })
    }
}

#[cfg(feature = "parser")]
pub use parser::*;

#[cfg(test)]
#[path = "outline_test.rs"]
mod outline_test;
