//! Font traits that are always available, regardless of text_layout feature.
//!
//! These traits define the interface between the layout solver and the font system.
//! The actual implementations live in text3/cache.rs when text_layout feature is enabled.
//!
//! When `text_layout` + `font_loading` features are disabled, a stub module provides
//! minimal placeholder types so that downstream code can still reference these names.

use azul_core::geom::LogicalSize;

/// Backwards-compat alias for the inner `TextShapingCache` type.
/// The real struct was renamed to disambiguate it from
/// [`crate::solver3::cache::LayoutCache`] (the per-node 9+1-slot
/// layout cache). Internal callers that read this name continue to
/// resolve via the alias; new code should use `TextShapingCache`.
#[cfg(all(feature = "text_layout", feature = "font_loading"))]
pub use crate::text3::cache::TextShapingCache as LayoutCache;
#[cfg(all(feature = "text_layout", feature = "font_loading"))]
pub use crate::text3::script::Language;
#[cfg(all(feature = "text_layout", feature = "font_loading"))]
pub use crate::text3::{
    cache::{
        AvailableSpace, BidiDirection, ContentIndex, FontHash, FontManager, FontSelector,
        FontStyle, Glyph, ImageSource, InlineContent, InlineImage, InlineShape, LayoutError,
        LayoutFontMetrics, LayoutFragment, ObjectFit, SegmentAlignment, ShapeBoundary,
        ShapeDefinition, ShapedItem, Size, StyleProperties, StyledRun, TextShapingCache,
        UnifiedConstraints, UnifiedLayout, VerticalMetrics,
    },
    script::Script,
};

#[cfg(all(feature = "text_layout", feature = "font_loading"))]
pub type TextLayoutCache = TextShapingCache;

#[cfg(not(all(feature = "text_layout", feature = "font_loading")))]
pub use stub::TextLayoutCache;

/// Trait for types that support cheap, shallow cloning (e.g., reference-counted types).
pub trait ShallowClone {
    /// Create a shallow clone (increment reference count, don't copy data)
    #[must_use]
    fn shallow_clone(&self) -> Self;
}

/// Core trait for parsed fonts that can be used for text shaping and layout.
///
/// This trait abstracts over the actual font parsing implementation, allowing
/// the layout solver to work with different font backends.
pub trait ParsedFontTrait: Send + Clone + ShallowClone {
    /// Shape the given text into a sequence of glyphs using the font's shaping tables.
    /// # Errors
    ///
    /// Returns a `LayoutError` if the text cannot be shaped.
    fn shape_text(
        &self,
        text: &str,
        script: Script,
        language: Language,
        direction: BidiDirection,
        style: &StyleProperties,
    ) -> Result<Vec<Glyph>, LayoutError>;

    /// [`Self::shape_text`] under the text `settings` of the font manager the caller shapes
    /// for: the basis of the advances follows the hinting switches (`TextSettings::hinting`
    /// and `hint_light`). A face that has no use for them (a mock, a test font) shapes as
    /// [`Self::shape_text`] does, which is the default.
    ///
    /// # Errors
    ///
    /// Returns a `LayoutError` if the text cannot be shaped.
    fn shape_text_with(
        &self,
        text: &str,
        script: Script,
        language: Language,
        direction: BidiDirection,
        style: &StyleProperties,
        _settings: &crate::settings::TextSettings,
    ) -> Result<Vec<Glyph>, LayoutError> {
        self.shape_text(text, script, language, direction, style)
    }

    /// Hash of the font, necessary for breaking layouted glyphs into glyph runs
    fn get_hash(&self) -> u64;

    /// Returns the size of a glyph at the given font size, or `None` if the glyph is missing.
    fn get_glyph_size(&self, glyph_id: u16, font_size: f32) -> Option<LogicalSize>;

    /// The box of a glyph's outline in font units, y up: `[x_min, y_min, x_max, y_max]`
    /// (all zero for a glyph without an outline: a space). The display list takes the ink of
    /// a text run from it (`DisplayList::text_ink`). `None` - the default, and the answer
    /// for a glyph the face does not have - means "not known": the run then keeps the
    /// estimate of `DisplayListItem::visual_bounds`.
    fn glyph_ink_box(&self, _glyph_id: u16) -> Option<[i16; 4]> {
        None
    }

    /// Returns the glyph ID and horizontal advance of the hyphen character at the given font size.
    fn get_hyphen_glyph_and_advance(&self, font_size: f32) -> Option<(u16, f32)>;

    /// Returns the glyph ID and horizontal advance of the kashida (tatweel) character.
    fn get_kashida_glyph_and_advance(&self, font_size: f32) -> Option<(u16, f32)>;

    /// Returns whether the font contains a glyph for the given Unicode codepoint.
    fn has_glyph(&self, codepoint: u32) -> bool;

    /// Returns vertical metrics (ascent, descent, line gap) for a specific glyph.
    fn get_vertical_metrics(&self, glyph_id: u16) -> Option<VerticalMetrics>;

    /// Returns the global font metrics (ascent, descent, units per em, etc.).
    fn get_font_metrics(&self) -> LayoutFontMetrics;

    /// Returns the total number of glyphs in the font.
    fn num_glyphs(&self) -> u16;

    /// Returns the advance width of the space character (U+0020) in font units,
    /// or None if the font doesn't have a space glyph.
    fn get_space_width(&self) -> Option<usize>;

    /// Whether the face's GSUB offers the OpenType feature `tag` (`smcp`,
    /// `c2sc`) for `script` (its default language system). The shaper
    /// synthesizes small capitals for a face that answers no. A backend that
    /// cannot tell says yes: the feature is then asked for and, where the face
    /// lacks it, the text stays as it is.
    fn has_gsub_feature(&self, _script: Script, _tag: [u8; 4]) -> bool {
        true
    }

    /// The face's weight class (OS/2 `usWeightClass`, 100-900). The display
    /// list thickens text that asks for bold from a lighter face (synthetic
    /// bold). A backend that cannot tell says `None`, and its faces are
    /// drawn as they are.
    fn weight_class(&self) -> Option<u16> {
        None
    }

    /// The underline the face draws, as fractions of the em: `(position, thickness)`, the
    /// position the distance from the baseline down to the top of the underline (the `post`
    /// table's `underlinePosition` and `underlineThickness`). `None` for a face that names
    /// none (0 in the table) and for a backend that cannot tell: `from-font` is then `auto`.
    fn underline_metrics(&self) -> Option<(f32, f32)> {
        None
    }

    /// The strike-through the face draws, as fractions of the em: `(position, thickness)`, the
    /// position the distance from the baseline up to the top of the stroke (the OS/2 table's
    /// `yStrikeoutPosition` and `yStrikeoutSize`). `None` for a face that names none and for a
    /// backend that cannot tell: `from-font` is then `auto`.
    fn strikeout_metrics(&self) -> Option<(f32, f32)> {
        None
    }

    /// Whether the face has an italic or oblique design (OS/2 `fsSelection`, the slope of the
    /// caret). The display list slants text that asks for italic from a face that says `false`
    /// (synthetic italic). A backend that cannot tell says `None`, and its faces are drawn as
    /// they are.
    fn has_italic_design(&self) -> Option<bool> {
        None
    }
}

/// Trait for loading fonts from raw bytes.
///
/// This allows different font loading strategies (e.g., allsorts, freetype, mock)
/// to be used with the layout engine.
pub trait FontLoaderTrait<T>: Send + core::fmt::Debug {
    /// # Errors
    ///
    /// Returns a `LayoutError` if the font cannot be loaded.
    fn load_font(&self, font_bytes: &[u8], font_index: usize) -> Result<T, LayoutError>;
}

// When text_layout or font_loading is disabled, provide minimal stub types
#[cfg(not(all(feature = "text_layout", feature = "font_loading")))]
pub use stub::*;

#[cfg(not(all(feature = "text_layout", feature = "font_loading")))]
mod stub {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Script;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Language;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum FontStyle {
        Normal,
        Italic,
        Oblique,
    }

    /// Stub for BidiDirection when text_layout is disabled
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum BidiDirection {
        Ltr,
        Rtl,
    }

    #[derive(Debug, Clone)]
    pub struct StyleProperties;

    #[derive(Debug, Clone)]
    pub struct Glyph;

    #[derive(Debug, Clone, Copy)]
    pub struct VerticalMetrics {
        pub ascent: f32,
        pub descent: f32,
        pub line_gap: f32,
    }

    #[derive(Debug, Clone, Copy)]
    pub struct LayoutFontMetrics {
        pub ascent: f32,
        pub descent: f32,
        pub line_gap: f32,
        pub units_per_em: u16,
        pub x_height: Option<f32>,
        pub cap_height: Option<f32>,
    }

    #[derive(Debug, Clone)]
    pub struct LayoutError;

    #[derive(Debug, Clone)]
    pub struct FontSelector;

    #[derive(Debug)]
    pub struct FontManager;

    #[derive(Debug)]
    pub struct LayoutCache;

    // Additional stub types needed by solver3
    pub type ContentIndex = usize;
    pub type FontHash = u64;

    #[derive(Debug, Clone)]
    pub struct InlineContent;

    #[derive(Debug, Clone)]
    pub struct StyledRun;

    #[derive(Debug, Clone)]
    pub struct LayoutFragment;

    #[derive(Debug, Clone)]
    pub struct UnifiedConstraints;

    #[derive(Debug, Clone)]
    pub struct InlineImage;

    #[derive(Debug, Clone)]
    pub struct InlineShape;

    #[derive(Debug, Clone)]
    pub struct ShapeDefinition;

    #[derive(Debug, Clone)]
    pub struct ShapeBoundary;

    #[derive(Debug, Clone)]
    pub struct ShapedItem;

    #[derive(Debug, Clone)]
    pub enum ImageSource {
        Ref(azul_core::resources::ImageRef),
        Url(String),
        Data(std::sync::Arc<[u8]>),
        Svg(std::sync::Arc<str>),
        Placeholder(Size),
    }

    #[derive(Debug, Clone, Copy)]
    pub enum ObjectFit {
        Contain,
        Cover,
        Fill,
        None,
        ScaleDown,
    }

    #[derive(Debug, Clone, Copy)]
    pub enum SegmentAlignment {
        Start,
        Center,
        End,
    }

    #[derive(Debug, Clone)]
    pub struct UnifiedLayout;

    pub type TextLayoutCache = LayoutCache;

    pub type Size = azul_core::geom::LogicalSize;
}
