//! CSS properties for fonts, such as font-family, font-size, font-weight, and font-style.
//!
//! Also contains `FontRef` (reference-counted handle to parsed font data),
//! `FontMetrics` (OpenType font metrics from head/hhea/os2 tables), and
//! `Panose` (font classification).

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    cmp::Ordering,
    ffi::c_void,
    fmt,
    hash::{Hash, Hasher},
    num::ParseIntError,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering as AtomicOrdering},
};

use crate::props::basic::parse::UnclosedQuotesError;
#[cfg(feature = "parser")]
use crate::input_chars::normalize_input_text;
#[cfg(feature = "parser")]
use crate::props::basic::parse::{split_top_level, strip_quotes};
#[cfg(feature = "codegen")]
use crate::codegen::format::FormatAsRustCode;
use crate::{
    hash::GetHash,
    corety::{AzString, U8Vec},
    props::{
        basic::{
            error::{InvalidValueErr, InvalidValueErrOwned},
            length::FloatValue,
            pixel::{
                parse_pixel_value, CssPixelValueParseError, CssPixelValueParseErrorOwned,
                PixelValue,
            },
        },
        formatter::PrintAsCssValue,
    },
    system::SystemFontType,
};

// --- Font Weight ---

/// Represents the `font-weight` property (CSS Fonts 4 section 2.2): a number
/// from 1 to 1000, or `lighter` / `bolder`, which are relative to the parent's
/// weight.
///
/// `normal` is 400 and `bold` is 700 (`NORMAL`, `BOLD`); the
/// hundreds are constants too (`W100` to `W900`). The number
/// is a `FloatValue`, so `350` and `650.5` are weights like any other: a
/// variable font draws them exactly, a static family picks the face nearest
/// to them.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum StyleFontWeight {
    /// A weight from 1 to 1000.
    Number(FloatValue),
    /// One step lighter than the parent's weight.
    Lighter,
    /// One step bolder than the parent's weight.
    Bolder,
}

impl Default for StyleFontWeight {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl PrintAsCssValue for StyleFontWeight {
    fn print_as_css_value(&self) -> String {
        match self {
            Self::Lighter => "lighter".to_string(),
            Self::Bolder => "bolder".to_string(),
            Self::Number(weight) => {
                if *weight == FloatValue::const_new(400) {
                    "normal".to_string()
                } else if *weight == FloatValue::const_new(700) {
                    "bold".to_string()
                } else {
                    weight.to_string()
                }
            }
        }
    }
}

impl StyleFontWeight {
    /// `font-weight: 100` (thin).
    pub const W100: Self = Self::Number(FloatValue::const_new(100));
    /// `font-weight: 200` (extra light).
    pub const W200: Self = Self::Number(FloatValue::const_new(200));
    /// `font-weight: 300` (light).
    pub const W300: Self = Self::Number(FloatValue::const_new(300));
    /// `font-weight: normal`, the initial value.
    pub const NORMAL: Self = Self::Number(FloatValue::const_new(400));
    /// `font-weight: 500` (medium).
    pub const W500: Self = Self::Number(FloatValue::const_new(500));
    /// `font-weight: 600` (semi bold).
    pub const W600: Self = Self::Number(FloatValue::const_new(600));
    /// `font-weight: bold`.
    pub const BOLD: Self = Self::Number(FloatValue::const_new(700));
    /// `font-weight: 800` (extra bold).
    pub const W800: Self = Self::Number(FloatValue::const_new(800));
    /// `font-weight: 900` (black).
    pub const W900: Self = Self::Number(FloatValue::const_new(900));

    /// The weight `weight` (clamped to 1 to 1000, `NaN` is `normal`).
    #[must_use]
    pub fn from_number(weight: f32) -> Self {
        if weight.is_nan() {
            return Self::NORMAL;
        }
        Self::Number(FloatValue::new(weight.clamp(1.0, 1000.0)))
    }

    /// The weight as a number. A relative keyword (`lighter`, `bolder`) is only
    /// known against the parent's weight and counts as 400 here.
    #[must_use]
    pub fn number(&self) -> f32 {
        match self {
            Self::Number(weight) => weight.get(),
            Self::Lighter | Self::Bolder => 400.0,
        }
    }

    /// The computed weight of a node that declares `self` and whose parent's
    /// computed weight is `parent`: `bolder` / `lighter` are RELATIVE to the
    /// parent (CSS Fonts 4 section 2.2, the relative-weight table), every
    /// other value is its own computed value. A `parent` that is itself still
    /// a keyword counts as 400.
    ///
    /// | parent `w`        | bolder    | lighter   |
    /// |-------------------|-----------|-----------|
    /// | `w < 100`         | 400       | unchanged |
    /// | `100 <= w < 350`  | 400       | 100       |
    /// | `350 <= w < 550`  | 700       | 100       |
    /// | `550 <= w < 750`  | 900       | 400       |
    /// | `750 <= w < 900`  | 900       | 700       |
    /// | `900 <= w`        | unchanged | 700       |
    ///
    /// The descendants inherit the result (a number), never the keyword.
    #[must_use]
    pub const fn computed(self, parent: Self) -> Self {
        // In thousandths, as the `FloatValue` holds it.
        let (parent, parent_thousandths) = match parent {
            Self::Number(weight) => (parent, weight.number()),
            Self::Lighter | Self::Bolder => (Self::NORMAL, 400_000),
        };
        match self {
            Self::Bolder => {
                if parent_thousandths < 350_000 {
                    Self::NORMAL
                } else if parent_thousandths < 550_000 {
                    Self::BOLD
                } else if parent_thousandths < 900_000 {
                    Self::W900
                } else {
                    parent
                }
            }
            Self::Lighter => {
                if parent_thousandths < 100_000 {
                    parent
                } else if parent_thousandths < 550_000 {
                    Self::W100
                } else if parent_thousandths < 750_000 {
                    Self::NORMAL
                } else {
                    Self::BOLD
                }
            }
            Self::Number(_) => self,
        }
    }

    /// `bolder` / `lighter`: a weight that is only known against the parent's.
    #[must_use]
    pub const fn is_relative(self) -> bool {
        matches!(self, Self::Bolder | Self::Lighter)
    }
}

#[cfg(feature = "codegen")]
impl FormatAsRustCode for StyleFontWeight {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        match self {
            Self::Lighter => "StyleFontWeight::Lighter".to_string(),
            Self::Bolder => "StyleFontWeight::Bolder".to_string(),
            Self::Number(weight) => {
                for (name, constant) in [
                    ("W100", Self::W100),
                    ("W200", Self::W200),
                    ("W300", Self::W300),
                    ("NORMAL", Self::NORMAL),
                    ("W500", Self::W500),
                    ("W600", Self::W600),
                    ("BOLD", Self::BOLD),
                    ("W800", Self::W800),
                    ("W900", Self::W900),
                ] {
                    if constant == *self {
                        return format!("StyleFontWeight::{name}");
                    }
                }
                format!(
                    "StyleFontWeight::Number({})",
                    crate::codegen::format::format_float_value(weight)
                )
            }
        }
    }
}

// --- Font Style ---

/// Represents the `font-style` property: `normal`, `italic`, or `oblique` with
/// an optional angle (CSS Fonts 4 section 2.3).
///
/// The angle is the slant in degrees, from -90 to 90, a positive angle leaning
/// to the right (the `slnt` axis of a variable font runs the other way). A bare
/// `oblique` is `oblique 14deg` (`OBLIQUE`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C, u8)]
pub enum StyleFontStyle {
    /// Upright roman font posture.
    #[default]
    Normal,
    /// Italic or oblique font posture.
    Italic,
    /// Slanted by this many degrees.
    Oblique(FloatValue),
}

impl StyleFontStyle {
    /// A bare `oblique`: 14 degrees.
    pub const OBLIQUE: Self = Self::Oblique(FloatValue::const_new(14));

    /// The slant in degrees: the angle of an `oblique`, 0 for `normal` and
    /// `italic`.
    #[must_use]
    pub fn oblique_degrees(&self) -> f32 {
        match self {
            Self::Oblique(degrees) => degrees.get(),
            Self::Normal | Self::Italic => 0.0,
        }
    }
}

impl PrintAsCssValue for StyleFontStyle {
    fn print_as_css_value(&self) -> String {
        match self {
            Self::Normal => "normal".to_string(),
            Self::Italic => "italic".to_string(),
            Self::Oblique(degrees) => {
                if *degrees == FloatValue::const_new(14) {
                    "oblique".to_string()
                } else {
                    format!("oblique {degrees}deg")
                }
            }
        }
    }
}

#[cfg(feature = "codegen")]
impl FormatAsRustCode for StyleFontStyle {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        match self {
            Self::Normal => "StyleFontStyle::Normal".to_string(),
            Self::Italic => "StyleFontStyle::Italic".to_string(),
            Self::Oblique(degrees) => format!(
                "StyleFontStyle::Oblique({})",
                crate::codegen::format::format_float_value(degrees)
            ),
        }
    }
}

// --- Font Variant Numeric ---

/// The `font-variant-numeric` property (CSS Fonts 4 s6.7): which numeric
/// glyph forms the text asks the font for, as OpenType features. One choice
/// per group, any combination of groups:
///
/// - figures: `lining-nums` (`lnum`) or `oldstyle-nums` (`onum`);
/// - spacing: `proportional-nums` (`pnum`) or `tabular-nums` (`tnum`: every
///  digit one advance, so a column of times or prices lines up);
/// - fractions: `diagonal-fractions` (`frac`) or `stacked-fractions` (`afrc`);
/// - `ordinal` (`ordn`) and `slashed-zero` (`zero`).
///
/// `normal`, the initial value (every field `false`), asks for none of them.
/// Inherited. A font without a feature shapes the text as if it had not been
/// asked.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
#[allow(clippy::struct_excessive_bools)] // one flag per CSS keyword, as the grammar has them
pub struct StyleFontVariantNumeric {
    /// Use full-height lining numerals (`lining-nums`).
    pub lining_nums: bool,
    /// Use varying-height oldstyle numerals with descenders (`oldstyle-nums`).
    pub oldstyle_nums: bool,
    /// Use variable-width proportional numerals (`proportional-nums`).
    pub proportional_nums: bool,
    /// Use uniform-width tabular numerals for aligned columns (`tabular-nums`).
    pub tabular_nums: bool,
    /// Render slash-separated fractions with diagonal stacked glyphs (`diagonal-fractions`).
    pub diagonal_fractions: bool,
    /// Render fractions with horizontal bar stacking (`stacked-fractions`).
    pub stacked_fractions: bool,
    /// Apply raised ordinal indicator glyphs (`ordinal`).
    pub ordinal: bool,
    /// Display zero with an interior slash (`slashed-zero`).
    pub slashed_zero: bool,
}

impl StyleFontVariantNumeric {
    /// `normal`: no numeric feature asked for.
    pub const NORMAL: Self = Self {
        lining_nums: false,
        oldstyle_nums: false,
        proportional_nums: false,
        tabular_nums: false,
        diagonal_fractions: false,
        stacked_fractions: false,
        ordinal: false,
        slashed_zero: false,
    };

    /// Every keyword with its OpenType feature tag and whether `self` asks
    /// for it, in the grammar's order (the order a value is printed in).
    #[must_use]
    pub const fn keywords(&self) -> [(&'static str, [u8; 4], bool); 8] {
        [
            ("lining-nums", *b"lnum", self.lining_nums),
            ("oldstyle-nums", *b"onum", self.oldstyle_nums),
            ("proportional-nums", *b"pnum", self.proportional_nums),
            ("tabular-nums", *b"tnum", self.tabular_nums),
            ("diagonal-fractions", *b"frac", self.diagonal_fractions),
            ("stacked-fractions", *b"afrc", self.stacked_fractions),
            ("ordinal", *b"ordn", self.ordinal),
            ("slashed-zero", *b"zero", self.slashed_zero),
        ]
    }

    /// Whether this is `normal` (no feature asked for).
    #[must_use]
    pub const fn is_normal(&self) -> bool {
        !(self.lining_nums
            || self.oldstyle_nums
            || self.proportional_nums
            || self.tabular_nums
            || self.diagonal_fractions
            || self.stacked_fractions
            || self.ordinal
            || self.slashed_zero)
    }

    /// The OpenType feature tags the shaper turns on for this value, in the
    /// grammar's order (empty for `normal`).
    #[must_use]
    pub fn opentype_features(&self) -> Vec<[u8; 4]> {
        self.keywords()
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(_, tag, _)| *tag)
            .collect()
    }
}

impl PrintAsCssValue for StyleFontVariantNumeric {
    fn print_as_css_value(&self) -> String {
        if self.is_normal() {
            return "normal".to_string();
        }
        self.keywords()
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(keyword, _, _)| *keyword)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(feature = "codegen")]
impl FormatAsRustCode for StyleFontVariantNumeric {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        format!("{self:?}")
    }
}

#[cfg(feature = "parser")]
/// Parses a `font-variant-numeric` value: `normal`, or one or more of the
/// keywords, each group at most once and in any order (`||`). Keywords are
/// ASCII case-insensitive.
///
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `font-variant-numeric`
/// value: an unknown word, two values of one group (`lining-nums
/// oldstyle-nums`), a repeated keyword, `normal` with anything else, or
/// nothing at all.
pub fn parse_style_font_variant_numeric(
    input: &str,
) -> Result<StyleFontVariantNumeric, InvalidValueErr<'_>> {
    let input = input.trim();
    if input.eq_ignore_ascii_case("normal") {
        return Ok(StyleFontVariantNumeric::NORMAL);
    }
    let mut value = StyleFontVariantNumeric::NORMAL;
    let (mut figure, mut spacing, mut fraction) = (false, false, false);
    let mut any = false;
    for word in input.split_ascii_whitespace() {
        let is = |keyword: &str| word.eq_ignore_ascii_case(keyword);
        let (group_taken, slot) = if is("lining-nums") {
            (&mut figure, &mut value.lining_nums)
        } else if is("oldstyle-nums") {
            (&mut figure, &mut value.oldstyle_nums)
        } else if is("proportional-nums") {
            (&mut spacing, &mut value.proportional_nums)
        } else if is("tabular-nums") {
            (&mut spacing, &mut value.tabular_nums)
        } else if is("diagonal-fractions") {
            (&mut fraction, &mut value.diagonal_fractions)
        } else if is("stacked-fractions") {
            (&mut fraction, &mut value.stacked_fractions)
        } else if is("ordinal") {
            if value.ordinal {
                return Err(InvalidValueErr(input));
            }
            value.ordinal = true;
            any = true;
            continue;
        } else if is("slashed-zero") {
            if value.slashed_zero {
                return Err(InvalidValueErr(input));
            }
            value.slashed_zero = true;
            any = true;
            continue;
        } else {
            return Err(InvalidValueErr(input));
        };
        if *group_taken {
            return Err(InvalidValueErr(input));
        }
        *group_taken = true;
        *slot = true;
        any = true;
    }
    if any {
        Ok(value)
    } else {
        Err(InvalidValueErr(input))
    }
}

// --- Font Variant Caps ---

/// The `font-variant-caps` property (CSS Fonts 4 s6.6): which capital forms
/// the text asks the font for.
///
/// `small-caps` (`smcp`: lowercase letters as
/// small capitals), `all-small-caps` (`smcp` and `c2sc`: every letter),
/// `petite-caps` / `all-petite-caps` (`pcap`, `c2pc`), `unicase` (`unic`)
/// and `titling-caps` (`titl`). Inherited.
///
/// A font without small capitals gets them synthesized, as Chrome does: the
/// letter's capital at 0.7 of the font size (petite capitals fall back to
/// small capitals first, as the spec says).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum StyleFontVariantCaps {
    /// CSS `font-variant-caps: normal` capitalization variant.
    #[default]
    Normal,
    /// CSS `font-variant-caps: small-caps` capitalization variant.
    SmallCaps,
    /// CSS `font-variant-caps: all-small-caps` capitalization variant.
    AllSmallCaps,
    /// CSS `font-variant-caps: petite-caps` capitalization variant.
    PetiteCaps,
    /// CSS `font-variant-caps: all-petite-caps` capitalization variant.
    AllPetiteCaps,
    /// CSS `font-variant-caps: unicase` capitalization variant.
    Unicase,
    /// CSS `font-variant-caps: titling-caps` capitalization variant.
    TitlingCaps,
}

impl StyleFontVariantCaps {
    /// Every value with its CSS keyword, in the grammar's order.
    pub const ALL: [(Self, &'static str); 7] = [
        (Self::Normal, "normal"),
        (Self::SmallCaps, "small-caps"),
        (Self::AllSmallCaps, "all-small-caps"),
        (Self::PetiteCaps, "petite-caps"),
        (Self::AllPetiteCaps, "all-petite-caps"),
        (Self::Unicase, "unicase"),
        (Self::TitlingCaps, "titling-caps"),
    ];

    /// The CSS keyword of this value.
    #[must_use]
    pub const fn keyword(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::SmallCaps => "small-caps",
            Self::AllSmallCaps => "all-small-caps",
            Self::PetiteCaps => "petite-caps",
            Self::AllPetiteCaps => "all-petite-caps",
            Self::Unicase => "unicase",
            Self::TitlingCaps => "titling-caps",
        }
    }
}

impl PrintAsCssValue for StyleFontVariantCaps {
    fn print_as_css_value(&self) -> String {
        self.keyword().to_string()
    }
}

#[cfg(feature = "codegen")]
impl FormatAsRustCode for StyleFontVariantCaps {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        format!("StyleFontVariantCaps::{self:?}")
    }
}

#[cfg(feature = "parser")]
/// Parses a `font-variant-caps` value: one of its keywords, ASCII
/// case-insensitive.
///
/// # Errors
///
/// Returns an error if `input` is not exactly one `font-variant-caps`
/// keyword.
pub fn parse_style_font_variant_caps(
    input: &str,
) -> Result<StyleFontVariantCaps, InvalidValueErr<'_>> {
    let word = input.trim();
    StyleFontVariantCaps::ALL
        .iter()
        .find(|(_, keyword)| word.eq_ignore_ascii_case(keyword))
        .map(|(value, _)| *value)
        .ok_or(InvalidValueErr(input))
}

// --- Font Feature Settings ---

/// The `font-feature-settings` property (CSS Fonts 4 s6.12): OpenType
/// features turned on, off or to an alternate by their tag.
///
/// On top of what the shaper and the `font-variant-*` properties ask for -
/// `"tnum"`, `"liga" 0`, `"salt" 2`. Inherited.
///
/// Held as its canonical CSS text (`normal`, or the tags in double quotes,
/// each followed by its value unless that is 1, separated by `, `): one
/// string keeps the value a single C struct. `features` reads the
/// tags back; a tag given twice keeps only its last value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct StyleFontFeatureSettings {
    /// The canonical CSS text of the value (`normal` for no features).
    pub inner: AzString,
}

impl Default for StyleFontFeatureSettings {
    fn default() -> Self {
        Self {
            inner: AzString::from_const_str("normal"),
        }
    }
}

impl StyleFontFeatureSettings {
    /// The value for `features`, each an OpenType tag and its value (0 off,
    /// 1 on, more an alternate); `normal` for none.
    #[must_use]
    pub fn from_features(features: &[([u8; 4], u32)]) -> Self {
        if features.is_empty() {
            return Self::default();
        }
        let text = features
            .iter()
            .map(|(tag, value)| {
                let tag = String::from_utf8_lossy(tag);
                if *value == 1 {
                    alloc::format!("\"{tag}\"")
                } else {
                    alloc::format!("\"{tag}\" {value}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        Self { inner: text.into() }
    }

    /// Whether this is `normal` (no feature asked for).
    #[must_use]
    pub fn is_normal(&self) -> bool {
        self.inner.as_str().eq_ignore_ascii_case("normal")
    }

    /// The features asked for, in order, each an OpenType tag and its value
    /// (0 turns the feature off, 1 on, more picks an alternate). Empty for
    /// `normal`.
    #[must_use]
    pub fn features(&self) -> Vec<([u8; 4], u32)> {
        if self.is_normal() {
            return Vec::new();
        }
        parse_feature_tag_values(self.inner.as_str()).unwrap_or_default()
    }
}

/// The most distinct features one `font-feature-settings` value keeps.
///
/// A font has a few dozen OpenType features at most and a feature it lacks is ignored, so a
/// value that writes more distinct tags than this is a hostile or a mistaken one: its first
/// `MAX_FONT_FEATURES` tags are kept (a later value of a kept tag still wins) and the rest is
/// dropped, as the value is read, and the stylesheet parser says so in a warning. Reading a
/// value of any length is linear in it.
pub const MAX_FONT_FEATURES: usize = 64;

/// Puts one feature into `kept`: a tag that is kept already takes the new value, at the end of
/// the list (where it last stands); a new tag is appended while `kept` holds fewer than
/// [`MAX_FONT_FEATURES`] features and dropped after that. The scan is over at most
/// [`MAX_FONT_FEATURES`] entries, so a list of any length is read in linear time.
fn keep_feature(kept: &mut Vec<([u8; 4], u32)>, tag: [u8; 4], value: u32) {
    if let Some(at) = kept.iter().position(|(other, _)| *other == tag) {
        kept.remove(at);
    } else if kept.len() >= MAX_FONT_FEATURES {
        return;
    }
    kept.push((tag, value));
}

/// Reads the entries of a `font-feature-settings` value that is not `normal`, in order, and
/// hands each tag and value to `entry`: comma-separated, each a quoted four-character
/// printable-ASCII tag, then nothing (1), `on` (1), `off` (0) or a non-negative integer. `None`
/// for anything the grammar does not allow (`entry` has run for the entries before the one that
/// broke it).
fn read_feature_entries(input: &str, mut entry: impl FnMut([u8; 4], u32)) -> Option<()> {
    for item in input.split(',') {
        let item = item.trim();
        let quote = item.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let rest = &item[1..];
        let end = rest.find(quote)?;
        let bytes = &rest.as_bytes()[..end];
        if bytes.len() != 4 || !bytes.iter().all(|b| (0x20..=0x7E).contains(b)) {
            return None;
        }
        let tag = [bytes[0], bytes[1], bytes[2], bytes[3]];
        let value = match rest[end + 1..].trim() {
            "" => 1,
            v if v.eq_ignore_ascii_case("on") => 1,
            v if v.eq_ignore_ascii_case("off") => 0,
            v if v.bytes().all(|b| b.is_ascii_digit()) => v.parse::<u32>().ok()?,
            _ => return None,
        };
        entry(tag, value);
    }
    Some(())
}

/// The `(tag, value)` list of a `font-feature-settings` value that is not
/// `normal`: see [`read_feature_entries`]. A tag given twice keeps its last
/// value, where it last stands; the list keeps its first [`MAX_FONT_FEATURES`]
/// distinct tags. `None` for anything the grammar does not allow.
fn parse_feature_tag_values(input: &str) -> Option<Vec<([u8; 4], u32)>> {
    let mut kept: Vec<([u8; 4], u32)> = Vec::new();
    read_feature_entries(input, |tag, value| keep_feature(&mut kept, tag, value))?;
    Some(kept)
}

/// How many distinct feature tags the `font-feature-settings` value `input` writes - what
/// [`MAX_FONT_FEATURES`] caps: 0 for `normal`, `None` for a value that is not valid.
#[must_use]
pub fn count_font_features(input: &str) -> Option<usize> {
    let trimmed = input.trim();
    if trimmed.eq_ignore_ascii_case("normal") {
        return Some(0);
    }
    let mut tags = alloc::collections::BTreeSet::new();
    read_feature_entries(trimmed, |tag, _| {
        tags.insert(tag);
    })?;
    Some(tags.len())
}

impl PrintAsCssValue for StyleFontFeatureSettings {
    fn print_as_css_value(&self) -> String {
        self.inner.as_str().to_string()
    }
}

#[cfg(feature = "codegen")]
impl FormatAsRustCode for StyleFontFeatureSettings {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        format!(
            "StyleFontFeatureSettings {{ inner: AzString::from_const_str({:?}) }}",
            self.inner.as_str()
        )
    }
}

#[cfg(feature = "parser")]
/// Parses a `font-feature-settings` value: `normal`, or a comma-separated
/// list of quoted four-letter OpenType tags, each optionally followed by
/// `on`, `off` or a non-negative integer.
///
/// # Errors
///
/// Returns an error for an unquoted, short, long or non-ASCII tag, a
/// negative, fractional or unknown value, an empty item, or nothing at all.
pub fn parse_style_font_feature_settings(
    input: &str,
) -> Result<StyleFontFeatureSettings, InvalidValueErr<'_>> {
    let trimmed = input.trim();
    if trimmed.eq_ignore_ascii_case("normal") {
        return Ok(StyleFontFeatureSettings::default());
    }
    parse_feature_tag_values(trimmed)
        .map(|features| StyleFontFeatureSettings::from_features(&features))
        .ok_or(InvalidValueErr(input))
}

// --- Font Size ---

/// Represents a `font-size` attribute
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct StyleFontSize {
    /// Wrapped inner value for `StyleFontSize`.
    pub inner: PixelValue,
}

impl Default for StyleFontSize {
    fn default() -> Self {
        Self {
            // Default font size is 12pt, a common default for print and web.
            inner: PixelValue::const_pt(12),
        }
    }
}

impl_pixel_value!(StyleFontSize);
impl PrintAsCssValue for StyleFontSize {
    fn print_as_css_value(&self) -> String {
        format!("{}", self.inner)
    }
}

// --- Font Resource Management ---

/// Callback type for `FontRef` destructor - must be extern "C" for FFI safety
///
/// # Arguments
///
/// * Raw pointer (`*mut c_void`) to the custom `FontRef` allocation that must be released (for example a boxed font parser handle cast back with `Box::from_raw`).
pub type FontRefDestructorCallbackType = extern "C" fn(*mut c_void);

/// Reference-counted handle to parsed font data shared safely across threads without copying.
#[repr(C)]
pub struct FontRef {
    /// Pointer to the parsed font data (e.g., `ParsedFont`)
    pub parsed: *const c_void,
    /// Reference counter for memory management
    pub copies: *const AtomicUsize,
    /// Process-unique, monotonically-assigned identity of this parsed font.
    /// Shared by shallow clones (same font), fresh for each `new`. Used for
    /// `Eq`/`Ord`/`Hash` instead of the `parsed` pointer so that freeing a
    /// font and reusing its heap address can't forge identity - the same
    /// aliasing fix applied to `ImageRef`. (Content-level dedup still uses the
    /// separate content hash via `font_ref_get_hash`.)
    pub id: u64,
    /// Whether to run the destructor on drop
    pub run_destructor: bool,
    /// Destructor function for the parsed data
    pub parsed_destructor: FontRefDestructorCallbackType,
}

/// Never-reused source of [`FontRef::id`]. Starts at 1 so `id == 0` can flag
/// an un-initialised / raw-reconstructed handle.
///
/// Kept process-wide because `FontRef::new` is a C-ABI constructor (`AzFontRef`): there is no
/// owner a caller could hand it, and the id must stay unique across every font of the process
/// for as long as any map keyed by it lives (an address would be reused once a font is freed).
static FONT_REF_ID_COUNTER: AtomicU64 = AtomicU64::new(1);

#[must_use]
fn next_font_ref_id() -> u64 {
    FONT_REF_ID_COUNTER.fetch_add(1, AtomicOrdering::SeqCst)
}

impl fmt::Debug for FontRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FontRef(0x{:x}", self.parsed as usize)?;
        if let Some(c) = unsafe { self.copies.as_ref() } {
            write!(f, ", copies: {})", c.load(AtomicOrdering::SeqCst))?;
        } else {
            write!(f, ")")?;
        }
        Ok(())
    }
}

impl FontRef {
    /// Creates a `FontRef` from a parsed font pointer and cleanup destructor callback.
    pub fn new(parsed: *const c_void, destructor: FontRefDestructorCallbackType) -> Self {
        Self {
            parsed,
            copies: Box::into_raw(Box::new(AtomicUsize::new(1))),
            id: next_font_ref_id(),
            run_destructor: true,
            parsed_destructor: destructor,
        }
    }

    /// Get a raw pointer to the parsed font data
    #[inline]
    #[must_use]
    pub const fn get_parsed(&self) -> *const c_void {
        self.parsed
    }
}
impl_option!(
    FontRef,
    OptionFontRef,
    copy = false,
    [Debug, Clone, PartialEq, Eq, Hash]
);
// A stack of fonts, best first: what the text module lays a text out in (each grapheme
// cluster in the first font that has it).
impl_vec!(
    FontRef,
    FontRefVec,
    FontRefVecDestructor,
    FontRefVecDestructorType,
    FontRefVecSlice,
    OptionFontRef
);
impl_vec_clone!(FontRef, FontRefVec, FontRefVecDestructor);
impl_vec_debug!(FontRef, FontRefVec);
impl_vec_partialeq!(FontRef, FontRefVec);
unsafe impl Send for FontRef {}
unsafe impl Sync for FontRef {}
// Identity is the never-reused `id`, NOT the `parsed` pointer (which is freed
// when the last ref drops and whose address may be reused by a later font).
impl PartialEq for FontRef {
    fn eq(&self, rhs: &Self) -> bool {
        self.id == rhs.id
    }
}
impl PartialOrd for FontRef {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.id.cmp(&other.id))
    }
}
impl Ord for FontRef {
    fn cmp(&self, other: &Self) -> Ordering {
        self.id.cmp(&other.id)
    }
}
impl Eq for FontRef {}
impl Hash for FontRef {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}
impl Clone for FontRef {
    fn clone(&self) -> Self {
        if !self.copies.is_null() {
            unsafe {
                (*self.copies).fetch_add(1, AtomicOrdering::SeqCst);
            }
        }
        Self {
            parsed: self.parsed,
            copies: self.copies,
            id: self.id, // same font → same identity
            run_destructor: self.run_destructor,
            parsed_destructor: self.parsed_destructor,
        }
    }
}
impl Drop for FontRef {
    fn drop(&mut self) {
        if self.run_destructor
            && !self.copies.is_null()
            && unsafe { (*self.copies).fetch_sub(1, AtomicOrdering::SeqCst) } == 1
        {
            unsafe {
                (self.parsed_destructor)(self.parsed.cast_mut());
                drop(Box::from_raw(self.copies.cast_mut()));
            }
        }
    }
}

// --- Font Family ---

/// Represents a `font-family` attribute.
///
/// Can be:
/// - `System(AzString)`: A named font family (e.g., "Arial", "Times New Roman")
/// - `SystemType(SystemFontType)`: A semantic system font type (e.g., `system:ui`,
///  `system:monospace`)
/// - `File(AzString)`: A font loaded from a file URL
/// - `Ref(FontRef)`: A reference to a pre-loaded font
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum StyleFontFamily {
    /// Named font family (e.g., "Arial", "Times New Roman", "monospace")
    System(AzString),
    /// Semantic system font type (e.g., `system:ui`, `system:monospace:bold`)
    /// Resolved at runtime based on platform and accessibility settings
    SystemType(SystemFontType),
    /// Font loaded from a file URL
    File(AzString),
    /// Reference to a pre-loaded font
    Ref(FontRef),
}

impl_option!(
    StyleFontFamily,
    OptionStyleFontFamily,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl StyleFontFamily {
    #[must_use]
    pub fn as_string(&self) -> String {
        match &self {
            Self::System(s) => {
                // Quoted when it holds whitespace, or a comma - unquoted, the
                // comma would read back as the end of the family.
                let owned = s.clone().into_library_owned_string();
                if owned.contains(|c: char| c.is_whitespace() || c == ',') {
                    format!("\"{owned}\"")
                } else {
                    owned
                }
            }
            Self::SystemType(st) => st.as_css_str().to_string(),
            Self::File(s) => format!("url({})", s.clone().into_library_owned_string()),
            Self::Ref(s) => format!("font-ref(0x{:x})", s.parsed as usize),
        }
    }

    /// The RAW family name, for querying the font backend (fontconfig). Unlike
    /// `as_string()` this does NOT apply CSS serialization — a multi-word name comes
    /// back as `Times New Roman`, not `"Times New Roman"`, since the backend matches on
    /// the bare name and the quotes would corrupt the query.
    #[must_use]
    pub fn as_query_string(&self) -> String {
        match &self {
            Self::System(s) | Self::File(s) => s.clone().into_library_owned_string(),
            Self::SystemType(st) => st.as_css_str().to_string(),
            Self::Ref(s) => format!("font-ref(0x{:x})", s.parsed as usize),
        }
    }
}

impl_vec!(
    StyleFontFamily,
    StyleFontFamilyVec,
    StyleFontFamilyVecDestructor,
    StyleFontFamilyVecDestructorType,
    StyleFontFamilyVecSlice,
    OptionStyleFontFamily
);
impl_vec_clone!(
    StyleFontFamily,
    StyleFontFamilyVec,
    StyleFontFamilyVecDestructor
);
impl_vec_debug!(StyleFontFamily, StyleFontFamilyVec);
impl_vec_eq!(StyleFontFamily, StyleFontFamilyVec);
impl_vec_ord!(StyleFontFamily, StyleFontFamilyVec);
impl_vec_hash!(StyleFontFamily, StyleFontFamilyVec);
impl_vec_partialeq!(StyleFontFamily, StyleFontFamilyVec);
impl_vec_partialord!(StyleFontFamily, StyleFontFamilyVec);

impl PrintAsCssValue for StyleFontFamilyVec {
    fn print_as_css_value(&self) -> String {
        self.iter()
            .map(StyleFontFamily::as_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

// Formatting to Rust code for StyleFontFamilyVec
#[cfg(feature = "codegen")]
impl FormatAsRustCode for StyleFontFamilyVec {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        format!(
            "StyleFontFamilyVec::from_const_slice(STYLE_FONT_FAMILY_{}_ITEMS)",
            self.get_hash()
        )
    }
}

// --- PARSERS ---

// -- Font Weight Parser --

#[derive(Clone, PartialEq, Eq)]
pub enum CssFontWeightParseError<'a> {
    InvalidValue(InvalidValueErr<'a>),
    InvalidNumber(ParseIntError),
}

// Formatting to Rust code for StyleFontFamily
#[cfg(feature = "codegen")]
impl FormatAsRustCode for StyleFontFamily {
    fn format_as_rust_code(&self, _tabs: usize) -> String {
        match self {
            Self::System(id) => {
                format!("StyleFontFamily::System(STRING_{})", id.get_hash())
            }
            Self::SystemType(st) => {
                format!("StyleFontFamily::SystemType(SystemFontType::{st:?})")
            }
            Self::File(path) => {
                format!("StyleFontFamily::File(STRING_{})", path.get_hash())
            }
            Self::Ref(font_ref) => {
                format!("StyleFontFamily::Ref({:0x})", font_ref.parsed as usize)
            }
        }
    }
}
impl_debug_as_display!(CssFontWeightParseError<'a>);
impl_display! { CssFontWeightParseError<'a>, {
    InvalidValue(e) => format!("Invalid font-weight keyword: \"{}\"", e.0),
    InvalidNumber(e) => format!("Invalid font-weight number: {}", e),
}}
impl<'a> From<InvalidValueErr<'a>> for CssFontWeightParseError<'a> {
    fn from(e: InvalidValueErr<'a>) -> Self {
        CssFontWeightParseError::InvalidValue(e)
    }
}
impl From<ParseIntError> for CssFontWeightParseError<'_> {
    fn from(e: ParseIntError) -> Self {
        CssFontWeightParseError::InvalidNumber(e)
    }
}
/// Owned parse error returned when parsing a `css font weight` CSS value fails.
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C, u8)]
pub enum CssFontWeightParseErrorOwned {
    /// Unrecognized or invalid `css font weight` keyword or token.
    InvalidValue(InvalidValueErrOwned),
    /// Numeric value could not be parsed as a valid integer.
    InvalidNumber(crate::props::basic::error::ParseIntError),
}

impl CssFontWeightParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssFontWeightParseErrorOwned {
        match self {
            Self::InvalidValue(e) => CssFontWeightParseErrorOwned::InvalidValue(e.to_contained()),
            Self::InvalidNumber(e) => CssFontWeightParseErrorOwned::InvalidNumber(e.clone().into()),
        }
    }
}

impl CssFontWeightParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssFontWeightParseError<'_> {
        match self {
            Self::InvalidValue(e) => CssFontWeightParseError::InvalidValue(e.to_shared()),
            Self::InvalidNumber(e) => CssFontWeightParseError::InvalidNumber(e.to_std()),
        }
    }
}

#[cfg(feature = "parser")]
/// A CSS `<number>` the way the font properties take it: an optional sign, digits with an
/// optional fraction (`350`, `-0.5`, `.5`), no exponent. Finite.
fn parse_plain_number(text: &str) -> Option<f32> {
    crate::props::basic::font_variation::parse_decimal(text)
}

#[cfg(feature = "parser")]
/// Parses a `font-weight` value: a keyword or a number from 1 to 1000.
///
/// The keywords are `normal`, `bold`, `bolder` and `lighter`; the number is
/// `350` or `650.5` (no exponent). A number outside the range is invalid.
///
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `font-weight` value.
pub fn parse_font_weight(input: &str) -> Result<StyleFontWeight, CssFontWeightParseError<'_>> {
    let input = input.trim();
    match input {
        "lighter" => return Ok(StyleFontWeight::Lighter),
        "bolder" => return Ok(StyleFontWeight::Bolder),
        "normal" => return Ok(StyleFontWeight::NORMAL),
        "bold" => return Ok(StyleFontWeight::BOLD),
        _ => {}
    }
    match parse_plain_number(input) {
        Some(weight) if (1.0..=1000.0).contains(&weight) => Ok(StyleFontWeight::from_number(weight)),
        _ => Err(InvalidValueErr(input).into()),
    }
}

// -- Font Style Parser --

#[derive(Clone, PartialEq, Eq)]
pub enum CssFontStyleParseError<'a> {
    InvalidValue(InvalidValueErr<'a>),
}
impl_debug_as_display!(CssFontStyleParseError<'a>);
impl_display! { CssFontStyleParseError<'a>, {
    InvalidValue(e) => format!("Invalid font-style: \"{}\"", e.0),
}}
impl_from! { InvalidValueErr<'a>, CssFontStyleParseError::InvalidValue }

/// Owned parse error returned when parsing a CSS `css font style` value fails.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C, u8)]
pub enum CssFontStyleParseErrorOwned {
    /// Invalid or unrecognized `css font style` token.
    InvalidValue(InvalidValueErrOwned),
}
impl CssFontStyleParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssFontStyleParseErrorOwned {
        match self {
            Self::InvalidValue(e) => CssFontStyleParseErrorOwned::InvalidValue(e.to_contained()),
        }
    }
}
impl CssFontStyleParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssFontStyleParseError<'_> {
        match self {
            Self::InvalidValue(e) => CssFontStyleParseError::InvalidValue(e.to_shared()),
        }
    }
}

#[cfg(feature = "parser")]
/// The angle of `oblique <angle>` in degrees: a number with `deg`, `grad`,
/// `rad` or `turn` (no `%`, no bare number), from -90 to 90 degrees.
fn parse_oblique_angle(text: &str) -> Option<FloatValue> {
    // `grad` ends in `rad`: it is asked first.
    let degrees = if let Some(number) = text.strip_suffix("deg") {
        parse_plain_number(number)?
    } else if let Some(number) = text.strip_suffix("grad") {
        parse_plain_number(number)? * 360.0 / 400.0
    } else if let Some(number) = text.strip_suffix("rad") {
        parse_plain_number(number)?.to_degrees()
    } else if let Some(number) = text.strip_suffix("turn") {
        parse_plain_number(number)? * 360.0
    } else {
        return None;
    };
    // The range is checked on the stored thousandths, so a boundary written in
    // another unit (`100grad`) is not lost to float noise.
    let degrees = FloatValue::new(degrees);
    (-90_000..=90_000)
        .contains(&degrees.number())
        .then_some(degrees)
}

#[cfg(feature = "parser")]
/// Parses a `font-style` value: `normal`, `italic`, `oblique` or `oblique <angle>`.
///
/// The angle is from -90 to 90 degrees (`oblique 20deg`; `deg`, `grad`, `rad` and
/// `turn` are accepted). A bare `oblique` is 14 degrees.
///
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `font-style` value.
pub fn parse_font_style(input: &str) -> Result<StyleFontStyle, CssFontStyleParseError<'_>> {
    let input = input.trim();
    match input {
        "normal" => return Ok(StyleFontStyle::Normal),
        "italic" => return Ok(StyleFontStyle::Italic),
        "oblique" => return Ok(StyleFontStyle::OBLIQUE),
        _ => {}
    }
    input
        .strip_prefix("oblique")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .and_then(|rest| parse_oblique_angle(rest.trim()))
        .map(StyleFontStyle::Oblique)
        .ok_or_else(|| InvalidValueErr(input).into())
}

// -- Font Size Parser --

#[derive(Clone, PartialEq, Eq)]
pub enum CssStyleFontSizeParseError<'a> {
    PixelValue(CssPixelValueParseError<'a>),
}
impl_debug_as_display!(CssStyleFontSizeParseError<'a>);
impl_display! { CssStyleFontSizeParseError<'a>, {
    PixelValue(e) => format!("Invalid font-size: {}", e),
}}
impl_from! { CssPixelValueParseError<'a>, CssStyleFontSizeParseError::PixelValue }

/// Owned parse error returned when parsing a CSS `css style font size` value fails.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C, u8)]
pub enum CssStyleFontSizeParseErrorOwned {
    /// Parse error `pixel value` while parsing `css style font size`.
    PixelValue(CssPixelValueParseErrorOwned),
}
impl CssStyleFontSizeParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssStyleFontSizeParseErrorOwned {
        match self {
            Self::PixelValue(e) => CssStyleFontSizeParseErrorOwned::PixelValue(e.to_contained()),
        }
    }
}
impl CssStyleFontSizeParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssStyleFontSizeParseError<'_> {
        match self {
            Self::PixelValue(e) => CssStyleFontSizeParseError::PixelValue(e.to_shared()),
        }
    }
}

/// `font-size: smaller` (CSS Fonts 4 s2.5 leaves the ratio to the UA): 0.83em,
/// the browsers' 1/1.2 - the UA sheet's `small, sub, sup` take it too.
pub static FONT_SIZE_SMALLER: PixelValue = PixelValue::const_em_fractional(0, 83);

/// `font-size: larger`: 1.2em, the inverse step (the UA sheet's `big`).
pub static FONT_SIZE_LARGER: PixelValue = PixelValue::const_em_fractional(1, 2);

/// The absolute-size keywords of `font-size` (CSS Fonts 4 s2.5) and the px
/// browsers give them at the 16px default, smallest first.
///
/// HTML's legacy `<font size="1".."7">` takes the entries from `x-small` on.
pub const FONT_SIZE_KEYWORDS_PX: [(&str, u16); 8] = [
    ("xx-small", 9),
    ("x-small", 10),
    ("small", 13),
    ("medium", 16),
    ("large", 18),
    ("x-large", 24),
    ("xx-large", 32),
    ("xxx-large", 48),
];

#[cfg(feature = "parser")]
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `font-size` value.
pub fn parse_style_font_size(input: &str) -> Result<StyleFontSize, CssStyleFontSizeParseError<'_>> {
    let keyword = input.trim();
    if keyword.eq_ignore_ascii_case("smaller") {
        return Ok(StyleFontSize {
            inner: FONT_SIZE_SMALLER,
        });
    }
    if keyword.eq_ignore_ascii_case("larger") {
        return Ok(StyleFontSize {
            inner: FONT_SIZE_LARGER,
        });
    }
    if let Some((_, px)) = FONT_SIZE_KEYWORDS_PX
        .iter()
        .find(|(name, _)| keyword.eq_ignore_ascii_case(name))
    {
        return Ok(StyleFontSize {
            inner: PixelValue::px(f32::from(*px)),
        });
    }
    Ok(StyleFontSize {
        inner: parse_pixel_value(input)?,
    })
}

// -- Font Family Parser --

#[derive(PartialEq, Eq, Clone)]
pub enum CssStyleFontFamilyParseError<'a> {
    InvalidStyleFontFamily(&'a str),
    UnclosedQuotes(UnclosedQuotesError<'a>),
}
impl_debug_as_display!(CssStyleFontFamilyParseError<'a>);
impl_display! { CssStyleFontFamilyParseError<'a>, {
    InvalidStyleFontFamily(val) => format!("Invalid font-family: \"{}\"", val),
    UnclosedQuotes(val) => format!("Unclosed quotes in font-family: \"{}\"", val.0),
}}
impl<'a> From<UnclosedQuotesError<'a>> for CssStyleFontFamilyParseError<'a> {
    fn from(err: UnclosedQuotesError<'a>) -> Self {
        CssStyleFontFamilyParseError::UnclosedQuotes(err)
    }
}

/// Owned parse error returned when parsing a CSS `css style font family` value fails.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C, u8)]
pub enum CssStyleFontFamilyParseErrorOwned {
    /// Parse error `invalid style font family` while parsing `css style font family`.
    InvalidStyleFontFamily(AzString),
    /// Parse error `unclosed quotes` while parsing `css style font family`.
    UnclosedQuotes(AzString),
}
impl CssStyleFontFamilyParseError<'_> {
    #[must_use]
    pub fn to_contained(&self) -> CssStyleFontFamilyParseErrorOwned {
        match self {
            CssStyleFontFamilyParseError::InvalidStyleFontFamily(s) => {
                CssStyleFontFamilyParseErrorOwned::InvalidStyleFontFamily((*s).to_string().into())
            }
            CssStyleFontFamilyParseError::UnclosedQuotes(e) => {
                CssStyleFontFamilyParseErrorOwned::UnclosedQuotes(e.0.to_string().into())
            }
        }
    }
}
impl CssStyleFontFamilyParseErrorOwned {
    #[must_use]
    pub fn to_shared(&self) -> CssStyleFontFamilyParseError<'_> {
        match self {
            Self::InvalidStyleFontFamily(s) => {
                CssStyleFontFamilyParseError::InvalidStyleFontFamily(s)
            }
            Self::UnclosedQuotes(s) => {
                CssStyleFontFamilyParseError::UnclosedQuotes(UnclosedQuotesError(s))
            }
        }
    }
}

#[cfg(feature = "parser")]
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `font-family` value.
pub fn parse_style_font_family(
    input: &str,
) -> Result<StyleFontFamilyVec, CssStyleFontFamilyParseError<'_>> {
    // Top-level commas only: `"Foo, Bar", serif` is TWO families. Otherwise
    // like `str::split` (an empty input is one empty family, a trailing comma
    // adds one).
    let multiple_fonts = split_top_level(input, |byte| byte == b',');
    let mut fonts = Vec::with_capacity(multiple_fonts.len());

    for font in multiple_fonts {
        let font = font.trim();

        // Check for system font type syntax: system:ui, system:monospace:bold, etc.
        if font.starts_with("system:") {
            if let Some(system_type) = SystemFontType::from_css_str(font) {
                fonts.push(StyleFontFamily::SystemType(system_type));
                continue;
            }
            // Invalid system font type, fall through to treat as regular font name
        }

        // A family name holds its characters as the input rule has them, as every text does.
        if let Ok(stripped) = strip_quotes(font) {
            fonts.push(StyleFontFamily::System(
                normalize_input_text(stripped.0).into_owned().into(),
            ));
        } else {
            // It could be an unquoted font name like `Times New Roman`.
            fonts.push(StyleFontFamily::System(
                normalize_input_text(font).into_owned().into(),
            ));
        }
    }

    Ok(fonts.into())
}

// --- Font Metrics ---

use crate::corety::{OptionI16, OptionU16, OptionU32};

/// PANOSE classification values for font identification (10 bytes).
/// See <https://learn.microsoft.com/en-us/typography/opentype/spec/os2#panose>
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub struct Panose {
    /// PANOSE family classification (`0` Any, `2` Latin Text, `3` Latin Hand Written, etc.).
    pub family_type: u8,
    /// PANOSE serif terminal classification code.
    pub serif_style: u8,
    /// PANOSE stroke weight classification code.
    pub weight: u8,
    /// PANOSE proportion classification code (old style, modern, even width, monospaced, etc.).
    pub proportion: u8,
    /// PANOSE stroke thickness contrast classification code.
    pub contrast: u8,
    /// PANOSE stroke variation across curves and stems.
    pub stroke_variation: u8,
    /// PANOSE straight vs. bent arm and serif angle code.
    pub arm_style: u8,
    /// PANOSE contact and roundness classification code.
    pub letterform: u8,
    /// PANOSE horizontal midline and apex placement code.
    pub midline: u8,
    /// PANOSE relative lowercase x-height ratio code.
    pub x_height: u8,
}

impl Panose {
    #[must_use]
    pub const fn zero() -> Self {
        Self {
            family_type: 0,
            serif_style: 0,
            weight: 0,
            proportion: 0,
            contrast: 0,
            stroke_variation: 0,
            arm_style: 0,
            letterform: 0,
            midline: 0,
            x_height: 0,
        }
    }
}

/// Font metrics structure containing all font-related measurements from the font file tables (head, hhea, and os/2 tables).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct FontMetrics {
    /// OS/2 code page functional range bits 0-31 (`None` if OS/2 table v0).
    // os/2 version 1 table (u32 fields - align 4, placed first)
    pub ul_code_page_range1: OptionU32,
    /// OS/2 code page functional range bits 32-63 (`None` if OS/2 table v0).
    pub ul_code_page_range2: OptionU32,

    /// OS/2 Unicode character block coverage bitmask bits 0-31.
    // os/2 table (u32 fields)
    pub ul_unicode_range1: u32,
    /// OS/2 Unicode character block coverage bitmask bits 32-63.
    pub ul_unicode_range2: u32,
    /// OS/2 Unicode character block coverage bitmask bits 64-95.
    pub ul_unicode_range3: u32,
    /// OS/2 Unicode character block coverage bitmask bits 96-127.
    pub ul_unicode_range4: u32,
    /// Four-byte OpenType font foundry identifier packed into a `u32`.
    pub ach_vend_id: u32,

    /// OS/2 typographic ascender in font design units.
    // os/2 version 0 table (Option<i16>/Option<u16> - align 2)
    pub s_typo_ascender: OptionI16,
    /// OS/2 typographic descender in font design units (typically negative).
    pub s_typo_descender: OptionI16,
    /// OS/2 typographic line gap in font design units.
    pub s_typo_line_gap: OptionI16,
    /// OS/2 Windows clipping ascender metric above the baseline.
    pub us_win_ascent: OptionU16,
    /// OS/2 Windows clipping descender metric below the baseline (unsigned).
    pub us_win_descent: OptionU16,

    /// OS/2 distance from baseline to top of flat lowercase letters (`x`).
    // +spec:font-metrics:d3b654 - cap-height and x-height metrics for visual text centering
    // (leading-trim) os/2 version 2 table
    pub sx_height: OptionI16,
    /// OS/2 distance from baseline to top of flat capital letters.
    pub s_cap_height: OptionI16,
    /// Unicode code point of the glyph used when a character is missing from the cmap.
    pub us_default_char: OptionU16,
    /// Unicode code point treated as the word-break space character (typically `0x0020`).
    pub us_break_char: OptionU16,
    /// Maximum length of a target glyph context required by GSUB/GPOS OpenType lookups.
    pub us_max_context: OptionU16,

    /// Minimum intended point size (in twips, 1/20 pt) for optical-size fonts.
    // os/2 version 3 table
    pub us_lower_optical_point_size: OptionU16,
    /// Maximum intended point size (in twips, 1/20 pt) for optical-size fonts.
    pub us_upper_optical_point_size: OptionU16,

    /// Font `head` table coordinate grid resolution per em square (typically `1000` or `2048`).
    // head table (u16/i16 - align 2)
    pub units_per_em: u16,
    /// Font `head` bitfield indicating baseline at y=0, integer scaling, hinting, and losslessness.
    pub font_flags: u16,
    /// Minimum X coordinate across all glyph bounding boxes.
    pub x_min: i16,
    /// Minimum Y coordinate across all glyph bounding boxes.
    pub y_min: i16,
    /// Maximum X coordinate across all glyph bounding boxes.
    pub x_max: i16,
    /// Maximum Y coordinate across all glyph bounding boxes.
    pub y_max: i16,

    /// Horizontal header (`hhea`) typographic distance from baseline to highest ascender.
    // hhea table
    pub ascender: i16,
    /// Horizontal header (`hhea`) typographic distance from baseline to lowest descender (typically negative).
    pub descender: i16,
    /// Horizontal header (`hhea`) recommended inter-line spacing in font units.
    pub line_gap: i16,
    /// Maximum advance width across all glyphs in the `hmtx` table.
    pub advance_width_max: u16,
    /// Minimum left side bearing value across all glyphs.
    pub min_left_side_bearing: i16,
    /// Minimum right side bearing value across all glyphs.
    pub min_right_side_bearing: i16,
    /// Maximum horizontal glyph extent (`lsb + (xMax - xMin)`).
    pub x_max_extent: i16,
    /// Caret vertical rise component (`1` for vertical caret).
    pub caret_slope_rise: i16,
    /// Caret horizontal run component (`0` for vertical caret).
    pub caret_slope_run: i16,
    /// Horizontal caret offset for slanted/italic glyphs.
    pub caret_offset: i16,
    /// Number of full `hMetric` entries stored in the `hmtx` table.
    pub num_h_metrics: u16,

    /// Arithmetic average of nonzero glyph advance widths in font design units.
    // os/2 table (u16/i16 fields)
    pub x_avg_char_width: i16,
    /// Visual stroke weight class on a scale from `100` (Thin) to `900` (Black).
    pub us_weight_class: u16,
    /// Visual character width class from `1` (Ultra-condensed) to `9` (Ultra-expanded).
    pub us_width_class: u16,
    /// Font embedding licensing and subsetting permissions bitmask.
    pub fs_type: u16,
    /// Recommended horizontal size for subscripts in font design units.
    pub y_subscript_x_size: i16,
    /// Recommended vertical size for subscripts in font design units.
    pub y_subscript_y_size: i16,
    /// Recommended horizontal offset for subscripts in font design units.
    pub y_subscript_x_offset: i16,
    /// Recommended vertical baseline offset for subscripts in font design units.
    pub y_subscript_y_offset: i16,
    /// Recommended horizontal size for superscripts in font design units.
    pub y_superscript_x_size: i16,
    /// Recommended vertical size for superscripts in font design units.
    pub y_superscript_y_size: i16,
    /// Recommended horizontal offset for superscripts in font design units.
    pub y_superscript_x_offset: i16,
    /// Recommended vertical baseline offset for superscripts in font design units.
    pub y_superscript_y_offset: i16,
    /// Recommended stroke thickness for strikethrough lines in font units.
    pub y_strikeout_size: i16,
    /// Recommended vertical position of strikethrough lines relative to baseline.
    pub y_strikeout_position: i16,
    /// IBM font family classification and subclass packed into `i16`.
    pub s_family_class: i16,
    /// Font style bitfield (italic, underscore, negative, outlined, strikeout, bold, regular).
    pub fs_selection: u16,
    /// Minimum Unicode code point mapped in this font.
    pub us_first_char_index: u16,
    /// Maximum Unicode code point mapped in this font.
    pub us_last_char_index: u16,

    /// 10-byte PANOSE visual typeface classification descriptor.
    // panose (align 1 - last)
    pub panose: Panose,
}

impl Default for FontMetrics {
    fn default() -> Self {
        Self::zero()
    }
}

impl FontMetrics {
    /// Only for testing, zero-sized font, will always return 0 for every metric
    /// (`units_per_em = 1000`)
    #[must_use]
    pub const fn zero() -> Self {
        Self {
            ul_code_page_range1: OptionU32::None,
            ul_code_page_range2: OptionU32::None,
            ul_unicode_range1: 0,
            ul_unicode_range2: 0,
            ul_unicode_range3: 0,
            ul_unicode_range4: 0,
            ach_vend_id: 0,
            s_typo_ascender: OptionI16::None,
            s_typo_descender: OptionI16::None,
            s_typo_line_gap: OptionI16::None,
            us_win_ascent: OptionU16::None,
            us_win_descent: OptionU16::None,
            sx_height: OptionI16::None,
            s_cap_height: OptionI16::None,
            us_default_char: OptionU16::None,
            us_break_char: OptionU16::None,
            us_max_context: OptionU16::None,
            us_lower_optical_point_size: OptionU16::None,
            us_upper_optical_point_size: OptionU16::None,
            units_per_em: 1000,
            font_flags: 0,
            x_min: 0,
            y_min: 0,
            x_max: 0,
            y_max: 0,
            ascender: 0,
            descender: 0,
            line_gap: 0,
            advance_width_max: 0,
            min_left_side_bearing: 0,
            min_right_side_bearing: 0,
            x_max_extent: 0,
            caret_slope_rise: 0,
            caret_slope_run: 0,
            caret_offset: 0,
            num_h_metrics: 0,
            x_avg_char_width: 0,
            us_weight_class: 400,
            us_width_class: 5,
            fs_type: 0,
            y_subscript_x_size: 0,
            y_subscript_y_size: 0,
            y_subscript_x_offset: 0,
            y_subscript_y_offset: 0,
            y_superscript_x_size: 0,
            y_superscript_y_size: 0,
            y_superscript_x_offset: 0,
            y_superscript_y_offset: 0,
            y_strikeout_size: 0,
            y_strikeout_position: 0,
            s_family_class: 0,
            fs_selection: 0,
            us_first_char_index: 0,
            us_last_char_index: 0,
            panose: Panose::zero(),
        }
    }

    /// Returns the ascender value from the hhea table
    #[must_use]
    pub const fn get_ascender(&self) -> i16 {
        self.ascender
    }

    /// Returns the descender value from the hhea table
    #[must_use]
    pub const fn get_descender(&self) -> i16 {
        self.descender
    }

    /// Returns the line gap value from the hhea table
    #[must_use]
    pub const fn get_line_gap(&self) -> i16 {
        self.line_gap
    }

    /// Returns the maximum advance width from the hhea table
    #[must_use]
    pub const fn get_advance_width_max(&self) -> u16 {
        self.advance_width_max
    }

    /// Returns the minimum left side bearing from the hhea table
    #[must_use]
    pub const fn get_min_left_side_bearing(&self) -> i16 {
        self.min_left_side_bearing
    }

    /// Returns the minimum right side bearing from the hhea table
    #[must_use]
    pub const fn get_min_right_side_bearing(&self) -> i16 {
        self.min_right_side_bearing
    }

    /// Returns the x_min value from the head table
    #[must_use]
    pub const fn get_x_min(&self) -> i16 {
        self.x_min
    }

    /// Returns the y_min value from the head table
    #[must_use]
    pub const fn get_y_min(&self) -> i16 {
        self.y_min
    }

    /// Returns the x_max value from the head table
    #[must_use]
    pub const fn get_x_max(&self) -> i16 {
        self.x_max
    }

    /// Returns the y_max value from the head table
    #[must_use]
    pub const fn get_y_max(&self) -> i16 {
        self.y_max
    }

    /// Returns the maximum extent in the x direction from the hhea table
    #[must_use]
    pub const fn get_x_max_extent(&self) -> i16 {
        self.x_max_extent
    }

    /// Returns the average character width from the os/2 table
    #[must_use]
    pub const fn get_x_avg_char_width(&self) -> i16 {
        self.x_avg_char_width
    }

    /// Returns the subscript x size from the os/2 table
    #[must_use]
    pub const fn get_y_subscript_x_size(&self) -> i16 {
        self.y_subscript_x_size
    }

    /// Returns the subscript y size from the os/2 table
    #[must_use]
    pub const fn get_y_subscript_y_size(&self) -> i16 {
        self.y_subscript_y_size
    }

    /// Returns the subscript x offset from the os/2 table
    #[must_use]
    pub const fn get_y_subscript_x_offset(&self) -> i16 {
        self.y_subscript_x_offset
    }

    /// Returns the subscript y offset from the os/2 table
    #[must_use]
    pub const fn get_y_subscript_y_offset(&self) -> i16 {
        self.y_subscript_y_offset
    }

    /// Returns the superscript x size from the os/2 table
    #[must_use]
    pub const fn get_y_superscript_x_size(&self) -> i16 {
        self.y_superscript_x_size
    }

    /// Returns the superscript y size from the os/2 table
    #[must_use]
    pub const fn get_y_superscript_y_size(&self) -> i16 {
        self.y_superscript_y_size
    }

    /// Returns the superscript x offset from the os/2 table
    #[must_use]
    pub const fn get_y_superscript_x_offset(&self) -> i16 {
        self.y_superscript_x_offset
    }

    /// Returns the superscript y offset from the os/2 table
    #[must_use]
    pub const fn get_y_superscript_y_offset(&self) -> i16 {
        self.y_superscript_y_offset
    }

    /// Returns the strikeout size from the os/2 table
    #[must_use]
    pub const fn get_y_strikeout_size(&self) -> i16 {
        self.y_strikeout_size
    }

    /// Returns the strikeout position from the os/2 table
    #[must_use]
    pub const fn get_y_strikeout_position(&self) -> i16 {
        self.y_strikeout_position
    }

    /// Returns whether typographic metrics should be used (from fs_selection flag)
    #[must_use]
    pub const fn use_typo_metrics(&self) -> bool {
        // Bit 7 of fs_selection indicates USE_TYPO_METRICS
        (self.fs_selection & 0x0080) != 0
    }
}

#[cfg(all(test, feature = "parser"))]
mod tests {
    use super::*;

    #[test]
    fn test_parse_font_weight_keywords() {
        assert_eq!(
            parse_font_weight("normal").unwrap(),
            StyleFontWeight::NORMAL
        );
        assert_eq!(parse_font_weight("bold").unwrap(), StyleFontWeight::BOLD);
        assert_eq!(
            parse_font_weight("lighter").unwrap(),
            StyleFontWeight::Lighter
        );
        assert_eq!(
            parse_font_weight("bolder").unwrap(),
            StyleFontWeight::Bolder
        );
    }

    #[test]
    fn test_parse_font_weight_numbers() {
        assert_eq!(parse_font_weight("100").unwrap(), StyleFontWeight::W100);
        assert_eq!(parse_font_weight("400").unwrap(), StyleFontWeight::NORMAL);
        assert_eq!(parse_font_weight("700").unwrap(), StyleFontWeight::BOLD);
        assert_eq!(parse_font_weight("900").unwrap(), StyleFontWeight::W900);
        // Any number from 1 to 1000 is a weight (a variable font draws it exactly).
        assert_eq!(
            parse_font_weight("450").unwrap(),
            StyleFontWeight::from_number(450.0)
        );
    }

    #[test]
    fn test_parse_font_weight_invalid() {
        assert!(parse_font_weight("thin").is_err());
        assert!(parse_font_weight("").is_err());
        assert!(parse_font_weight("0").is_err());
        assert!(parse_font_weight("1001").is_err());
        assert!(parse_font_weight("boldest").is_err());
    }

    #[test]
    fn test_parse_font_style() {
        assert_eq!(parse_font_style("normal").unwrap(), StyleFontStyle::Normal);
        assert_eq!(parse_font_style("italic").unwrap(), StyleFontStyle::Italic);
        assert_eq!(
            parse_font_style("oblique").unwrap(),
            StyleFontStyle::OBLIQUE
        );
        assert_eq!(
            parse_font_style("  italic  ").unwrap(),
            StyleFontStyle::Italic
        );
        assert!(parse_font_style("slanted").is_err());
    }

    #[test]
    fn test_parse_font_size() {
        assert_eq!(
            parse_style_font_size("16px").unwrap().inner,
            PixelValue::px(16.0)
        );
        assert_eq!(
            parse_style_font_size("1.2em").unwrap().inner,
            PixelValue::em(1.2)
        );
        assert_eq!(
            parse_style_font_size("12pt").unwrap().inner,
            PixelValue::pt(12.0)
        );
        assert_eq!(
            parse_style_font_size("120%").unwrap().inner,
            PixelValue::percent(120.0)
        );
        // A keyword is a size too (CSS Fonts 4 s2.5): `medium` is the 16px
        // default (`font_size_keywords_parse_to_the_sizes_browsers_use`).
        assert_eq!(
            parse_style_font_size("medium").unwrap().inner,
            PixelValue::px(16.0)
        );
    }

    #[test]
    fn test_parse_font_family() {
        // Single unquoted
        let result = parse_style_font_family("Arial").unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::System("Arial".into())
        );

        // Single quoted
        let result = parse_style_font_family("\"Times New Roman\"").unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::System("Times New Roman".into())
        );

        // Multiple
        let result = parse_style_font_family("Georgia, serif").unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::System("Georgia".into())
        );
        assert_eq!(
            result.as_slice()[1],
            StyleFontFamily::System("serif".into())
        );

        // Multiple with quotes and extra whitespace
        let result = parse_style_font_family("  'Courier New'  , monospace  ").unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::System("Courier New".into())
        );
        assert_eq!(
            result.as_slice()[1],
            StyleFontFamily::System("monospace".into())
        );
    }

    /// A family name holds its characters as the input rule has them
    /// (`crate::input_chars`), as every other text does.
    #[test]
    fn a_font_family_name_holds_its_characters_as_the_input_rule_has_them() {
        let result = parse_style_font_family("\"Times\u{0}\", Ser\u{FFFE}if").unwrap();
        assert_eq!(
            result.as_slice(),
            &[
                StyleFontFamily::System("Times\u{FFFD}".into()),
                StyleFontFamily::System("Ser\u{FFFD}if".into()),
            ]
        );
    }

    #[test]
    fn test_parse_system_font_type() {
        use crate::system::SystemFontType;

        // Single system font type
        let result = parse_style_font_family("system:ui").unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::SystemType(SystemFontType::Ui)
        );

        // System font type with bold variant
        let result = parse_style_font_family("system:monospace:bold").unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::SystemType(SystemFontType::MonospaceBold)
        );

        // System font type with italic variant
        let result = parse_style_font_family("system:monospace:italic").unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::SystemType(SystemFontType::MonospaceItalic)
        );

        // System font type with fallback
        let result = parse_style_font_family("system:ui, Arial, sans-serif").unwrap();
        assert_eq!(result.len(), 3);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::SystemType(SystemFontType::Ui)
        );
        assert_eq!(
            result.as_slice()[1],
            StyleFontFamily::System("Arial".into())
        );
        assert_eq!(
            result.as_slice()[2],
            StyleFontFamily::System("sans-serif".into())
        );

        // All system font types
        assert!(parse_style_font_family("system:ui").is_ok());
        assert!(parse_style_font_family("system:ui:bold").is_ok());
        assert!(parse_style_font_family("system:monospace").is_ok());
        assert!(parse_style_font_family("system:monospace:bold").is_ok());
        assert!(parse_style_font_family("system:monospace:italic").is_ok());
        assert!(parse_style_font_family("system:title").is_ok());
        assert!(parse_style_font_family("system:title:bold").is_ok());
        assert!(parse_style_font_family("system:menu").is_ok());
        assert!(parse_style_font_family("system:small").is_ok());
        assert!(parse_style_font_family("system:serif").is_ok());
        assert!(parse_style_font_family("system:serif:bold").is_ok());

        // Invalid system font type should be parsed as regular font name
        let result = parse_style_font_family("system:invalid").unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(
            result.as_slice()[0],
            StyleFontFamily::System("system:invalid".into())
        );
    }

    #[test]
    fn test_system_font_type_css_roundtrip() {
        use crate::system::SystemFontType;

        // Test that as_css_str() and from_css_str() are inverses
        let types = [
            SystemFontType::Ui,
            SystemFontType::UiBold,
            SystemFontType::Monospace,
            SystemFontType::MonospaceBold,
            SystemFontType::MonospaceItalic,
            SystemFontType::Title,
            SystemFontType::TitleBold,
            SystemFontType::Menu,
            SystemFontType::Small,
            SystemFontType::Serif,
            SystemFontType::SerifBold,
        ];

        for ft in &types {
            let css = ft.as_css_str();
            let parsed = SystemFontType::from_css_str(css).unwrap();
            assert_eq!(*ft, parsed, "Roundtrip failed for {ft:?}");
        }
    }

    #[test]
    fn font_size_keywords_parse_to_the_sizes_browsers_use() {
        // CSS Fonts 4 s2.5: `font-size` takes the absolute-size keywords
        // (`xx-small` .. `xxx-large`, Chrome's px at the 16px default) and the
        // relative ones (`smaller` / `larger`, the step the UA sheet's
        // `small` / `big` take). A keyword was a parse error, so the whole
        // declaration was dropped: WPT local/ua/small-is-smaller's reference
        // (`.s { font-size: smaller }`) kept the parent's size while the
        // test's `<small>` shrank.
        for (keyword, px) in [
            ("xx-small", 9.0),
            ("x-small", 10.0),
            ("small", 13.0),
            ("medium", 16.0),
            ("large", 18.0),
            ("x-large", 24.0),
            ("xx-large", 32.0),
            ("xxx-large", 48.0),
        ] {
            assert_eq!(
                parse_style_font_size(keyword).map(|f| f.inner),
                Ok(PixelValue::px(px)),
                "font-size: {keyword}"
            );
        }
        assert_eq!(
            parse_style_font_size("smaller").map(|f| f.inner),
            Ok(PixelValue::const_em_fractional(0, 83)),
            "smaller: the UA sheet's `small` step"
        );
        assert_eq!(
            parse_style_font_size(" Larger ").map(|f| f.inner),
            Ok(PixelValue::const_em_fractional(1, 2)),
            "larger (keywords are ASCII case-insensitive)"
        );
    }
}

#[cfg(test)]
#[allow(clippy::too_many_lines, clippy::float_cmp)]
mod autotest_generated {
    use std::collections::hash_map::DefaultHasher;

    use super::*;
    use crate::props::basic::{error::ParseIntError as CParseIntError, length::SizeMetric};

    fn hash_of<T: Hash>(value: &T) -> u64 {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    /// Leaks nothing: the matching destructor below reconstructs the `Box`.
    fn boxed_font_data(value: u64) -> *const c_void {
        Box::into_raw(Box::new(value)).cast::<c_void>().cast_const()
    }

    extern "C" fn noop_destructor(_ptr: *mut c_void) {}

    // One counter per test: `cargo test` runs tests in parallel within a single
    // process, so a shared counter would race.
    static SINGLE_DTOR_CALLS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn single_counting_destructor(ptr: *mut c_void) {
        SINGLE_DTOR_CALLS.fetch_add(1, AtomicOrdering::SeqCst);
        if !ptr.is_null() {
            unsafe { drop(Box::from_raw(ptr.cast::<u64>())) };
        }
    }

    static CLONE_DTOR_CALLS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn clone_counting_destructor(ptr: *mut c_void) {
        CLONE_DTOR_CALLS.fetch_add(1, AtomicOrdering::SeqCst);
        if !ptr.is_null() {
            unsafe { drop(Box::from_raw(ptr.cast::<u64>())) };
        }
    }

    static MANY_DTOR_CALLS: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn many_counting_destructor(ptr: *mut c_void) {
        MANY_DTOR_CALLS.fetch_add(1, AtomicOrdering::SeqCst);
        if !ptr.is_null() {
            unsafe { drop(Box::from_raw(ptr.cast::<u64>())) };
        }
    }

    // ---------------------------------------------------------------------
    // next_font_ref_id (private)
    // ---------------------------------------------------------------------

    #[test]
    fn next_font_ref_id_is_monotonic_and_never_zero() {
        let a = next_font_ref_id();
        let b = next_font_ref_id();
        // `id == 0` is the "un-initialised / raw-reconstructed" sentinel, so the
        // counter must never hand it out.
        assert!(a >= 1, "id 0 is reserved as the null-handle sentinel");
        assert!(b > a, "ids must be strictly increasing ({a} -> {b})");
    }

    // ---------------------------------------------------------------------
    // FontRef::new / FontRef::get_parsed
    // ---------------------------------------------------------------------

    #[test]
    fn font_ref_new_post_construction_invariants() {
        let ptr = boxed_font_data(0xDEAD);
        let font = FontRef::new(ptr, single_counting_destructor);

        assert_eq!(
            font.get_parsed(),
            ptr,
            "get_parsed must return the pointer passed to new()"
        );
        assert!(font.run_destructor);
        assert!(font.id >= 1);
        assert!(!font.copies.is_null());
        assert_eq!(unsafe { (*font.copies).load(AtomicOrdering::SeqCst) }, 1);

        assert_eq!(SINGLE_DTOR_CALLS.load(AtomicOrdering::SeqCst), 0);
        drop(font);
        assert_eq!(
            SINGLE_DTOR_CALLS.load(AtomicOrdering::SeqCst),
            1,
            "the destructor must run exactly once when the last handle drops"
        );
    }

    #[test]
    fn font_ref_new_accepts_null_pointer_without_panicking() {
        let font = FontRef::new(core::ptr::null(), noop_destructor);
        assert!(font.get_parsed().is_null());
        assert!(font.id >= 1);
        // Debug must not choke on a null `parsed`.
        let dbg = format!("{font:?}");
        assert!(
            dbg.starts_with("FontRef(0x0"),
            "unexpected Debug output: {dbg}"
        );
        assert!(dbg.contains("copies: 1"), "unexpected Debug output: {dbg}");
    }

    #[test]
    fn font_ref_clone_shares_identity_and_defers_the_destructor() {
        let ptr = boxed_font_data(42);
        let original = FontRef::new(ptr, clone_counting_destructor);
        let copy = original.clone();

        assert_eq!(original, copy, "shallow clones are the same font");
        assert_eq!(original.id, copy.id);
        assert_eq!(hash_of(&original), hash_of(&copy));
        assert_eq!(original.cmp(&copy), Ordering::Equal);
        assert_eq!(original.get_parsed(), copy.get_parsed());
        assert_eq!(
            unsafe { (*original.copies).load(AtomicOrdering::SeqCst) },
            2
        );

        drop(copy);
        assert_eq!(
            CLONE_DTOR_CALLS.load(AtomicOrdering::SeqCst),
            0,
            "dropping one of two handles must not free the parsed data"
        );
        drop(original);
        assert_eq!(CLONE_DTOR_CALLS.load(AtomicOrdering::SeqCst), 1);
    }

    #[test]
    fn font_ref_many_clones_run_the_destructor_exactly_once() {
        let ptr = boxed_font_data(7);
        let original = FontRef::new(ptr, many_counting_destructor);
        let clones: Vec<FontRef> = (0..1000).map(|_| original.clone()).collect();

        assert_eq!(
            unsafe { (*original.copies).load(AtomicOrdering::SeqCst) },
            1001
        );
        assert!(clones.iter().all(|c| *c == original));

        drop(clones);
        assert_eq!(MANY_DTOR_CALLS.load(AtomicOrdering::SeqCst), 0);
        drop(original);
        assert_eq!(MANY_DTOR_CALLS.load(AtomicOrdering::SeqCst), 1);
    }

    #[test]
    fn font_ref_identity_is_the_id_not_the_pointer() {
        // Two independently-constructed handles over the *same* pointer value must
        // NOT compare equal — that is the whole point of the `id` field (a freed
        // font's heap address can be reused by a later font).
        let a = FontRef::new(core::ptr::null(), noop_destructor);
        let b = FontRef::new(core::ptr::null(), noop_destructor);

        assert_eq!(a.get_parsed(), b.get_parsed(), "same (null) pointer");
        assert_ne!(a, b, "same pointer must not forge identity");
        assert_ne!(a.id, b.id);
        assert_ne!(hash_of(&a), hash_of(&b));
        assert_eq!(
            a.cmp(&b),
            Ordering::Less,
            "ids are handed out in increasing order"
        );
        assert_eq!(a.partial_cmp(&b), Some(Ordering::Less));
    }

    #[test]
    fn font_ref_raw_zero_handle_is_drop_safe() {
        // A handle reconstructed from raw parts (id == 0, no refcount) must not be
        // dereferenced by Debug/Drop.
        let make = || FontRef {
            parsed: core::ptr::null(),
            copies: core::ptr::null(),
            id: 0,
            run_destructor: false,
            parsed_destructor: noop_destructor,
        };
        let raw = make();
        let raw2 = make();

        assert!(raw.get_parsed().is_null());
        assert_eq!(format!("{raw:?}"), "FontRef(0x0)");
        assert_eq!(raw, raw2, "both carry the id==0 sentinel");

        let cloned = raw.clone();
        assert_eq!(cloned.id, 0);
        assert!(
            cloned.copies.is_null(),
            "cloning must not allocate a refcount for a raw handle"
        );

        drop(cloned);
        drop(raw2);
        drop(raw); // must not double-free / deref null
    }

    // ---------------------------------------------------------------------
    // StyleFontFamily::as_string
    // ---------------------------------------------------------------------

    #[test]
    fn style_font_family_as_string_quotes_only_when_whitespace_is_present() {
        assert_eq!(StyleFontFamily::System("Arial".into()).as_string(), "Arial");
        assert_eq!(
            StyleFontFamily::System("Times New Roman".into()).as_string(),
            "\"Times New Roman\""
        );
        // An empty family name is not quoted (it has no whitespace).
        assert_eq!(StyleFontFamily::System("".into()).as_string(), "");
        // Tabs / newlines count as whitespace.
        assert_eq!(
            StyleFontFamily::System("a\tb".into()).as_string(),
            "\"a\tb\""
        );
        assert_eq!(
            StyleFontFamily::System("a\nb".into()).as_string(),
            "\"a\nb\""
        );
    }

    #[test]
    fn style_font_family_as_string_handles_unicode() {
        // No ASCII whitespace -> unquoted, bytes preserved.
        assert_eq!(
            StyleFontFamily::System("日本語".into()).as_string(),
            "日本語"
        );
        assert_eq!(
            StyleFontFamily::System("\u{1F600}".into()).as_string(),
            "\u{1F600}"
        );
        // Combining marks are not whitespace.
        assert_eq!(
            StyleFontFamily::System("e\u{0301}".into()).as_string(),
            "e\u{0301}"
        );
        // U+00A0 NO-BREAK SPACE *is* `char::is_whitespace`, so it gets quoted.
        assert_eq!(
            StyleFontFamily::System("a\u{00A0}b".into()).as_string(),
            "\"a\u{00A0}b\""
        );
    }

    #[test]
    fn style_font_family_as_string_file_and_systemtype_and_ref() {
        // `File` is never quoted, even when it contains whitespace.
        assert_eq!(
            StyleFontFamily::File("my font.ttf".into()).as_string(),
            "url(my font.ttf)"
        );
        assert_eq!(
            StyleFontFamily::SystemType(SystemFontType::MonospaceBold).as_string(),
            "system:monospace:bold"
        );

        let ptr = 0xdead_beef_usize as *const c_void;
        let fam = StyleFontFamily::Ref(FontRef::new(ptr, noop_destructor));
        assert_eq!(fam.as_string(), "font-ref(0xdeadbeef)");
    }

    #[test]
    fn style_font_family_as_string_on_huge_name_does_not_panic() {
        let huge = "x".repeat(1_000_000);
        let fam = StyleFontFamily::System(huge.as_str().into());
        assert_eq!(fam.as_string().len(), 1_000_000);
    }

    // ---------------------------------------------------------------------
    // parse_font_weight
    // ---------------------------------------------------------------------

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_valid_minimal_and_full_roundtrip() {
        assert_eq!(
            parse_font_weight("normal").unwrap(),
            StyleFontWeight::NORMAL
        );

        for weight in [
            StyleFontWeight::Lighter,
            StyleFontWeight::W100,
            StyleFontWeight::W200,
            StyleFontWeight::W300,
            StyleFontWeight::NORMAL,
            StyleFontWeight::W500,
            StyleFontWeight::W600,
            StyleFontWeight::BOLD,
            StyleFontWeight::W800,
            StyleFontWeight::W900,
            StyleFontWeight::Bolder,
            StyleFontWeight::from_number(350.0),
            StyleFontWeight::from_number(650.5),
            StyleFontWeight::from_number(1.0),
            StyleFontWeight::from_number(1000.0),
        ] {
            let css = weight.print_as_css_value();
            assert_eq!(
                parse_font_weight(&css).unwrap(),
                weight,
                "encode==decode failed for {weight:?} (printed as {css:?})"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_numeric_aliases_collapse_onto_keywords() {
        // 400/700 are accepted but re-print as keywords, so the *string* round-trip
        // is deliberately lossy in one direction.
        assert_eq!(parse_font_weight("400").unwrap(), StyleFontWeight::NORMAL);
        assert_eq!(parse_font_weight("700").unwrap(), StyleFontWeight::BOLD);
        assert_eq!(StyleFontWeight::NORMAL.print_as_css_value(), "normal");
        assert_eq!(StyleFontWeight::BOLD.print_as_css_value(), "bold");
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_rejects_empty_and_whitespace_only() {
        for input in ["", " ", "   ", "\t\n", "\r\n\t "] {
            let err = parse_font_weight(input).unwrap_err();
            assert!(
                matches!(
                    err,
                    CssFontWeightParseError::InvalidValue(InvalidValueErr(""))
                ),
                "expected trimmed InvalidValue(\"\") for {input:?}, got {err:?}"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_rejects_garbage_and_reports_the_trimmed_input() {
        assert_eq!(
            parse_font_weight("  thin  ").unwrap_err(),
            CssFontWeightParseError::InvalidValue(InvalidValueErr("thin")),
            "the error must carry the trimmed input"
        );
        for input in [
            "thin",
            "boldest",
            "bold;garbage",
            "normal!",
            "\u{0}\u{1}\u{7f}",
            "-",
        ] {
            assert!(
                parse_font_weight(input).is_err(),
                "{input:?} must not parse"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_rejects_boundary_numbers_without_ever_yielding_invalidnumber() {
        // `parse_font_weight` only matches literal keyword/number strings; it never
        // calls `str::parse`, so the `InvalidNumber` variant is unreachable here.
        for input in [
            "0",
            "-0",
            "1001",
            "4e2",
            "9223372036854775807",
            "-9223372036854775808",
            "18446744073709551616",
            "NaN",
            "inf",
            "-inf",
            "1e309",
        ] {
            let err = parse_font_weight(input).unwrap_err();
            assert!(
                matches!(err, CssFontWeightParseError::InvalidValue(_)),
                "{input:?} should be an InvalidValue, got {err:?}"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_trims_unicode_whitespace() {
        // `str::trim` uses `char::is_whitespace`, so U+00A0 / U+2028 are stripped —
        // stricter CSS tokenisers would not do this.
        assert_eq!(
            parse_font_weight("\u{00A0}bold\u{00A0}").unwrap(),
            StyleFontWeight::BOLD
        );
        assert_eq!(
            parse_font_weight("\u{2028}400").unwrap(),
            StyleFontWeight::NORMAL
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_unicode_garbage_is_rejected_and_displayable() {
        let err = parse_font_weight("\u{1F600}").unwrap_err();
        assert_eq!(
            err,
            CssFontWeightParseError::InvalidValue(InvalidValueErr("\u{1F600}"))
        );
        // Display / Debug must not panic on multibyte payloads.
        let msg = format!("{err}");
        assert!(msg.contains('\u{1F600}'), "unexpected message: {msg}");
        assert!(!format!("{err:?}").is_empty());

        assert!(
            parse_font_weight("bold\u{0301}").is_err(),
            "combining mark must not be trimmed"
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_weight_survives_extremely_long_and_deeply_nested_input() {
        let long = "bold".repeat(250_000); // 1_000_000 chars
        assert!(parse_font_weight(&long).is_err());

        let nested = "(".repeat(10_000);
        assert!(parse_font_weight(&nested).is_err());

        let long_digits = "9".repeat(100_000);
        assert!(parse_font_weight(&long_digits).is_err());
    }

    // ---------------------------------------------------------------------
    // parse_font_style
    // ---------------------------------------------------------------------

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_style_valid_minimal_and_full_roundtrip() {
        assert_eq!(parse_font_style("normal").unwrap(), StyleFontStyle::Normal);
        for style in [
            StyleFontStyle::Normal,
            StyleFontStyle::Italic,
            StyleFontStyle::OBLIQUE,
            StyleFontStyle::Oblique(FloatValue::const_new(20)),
            StyleFontStyle::Oblique(FloatValue::const_new(-10)),
        ] {
            let css = style.print_as_css_value();
            assert_eq!(
                parse_font_style(&css).unwrap(),
                style,
                "encode==decode failed for {style:?}"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_style_rejects_empty_whitespace_and_garbage() {
        for input in ["", "   ", "\t\n"] {
            assert_eq!(
                parse_font_style(input).unwrap_err(),
                CssFontStyleParseError::InvalidValue(InvalidValueErr(""))
            );
        }
        for input in [
            "slanted",
            "italics",
            "ITALIC",
            "italic;garbage",
            "oblique 91deg",
            "italic 10deg",
            "0",
            "-0",
            "NaN",
            "inf",
            "9223372036854775807",
        ] {
            assert!(parse_font_style(input).is_err(), "{input:?} must not parse");
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_style_leading_trailing_junk_and_unicode() {
        assert_eq!(
            parse_font_style("  italic  ").unwrap(),
            StyleFontStyle::Italic
        );
        assert_eq!(
            parse_font_style(" italic;").unwrap_err(),
            CssFontStyleParseError::InvalidValue(InvalidValueErr("italic;"))
        );
        let err = parse_font_style("\u{1F600}\u{0301}").unwrap_err();
        assert!(!format!("{err}").is_empty());
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_font_style_survives_extremely_long_and_deeply_nested_input() {
        let long = "italic".repeat(200_000); // 1_200_000 chars
        assert!(parse_font_style(&long).is_err());
        let nested = "[".repeat(10_000);
        assert!(parse_font_style(&nested).is_err());
    }

    // ---------------------------------------------------------------------
    // parse_style_font_size
    // ---------------------------------------------------------------------

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_valid_minimal_and_metric_roundtrip() {
        assert_eq!(
            parse_style_font_size("16px").unwrap().inner,
            PixelValue::px(16.0)
        );

        // NOTE: `SizeMetric::Vmin` is deliberately excluded — see
        // `parse_style_font_size_vmin_is_shadowed_by_the_in_suffix`.
        for metric in [
            SizeMetric::Px,
            SizeMetric::Pt,
            SizeMetric::Em,
            SizeMetric::Rem,
            SizeMetric::In,
            SizeMetric::Cm,
            SizeMetric::Mm,
            SizeMetric::Percent,
            SizeMetric::Vw,
            SizeMetric::Vh,
            SizeMetric::Vmax,
        ] {
            let size = StyleFontSize {
                inner: PixelValue::from_metric(metric, 12.0),
            };
            let css = size.print_as_css_value();
            assert_eq!(
                parse_style_font_size(&css).unwrap(),
                size,
                "encode==decode failed for {metric:?} (printed as {css:?})"
            );
        }

        // The default (12pt) must survive a print/parse round-trip too.
        let default = StyleFontSize::default();
        assert_eq!(default.print_as_css_value(), "12pt");
        assert_eq!(parse_style_font_size("12pt").unwrap(), default);
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_vmin_is_shadowed_by_the_in_suffix() {
        // FIXED (was a characterization of the bug): "in" used to be tested before
        // "vmin", so "12vmin" stripped to "12vm" and failed to parse. The suffix
        // table in css/src/props/basic/pixel.rs now orders "vmin" ahead of "in", so
        // font-size in vmin round-trips.
        let size = StyleFontSize {
            inner: PixelValue::from_metric(SizeMetric::Vmin, 12.0),
        };
        let css = size.print_as_css_value();
        assert_eq!(css, "12vmin");

        assert_eq!(
            parse_style_font_size(&css).unwrap().inner,
            PixelValue::from_metric(SizeMetric::Vmin, 12.0)
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_rejects_empty_and_whitespace_only() {
        for input in ["", " ", "   ", "\t\n"] {
            let err = parse_style_font_size(input).unwrap_err();
            assert_eq!(
                err,
                CssStyleFontSizeParseError::PixelValue(CssPixelValueParseError::EmptyString),
                "unexpected error for {input:?}"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_rejects_garbage_and_bare_units() {
        let err = parse_style_font_size("px").unwrap_err();
        assert!(
            matches!(
                err,
                CssStyleFontSizeParseError::PixelValue(CssPixelValueParseError::NoValueGiven(
                    "px",
                    SizeMetric::Px
                ))
            ),
            "expected NoValueGiven, got {err:?}"
        );

        // (`medium` / `larger` are sizes: font_size_keywords_parse_to_the_sizes_browsers_use)
        for input in [
            "mediumish",
            "larger than life",
            "16PX", // unit matching is case-sensitive
            "16px;junk",
            "16 px junk",
            "\u{1F600}",
            "--",
            "px16",
        ] {
            assert!(
                parse_style_font_size(input).is_err(),
                "{input:?} must not parse"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_accepts_unitless_numbers_as_px() {
        // Deviation from CSS (which only allows a unitless `0`): any bare number is
        // accepted and silently treated as `px`.
        assert_eq!(
            parse_style_font_size("0").unwrap().inner,
            PixelValue::px(0.0)
        );
        assert_eq!(
            parse_style_font_size("16").unwrap().inner,
            PixelValue::px(16.0)
        );
        assert_eq!(
            parse_style_font_size("-16").unwrap().inner,
            PixelValue::px(-16.0)
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_boundary_numbers_saturate_instead_of_panicking() {
        // Signed zero collapses to +0.
        assert_eq!(
            parse_style_font_size("-0px").unwrap().inner.number.get(),
            0.0
        );
        assert_eq!(
            parse_style_font_size("0px").unwrap().inner.number.get(),
            0.0
        );

        // f32 overflow -> +/-inf -> the isize encoding saturates (no UB, no panic).
        let big = parse_style_font_size("1e40px").unwrap().inner.number.get();
        assert!(
            big.is_finite() && big > 0.0,
            "expected a saturated finite value, got {big}"
        );
        let small = parse_style_font_size("-1e40px").unwrap().inner.number.get();
        assert!(
            small.is_finite() && small < 0.0,
            "expected a saturated finite value, got {small}"
        );

        // Literal infinities are accepted by `f32::from_str` and saturate as well.
        let inf = parse_style_font_size("inf").unwrap().inner.number.get();
        assert!(inf.is_finite() && inf > 0.0);
        let neg_inf = parse_style_font_size("-infinitypx")
            .unwrap()
            .inner
            .number
            .get();
        assert!(neg_inf.is_finite() && neg_inf < 0.0);

        // i64::MAX / u64::MAX as bare numbers: no overflow panic.
        for input in ["9223372036854775807", "18446744073709551615px"] {
            let v = parse_style_font_size(input).unwrap().inner.number.get();
            assert!(v.is_finite(), "{input:?} produced {v}");
        }

        // Sub-milli precision is truncated by the fixed-point encoding, not rounded.
        assert_eq!(
            parse_style_font_size("16.0004px").unwrap().inner,
            PixelValue::px(16.0)
        );
        assert_eq!(
            parse_style_font_size("1e-40px").unwrap().inner.number.get(),
            0.0
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_nan_is_silently_coerced_to_zero() {
        // `f32::from_str` accepts "NaN", and the fixed-point cast maps NaN -> 0.
        // A stricter CSS parser would reject this outright; asserted as-is.
        let parsed = parse_style_font_size("NaN").unwrap();
        assert_eq!(parsed.inner.metric, SizeMetric::Px);
        assert_eq!(parsed.inner.number.get(), 0.0);
        assert_eq!(
            parse_style_font_size("nanpx").unwrap().inner.number.get(),
            0.0
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_leading_trailing_whitespace_is_trimmed() {
        assert_eq!(
            parse_style_font_size("  16px  ").unwrap().inner,
            PixelValue::px(16.0)
        );
        // Whitespace *between* number and unit is tolerated as well.
        assert_eq!(
            parse_style_font_size("16 px").unwrap().inner,
            PixelValue::px(16.0)
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_size_survives_extremely_long_and_deeply_nested_input() {
        let long_digits = "1".repeat(50_000);
        let parsed = parse_style_font_size(&long_digits).unwrap();
        assert!(parsed.inner.number.get().is_finite());

        let long_garbage = "z".repeat(1_000_000);
        assert!(parse_style_font_size(&long_garbage).is_err());

        let nested = "(".repeat(10_000);
        assert!(parse_style_font_size(&nested).is_err());
    }

    // ---------------------------------------------------------------------
    // parse_style_font_family
    // ---------------------------------------------------------------------

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_valid_minimal() {
        let parsed = parse_style_font_family("Arial").unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("Arial".into())
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_never_returns_err() {
        // Every failure path inside the parser falls back to "treat it as an
        // unquoted family name", so the `Err` half of the signature (and with it
        // `CssStyleFontFamilyParseError`) is unreachable. Documented, not weakened.
        let nested = "(".repeat(10_000);
        let long = "x".repeat(1_000_000);
        let inputs: Vec<&str> = vec![
            "",
            "   ",
            "\t\n",
            ",",
            ",,,",
            "'unclosed",
            "\"unclosed",
            "\"Arial'",
            "'Arial\"",
            "\u{1F600}",
            "system:",
            "system:bogus",
            "url(x.ttf)",
            "font-ref(0xdeadbeef)",
            "\u{0}\u{7f}",
            &nested,
            &long,
        ];
        for input in inputs {
            assert!(
                parse_style_font_family(input).is_ok(),
                "parse_style_font_family unexpectedly failed for {:?}",
                &input[..input.len().min(32)]
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_empty_input_yields_one_empty_family() {
        // Deviation from CSS (an empty font-family list is invalid there): the
        // parser produces a single, empty `System` name instead of erroring.
        let parsed = parse_style_font_family("").unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed.as_slice()[0], StyleFontFamily::System("".into()));

        let parsed = parse_style_font_family("   ").unwrap();
        assert_eq!(parsed.as_slice()[0], StyleFontFamily::System("".into()));

        let parsed = parse_style_font_family(",,,").unwrap();
        assert_eq!(parsed.len(), 4, "N commas produce N+1 (empty) families");
        assert!(parsed
            .iter()
            .all(|f| *f == StyleFontFamily::System("".into())));
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_unclosed_quotes_keep_the_quote_character() {
        // `strip_quotes` errors, and the parser then keeps the *raw* token — so the
        // quote survives into the family name rather than surfacing UnclosedQuotes.
        let parsed = parse_style_font_family("'unclosed").unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("'unclosed".into())
        );

        let parsed = parse_style_font_family("\"Arial'").unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("\"Arial'".into())
        );

        // An empty quoted string strips down to an empty family name.
        let parsed = parse_style_font_family("\"\"").unwrap();
        assert_eq!(parsed.as_slice()[0], StyleFontFamily::System("".into()));
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_system_prefix_is_case_sensitive_and_falls_back() {
        // Unknown `system:` types fall through to a literal family name.
        let parsed = parse_style_font_family("system:bogus").unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("system:bogus".into())
        );
        let parsed = parse_style_font_family("system:").unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("system:".into())
        );
        // Uppercase prefix is not recognised as a system font.
        let parsed = parse_style_font_family("SYSTEM:UI").unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("SYSTEM:UI".into())
        );
        let parsed = parse_style_font_family("system:UI").unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("system:UI".into())
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_never_produces_file_or_ref_variants() {
        for input in [
            "url(x.ttf)",
            "font-ref(0x1)",
            "Arial",
            "system:ui",
            "'a'",
            "\u{1F600}",
        ] {
            let parsed = parse_style_font_family(input).unwrap();
            assert!(
                parsed.iter().all(|f| matches!(
                    f,
                    StyleFontFamily::System(_) | StyleFontFamily::SystemType(_)
                )),
                "the parser must only ever yield System/SystemType, got {parsed:?}"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_handles_unicode_names() {
        let parsed = parse_style_font_family("日本語, \u{1F600}, e\u{0301}").unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("日本語".into())
        );
        assert_eq!(
            parsed.as_slice()[1],
            StyleFontFamily::System("\u{1F600}".into())
        );
        assert_eq!(
            parsed.as_slice()[2],
            StyleFontFamily::System("e\u{0301}".into())
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn parse_style_font_family_survives_extremely_long_and_deeply_nested_input() {
        let huge_name = "x".repeat(1_000_000);
        let parsed = parse_style_font_family(&huge_name).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System(huge_name.as_str().into())
        );

        let many = "Arial,".repeat(10_000);
        let parsed = parse_style_font_family(&many).unwrap();
        assert_eq!(parsed.len(), 10_001, "trailing comma adds one empty family");

        let nested = "(".repeat(10_000);
        let parsed = parse_style_font_family(&nested).unwrap();
        assert_eq!(parsed.len(), 1);
    }

    // ---------------------------------------------------------------------
    // as_string <-> parse_style_font_family round-trips
    // ---------------------------------------------------------------------

    #[cfg(feature = "parser")]
    #[test]
    fn style_font_family_as_string_roundtrips_through_the_parser() {
        for name in [
            "Arial",
            "Times New Roman",
            "",
            "日本語",
            "a\u{00A0}b",
            "Fo\"o",
            "serif",
        ] {
            let family = StyleFontFamily::System(name.into());
            let css = family.as_string();
            let parsed = parse_style_font_family(&css).unwrap();
            assert_eq!(parsed.len(), 1, "{name:?} printed as {css:?}");
            assert_eq!(
                parsed.as_slice()[0],
                family,
                "encode==decode failed for {name:?}"
            );
        }

        for ft in [
            SystemFontType::Ui,
            SystemFontType::UiBold,
            SystemFontType::Monospace,
            SystemFontType::MonospaceBold,
            SystemFontType::MonospaceItalic,
            SystemFontType::Title,
            SystemFontType::TitleBold,
            SystemFontType::Menu,
            SystemFontType::Small,
            SystemFontType::Serif,
            SystemFontType::SerifBold,
        ] {
            let family = StyleFontFamily::SystemType(ft);
            let parsed = parse_style_font_family(&family.as_string()).unwrap();
            assert_eq!(
                parsed.as_slice()[0],
                family,
                "encode==decode failed for {ft:?}"
            );
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn style_font_family_as_string_quotes_a_name_with_a_comma() {
        // `as_string()` quotes a name with a comma, and the parser splits the
        // list only at top-level commas, so the name round-trips as ONE family
        // (it used to print bare and re-parse as two).
        let family = StyleFontFamily::System("Foo,Bar".into());
        assert_eq!(family.as_string(), "\"Foo,Bar\"");
        let parsed = parse_style_font_family(&family.as_string()).unwrap();
        assert_eq!(parsed.as_slice(), &[family]);
    }

    #[cfg(feature = "parser")]
    #[test]
    fn style_font_family_file_and_ref_do_not_roundtrip() {
        // `url(...)` / `font-ref(...)` are printable but not parseable: they come
        // back as plain `System` names.
        let file = StyleFontFamily::File("f.ttf".into());
        let parsed = parse_style_font_family(&file.as_string()).unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("url(f.ttf)".into())
        );

        let font = StyleFontFamily::Ref(FontRef::new(core::ptr::null(), noop_destructor));
        let parsed = parse_style_font_family(&font.as_string()).unwrap();
        assert_eq!(
            parsed.as_slice()[0],
            StyleFontFamily::System("font-ref(0x0)".into())
        );
    }

    #[cfg(feature = "parser")]
    #[test]
    fn style_font_family_vec_print_as_css_value_roundtrips() {
        let css = "Arial, \"Times New Roman\", system:ui";
        let parsed = parse_style_font_family(css).unwrap();
        assert_eq!(parsed.print_as_css_value(), css);
        let reparsed = parse_style_font_family(&parsed.print_as_css_value()).unwrap();
        assert_eq!(reparsed, parsed, "encode==decode failed for a font stack");
    }

    // ---------------------------------------------------------------------
    // Error to_contained / to_shared
    // ---------------------------------------------------------------------

    #[test]
    fn css_font_weight_parse_error_invalid_value_roundtrips() {
        for value in ["", "thin", "\u{1F600}", "a\u{0}b"] {
            let shared = CssFontWeightParseError::InvalidValue(InvalidValueErr(value));
            let owned = shared.to_contained();
            assert_eq!(
                owned,
                CssFontWeightParseErrorOwned::InvalidValue(InvalidValueErrOwned {
                    value: value.into()
                })
            );
            assert_eq!(
                owned.to_shared(),
                shared,
                "to_contained/to_shared must round-trip"
            );
            assert!(!format!("{shared}").is_empty());
        }
    }

    #[test]
    fn css_font_weight_parse_error_invalid_number_roundtrips() {
        let cases = [
            "".parse::<i32>().unwrap_err(),
            "x".parse::<i32>().unwrap_err(),
            "99999999999999999999".parse::<i32>().unwrap_err(),
            "-99999999999999999999".parse::<i32>().unwrap_err(),
        ];
        for err in cases {
            let shared = CssFontWeightParseError::InvalidNumber(err);
            let owned = shared.to_contained();
            assert_eq!(
                owned.to_shared(),
                shared,
                "kind must survive the FFI round-trip"
            );
            assert!(!format!("{shared}").is_empty());
        }
    }

    #[test]
    fn css_font_weight_parse_error_zero_kind_roundtrip_is_lossy() {
        // `IntErrorKind::Zero` cannot be reconstructed on stable Rust — the source
        // documents this; assert the documented degradation to InvalidDigit.
        let zero_err = "0".parse::<core::num::NonZeroU32>().unwrap_err();
        let shared = CssFontWeightParseError::InvalidNumber(zero_err);
        let owned = shared.to_contained();
        assert_eq!(
            owned,
            CssFontWeightParseErrorOwned::InvalidNumber(CParseIntError::Zero),
            "the Zero kind must survive into the owned form"
        );
        assert_ne!(
            owned.to_shared(),
            shared,
            "to_std() cannot rebuild a Zero-kind ParseIntError (documented)"
        );
    }

    #[test]
    fn css_font_style_parse_error_roundtrips() {
        for value in ["", "slanted", "\u{1F600}"] {
            let shared = CssFontStyleParseError::InvalidValue(InvalidValueErr(value));
            let owned = shared.to_contained();
            assert_eq!(
                owned,
                CssFontStyleParseErrorOwned::InvalidValue(InvalidValueErrOwned {
                    value: value.into()
                })
            );
            assert_eq!(owned.to_shared(), shared);
            assert!(!format!("{shared}").is_empty());
        }
    }

    #[test]
    fn css_style_font_size_parse_error_roundtrips_every_variant() {
        let cases = [
            CssPixelValueParseError::EmptyString,
            CssPixelValueParseError::NoValueGiven("px", SizeMetric::Px),
            CssPixelValueParseError::NoValueGiven("%", SizeMetric::Percent),
            CssPixelValueParseError::ValueParseErr("abc".parse::<f32>().unwrap_err(), "abc"),
            CssPixelValueParseError::ValueParseErr("".parse::<f32>().unwrap_err(), ""),
            CssPixelValueParseError::InvalidPixelValue("medium"),
            CssPixelValueParseError::InvalidPixelValue("\u{1F600}"),
        ];
        for inner in cases {
            let shared = CssStyleFontSizeParseError::PixelValue(inner);
            let owned = shared.to_contained();
            assert_eq!(
                owned.to_shared(),
                shared,
                "to_contained/to_shared must round-trip"
            );
            assert!(!format!("{shared}").is_empty());
        }
    }

    #[cfg(feature = "parser")]
    #[test]
    fn css_style_font_family_parse_error_roundtrips_every_variant() {
        let cases = [
            CssStyleFontFamilyParseError::InvalidStyleFontFamily(""),
            CssStyleFontFamilyParseError::InvalidStyleFontFamily("bogus"),
            CssStyleFontFamilyParseError::UnclosedQuotes(UnclosedQuotesError("\"Arial")),
            CssStyleFontFamilyParseError::UnclosedQuotes(UnclosedQuotesError("\u{1F600}")),
        ];
        for shared in cases {
            let owned = shared.to_contained();
            assert_eq!(
                owned.to_shared(),
                shared,
                "to_contained/to_shared must round-trip"
            );
            assert!(!format!("{shared}").is_empty());
        }
    }

    // ---------------------------------------------------------------------
    // FormatAsRustCode / defaults / ordering
    // ---------------------------------------------------------------------

    #[test]
    fn font_enum_defaults_and_ordering() {
        assert_eq!(StyleFontWeight::default(), StyleFontWeight::NORMAL);
        assert_eq!(StyleFontStyle::default(), StyleFontStyle::Normal);
        assert_eq!(StyleFontSize::default().inner, PixelValue::const_pt(12));

        // Derived Ord follows declaration order: the numbers (ordered by
        // value), then `lighter`, then `bolder`.
        assert!(StyleFontWeight::W100 < StyleFontWeight::W900);
        assert!(StyleFontWeight::NORMAL < StyleFontWeight::BOLD);
        assert!(StyleFontWeight::W900 < StyleFontWeight::Lighter);
        assert!(StyleFontWeight::Lighter < StyleFontWeight::Bolder);
    }

    #[test]
    fn bolder_and_lighter_follow_the_relative_weight_table() {
        use StyleFontWeight::{Bolder, Lighter};
        // Associated constants cannot be imported like variants.
        const W100: StyleFontWeight = StyleFontWeight::W100;
        const W200: StyleFontWeight = StyleFontWeight::W200;
        const W300: StyleFontWeight = StyleFontWeight::W300;
        const NORMAL: StyleFontWeight = StyleFontWeight::NORMAL;
        const W500: StyleFontWeight = StyleFontWeight::W500;
        const W600: StyleFontWeight = StyleFontWeight::W600;
        const BOLD: StyleFontWeight = StyleFontWeight::BOLD;
        const W800: StyleFontWeight = StyleFontWeight::W800;
        const W900: StyleFontWeight = StyleFontWeight::W900;
        // CSS Fonts 4 s2.2: (parent, bolder, lighter).
        for (parent, bolder, lighter) in [
            (W100, NORMAL, W100),
            (W200, NORMAL, W100),
            (W300, NORMAL, W100),
            (NORMAL, BOLD, W100),
            (W500, BOLD, W100),
            (W600, W900, NORMAL),
            (BOLD, W900, NORMAL),
            (W800, W900, BOLD),
            (W900, W900, BOLD),
            // a parent still a keyword counts as 400
            (Bolder, BOLD, W100),
        ] {
            assert_eq!(Bolder.computed(parent), bolder, "bolder than {parent:?}");
            assert_eq!(Lighter.computed(parent), lighter, "lighter than {parent:?}");
        }
        // Any other weight is its own computed value.
        assert_eq!(W300.computed(W900), W300);
        assert!(Bolder.is_relative() && Lighter.is_relative() && !BOLD.is_relative());
    }

    #[cfg(feature = "codegen")]
    #[test]
    fn format_as_rust_code_names_the_constants_and_spells_the_numbers() {
        for (weight, name) in [
            (StyleFontWeight::Lighter, "Lighter"),
            (StyleFontWeight::W100, "W100"),
            (StyleFontWeight::W200, "W200"),
            (StyleFontWeight::W300, "W300"),
            (StyleFontWeight::NORMAL, "NORMAL"),
            (StyleFontWeight::W500, "W500"),
            (StyleFontWeight::W600, "W600"),
            (StyleFontWeight::BOLD, "BOLD"),
            (StyleFontWeight::W800, "W800"),
            (StyleFontWeight::W900, "W900"),
            (StyleFontWeight::Bolder, "Bolder"),
        ] {
            assert_eq!(
                weight.format_as_rust_code(0),
                format!("StyleFontWeight::{name}")
            );
        }
        assert_eq!(
            StyleFontWeight::from_number(350.0).format_as_rust_code(0),
            "StyleFontWeight::Number(FloatValue::const_new_fractional(350, 0))"
        );
        for (style, text) in [
            (StyleFontStyle::Normal, "StyleFontStyle::Normal"),
            (StyleFontStyle::Italic, "StyleFontStyle::Italic"),
            (
                StyleFontStyle::Oblique(FloatValue::const_new(20)),
                "StyleFontStyle::Oblique(FloatValue::const_new_fractional(20, 0))",
            ),
        ] {
            assert_eq!(style.format_as_rust_code(0), text);
        }
        assert_eq!(
            StyleFontFamily::SystemType(SystemFontType::Ui).format_as_rust_code(0),
            "StyleFontFamily::SystemType(SystemFontType::Ui)"
        );
        assert!(StyleFontFamily::System("Arial".into())
            .format_as_rust_code(0)
            .starts_with("StyleFontFamily::System(STRING_"));
        assert!(StyleFontFamily::File("a.ttf".into())
            .format_as_rust_code(0)
            .starts_with("StyleFontFamily::File(STRING_"));
    }

    // ---------------------------------------------------------------------
    // Panose::zero / FontMetrics::zero + getters
    // ---------------------------------------------------------------------

    #[test]
    fn panose_zero_is_the_neutral_element() {
        const P: Panose = Panose::zero();
        assert_eq!(P, Panose::default());
        assert_eq!(hash_of(&P), hash_of(&Panose::default()));
        assert_eq!(P.family_type, 0);
        assert_eq!(P.serif_style, 0);
        assert_eq!(P.weight, 0);
        assert_eq!(P.proportion, 0);
        assert_eq!(P.contrast, 0);
        assert_eq!(P.stroke_variation, 0);
        assert_eq!(P.arm_style, 0);
        assert_eq!(P.letterform, 0);
        assert_eq!(P.midline, 0);
        assert_eq!(P.x_height, 0);

        let mut max = Panose::zero();
        max.family_type = u8::MAX;
        assert!(max > P, "derived Ord must order by the first field");
    }

    #[test]
    fn font_metrics_zero_invariants() {
        const M: FontMetrics = FontMetrics::zero();
        assert_eq!(M, FontMetrics::default());

        // Documented: a zero font still declares a sane em square / weight class.
        assert_eq!(M.units_per_em, 1000);
        assert_eq!(M.us_weight_class, 400);
        assert_eq!(M.us_width_class, 5);
        assert_eq!(M.panose, Panose::zero());

        assert_eq!(M.get_ascender(), 0);
        assert_eq!(M.get_descender(), 0);
        assert_eq!(M.get_line_gap(), 0);
        assert_eq!(M.get_advance_width_max(), 0);
        assert_eq!(M.get_min_left_side_bearing(), 0);
        assert_eq!(M.get_min_right_side_bearing(), 0);
        assert_eq!(M.get_x_min(), 0);
        assert_eq!(M.get_y_min(), 0);
        assert_eq!(M.get_x_max(), 0);
        assert_eq!(M.get_y_max(), 0);
        assert_eq!(M.get_x_max_extent(), 0);
        assert_eq!(M.get_x_avg_char_width(), 0);
        assert_eq!(M.get_y_subscript_x_size(), 0);
        assert_eq!(M.get_y_subscript_y_size(), 0);
        assert_eq!(M.get_y_subscript_x_offset(), 0);
        assert_eq!(M.get_y_subscript_y_offset(), 0);
        assert_eq!(M.get_y_superscript_x_size(), 0);
        assert_eq!(M.get_y_superscript_y_size(), 0);
        assert_eq!(M.get_y_superscript_x_offset(), 0);
        assert_eq!(M.get_y_superscript_y_offset(), 0);
        assert_eq!(M.get_y_strikeout_size(), 0);
        assert_eq!(M.get_y_strikeout_position(), 0);
        assert!(!M.use_typo_metrics());

        assert!(matches!(M.ul_code_page_range1, OptionU32::None));
        assert!(matches!(M.ul_code_page_range2, OptionU32::None));
        assert!(matches!(M.s_typo_ascender, OptionI16::None));
        assert!(matches!(M.s_typo_descender, OptionI16::None));
        assert!(matches!(M.s_typo_line_gap, OptionI16::None));
        assert!(matches!(M.us_win_ascent, OptionU16::None));
        assert!(matches!(M.us_win_descent, OptionU16::None));
        assert!(matches!(M.sx_height, OptionI16::None));
        assert!(matches!(M.s_cap_height, OptionI16::None));
    }

    #[test]
    fn font_metrics_getters_return_extreme_values_unchanged() {
        let mut m = FontMetrics::zero();
        m.ascender = i16::MAX;
        m.descender = i16::MIN;
        m.line_gap = i16::MIN;
        m.advance_width_max = u16::MAX;
        m.min_left_side_bearing = i16::MIN;
        m.min_right_side_bearing = i16::MAX;
        m.x_min = i16::MIN;
        m.y_min = i16::MIN;
        m.x_max = i16::MAX;
        m.y_max = i16::MAX;
        m.x_max_extent = i16::MAX;
        m.x_avg_char_width = i16::MIN;
        m.y_subscript_x_size = i16::MAX;
        m.y_subscript_y_size = i16::MIN;
        m.y_subscript_x_offset = i16::MAX;
        m.y_subscript_y_offset = i16::MIN;
        m.y_superscript_x_size = i16::MAX;
        m.y_superscript_y_size = i16::MIN;
        m.y_superscript_x_offset = i16::MAX;
        m.y_superscript_y_offset = i16::MIN;
        m.y_strikeout_size = i16::MAX;
        m.y_strikeout_position = i16::MIN;

        // Getters are plain field reads: no clamping, no sign flips, no panics.
        assert_eq!(m.get_ascender(), i16::MAX);
        assert_eq!(m.get_descender(), i16::MIN);
        assert_eq!(m.get_line_gap(), i16::MIN);
        assert_eq!(m.get_advance_width_max(), u16::MAX);
        assert_eq!(m.get_min_left_side_bearing(), i16::MIN);
        assert_eq!(m.get_min_right_side_bearing(), i16::MAX);
        assert_eq!(m.get_x_min(), i16::MIN);
        assert_eq!(m.get_y_min(), i16::MIN);
        assert_eq!(m.get_x_max(), i16::MAX);
        assert_eq!(m.get_y_max(), i16::MAX);
        assert_eq!(m.get_x_max_extent(), i16::MAX);
        assert_eq!(m.get_x_avg_char_width(), i16::MIN);
        assert_eq!(m.get_y_subscript_x_size(), i16::MAX);
        assert_eq!(m.get_y_subscript_y_size(), i16::MIN);
        assert_eq!(m.get_y_subscript_x_offset(), i16::MAX);
        assert_eq!(m.get_y_subscript_y_offset(), i16::MIN);
        assert_eq!(m.get_y_superscript_x_size(), i16::MAX);
        assert_eq!(m.get_y_superscript_y_size(), i16::MIN);
        assert_eq!(m.get_y_superscript_x_offset(), i16::MAX);
        assert_eq!(m.get_y_superscript_y_offset(), i16::MIN);
        assert_eq!(m.get_y_strikeout_size(), i16::MAX);
        assert_eq!(m.get_y_strikeout_position(), i16::MIN);

        // An "inverted" font (ascender < descender) is accepted verbatim — the
        // getters do no validation.
        assert!(m.get_ascender() > m.get_descender());
    }

    #[test]
    fn font_metrics_use_typo_metrics_reads_exactly_bit_7() {
        let mut m = FontMetrics::zero();
        for bit in 0..16u16 {
            m.fs_selection = 1 << bit;
            assert_eq!(
                m.use_typo_metrics(),
                bit == 7,
                "fs_selection bit {bit} must not affect USE_TYPO_METRICS"
            );
        }
        m.fs_selection = u16::MAX;
        assert!(m.use_typo_metrics());
        m.fs_selection = u16::MAX ^ 0x0080;
        assert!(!m.use_typo_metrics(), "clearing bit 7 must clear the flag");
        m.fs_selection = 0;
        assert!(!m.use_typo_metrics());
    }
}

#[cfg(test)]
#[path = "font_test.rs"]
mod font_test;
