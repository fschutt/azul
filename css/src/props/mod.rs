//! CSS property value types, layout/style properties, parser, and formatter.
//! Re-exports [`PixelValueTaker`] for constructing dimension types.

// Helper macros used across property modules.
#[macro_use]
mod macros;

// Re-export PixelValueTaker trait so external crates can construct dimension types
pub use macros::PixelValueTaker;

// Public modules for different property categories.
pub mod basic;
pub mod layout;
pub mod style;

// The core CssProperty enum and its parser.
pub mod property;

// A trait for formatting properties back to CSS strings.
pub mod formatter;
