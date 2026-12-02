//! Basic CSS property types and parsing primitives re-exported for `layout`, `style`, and
//! `property` modules.
//!
//! Modules: `angle`, `animation`, `color`, `direction`, `error`, `font`,
//! `font_variation`, `geometry`, `length`, `pixel`, `time`; `font_shorthand` and `parse` use qualified paths.

pub mod angle;
pub mod animation;
pub mod color;
pub mod direction;
pub mod error;
pub mod font;
/// The `font`, `font-variant` and `font-synthesis` shorthands - not glob-re-exported because
/// its items are meant to be used via qualified paths.
///
pub mod font_shorthand;
pub mod font_variation;
pub mod geometry;
pub mod length;
/// Shared low-level parsing helpers - not glob-re-exported because its
/// items are meant to be used via qualified paths.
pub mod parse;
pub mod pixel;
pub mod time;

pub use self::{
    angle::*,
    animation::*,
    color::*,
    direction::*,
    error::*,
    font::*,
    font_variation::*,
    geometry::*,
    length::*,
    parse::{parse_image, CssImageParseError, CssImageParseErrorOwned},
    pixel::*,
    time::*,
};
