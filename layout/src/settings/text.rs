//! The settings of text: shaping, the fonts and the glyphs the CPU rasteriser draws.
//!
//! A `FontManager` owns one value (`FontManager::settings`), the shaping cache of a pass takes a
//! copy from it (`TextShapingCache::set_settings`), and the glyph cache of a window takes one
//! for the rasteriser (`GlyphCache::set_text_settings`). A manager made without settings has
//! the defaults, which is the behaviour of an empty environment: a library user (a PDF writer)
//! gets the shipped text, not a degraded one.
//!
//! The variables of the group are named in this file only; the code that uses a setting reads a
//! plain field.

use azul_css::env::EnvSource;

/// The settings of text.
///
/// `Default` is the behaviour of an empty environment: no trace, hinting by the platform default
/// (off on macOS, where CoreText never runs TrueType instructions; on elsewhere), light hinting
/// and sub-pixel glyph placement on, and the exact optical size of a variable face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct TextSettings {
    /// Pagination and font-chain timings to stderr (`AZ_PAGINATE_TRACE`).
    pub trace_paginate: bool,
    /// Trace the font resolution and the text flow to stderr (`AZ_TEXT_DEBUG`).
    pub trace_text: bool,
    /// Trace the garbage collection of fonts to stderr (`AZ_FONT_GC_TRACE`).
    pub trace_font_gc: bool,
    /// Trace the font-fallback segmentation of shaped text to stderr
    /// (`AZ_FONT_FALLBACK_DEBUG`).
    pub trace_font_fallback: bool,
    /// The negative-control knob of the shaping-cache identity test (`AZ_T2_SKIP_RESTAMP`): a
    /// hit hands back the cached group unmodified, the very defect the re-stamp fixed. Production
    /// never sets it.
    pub skip_restamp: bool,
    /// Run the font's TrueType hinting bytecode at all (`AZ_TEXT_HINTING`: `0` or `false` off,
    /// anything else on). The platform default is OFF on macOS and ON elsewhere.
    pub hinting: bool,
    /// Light hinting, CoreText style: the grid-fitted Y with the unhinted fractional X
    /// (`AZ_HINT_LIGHT`: `0` or `false` is the Windows-style full grid-fit). On by default.
    pub hint_light: bool,
    /// Place each glyph origin at a sub-pixel horizontal position instead of a whole pixel
    /// (`AZ_TEXT_SUBPIXEL`: `0` or `false` snaps). On by default.
    pub subpixel: bool,
    /// Draw a variable face with an `opsz` axis at the nearest of a few optical sizes
    /// ([`crate::text3::cache::OPTICAL_SIZE_STEPS`]) instead of at the used font size in whole CSS
    /// px (`AZ_OPTICAL_SIZE_STEPS`: `0` or `false` off, anything else on). A SCREEN switch: every
    /// optical size is another static instance of the face (about 12 ms of CPU for the system font
    /// of macOS and iOS), and a window that sets text from 17 px to 28 px would make one per
    /// size. Off by default, so that a library user and the PDF writer keep the exact size
    /// (`font-optical-sizing: auto` of CSS Fonts 4); the dll turns it on for its windows
    /// ([`Self::for_screen`]). An explicit `"opsz"` of `font-variation-settings` is never moved.
    pub quantize_optical_size: bool,
}

/// `AZ_OPTICAL_SIZE_STEPS`: `0` or `false` draws the variable faces of a window at the exact
/// optical size, anything else at the nearest step ([`TextSettings::quantize_optical_size`]).
pub const OPTICAL_SIZE_STEPS_VAR: &str = "AZ_OPTICAL_SIZE_STEPS";

/// Whether the TrueType hinting bytecode runs when nothing says: CoreText never executes
/// TrueType instructions (no macOS browser hints text), and running the untuned programs of the
/// Apple system fonts snapped single glyphs' stems and x-heights to other pixel rows than their
/// neighbours. `FreeType` and `ClearType` conventions expect grid-fitting, so Linux and Windows
/// keep it.
const PLATFORM_HINTING: bool = cfg!(not(target_os = "macos"));

/// The value of a switch that is on unless it says `0` or `false` (in any case).
fn on_unless_off(value: &str) -> bool {
    !(value == "0" || value.eq_ignore_ascii_case("false"))
}

impl Default for TextSettings {
    fn default() -> Self {
        Self {
            trace_paginate: false,
            trace_text: false,
            trace_font_gc: false,
            trace_font_fallback: false,
            skip_restamp: false,
            hinting: PLATFORM_HINTING,
            hint_light: true,
            subpixel: true,
            quantize_optical_size: false,
        }
    }
}

impl TextSettings {
    /// The settings `env` asks for. A trace is on when its variable is set to anything, an empty
    /// value included; the three glyph switches read their value.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        Self {
            trace_paginate: env.is_set("AZ_PAGINATE_TRACE"),
            trace_text: env.is_set("AZ_TEXT_DEBUG"),
            trace_font_gc: env.is_set("AZ_FONT_GC_TRACE"),
            trace_font_fallback: env.is_set("AZ_FONT_FALLBACK_DEBUG"),
            skip_restamp: env.is_set("AZ_T2_SKIP_RESTAMP"),
            hinting: env
                .var("AZ_TEXT_HINTING")
                .map_or(PLATFORM_HINTING, |v| on_unless_off(&v)),
            hint_light: env.var("AZ_HINT_LIGHT").is_none_or(|v| on_unless_off(&v)),
            subpixel: env.var("AZ_TEXT_SUBPIXEL").is_none_or(|v| on_unless_off(&v)),
            quantize_optical_size: env
                .var(OPTICAL_SIZE_STEPS_VAR)
                .is_some_and(|v| on_unless_off(&v)),
        }
    }

    /// These settings for the windows of an app: the optical sizes of a variable face are
    /// quantized ([`Self::quantize_optical_size`]) unless `env` says `AZ_OPTICAL_SIZE_STEPS=0`.
    /// [`Self::from_lookup`] leaves the switch off when the variable is not set, for the library
    /// user and the PDF writer; a window is a screen.
    #[must_use]
    pub fn for_screen(self, env: &dyn EnvSource) -> Self {
        Self {
            quantize_optical_size: env
                .var(OPTICAL_SIZE_STEPS_VAR)
                .is_none_or(|v| on_unless_off(&v)),
            ..self
        }
    }
}

#[cfg(test)]
#[path = "text_test.rs"]
mod tests;
