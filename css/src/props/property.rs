//! Defines the core `CssProperty` enum, which represents any single parsed CSS property,
//! as well as top-level functions for parsing CSS keys and values.

use alloc::{
    boxed::Box,
    collections::btree_map::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

// Import all property types from their new locations.
#[cfg(feature = "codegen")]
use crate::codegen::format::FormatAsRustCode;
// wildcard imports: this is the property aggregator module that pulls in every
// property type from its sub-modules; enumerating them all explicitly would be
// unmaintainable and defeats the purpose of the per-category modules.
#[allow(clippy::wildcard_imports)]
use crate::{
    props::{
        basic::{
            color::{ColorOrSystem, ColorU, CssColorParseError, CssColorParseErrorOwned},
            font::{
                CssStyleFontFamilyParseError, CssStyleFontFamilyParseErrorOwned,
                StyleFontFamilyVec, *,
            },
            font_variation::*,
            length::{parse_float_value, parse_percentage_value, FloatValue, PercentageValue},
            pixel::{
                parse_pixel_value, CssPixelValueParseError, CssPixelValueParseErrorOwned,
                PixelValue,
            },
            InterpolateResolver, InvalidValueErrOwned, PercentageParseError,
        },
        formatter::PrintAsCssValue,
        layout::{
            column::*, dimensions::*, display::*, flex::*, flow::*, fragmentation::*, grid::*,
            overflow::*, position::*, shape::*, spacing::*, table::*, text::*, wrapping::*,
        },
        style::{
            background::*, border::*, border_radius::*, box_shadow::*, content::*, effects::*,
            exclusion::*, filter::*, lists::*, outline::*, scrollbar::*, spatial_nav::*, text::*,
            transform::*, SelectionBackgroundColor, SelectionColor, SelectionRadius,
        },
    },
};
use crate::{
    corety::AzString,
    css::{BoxOrStatic, CssPropertyValue},
    props::basic::{error::InvalidValueErr, pixel::PixelValueWithAuto},
};
#[cfg(feature = "parser")]
use crate::props::basic::{
    color::parse_color_or_system, font::parse_style_font_family, DurationParseError,
    DurationParseErrorOwned,
};

const COMBINED_CSS_PROPERTIES_KEY_MAP: [(CombinedCssPropertyType, &str); 36] = [
    (CombinedCssPropertyType::BorderRadius, "border-radius"),
    (CombinedCssPropertyType::Overflow, "overflow"),
    (
        CombinedCssPropertyType::OverscrollBehavior,
        "overscroll-behavior",
    ),
    (CombinedCssPropertyType::Padding, "padding"),
    (CombinedCssPropertyType::Margin, "margin"),
    (CombinedCssPropertyType::Border, "border"),
    (CombinedCssPropertyType::BorderLeft, "border-left"),
    (CombinedCssPropertyType::BorderRight, "border-right"),
    (CombinedCssPropertyType::BorderTop, "border-top"),
    (CombinedCssPropertyType::BorderBottom, "border-bottom"),
    (CombinedCssPropertyType::BorderColor, "border-color"),
    (CombinedCssPropertyType::BorderStyle, "border-style"),
    (CombinedCssPropertyType::BorderWidth, "border-width"),
    (CombinedCssPropertyType::BoxShadow, "box-shadow"),
    (CombinedCssPropertyType::BackgroundColor, "background-color"),
    (CombinedCssPropertyType::BackgroundImage, "background-image"),
    (CombinedCssPropertyType::Background, "background"),
    (CombinedCssPropertyType::Flex, "flex"),
    (CombinedCssPropertyType::Grid, "grid"),
    (CombinedCssPropertyType::Gap, "gap"),
    (CombinedCssPropertyType::GridGap, "grid-gap"),
    (CombinedCssPropertyType::Font, "font"),
    (CombinedCssPropertyType::Columns, "columns"),
    (CombinedCssPropertyType::GridArea, "grid-area"),
    (CombinedCssPropertyType::ColumnRule, "column-rule"),
    (CombinedCssPropertyType::Outline, "outline"),
    (CombinedCssPropertyType::TextBox, "text-box"),
    // +spec:writing-modes:798cca - inset-block/inset-inline shorthand properties
    (CombinedCssPropertyType::InsetBlock, "inset-block"),
    (CombinedCssPropertyType::InsetInline, "inset-inline"),
    (CombinedCssPropertyType::ListStyle, "list-style"),
    (CombinedCssPropertyType::FontVariant, "font-variant"),
    (CombinedCssPropertyType::FontSynthesis, "font-synthesis"),
    (CombinedCssPropertyType::TextDecoration, "text-decoration"),
    // Alias SVG `fill` to `BackgroundColor` so presentation attributes, inline styles, and
    // stylesheet rules share one cascade (with gradients, images, and `:hover`). Placed last so
    // `Display` continues printing `"background-color"`.
    (CombinedCssPropertyType::BackgroundColor, "fill"),
    // Alias SVG `stroke` / `stroke-width` to border slots (unused by clipped SVG shapes) so they
    // cascade normally and emit stroked paths in the display list.
    (CombinedCssPropertyType::BorderColor, "stroke"),
    (CombinedCssPropertyType::BorderWidth, "stroke-width"),
];

const CSS_PROPERTY_KEY_MAP: [(CssPropertyType, &str); 233] = [
    (CssPropertyType::Display, "display"),
    (CssPropertyType::Float, "float"),
    (CssPropertyType::BoxSizing, "box-sizing"),
    (CssPropertyType::TextColor, "color"),
    (CssPropertyType::FontSize, "font-size"),
    (CssPropertyType::FontFamily, "font-family"),
    (CssPropertyType::FontWeight, "font-weight"),
    (CssPropertyType::FontStyle, "font-style"),
    (CssPropertyType::TextAlign, "text-align"),
    (CssPropertyType::TextJustify, "text-justify"),
    (CssPropertyType::VerticalAlign, "vertical-align"),
    (CssPropertyType::LetterSpacing, "letter-spacing"),
    (CssPropertyType::LineHeight, "line-height"),
    (CssPropertyType::WordSpacing, "word-spacing"),
    (CssPropertyType::TabSize, "tab-size"),
    (CssPropertyType::WhiteSpace, "white-space"),
    (CssPropertyType::Hyphens, "hyphens"),
    (CssPropertyType::WordBreak, "word-break"),
    (CssPropertyType::OverflowWrap, "overflow-wrap"),
    (CssPropertyType::OverflowWrap, "word-wrap"), /* +spec:line-breaking:45074d - word-wrap is
                                                   * legacy name alias for overflow-wrap */
    (CssPropertyType::LineBreak, "line-break"),
    (CssPropertyType::TextOverflow, "text-overflow"),
    (CssPropertyType::ObjectFit, "object-fit"),
    (CssPropertyType::ObjectPosition, "object-position"),
    (CssPropertyType::AspectRatio, "aspect-ratio"),
    (CssPropertyType::TextOrientation, "text-orientation"),
    (CssPropertyType::TextAlignLast, "text-align-last"),
    (CssPropertyType::TextTransform, "text-transform"),
    (CssPropertyType::Direction, "direction"),
    (CssPropertyType::UserSelect, "user-select"),
    (CssPropertyType::TextDecoration, "text-decoration-line"),
    (CssPropertyType::TextIndent, "text-indent"),
    (CssPropertyType::InitialLetter, "initial-letter"),
    (CssPropertyType::LineClamp, "line-clamp"),
    // Chrome clamps only through the prefixed spelling (with `display:
    // -webkit-box`); azul clamps any block container either way.
    (CssPropertyType::LineClamp, "-webkit-line-clamp"),
    (CssPropertyType::HangingPunctuation, "hanging-punctuation"),
    (CssPropertyType::TextCombineUpright, "text-combine-upright"),
    (CssPropertyType::UnicodeBidi, "unicode-bidi"),
    (CssPropertyType::TextBoxTrim, "text-box-trim"),
    (CssPropertyType::TextBoxEdge, "text-box-edge"),
    (CssPropertyType::DominantBaseline, "dominant-baseline"),
    (CssPropertyType::AlignmentBaseline, "alignment-baseline"),
    // +spec:inline-block:939f05 - baseline-source longhand (auto | first | last)
    (CssPropertyType::BaselineSource, "baseline-source"),
    // +spec:line-height:cc03df - line-fit-edge longhand (leading | text | cap | ex | ...)
    (CssPropertyType::LineFitEdge, "line-fit-edge"),
    (CssPropertyType::InitialLetterAlign, "initial-letter-align"),
    (CssPropertyType::InitialLetterWrap, "initial-letter-wrap"),
    (CssPropertyType::ScrollbarGutter, "scrollbar-gutter"),
    (CssPropertyType::OverflowClipMargin, "overflow-clip-margin"),
    // +spec:overflow:297dc3 - clip rect() auto values resolve to border box edges
    (CssPropertyType::Clip, "clip"),
    (CssPropertyType::ExclusionMargin, "-azul-exclusion-margin"),
    (
        CssPropertyType::HyphenationLanguage,
        "-azul-hyphenation-language",
    ),
    (CssPropertyType::Cursor, "cursor"),
    (CssPropertyType::Width, "width"),
    (CssPropertyType::Height, "height"),
    (CssPropertyType::MinWidth, "min-width"),
    (CssPropertyType::MinHeight, "min-height"),
    (CssPropertyType::MaxWidth, "max-width"),
    (CssPropertyType::MaxHeight, "max-height"),
    (CssPropertyType::Position, "position"),
    (CssPropertyType::Top, "top"),
    (CssPropertyType::Right, "right"),
    (CssPropertyType::Left, "left"),
    (CssPropertyType::Bottom, "bottom"),
    (CssPropertyType::ZIndex, "z-index"),
    (CssPropertyType::FlexWrap, "flex-wrap"),
    (CssPropertyType::FlexDirection, "flex-direction"),
    (CssPropertyType::FlexGrow, "flex-grow"),
    (CssPropertyType::FlexShrink, "flex-shrink"),
    (CssPropertyType::FlexBasis, "flex-basis"),
    (CssPropertyType::JustifyContent, "justify-content"),
    (CssPropertyType::AlignItems, "align-items"),
    (CssPropertyType::AlignContent, "align-content"),
    (CssPropertyType::ColumnGap, "column-gap"),
    (CssPropertyType::RowGap, "row-gap"),
    (
        CssPropertyType::GridTemplateColumns,
        "grid-template-columns",
    ),
    (CssPropertyType::GridTemplateRows, "grid-template-rows"),
    (CssPropertyType::GridAutoColumns, "grid-auto-columns"),
    (CssPropertyType::GridAutoRows, "grid-auto-rows"),
    (CssPropertyType::GridColumn, "grid-column"),
    (CssPropertyType::GridRow, "grid-row"),
    (CssPropertyType::GridTemplateAreas, "grid-template-areas"),
    (CssPropertyType::WritingMode, "writing-mode"),
    (CssPropertyType::Clear, "clear"),
    (CssPropertyType::OverflowX, "overflow-x"),
    (CssPropertyType::OverflowY, "overflow-y"),
    // +spec:overflow:17654b - overflow-block and overflow-inline logical properties
    (CssPropertyType::OverflowBlock, "overflow-block"),
    (CssPropertyType::OverflowInline, "overflow-inline"),
    (CssPropertyType::PaddingTop, "padding-top"),
    (CssPropertyType::PaddingLeft, "padding-left"),
    (CssPropertyType::PaddingRight, "padding-right"),
    (CssPropertyType::PaddingBottom, "padding-bottom"),
    (CssPropertyType::PaddingInlineStart, "padding-inline-start"),
    (CssPropertyType::PaddingInlineEnd, "padding-inline-end"),
    (CssPropertyType::MarginTop, "margin-top"),
    (CssPropertyType::MarginLeft, "margin-left"),
    (CssPropertyType::MarginRight, "margin-right"),
    (CssPropertyType::MarginBottom, "margin-bottom"),
    (CssPropertyType::BackgroundContent, "background"),
    (CssPropertyType::BackgroundPosition, "background-position"),
    (CssPropertyType::BackgroundSize, "background-size"),
    (CssPropertyType::BackgroundRepeat, "background-repeat"),
    (CssPropertyType::BackgroundClip, "background-clip"),
    (CssPropertyType::FontVariantNumeric, "font-variant-numeric"),
    (CssPropertyType::FontVariantCaps, "font-variant-caps"),
    (CssPropertyType::FontFeatureSettings, "font-feature-settings"),
    (CssPropertyType::FontStretch, "font-stretch"),
    (CssPropertyType::FontStretch, "font-width"),
    (CssPropertyType::FontVariationSettings, "font-variation-settings"),
    (CssPropertyType::FontOpticalSizing, "font-optical-sizing"),
    (CssPropertyType::FontKerning, "font-kerning"),
    (CssPropertyType::TextDecorationStyle, "text-decoration-style"),
    (CssPropertyType::TextUnderlineOffset, "text-underline-offset"),
    (CssPropertyType::TextUnderlinePosition, "text-underline-position"),
    (CssPropertyType::TextDecorationColor, "text-decoration-color"),
    (CssPropertyType::TextDecorationThickness, "text-decoration-thickness"),
    (CssPropertyType::TextWrap, "text-wrap"),
    (CssPropertyType::FontVariantPosition, "font-variant-position"),
    (CssPropertyType::TextRendering, "text-rendering"),
    (CssPropertyType::FontVariantLigatures, "font-variant-ligatures"),
    (CssPropertyType::FontVariantEastAsian, "font-variant-east-asian"),
    (CssPropertyType::FontSynthesisWeight, "font-synthesis-weight"),
    (CssPropertyType::FontSynthesisStyle, "font-synthesis-style"),
    (CssPropertyType::FontSynthesisSmallCaps, "font-synthesis-small-caps"),
    (CssPropertyType::FontSynthesisPosition, "font-synthesis-position"),
    (CssPropertyType::CounterSet, "counter-set"),
    (CssPropertyType::Quotes, "quotes"),
    (CssPropertyType::BackgroundOrigin, "background-origin"),
    (CssPropertyType::BackgroundColor, "background-color"),
    (
        CssPropertyType::BorderTopLeftRadius,
        "border-top-left-radius",
    ),
    (
        CssPropertyType::BorderTopRightRadius,
        "border-top-right-radius",
    ),
    (
        CssPropertyType::BorderBottomLeftRadius,
        "border-bottom-left-radius",
    ),
    (
        CssPropertyType::BorderBottomRightRadius,
        "border-bottom-right-radius",
    ),
    (CssPropertyType::BorderTopColor, "border-top-color"),
    (CssPropertyType::BorderRightColor, "border-right-color"),
    (CssPropertyType::BorderLeftColor, "border-left-color"),
    (CssPropertyType::BorderBottomColor, "border-bottom-color"),
    (CssPropertyType::BorderTopStyle, "border-top-style"),
    (CssPropertyType::BorderRightStyle, "border-right-style"),
    (CssPropertyType::BorderLeftStyle, "border-left-style"),
    (CssPropertyType::BorderBottomStyle, "border-bottom-style"),
    (CssPropertyType::BorderTopWidth, "border-top-width"),
    (CssPropertyType::BorderRightWidth, "border-right-width"),
    (CssPropertyType::BorderLeftWidth, "border-left-width"),
    (CssPropertyType::BorderBottomWidth, "border-bottom-width"),
    (CssPropertyType::BoxShadowTop, "-azul-box-shadow-top"),
    (CssPropertyType::BoxShadowRight, "-azul-box-shadow-right"),
    (CssPropertyType::BoxShadowLeft, "-azul-box-shadow-left"),
    (CssPropertyType::BoxShadowBottom, "-azul-box-shadow-bottom"),
    (CssPropertyType::ScrollbarTrack, "-azul-scrollbar-track"),
    (CssPropertyType::ScrollbarThumb, "-azul-scrollbar-thumb"),
    (CssPropertyType::ScrollbarButton, "-azul-scrollbar-button"),
    (CssPropertyType::ScrollbarCorner, "-azul-scrollbar-corner"),
    (CssPropertyType::ScrollbarResizer, "-azul-scrollbar-resizer"),
    (CssPropertyType::CaretColor, "caret-color"),
    (
        CssPropertyType::CaretAnimationDuration,
        "caret-animation-duration",
    ),
    (CssPropertyType::CaretWidth, "-azul-caret-width"),
    (
        CssPropertyType::SelectionBackgroundColor,
        "-azul-selection-background-color",
    ),
    (CssPropertyType::SelectionColor, "-azul-selection-color"),
    (CssPropertyType::SelectionRadius, "-azul-selection-radius"),
    (CssPropertyType::ScrollbarWidth, "scrollbar-width"),
    (
        CssPropertyType::OverscrollBehaviorX,
        "overscroll-behavior-x",
    ),
    (
        CssPropertyType::OverscrollBehaviorY,
        "overscroll-behavior-y",
    ),
    (CssPropertyType::ScrollbarColor, "scrollbar-color"),
    (
        CssPropertyType::ScrollbarVisibility,
        "-azul-scrollbar-visibility",
    ),
    (
        CssPropertyType::ScrollbarFadeDelay,
        "-azul-scrollbar-fade-delay",
    ),
    (
        CssPropertyType::ScrollbarFadeDuration,
        "-azul-scrollbar-fade-duration",
    ),
    (CssPropertyType::Opacity, "opacity"),
    (CssPropertyType::Visibility, "visibility"),
    (CssPropertyType::Transform, "transform"),
    (CssPropertyType::PerspectiveOrigin, "perspective-origin"),
    (CssPropertyType::TransformOrigin, "transform-origin"),
    (CssPropertyType::BackfaceVisibility, "backface-visibility"),
    (CssPropertyType::AppRegion, "-azul-app-region"),
    // Electron spells it `-webkit-app-region`; accept that too so existing
    // CSS ports over without a rewrite.
    (CssPropertyType::AppRegion, "-webkit-app-region"),
    // CSS Spatial Navigation Level 1. Unprefixed: these are real spec
    // properties, not azul extensions.
    (
        CssPropertyType::SpatialNavigationAction,
        "spatial-navigation-action",
    ),
    (
        CssPropertyType::SpatialNavigationContain,
        "spatial-navigation-contain",
    ),
    (
        CssPropertyType::SpatialNavigationFunction,
        "spatial-navigation-function",
    ),
    (CssPropertyType::Animation, "animation"),
    (CssPropertyType::AnimationIn, "-azul-animation-in"),
    (CssPropertyType::AnimationOut, "-azul-animation-out"),
    (CssPropertyType::MixBlendMode, "mix-blend-mode"),
    (CssPropertyType::Filter, "filter"),
    (CssPropertyType::BackdropFilter, "backdrop-filter"),
    (CssPropertyType::TextShadow, "text-shadow"),
    (CssPropertyType::GridAutoFlow, "grid-auto-flow"),
    (CssPropertyType::JustifySelf, "justify-self"),
    (CssPropertyType::JustifyItems, "justify-items"),
    (CssPropertyType::Gap, "gap"),
    (CssPropertyType::GridGap, "grid-gap"),
    (CssPropertyType::AlignSelf, "align-self"),
    (CssPropertyType::Font, "font"),
    (CssPropertyType::BreakBefore, "break-before"),
    (CssPropertyType::BreakAfter, "break-after"),
    (CssPropertyType::BreakInside, "break-inside"),
    // CSS 2.1 legacy aliases for page breaking
    (CssPropertyType::BreakBefore, "page-break-before"),
    (CssPropertyType::BreakAfter, "page-break-after"),
    (CssPropertyType::BreakInside, "page-break-inside"),
    (CssPropertyType::Orphans, "orphans"),
    (CssPropertyType::Widows, "widows"),
    (CssPropertyType::BoxDecorationBreak, "box-decoration-break"),
    (CssPropertyType::ColumnCount, "column-count"),
    (CssPropertyType::ColumnWidth, "column-width"),
    (CssPropertyType::ColumnSpan, "column-span"),
    (CssPropertyType::ColumnFill, "column-fill"),
    (CssPropertyType::ColumnRuleWidth, "column-rule-width"),
    (CssPropertyType::ColumnRuleStyle, "column-rule-style"),
    (CssPropertyType::ColumnRuleColor, "column-rule-color"),
    (CssPropertyType::OutlineWidth, "outline-width"),
    (CssPropertyType::OutlineStyle, "outline-style"),
    (CssPropertyType::OutlineColor, "outline-color"),
    (CssPropertyType::OutlineOffset, "outline-offset"),
    (CssPropertyType::FlowInto, "flow-into"),
    (CssPropertyType::FlowFrom, "flow-from"),
    (CssPropertyType::WrapThrough, "wrap-through"),
    (CssPropertyType::WrapFlow, "wrap-flow"),
    (CssPropertyType::RegionFragment, "region-fragment"),
    (CssPropertyType::ShapeOutside, "shape-outside"),
    (CssPropertyType::ShapeInside, "shape-inside"),
    (CssPropertyType::ClipPath, "clip-path"),
    (CssPropertyType::ShapeMargin, "shape-margin"),
    (
        CssPropertyType::ShapeImageThreshold,
        "shape-image-threshold",
    ),
    (CssPropertyType::Content, "content"),
    (CssPropertyType::CounterReset, "counter-reset"),
    (CssPropertyType::CounterIncrement, "counter-increment"),
    (CssPropertyType::ListStyleType, "list-style-type"),
    (CssPropertyType::ListStylePosition, "list-style-position"),
    (CssPropertyType::StringSet, "string-set"),
    (CssPropertyType::Zoom, "zoom"),
    // CSS 2.1 table properties (value parsers already exist; these key-map
    // entries make them reachable from stylesheet text via parser2).
    (CssPropertyType::TableLayout, "table-layout"),
    (CssPropertyType::BorderCollapse, "border-collapse"),
    (CssPropertyType::BorderSpacing, "border-spacing"),
    (CssPropertyType::CaptionSide, "caption-side"),
    (CssPropertyType::EmptyCells, "empty-cells"),
];

/// Type alias for `CssPropertyValue<CaretColor>`
// Type aliases for `CssPropertyValue<T>`
pub type CaretColorValue = CssPropertyValue<CaretColor>;
/// Type alias for `CssPropertyValue<CaretAnimationDuration>`
pub type CaretAnimationDurationValue = CssPropertyValue<CaretAnimationDuration>;
/// Type alias for `CssPropertyValue<StyleAnimation>`
pub type StyleAnimationValue = CssPropertyValue<crate::props::basic::animation::StyleAnimation>;
/// Type alias for `CssPropertyValue<StyleAnimationVec>`
pub type StyleAnimationVecValue =
    CssPropertyValue<crate::props::basic::animation::StyleAnimationVec>;
/// CSS property value wrapper (`CssPropertyValue<CaretWidth>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `CaretWidth` value.
pub type CaretWidthValue = CssPropertyValue<CaretWidth>;
/// Type alias for `CssPropertyValue<SelectionBackgroundColor>`
pub type SelectionBackgroundColorValue = CssPropertyValue<SelectionBackgroundColor>;
/// Type alias for `CssPropertyValue<SelectionColor>`
pub type SelectionColorValue = CssPropertyValue<SelectionColor>;
/// Type alias for `CssPropertyValue<SelectionRadius>`
pub type SelectionRadiusValue = CssPropertyValue<SelectionRadius>;
/// Type alias for `CssPropertyValue<StyleBackgroundContentVec>`
pub type StyleBackgroundContentVecValue = CssPropertyValue<StyleBackgroundContentVec>;
/// Type alias for `CssPropertyValue<StyleBackgroundPositionVec>`
pub type StyleBackgroundPositionVecValue = CssPropertyValue<StyleBackgroundPositionVec>;
/// Type alias for `CssPropertyValue<StyleBackgroundSizeVec>`
pub type StyleBackgroundSizeVecValue = CssPropertyValue<StyleBackgroundSizeVec>;
/// Type alias for `CssPropertyValue<StyleBackgroundRepeatVec>`
pub type StyleBackgroundRepeatVecValue = CssPropertyValue<StyleBackgroundRepeatVec>;
/// Type alias for `CssPropertyValue<StyleFontSize>`
pub type StyleFontSizeValue = CssPropertyValue<StyleFontSize>;
/// Type alias for `CssPropertyValue<StyleFontFamilyVec>`
pub type StyleFontFamilyVecValue = CssPropertyValue<StyleFontFamilyVec>;
/// Type alias for `CssPropertyValue<StyleFontWeight>`
pub type StyleFontWeightValue = CssPropertyValue<StyleFontWeight>;
/// Type alias for `CssPropertyValue<StyleFontStyle>`
pub type StyleFontStyleValue = CssPropertyValue<StyleFontStyle>;
/// Type alias for `CssPropertyValue<StyleTextColor>`
pub type StyleTextColorValue = CssPropertyValue<StyleTextColor>;
/// Type alias for `CssPropertyValue<StyleTextAlign>`
pub type StyleTextAlignValue = CssPropertyValue<StyleTextAlign>;
/// Type alias for `CssPropertyValue<StyleVerticalAlign>`
pub type StyleVerticalAlignValue = CssPropertyValue<StyleVerticalAlign>;
/// Type alias for `CssPropertyValue<StyleLineHeight>`
pub type StyleLineHeightValue = CssPropertyValue<StyleLineHeight>;
/// Type alias for `CssPropertyValue<StyleLetterSpacing>`
pub type StyleLetterSpacingValue = CssPropertyValue<StyleLetterSpacing>;
/// Type alias for `CssPropertyValue<StyleTextIndent>`
pub type StyleTextIndentValue = CssPropertyValue<StyleTextIndent>;
/// Type alias for `CssPropertyValue<StyleInitialLetter>`
pub type StyleInitialLetterValue = CssPropertyValue<StyleInitialLetter>;
/// Type alias for `CssPropertyValue<StyleLineClamp>`
pub type StyleLineClampValue = CssPropertyValue<StyleLineClamp>;
/// Type alias for `CssPropertyValue<StyleHangingPunctuation>`
pub type StyleHangingPunctuationValue = CssPropertyValue<StyleHangingPunctuation>;
/// Type alias for `CssPropertyValue<StyleTextCombineUpright>`
pub type StyleTextCombineUprightValue = CssPropertyValue<StyleTextCombineUpright>;
/// CSS property value wrapper (`CssPropertyValue<StyleUnicodeBidi>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleUnicodeBidi` value.
pub type StyleUnicodeBidiValue = CssPropertyValue<StyleUnicodeBidi>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextBoxTrim>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextBoxTrim` value.
pub type StyleTextBoxTrimValue = CssPropertyValue<StyleTextBoxTrim>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextBoxEdge>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextBoxEdge` value.
pub type StyleTextBoxEdgeValue = CssPropertyValue<StyleTextBoxEdge>;
/// CSS property value wrapper (`CssPropertyValue<StyleDominantBaseline>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleDominantBaseline` value.
pub type StyleDominantBaselineValue = CssPropertyValue<StyleDominantBaseline>;
/// CSS property value wrapper (`CssPropertyValue<StyleAlignmentBaseline>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleAlignmentBaseline` value.
pub type StyleAlignmentBaselineValue = CssPropertyValue<StyleAlignmentBaseline>;
/// CSS property value wrapper (`CssPropertyValue<StyleBaselineSource>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleBaselineSource` value.
pub type StyleBaselineSourceValue = CssPropertyValue<StyleBaselineSource>;
/// CSS property value wrapper (`CssPropertyValue<StyleLineFitEdge>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleLineFitEdge` value.
pub type StyleLineFitEdgeValue = CssPropertyValue<StyleLineFitEdge>;
/// CSS property value wrapper (`CssPropertyValue<StyleInitialLetterAlign>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleInitialLetterAlign` value.
pub type StyleInitialLetterAlignValue = CssPropertyValue<StyleInitialLetterAlign>;
/// CSS property value wrapper (`CssPropertyValue<StyleInitialLetterWrap>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleInitialLetterWrap` value.
pub type StyleInitialLetterWrapValue = CssPropertyValue<StyleInitialLetterWrap>;
/// CSS property value wrapper (`CssPropertyValue<StyleScrollbarGutter>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleScrollbarGutter` value.
pub type StyleScrollbarGutterValue = CssPropertyValue<StyleScrollbarGutter>;
/// CSS property value wrapper (`CssPropertyValue<StyleOverflowClipMargin>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleOverflowClipMargin` value.
pub type StyleOverflowClipMarginValue = CssPropertyValue<StyleOverflowClipMargin>;
/// CSS property value wrapper (`CssPropertyValue<StyleClipRect>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleClipRect` value.
pub type StyleClipRectValue = CssPropertyValue<StyleClipRect>;
/// Type alias for `CssPropertyValue<StyleExclusionMargin>`
pub type StyleExclusionMarginValue = CssPropertyValue<StyleExclusionMargin>;
/// Type alias for `CssPropertyValue<StyleHyphenationLanguage>`
pub type StyleHyphenationLanguageValue = CssPropertyValue<StyleHyphenationLanguage>;
/// Type alias for `CssPropertyValue<StyleWordSpacing>`
pub type StyleWordSpacingValue = CssPropertyValue<StyleWordSpacing>;
/// CSS property value wrapper (`CssPropertyValue<StyleTabSize>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTabSize` value.
pub type StyleTabSizeValue = CssPropertyValue<StyleTabSize>;
/// Type alias for `CssPropertyValue<StyleCursor>`
pub type StyleCursorValue = CssPropertyValue<StyleCursor>;
/// Type alias for `CssPropertyValue<StyleBoxShadow>`
pub type StyleBoxShadowValue = CssPropertyValue<crate::css::BoxOrStaticStyleBoxShadow>;
/// Type alias for `CssPropertyValue<StyleBorderTopColor>`
pub type StyleBorderTopColorValue = CssPropertyValue<StyleBorderTopColor>;
/// Type alias for `CssPropertyValue<StyleBorderLeftColor>`
pub type StyleBorderLeftColorValue = CssPropertyValue<StyleBorderLeftColor>;
/// Type alias for `CssPropertyValue<StyleBorderRightColor>`
pub type StyleBorderRightColorValue = CssPropertyValue<StyleBorderRightColor>;
/// Type alias for `CssPropertyValue<StyleBorderBottomColor>`
pub type StyleBorderBottomColorValue = CssPropertyValue<StyleBorderBottomColor>;
/// Type alias for `CssPropertyValue<StyleBorderTopStyle>`
pub type StyleBorderTopStyleValue = CssPropertyValue<StyleBorderTopStyle>;
/// Type alias for `CssPropertyValue<StyleBorderLeftStyle>`
pub type StyleBorderLeftStyleValue = CssPropertyValue<StyleBorderLeftStyle>;
/// Type alias for `CssPropertyValue<StyleBorderRightStyle>`
pub type StyleBorderRightStyleValue = CssPropertyValue<StyleBorderRightStyle>;
/// Type alias for `CssPropertyValue<StyleBorderBottomStyle>`
pub type StyleBorderBottomStyleValue = CssPropertyValue<StyleBorderBottomStyle>;
/// Type alias for `CssPropertyValue<StyleBorderTopLeftRadius>`
pub type StyleBorderTopLeftRadiusValue = CssPropertyValue<StyleBorderTopLeftRadius>;
/// Type alias for `CssPropertyValue<StyleBorderTopRightRadius>`
pub type StyleBorderTopRightRadiusValue = CssPropertyValue<StyleBorderTopRightRadius>;
/// Type alias for `CssPropertyValue<StyleBorderBottomLeftRadius>`
pub type StyleBorderBottomLeftRadiusValue = CssPropertyValue<StyleBorderBottomLeftRadius>;
/// Type alias for `CssPropertyValue<StyleBorderBottomRightRadius>`
pub type StyleBorderBottomRightRadiusValue = CssPropertyValue<StyleBorderBottomRightRadius>;
/// Type alias for `CssPropertyValue<StyleOpacity>`
pub type StyleOpacityValue = CssPropertyValue<StyleOpacity>;
/// Type alias for `CssPropertyValue<StyleVisibility>`
pub type StyleVisibilityValue = CssPropertyValue<StyleVisibility>;
/// Type alias for `CssPropertyValue<StyleTransformVec>`
pub type StyleTransformVecValue = CssPropertyValue<StyleTransformVec>;
/// Type alias for `CssPropertyValue<StyleTransformOrigin>`
pub type StyleTransformOriginValue = CssPropertyValue<StyleTransformOrigin>;
/// Type alias for `CssPropertyValue<StylePerspectiveOrigin>`
pub type StylePerspectiveOriginValue = CssPropertyValue<StylePerspectiveOrigin>;
/// Type alias for `CssPropertyValue<StyleBackfaceVisibility>`
pub type StyleBackfaceVisibilityValue = CssPropertyValue<StyleBackfaceVisibility>;
/// CSS property value wrapper (`CssPropertyValue<StyleAppRegion>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleAppRegion` value.
pub type StyleAppRegionValue = CssPropertyValue<StyleAppRegion>;
/// CSS property value wrapper (`CssPropertyValue<StyleSpatialNavigationAction>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleSpatialNavigationAction` value.
pub type StyleSpatialNavigationActionValue = CssPropertyValue<StyleSpatialNavigationAction>;
/// CSS property value wrapper (`CssPropertyValue<StyleSpatialNavigationContain>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleSpatialNavigationContain` value.
pub type StyleSpatialNavigationContainValue = CssPropertyValue<StyleSpatialNavigationContain>;
/// CSS property value wrapper (`CssPropertyValue<StyleSpatialNavigationFunction>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleSpatialNavigationFunction` value.
pub type StyleSpatialNavigationFunctionValue = CssPropertyValue<StyleSpatialNavigationFunction>;
/// Type alias for `CssPropertyValue<StyleMixBlendMode>`
pub type StyleMixBlendModeValue = CssPropertyValue<StyleMixBlendMode>;
/// Type alias for `CssPropertyValue<StyleFilterVec>`
pub type StyleFilterVecValue = CssPropertyValue<StyleFilterVec>;
/// CSS property value wrapper (`CssPropertyValue<StyleBackgroundContent>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleBackgroundContent` value.
pub type StyleBackgroundContentValue = CssPropertyValue<StyleBackgroundContent>;
/// Type alias for `CssPropertyValue<LayoutScrollbarWidth>`
pub type LayoutScrollbarWidthValue = CssPropertyValue<LayoutScrollbarWidth>;
/// CSS property value wrapper (`CssPropertyValue<OverscrollBehavior>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `OverscrollBehavior` value.
pub type OverscrollBehaviorValue = CssPropertyValue<OverscrollBehavior>;
/// Type alias for `CssPropertyValue<StyleScrollbarColor>`
pub type StyleScrollbarColorValue = CssPropertyValue<StyleScrollbarColor>;
/// CSS property value wrapper (`CssPropertyValue<ScrollbarVisibilityMode>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `ScrollbarVisibilityMode` value.
pub type ScrollbarVisibilityModeValue = CssPropertyValue<ScrollbarVisibilityMode>;
/// CSS property value wrapper (`CssPropertyValue<ScrollbarFadeDelay>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `ScrollbarFadeDelay` value.
pub type ScrollbarFadeDelayValue = CssPropertyValue<ScrollbarFadeDelay>;
/// CSS property value wrapper (`CssPropertyValue<ScrollbarFadeDuration>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `ScrollbarFadeDuration` value.
pub type ScrollbarFadeDurationValue = CssPropertyValue<ScrollbarFadeDuration>;
/// Type alias for `CssPropertyValue<LayoutDisplay>`
pub type LayoutDisplayValue = CssPropertyValue<LayoutDisplay>;
/// Type alias for `CssPropertyValue<StyleHyphens>`
pub type StyleHyphensValue = CssPropertyValue<StyleHyphens>;
/// CSS property value wrapper (`CssPropertyValue<StyleWordBreak>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleWordBreak` value.
pub type StyleWordBreakValue = CssPropertyValue<StyleWordBreak>;
/// CSS property value wrapper (`CssPropertyValue<StyleOverflowWrap>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleOverflowWrap` value.
pub type StyleOverflowWrapValue = CssPropertyValue<StyleOverflowWrap>;
/// CSS property value wrapper (`CssPropertyValue<StyleLineBreak>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleLineBreak` value.
pub type StyleLineBreakValue = CssPropertyValue<StyleLineBreak>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextOverflow>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextOverflow` value.
pub type StyleTextOverflowValue = CssPropertyValue<StyleTextOverflow>;
/// CSS property value wrapper (`CssPropertyValue<StyleObjectFit>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleObjectFit` value.
pub type StyleObjectFitValue = CssPropertyValue<StyleObjectFit>;
/// CSS property value wrapper (`CssPropertyValue<StyleObjectPosition>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleObjectPosition` value.
pub type StyleObjectPositionValue = CssPropertyValue<StyleObjectPosition>;
/// CSS property value wrapper (`CssPropertyValue<StyleAspectRatio>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleAspectRatio` value.
pub type StyleAspectRatioValue = CssPropertyValue<StyleAspectRatio>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextOrientation>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextOrientation` value.
pub type StyleTextOrientationValue = CssPropertyValue<StyleTextOrientation>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextAlignLast>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextAlignLast` value.
pub type StyleTextAlignLastValue = CssPropertyValue<StyleTextAlignLast>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextTransform>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextTransform` value.
pub type StyleTextTransformValue = CssPropertyValue<StyleTextTransform>;
/// Type alias for `CssPropertyValue<StyleDirection>`
pub type StyleDirectionValue = CssPropertyValue<StyleDirection>;
/// Type alias for `CssPropertyValue<StyleUserSelect>`
pub type StyleUserSelectValue = CssPropertyValue<StyleUserSelect>;
/// Type alias for `CssPropertyValue<StyleTextDecoration>`
pub type StyleTextDecorationValue = CssPropertyValue<StyleTextDecoration>;
/// Type alias for `CssPropertyValue<StyleWhiteSpace>`
pub type StyleWhiteSpaceValue = CssPropertyValue<StyleWhiteSpace>;
/// Type alias for `CssPropertyValue<LayoutFloat>`
pub type LayoutFloatValue = CssPropertyValue<LayoutFloat>;
/// Type alias for `CssPropertyValue<LayoutBoxSizing>`
pub type LayoutBoxSizingValue = CssPropertyValue<LayoutBoxSizing>;
/// Type alias for `CssPropertyValue<LayoutWidth>`
pub type LayoutWidthValue = CssPropertyValue<LayoutWidth>;
/// Type alias for `CssPropertyValue<LayoutHeight>`
pub type LayoutHeightValue = CssPropertyValue<LayoutHeight>;
/// Type alias for `CssPropertyValue<LayoutMinWidth>`
pub type LayoutMinWidthValue = CssPropertyValue<LayoutMinWidth>;
/// Type alias for `CssPropertyValue<LayoutMinHeight>`
pub type LayoutMinHeightValue = CssPropertyValue<LayoutMinHeight>;
/// Type alias for `CssPropertyValue<LayoutMaxWidth>`
pub type LayoutMaxWidthValue = CssPropertyValue<LayoutMaxWidth>;
/// Type alias for `CssPropertyValue<LayoutMaxHeight>`
pub type LayoutMaxHeightValue = CssPropertyValue<LayoutMaxHeight>;
/// Type alias for `CssPropertyValue<LayoutPosition>`
pub type LayoutPositionValue = CssPropertyValue<LayoutPosition>;
/// Type alias for `CssPropertyValue<LayoutTop>`
pub type LayoutTopValue = CssPropertyValue<LayoutTop>;
/// CSS property value wrapper (`CssPropertyValue<LayoutInsetBottom>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `LayoutInsetBottom` value.
pub type LayoutInsetBottomValue = CssPropertyValue<LayoutInsetBottom>;
/// Type alias for `CssPropertyValue<LayoutRight>`
pub type LayoutRightValue = CssPropertyValue<LayoutRight>;
/// Type alias for `CssPropertyValue<LayoutLeft>`
pub type LayoutLeftValue = CssPropertyValue<LayoutLeft>;
/// Type alias for `CssPropertyValue<LayoutZIndex>`
pub type LayoutZIndexValue = CssPropertyValue<LayoutZIndex>;
/// Type alias for `CssPropertyValue<LayoutPaddingTop>`
pub type LayoutPaddingTopValue = CssPropertyValue<LayoutPaddingTop>;
/// Type alias for `CssPropertyValue<LayoutPaddingBottom>`
pub type LayoutPaddingBottomValue = CssPropertyValue<LayoutPaddingBottom>;
/// Type alias for `CssPropertyValue<LayoutPaddingLeft>`
pub type LayoutPaddingLeftValue = CssPropertyValue<LayoutPaddingLeft>;
/// Type alias for `CssPropertyValue<LayoutPaddingRight>`
pub type LayoutPaddingRightValue = CssPropertyValue<LayoutPaddingRight>;
/// Type alias for `CssPropertyValue<LayoutPaddingInlineStart>`
pub type LayoutPaddingInlineStartValue = CssPropertyValue<LayoutPaddingInlineStart>;
/// Type alias for `CssPropertyValue<LayoutPaddingInlineEnd>`
pub type LayoutPaddingInlineEndValue = CssPropertyValue<LayoutPaddingInlineEnd>;
/// Type alias for `CssPropertyValue<LayoutMarginTop>`
pub type LayoutMarginTopValue = CssPropertyValue<LayoutMarginTop>;
/// Type alias for `CssPropertyValue<LayoutMarginBottom>`
pub type LayoutMarginBottomValue = CssPropertyValue<LayoutMarginBottom>;
/// Type alias for `CssPropertyValue<LayoutTextJustify>`
pub type LayoutTextJustifyValue = CssPropertyValue<LayoutTextJustify>;
/// Type alias for `CssPropertyValue<LayoutMarginLeft>`
pub type LayoutMarginLeftValue = CssPropertyValue<LayoutMarginLeft>;
/// Type alias for `CssPropertyValue<LayoutMarginRight>`
pub type LayoutMarginRightValue = CssPropertyValue<LayoutMarginRight>;
/// Type alias for `CssPropertyValue<LayoutBorderTopWidth>`
pub type LayoutBorderTopWidthValue = CssPropertyValue<LayoutBorderTopWidth>;
/// Type alias for `CssPropertyValue<LayoutBorderLeftWidth>`
pub type LayoutBorderLeftWidthValue = CssPropertyValue<LayoutBorderLeftWidth>;
/// Type alias for `CssPropertyValue<LayoutBorderRightWidth>`
pub type LayoutBorderRightWidthValue = CssPropertyValue<LayoutBorderRightWidth>;
/// Type alias for `CssPropertyValue<LayoutBorderBottomWidth>`
pub type LayoutBorderBottomWidthValue = CssPropertyValue<LayoutBorderBottomWidth>;
/// Type alias for `CssPropertyValue<LayoutOverflow>`
pub type LayoutOverflowValue = CssPropertyValue<LayoutOverflow>;
/// Type alias for `CssPropertyValue<LayoutFlexDirection>`
pub type LayoutFlexDirectionValue = CssPropertyValue<LayoutFlexDirection>;
/// Type alias for `CssPropertyValue<LayoutFlexWrap>`
pub type LayoutFlexWrapValue = CssPropertyValue<LayoutFlexWrap>;
/// Type alias for `CssPropertyValue<LayoutFlexGrow>`
pub type LayoutFlexGrowValue = CssPropertyValue<LayoutFlexGrow>;
/// Type alias for `CssPropertyValue<LayoutFlexShrink>`
pub type LayoutFlexShrinkValue = CssPropertyValue<LayoutFlexShrink>;
/// Type alias for `CssPropertyValue<LayoutFlexBasis>`
pub type LayoutFlexBasisValue = CssPropertyValue<LayoutFlexBasis>;
/// Type alias for `CssPropertyValue<LayoutJustifyContent>`
pub type LayoutJustifyContentValue = CssPropertyValue<LayoutJustifyContent>;
/// Type alias for `CssPropertyValue<LayoutAlignItems>`
pub type LayoutAlignItemsValue = CssPropertyValue<LayoutAlignItems>;
/// Type alias for `CssPropertyValue<LayoutAlignContent>`
pub type LayoutAlignContentValue = CssPropertyValue<LayoutAlignContent>;
/// Type alias for `CssPropertyValue<LayoutColumnGap>`
pub type LayoutColumnGapValue = CssPropertyValue<LayoutColumnGap>;
/// Type alias for `CssPropertyValue<LayoutRowGap>`
pub type LayoutRowGapValue = CssPropertyValue<LayoutRowGap>;
/// Type alias for `CssPropertyValue<GridTemplate>`
pub type LayoutGridTemplateColumnsValue = CssPropertyValue<GridTemplate>;
/// Type alias for `CssPropertyValue<GridTemplate>`
pub type LayoutGridTemplateRowsValue = CssPropertyValue<GridTemplate>;
/// Type alias for `CssPropertyValue<GridAutoTracks>`
pub type LayoutGridAutoColumnsValue = CssPropertyValue<GridAutoTracks>;
/// Type alias for `CssPropertyValue<GridAutoTracks>`
pub type LayoutGridAutoRowsValue = CssPropertyValue<GridAutoTracks>;
/// Type alias for `CssPropertyValue<GridPlacement>`
pub type LayoutGridColumnValue = CssPropertyValue<GridPlacement>;
/// Type alias for `CssPropertyValue<GridPlacement>`
pub type LayoutGridRowValue = CssPropertyValue<GridPlacement>;
/// CSS property value wrapper (`CssPropertyValue<LayoutGridTemplateAreas>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `LayoutGridTemplateAreas` value.
pub type LayoutGridTemplateAreasValue = CssPropertyValue<GridTemplateAreas>;
/// Type alias for `CssPropertyValue<LayoutWritingMode>`
pub type LayoutWritingModeValue = CssPropertyValue<LayoutWritingMode>;
/// Type alias for `CssPropertyValue<LayoutClear>`
pub type LayoutClearValue = CssPropertyValue<LayoutClear>;
/// Type alias for `CssPropertyValue<LayoutGridAutoFlow>`
pub type LayoutGridAutoFlowValue = CssPropertyValue<LayoutGridAutoFlow>;
/// Type alias for `CssPropertyValue<LayoutJustifySelf>`
pub type LayoutJustifySelfValue = CssPropertyValue<LayoutJustifySelf>;
/// Type alias for `CssPropertyValue<LayoutJustifyItems>`
pub type LayoutJustifyItemsValue = CssPropertyValue<LayoutJustifyItems>;
/// Type alias for `CssPropertyValue<LayoutGap>`
pub type LayoutGapValue = CssPropertyValue<LayoutGap>;
/// Type alias for `CssPropertyValue<LayoutAlignSelf>`
pub type LayoutAlignSelfValue = CssPropertyValue<LayoutAlignSelf>;
/// Type alias for `CssPropertyValue<StyleFontFamilyVec>`
pub type StyleFontValue = CssPropertyValue<StyleFontFamilyVec>;
/// Type alias for `CssPropertyValue<PageBreak>`
pub type PageBreakValue = CssPropertyValue<PageBreak>;
/// Type alias for `CssPropertyValue<BreakInside>`
pub type BreakInsideValue = CssPropertyValue<BreakInside>;
/// Type alias for `CssPropertyValue<Widows>`
pub type WidowsValue = CssPropertyValue<Widows>;
/// Type alias for `CssPropertyValue<Orphans>`
pub type OrphansValue = CssPropertyValue<Orphans>;
/// Type alias for `CssPropertyValue<BoxDecorationBreak>`
pub type BoxDecorationBreakValue = CssPropertyValue<BoxDecorationBreak>;
/// Type alias for `CssPropertyValue<ColumnCount>`
pub type ColumnCountValue = CssPropertyValue<ColumnCount>;
/// Type alias for `CssPropertyValue<ColumnWidth>`
pub type ColumnWidthValue = CssPropertyValue<ColumnWidth>;
/// Type alias for `CssPropertyValue<ColumnSpan>`
pub type ColumnSpanValue = CssPropertyValue<ColumnSpan>;
/// Type alias for `CssPropertyValue<ColumnFill>`
pub type ColumnFillValue = CssPropertyValue<ColumnFill>;
/// Type alias for `CssPropertyValue<ColumnRuleWidth>`
pub type ColumnRuleWidthValue = CssPropertyValue<ColumnRuleWidth>;
/// Type alias for `CssPropertyValue<ColumnRuleStyle>`
pub type ColumnRuleStyleValue = CssPropertyValue<ColumnRuleStyle>;
/// Type alias for `CssPropertyValue<ColumnRuleColor>`
pub type ColumnRuleColorValue = CssPropertyValue<ColumnRuleColor>;
/// Type alias for `CssPropertyValue<OutlineWidth>`
pub type OutlineWidthValue = CssPropertyValue<OutlineWidth>;
/// Type alias for `CssPropertyValue<OutlineStyle>`
pub type OutlineStyleValue = CssPropertyValue<OutlineStyle>;
/// Type alias for `CssPropertyValue<OutlineColor>`
pub type OutlineColorValue = CssPropertyValue<OutlineColor>;
/// Type alias for `CssPropertyValue<OutlineOffset>`
pub type OutlineOffsetValue = CssPropertyValue<OutlineOffset>;
/// Type alias for `CssPropertyValue<FlowInto>`
pub type FlowIntoValue = CssPropertyValue<FlowInto>;
/// Type alias for `CssPropertyValue<FlowFrom>`
pub type FlowFromValue = CssPropertyValue<FlowFrom>;
/// CSS property value wrapper (`CssPropertyValue<WrapThrough>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `WrapThrough` value.
pub type WrapThroughValue = CssPropertyValue<WrapThrough>;
/// CSS property value wrapper (`CssPropertyValue<WrapFlow>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `WrapFlow` value.
pub type WrapFlowValue = CssPropertyValue<WrapFlow>;
/// CSS property value wrapper (`CssPropertyValue<RegionFragment>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `RegionFragment` value.
pub type RegionFragmentValue = CssPropertyValue<RegionFragment>;
/// Type alias for `CssPropertyValue<ShapeOutside>`
pub type ShapeOutsideValue = CssPropertyValue<ShapeOutside>;
/// Type alias for `CssPropertyValue<ShapeInside>`
pub type ShapeInsideValue = CssPropertyValue<ShapeInside>;
/// Type alias for `CssPropertyValue<ClipPath>`
pub type ClipPathValue = CssPropertyValue<ClipPath>;
/// Type alias for `CssPropertyValue<ShapeMargin>`
pub type ShapeMarginValue = CssPropertyValue<ShapeMargin>;
/// Type alias for `CssPropertyValue<ShapeImageThreshold>`
pub type ShapeImageThresholdValue = CssPropertyValue<ShapeImageThreshold>;
/// Type alias for `CssPropertyValue<LayoutTableLayout>`
pub type LayoutTableLayoutValue = CssPropertyValue<LayoutTableLayout>;
/// Type alias for `CssPropertyValue<StyleBorderCollapse>`
pub type StyleBorderCollapseValue = CssPropertyValue<StyleBorderCollapse>;
/// Type alias for `CssPropertyValue<LayoutBorderSpacing>`
pub type LayoutBorderSpacingValue = CssPropertyValue<LayoutBorderSpacing>;
/// Type alias for `CssPropertyValue<StyleCaptionSide>`
pub type StyleCaptionSideValue = CssPropertyValue<StyleCaptionSide>;
/// Type alias for `CssPropertyValue<StyleEmptyCells>`
pub type StyleEmptyCellsValue = CssPropertyValue<StyleEmptyCells>;
/// Type alias for `CssPropertyValue<Content>`
pub type ContentValue = CssPropertyValue<Content>;
/// Type alias for `CssPropertyValue<CounterReset>`
pub type CounterResetValue = CssPropertyValue<CounterReset>;
/// Type alias for `CssPropertyValue<CounterIncrement>`
pub type CounterIncrementValue = CssPropertyValue<CounterIncrement>;
/// Type alias for `CssPropertyValue<StyleListStyleType>`
pub type StyleListStyleTypeValue = CssPropertyValue<StyleListStyleType>;
/// Type alias for `CssPropertyValue<StyleListStylePosition>`
pub type StyleListStylePositionValue = CssPropertyValue<StyleListStylePosition>;
/// Type alias for `CssPropertyValue<StringSet>`
pub type StringSetValue = CssPropertyValue<StringSet>;
/// CSS property value wrapper (`CssPropertyValue<StyleZoom>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleZoom` value.
pub type StyleZoomValue = CssPropertyValue<StyleZoom>;
/// CSS property value wrapper (`CssPropertyValue<StyleBackgroundClipVec>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleBackgroundClipVec` value.
pub type StyleBackgroundClipVecValue = CssPropertyValue<StyleBackgroundClipVec>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontVariantNumeric>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontVariantNumeric` value.
pub type StyleFontVariantNumericValue = CssPropertyValue<StyleFontVariantNumeric>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontVariantCaps>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontVariantCaps` value.
pub type StyleFontVariantCapsValue = CssPropertyValue<StyleFontVariantCaps>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontFeatureSettings>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontFeatureSettings` value.
pub type StyleFontFeatureSettingsValue = CssPropertyValue<StyleFontFeatureSettings>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontStretch>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontStretch` value.
pub type StyleFontStretchValue = CssPropertyValue<StyleFontStretch>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontVariationSettings>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontVariationSettings` value.
pub type StyleFontVariationSettingsValue = CssPropertyValue<StyleFontVariationSettings>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontOpticalSizing>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontOpticalSizing` value.
pub type StyleFontOpticalSizingValue = CssPropertyValue<StyleFontOpticalSizing>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontKerning>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontKerning` value.
pub type StyleFontKerningValue = CssPropertyValue<StyleFontKerning>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextDecorationStyle>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextDecorationStyle` value.
pub type StyleTextDecorationStyleValue = CssPropertyValue<StyleTextDecorationStyle>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextUnderlineOffset>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextUnderlineOffset` value.
pub type StyleTextUnderlineOffsetValue = CssPropertyValue<StyleTextUnderlineOffset>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextUnderlinePosition>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextUnderlinePosition` value.
pub type StyleTextUnderlinePositionValue = CssPropertyValue<StyleTextUnderlinePosition>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextDecorationColor>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextDecorationColor` value.
pub type StyleTextDecorationColorValue = CssPropertyValue<StyleTextDecorationColor>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextDecorationThickness>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextDecorationThickness` value.
pub type StyleTextDecorationThicknessValue = CssPropertyValue<StyleTextDecorationThickness>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextWrap>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextWrap` value.
pub type StyleTextWrapValue = CssPropertyValue<StyleTextWrap>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontVariantPosition>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontVariantPosition` value.
pub type StyleFontVariantPositionValue = CssPropertyValue<StyleFontVariantPosition>;
/// CSS property value wrapper (`CssPropertyValue<StyleTextRendering>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleTextRendering` value.
pub type StyleTextRenderingValue = CssPropertyValue<StyleTextRendering>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontVariantLigatures>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontVariantLigatures` value.
pub type StyleFontVariantLigaturesValue = CssPropertyValue<StyleFontVariantLigatures>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontVariantEastAsian>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontVariantEastAsian` value.
pub type StyleFontVariantEastAsianValue = CssPropertyValue<StyleFontVariantEastAsian>;
/// CSS property value wrapper (`CssPropertyValue<StyleFontSynthesis>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleFontSynthesis` value.
pub type StyleFontSynthesisValue = CssPropertyValue<StyleFontSynthesis>;
/// CSS property value wrapper (`CssPropertyValue<CounterSet>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `CounterSet` value.
pub type CounterSetValue = CssPropertyValue<CounterSet>;
/// CSS property value wrapper (`CssPropertyValue<StyleQuotes>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleQuotes` value.
pub type StyleQuotesValue = CssPropertyValue<StyleQuotes>;
/// CSS property value wrapper (`CssPropertyValue<StyleBackgroundOriginVec>`) supporting `auto`, `none`, `initial`, `inherit`, or an exact `StyleBackgroundOriginVec` value.
pub type StyleBackgroundOriginVecValue = CssPropertyValue<StyleBackgroundOriginVec>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CssKeyMap {
    // Contains all keys that have no shorthand
    pub non_shorthands: BTreeMap<&'static str, CssPropertyType>,
    // Contains all keys that act as a shorthand for other types
    pub shorthands: BTreeMap<&'static str, CombinedCssPropertyType>,
}

impl CssKeyMap {
    #[must_use]
    pub fn get() -> Self {
        get_css_key_map()
    }
}

#[cfg(test)]
std::thread_local! {
    /// How many times this thread built the property-name maps: the work counter the parser's
    /// tests read, so a parse that builds them again shows up as a count, not as a time.
    pub(crate) static KEY_MAP_BUILDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Returns the process-wide static [`CssKeyMap`], initialized on first use.
#[cfg(feature = "std")]
#[must_use]
pub fn css_key_map() -> &'static CssKeyMap {
    // A pure function of the property table compiled in, built once: it never grows and has no
    // owner to give it to (a parse of a bare string has no context).
    static MAP: std::sync::OnceLock<CssKeyMap> = std::sync::OnceLock::new();
    MAP.get_or_init(build_css_key_map)
}

/// Returns an owned [`CssKeyMap`] (cloned from [`css_key_map`] when `std` is enabled, or
/// freshly constructed under `no_std`).
#[must_use]
pub fn get_css_key_map() -> CssKeyMap {
    #[cfg(feature = "std")]
    {
        css_key_map().clone()
    }
    #[cfg(not(feature = "std"))]
    {
        build_css_key_map()
    }
}

fn build_css_key_map() -> CssKeyMap {
    #[cfg(test)]
    KEY_MAP_BUILDS.with(|n| n.set(n.get() + 1));
    CssKeyMap {
        non_shorthands: CSS_PROPERTY_KEY_MAP.iter().map(|(v, k)| (*k, *v)).collect(),
        shorthands: COMBINED_CSS_PROPERTIES_KEY_MAP
            .iter()
            .map(|(v, k)| (*k, *v))
            .collect(),
    }
}

/// CSS shorthand property key expanding into multiple individual `CssPropertyType` declarations.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum CombinedCssPropertyType {
    /// CSS `border-radius` shorthand property expanding into component declarations.
    BorderRadius,
    /// CSS `overflow` shorthand property expanding into component declarations.
    Overflow,
    /// CSS `overscroll-behavior` shorthand property expanding into component declarations.
    OverscrollBehavior,
    /// CSS `margin` shorthand property expanding into component declarations.
    Margin,
    /// CSS `border` shorthand property expanding into component declarations.
    Border,
    /// CSS `border-left` shorthand property expanding into component declarations.
    BorderLeft,
    /// CSS `border-right` shorthand property expanding into component declarations.
    BorderRight,
    /// CSS `border-top` shorthand property expanding into component declarations.
    BorderTop,
    /// CSS `border-bottom` shorthand property expanding into component declarations.
    BorderBottom,
    /// CSS `border-color` shorthand property expanding into component declarations.
    BorderColor,
    /// CSS `border-style` shorthand property expanding into component declarations.
    BorderStyle,
    /// CSS `border-width` shorthand property expanding into component declarations.
    BorderWidth,
    /// CSS `padding` shorthand property expanding into component declarations.
    Padding,
    /// CSS `box-shadow` shorthand property expanding into component declarations.
    BoxShadow,
    /// CSS `background-color` shorthand property expanding into component declarations.
    BackgroundColor, // CssPropertyType::BackgroundColor
    /// CSS `background-image` shorthand property expanding into component declarations.
    BackgroundImage, // CssPropertyType::BackgroundContent
    /// CSS `background` shorthand property expanding into component declarations.
    Background,
    /// CSS `flex` shorthand property expanding into component declarations.
    Flex,
    /// CSS `grid` shorthand property expanding into component declarations.
    Grid,
    /// CSS `gap` shorthand property expanding into component declarations.
    Gap,
    /// CSS `grid-gap` shorthand property expanding into component declarations.
    GridGap,
    /// CSS `font` shorthand property expanding into component declarations.
    Font,
    /// CSS `columns` shorthand property expanding into component declarations.
    Columns,
    /// CSS `column-rule` shorthand property expanding into component declarations.
    ColumnRule,
    /// CSS `grid-area` shorthand property expanding into component declarations.
    GridArea,
    /// CSS `text-box` shorthand property expanding into component declarations.
    TextBox,
    /// `inset-block` shorthand: sets `inset-block-start` + `inset-block-end`
    /// (maps to `top` + `bottom` in horizontal-tb writing mode)
    InsetBlock,
    /// `inset-inline` shorthand: sets `inset-inline-start` + `inset-inline-end`
    /// (maps to `left` + `right` in horizontal-tb writing mode)
    InsetInline,
    /// `list-style` shorthand: sets `list-style-type` + `list-style-position`
    /// (`list-style-image` is not supported and ignored)
    ListStyle,
    /// `font-variant` shorthand setting `font-variant-numeric`, `font-variant-caps`, `font-variant-ligatures`, `font-variant-east-asian`, and `font-variant-position` (unsupported sub-properties such as alternates and emoji have no effect).
    FontVariant,
    /// `font-synthesis` shorthand: sets `font-synthesis-weight`, `-style`,
    /// `-small-caps` and `-position`
    FontSynthesis,
    /// `text-decoration` shorthand setting `text-decoration-line` (`CssPropertyType::TextDecoration`), `-style`, `-color`, and `-thickness`, resetting omitted longhands to their initial values.
    TextDecoration,
    /// CSS `outline` shorthand: sets `outline-width`, `outline-style` and `outline-color` (not
    /// `outline-offset`). The colour is the initial `currentcolor` when none is given.
    Outline,
}

impl fmt::Display for CombinedCssPropertyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The map stores `(CombinedCssPropertyType, &str)`; extract slot 1 (the name) so `write!`
        // does not recurse on `Display for CombinedCssPropertyType`.
        let key = COMBINED_CSS_PROPERTIES_KEY_MAP
            .iter()
            .find(|(v, _)| *v == *self)
            .map(|(_, k)| k)
            .unwrap();
        write!(f, "{key}")
    }
}

impl CombinedCssPropertyType {
    /// Parses a CSS key, such as `width` from a string:
    ///
    /// # Example
    ///
    /// ```rust
    /// # use azul_css::props::property::{CombinedCssPropertyType, get_css_key_map};
    /// let map = get_css_key_map();
    /// assert_eq!(
    ///     Some(CombinedCssPropertyType::Border),
    ///     CombinedCssPropertyType::from_str("border", &map)
    /// );
    /// ```
    #[must_use]
    pub fn from_str(input: &str, map: &CssKeyMap) -> Option<Self> {
        let input = input.trim();
        map.shorthands.get(input).copied()
    }

    /// Returns the original string that was used to construct this `CssPropertyType`.
    ///
    /// # Panics
    ///
    /// Panics if `self` is not present in `map` (i.e. `map` is not the
    /// `CssKeyMap` this property type was constructed from).
    #[must_use]
    pub fn to_str(&self, map: &CssKeyMap) -> &'static str {
        map.shorthands
            .iter()
            .find(|(_, v)| *v == self)
            .map(|(k, _)| k)
            .unwrap()
    }
}

/// Represents one parsed CSS key-value pair, such as `"width: 20px"` => `CssProperty::Width(LayoutWidth::px(20.0))`
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C, u8)]
pub enum CssProperty {
    /// CSS `caret-color` property.
    CaretColor(CaretColorValue),
    /// CSS `caret-animation-duration` property.
    CaretAnimationDuration(CaretAnimationDurationValue),
    /// CSS `animation` property (`all 2s [timing]`) driving diff-based transitions governed by the previous tree's value.
    Animation(StyleAnimationVecValue),
    /// `-azul-animation-in: <name> <duration> [timing]` - runs on mount.
    AnimationIn(StyleAnimationVecValue),
    /// `-azul-animation-out: <name> <duration> [timing]` - runs on unmount,
    /// against the retained (frozen) zombie subtree.
    AnimationOut(StyleAnimationVecValue),
    /// CSS `caret-width` property.
    CaretWidth(CaretWidthValue),
    /// CSS `selection-background-color` property.
    SelectionBackgroundColor(SelectionBackgroundColorValue),
    /// CSS `selection-color` property.
    SelectionColor(SelectionColorValue),
    /// CSS `selection-radius` property.
    SelectionRadius(SelectionRadiusValue),
    /// CSS `text-color` property.
    TextColor(StyleTextColorValue),
    /// CSS `font-size` property.
    FontSize(StyleFontSizeValue),
    /// CSS `font-family` property.
    FontFamily(StyleFontFamilyVecValue),
    /// CSS `font-weight` property.
    FontWeight(StyleFontWeightValue),
    /// CSS `font-style` property.
    FontStyle(StyleFontStyleValue),
    /// CSS `text-align` property.
    TextAlign(StyleTextAlignValue),
    /// CSS `text-justify` property.
    TextJustify(LayoutTextJustifyValue),
    /// CSS `vertical-align` property.
    VerticalAlign(StyleVerticalAlignValue),
    /// CSS `letter-spacing` property.
    LetterSpacing(StyleLetterSpacingValue),
    /// CSS `text-indent` property.
    TextIndent(StyleTextIndentValue),
    /// CSS `initial-letter` property.
    InitialLetter(StyleInitialLetterValue),
    /// CSS `line-clamp` property.
    LineClamp(StyleLineClampValue),
    /// CSS `hanging-punctuation` property.
    HangingPunctuation(StyleHangingPunctuationValue),
    /// CSS `text-combine-upright` property.
    TextCombineUpright(StyleTextCombineUprightValue),
    /// CSS `unicode-bidi` property.
    UnicodeBidi(StyleUnicodeBidiValue),
    /// CSS `text-box-trim` property.
    TextBoxTrim(StyleTextBoxTrimValue),
    /// CSS `text-box-edge` property.
    TextBoxEdge(StyleTextBoxEdgeValue),
    /// CSS `dominant-baseline` property.
    DominantBaseline(StyleDominantBaselineValue),
    /// CSS `alignment-baseline` property.
    AlignmentBaseline(StyleAlignmentBaselineValue),
    /// CSS `baseline-source` property.
    BaselineSource(StyleBaselineSourceValue),
    /// CSS `line-fit-edge` property.
    LineFitEdge(StyleLineFitEdgeValue),
    /// CSS `initial-letter-align` property.
    InitialLetterAlign(StyleInitialLetterAlignValue),
    /// CSS `initial-letter-wrap` property.
    InitialLetterWrap(StyleInitialLetterWrapValue),
    /// CSS `scrollbar-gutter` property.
    ScrollbarGutter(StyleScrollbarGutterValue),
    /// CSS `overflow-clip-margin` property.
    OverflowClipMargin(StyleOverflowClipMarginValue),
    /// CSS `clip` property.
    Clip(StyleClipRectValue),
    /// CSS `exclusion-margin` property.
    ExclusionMargin(StyleExclusionMarginValue),
    /// CSS `hyphenation-language` property.
    HyphenationLanguage(StyleHyphenationLanguageValue),
    /// CSS `line-height` property.
    LineHeight(StyleLineHeightValue),
    /// CSS `word-spacing` property.
    WordSpacing(StyleWordSpacingValue),
    /// CSS `tab-size` property.
    TabSize(StyleTabSizeValue),
    /// CSS `white-space` property.
    WhiteSpace(StyleWhiteSpaceValue),
    /// CSS `hyphens` property.
    Hyphens(StyleHyphensValue),
    /// CSS `word-break` property.
    WordBreak(StyleWordBreakValue),
    /// CSS `overflow-wrap` property.
    OverflowWrap(StyleOverflowWrapValue),
    /// CSS `line-break` property.
    LineBreak(StyleLineBreakValue),
    /// CSS `text-overflow` property.
    TextOverflow(StyleTextOverflowValue),
    /// CSS `object-fit` property.
    ObjectFit(StyleObjectFitValue),
    /// CSS `object-position` property.
    ObjectPosition(StyleObjectPositionValue),
    /// CSS `aspect-ratio` property.
    AspectRatio(StyleAspectRatioValue),
    /// CSS `text-orientation` property.
    TextOrientation(StyleTextOrientationValue),
    /// CSS `text-align-last` property.
    TextAlignLast(StyleTextAlignLastValue),
    /// CSS `text-transform` property.
    TextTransform(StyleTextTransformValue),
    /// CSS `direction` property.
    Direction(StyleDirectionValue),
    /// CSS `user-select` property.
    UserSelect(StyleUserSelectValue),
    /// CSS `text-decoration` property.
    TextDecoration(StyleTextDecorationValue),
    /// CSS `cursor` property.
    Cursor(StyleCursorValue),
    /// CSS `display` property.
    Display(LayoutDisplayValue),
    /// CSS `float` property.
    Float(LayoutFloatValue),
    /// CSS `box-sizing` property.
    BoxSizing(LayoutBoxSizingValue),
    /// CSS `width` property.
    Width(LayoutWidthValue),
    /// CSS `height` property.
    Height(LayoutHeightValue),
    /// CSS `min-width` property.
    MinWidth(LayoutMinWidthValue),
    /// CSS `min-height` property.
    MinHeight(LayoutMinHeightValue),
    /// CSS `max-width` property.
    MaxWidth(LayoutMaxWidthValue),
    /// CSS `max-height` property.
    MaxHeight(LayoutMaxHeightValue),
    /// CSS `position` property.
    Position(LayoutPositionValue),
    /// CSS `top` property.
    Top(LayoutTopValue),
    /// CSS `right` property.
    Right(LayoutRightValue),
    /// CSS `left` property.
    Left(LayoutLeftValue),
    /// CSS `bottom` property.
    Bottom(LayoutInsetBottomValue),
    /// CSS `z-index` property.
    ZIndex(LayoutZIndexValue),
    /// CSS `flex-wrap` property.
    FlexWrap(LayoutFlexWrapValue),
    /// CSS `flex-direction` property.
    FlexDirection(LayoutFlexDirectionValue),
    /// CSS `flex-grow` property.
    FlexGrow(LayoutFlexGrowValue),
    /// CSS `flex-shrink` property.
    FlexShrink(LayoutFlexShrinkValue),
    /// CSS `flex-basis` property.
    FlexBasis(LayoutFlexBasisValue),
    /// CSS `justify-content` property.
    JustifyContent(LayoutJustifyContentValue),
    /// CSS `align-items` property.
    AlignItems(LayoutAlignItemsValue),
    /// CSS `align-content` property.
    AlignContent(LayoutAlignContentValue),
    /// CSS `column-gap` property.
    ColumnGap(LayoutColumnGapValue),
    /// CSS `row-gap` property.
    RowGap(LayoutRowGapValue),
    /// CSS `grid-template-columns` property.
    GridTemplateColumns(LayoutGridTemplateColumnsValue),
    /// CSS `grid-template-rows` property.
    GridTemplateRows(LayoutGridTemplateRowsValue),
    /// CSS `grid-auto-columns` property.
    GridAutoColumns(LayoutGridAutoColumnsValue),
    /// CSS `grid-auto-rows` property.
    GridAutoRows(LayoutGridAutoRowsValue),
    /// CSS `grid-column` property.
    GridColumn(LayoutGridColumnValue),
    /// CSS `grid-row` property.
    GridRow(LayoutGridRowValue),
    /// CSS `grid-template-areas` property.
    GridTemplateAreas(LayoutGridTemplateAreasValue),
    /// CSS `writing-mode` property.
    WritingMode(LayoutWritingModeValue),
    /// CSS `clear` property.
    Clear(LayoutClearValue),
    /// CSS `background-content` property.
    BackgroundContent(StyleBackgroundContentVecValue),
    /// CSS `background-position` property.
    BackgroundPosition(StyleBackgroundPositionVecValue),
    /// CSS `background-size` property.
    BackgroundSize(StyleBackgroundSizeVecValue),
    /// CSS `background-repeat` property.
    BackgroundRepeat(StyleBackgroundRepeatVecValue),
    /// CSS `overflow-x` property.
    OverflowX(LayoutOverflowValue),
    /// CSS `overflow-y` property.
    OverflowY(LayoutOverflowValue),
    /// CSS `overflow-block` property.
    OverflowBlock(LayoutOverflowValue),
    /// CSS `overflow-inline` property.
    OverflowInline(LayoutOverflowValue),
    /// CSS `grid-auto-flow` property.
    GridAutoFlow(LayoutGridAutoFlowValue),
    /// CSS `justify-self` property.
    JustifySelf(LayoutJustifySelfValue),
    /// CSS `justify-items` property.
    JustifyItems(LayoutJustifyItemsValue),
    /// CSS `gap` property.
    Gap(LayoutGapValue),
    /// CSS `grid-gap` property.
    GridGap(LayoutGapValue),
    /// CSS `align-self` property.
    AlignSelf(LayoutAlignSelfValue),
    /// CSS `font` property.
    Font(StyleFontValue),
    /// CSS `padding-top` property.
    PaddingTop(LayoutPaddingTopValue),
    /// CSS `padding-left` property.
    PaddingLeft(LayoutPaddingLeftValue),
    /// CSS `padding-right` property.
    PaddingRight(LayoutPaddingRightValue),
    /// CSS `padding-bottom` property.
    PaddingBottom(LayoutPaddingBottomValue),
    /// CSS `padding-inline-start` property.
    PaddingInlineStart(LayoutPaddingInlineStartValue),
    /// CSS `padding-inline-end` property.
    PaddingInlineEnd(LayoutPaddingInlineEndValue),
    /// CSS `margin-top` property.
    MarginTop(LayoutMarginTopValue),
    /// CSS `margin-left` property.
    MarginLeft(LayoutMarginLeftValue),
    /// CSS `margin-right` property.
    MarginRight(LayoutMarginRightValue),
    /// CSS `margin-bottom` property.
    MarginBottom(LayoutMarginBottomValue),
    /// CSS `border-top-left-radius` property.
    BorderTopLeftRadius(StyleBorderTopLeftRadiusValue),
    /// CSS `border-top-right-radius` property.
    BorderTopRightRadius(StyleBorderTopRightRadiusValue),
    /// CSS `border-bottom-left-radius` property.
    BorderBottomLeftRadius(StyleBorderBottomLeftRadiusValue),
    /// CSS `border-bottom-right-radius` property.
    BorderBottomRightRadius(StyleBorderBottomRightRadiusValue),
    /// CSS `border-top-color` property.
    BorderTopColor(StyleBorderTopColorValue),
    /// CSS `border-right-color` property.
    BorderRightColor(StyleBorderRightColorValue),
    /// CSS `border-left-color` property.
    BorderLeftColor(StyleBorderLeftColorValue),
    /// CSS `border-bottom-color` property.
    BorderBottomColor(StyleBorderBottomColorValue),
    /// CSS `border-top-style` property.
    BorderTopStyle(StyleBorderTopStyleValue),
    /// CSS `border-right-style` property.
    BorderRightStyle(StyleBorderRightStyleValue),
    /// CSS `border-left-style` property.
    BorderLeftStyle(StyleBorderLeftStyleValue),
    /// CSS `border-bottom-style` property.
    BorderBottomStyle(StyleBorderBottomStyleValue),
    /// CSS `border-top-width` property.
    BorderTopWidth(LayoutBorderTopWidthValue),
    /// CSS `border-right-width` property.
    BorderRightWidth(LayoutBorderRightWidthValue),
    /// CSS `border-left-width` property.
    BorderLeftWidth(LayoutBorderLeftWidthValue),
    /// CSS `border-bottom-width` property.
    BorderBottomWidth(LayoutBorderBottomWidthValue),
    /// CSS `box-shadow-left` property.
    BoxShadowLeft(StyleBoxShadowValue),
    /// CSS `box-shadow-right` property.
    BoxShadowRight(StyleBoxShadowValue),
    /// CSS `box-shadow-top` property.
    BoxShadowTop(StyleBoxShadowValue),
    /// CSS `box-shadow-bottom` property.
    BoxShadowBottom(StyleBoxShadowValue),
    /// CSS `scrollbar-track` property.
    ScrollbarTrack(StyleBackgroundContentValue),
    /// CSS `scrollbar-thumb` property.
    ScrollbarThumb(StyleBackgroundContentValue),
    /// CSS `scrollbar-button` property.
    ScrollbarButton(StyleBackgroundContentValue),
    /// CSS `scrollbar-corner` property.
    ScrollbarCorner(StyleBackgroundContentValue),
    /// CSS `scrollbar-resizer` property.
    ScrollbarResizer(StyleBackgroundContentValue),
    /// CSS `scrollbar-width` property.
    ScrollbarWidth(LayoutScrollbarWidthValue),
    /// CSS `overscroll-behavior-x` property.
    OverscrollBehaviorX(OverscrollBehaviorValue),
    /// CSS `overscroll-behavior-y` property.
    OverscrollBehaviorY(OverscrollBehaviorValue),
    /// CSS `scrollbar-color` property.
    ScrollbarColor(StyleScrollbarColorValue),
    /// CSS `scrollbar-visibility` property.
    ScrollbarVisibility(ScrollbarVisibilityModeValue),
    /// CSS `scrollbar-fade-delay` property.
    ScrollbarFadeDelay(ScrollbarFadeDelayValue),
    /// CSS `scrollbar-fade-duration` property.
    ScrollbarFadeDuration(ScrollbarFadeDurationValue),
    /// CSS `opacity` property.
    Opacity(StyleOpacityValue),
    /// CSS `visibility` property.
    Visibility(StyleVisibilityValue),
    /// CSS `transform` property.
    Transform(StyleTransformVecValue),
    /// CSS `transform-origin` property.
    TransformOrigin(StyleTransformOriginValue),
    /// CSS `perspective-origin` property.
    PerspectiveOrigin(StylePerspectiveOriginValue),
    /// CSS `backface-visibility` property.
    BackfaceVisibility(StyleBackfaceVisibilityValue),
    /// CSS `app-region` property.
    AppRegion(StyleAppRegionValue),
    /// CSS `spatial-navigation-action` property.
    SpatialNavigationAction(StyleSpatialNavigationActionValue),
    /// CSS `spatial-navigation-contain` property.
    SpatialNavigationContain(StyleSpatialNavigationContainValue),
    /// CSS `spatial-navigation-function` property.
    SpatialNavigationFunction(StyleSpatialNavigationFunctionValue),
    /// CSS `mix-blend-mode` property.
    MixBlendMode(StyleMixBlendModeValue),
    /// CSS `filter` property.
    Filter(StyleFilterVecValue),
    /// CSS `backdrop-filter` property.
    BackdropFilter(StyleFilterVecValue),
    /// CSS `text-shadow` property.
    TextShadow(StyleBoxShadowValue),
    /// CSS `break-before` property.
    BreakBefore(PageBreakValue),
    /// CSS `break-after` property.
    BreakAfter(PageBreakValue),
    /// CSS `break-inside` property.
    BreakInside(BreakInsideValue),
    /// CSS `orphans` property.
    Orphans(OrphansValue),
    /// CSS `widows` property.
    Widows(WidowsValue),
    /// CSS `box-decoration-break` property.
    BoxDecorationBreak(BoxDecorationBreakValue),
    /// CSS `column-count` property.
    ColumnCount(ColumnCountValue),
    /// CSS `column-width` property.
    ColumnWidth(ColumnWidthValue),
    /// CSS `column-span` property.
    ColumnSpan(ColumnSpanValue),
    /// CSS `column-fill` property.
    ColumnFill(ColumnFillValue),
    /// CSS `column-rule-width` property.
    ColumnRuleWidth(ColumnRuleWidthValue),
    /// CSS `column-rule-style` property.
    ColumnRuleStyle(ColumnRuleStyleValue),
    /// CSS `column-rule-color` property.
    ColumnRuleColor(ColumnRuleColorValue),
    /// CSS `flow-into` property.
    FlowInto(FlowIntoValue),
    /// CSS `flow-from` property.
    FlowFrom(FlowFromValue),
    /// CSS `wrap-through` property.
    WrapThrough(WrapThroughValue),
    /// CSS `wrap-flow` property.
    WrapFlow(WrapFlowValue),
    /// CSS `region-fragment` property.
    RegionFragment(RegionFragmentValue),
    /// CSS `shape-outside` property.
    ShapeOutside(ShapeOutsideValue),
    /// CSS `shape-inside` property.
    ShapeInside(ShapeInsideValue),
    /// CSS `clip-path` property.
    ClipPath(ClipPathValue),
    /// CSS `shape-margin` property.
    ShapeMargin(ShapeMarginValue),
    /// CSS `shape-image-threshold` property.
    ShapeImageThreshold(ShapeImageThresholdValue),
    /// CSS `table-layout` property.
    TableLayout(LayoutTableLayoutValue),
    /// CSS `border-collapse` property.
    BorderCollapse(StyleBorderCollapseValue),
    /// CSS `border-spacing` property.
    BorderSpacing(LayoutBorderSpacingValue),
    /// CSS `caption-side` property.
    CaptionSide(StyleCaptionSideValue),
    /// CSS `empty-cells` property.
    EmptyCells(StyleEmptyCellsValue),
    /// CSS `content` property.
    Content(ContentValue),
    /// CSS `counter-reset` property.
    CounterReset(CounterResetValue),
    /// CSS `counter-increment` property.
    CounterIncrement(CounterIncrementValue),
    /// CSS `list-style-type` property.
    ListStyleType(StyleListStyleTypeValue),
    /// CSS `list-style-position` property.
    ListStylePosition(StyleListStylePositionValue),
    /// CSS `string-set` property.
    StringSet(StringSetValue),
    /// CSS `zoom` property.
    Zoom(StyleZoomValue),
    /// One box per background layer, in the layers' paint order (the bottom
    /// layer's first, like `BackgroundContent`'s).
    BackgroundClip(StyleBackgroundClipVecValue),
    /// CSS `font-variant-numeric` property.
    FontVariantNumeric(StyleFontVariantNumericValue),
    /// CSS `font-variant-caps` property.
    FontVariantCaps(StyleFontVariantCapsValue),
    /// CSS `font-feature-settings` property.
    FontFeatureSettings(StyleFontFeatureSettingsValue),
    /// CSS `counter-set` property.
    CounterSet(CounterSetValue),
    /// CSS `quotes` property.
    Quotes(StyleQuotesValue),
    /// CSS `background-origin` property.
    BackgroundOrigin(StyleBackgroundOriginVecValue),
    /// `background-color`: the colour under every background layer (a
    /// `Color` or a `SystemColor`), apart from `BackgroundContent` so a later
    /// `background-image` keeps it.
    BackgroundColor(StyleBackgroundContentValue),
    /// `font-stretch` (CSS Fonts 4 `font-width`): the width of the face, a percentage.
    FontStretch(StyleFontStretchValue),
    /// `font-variation-settings`: explicit variable-font axis values, `"wght" 650`.
    FontVariationSettings(StyleFontVariationSettingsValue),
    /// `font-optical-sizing`: whether the `opsz` axis follows the font size.
    FontOpticalSizing(StyleFontOpticalSizingValue),
    /// `font-kerning`: the pair adjustments of the face on or off.
    FontKerning(StyleFontKerningValue),
    /// `text-decoration-style`: how the lines of `text-decoration` are drawn.
    TextDecorationStyle(StyleTextDecorationStyleValue),
    /// `text-underline-offset`: how far an underline is moved from its place.
    TextUnderlineOffset(StyleTextUnderlineOffsetValue),
    /// `text-underline-position`: on which side of the text an underline is drawn.
    TextUnderlinePosition(StyleTextUnderlinePositionValue),
    /// `text-decoration-color`: the colour of the lines of `text-decoration`.
    TextDecorationColor(StyleTextDecorationColorValue),
    /// `text-decoration-thickness`: the thickness of the lines of `text-decoration`.
    TextDecorationThickness(StyleTextDecorationThicknessValue),
    /// `text-wrap`: how the lines of a paragraph are broken (balanced, as a whole, or not at all).
    TextWrap(StyleTextWrapValue),
    /// `font-variant-position`: the subscript or superscript forms of the glyphs.
    FontVariantPosition(StyleFontVariantPositionValue),
    /// `text-rendering`: speed or legibility of the text (kerning and ligatures).
    TextRendering(StyleTextRenderingValue),
    /// `font-variant-ligatures`: which ligatures the shaper applies.
    FontVariantLigatures(StyleFontVariantLigaturesValue),
    /// `font-variant-east-asian`: the East Asian glyph forms the text asks for.
    FontVariantEastAsian(StyleFontVariantEastAsianValue),
    /// `font-synthesis-weight`: whether a bold face may be synthesized.
    FontSynthesisWeight(StyleFontSynthesisValue),
    /// `font-synthesis-style`: whether an italic face may be synthesized.
    FontSynthesisStyle(StyleFontSynthesisValue),
    /// `font-synthesis-small-caps`: whether small capitals may be synthesized.
    FontSynthesisSmallCaps(StyleFontSynthesisValue),
    /// `font-synthesis-position`: whether sub- and superscripts may be synthesized.
    FontSynthesisPosition(StyleFontSynthesisValue),
    /// CSS `outline-width` property.
    OutlineWidth(OutlineWidthValue),
    /// CSS `outline-style` property.
    OutlineStyle(OutlineStyleValue),
    /// CSS `outline-color` property.
    OutlineColor(OutlineColorValue),
    /// CSS `outline-offset` property.
    OutlineOffset(OutlineOffsetValue),
}

impl_option!(
    CssProperty,
    OptionCssProperty,
    copy = false,
    [Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord]
);

crate::impl_vec!(
    CssProperty,
    CssPropertyVec,
    CssPropertyVecDestructor,
    CssPropertyVecDestructorType,
    CssPropertyVecSlice,
    OptionCssProperty
);
crate::impl_vec_clone!(CssProperty, CssPropertyVec, CssPropertyVecDestructor);
crate::impl_vec_debug!(CssProperty, CssPropertyVec);
crate::impl_vec_partialeq!(CssProperty, CssPropertyVec);
crate::impl_vec_eq!(CssProperty, CssPropertyVec);
crate::impl_vec_partialord!(CssProperty, CssPropertyVec);
crate::impl_vec_ord!(CssProperty, CssPropertyVec);
crate::impl_vec_hash!(CssProperty, CssPropertyVec);

/// Categorizes a CSS property by its effect on the layout pipeline.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CssPropertyCategory {
    GpuOnly,
    /// Affects geometry (width, height, margin, padding, font-size, etc.)
    Layout,
    /// Affects only appearance (color, background-color, etc.)
    Paint,
    /// A layout-affecting property that also requires children to be re-evaluated.
    InheritedLayout,
    /// A paint-affecting property that also requires children to be re-evaluated.
    InheritedPaint,
}

/// Four-level dirty classification for CSS property changes (`None`, `IfcOnly`, `SizingOnly`,
/// `Full`), enabling incremental reflow and paint-only updates without full subtree relayout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum RelayoutScope {
    /// No relayout needed - repaint only (e.g., color, background, opacity, transform).
    /// The node's size and position are unchanged.
    #[default]
    None,
    /// Only the IFC (Inline Formatting Context) containing this node needs re-shaping.
    /// Block-level siblings are unaffected unless the IFC height changes,
    /// in which case this auto-upgrades to `SizingOnly`.
    IfcOnly,
    /// This node's sizing needs recomputation. Parent may need repositioning
    /// of subsequent siblings but doesn't need full recursive relayout.
    SizingOnly,
    /// Full subtree relayout required (e.g., display, position, float change).
    Full,
}

/// Represents a CSS key (for example `"border-radius"` => `BorderRadius`).
/// You can also derive this key from a `CssProperty` by calling `CssProperty::get_type()`.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum CssPropertyType {
    /// CSS `caret-color` property.
    CaretColor,
    /// CSS `caret-animation-duration` property.
    CaretAnimationDuration,
    /// CSS `-azul-animation` property.
    Animation,
    /// CSS `-azul-animation-in` property.
    AnimationIn,
    /// CSS `-azul-animation-out` property.
    AnimationOut,
    /// CSS `caret-width` property.
    CaretWidth,
    /// CSS `selection-background-color` property.
    SelectionBackgroundColor,
    /// CSS `selection-color` property.
    SelectionColor,
    /// CSS `selection-radius` property.
    SelectionRadius,
    /// CSS `text-color` property.
    TextColor,
    /// CSS `font-size` property.
    FontSize,
    /// CSS `font-family` property.
    FontFamily,
    /// CSS `font-weight` property.
    FontWeight,
    /// CSS `font-style` property.
    FontStyle,
    /// CSS `text-align` property.
    TextAlign,
    /// CSS `text-justify` property.
    TextJustify,
    /// CSS `vertical-align` property.
    VerticalAlign,
    /// CSS `letter-spacing` property.
    LetterSpacing,
    /// CSS `text-indent` property.
    TextIndent,
    /// CSS `initial-letter` property.
    InitialLetter,
    /// CSS `line-clamp` property.
    LineClamp,
    /// CSS `hanging-punctuation` property.
    HangingPunctuation,
    /// CSS `text-combine-upright` property.
    TextCombineUpright,
    /// CSS `unicode-bidi` property.
    UnicodeBidi,
    /// CSS `text-box-trim` property.
    TextBoxTrim,
    /// CSS `text-box-edge` property.
    TextBoxEdge,
    /// CSS `dominant-baseline` property.
    DominantBaseline,
    /// CSS `alignment-baseline` property.
    AlignmentBaseline,
    /// CSS `baseline-source` property.
    BaselineSource,
    /// CSS `line-fit-edge` property.
    LineFitEdge,
    /// CSS `initial-letter-align` property.
    InitialLetterAlign,
    /// CSS `initial-letter-wrap` property.
    InitialLetterWrap,
    /// CSS `scrollbar-gutter` property.
    ScrollbarGutter,
    /// CSS `overflow-clip-margin` property.
    OverflowClipMargin,
    /// CSS `clip` property.
    Clip,
    /// CSS `exclusion-margin` property.
    ExclusionMargin,
    /// CSS `hyphenation-language` property.
    HyphenationLanguage,
    /// CSS `line-height` property.
    LineHeight,
    /// CSS `word-spacing` property.
    WordSpacing,
    /// CSS `tab-size` property.
    TabSize,
    /// CSS `white-space` property.
    WhiteSpace,
    /// CSS `hyphens` property.
    Hyphens,
    /// CSS `word-break` property.
    WordBreak,
    /// CSS `overflow-wrap` property.
    OverflowWrap,
    /// CSS `line-break` property.
    LineBreak,
    /// CSS `text-overflow` property.
    TextOverflow,
    /// CSS `object-fit` property.
    ObjectFit,
    /// CSS `object-position` property.
    ObjectPosition,
    /// CSS `aspect-ratio` property.
    AspectRatio,
    /// CSS `text-orientation` property.
    TextOrientation,
    /// CSS `text-align-last` property.
    TextAlignLast,
    /// CSS `text-transform` property.
    TextTransform,
    /// CSS `direction` property.
    Direction,
    /// CSS `user-select` property.
    UserSelect,
    /// CSS `text-decoration` property.
    TextDecoration,
    /// CSS `cursor` property.
    Cursor,
    /// CSS `display` property.
    Display,
    /// CSS `float` property.
    Float,
    /// CSS `box-sizing` property.
    BoxSizing,
    /// CSS `width` property.
    Width,
    /// CSS `height` property.
    Height,
    /// CSS `min-width` property.
    MinWidth,
    /// CSS `min-height` property.
    MinHeight,
    /// CSS `max-width` property.
    MaxWidth,
    /// CSS `max-height` property.
    MaxHeight,
    /// CSS `position` property.
    Position,
    /// CSS `top` property.
    Top,
    /// CSS `right` property.
    Right,
    /// CSS `left` property.
    Left,
    /// CSS `bottom` property.
    Bottom,
    /// CSS `z-index` property.
    ZIndex,
    /// CSS `flex-wrap` property.
    FlexWrap,
    /// CSS `flex-direction` property.
    FlexDirection,
    /// CSS `flex-grow` property.
    FlexGrow,
    /// CSS `flex-shrink` property.
    FlexShrink,
    /// CSS `flex-basis` property.
    FlexBasis,
    /// CSS `justify-content` property.
    JustifyContent,
    /// CSS `align-items` property.
    AlignItems,
    /// CSS `align-content` property.
    AlignContent,
    /// CSS `column-gap` property.
    ColumnGap,
    /// CSS `row-gap` property.
    RowGap,
    /// CSS `grid-template-columns` property.
    GridTemplateColumns,
    /// CSS `grid-template-rows` property.
    GridTemplateRows,
    /// CSS `grid-auto-columns` property.
    GridAutoColumns,
    /// CSS `grid-auto-rows` property.
    GridAutoRows,
    /// CSS `grid-column` property.
    GridColumn,
    /// CSS `grid-row` property.
    GridRow,
    /// CSS `grid-template-areas` property.
    GridTemplateAreas,
    /// CSS `grid-auto-flow` property.
    GridAutoFlow,
    /// CSS `justify-self` property.
    JustifySelf,
    /// CSS `justify-items` property.
    JustifyItems,
    /// CSS `gap` property.
    Gap,
    /// CSS `grid-gap` property.
    GridGap,
    /// CSS `align-self` property.
    AlignSelf,
    /// CSS `font` property.
    Font,
    /// CSS `writing-mode` property.
    WritingMode,
    /// CSS `clear` property.
    Clear,
    /// CSS `background-content` property.
    BackgroundContent,
    /// CSS `background-position` property.
    BackgroundPosition,
    /// CSS `background-size` property.
    BackgroundSize,
    /// CSS `background-repeat` property.
    BackgroundRepeat,
    /// CSS `overflow-x` property.
    OverflowX,
    /// CSS `overflow-y` property.
    OverflowY,
    /// CSS `overflow-block` property.
    OverflowBlock,
    /// CSS `overflow-inline` property.
    OverflowInline,
    /// CSS `padding-top` property.
    PaddingTop,
    /// CSS `padding-left` property.
    PaddingLeft,
    /// CSS `padding-right` property.
    PaddingRight,
    /// CSS `padding-bottom` property.
    PaddingBottom,
    /// CSS `padding-inline-start` property.
    PaddingInlineStart,
    /// CSS `padding-inline-end` property.
    PaddingInlineEnd,
    /// CSS `margin-top` property.
    MarginTop,
    /// CSS `margin-left` property.
    MarginLeft,
    /// CSS `margin-right` property.
    MarginRight,
    /// CSS `margin-bottom` property.
    MarginBottom,
    /// CSS `border-top-left-radius` property.
    BorderTopLeftRadius,
    /// CSS `border-top-right-radius` property.
    BorderTopRightRadius,
    /// CSS `border-bottom-left-radius` property.
    BorderBottomLeftRadius,
    /// CSS `border-bottom-right-radius` property.
    BorderBottomRightRadius,
    /// CSS `border-top-color` property.
    BorderTopColor,
    /// CSS `border-right-color` property.
    BorderRightColor,
    /// CSS `border-left-color` property.
    BorderLeftColor,
    /// CSS `border-bottom-color` property.
    BorderBottomColor,
    /// CSS `border-top-style` property.
    BorderTopStyle,
    /// CSS `border-right-style` property.
    BorderRightStyle,
    /// CSS `border-left-style` property.
    BorderLeftStyle,
    /// CSS `border-bottom-style` property.
    BorderBottomStyle,
    /// CSS `border-top-width` property.
    BorderTopWidth,
    /// CSS `border-right-width` property.
    BorderRightWidth,
    /// CSS `border-left-width` property.
    BorderLeftWidth,
    /// CSS `border-bottom-width` property.
    BorderBottomWidth,
    /// CSS `box-shadow-left` property.
    BoxShadowLeft,
    /// CSS `box-shadow-right` property.
    BoxShadowRight,
    /// CSS `box-shadow-top` property.
    BoxShadowTop,
    /// CSS `box-shadow-bottom` property.
    BoxShadowBottom,
    /// CSS `scrollbar-track` property.
    ScrollbarTrack,
    /// CSS `scrollbar-thumb` property.
    ScrollbarThumb,
    /// CSS `scrollbar-button` property.
    ScrollbarButton,
    /// CSS `scrollbar-corner` property.
    ScrollbarCorner,
    /// CSS `scrollbar-resizer` property.
    ScrollbarResizer,
    /// CSS `scrollbar-width` property.
    ScrollbarWidth,
    /// CSS `overscroll-behavior-x` property.
    OverscrollBehaviorX,
    /// CSS `overscroll-behavior-y` property.
    OverscrollBehaviorY,
    /// CSS `scrollbar-color` property.
    ScrollbarColor,
    /// CSS `scrollbar-visibility` property.
    ScrollbarVisibility,
    /// CSS `scrollbar-fade-delay` property.
    ScrollbarFadeDelay,
    /// CSS `scrollbar-fade-duration` property.
    ScrollbarFadeDuration,
    /// CSS `opacity` property.
    Opacity,
    /// CSS `visibility` property.
    Visibility,
    /// CSS `transform` property.
    Transform,
    /// CSS `transform-origin` property.
    TransformOrigin,
    /// CSS `perspective-origin` property.
    PerspectiveOrigin,
    /// CSS `backface-visibility` property.
    BackfaceVisibility,
    /// CSS `app-region` property.
    AppRegion,
    /// CSS `spatial-navigation-action` property.
    SpatialNavigationAction,
    /// CSS `spatial-navigation-contain` property.
    SpatialNavigationContain,
    /// CSS `spatial-navigation-function` property.
    SpatialNavigationFunction,
    /// CSS `mix-blend-mode` property.
    MixBlendMode,
    /// CSS `filter` property.
    Filter,
    /// CSS `backdrop-filter` property.
    BackdropFilter,
    /// CSS `text-shadow` property.
    TextShadow,
    /// CSS `break-before` property.
    BreakBefore,
    /// CSS `break-after` property.
    BreakAfter,
    /// CSS `break-inside` property.
    BreakInside,
    /// CSS `orphans` property.
    Orphans,
    /// CSS `widows` property.
    Widows,
    /// CSS `box-decoration-break` property.
    BoxDecorationBreak,
    /// CSS `column-count` property.
    ColumnCount,
    /// CSS `column-width` property.
    ColumnWidth,
    /// CSS `column-span` property.
    ColumnSpan,
    /// CSS `column-fill` property.
    ColumnFill,
    /// CSS `column-rule-width` property.
    ColumnRuleWidth,
    /// CSS `column-rule-style` property.
    ColumnRuleStyle,
    /// CSS `column-rule-color` property.
    ColumnRuleColor,
    /// CSS `flow-into` property.
    FlowInto,
    /// CSS `flow-from` property.
    FlowFrom,
    /// CSS `wrap-through` property.
    WrapThrough,
    /// CSS `wrap-flow` property.
    WrapFlow,
    /// CSS `region-fragment` property.
    RegionFragment,
    /// CSS `shape-outside` property.
    ShapeOutside,
    /// CSS `shape-inside` property.
    ShapeInside,
    /// CSS `clip-path` property.
    ClipPath,
    /// CSS `shape-margin` property.
    ShapeMargin,
    /// CSS `shape-image-threshold` property.
    ShapeImageThreshold,
    /// CSS `table-layout` property.
    TableLayout,
    /// CSS `border-collapse` property.
    BorderCollapse,
    /// CSS `border-spacing` property.
    BorderSpacing,
    /// CSS `caption-side` property.
    CaptionSide,
    /// CSS `empty-cells` property.
    EmptyCells,
    /// CSS `content` property.
    Content,
    /// CSS `counter-reset` property.
    CounterReset,
    /// CSS `counter-increment` property.
    CounterIncrement,
    /// CSS `list-style-type` property.
    ListStyleType,
    /// CSS `list-style-position` property.
    ListStylePosition,
    /// CSS `string-set` property.
    StringSet,
    /// CSS `zoom` property.
    Zoom,
    /// CSS `background-clip` property.
    BackgroundClip,
    /// CSS `font-variant-numeric` property.
    FontVariantNumeric,
    /// CSS `font-variant-caps` property.
    FontVariantCaps,
    /// CSS `font-feature-settings` property.
    FontFeatureSettings,
    /// CSS `counter-set` property.
    CounterSet,
    /// CSS `quotes` property.
    Quotes,
    /// CSS `background-origin` property.
    BackgroundOrigin,
    /// CSS `background-color` property.
    BackgroundColor,
    /// CSS `font-stretch` property.
    FontStretch,
    /// CSS `font-variation-settings` property.
    FontVariationSettings,
    /// CSS `font-optical-sizing` property.
    FontOpticalSizing,
    /// CSS `font-kerning` property.
    FontKerning,
    /// CSS `text-decoration-style` property.
    TextDecorationStyle,
    /// CSS `text-underline-offset` property.
    TextUnderlineOffset,
    /// CSS `text-underline-position` property.
    TextUnderlinePosition,
    /// CSS `text-decoration-color` property.
    TextDecorationColor,
    /// CSS `text-decoration-thickness` property.
    TextDecorationThickness,
    /// CSS `text-wrap` property.
    TextWrap,
    /// CSS `font-variant-position` property.
    FontVariantPosition,
    /// CSS `text-rendering` property.
    TextRendering,
    /// CSS `font-variant-ligatures` property.
    FontVariantLigatures,
    /// CSS `font-variant-east-asian` property.
    FontVariantEastAsian,
    /// CSS `font-synthesis-weight` property.
    FontSynthesisWeight,
    /// CSS `font-synthesis-style` property.
    FontSynthesisStyle,
    /// CSS `font-synthesis-small-caps` property.
    FontSynthesisSmallCaps,
    /// CSS `font-synthesis-position` property.
    FontSynthesisPosition,
    /// CSS `outline-width` property.
    OutlineWidth,
    /// CSS `outline-style` property.
    OutlineStyle,
    /// CSS `outline-color` property.
    OutlineColor,
    /// CSS `outline-offset` property.
    OutlineOffset,
}

impl CssPropertyType {
    /// All CSS property types, in declaration order (compile-checked against missing variants).
    pub const ALL: &[Self] = &[
        Self::CaretColor,
        Self::CaretAnimationDuration,
        Self::Animation,
        Self::AnimationIn,
        Self::AnimationOut,
        Self::CaretWidth,
        Self::SelectionBackgroundColor,
        Self::SelectionColor,
        Self::SelectionRadius,
        Self::TextColor,
        Self::FontSize,
        Self::FontFamily,
        Self::FontWeight,
        Self::FontStyle,
        Self::TextAlign,
        Self::TextJustify,
        Self::VerticalAlign,
        Self::LetterSpacing,
        Self::TextIndent,
        Self::InitialLetter,
        Self::LineClamp,
        Self::HangingPunctuation,
        Self::TextCombineUpright,
        Self::UnicodeBidi,
        Self::TextBoxTrim,
        Self::TextBoxEdge,
        Self::DominantBaseline,
        Self::AlignmentBaseline,
        Self::BaselineSource,
        Self::LineFitEdge,
        Self::InitialLetterAlign,
        Self::InitialLetterWrap,
        Self::ScrollbarGutter,
        Self::OverflowClipMargin,
        Self::Clip,
        Self::ExclusionMargin,
        Self::HyphenationLanguage,
        Self::LineHeight,
        Self::WordSpacing,
        Self::TabSize,
        Self::WhiteSpace,
        Self::Hyphens,
        Self::WordBreak,
        Self::OverflowWrap,
        Self::LineBreak,
        Self::TextOverflow,
        Self::ObjectFit,
        Self::ObjectPosition,
        Self::AspectRatio,
        Self::TextOrientation,
        Self::TextAlignLast,
        Self::TextTransform,
        Self::Direction,
        Self::UserSelect,
        Self::TextDecoration,
        Self::Cursor,
        Self::Display,
        Self::Float,
        Self::BoxSizing,
        Self::Width,
        Self::Height,
        Self::MinWidth,
        Self::MinHeight,
        Self::MaxWidth,
        Self::MaxHeight,
        Self::Position,
        Self::Top,
        Self::Right,
        Self::Left,
        Self::Bottom,
        Self::ZIndex,
        Self::FlexWrap,
        Self::FlexDirection,
        Self::FlexGrow,
        Self::FlexShrink,
        Self::FlexBasis,
        Self::JustifyContent,
        Self::AlignItems,
        Self::AlignContent,
        Self::ColumnGap,
        Self::RowGap,
        Self::GridTemplateColumns,
        Self::GridTemplateRows,
        Self::GridAutoColumns,
        Self::GridAutoRows,
        Self::GridColumn,
        Self::GridRow,
        Self::GridTemplateAreas,
        Self::GridAutoFlow,
        Self::JustifySelf,
        Self::JustifyItems,
        Self::Gap,
        Self::GridGap,
        Self::AlignSelf,
        Self::Font,
        Self::WritingMode,
        Self::Clear,
        Self::BackgroundContent,
        Self::BackgroundPosition,
        Self::BackgroundSize,
        Self::BackgroundRepeat,
        Self::OverflowX,
        Self::OverflowY,
        Self::OverflowBlock,
        Self::OverflowInline,
        Self::PaddingTop,
        Self::PaddingLeft,
        Self::PaddingRight,
        Self::PaddingBottom,
        Self::PaddingInlineStart,
        Self::PaddingInlineEnd,
        Self::MarginTop,
        Self::MarginLeft,
        Self::MarginRight,
        Self::MarginBottom,
        Self::BorderTopLeftRadius,
        Self::BorderTopRightRadius,
        Self::BorderBottomLeftRadius,
        Self::BorderBottomRightRadius,
        Self::BorderTopColor,
        Self::BorderRightColor,
        Self::BorderLeftColor,
        Self::BorderBottomColor,
        Self::BorderTopStyle,
        Self::BorderRightStyle,
        Self::BorderLeftStyle,
        Self::BorderBottomStyle,
        Self::BorderTopWidth,
        Self::BorderRightWidth,
        Self::BorderLeftWidth,
        Self::BorderBottomWidth,
        Self::BoxShadowLeft,
        Self::BoxShadowRight,
        Self::BoxShadowTop,
        Self::BoxShadowBottom,
        Self::ScrollbarTrack,
        Self::ScrollbarThumb,
        Self::ScrollbarButton,
        Self::ScrollbarCorner,
        Self::ScrollbarResizer,
        Self::ScrollbarWidth,
        Self::OverscrollBehaviorX,
        Self::OverscrollBehaviorY,
        Self::ScrollbarColor,
        Self::ScrollbarVisibility,
        Self::ScrollbarFadeDelay,
        Self::ScrollbarFadeDuration,
        Self::Opacity,
        Self::Visibility,
        Self::Transform,
        Self::TransformOrigin,
        Self::PerspectiveOrigin,
        Self::BackfaceVisibility,
        Self::AppRegion,
        Self::SpatialNavigationAction,
        Self::SpatialNavigationContain,
        Self::SpatialNavigationFunction,
        Self::MixBlendMode,
        Self::Filter,
        Self::BackdropFilter,
        Self::TextShadow,
        Self::BreakBefore,
        Self::BreakAfter,
        Self::BreakInside,
        Self::Orphans,
        Self::Widows,
        Self::BoxDecorationBreak,
        Self::ColumnCount,
        Self::ColumnWidth,
        Self::ColumnSpan,
        Self::ColumnFill,
        Self::ColumnRuleWidth,
        Self::ColumnRuleStyle,
        Self::ColumnRuleColor,
        Self::OutlineWidth,
        Self::OutlineStyle,
        Self::OutlineColor,
        Self::OutlineOffset,
        Self::FlowInto,
        Self::FlowFrom,
        Self::WrapThrough,
        Self::WrapFlow,
        Self::RegionFragment,
        Self::ShapeOutside,
        Self::ShapeInside,
        Self::ClipPath,
        Self::ShapeMargin,
        Self::ShapeImageThreshold,
        Self::TableLayout,
        Self::BorderCollapse,
        Self::BorderSpacing,
        Self::CaptionSide,
        Self::EmptyCells,
        Self::Content,
        Self::CounterReset,
        Self::CounterIncrement,
        Self::ListStyleType,
        Self::ListStylePosition,
        Self::StringSet,
        Self::Zoom,
        Self::BackgroundClip,
        Self::FontVariantNumeric,
        Self::FontVariantCaps,
        Self::FontFeatureSettings,
        Self::CounterSet,
        Self::Quotes,
        Self::BackgroundOrigin,
        Self::BackgroundColor,
        Self::FontStretch,
        Self::FontVariationSettings,
        Self::FontOpticalSizing,
        Self::FontKerning,
        Self::TextDecorationStyle,
        Self::TextUnderlineOffset,
        Self::TextUnderlinePosition,
        Self::TextDecorationColor,
        Self::TextDecorationThickness,
        Self::TextWrap,
        Self::FontVariantPosition,
        Self::TextRendering,
        Self::FontVariantLigatures,
        Self::FontVariantEastAsian,
        Self::FontSynthesisWeight,
        Self::FontSynthesisStyle,
        Self::FontSynthesisSmallCaps,
        Self::FontSynthesisPosition,
    ];

    /// Returns an iterator over all CSS property types.
    pub fn iter() -> impl Iterator<Item = Self> {
        Self::ALL.iter().copied()
    }
}

impl fmt::Debug for CssPropertyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_str())
    }
}

impl fmt::Display for CssPropertyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_str())
    }
}

impl CssPropertyType {
    /// Parses a CSS key, such as `width` from a string:
    ///
    /// # Example
    ///
    /// ```rust
    /// # use azul_css::props::property::{CssPropertyType, get_css_key_map};
    /// let map = get_css_key_map();
    /// assert_eq!(
    ///     Some(CssPropertyType::Width),
    ///     CssPropertyType::from_str("width", &map)
    /// );
    /// assert_eq!(
    ///     Some(CssPropertyType::JustifyContent),
    ///     CssPropertyType::from_str("justify-content", &map)
    /// );
    /// assert_eq!(None, CssPropertyType::from_str("asdfasdfasdf", &map));
    /// ```
    #[must_use]
    pub fn from_str(input: &str, map: &CssKeyMap) -> Option<Self> {
        let input = input.trim();
        map.non_shorthands.get(input).copied()
    }

    /// Returns the original string that was used to construct this `CssPropertyType`.
    #[allow(clippy::too_many_lines)]
    // large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
    // property/variant)
    #[must_use]
    pub const fn to_str(&self) -> &'static str {
        match self {
            Self::CaretColor => "caret-color",
            Self::CaretAnimationDuration => "caret-animation-duration",
            Self::Animation => "animation",
            Self::AnimationIn => "-azul-animation-in",
            Self::AnimationOut => "-azul-animation-out",
            Self::CaretWidth => "-azul-caret-width",
            Self::SelectionBackgroundColor => "-azul-selection-background-color",
            Self::SelectionColor => "-azul-selection-color",
            Self::SelectionRadius => "-azul-selection-radius",
            Self::TextColor => "color",
            Self::FontSize => "font-size",
            Self::FontFamily => "font-family",
            Self::FontWeight => "font-weight",
            Self::FontStyle => "font-style",
            Self::TextAlign => "text-align",
            Self::TextJustify => "text-justify",
            Self::VerticalAlign => "vertical-align",
            Self::LetterSpacing => "letter-spacing",
            Self::TextIndent => "text-indent",
            Self::InitialLetter => "initial-letter",
            Self::LineClamp => "line-clamp",
            Self::HangingPunctuation => "hanging-punctuation",
            Self::TextCombineUpright => "text-combine-upright",
            Self::UnicodeBidi => "unicode-bidi",
            Self::TextBoxTrim => "text-box-trim",
            Self::TextBoxEdge => "text-box-edge",
            Self::DominantBaseline => "dominant-baseline",
            Self::AlignmentBaseline => "alignment-baseline",
            Self::BaselineSource => "baseline-source",
            Self::LineFitEdge => "line-fit-edge",
            Self::InitialLetterAlign => "initial-letter-align",
            Self::InitialLetterWrap => "initial-letter-wrap",
            Self::ScrollbarGutter => "scrollbar-gutter",
            Self::OverflowClipMargin => "overflow-clip-margin",
            Self::Clip => "clip",
            Self::ExclusionMargin => "-azul-exclusion-margin",
            Self::HyphenationLanguage => "-azul-hyphenation-language",
            Self::LineHeight => "line-height",
            Self::WordSpacing => "word-spacing",
            Self::TabSize => "tab-size",
            Self::Cursor => "cursor",
            Self::Display => "display",
            Self::Float => "float",
            Self::BoxSizing => "box-sizing",
            Self::Width => "width",
            Self::Height => "height",
            Self::MinWidth => "min-width",
            Self::MinHeight => "min-height",
            Self::MaxWidth => "max-width",
            Self::MaxHeight => "max-height",
            Self::Position => "position",
            Self::Top => "top",
            Self::Right => "right",
            Self::Left => "left",
            Self::Bottom => "bottom",
            Self::ZIndex => "z-index",
            Self::FlexWrap => "flex-wrap",
            Self::FlexDirection => "flex-direction",
            Self::FlexGrow => "flex-grow",
            Self::FlexShrink => "flex-shrink",
            Self::FlexBasis => "flex-basis",
            Self::JustifyContent => "justify-content",
            Self::AlignItems => "align-items",
            Self::AlignContent => "align-content",
            Self::ColumnGap => "column-gap",
            Self::RowGap => "row-gap",
            Self::GridTemplateColumns => "grid-template-columns",
            Self::GridTemplateRows => "grid-template-rows",
            Self::GridAutoFlow => "grid-auto-flow",
            Self::JustifySelf => "justify-self",
            Self::JustifyItems => "justify-items",
            Self::Gap => "gap",
            Self::GridGap => "grid-gap",
            Self::AlignSelf => "align-self",
            Self::Font => "font",
            Self::GridAutoColumns => "grid-auto-columns",
            Self::GridAutoRows => "grid-auto-rows",
            Self::GridColumn => "grid-column",
            Self::GridRow => "grid-row",
            Self::GridTemplateAreas => "grid-template-areas",
            Self::WritingMode => "writing-mode",
            Self::Clear => "clear",
            Self::BackgroundContent => "background",
            Self::BackgroundPosition => "background-position",
            Self::BackgroundSize => "background-size",
            Self::BackgroundRepeat => "background-repeat",
            Self::OverflowX => "overflow-x",
            Self::OverflowY => "overflow-y",
            Self::OverflowBlock => "overflow-block",
            Self::OverflowInline => "overflow-inline",
            Self::PaddingTop => "padding-top",
            Self::PaddingLeft => "padding-left",
            Self::PaddingRight => "padding-right",
            Self::PaddingBottom => "padding-bottom",
            Self::PaddingInlineStart => "padding-inline-start",
            Self::PaddingInlineEnd => "padding-inline-end",
            Self::MarginTop => "margin-top",
            Self::MarginLeft => "margin-left",
            Self::MarginRight => "margin-right",
            Self::MarginBottom => "margin-bottom",
            Self::BorderTopLeftRadius => "border-top-left-radius",
            Self::BorderTopRightRadius => "border-top-right-radius",
            Self::BorderBottomLeftRadius => "border-bottom-left-radius",
            Self::BorderBottomRightRadius => "border-bottom-right-radius",
            Self::BorderTopColor => "border-top-color",
            Self::BorderRightColor => "border-right-color",
            Self::BorderLeftColor => "border-left-color",
            Self::BorderBottomColor => "border-bottom-color",
            Self::BorderTopStyle => "border-top-style",
            Self::BorderRightStyle => "border-right-style",
            Self::BorderLeftStyle => "border-left-style",
            Self::BorderBottomStyle => "border-bottom-style",
            Self::BorderTopWidth => "border-top-width",
            Self::BorderRightWidth => "border-right-width",
            Self::BorderLeftWidth => "border-left-width",
            Self::BorderBottomWidth => "border-bottom-width",
            Self::BoxShadowLeft => "-azul-box-shadow-left",
            Self::BoxShadowRight => "-azul-box-shadow-right",
            Self::BoxShadowTop => "-azul-box-shadow-top",
            Self::BoxShadowBottom => "-azul-box-shadow-bottom",
            Self::ScrollbarTrack => "-azul-scrollbar-track",
            Self::ScrollbarThumb => "-azul-scrollbar-thumb",
            Self::ScrollbarButton => "-azul-scrollbar-button",
            Self::ScrollbarCorner => "-azul-scrollbar-corner",
            Self::ScrollbarResizer => "-azul-scrollbar-resizer",
            Self::ScrollbarWidth => "scrollbar-width",
            Self::OverscrollBehaviorX => "overscroll-behavior-x",
            Self::OverscrollBehaviorY => "overscroll-behavior-y",
            Self::ScrollbarColor => "scrollbar-color",
            Self::ScrollbarVisibility => "-azul-scrollbar-visibility",
            Self::ScrollbarFadeDelay => "-azul-scrollbar-fade-delay",
            Self::ScrollbarFadeDuration => "-azul-scrollbar-fade-duration",
            Self::Opacity => "opacity",
            Self::Visibility => "visibility",
            Self::Transform => "transform",
            Self::TransformOrigin => "transform-origin",
            Self::PerspectiveOrigin => "perspective-origin",
            Self::BackfaceVisibility => "backface-visibility",
            Self::AppRegion => "-azul-app-region",
            Self::SpatialNavigationAction => "spatial-navigation-action",
            Self::SpatialNavigationContain => "spatial-navigation-contain",
            Self::SpatialNavigationFunction => "spatial-navigation-function",
            Self::MixBlendMode => "mix-blend-mode",
            Self::Filter => "filter",
            Self::BackdropFilter => "backdrop-filter",
            Self::TextShadow => "text-shadow",
            Self::WhiteSpace => "white-space",
            Self::Hyphens => "hyphens",
            Self::WordBreak => "word-break",
            Self::OverflowWrap => "overflow-wrap",
            Self::LineBreak => "line-break",
            Self::TextOverflow => "text-overflow",
            Self::ObjectFit => "object-fit",
            Self::ObjectPosition => "object-position",
            Self::AspectRatio => "aspect-ratio",
            Self::TextOrientation => "text-orientation",
            Self::TextAlignLast => "text-align-last",
            Self::TextTransform => "text-transform",
            Self::Direction => "direction",
            Self::UserSelect => "user-select",
            Self::TextDecoration => "text-decoration-line",
            Self::BreakBefore => "break-before",
            Self::BreakAfter => "break-after",
            Self::BreakInside => "break-inside",
            Self::Orphans => "orphans",
            Self::Widows => "widows",
            Self::BoxDecorationBreak => "box-decoration-break",
            Self::ColumnCount => "column-count",
            Self::ColumnWidth => "column-width",
            Self::ColumnSpan => "column-span",
            Self::ColumnFill => "column-fill",
            Self::ColumnRuleWidth => "column-rule-width",
            Self::ColumnRuleStyle => "column-rule-style",
            Self::ColumnRuleColor => "column-rule-color",
            Self::OutlineWidth => "outline-width",
            Self::OutlineStyle => "outline-style",
            Self::OutlineColor => "outline-color",
            Self::OutlineOffset => "outline-offset",
            Self::FlowInto => "flow-into",
            Self::FlowFrom => "flow-from",
            Self::WrapThrough => "wrap-through",
            Self::WrapFlow => "wrap-flow",
            Self::RegionFragment => "region-fragment",
            Self::ShapeOutside => "shape-outside",
            Self::ShapeInside => "shape-inside",
            Self::ClipPath => "clip-path",
            Self::ShapeMargin => "shape-margin",
            Self::ShapeImageThreshold => "shape-image-threshold",
            Self::TableLayout => "table-layout",
            Self::BorderCollapse => "border-collapse",
            Self::BorderSpacing => "border-spacing",
            Self::CaptionSide => "caption-side",
            Self::EmptyCells => "empty-cells",
            Self::Content => "content",
            Self::CounterReset => "counter-reset",
            Self::CounterIncrement => "counter-increment",
            Self::ListStyleType => "list-style-type",
            Self::ListStylePosition => "list-style-position",
            Self::StringSet => "string-set",
            Self::Zoom => "zoom",
            Self::BackgroundClip => "background-clip",
            Self::FontVariantNumeric => "font-variant-numeric",
            Self::FontVariantCaps => "font-variant-caps",
            Self::FontFeatureSettings => "font-feature-settings",
            Self::CounterSet => "counter-set",
            Self::Quotes => "quotes",
            Self::BackgroundOrigin => "background-origin",
            Self::BackgroundColor => "background-color",
            Self::FontStretch => "font-stretch",
            Self::FontVariationSettings => "font-variation-settings",
            Self::FontOpticalSizing => "font-optical-sizing",
            Self::FontKerning => "font-kerning",
            Self::TextDecorationStyle => "text-decoration-style",
            Self::TextUnderlineOffset => "text-underline-offset",
            Self::TextUnderlinePosition => "text-underline-position",
            Self::TextDecorationColor => "text-decoration-color",
            Self::TextDecorationThickness => "text-decoration-thickness",
            Self::TextWrap => "text-wrap",
            Self::FontVariantPosition => "font-variant-position",
            Self::TextRendering => "text-rendering",
            Self::FontVariantLigatures => "font-variant-ligatures",
            Self::FontVariantEastAsian => "font-variant-east-asian",
            Self::FontSynthesisWeight => "font-synthesis-weight",
            Self::FontSynthesisStyle => "font-synthesis-style",
            Self::FontSynthesisSmallCaps => "font-synthesis-small-caps",
            Self::FontSynthesisPosition => "font-synthesis-position",
        }
    }

    /// Returns whether the property is one of the three that declare an animation: `animation` (a transition of the
    /// node's own values), `-azul-animation-in` (on mount) and `-azul-animation-out` (on unmount). These are what
    /// "Reduce motion" switches off.
    #[must_use]
    pub const fn is_animation_declaration(&self) -> bool {
        matches!(self, Self::Animation | Self::AnimationIn | Self::AnimationOut)
    }

    /// Returns whether this CSS property is inherited by default during cascading per CSS specs.
    ///
    /// Reference: <https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Cascade/Inheritance>
    // +spec:display-property:b4cf6d - unicode-bidi does not inherit (removed from inheritable set)
    #[must_use]
    pub const fn is_inheritable(&self) -> bool {
        use self::CssPropertyType::{
            BorderCollapse, BorderSpacing, CaptionSide, Cursor, Direction, EmptyCells,
            FontFamily, FontFeatureSettings, FontSize, FontStyle, FontVariantCaps,
            FontVariantNumeric, FontWeight, HangingPunctuation, HyphenationLanguage, Hyphens,
            FontStretch, FontVariationSettings, FontOpticalSizing, FontKerning, TextUnderlineOffset, TextUnderlinePosition, TextWrap, FontVariantPosition, TextRendering, FontVariantLigatures, FontVariantEastAsian, FontSynthesisWeight, FontSynthesisStyle, FontSynthesisSmallCaps, FontSynthesisPosition,
            LetterSpacing, LineBreak, LineHeight, ListStylePosition, ListStyleType, Orphans,
            OverflowWrap, Quotes, TabSize, TextAlign, TextAlignLast, TextColor, TextCombineUpright,
            TextDecoration, TextIndent, TextJustify, TextOrientation, TextTransform, UserSelect,
            Visibility, WhiteSpace, Widows, WordBreak, WordSpacing, WritingMode,
        };
        match self {
            // Font properties
            FontFamily | FontSize | FontWeight | FontStyle | LineHeight | LetterSpacing | WordSpacing | TextIndent |
            FontVariantNumeric | FontVariantCaps | FontFeatureSettings |
            FontStretch | FontVariationSettings | FontOpticalSizing | FontKerning | TextUnderlineOffset | TextUnderlinePosition | TextWrap | FontVariantPosition | TextRendering | FontVariantLigatures | FontVariantEastAsian | FontSynthesisWeight | FontSynthesisStyle | FontSynthesisSmallCaps | FontSynthesisPosition |

            // Generated content: the marks of open-quote and close-quote
            Quotes |

            // Text properties
            TextColor | TextAlign | TextJustify | TextDecoration | WhiteSpace | Direction | Hyphens | TabSize |
            WordBreak | OverflowWrap | LineBreak | TextAlignLast | TextTransform |
            TextOrientation |
            HangingPunctuation | TextCombineUpright | HyphenationLanguage |

            // List properties
            ListStyleType | ListStylePosition |

            // Table properties
            BorderCollapse | BorderSpacing | CaptionSide | EmptyCells |

            // Inherited properties (`cursor` inherits per CSS spec so child text overrides with `cursor: text`).
            Visibility | Cursor | Widows | Orphans |

            // Writing mode
            WritingMode |

            // User interaction
            UserSelect
            => true,

            _ => false,
        }
    }

    #[must_use]
    pub const fn has_compact_encoding(&self) -> bool {
        use self::CssPropertyType::{
            AlignContent, AlignItems, AlignSelf, BorderBottomColor, BorderBottomStyle,
            BorderBottomWidth, BorderCollapse, BorderLeftColor, BorderLeftStyle, BorderLeftWidth,
            BorderRightColor, BorderRightStyle, BorderRightWidth, BorderSpacing, BorderTopColor,
            BorderTopStyle, BorderTopWidth, Bottom, BoxSizing, Clear, ColumnGap, Direction,
            Display, FlexBasis, FlexDirection, FlexGrow, FlexShrink, FlexWrap, Float, FontFamily,
            FontSize, FontStretch, FontStyle, FontWeight, Gap, GridAutoFlow, GridColumn, GridRow,
            Height,
            JustifyContent, JustifyItems, JustifySelf, Left, LetterSpacing, LineHeight,
            MarginBottom, MarginLeft, MarginRight, MarginTop, MaxHeight, MaxWidth, MinHeight,
            MinWidth, OverflowX, OverflowY, PaddingBottom, PaddingLeft, PaddingRight, PaddingTop,
            Position, Right, RowGap, TabSize, TextAlign, TextColor, TextIndent, Top, VerticalAlign,
            Visibility, WhiteSpace, Width, WordSpacing, WritingMode, ZIndex,
        };
        matches!(
            self,
            // Tier 1 enums
            Display | Position | Float | OverflowX | OverflowY | BoxSizing |
            FlexDirection | FlexWrap | JustifyContent | AlignItems | AlignContent |
            WritingMode | Clear | FontWeight | FontStyle | TextAlign |
            Visibility | WhiteSpace | Direction | VerticalAlign | BorderCollapse |
            // Tier 2 dims
            Width | Height | MinWidth | MaxWidth | MinHeight | MaxHeight |
            FlexBasis | FontSize |
            PaddingTop | PaddingRight | PaddingBottom | PaddingLeft |
            MarginTop | MarginRight | MarginBottom | MarginLeft |
            BorderTopWidth | BorderRightWidth | BorderBottomWidth | BorderLeftWidth |
            Top | Right | Bottom | Left |
            FlexGrow | FlexShrink |
            // Tier 2 cold
            ZIndex |
            BorderTopStyle | BorderRightStyle | BorderBottomStyle | BorderLeftStyle |
            BorderTopColor | BorderRightColor | BorderBottomColor | BorderLeftColor |
            BorderSpacing | TabSize |
            // Tier 2b text
            TextColor | FontFamily | LineHeight | LetterSpacing | WordSpacing | TextIndent |
            FontStretch |
            // Grid/flex alignment (tier1 extension)
            AlignSelf | JustifySelf | GridAutoFlow | JustifyItems |
            // Gap (tier2 extension)
            ColumnGap | RowGap | Gap |
            // Grid placement (tier2_cold extension)
            GridColumn | GridRow
        )
    }

    #[must_use]
    pub const fn get_category(&self) -> CssPropertyCategory {
        if self.is_gpu_only_property() {
            CssPropertyCategory::GpuOnly
        } else {
            let is_inheritable = self.is_inheritable();
            let can_trigger_layout = self.can_trigger_relayout();
            match (is_inheritable, can_trigger_layout) {
                (true, true) => CssPropertyCategory::InheritedLayout,
                (true, false) => CssPropertyCategory::InheritedPaint,
                (false, true) => CssPropertyCategory::Layout,
                (false, false) => CssPropertyCategory::Paint,
            }
        }
    }

    /// Returns whether this property can trigger a re-layout (important for incremental layout and
    /// caching layouted DOMs).
    #[must_use]
    pub const fn can_trigger_relayout(&self) -> bool {
        use self::CssPropertyType::{
            Animation, AnimationIn, AnimationOut, AppRegion, BackdropFilter, BackfaceVisibility,
            BackgroundColor, BackgroundContent, BackgroundPosition, BackgroundRepeat, BackgroundSize,
            BorderBottomColor, BorderBottomLeftRadius, BorderBottomRightRadius, BorderBottomStyle,
            BorderLeftColor, BorderLeftStyle, BorderRightColor, BorderRightStyle, BorderTopColor,
            BorderTopLeftRadius, BorderTopRightRadius, BorderTopStyle, BoxDecorationBreak,
            BoxShadowBottom, BoxShadowLeft, BoxShadowRight, BoxShadowTop, Clip, ColumnRuleColor,
            ColumnRuleStyle, Cursor, Filter, MixBlendMode, Opacity, OutlineColor, OutlineOffset,
            OutlineStyle, OutlineWidth, PerspectiveOrigin,
            ScrollbarButton, ScrollbarCorner, ScrollbarResizer, ScrollbarThumb, ScrollbarTrack,
            SpatialNavigationAction, SpatialNavigationContain, SpatialNavigationFunction, TextColor,
            TextShadow, Transform, TransformOrigin,
        };

        // Since the border can be larger than the content,
        // in which case the content needs to be re-layouted, assume true for Border

        // FontFamily, FontSize, LetterSpacing and LineHeight can affect
        // the text layout and therefore the screen layout

        !matches!(
            self,
            TextColor
            | Cursor
            | BackgroundContent
            | BackgroundColor
            | BackgroundPosition
            | BackgroundSize
            | BackgroundRepeat
            | BorderTopLeftRadius
            | BorderTopRightRadius
            | BorderBottomLeftRadius
            | BorderBottomRightRadius
            | BorderTopColor
            | BorderRightColor
            | BorderLeftColor
            | BorderBottomColor
            | BorderTopStyle
            | BorderRightStyle
            | BorderLeftStyle
            | BorderBottomStyle
            | ColumnRuleColor
            | ColumnRuleStyle
            | OutlineColor
            | OutlineStyle
            | OutlineWidth
            | OutlineOffset
            | BoxShadowLeft
            | BoxShadowRight
            | BoxShadowTop
            | BoxShadowBottom
            | BoxDecorationBreak
            | ScrollbarTrack
            | ScrollbarThumb
            | ScrollbarButton
            | ScrollbarCorner
            | ScrollbarResizer
            | Opacity
            | Transform
            | TransformOrigin
            | PerspectiveOrigin
            | BackfaceVisibility
            | MixBlendMode
            | Filter
            | BackdropFilter
            | TextShadow
            | Clip
            // Animation metadata: read by the transition driver at diff time without triggering relayout.
            | Animation
            | AnimationIn
            | AnimationOut
            // Spatial-navigation metadata: configures arrow-key focus without affecting layout or paint.
            | SpatialNavigationAction
            | SpatialNavigationContain
            | SpatialNavigationFunction
        )
    }

    /// Returns whether the property is a GPU property (currently only opacity and transforms)
    #[must_use]
    pub const fn is_gpu_only_property(&self) -> bool {
        match self {
            Self::Opacity |
            Self::Transform /* | CssPropertyType::Color */ => true,
            _ => false
        }
    }

    /// Classifies the incremental [`RelayoutScope`] required when this property changes.
    ///
    /// Set `node_is_ifc_member` to `true` when the node participates in an inline formatting
    /// context so font/text changes trigger `IfcOnly` instead of `None`.
    #[must_use]
    // One classification table over every property type, one arm per scope:
    // splitting it would scatter the table, not shorten it.
    #[allow(clippy::too_many_lines)]
    pub const fn relayout_scope(&self, node_is_ifc_member: bool) -> RelayoutScope {
        use CssPropertyType::{
            AlignmentBaseline, Animation, AnimationIn, AnimationOut, AppRegion, BackdropFilter,
            BackfaceVisibility, BackgroundClip, BackgroundColor, BackgroundContent, BackgroundOrigin,
            BackgroundPosition, BackgroundRepeat, BackgroundSize, BaselineSource, BorderBottomColor, BorderBottomLeftRadius,
            BorderBottomRightRadius, BorderBottomStyle, BorderBottomWidth, BorderLeftColor,
            BorderLeftStyle, BorderLeftWidth, BorderRightColor, BorderRightStyle, BorderRightWidth,
            BorderTopColor, BorderTopLeftRadius, BorderTopRightRadius, BorderTopStyle,
            BorderTopWidth, BoxDecorationBreak, BoxShadowBottom, BoxShadowLeft, BoxShadowRight,
            BoxShadowTop, BoxSizing, CaretAnimationDuration, CaretColor, CaretWidth, Clip,
            ColumnRuleColor, ColumnRuleStyle, Cursor, Direction, DominantBaseline, Filter,
            OutlineColor, OutlineOffset, OutlineStyle, OutlineWidth,
            FontFamily, FontFeatureSettings, FontSize, FontStyle, FontVariantCaps,
            FontVariantNumeric, FontWeight, HangingPunctuation, Height,
            FontStretch, FontVariationSettings, FontOpticalSizing, FontKerning, TextDecorationStyle, TextUnderlineOffset, TextUnderlinePosition, TextDecorationColor, TextDecorationThickness, TextWrap, FontVariantPosition, TextRendering, FontVariantLigatures, FontVariantEastAsian, FontSynthesisWeight, FontSynthesisStyle, FontSynthesisSmallCaps, FontSynthesisPosition,
            HyphenationLanguage, Hyphens, InitialLetter, InitialLetterAlign, InitialLetterWrap,
            LetterSpacing, LineBreak, LineClamp, LineFitEdge, LineHeight, MaxHeight, MaxWidth,
            MinHeight, MinWidth, MixBlendMode, ObjectFit, ObjectPosition, Opacity,
            OverflowClipMargin, OverflowWrap, PaddingBottom, PaddingInlineEnd, PaddingInlineStart,
            PaddingLeft, PaddingRight, PaddingTop, PerspectiveOrigin, ScrollbarButton,
            ScrollbarCorner, ScrollbarGutter, ScrollbarResizer, ScrollbarThumb, ScrollbarTrack,
            ScrollbarVisibility, ScrollbarWidth, SelectionBackgroundColor, SelectionColor,
            SelectionRadius, SpatialNavigationAction, SpatialNavigationContain,
            SpatialNavigationFunction, TabSize, TextAlign,
            TextAlignLast, TextBoxEdge, TextBoxTrim, TextColor, TextCombineUpright, TextDecoration,
            TextIndent, TextJustify, TextOrientation, TextOverflow, TextShadow, Transform,
            TransformOrigin, UnicodeBidi, VerticalAlign, WhiteSpace, Width, WordBreak, WordSpacing,
        };
        match self {
            // Pure paint — never triggers relayout
            TextColor
            | Cursor
            | BackgroundContent
            | BackgroundPosition
            | BackgroundSize
            | BackgroundRepeat
            | BackgroundClip
            | BackgroundOrigin
            | BackgroundColor
            | BorderTopColor
            | BorderRightColor
            | BorderLeftColor
            | BorderBottomColor
            | BorderTopStyle
            | BorderRightStyle
            | BorderLeftStyle
            | BorderBottomStyle
            | BorderTopLeftRadius
            | BorderTopRightRadius
            | BorderBottomLeftRadius
            | BorderBottomRightRadius
            | ColumnRuleColor
            | ColumnRuleStyle
            | OutlineColor
            | OutlineStyle
            | OutlineWidth
            | OutlineOffset
            | BoxShadowLeft
            | BoxShadowRight
            | BoxShadowTop
            | BoxShadowBottom
            | BoxDecorationBreak
            | ScrollbarTrack
            | ScrollbarThumb
            | ScrollbarButton
            | ScrollbarCorner
            | ScrollbarResizer
            | Opacity
            | Transform
            | TransformOrigin
            | PerspectiveOrigin
            | BackfaceVisibility
            | MixBlendMode
            | Filter
            | BackdropFilter
            | TextShadow
            | SelectionBackgroundColor
            | SelectionColor
            | SelectionRadius
            | CaretColor
            | CaretAnimationDuration
            | CaretWidth
            | TextOverflow
            | ObjectFit
            | ObjectPosition
            | Clip
            // Meta-properties describing animations — never layout by
            // themselves (see can_trigger_relayout).
            | Animation
            | AnimationIn
            | AnimationOut
            // Spatial-navigation properties affect focus movement only (neither layout nor paint).
            | SpatialNavigationAction
            | SpatialNavigationContain
            | SpatialNavigationFunction => RelayoutScope::None,

            // Font/text properties — IFC-only if inside inline context,
            // otherwise no layout impact (block with only block children
            // inherits but doesn't directly reflow).
            FontFamily | FontSize | FontWeight | FontStyle | FontVariantNumeric | FontVariantCaps
            | FontFeatureSettings | LetterSpacing | WordSpacing | LineHeight | TextAlign | TextJustify | TextIndent | WhiteSpace | TabSize
            | FontStretch | FontVariationSettings | FontOpticalSizing | FontKerning | TextDecorationStyle | TextUnderlineOffset | TextUnderlinePosition | TextDecorationColor | TextDecorationThickness | TextWrap | FontVariantPosition | TextRendering | FontVariantLigatures | FontVariantEastAsian | FontSynthesisWeight | FontSynthesisStyle | FontSynthesisSmallCaps | FontSynthesisPosition
            | Hyphens | WordBreak | OverflowWrap | LineBreak | TextAlignLast | TextOrientation
            | HyphenationLanguage | TextCombineUpright | TextDecoration | HangingPunctuation
            | InitialLetter | LineClamp | Direction | VerticalAlign | UnicodeBidi | TextBoxTrim
            | TextBoxEdge | DominantBaseline | AlignmentBaseline | BaselineSource
            | LineFitEdge | InitialLetterAlign | InitialLetterWrap => {
                if node_is_ifc_member {
                    RelayoutScope::IfcOnly
                } else {
                    // Block container with only block children: inherited font changes mark children dirty directly.
                    RelayoutScope::None
                }
            }

            // Sizing properties — only this node's size changes.
            // Parent may reposition subsequent siblings but doesn't need
            // full recursive relayout of unaffected subtrees.
            Width | Height | MinWidth | MinHeight | MaxWidth | MaxHeight | PaddingTop
            | PaddingRight | PaddingBottom | PaddingLeft | PaddingInlineStart
            | PaddingInlineEnd | BorderTopWidth | BorderRightWidth | BorderBottomWidth
            | BorderLeftWidth | BoxSizing | ScrollbarWidth | ScrollbarVisibility
            | ScrollbarGutter | OverflowClipMargin => RelayoutScope::SizingOnly,

            // Everything else: display, position, float, margin, flex-*,
            // grid-*, overflow, writing-mode, etc. — full relayout.
            _ => RelayoutScope::Full,
        }
    }
}

// Parsing

#[cfg(feature = "parser")]
/// Master error type that aggregates all possible CSS parsing errors.
#[derive(Clone, PartialEq)]
pub enum CssParsingError<'a> {
    // Shorthand properties
    Border(CssBorderParseError<'a>),
    BorderRadius(CssBorderRadiusParseError<'a>),
    Padding(LayoutPaddingParseError<'a>),
    Margin(LayoutMarginParseError<'a>),
    Overflow(InvalidValueErr<'a>),
    BoxShadow(CssShadowParseError<'a>),

    // Individual properties
    Color(CssColorParseError<'a>),
    PixelValue(CssPixelValueParseError<'a>),
    Percentage(PercentageParseError),
    FontFamily(CssStyleFontFamilyParseError<'a>),
    InvalidValue(InvalidValueErr<'a>),
    FlexGrow(FlexGrowParseError<'a>),
    FlexShrink(FlexShrinkParseError<'a>),
    Background(CssBackgroundParseError<'a>),
    BackgroundPosition(CssBackgroundPositionParseError<'a>),
    Opacity(OpacityParseError<'a>),
    Visibility(StyleVisibilityParseError<'a>),
    LayoutScrollbarWidth(LayoutScrollbarWidthParseError<'a>),
    OverscrollBehavior(OverscrollBehaviorParseError<'a>),
    StyleScrollbarColor(StyleScrollbarColorParseError<'a>),
    ScrollbarVisibilityMode(ScrollbarVisibilityModeParseError<'a>),
    ScrollbarFadeDelay(ScrollbarFadeDelayParseError<'a>),
    ScrollbarFadeDuration(ScrollbarFadeDurationParseError<'a>),
    Transform(CssStyleTransformParseError<'a>),
    TransformOrigin(CssStyleTransformOriginParseError<'a>),
    PerspectiveOrigin(CssStylePerspectiveOriginParseError<'a>),
    Filter(CssStyleFilterParseError<'a>),

    // Text/Style properties
    TextColor(StyleTextColorParseError<'a>),
    FontSize(CssStyleFontSizeParseError<'a>),
    FontWeight(CssFontWeightParseError<'a>),
    FontStyle(CssFontStyleParseError<'a>),
    TextAlign(StyleTextAlignParseError<'a>),
    TextJustify(TextJustifyParseError<'a>),
    VerticalAlign(StyleVerticalAlignParseError<'a>),
    LetterSpacing(StyleLetterSpacingParseError<'a>),
    TextIndent(StyleTextIndentParseError<'a>),
    InitialLetter(StyleInitialLetterParseError<'a>),
    LineClamp(StyleLineClampParseError<'a>),
    HangingPunctuation(StyleHangingPunctuationParseError<'a>),
    TextCombineUpright(StyleTextCombineUprightParseError<'a>),
    UnicodeBidi(StyleUnicodeBidiParseError<'a>),
    TextBoxTrim(StyleTextBoxTrimParseError<'a>),
    TextBoxEdge(StyleTextBoxEdgeParseError<'a>),
    DominantBaseline(StyleDominantBaselineParseError<'a>),
    AlignmentBaseline(StyleAlignmentBaselineParseError<'a>),
    BaselineSource(StyleBaselineSourceParseError<'a>),
    LineFitEdge(StyleLineFitEdgeParseError<'a>),
    InitialLetterAlign(StyleInitialLetterAlignParseError<'a>),
    InitialLetterWrap(StyleInitialLetterWrapParseError<'a>),
    ScrollbarGutter(StyleScrollbarGutterParseError<'a>),
    OverflowClipMargin(StyleOverflowClipMarginParseError<'a>),
    Clip(StyleClipRectParseError<'a>),
    ExclusionMargin(StyleExclusionMarginParseError),
    HyphenationLanguage(StyleHyphenationLanguageParseError),
    LineHeight(StyleLineHeightParseError),
    WordSpacing(StyleWordSpacingParseError<'a>),
    TabSize(StyleTabSizeParseError<'a>),
    WhiteSpace(StyleWhiteSpaceParseError<'a>),
    Hyphens(StyleHyphensParseError<'a>),
    WordBreak(StyleWordBreakParseError<'a>),
    OverflowWrap(StyleOverflowWrapParseError<'a>),
    LineBreak(StyleLineBreakParseError<'a>),
    TextOverflow(StyleTextOverflowParseError<'a>),
    ObjectFit(StyleObjectFitParseError<'a>),
    ObjectPosition(StyleObjectPositionParseError<'a>),
    AspectRatio(StyleAspectRatioParseError<'a>),
    TextOrientation(StyleTextOrientationParseError<'a>),
    TextAlignLast(StyleTextAlignLastParseError<'a>),
    TextTransform(StyleTextTransformParseError<'a>),
    Direction(StyleDirectionParseError<'a>),
    UserSelect(StyleUserSelectParseError<'a>),
    TextDecoration(StyleTextDecorationParseError<'a>),
    Cursor(CursorParseError<'a>),
    CaretColor(CssColorParseError<'a>),
    CaretAnimationDuration(DurationParseError<'a>),
    Animation(crate::props::basic::animation::StyleAnimationParseError<'a>),
    CaretWidth(CssPixelValueParseError<'a>),
    SelectionBackgroundColor(CssColorParseError<'a>),
    SelectionColor(CssColorParseError<'a>),
    SelectionRadius(CssPixelValueParseError<'a>),

    // Layout basic properties
    LayoutDisplay(LayoutDisplayParseError<'a>),
    LayoutFloat(LayoutFloatParseError<'a>),
    LayoutBoxSizing(LayoutBoxSizingParseError<'a>),

    // Layout dimensions
    LayoutWidth(LayoutWidthParseError<'a>),
    LayoutHeight(LayoutHeightParseError<'a>),
    LayoutMinWidth(LayoutMinWidthParseError<'a>),
    LayoutMinHeight(LayoutMinHeightParseError<'a>),
    LayoutMaxWidth(LayoutMaxWidthParseError<'a>),
    LayoutMaxHeight(LayoutMaxHeightParseError<'a>),

    // Layout position
    LayoutPosition(LayoutPositionParseError<'a>),
    LayoutTop(LayoutTopParseError<'a>),
    LayoutRight(LayoutRightParseError<'a>),
    LayoutLeft(LayoutLeftParseError<'a>),
    LayoutInsetBottom(LayoutInsetBottomParseError<'a>),
    LayoutZIndex(LayoutZIndexParseError<'a>),

    // Layout flex
    FlexWrap(FlexWrapParseError<'a>),
    FlexDirection(FlexDirectionParseError<'a>),
    FlexBasis(FlexBasisParseError<'a>),
    JustifyContent(JustifyContentParseError<'a>),
    AlignItems(AlignItemsParseError<'a>),
    AlignContent(AlignContentParseError<'a>),

    // Layout grid
    Grid(GridParseError<'a>),
    GridAutoFlow(GridAutoFlowParseError<'a>),
    JustifySelf(JustifySelfParseError<'a>),
    JustifyItems(JustifyItemsParseError<'a>),
    AlignSelf(AlignSelfParseError<'a>),

    // Layout wrapping
    LayoutWritingMode(LayoutWritingModeParseError<'a>),
    LayoutClear(LayoutClearParseError<'a>),

    // Layout overflow
    LayoutOverflow(LayoutOverflowParseError<'a>),

    // Border radius individual corners
    BorderTopLeftRadius(StyleBorderTopLeftRadiusParseError<'a>),
    BorderTopRightRadius(StyleBorderTopRightRadiusParseError<'a>),
    BorderBottomLeftRadius(StyleBorderBottomLeftRadiusParseError<'a>),
    BorderBottomRightRadius(StyleBorderBottomRightRadiusParseError<'a>),

    // Border style
    BorderStyle(CssBorderStyleParseError<'a>),

    // Effects
    BackfaceVisibility(CssBackfaceVisibilityParseError<'a>),
    AppRegion(CssAppRegionParseError<'a>),
    SpatialNavigationAction(CssSpatialNavigationActionParseError<'a>),
    SpatialNavigationContain(CssSpatialNavigationContainParseError<'a>),
    SpatialNavigationFunction(CssSpatialNavigationFunctionParseError<'a>),
    MixBlendMode(MixBlendModeParseError<'a>),

    // Fragmentation
    PageBreak(PageBreakParseError<'a>),
    BreakInside(BreakInsideParseError<'a>),
    Widows(WidowsParseError<'a>),
    Orphans(OrphansParseError<'a>),
    BoxDecorationBreak(BoxDecorationBreakParseError<'a>),

    // Columns
    ColumnCount(ColumnCountParseError<'a>),
    ColumnWidth(ColumnWidthParseError<'a>),
    ColumnSpan(ColumnSpanParseError<'a>),
    ColumnFill(ColumnFillParseError<'a>),
    ColumnRuleWidth(ColumnRuleWidthParseError<'a>),
    ColumnRuleStyle(ColumnRuleStyleParseError<'a>),
    ColumnRuleColor(ColumnRuleColorParseError<'a>),

    // Flow & Shape
    FlowInto(FlowIntoParseError<'a>),
    FlowFrom(FlowFromParseError<'a>),
    WrapThrough(WrapThroughParseError<'a>),
    WrapFlow(WrapFlowParseError<'a>),
    RegionFragment(RegionFragmentParseError<'a>),
    GenericParseError,

    // Content
    Content, // Simplified errors for now
    Counter,
    ListStyleType(StyleListStyleTypeParseError<'a>),
    ListStylePosition(StyleListStylePositionParseError<'a>),
    StringSet,
    Zoom(ZoomParseError<'a>),
    OutlineWidth(OutlineWidthParseError<'a>),
    OutlineStyle(OutlineStyleParseError<'a>),
    OutlineColor(OutlineColorParseError<'a>),
    OutlineOffset(OutlineOffsetParseError<'a>),
}

#[cfg(feature = "parser")]
/// Owned version of `CssParsingError`.
#[derive(Debug, Clone, PartialEq)]
#[repr(C, u8)]
pub enum CssParsingErrorOwned {
    // Shorthand properties
    Border(CssBorderParseErrorOwned),
    BorderRadius(CssStyleBorderRadiusParseErrorOwned),
    Padding(LayoutPaddingParseErrorOwned),
    Margin(LayoutMarginParseErrorOwned),
    Overflow(InvalidValueErrOwned),
    BoxShadow(CssShadowParseErrorOwned),

    // Individual properties
    Color(CssColorParseErrorOwned),
    PixelValue(CssPixelValueParseErrorOwned),
    Percentage(PercentageParseError),
    FontFamily(CssStyleFontFamilyParseErrorOwned),
    InvalidValue(InvalidValueErrOwned),
    FlexGrow(FlexGrowParseErrorOwned),
    FlexShrink(FlexShrinkParseErrorOwned),
    Background(CssBackgroundParseErrorOwned),
    BackgroundPosition(CssBackgroundPositionParseErrorOwned),
    Opacity(OpacityParseErrorOwned),
    Visibility(StyleVisibilityParseErrorOwned),
    LayoutScrollbarWidth(LayoutScrollbarWidthParseErrorOwned),
    OverscrollBehavior(OverscrollBehaviorParseErrorOwned),
    StyleScrollbarColor(StyleScrollbarColorParseErrorOwned),
    ScrollbarVisibilityMode(ScrollbarVisibilityModeParseErrorOwned),
    ScrollbarFadeDelay(ScrollbarFadeDelayParseErrorOwned),
    ScrollbarFadeDuration(ScrollbarFadeDurationParseErrorOwned),
    Transform(CssStyleTransformParseErrorOwned),
    TransformOrigin(CssStyleTransformOriginParseErrorOwned),
    PerspectiveOrigin(CssStylePerspectiveOriginParseErrorOwned),
    Filter(CssStyleFilterParseErrorOwned),

    // Text/Style properties
    TextColor(StyleTextColorParseErrorOwned),
    FontSize(CssStyleFontSizeParseErrorOwned),
    FontWeight(CssFontWeightParseErrorOwned),
    FontStyle(CssFontStyleParseErrorOwned),
    TextAlign(StyleTextAlignParseErrorOwned),
    TextJustify(TextJustifyParseErrorOwned),
    VerticalAlign(StyleVerticalAlignParseErrorOwned),
    LetterSpacing(StyleLetterSpacingParseErrorOwned),
    TextIndent(StyleTextIndentParseErrorOwned),
    InitialLetter(StyleInitialLetterParseErrorOwned),
    LineClamp(StyleLineClampParseErrorOwned),
    HangingPunctuation(StyleHangingPunctuationParseErrorOwned),
    TextCombineUpright(StyleTextCombineUprightParseErrorOwned),
    UnicodeBidi(StyleUnicodeBidiParseErrorOwned),
    TextBoxTrim(StyleTextBoxTrimParseErrorOwned),
    TextBoxEdge(StyleTextBoxEdgeParseErrorOwned),
    DominantBaseline(StyleDominantBaselineParseErrorOwned),
    AlignmentBaseline(StyleAlignmentBaselineParseErrorOwned),
    BaselineSource(StyleBaselineSourceParseErrorOwned),
    LineFitEdge(StyleLineFitEdgeParseErrorOwned),
    InitialLetterAlign(StyleInitialLetterAlignParseErrorOwned),
    InitialLetterWrap(StyleInitialLetterWrapParseErrorOwned),
    ScrollbarGutter(StyleScrollbarGutterParseErrorOwned),
    OverflowClipMargin(StyleOverflowClipMarginParseErrorOwned),
    Clip(StyleClipRectParseErrorOwned),
    ExclusionMargin(StyleExclusionMarginParseErrorOwned),
    HyphenationLanguage(StyleHyphenationLanguageParseErrorOwned),
    LineHeight(StyleLineHeightParseError),
    WordSpacing(StyleWordSpacingParseErrorOwned),
    TabSize(StyleTabSizeParseErrorOwned),
    WhiteSpace(StyleWhiteSpaceParseErrorOwned),
    Hyphens(StyleHyphensParseErrorOwned),
    WordBreak(StyleWordBreakParseErrorOwned),
    OverflowWrap(StyleOverflowWrapParseErrorOwned),
    LineBreak(StyleLineBreakParseErrorOwned),
    TextOverflow(StyleTextOverflowParseErrorOwned),
    ObjectFit(StyleObjectFitParseErrorOwned),
    ObjectPosition(StyleObjectPositionParseErrorOwned),
    AspectRatio(StyleAspectRatioParseErrorOwned),
    TextOrientation(StyleTextOrientationParseErrorOwned),
    TextAlignLast(StyleTextAlignLastParseErrorOwned),
    TextTransform(StyleTextTransformParseErrorOwned),
    Direction(StyleDirectionParseErrorOwned),
    UserSelect(StyleUserSelectParseErrorOwned),
    TextDecoration(StyleTextDecorationParseErrorOwned),
    Cursor(CursorParseErrorOwned),
    CaretColor(CssColorParseErrorOwned),
    CaretAnimationDuration(DurationParseErrorOwned),
    Animation(crate::props::basic::animation::StyleAnimationParseErrorOwned),
    CaretWidth(CssPixelValueParseErrorOwned),
    SelectionBackgroundColor(CssColorParseErrorOwned),
    SelectionColor(CssColorParseErrorOwned),
    SelectionRadius(CssPixelValueParseErrorOwned),

    // Layout basic properties
    LayoutDisplay(LayoutDisplayParseErrorOwned),
    LayoutFloat(LayoutFloatParseErrorOwned),
    LayoutBoxSizing(LayoutBoxSizingParseErrorOwned),

    // Layout dimensions
    LayoutWidth(LayoutWidthParseErrorOwned),
    LayoutHeight(LayoutHeightParseErrorOwned),
    LayoutMinWidth(LayoutMinWidthParseErrorOwned),
    LayoutMinHeight(LayoutMinHeightParseErrorOwned),
    LayoutMaxWidth(LayoutMaxWidthParseErrorOwned),
    LayoutMaxHeight(LayoutMaxHeightParseErrorOwned),

    // Layout position
    LayoutPosition(LayoutPositionParseErrorOwned),
    LayoutTop(LayoutTopParseErrorOwned),
    LayoutRight(LayoutRightParseErrorOwned),
    LayoutLeft(LayoutLeftParseErrorOwned),
    LayoutInsetBottom(LayoutInsetBottomParseErrorOwned),
    LayoutZIndex(LayoutZIndexParseErrorOwned),

    // Layout flex
    FlexWrap(FlexWrapParseErrorOwned),
    FlexDirection(FlexDirectionParseErrorOwned),
    FlexBasis(FlexBasisParseErrorOwned),
    JustifyContent(JustifyContentParseErrorOwned),
    AlignItems(AlignItemsParseErrorOwned),
    AlignContent(AlignContentParseErrorOwned),

    // Layout grid
    Grid(GridParseErrorOwned),
    GridAutoFlow(GridAutoFlowParseErrorOwned),
    JustifySelf(JustifySelfParseErrorOwned),
    JustifyItems(JustifyItemsParseErrorOwned),
    AlignSelf(AlignSelfParseErrorOwned),

    // Layout wrapping
    LayoutWritingMode(LayoutWritingModeParseErrorOwned),
    LayoutClear(LayoutClearParseErrorOwned),

    // Layout overflow
    LayoutOverflow(LayoutOverflowParseErrorOwned),

    // Border radius individual corners
    BorderTopLeftRadius(StyleBorderTopLeftRadiusParseErrorOwned),
    BorderTopRightRadius(StyleBorderTopRightRadiusParseErrorOwned),
    BorderBottomLeftRadius(StyleBorderBottomLeftRadiusParseErrorOwned),
    BorderBottomRightRadius(StyleBorderBottomRightRadiusParseErrorOwned),

    // Border style
    BorderStyle(CssBorderStyleParseErrorOwned),

    // Effects
    BackfaceVisibility(CssBackfaceVisibilityParseErrorOwned),
    AppRegion(CssAppRegionParseErrorOwned),
    SpatialNavigationAction(CssSpatialNavigationActionParseErrorOwned),
    SpatialNavigationContain(CssSpatialNavigationContainParseErrorOwned),
    SpatialNavigationFunction(CssSpatialNavigationFunctionParseErrorOwned),
    MixBlendMode(MixBlendModeParseErrorOwned),

    // Fragmentation
    PageBreak(PageBreakParseErrorOwned),
    BreakInside(BreakInsideParseErrorOwned),
    Widows(WidowsParseErrorOwned),
    Orphans(OrphansParseErrorOwned),
    BoxDecorationBreak(BoxDecorationBreakParseErrorOwned),

    // Columns
    ColumnCount(ColumnCountParseErrorOwned),
    ColumnWidth(ColumnWidthParseErrorOwned),
    ColumnSpan(ColumnSpanParseErrorOwned),
    ColumnFill(ColumnFillParseErrorOwned),
    ColumnRuleWidth(ColumnRuleWidthParseErrorOwned),
    ColumnRuleStyle(ColumnRuleStyleParseErrorOwned),
    ColumnRuleColor(ColumnRuleColorParseErrorOwned),

    // Flow & Shape
    FlowInto(FlowIntoParseErrorOwned),
    FlowFrom(FlowFromParseErrorOwned),
    WrapThrough(WrapThroughParseErrorOwned),
    WrapFlow(WrapFlowParseErrorOwned),
    RegionFragment(RegionFragmentParseErrorOwned),
    GenericParseError,

    // Content
    Content,
    Counter,
    ListStyleType(StyleListStyleTypeParseErrorOwned),
    ListStylePosition(StyleListStylePositionParseErrorOwned),
    StringSet,
    Zoom(ZoomParseErrorOwned),
    OutlineWidth(OutlineWidthParseErrorOwned),
    OutlineStyle(OutlineStyleParseErrorOwned),
    OutlineColor(OutlineColorParseErrorOwned),
    OutlineOffset(OutlineOffsetParseErrorOwned),
}

// Parsing error implementations

#[cfg(feature = "parser")]
impl_debug_as_display!(CssParsingError<'a>);
#[cfg(feature = "parser")]
impl_display! { CssParsingError<'a>, {
    CaretColor(e) => format!("Invalid caret-color: {}", e),
    CaretAnimationDuration(e) => format!("Invalid caret-animation-duration: {}", e),
    Animation(e) => format!("Invalid animation: {}", e),
    CaretWidth(e) => format!("Invalid -azul-caret-width: {}", e),
    SelectionBackgroundColor(e) => format!("Invalid -azul-selection-background-color: {}", e),
    SelectionColor(e) => format!("Invalid -azul-selection-color: {}", e),
    SelectionRadius(e) => format!("Invalid -azul-selection-radius: {}", e),
    Border(e) => format!("Invalid border property: {}", e),
    BorderRadius(e) => format!("Invalid border-radius: {}", e),
    Padding(e) => format!("Invalid padding property: {}", e),
    Margin(e) => format!("Invalid margin property: {}", e),
    Overflow(e) => format!("Invalid overflow property: \"{}\"", e.0),
    BoxShadow(e) => format!("Invalid shadow property: {}", e),
    Color(e) => format!("Invalid color value: {}", e),
    PixelValue(e) => format!("Invalid pixel value: {}", e),
    Percentage(e) => format!("Invalid percentage value: {}", e),
    FontFamily(e) => format!("Invalid font-family value: {}", e),
    InvalidValue(e) => format!("Invalid value: \"{}\"", e.0),
    FlexGrow(e) => format!("Invalid flex-grow value: {}", e),
    FlexShrink(e) => format!("Invalid flex-shrink value: {}", e),
    Background(e) => format!("Invalid background property: {}", e),
    BackgroundPosition(e) => format!("Invalid background-position: {}", e),
    Opacity(e) => format!("Invalid opacity value: {}", e),
    Visibility(e) => format!("Invalid visibility value: {}", e),
    LayoutScrollbarWidth(e) => format!("Invalid scrollbar-width: {}", e),
    OverscrollBehavior(e) => format!("Invalid overscroll-behavior: {}", e),
    StyleScrollbarColor(e) => format!("Invalid scrollbar-color: {}", e),
    ScrollbarVisibilityMode(e) => format!("Invalid scrollbar-visibility: {}", e),
    ScrollbarFadeDelay(e) => format!("Invalid scrollbar-fade-delay: {}", e),
    ScrollbarFadeDuration(e) => format!("Invalid scrollbar-fade-duration: {}", e),
    Transform(e) => format!("Invalid transform property: {}", e),
    TransformOrigin(e) => format!("Invalid transform-origin: {}", e),
    PerspectiveOrigin(e) => format!("Invalid perspective-origin: {}", e),
    Filter(e) => format!("Invalid filter property: {}", e),
    LayoutWidth(e) => format!("Invalid width value: {}", e),
    LayoutHeight(e) => format!("Invalid height value: {}", e),
    LayoutMinWidth(e) => format!("Invalid min-width value: {}", e),
    LayoutMinHeight(e) => format!("Invalid min-height value: {}", e),
    LayoutMaxWidth(e) => format!("Invalid max-width value: {}", e),
    LayoutMaxHeight(e) => format!("Invalid max-height value: {}", e),
    LayoutPosition(e) => format!("Invalid position value: {}", e),
    LayoutTop(e) => format!("Invalid top value: {}", e),
    LayoutRight(e) => format!("Invalid right value: {}", e),
    LayoutLeft(e) => format!("Invalid left value: {}", e),
    LayoutInsetBottom(e) => format!("Invalid bottom value: {}", e),
    LayoutZIndex(e) => format!("Invalid z-index value: {}", e),
    FlexWrap(e) => format!("Invalid flex-wrap value: {}", e),
    FlexDirection(e) => format!("Invalid flex-direction value: {}", e),
    FlexBasis(e) => format!("Invalid flex-basis value: {}", e),
    JustifyContent(e) => format!("Invalid justify-content value: {}", e),
    AlignItems(e) => format!("Invalid align-items value: {}", e),
    AlignContent(e) => format!("Invalid align-content value: {}", e),
    GridAutoFlow(e) => format!("Invalid grid-auto-flow value: {}", e),
    JustifySelf(e) => format!("Invalid justify-self value: {}", e),
    JustifyItems(e) => format!("Invalid justify-items value: {}", e),
    AlignSelf(e) => format!("Invalid align-self value: {}", e),
    Grid(e) => format!("Invalid grid value: {}", e),
    LayoutWritingMode(e) => format!("Invalid writing-mode value: {}", e),
    LayoutClear(e) => format!("Invalid clear value: {}", e),
    LayoutOverflow(e) => format!("Invalid overflow value: {}", e),
    BorderTopLeftRadius(e) => format!("Invalid border-top-left-radius: {}", e),
    BorderTopRightRadius(e) => format!("Invalid border-top-right-radius: {}", e),
    BorderBottomLeftRadius(e) => format!("Invalid border-bottom-left-radius: {}", e),
    BorderBottomRightRadius(e) => format!("Invalid border-bottom-right-radius: {}", e),
    BorderStyle(e) => format!("Invalid border style: {}", e),
    BackfaceVisibility(e) => format!("Invalid backface-visibility: {}", e),
    AppRegion(e) => format!("Invalid app-region: {}", e),
    SpatialNavigationAction(e) => format!("Invalid spatial-navigation-action: {}", e),
    SpatialNavigationContain(e) => format!("Invalid spatial-navigation-contain: {}", e),
    SpatialNavigationFunction(e) => format!("Invalid spatial-navigation-function: {}", e),
    MixBlendMode(e) => format!("Invalid mix-blend-mode: {}", e),
    TextColor(e) => format!("Invalid text color: {}", e),
    FontSize(e) => format!("Invalid font-size: {}", e),
    FontWeight(e) => format!("Invalid font-weight: {}", e),
    FontStyle(e) => format!("Invalid font-style: {}", e),
    TextAlign(e) => format!("Invalid text-align: {}", e),
    TextJustify(e) => format!("Invalid text-justify: {}", e),
    VerticalAlign(e) => format!("Invalid vertical-align: {}", e),
    LetterSpacing(e) => format!("Invalid letter-spacing: {}", e),
    TextIndent(e) => format!("Invalid text-indent: {}", e),
    InitialLetter(e) => format!("Invalid initial-letter: {}", e),
    LineClamp(e) => format!("Invalid line-clamp: {}", e),
    HangingPunctuation(e) => format!("Invalid hanging-punctuation: {}", e),
    TextCombineUpright(e) => format!("Invalid text-combine-upright: {}", e),
    UnicodeBidi(e) => format!("Invalid unicode-bidi: {}", e),
    TextBoxTrim(e) => format!("Invalid text-box-trim: {}", e),
    TextBoxEdge(e) => format!("Invalid text-box-edge: {}", e),
    DominantBaseline(e) => format!("Invalid dominant-baseline: {}", e),
    AlignmentBaseline(e) => format!("Invalid alignment-baseline: {}", e),
    BaselineSource(e) => format!("Invalid baseline-source: {}", e),
    LineFitEdge(e) => format!("Invalid line-fit-edge: {}", e),
    InitialLetterAlign(e) => format!("Invalid initial-letter-align: {}", e),
    InitialLetterWrap(e) => format!("Invalid initial-letter-wrap: {}", e),
    ScrollbarGutter(e) => format!("Invalid scrollbar-gutter: {}", e),
    OverflowClipMargin(e) => format!("Invalid overflow-clip-margin: {}", e),
    Clip(e) => format!("Invalid clip: {}", e),
    ExclusionMargin(e) => format!("Invalid -azul-exclusion-margin: {}", e),
    HyphenationLanguage(e) => format!("Invalid -azul-hyphenation-language: {}", e),
    LineHeight(e) => format!("Invalid line-height: {}", e),
    WordSpacing(e) => format!("Invalid word-spacing: {}", e),
    TabSize(e) => format!("Invalid tab-size: {}", e),
    WhiteSpace(e) => format!("Invalid white-space: {}", e),
    Hyphens(e) => format!("Invalid hyphens: {}", e),
    WordBreak(e) => format!("Invalid word-break: {}", e),
    OverflowWrap(e) => format!("Invalid overflow-wrap: {}", e),
    LineBreak(e) => format!("Invalid line-break: {}", e),
    TextOverflow(e) => format!("Invalid text-overflow: {}", e),
    ObjectFit(e) => format!("Invalid object-fit: {}", e),
    ObjectPosition(e) => format!("Invalid object-position: {}", e),
    AspectRatio(e) => format!("Invalid aspect-ratio: {}", e),
    TextOrientation(e) => format!("Invalid text-orientation: {}", e),
    TextAlignLast(e) => format!("Invalid text-align-last: {}", e),
    TextTransform(e) => format!("Invalid text-transform: {}", e),
    Direction(e) => format!("Invalid direction: {}", e),
    UserSelect(e) => format!("Invalid user-select: {}", e),
    TextDecoration(e) => format!("Invalid text-decoration: {}", e),
    Cursor(e) => format!("Invalid cursor: {}", e),
    LayoutDisplay(e) => format!("Invalid display: {}", e),
    LayoutFloat(e) => format!("Invalid float: {}", e),
    LayoutBoxSizing(e) => format!("Invalid box-sizing: {}", e),
    PageBreak(e) => format!("Invalid break property: {}", e),
    BreakInside(e) => format!("Invalid break-inside property: {}", e),
    Widows(e) => format!("Invalid widows property: {}", e),
    Orphans(e) => format!("Invalid orphans property: {}", e),
    BoxDecorationBreak(e) => format!("Invalid box-decoration-break property: {}", e),
    ColumnCount(e) => format!("Invalid column-count: {}", e),
    ColumnWidth(e) => format!("Invalid column-width: {}", e),
    ColumnSpan(e) => format!("Invalid column-span: {}", e),
    ColumnFill(e) => format!("Invalid column-fill: {}", e),
    ColumnRuleWidth(e) => format!("Invalid column-rule-width: {}", e),
    ColumnRuleStyle(e) => format!("Invalid column-rule-style: {}", e),
    ColumnRuleColor(e) => format!("Invalid column-rule-color: {}", e),
    OutlineWidth(e) => format!("Invalid outline-width: {}", e),
    OutlineStyle(e) => format!("Invalid outline-style: {}", e),
    OutlineColor(e) => format!("Invalid outline-color: {}", e),
    OutlineOffset(e) => format!("Invalid outline-offset: {}", e),
    FlowInto(e) => format!("Invalid flow-into: {}", e),
    FlowFrom(e) => format!("Invalid flow-from: {}", e),
    WrapThrough(e) => format!("Invalid wrap-through: {}", e),
    WrapFlow(e) => format!("Invalid wrap-flow: {}", e),
    RegionFragment(e) => format!("Invalid region-fragment: {}", e),
    GenericParseError => "Failed to parse value",
    Content => "Failed to parse content property",
    Counter => "Failed to parse counter property",
    ListStyleType(e) => format!("Invalid list-style-type: {}", e),
    ListStylePosition(e) => format!("Invalid list-style-position: {}", e),
    StringSet => "Failed to parse string-set property",
    Zoom(e) => format!("Invalid zoom: {}", e),
}}

// From impls for CssParsingError
#[cfg(feature = "parser")]
impl_from!(
    DurationParseError<'a>,
    CssParsingError::CaretAnimationDuration
);
#[cfg(feature = "parser")]
impl<'a> From<crate::props::basic::animation::StyleAnimationParseError<'a>>
    for CssParsingError<'a>
{
    fn from(e: crate::props::basic::animation::StyleAnimationParseError<'a>) -> Self {
        CssParsingError::Animation(e)
    }
}
#[cfg(feature = "parser")]
impl_from!(CssBorderParseError<'a>, CssParsingError::Border);
#[cfg(feature = "parser")]
impl_from!(CssBorderRadiusParseError<'a>, CssParsingError::BorderRadius);
#[cfg(feature = "parser")]
impl_from!(LayoutPaddingParseError<'a>, CssParsingError::Padding);
#[cfg(feature = "parser")]
impl_from!(LayoutMarginParseError<'a>, CssParsingError::Margin);
#[cfg(feature = "parser")]
impl_from!(CssShadowParseError<'a>, CssParsingError::BoxShadow);
#[cfg(feature = "parser")]
impl_from!(CssColorParseError<'a>, CssParsingError::Color);
#[cfg(feature = "parser")]
impl_from!(CssPixelValueParseError<'a>, CssParsingError::PixelValue);
#[cfg(feature = "parser")]
impl_from!(
    CssStyleFontFamilyParseError<'a>,
    CssParsingError::FontFamily
);
#[cfg(feature = "parser")]
impl_from!(CssFontWeightParseError<'a>, CssParsingError::FontWeight);
#[cfg(feature = "parser")]
impl_from!(CssFontStyleParseError<'a>, CssParsingError::FontStyle);
#[cfg(feature = "parser")]
impl_from!(
    StyleInitialLetterParseError<'a>,
    CssParsingError::InitialLetter
);
#[cfg(feature = "parser")]
impl_from!(StyleLineClampParseError<'a>, CssParsingError::LineClamp);
#[cfg(feature = "parser")]
impl_from!(
    StyleHangingPunctuationParseError<'a>,
    CssParsingError::HangingPunctuation
);
#[cfg(feature = "parser")]
impl_from!(
    StyleTextCombineUprightParseError<'a>,
    CssParsingError::TextCombineUpright
);
#[cfg(feature = "parser")]
impl_from!(StyleUnicodeBidiParseError<'a>, CssParsingError::UnicodeBidi);
#[cfg(feature = "parser")]
impl_from!(StyleTextBoxTrimParseError<'a>, CssParsingError::TextBoxTrim);
#[cfg(feature = "parser")]
impl_from!(StyleTextBoxEdgeParseError<'a>, CssParsingError::TextBoxEdge);
#[cfg(feature = "parser")]
impl_from!(
    StyleDominantBaselineParseError<'a>,
    CssParsingError::DominantBaseline
);
#[cfg(feature = "parser")]
impl_from!(
    StyleAlignmentBaselineParseError<'a>,
    CssParsingError::AlignmentBaseline
);
#[cfg(feature = "parser")]
impl_from!(
    StyleBaselineSourceParseError<'a>,
    CssParsingError::BaselineSource
);
#[cfg(feature = "parser")]
impl_from!(StyleLineFitEdgeParseError<'a>, CssParsingError::LineFitEdge);
#[cfg(feature = "parser")]
impl_from!(
    StyleInitialLetterAlignParseError<'a>,
    CssParsingError::InitialLetterAlign
);
#[cfg(feature = "parser")]
impl_from!(
    StyleInitialLetterWrapParseError<'a>,
    CssParsingError::InitialLetterWrap
);
#[cfg(feature = "parser")]
impl_from!(
    StyleScrollbarGutterParseError<'a>,
    CssParsingError::ScrollbarGutter
);
#[cfg(feature = "parser")]
impl_from!(
    StyleOverflowClipMarginParseError<'a>,
    CssParsingError::OverflowClipMargin
);
#[cfg(feature = "parser")]
impl_from!(StyleClipRectParseError<'a>, CssParsingError::Clip);

// Manual From implementation for StyleExclusionMarginParseError (no lifetime)
#[cfg(feature = "parser")]
impl From<StyleExclusionMarginParseError> for CssParsingError<'_> {
    fn from(e: StyleExclusionMarginParseError) -> Self {
        CssParsingError::ExclusionMargin(e)
    }
}

// Manual From implementation for StyleHyphenationLanguageParseError (no lifetime)
#[cfg(feature = "parser")]
impl From<StyleHyphenationLanguageParseError> for CssParsingError<'_> {
    fn from(e: StyleHyphenationLanguageParseError) -> Self {
        CssParsingError::HyphenationLanguage(e)
    }
}
#[cfg(feature = "parser")]
impl_from!(FlexGrowParseError<'a>, CssParsingError::FlexGrow);
#[cfg(feature = "parser")]
impl_from!(FlexShrinkParseError<'a>, CssParsingError::FlexShrink);
#[cfg(feature = "parser")]
impl_from!(CssBackgroundParseError<'a>, CssParsingError::Background);
#[cfg(feature = "parser")]
impl_from!(
    CssBackgroundPositionParseError<'a>,
    CssParsingError::BackgroundPosition
);
#[cfg(feature = "parser")]
impl_from!(OpacityParseError<'a>, CssParsingError::Opacity);
#[cfg(feature = "parser")]
impl_from!(StyleVisibilityParseError<'a>, CssParsingError::Visibility);
#[cfg(feature = "parser")]
impl_from!(
    LayoutScrollbarWidthParseError<'a>,
    CssParsingError::LayoutScrollbarWidth
);
#[cfg(feature = "parser")]
impl_from!(
    StyleScrollbarColorParseError<'a>,
    CssParsingError::StyleScrollbarColor
);
#[cfg(feature = "parser")]
impl_from!(
    OverscrollBehaviorParseError<'a>,
    CssParsingError::OverscrollBehavior
);
#[cfg(feature = "parser")]
impl_from!(
    ScrollbarVisibilityModeParseError<'a>,
    CssParsingError::ScrollbarVisibilityMode
);
#[cfg(feature = "parser")]
impl_from!(
    ScrollbarFadeDelayParseError<'a>,
    CssParsingError::ScrollbarFadeDelay
);
#[cfg(feature = "parser")]
impl_from!(
    ScrollbarFadeDurationParseError<'a>,
    CssParsingError::ScrollbarFadeDuration
);
#[cfg(feature = "parser")]
impl_from!(CssStyleTransformParseError<'a>, CssParsingError::Transform);
#[cfg(feature = "parser")]
impl_from!(
    CssStyleTransformOriginParseError<'a>,
    CssParsingError::TransformOrigin
);
#[cfg(feature = "parser")]
impl_from!(
    CssStylePerspectiveOriginParseError<'a>,
    CssParsingError::PerspectiveOrigin
);
#[cfg(feature = "parser")]
impl_from!(CssStyleFilterParseError<'a>, CssParsingError::Filter);

// Layout dimensions
#[cfg(feature = "parser")]
impl_from!(LayoutWidthParseError<'a>, CssParsingError::LayoutWidth);
#[cfg(feature = "parser")]
impl_from!(LayoutHeightParseError<'a>, CssParsingError::LayoutHeight);
#[cfg(feature = "parser")]
impl_from!(
    LayoutMinWidthParseError<'a>,
    CssParsingError::LayoutMinWidth
);
#[cfg(feature = "parser")]
impl_from!(
    LayoutMinHeightParseError<'a>,
    CssParsingError::LayoutMinHeight
);
#[cfg(feature = "parser")]
impl_from!(
    LayoutMaxWidthParseError<'a>,
    CssParsingError::LayoutMaxWidth
);
#[cfg(feature = "parser")]
impl_from!(
    LayoutMaxHeightParseError<'a>,
    CssParsingError::LayoutMaxHeight
);

// Layout position
#[cfg(feature = "parser")]
impl_from!(
    LayoutPositionParseError<'a>,
    CssParsingError::LayoutPosition
);
#[cfg(feature = "parser")]
impl_from!(LayoutTopParseError<'a>, CssParsingError::LayoutTop);
#[cfg(feature = "parser")]
impl_from!(LayoutRightParseError<'a>, CssParsingError::LayoutRight);
#[cfg(feature = "parser")]
impl_from!(LayoutLeftParseError<'a>, CssParsingError::LayoutLeft);
#[cfg(feature = "parser")]
impl_from!(
    LayoutInsetBottomParseError<'a>,
    CssParsingError::LayoutInsetBottom
);
#[cfg(feature = "parser")]
impl_from!(LayoutZIndexParseError<'a>, CssParsingError::LayoutZIndex);

// Layout flex
#[cfg(feature = "parser")]
impl_from!(FlexWrapParseError<'a>, CssParsingError::FlexWrap);
#[cfg(feature = "parser")]
impl_from!(FlexDirectionParseError<'a>, CssParsingError::FlexDirection);
#[cfg(feature = "parser")]
impl_from!(FlexBasisParseError<'a>, CssParsingError::FlexBasis);
#[cfg(feature = "parser")]
impl_from!(
    JustifyContentParseError<'a>,
    CssParsingError::JustifyContent
);
#[cfg(feature = "parser")]
impl_from!(AlignItemsParseError<'a>, CssParsingError::AlignItems);
#[cfg(feature = "parser")]
impl_from!(AlignContentParseError<'a>, CssParsingError::AlignContent);

// Layout grid
#[cfg(feature = "parser")]
impl_from!(GridParseError<'a>, CssParsingError::Grid);
#[cfg(feature = "parser")]
impl_from!(GridAutoFlowParseError<'a>, CssParsingError::GridAutoFlow);
#[cfg(feature = "parser")]
impl_from!(JustifySelfParseError<'a>, CssParsingError::JustifySelf);
#[cfg(feature = "parser")]
impl_from!(JustifyItemsParseError<'a>, CssParsingError::JustifyItems);
// pixel value impl_from already exists earlier; avoid duplicate impl
// impl_from!(CssPixelValueParseError<'a>, CssParsingError::PixelValue);
#[cfg(feature = "parser")]
impl_from!(AlignSelfParseError<'a>, CssParsingError::AlignSelf);

// Layout wrapping
#[cfg(feature = "parser")]
impl_from!(
    LayoutWritingModeParseError<'a>,
    CssParsingError::LayoutWritingMode
);
#[cfg(feature = "parser")]
impl_from!(LayoutClearParseError<'a>, CssParsingError::LayoutClear);

// Layout overflow
#[cfg(feature = "parser")]
impl_from!(
    LayoutOverflowParseError<'a>,
    CssParsingError::LayoutOverflow
);

// Border radius individual corners
#[cfg(feature = "parser")]
impl_from!(
    StyleBorderTopLeftRadiusParseError<'a>,
    CssParsingError::BorderTopLeftRadius
);
#[cfg(feature = "parser")]
impl_from!(
    StyleBorderTopRightRadiusParseError<'a>,
    CssParsingError::BorderTopRightRadius
);
#[cfg(feature = "parser")]
impl_from!(
    StyleBorderBottomLeftRadiusParseError<'a>,
    CssParsingError::BorderBottomLeftRadius
);
#[cfg(feature = "parser")]
impl_from!(
    StyleBorderBottomRightRadiusParseError<'a>,
    CssParsingError::BorderBottomRightRadius
);

// Border style
#[cfg(feature = "parser")]
impl_from!(CssBorderStyleParseError<'a>, CssParsingError::BorderStyle);

// Effects
#[cfg(feature = "parser")]
impl_from!(
    CssBackfaceVisibilityParseError<'a>,
    CssParsingError::BackfaceVisibility
);
#[cfg(feature = "parser")]
impl_from!(CssAppRegionParseError<'a>, CssParsingError::AppRegion);
#[cfg(feature = "parser")]
impl_from!(
    CssSpatialNavigationActionParseError<'a>,
    CssParsingError::SpatialNavigationAction
);
#[cfg(feature = "parser")]
impl_from!(
    CssSpatialNavigationContainParseError<'a>,
    CssParsingError::SpatialNavigationContain
);
#[cfg(feature = "parser")]
impl_from!(
    CssSpatialNavigationFunctionParseError<'a>,
    CssParsingError::SpatialNavigationFunction
);
#[cfg(feature = "parser")]
impl_from!(MixBlendModeParseError<'a>, CssParsingError::MixBlendMode);

// Text/Style properties
#[cfg(feature = "parser")]
impl_from!(StyleTextColorParseError<'a>, CssParsingError::TextColor);
#[cfg(feature = "parser")]
impl_from!(CssStyleFontSizeParseError<'a>, CssParsingError::FontSize);
#[cfg(feature = "parser")]
impl_from!(StyleTextAlignParseError<'a>, CssParsingError::TextAlign);
#[cfg(feature = "parser")]
impl_from!(TextJustifyParseError<'a>, CssParsingError::TextJustify);
#[cfg(feature = "parser")]
impl_from!(
    StyleLetterSpacingParseError<'a>,
    CssParsingError::LetterSpacing
);
#[cfg(feature = "parser")]
impl_from!(StyleWordSpacingParseError<'a>, CssParsingError::WordSpacing);
#[cfg(feature = "parser")]
impl_from!(StyleTabSizeParseError<'a>, CssParsingError::TabSize);
#[cfg(feature = "parser")]
impl_from!(StyleWhiteSpaceParseError<'a>, CssParsingError::WhiteSpace);
#[cfg(feature = "parser")]
impl_from!(StyleHyphensParseError<'a>, CssParsingError::Hyphens);
#[cfg(feature = "parser")]
impl_from!(StyleWordBreakParseError<'a>, CssParsingError::WordBreak);
#[cfg(feature = "parser")]
impl_from!(
    StyleOverflowWrapParseError<'a>,
    CssParsingError::OverflowWrap
);
#[cfg(feature = "parser")]
impl_from!(StyleLineBreakParseError<'a>, CssParsingError::LineBreak);
#[cfg(feature = "parser")]
impl_from!(
    StyleTextOverflowParseError<'a>,
    CssParsingError::TextOverflow
);
#[cfg(feature = "parser")]
impl_from!(StyleObjectFitParseError<'a>, CssParsingError::ObjectFit);
#[cfg(feature = "parser")]
impl_from!(
    StyleObjectPositionParseError<'a>,
    CssParsingError::ObjectPosition
);
#[cfg(feature = "parser")]
impl_from!(StyleAspectRatioParseError<'a>, CssParsingError::AspectRatio);
#[cfg(feature = "parser")]
impl_from!(
    StyleTextOrientationParseError<'a>,
    CssParsingError::TextOrientation
);
#[cfg(feature = "parser")]
impl_from!(
    StyleTextAlignLastParseError<'a>,
    CssParsingError::TextAlignLast
);
#[cfg(feature = "parser")]
impl_from!(
    StyleTextTransformParseError<'a>,
    CssParsingError::TextTransform
);
#[cfg(feature = "parser")]
impl_from!(StyleDirectionParseError<'a>, CssParsingError::Direction);
#[cfg(feature = "parser")]
impl_from!(StyleUserSelectParseError<'a>, CssParsingError::UserSelect);
#[cfg(feature = "parser")]
impl_from!(
    StyleTextDecorationParseError<'a>,
    CssParsingError::TextDecoration
);
#[cfg(feature = "parser")]
impl_from!(CursorParseError<'a>, CssParsingError::Cursor);

// Layout basic properties
#[cfg(feature = "parser")]
impl_from!(LayoutDisplayParseError<'a>, CssParsingError::LayoutDisplay);
#[cfg(feature = "parser")]
impl_from!(LayoutFloatParseError<'a>, CssParsingError::LayoutFloat);
#[cfg(feature = "parser")]
impl_from!(
    LayoutBoxSizingParseError<'a>,
    CssParsingError::LayoutBoxSizing
);

// DTP properties
#[cfg(feature = "parser")]
impl_from!(PageBreakParseError<'a>, CssParsingError::PageBreak);
#[cfg(feature = "parser")]
impl_from!(BreakInsideParseError<'a>, CssParsingError::BreakInside);
#[cfg(feature = "parser")]
impl_from!(WidowsParseError<'a>, CssParsingError::Widows);
#[cfg(feature = "parser")]
impl_from!(OrphansParseError<'a>, CssParsingError::Orphans);
#[cfg(feature = "parser")]
impl_from!(
    BoxDecorationBreakParseError<'a>,
    CssParsingError::BoxDecorationBreak
);
#[cfg(feature = "parser")]
impl_from!(ColumnCountParseError<'a>, CssParsingError::ColumnCount);
#[cfg(feature = "parser")]
impl_from!(ColumnWidthParseError<'a>, CssParsingError::ColumnWidth);
#[cfg(feature = "parser")]
impl_from!(ColumnSpanParseError<'a>, CssParsingError::ColumnSpan);
#[cfg(feature = "parser")]
impl_from!(ColumnFillParseError<'a>, CssParsingError::ColumnFill);
#[cfg(feature = "parser")]
impl_from!(
    ColumnRuleWidthParseError<'a>,
    CssParsingError::ColumnRuleWidth
);
#[cfg(feature = "parser")]
impl_from!(
    ColumnRuleStyleParseError<'a>,
    CssParsingError::ColumnRuleStyle
);
#[cfg(feature = "parser")]
impl_from!(
    ColumnRuleColorParseError<'a>,
    CssParsingError::ColumnRuleColor
);
#[cfg(feature = "parser")]
impl_from!(
    OutlineWidthParseError<'a>,
    CssParsingError::OutlineWidth
);
#[cfg(feature = "parser")]
impl_from!(
    OutlineStyleParseError<'a>,
    CssParsingError::OutlineStyle
);
#[cfg(feature = "parser")]
impl_from!(
    OutlineColorParseError<'a>,
    CssParsingError::OutlineColor
);
#[cfg(feature = "parser")]
impl_from!(
    OutlineOffsetParseError<'a>,
    CssParsingError::OutlineOffset
);
#[cfg(feature = "parser")]
impl_from!(FlowIntoParseError<'a>, CssParsingError::FlowInto);
#[cfg(feature = "parser")]
impl_from!(FlowFromParseError<'a>, CssParsingError::FlowFrom);
#[cfg(feature = "parser")]
impl_from!(WrapThroughParseError<'a>, CssParsingError::WrapThrough);
#[cfg(feature = "parser")]
impl_from!(WrapFlowParseError<'a>, CssParsingError::WrapFlow);
#[cfg(feature = "parser")]
impl_from!(RegionFragmentParseError<'a>, CssParsingError::RegionFragment);

#[cfg(feature = "parser")]
impl<'a> From<InvalidValueErr<'a>> for CssParsingError<'a> {
    fn from(e: InvalidValueErr<'a>) -> Self {
        CssParsingError::InvalidValue(e)
    }
}

#[cfg(feature = "parser")]
impl From<PercentageParseError> for CssParsingError<'_> {
    fn from(e: PercentageParseError) -> Self {
        CssParsingError::Percentage(e)
    }
}

#[cfg(feature = "parser")]
impl From<StyleLineHeightParseError> for CssParsingError<'_> {
    fn from(e: StyleLineHeightParseError) -> Self {
        CssParsingError::LineHeight(e)
    }
}

#[cfg(feature = "parser")]
impl<'a> From<StyleTextIndentParseError<'a>> for CssParsingError<'a> {
    fn from(e: StyleTextIndentParseError<'a>) -> Self {
        CssParsingError::TextIndent(e)
    }
}

#[cfg(feature = "parser")]
impl<'a> From<StyleVerticalAlignParseError<'a>> for CssParsingError<'a> {
    fn from(e: StyleVerticalAlignParseError<'a>) -> Self {
        CssParsingError::VerticalAlign(e)
    }
}

#[cfg(feature = "parser")]
impl CssParsingError<'_> {
    #[allow(clippy::too_many_lines)]
    // large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
    // property/variant)
    #[must_use]
    pub fn to_contained(&self) -> CssParsingErrorOwned {
        match self {
            CssParsingError::CaretColor(e) => CssParsingErrorOwned::CaretColor(e.to_contained()),
            CssParsingError::CaretWidth(e) => CssParsingErrorOwned::CaretWidth(e.to_contained()),
            CssParsingError::CaretAnimationDuration(e) => {
                CssParsingErrorOwned::CaretAnimationDuration(e.to_contained())
            }
            CssParsingError::Animation(e) => CssParsingErrorOwned::Animation(e.to_contained()),
            CssParsingError::SelectionBackgroundColor(e) => {
                CssParsingErrorOwned::SelectionBackgroundColor(e.to_contained())
            }
            CssParsingError::SelectionColor(e) => {
                CssParsingErrorOwned::SelectionColor(e.to_contained())
            }
            CssParsingError::SelectionRadius(e) => {
                CssParsingErrorOwned::SelectionRadius(e.to_contained())
            }
            CssParsingError::Border(e) => CssParsingErrorOwned::Border(e.to_contained().into()),
            CssParsingError::BorderRadius(e) => {
                CssParsingErrorOwned::BorderRadius(e.to_contained().into())
            }
            CssParsingError::Padding(e) => CssParsingErrorOwned::Padding(e.to_contained()),
            CssParsingError::Margin(e) => CssParsingErrorOwned::Margin(e.to_contained()),
            CssParsingError::Overflow(e) => CssParsingErrorOwned::Overflow(e.to_contained()),
            CssParsingError::BoxShadow(e) => CssParsingErrorOwned::BoxShadow(e.to_contained()),
            CssParsingError::Color(e) => CssParsingErrorOwned::Color(e.to_contained()),
            CssParsingError::PixelValue(e) => CssParsingErrorOwned::PixelValue(e.to_contained()),
            CssParsingError::Percentage(e) => CssParsingErrorOwned::Percentage(e.clone()),
            CssParsingError::FontFamily(e) => CssParsingErrorOwned::FontFamily(e.to_contained()),
            CssParsingError::InvalidValue(e) => {
                CssParsingErrorOwned::InvalidValue(e.to_contained())
            }
            CssParsingError::FlexGrow(e) => CssParsingErrorOwned::FlexGrow(e.to_contained()),
            CssParsingError::FlexShrink(e) => CssParsingErrorOwned::FlexShrink(e.to_contained()),
            CssParsingError::Background(e) => CssParsingErrorOwned::Background(e.to_contained()),
            CssParsingError::BackgroundPosition(e) => {
                CssParsingErrorOwned::BackgroundPosition(e.to_contained())
            }
            CssParsingError::GridAutoFlow(e) => {
                CssParsingErrorOwned::GridAutoFlow(e.to_contained())
            }
            CssParsingError::JustifySelf(e) => CssParsingErrorOwned::JustifySelf(e.to_contained()),
            CssParsingError::JustifyItems(e) => {
                CssParsingErrorOwned::JustifyItems(e.to_contained())
            }
            CssParsingError::AlignSelf(e) => CssParsingErrorOwned::AlignSelf(e.to_contained()),
            CssParsingError::Opacity(e) => CssParsingErrorOwned::Opacity(e.to_contained()),
            CssParsingError::Visibility(e) => CssParsingErrorOwned::Visibility(e.to_contained()),
            CssParsingError::OverscrollBehavior(e) => {
                CssParsingErrorOwned::OverscrollBehavior(e.to_contained())
            }
            CssParsingError::LayoutScrollbarWidth(e) => {
                CssParsingErrorOwned::LayoutScrollbarWidth(e.to_contained())
            }
            CssParsingError::StyleScrollbarColor(e) => {
                CssParsingErrorOwned::StyleScrollbarColor(e.to_contained())
            }
            CssParsingError::ScrollbarVisibilityMode(e) => {
                CssParsingErrorOwned::ScrollbarVisibilityMode(e.to_contained())
            }
            CssParsingError::ScrollbarFadeDelay(e) => {
                CssParsingErrorOwned::ScrollbarFadeDelay(e.to_contained())
            }
            CssParsingError::ScrollbarFadeDuration(e) => {
                CssParsingErrorOwned::ScrollbarFadeDuration(e.to_contained())
            }
            CssParsingError::Transform(e) => CssParsingErrorOwned::Transform(e.to_contained()),
            CssParsingError::TransformOrigin(e) => {
                CssParsingErrorOwned::TransformOrigin(e.to_contained())
            }
            CssParsingError::PerspectiveOrigin(e) => {
                CssParsingErrorOwned::PerspectiveOrigin(e.to_contained())
            }
            CssParsingError::Filter(e) => CssParsingErrorOwned::Filter(e.to_contained()),
            CssParsingError::LayoutWidth(e) => CssParsingErrorOwned::LayoutWidth(e.to_contained()),
            CssParsingError::LayoutHeight(e) => {
                CssParsingErrorOwned::LayoutHeight(e.to_contained())
            }
            CssParsingError::LayoutMinWidth(e) => {
                CssParsingErrorOwned::LayoutMinWidth(e.to_contained())
            }
            CssParsingError::LayoutMinHeight(e) => {
                CssParsingErrorOwned::LayoutMinHeight(e.to_contained())
            }
            CssParsingError::LayoutMaxWidth(e) => {
                CssParsingErrorOwned::LayoutMaxWidth(e.to_contained())
            }
            CssParsingError::LayoutMaxHeight(e) => {
                CssParsingErrorOwned::LayoutMaxHeight(e.to_contained())
            }
            CssParsingError::LayoutPosition(e) => {
                CssParsingErrorOwned::LayoutPosition(e.to_contained())
            }
            CssParsingError::LayoutTop(e) => CssParsingErrorOwned::LayoutTop(e.to_contained()),
            CssParsingError::LayoutRight(e) => CssParsingErrorOwned::LayoutRight(e.to_contained()),
            CssParsingError::LayoutLeft(e) => CssParsingErrorOwned::LayoutLeft(e.to_contained()),
            CssParsingError::LayoutInsetBottom(e) => {
                CssParsingErrorOwned::LayoutInsetBottom(e.to_contained())
            }
            CssParsingError::LayoutZIndex(e) => {
                CssParsingErrorOwned::LayoutZIndex(e.to_contained())
            }
            CssParsingError::FlexWrap(e) => CssParsingErrorOwned::FlexWrap(e.to_contained()),
            CssParsingError::FlexDirection(e) => {
                CssParsingErrorOwned::FlexDirection(e.to_contained())
            }
            CssParsingError::FlexBasis(e) => CssParsingErrorOwned::FlexBasis(e.to_contained()),
            CssParsingError::JustifyContent(e) => {
                CssParsingErrorOwned::JustifyContent(e.to_contained())
            }
            CssParsingError::AlignItems(e) => CssParsingErrorOwned::AlignItems(e.to_contained()),
            CssParsingError::AlignContent(e) => {
                CssParsingErrorOwned::AlignContent(e.to_contained())
            }
            CssParsingError::Grid(e) => CssParsingErrorOwned::Grid(e.to_contained()),
            CssParsingError::LayoutWritingMode(e) => {
                CssParsingErrorOwned::LayoutWritingMode(e.to_contained())
            }
            CssParsingError::LayoutClear(e) => CssParsingErrorOwned::LayoutClear(e.to_contained()),
            CssParsingError::LayoutOverflow(e) => {
                CssParsingErrorOwned::LayoutOverflow(e.to_contained())
            }
            CssParsingError::BorderTopLeftRadius(e) => {
                CssParsingErrorOwned::BorderTopLeftRadius(e.to_contained())
            }
            CssParsingError::BorderTopRightRadius(e) => {
                CssParsingErrorOwned::BorderTopRightRadius(e.to_contained())
            }
            CssParsingError::BorderBottomLeftRadius(e) => {
                CssParsingErrorOwned::BorderBottomLeftRadius(e.to_contained())
            }
            CssParsingError::BorderBottomRightRadius(e) => {
                CssParsingErrorOwned::BorderBottomRightRadius(e.to_contained())
            }
            CssParsingError::BorderStyle(e) => CssParsingErrorOwned::BorderStyle(e.to_contained()),
            CssParsingError::AppRegion(e) => CssParsingErrorOwned::AppRegion(e.to_contained()),
            CssParsingError::SpatialNavigationAction(e) => {
                CssParsingErrorOwned::SpatialNavigationAction(e.to_contained())
            }
            CssParsingError::SpatialNavigationContain(e) => {
                CssParsingErrorOwned::SpatialNavigationContain(e.to_contained())
            }
            CssParsingError::SpatialNavigationFunction(e) => {
                CssParsingErrorOwned::SpatialNavigationFunction(e.to_contained())
            }
            CssParsingError::BackfaceVisibility(e) => {
                CssParsingErrorOwned::BackfaceVisibility(e.to_contained())
            }
            CssParsingError::MixBlendMode(e) => {
                CssParsingErrorOwned::MixBlendMode(e.to_contained())
            }
            CssParsingError::TextColor(e) => CssParsingErrorOwned::TextColor(e.to_contained()),
            CssParsingError::FontSize(e) => CssParsingErrorOwned::FontSize(e.to_contained()),
            CssParsingError::TextAlign(e) => CssParsingErrorOwned::TextAlign(e.to_contained()),
            CssParsingError::TextJustify(e) => CssParsingErrorOwned::TextJustify(e.to_owned()),
            CssParsingError::VerticalAlign(e) => {
                CssParsingErrorOwned::VerticalAlign(e.to_contained())
            }
            CssParsingError::LetterSpacing(e) => {
                CssParsingErrorOwned::LetterSpacing(e.to_contained())
            }
            CssParsingError::TextIndent(e) => CssParsingErrorOwned::TextIndent(e.to_contained()),
            CssParsingError::InitialLetter(e) => {
                CssParsingErrorOwned::InitialLetter(e.to_contained())
            }
            CssParsingError::LineClamp(e) => CssParsingErrorOwned::LineClamp(e.to_contained()),
            CssParsingError::HangingPunctuation(e) => {
                CssParsingErrorOwned::HangingPunctuation(e.to_contained())
            }
            CssParsingError::TextCombineUpright(e) => {
                CssParsingErrorOwned::TextCombineUpright(e.to_contained())
            }
            CssParsingError::UnicodeBidi(e) => CssParsingErrorOwned::UnicodeBidi(e.to_contained()),
            CssParsingError::TextBoxTrim(e) => CssParsingErrorOwned::TextBoxTrim(e.to_contained()),
            CssParsingError::TextBoxEdge(e) => CssParsingErrorOwned::TextBoxEdge(e.to_contained()),
            CssParsingError::DominantBaseline(e) => {
                CssParsingErrorOwned::DominantBaseline(e.to_contained())
            }
            CssParsingError::AlignmentBaseline(e) => {
                CssParsingErrorOwned::AlignmentBaseline(e.to_contained())
            }
            CssParsingError::BaselineSource(e) => {
                CssParsingErrorOwned::BaselineSource(e.to_contained())
            }
            CssParsingError::LineFitEdge(e) => CssParsingErrorOwned::LineFitEdge(e.to_contained()),
            CssParsingError::InitialLetterAlign(e) => {
                CssParsingErrorOwned::InitialLetterAlign(e.to_contained())
            }
            CssParsingError::InitialLetterWrap(e) => {
                CssParsingErrorOwned::InitialLetterWrap(e.to_contained())
            }
            CssParsingError::ScrollbarGutter(e) => {
                CssParsingErrorOwned::ScrollbarGutter(e.to_contained())
            }
            CssParsingError::OverflowClipMargin(e) => {
                CssParsingErrorOwned::OverflowClipMargin(e.to_contained())
            }
            CssParsingError::Clip(e) => CssParsingErrorOwned::Clip(e.to_contained()),
            CssParsingError::ExclusionMargin(e) => {
                CssParsingErrorOwned::ExclusionMargin(e.to_contained())
            }
            CssParsingError::HyphenationLanguage(e) => {
                CssParsingErrorOwned::HyphenationLanguage(e.to_contained())
            }
            CssParsingError::LineHeight(e) => CssParsingErrorOwned::LineHeight(e.clone()),
            CssParsingError::WordSpacing(e) => CssParsingErrorOwned::WordSpacing(e.to_contained()),
            CssParsingError::TabSize(e) => CssParsingErrorOwned::TabSize(e.to_contained()),
            CssParsingError::WhiteSpace(e) => CssParsingErrorOwned::WhiteSpace(e.to_contained()),
            CssParsingError::Hyphens(e) => CssParsingErrorOwned::Hyphens(e.to_contained()),
            CssParsingError::WordBreak(e) => CssParsingErrorOwned::WordBreak(e.to_contained()),
            CssParsingError::OverflowWrap(e) => {
                CssParsingErrorOwned::OverflowWrap(e.to_contained())
            }
            CssParsingError::LineBreak(e) => CssParsingErrorOwned::LineBreak(e.to_contained()),
            CssParsingError::TextOverflow(e) => {
                CssParsingErrorOwned::TextOverflow(e.to_contained())
            }
            CssParsingError::ObjectFit(e) => CssParsingErrorOwned::ObjectFit(e.to_contained()),
            CssParsingError::ObjectPosition(e) => {
                CssParsingErrorOwned::ObjectPosition(e.to_contained())
            }
            CssParsingError::AspectRatio(e) => CssParsingErrorOwned::AspectRatio(e.to_contained()),
            CssParsingError::TextOrientation(e) => {
                CssParsingErrorOwned::TextOrientation(e.to_contained())
            }
            CssParsingError::TextAlignLast(e) => {
                CssParsingErrorOwned::TextAlignLast(e.to_contained())
            }
            CssParsingError::TextTransform(e) => {
                CssParsingErrorOwned::TextTransform(e.to_contained())
            }
            CssParsingError::Direction(e) => CssParsingErrorOwned::Direction(e.to_contained()),
            CssParsingError::UserSelect(e) => CssParsingErrorOwned::UserSelect(e.to_contained()),
            CssParsingError::TextDecoration(e) => {
                CssParsingErrorOwned::TextDecoration(e.to_contained())
            }
            CssParsingError::Cursor(e) => CssParsingErrorOwned::Cursor(e.to_contained()),
            CssParsingError::LayoutDisplay(e) => {
                CssParsingErrorOwned::LayoutDisplay(e.to_contained())
            }
            CssParsingError::LayoutFloat(e) => CssParsingErrorOwned::LayoutFloat(e.to_contained()),
            CssParsingError::LayoutBoxSizing(e) => {
                CssParsingErrorOwned::LayoutBoxSizing(e.to_contained())
            }
            // DTP properties...
            CssParsingError::PageBreak(e) => CssParsingErrorOwned::PageBreak(e.to_contained()),
            CssParsingError::BreakInside(e) => CssParsingErrorOwned::BreakInside(e.to_contained()),
            CssParsingError::Widows(e) => CssParsingErrorOwned::Widows(e.to_contained()),
            CssParsingError::Orphans(e) => CssParsingErrorOwned::Orphans(e.to_contained()),
            CssParsingError::BoxDecorationBreak(e) => {
                CssParsingErrorOwned::BoxDecorationBreak(e.to_contained())
            }
            CssParsingError::ColumnCount(e) => CssParsingErrorOwned::ColumnCount(e.to_contained()),
            CssParsingError::ColumnWidth(e) => CssParsingErrorOwned::ColumnWidth(e.to_contained()),
            CssParsingError::ColumnSpan(e) => CssParsingErrorOwned::ColumnSpan(e.to_contained()),
            CssParsingError::ColumnFill(e) => CssParsingErrorOwned::ColumnFill(e.to_contained()),
            CssParsingError::ColumnRuleWidth(e) => {
                CssParsingErrorOwned::ColumnRuleWidth(e.to_contained())
            }
            CssParsingError::ColumnRuleStyle(e) => {
                CssParsingErrorOwned::ColumnRuleStyle(e.to_contained())
            }
            CssParsingError::ColumnRuleColor(e) => {
                CssParsingErrorOwned::ColumnRuleColor(e.to_contained())
            }
            CssParsingError::OutlineWidth(e) => {
                CssParsingErrorOwned::OutlineWidth(e.to_contained())
            }
            CssParsingError::OutlineStyle(e) => {
                CssParsingErrorOwned::OutlineStyle(e.to_contained())
            }
            CssParsingError::OutlineColor(e) => {
                CssParsingErrorOwned::OutlineColor(e.to_contained())
            }
            CssParsingError::OutlineOffset(e) => {
                CssParsingErrorOwned::OutlineOffset(e.to_contained())
            }
            CssParsingError::FlowInto(e) => CssParsingErrorOwned::FlowInto(e.to_contained()),
            CssParsingError::FlowFrom(e) => CssParsingErrorOwned::FlowFrom(e.to_contained()),
            CssParsingError::WrapThrough(e) => CssParsingErrorOwned::WrapThrough(e.to_contained()),
            CssParsingError::WrapFlow(e) => CssParsingErrorOwned::WrapFlow(e.to_contained()),
            CssParsingError::RegionFragment(e) => {
                CssParsingErrorOwned::RegionFragment(e.to_contained())
            }
            CssParsingError::GenericParseError => CssParsingErrorOwned::GenericParseError,
            CssParsingError::Content => CssParsingErrorOwned::Content,
            CssParsingError::Counter => CssParsingErrorOwned::Counter,
            CssParsingError::ListStyleType(e) => {
                CssParsingErrorOwned::ListStyleType(e.to_contained())
            }
            CssParsingError::ListStylePosition(e) => {
                CssParsingErrorOwned::ListStylePosition(e.to_contained())
            }
            CssParsingError::StringSet => CssParsingErrorOwned::StringSet,
            CssParsingError::Zoom(e) => CssParsingErrorOwned::Zoom(e.to_contained()),
            CssParsingError::FontWeight(e) => CssParsingErrorOwned::FontWeight(e.to_contained()),
            CssParsingError::FontStyle(e) => CssParsingErrorOwned::FontStyle(e.to_contained()),
        }
    }
}

#[cfg(feature = "parser")]
impl CssParsingErrorOwned {
    #[allow(clippy::too_many_lines)]
    // large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
    // property/variant)
    #[must_use]
    pub fn to_shared(&self) -> CssParsingError<'_> {
        match self {
            Self::CaretColor(e) => CssParsingError::CaretColor(e.to_shared()),
            Self::CaretWidth(e) => CssParsingError::CaretWidth(e.to_shared()),
            Self::CaretAnimationDuration(e) => {
                CssParsingError::CaretAnimationDuration(e.to_shared())
            }
            Self::Animation(e) => CssParsingError::Animation(e.to_shared()),
            Self::SelectionBackgroundColor(e) => {
                CssParsingError::SelectionBackgroundColor(e.to_shared())
            }
            Self::SelectionColor(e) => CssParsingError::SelectionColor(e.to_shared()),
            Self::SelectionRadius(e) => CssParsingError::SelectionRadius(e.to_shared()),
            Self::Border(e) => CssParsingError::Border(e.inner.to_shared()),
            Self::BorderRadius(e) => CssParsingError::BorderRadius(e.inner.to_shared()),
            Self::Padding(e) => CssParsingError::Padding(e.to_shared()),
            Self::Margin(e) => CssParsingError::Margin(e.to_shared()),
            Self::Overflow(e) => CssParsingError::Overflow(e.to_shared()),
            Self::BoxShadow(e) => CssParsingError::BoxShadow(e.to_shared()),
            Self::Color(e) => CssParsingError::Color(e.to_shared()),
            Self::PixelValue(e) => CssParsingError::PixelValue(e.to_shared()),
            Self::Percentage(e) => CssParsingError::Percentage(e.clone()),
            Self::FontFamily(e) => CssParsingError::FontFamily(e.to_shared()),
            Self::InvalidValue(e) => CssParsingError::InvalidValue(e.to_shared()),
            Self::FlexGrow(e) => CssParsingError::FlexGrow(e.to_shared()),
            Self::FlexShrink(e) => CssParsingError::FlexShrink(e.to_shared()),
            Self::Background(e) => CssParsingError::Background(e.to_shared()),
            Self::BackgroundPosition(e) => CssParsingError::BackgroundPosition(e.to_shared()),
            Self::Opacity(e) => CssParsingError::Opacity(e.to_shared()),
            Self::Visibility(e) => CssParsingError::Visibility(e.to_shared()),
            Self::OverscrollBehavior(e) => CssParsingError::OverscrollBehavior(e.to_shared()),
            Self::LayoutScrollbarWidth(e) => CssParsingError::LayoutScrollbarWidth(e.to_shared()),
            Self::StyleScrollbarColor(e) => CssParsingError::StyleScrollbarColor(e.to_shared()),
            Self::ScrollbarVisibilityMode(e) => {
                CssParsingError::ScrollbarVisibilityMode(e.to_shared())
            }
            Self::ScrollbarFadeDelay(e) => CssParsingError::ScrollbarFadeDelay(e.to_shared()),
            Self::ScrollbarFadeDuration(e) => CssParsingError::ScrollbarFadeDuration(e.to_shared()),
            Self::Transform(e) => CssParsingError::Transform(e.to_shared()),
            Self::TransformOrigin(e) => CssParsingError::TransformOrigin(e.to_shared()),
            Self::PerspectiveOrigin(e) => CssParsingError::PerspectiveOrigin(e.to_shared()),
            Self::Filter(e) => CssParsingError::Filter(e.to_shared()),
            Self::LayoutWidth(e) => CssParsingError::LayoutWidth(e.to_shared()),
            Self::LayoutHeight(e) => CssParsingError::LayoutHeight(e.to_shared()),
            Self::LayoutMinWidth(e) => CssParsingError::LayoutMinWidth(e.to_shared()),
            Self::LayoutMinHeight(e) => CssParsingError::LayoutMinHeight(e.to_shared()),
            Self::LayoutMaxWidth(e) => CssParsingError::LayoutMaxWidth(e.to_shared()),
            Self::LayoutMaxHeight(e) => CssParsingError::LayoutMaxHeight(e.to_shared()),
            Self::LayoutPosition(e) => CssParsingError::LayoutPosition(e.to_shared()),
            Self::LayoutTop(e) => CssParsingError::LayoutTop(e.to_shared()),
            Self::LayoutRight(e) => CssParsingError::LayoutRight(e.to_shared()),
            Self::LayoutLeft(e) => CssParsingError::LayoutLeft(e.to_shared()),
            Self::LayoutInsetBottom(e) => CssParsingError::LayoutInsetBottom(e.to_shared()),
            Self::LayoutZIndex(e) => CssParsingError::LayoutZIndex(e.to_shared()),
            Self::FlexWrap(e) => CssParsingError::FlexWrap(e.to_shared()),
            Self::FlexDirection(e) => CssParsingError::FlexDirection(e.to_shared()),
            Self::FlexBasis(e) => CssParsingError::FlexBasis(e.to_shared()),
            Self::JustifyContent(e) => CssParsingError::JustifyContent(e.to_shared()),
            Self::AlignItems(e) => CssParsingError::AlignItems(e.to_shared()),
            Self::AlignContent(e) => CssParsingError::AlignContent(e.to_shared()),
            Self::Grid(e) => CssParsingError::Grid(e.to_shared()),
            Self::GridAutoFlow(e) => CssParsingError::GridAutoFlow(e.to_shared()),
            Self::JustifySelf(e) => CssParsingError::JustifySelf(e.to_shared()),
            Self::JustifyItems(e) => CssParsingError::JustifyItems(e.to_shared()),
            Self::AlignSelf(e) => CssParsingError::AlignSelf(e.to_shared()),
            Self::LayoutWritingMode(e) => CssParsingError::LayoutWritingMode(e.to_shared()),
            Self::LayoutClear(e) => CssParsingError::LayoutClear(e.to_shared()),
            Self::LayoutOverflow(e) => CssParsingError::LayoutOverflow(e.to_shared()),
            Self::BorderTopLeftRadius(e) => CssParsingError::BorderTopLeftRadius(e.to_shared()),
            Self::BorderTopRightRadius(e) => CssParsingError::BorderTopRightRadius(e.to_shared()),
            Self::BorderBottomLeftRadius(e) => {
                CssParsingError::BorderBottomLeftRadius(e.to_shared())
            }
            Self::BorderBottomRightRadius(e) => {
                CssParsingError::BorderBottomRightRadius(e.to_shared())
            }
            Self::BorderStyle(e) => CssParsingError::BorderStyle(e.to_shared()),
            Self::AppRegion(e) => CssParsingError::AppRegion(e.to_shared()),
            Self::SpatialNavigationAction(e) => {
                CssParsingError::SpatialNavigationAction(e.to_shared())
            }
            Self::SpatialNavigationContain(e) => {
                CssParsingError::SpatialNavigationContain(e.to_shared())
            }
            Self::SpatialNavigationFunction(e) => {
                CssParsingError::SpatialNavigationFunction(e.to_shared())
            }
            Self::BackfaceVisibility(e) => CssParsingError::BackfaceVisibility(e.to_shared()),
            Self::MixBlendMode(e) => CssParsingError::MixBlendMode(e.to_shared()),
            Self::TextColor(e) => CssParsingError::TextColor(e.to_shared()),
            Self::FontSize(e) => CssParsingError::FontSize(e.to_shared()),
            Self::TextAlign(e) => CssParsingError::TextAlign(e.to_shared()),
            Self::TextJustify(e) => CssParsingError::TextJustify(e.to_borrowed()),
            Self::LetterSpacing(e) => CssParsingError::LetterSpacing(e.to_shared()),
            Self::TextIndent(e) => CssParsingError::TextIndent(e.to_shared()),
            Self::InitialLetter(e) => CssParsingError::InitialLetter(e.to_shared()),
            Self::LineClamp(e) => CssParsingError::LineClamp(e.to_shared()),
            Self::HangingPunctuation(e) => CssParsingError::HangingPunctuation(e.to_shared()),
            Self::TextCombineUpright(e) => CssParsingError::TextCombineUpright(e.to_shared()),
            Self::UnicodeBidi(e) => CssParsingError::UnicodeBidi(e.to_shared()),
            Self::TextBoxTrim(e) => CssParsingError::TextBoxTrim(e.to_shared()),
            Self::TextBoxEdge(e) => CssParsingError::TextBoxEdge(e.to_shared()),
            Self::DominantBaseline(e) => CssParsingError::DominantBaseline(e.to_shared()),
            Self::AlignmentBaseline(e) => CssParsingError::AlignmentBaseline(e.to_shared()),
            Self::BaselineSource(e) => CssParsingError::BaselineSource(e.to_shared()),
            Self::LineFitEdge(e) => CssParsingError::LineFitEdge(e.to_shared()),
            Self::InitialLetterAlign(e) => CssParsingError::InitialLetterAlign(e.to_shared()),
            Self::InitialLetterWrap(e) => CssParsingError::InitialLetterWrap(e.to_shared()),
            Self::ScrollbarGutter(e) => CssParsingError::ScrollbarGutter(e.to_shared()),
            Self::OverflowClipMargin(e) => CssParsingError::OverflowClipMargin(e.to_shared()),
            Self::Clip(e) => CssParsingError::Clip(e.to_shared()),
            Self::ExclusionMargin(e) => CssParsingError::ExclusionMargin(e.to_shared()),
            Self::HyphenationLanguage(e) => CssParsingError::HyphenationLanguage(e.to_shared()),
            Self::LineHeight(e) => CssParsingError::LineHeight(e.clone()),
            Self::WordSpacing(e) => CssParsingError::WordSpacing(e.to_shared()),
            Self::TabSize(e) => CssParsingError::TabSize(e.to_shared()),
            Self::WhiteSpace(e) => CssParsingError::WhiteSpace(e.to_shared()),
            Self::Hyphens(e) => CssParsingError::Hyphens(e.to_shared()),
            Self::WordBreak(e) => CssParsingError::WordBreak(e.to_shared()),
            Self::OverflowWrap(e) => CssParsingError::OverflowWrap(e.to_shared()),
            Self::LineBreak(e) => CssParsingError::LineBreak(e.to_shared()),
            Self::TextOverflow(e) => CssParsingError::TextOverflow(e.to_shared()),
            Self::ObjectFit(e) => CssParsingError::ObjectFit(e.to_shared()),
            Self::ObjectPosition(e) => CssParsingError::ObjectPosition(e.to_shared()),
            Self::AspectRatio(e) => CssParsingError::AspectRatio(e.to_shared()),
            Self::TextOrientation(e) => CssParsingError::TextOrientation(e.to_shared()),
            Self::TextAlignLast(e) => CssParsingError::TextAlignLast(e.to_shared()),
            Self::TextTransform(e) => CssParsingError::TextTransform(e.to_shared()),
            Self::Direction(e) => CssParsingError::Direction(e.to_shared()),
            Self::UserSelect(e) => CssParsingError::UserSelect(e.to_shared()),
            Self::TextDecoration(e) => CssParsingError::TextDecoration(e.to_shared()),
            Self::Cursor(e) => CssParsingError::Cursor(e.to_shared()),
            Self::LayoutDisplay(e) => CssParsingError::LayoutDisplay(e.to_shared()),
            Self::LayoutFloat(e) => CssParsingError::LayoutFloat(e.to_shared()),
            Self::LayoutBoxSizing(e) => CssParsingError::LayoutBoxSizing(e.to_shared()),
            // DTP properties...
            Self::PageBreak(e) => CssParsingError::PageBreak(e.to_shared()),
            Self::BreakInside(e) => CssParsingError::BreakInside(e.to_shared()),
            Self::Widows(e) => CssParsingError::Widows(e.to_shared()),
            Self::Orphans(e) => CssParsingError::Orphans(e.to_shared()),
            Self::BoxDecorationBreak(e) => CssParsingError::BoxDecorationBreak(e.to_shared()),
            Self::ColumnCount(e) => CssParsingError::ColumnCount(e.to_shared()),
            Self::ColumnWidth(e) => CssParsingError::ColumnWidth(e.to_shared()),
            Self::ColumnSpan(e) => CssParsingError::ColumnSpan(e.to_shared()),
            Self::ColumnFill(e) => CssParsingError::ColumnFill(e.to_shared()),
            Self::ColumnRuleWidth(e) => CssParsingError::ColumnRuleWidth(e.to_shared()),
            Self::ColumnRuleStyle(e) => CssParsingError::ColumnRuleStyle(e.to_shared()),
            Self::ColumnRuleColor(e) => CssParsingError::ColumnRuleColor(e.to_shared()),
            Self::OutlineWidth(e) => CssParsingError::OutlineWidth(e.to_shared()),
            Self::OutlineStyle(e) => CssParsingError::OutlineStyle(e.to_shared()),
            Self::OutlineColor(e) => CssParsingError::OutlineColor(e.to_shared()),
            Self::OutlineOffset(e) => CssParsingError::OutlineOffset(e.to_shared()),
            Self::FlowInto(e) => CssParsingError::FlowInto(e.to_shared()),
            Self::FlowFrom(e) => CssParsingError::FlowFrom(e.to_shared()),
            Self::WrapThrough(e) => CssParsingError::WrapThrough(e.to_shared()),
            Self::WrapFlow(e) => CssParsingError::WrapFlow(e.to_shared()),
            Self::RegionFragment(e) => CssParsingError::RegionFragment(e.to_shared()),
            Self::GenericParseError => CssParsingError::GenericParseError,
            Self::Content => CssParsingError::Content,
            Self::Counter => CssParsingError::Counter,
            Self::ListStyleType(e) => CssParsingError::ListStyleType(e.to_shared()),
            Self::ListStylePosition(e) => CssParsingError::ListStylePosition(e.to_shared()),
            Self::StringSet => CssParsingError::StringSet,
            Self::Zoom(e) => CssParsingError::Zoom(e.to_shared()),
            Self::FontWeight(e) => CssParsingError::FontWeight(e.to_shared()),
            Self::FontStyle(e) => CssParsingError::FontStyle(e.to_shared()),
            Self::VerticalAlign(e) => CssParsingError::VerticalAlign(e.to_shared()),
        }
    }
}

/// Whether `key` is the colour of one side of a border (`border-top-color` and its three siblings),
/// or the colour of the outline: the properties whose initial value is `currentcolor`.
#[cfg(feature = "parser")]
const fn is_border_side_color(key: CssPropertyType) -> bool {
    matches!(
        key,
        CssPropertyType::BorderTopColor
            | CssPropertyType::BorderRightColor
            | CssPropertyType::BorderBottomColor
            | CssPropertyType::BorderLeftColor
            | CssPropertyType::OutlineColor
    )
}

/// Returns whether bare `auto` belongs to `key`'s grammar as [`CssProperty::auto`].
///
/// Excludes properties whose typed parser handles `auto` directly (and properties without `auto`
/// in their grammar, which must reject it so invalid declarations are dropped).
#[cfg(feature = "parser")]
const fn grammar_accepts_bare_auto(key: CssPropertyType) -> bool {
    use self::CssPropertyType as T;
    matches!(
        key,
        // Box sizes and insets: `auto` is the initial value.
        T::Width
            | T::Height
            | T::MinWidth
            | T::MinHeight
            | T::Top
            | T::Right
            | T::Bottom
            | T::Left
            | T::MarginTop
            | T::MarginRight
            | T::MarginBottom
            | T::MarginLeft
            | T::ZIndex
            // Flex / grid / box alignment.
            | T::FlexBasis
            | T::AlignSelf
            | T::JustifySelf
            | T::GridTemplateColumns // `auto` is a one-track <track-list>
            | T::GridTemplateRows
            | T::GridAutoColumns
            | T::GridAutoRows
            | T::GridColumn
            | T::GridRow
            // Multi-column, fragmentation, tables.
            | T::ColumnCount
            | T::ColumnWidth
            | T::ColumnFill
            | T::BreakBefore
            | T::BreakAfter
            | T::BreakInside
            | T::TableLayout
            // Text and inline layout.
            | T::TextJustify
            | T::TextBoxEdge
            | T::TextDecoration // the shorthand's `text-decoration-thickness: auto`
            | T::DominantBaseline
            | T::BaselineSource
            | T::InitialLetterAlign
            | T::CaretColor
            // UI, scrolling, clipping, shapes.
            | T::Cursor
            | T::BackgroundSize
            | T::ScrollbarGutter
            | T::ScrollbarWidth
            | T::ScrollbarColor
            | T::ScrollbarVisibility
            | T::Clip
            | T::ShapeInside
            | T::SpatialNavigationAction
            | T::SpatialNavigationContain
    )
}

#[cfg(feature = "parser")]
#[allow(clippy::too_many_lines)]
// large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
// property/variant)
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `css-property` value.
pub fn parse_css_property(
    key: CssPropertyType,
    value: &str,
) -> Result<CssProperty, CssParsingError<'_>> {
    use crate::props::style::{
        parse_selection_background_color, parse_selection_color, parse_selection_radius,
    };

    let value = value.trim();

    // For properties where "auto" or "none" is a valid typed value (not just the generic CSS
    // keyword), we must NOT intercept them here. Let the specific parser handle them.
    let has_typed_auto = matches!(
        key,
        CssPropertyType::Hyphens |      // hyphens: auto means StyleHyphens::Auto
        CssPropertyType::LineBreak |    // line-break: auto means StyleLineBreak::Auto
        CssPropertyType::TextAlignLast | // text-align-last: auto means StyleTextAlignLast::Auto
        CssPropertyType::OverflowX |
        CssPropertyType::OverflowY |
        CssPropertyType::OverflowBlock |
        CssPropertyType::OverflowInline |
        CssPropertyType::UserSelect | // user-select: auto is a typed value
        // `overscroll-behavior: auto | none` are typed variants, not CSS-wide keywords.
        CssPropertyType::OverscrollBehaviorX |
        CssPropertyType::OverscrollBehaviorY |
        // scrollbar-width: auto / none / thin are the three typed values
        // (LayoutScrollbarWidth::{Auto, None, Thin}); see the none list below.
        CssPropertyType::ScrollbarWidth |
        // font-optical-sizing, font-kerning and the font-synthesis-* longhands
        // have `auto` in their grammar: the typed value, not the generic keyword.
        CssPropertyType::FontOpticalSizing |
        CssPropertyType::FontKerning |
        CssPropertyType::TextRendering |
        CssPropertyType::TextUnderlineOffset |
        CssPropertyType::TextUnderlinePosition |
        CssPropertyType::TextDecorationThickness |
        CssPropertyType::FontSynthesisWeight |
        CssPropertyType::FontSynthesisStyle |
        CssPropertyType::FontSynthesisSmallCaps |
        CssPropertyType::FontSynthesisPosition |
        CssPropertyType::AspectRatio // aspect-ratio: auto means StyleAspectRatio::Auto
    );

    let has_typed_none = matches!(
        key,
        CssPropertyType::Hyphens |      // hyphens: none means StyleHyphens::None
        CssPropertyType::Display |      // display: none means LayoutDisplay::None
        CssPropertyType::UserSelect |
        CssPropertyType::Float |        // float: none means LayoutFloat::None
        CssPropertyType::TextDecoration | // text-decoration: none is a typed value
        CssPropertyType::OverscrollBehaviorX | // see the auto list above
        CssPropertyType::OverscrollBehaviorY |
        // `scrollbar-width: none` is `LayoutScrollbarWidth::None` (hide bar and gutter), not "no value".
        CssPropertyType::ScrollbarWidth |
        CssPropertyType::ObjectFit | // object-fit: none means StyleObjectFit::None
        // border-*-style: none is BorderStyle::None. As the CSS-wide keyword
        // it read back as "no value": the compact cache kept the style a
        // lower layer set (a UA `inset`, a shorthand's `solid`).
        CssPropertyType::BorderTopStyle |
        CssPropertyType::BorderRightStyle |
        CssPropertyType::BorderBottomStyle |
        CssPropertyType::BorderLeftStyle |
        // outline-style: none is BorderStyle::None, as for the border styles above.
        CssPropertyType::OutlineStyle |
        // list-style-type: none means StyleListStyleType::None (no marker);
        // as the CSS-wide `None` it read back as "no value" and the item got
        // the initial disc
        CssPropertyType::ListStyleType |
        // quotes: none writes no marks; read back as "no value" it took the
        // initial `auto`, the marks of the language
        CssPropertyType::Quotes |
        // wrap-through: none keeps a box's lines off the exclusion boxes
        // around it; read back as "no value" it took the initial `wrap`
        CssPropertyType::WrapThrough |
        // text-justify: none turns the justification off (CSS Text 3 s6.4); as the
        // generic keyword it read back as "no value": the initial `auto`, which justifies.
        CssPropertyType::TextJustify |
        // `font-optical-sizing`, `font-kerning`, `font-synthesis-*`, and `font-variant-ligatures`
        // treat `none` as a typed value disabling features rather than the CSS-wide unset keyword.
        CssPropertyType::FontOpticalSizing |
        CssPropertyType::FontKerning |
        CssPropertyType::FontVariantLigatures |
        CssPropertyType::FontSynthesisWeight |
        CssPropertyType::FontSynthesisStyle |
        CssPropertyType::FontSynthesisSmallCaps |
        CssPropertyType::FontSynthesisPosition
    );

    Ok(match value {
        // Only where the grammar has `auto`; elsewhere the property's own
        // parser sees it (and rejects it) - see `grammar_accepts_bare_auto`.
        "auto" if !has_typed_auto && grammar_accepts_bare_auto(key) => CssProperty::auto(key),
        "none" if !has_typed_none => CssProperty::none(key),
        "initial" => CssProperty::initial(key),
        // The initial value of a border colour IS `currentcolor`: the side is drawn in the text colour
        // as it is when painted. The typed colour has no value for it.
        keyword
            if keyword.eq_ignore_ascii_case("currentcolor") && is_border_side_color(key) =>
        {
            CssProperty::initial(key)
        }
        "inherit" => CssProperty::inherit(key),
        // The other CSS-wide keywords every property takes; the cascade resolves them.
        "unset" => css_property_from_type!(key, Unset),
        "revert" => css_property_from_type!(key, Revert),
        value => match key {
            CssPropertyType::CaretColor => parse_caret_color(value)?.into(),
            CssPropertyType::CaretWidth => parse_caret_width(value)?.into(),
            CssPropertyType::CaretAnimationDuration => {
                parse_caret_animation_duration(value)?.into()
            }
            CssPropertyType::Animation => CssProperty::Animation(CssPropertyValue::Exact(
                crate::props::basic::animation::parse_style_animation_vec(value)?,
            )),
            CssPropertyType::AnimationIn => CssProperty::AnimationIn(CssPropertyValue::Exact(
                crate::props::basic::animation::parse_style_animation_vec(value)?,
            )),
            CssPropertyType::AnimationOut => CssProperty::AnimationOut(CssPropertyValue::Exact(
                crate::props::basic::animation::parse_style_animation_vec(value)?,
            )),
            CssPropertyType::SelectionBackgroundColor => {
                parse_selection_background_color(value)?.into()
            }
            CssPropertyType::SelectionColor => parse_selection_color(value)?.into(),
            CssPropertyType::SelectionRadius => parse_selection_radius(value)?.into(),

            CssPropertyType::TextColor => parse_style_text_color(value)?.into(),
            CssPropertyType::FontSize => {
                CssProperty::FontSize(parse_style_font_size(value)?.into())
            }
            CssPropertyType::FontFamily => parse_style_font_family(value)?.into(),
            CssPropertyType::FontWeight => {
                CssProperty::FontWeight(parse_font_weight(value)?.into())
            }
            CssPropertyType::FontStyle => CssProperty::FontStyle(parse_font_style(value)?.into()),
            CssPropertyType::TextAlign => parse_style_text_align(value)?.into(),
            CssPropertyType::TextJustify => parse_layout_text_justify(value)?.into(),
            CssPropertyType::VerticalAlign => parse_style_vertical_align(value)?.into(),
            CssPropertyType::LetterSpacing => parse_style_letter_spacing(value)?.into(),
            CssPropertyType::TextIndent => parse_style_text_indent(value)?.into(),
            CssPropertyType::InitialLetter => parse_style_initial_letter(value)?.into(),
            CssPropertyType::LineClamp => parse_style_line_clamp(value)?.into(),
            CssPropertyType::HangingPunctuation => parse_style_hanging_punctuation(value)?.into(),
            CssPropertyType::TextCombineUpright => parse_style_text_combine_upright(value)?.into(),
            CssPropertyType::UnicodeBidi => parse_style_unicode_bidi(value)?.into(),
            CssPropertyType::TextBoxTrim => parse_style_text_box_trim(value)?.into(),
            CssPropertyType::TextBoxEdge => parse_style_text_box_edge(value)?.into(),
            CssPropertyType::DominantBaseline => parse_style_dominant_baseline(value)?.into(),
            CssPropertyType::AlignmentBaseline => parse_style_alignment_baseline(value)?.into(),
            CssPropertyType::BaselineSource => parse_style_baseline_source(value)?.into(),
            CssPropertyType::LineFitEdge => parse_style_line_fit_edge(value)?.into(),
            CssPropertyType::InitialLetterAlign => parse_style_initial_letter_align(value)?.into(),
            CssPropertyType::InitialLetterWrap => parse_style_initial_letter_wrap(value)?.into(),
            CssPropertyType::ScrollbarGutter => parse_style_scrollbar_gutter(value)?.into(),
            CssPropertyType::OverflowClipMargin => parse_style_overflow_clip_margin(value)?.into(),
            CssPropertyType::Clip => parse_clip_rect(value)?.into(),
            CssPropertyType::ExclusionMargin => parse_style_exclusion_margin(value)?.into(),
            CssPropertyType::HyphenationLanguage => parse_style_hyphenation_language(value)?.into(),
            CssPropertyType::LineHeight => parse_style_line_height(value)?.into(),
            CssPropertyType::WordSpacing => parse_style_word_spacing(value)?.into(),
            CssPropertyType::TabSize => parse_style_tab_size(value)?.into(),
            CssPropertyType::WhiteSpace => parse_style_white_space(value)?.into(),
            CssPropertyType::Hyphens => parse_style_hyphens(value)?.into(),
            CssPropertyType::WordBreak => parse_style_word_break(value)?.into(),
            CssPropertyType::OverflowWrap => parse_style_overflow_wrap(value)?.into(),
            CssPropertyType::LineBreak => parse_style_line_break(value)?.into(),
            CssPropertyType::TextOverflow => parse_style_text_overflow(value)?.into(),
            CssPropertyType::ObjectFit => parse_style_object_fit(value)?.into(),
            CssPropertyType::ObjectPosition => parse_style_object_position(value)?.into(),
            CssPropertyType::AspectRatio => parse_style_aspect_ratio(value)?.into(),
            CssPropertyType::TextOrientation => parse_style_text_orientation(value)?.into(),
            CssPropertyType::TextAlignLast => parse_style_text_align_last(value)?.into(),
            CssPropertyType::TextTransform => parse_style_text_transform(value)?.into(),
            CssPropertyType::Direction => parse_style_direction(value)?.into(),
            CssPropertyType::UserSelect => parse_style_user_select(value)?.into(),
            CssPropertyType::TextDecoration => parse_style_text_decoration(value)?.into(),
            CssPropertyType::Cursor => parse_style_cursor(value)?.into(),

            CssPropertyType::Display => parse_layout_display(value)?.into(),
            CssPropertyType::Float => parse_layout_float(value)?.into(),
            CssPropertyType::BoxSizing => parse_layout_box_sizing(value)?.into(),
            CssPropertyType::Width => parse_layout_width(value)?.into(),
            CssPropertyType::Height => parse_layout_height(value)?.into(),
            CssPropertyType::MinWidth => parse_layout_min_width(value)?.into(),
            CssPropertyType::MinHeight => parse_layout_min_height(value)?.into(),
            CssPropertyType::MaxWidth => parse_layout_max_width(value)?.into(),
            CssPropertyType::MaxHeight => parse_layout_max_height(value)?.into(),
            CssPropertyType::Position => parse_layout_position(value)?.into(),
            CssPropertyType::Top => parse_layout_top(value)?.into(),
            CssPropertyType::Right => parse_layout_right(value)?.into(),
            CssPropertyType::Left => parse_layout_left(value)?.into(),
            CssPropertyType::Bottom => parse_layout_bottom(value)?.into(),
            CssPropertyType::ZIndex => CssProperty::ZIndex(parse_layout_z_index(value)?.into()),

            CssPropertyType::FlexWrap => parse_layout_flex_wrap(value)?.into(),
            CssPropertyType::FlexDirection => parse_layout_flex_direction(value)?.into(),
            CssPropertyType::FlexGrow => parse_layout_flex_grow(value)?.into(),
            CssPropertyType::FlexShrink => parse_layout_flex_shrink(value)?.into(),
            CssPropertyType::FlexBasis => parse_layout_flex_basis(value)?.into(),
            CssPropertyType::JustifyContent => parse_layout_justify_content(value)?.into(),
            CssPropertyType::AlignItems => parse_layout_align_items(value)?.into(),
            CssPropertyType::AlignContent => parse_layout_align_content(value)?.into(),
            CssPropertyType::ColumnGap => parse_layout_column_gap(value)?.into(),
            CssPropertyType::RowGap => parse_layout_row_gap(value)?.into(),
            CssPropertyType::GridTemplateColumns => {
                CssProperty::GridTemplateColumns(parse_grid_template(value)?.into())
            }
            CssPropertyType::GridTemplateRows => {
                CssProperty::GridTemplateRows(parse_grid_template(value)?.into())
            }
            CssPropertyType::GridAutoColumns => {
                let template = parse_grid_template(value)?;
                CssProperty::GridAutoColumns(CssPropertyValue::Exact(GridAutoTracks::from(
                    template,
                )))
            }
            CssPropertyType::GridAutoFlow => {
                CssProperty::GridAutoFlow(parse_layout_grid_auto_flow(value)?.into())
            }
            CssPropertyType::JustifySelf => {
                CssProperty::JustifySelf(parse_layout_justify_self(value)?.into())
            }
            CssPropertyType::JustifyItems => {
                CssProperty::JustifyItems(parse_layout_justify_items(value)?.into())
            }
            CssPropertyType::Gap => {
                // gap shorthand: single value -> both row & column
                CssProperty::Gap(parse_layout_gap(value)?.into())
            }
            CssPropertyType::GridGap => CssProperty::GridGap(parse_layout_gap(value)?.into()),
            CssPropertyType::AlignSelf => {
                CssProperty::AlignSelf(parse_layout_align_self(value)?.into())
            }
            CssPropertyType::Font => {
                // minimal font parser: map to font-family for now
                let fam = parse_style_font_family(value)?;
                CssProperty::Font(fam.into())
            }
            CssPropertyType::GridAutoRows => {
                let template = parse_grid_template(value)?;
                CssProperty::GridAutoRows(CssPropertyValue::Exact(GridAutoTracks::from(template)))
            }
            CssPropertyType::GridColumn => {
                CssProperty::GridColumn(CssPropertyValue::Exact(parse_grid_placement(value)?))
            }
            CssPropertyType::GridRow => {
                CssProperty::GridRow(CssPropertyValue::Exact(parse_grid_placement(value)?))
            }
            CssPropertyType::GridTemplateAreas => {
                use crate::props::layout::grid::parse_grid_template_areas;
                let areas = parse_grid_template_areas(value)
                    .map_err(|()| CssParsingError::InvalidValue(InvalidValueErr(value)))?;
                CssProperty::GridTemplateAreas(CssPropertyValue::Exact(areas))
            }
            CssPropertyType::WritingMode => parse_layout_writing_mode(value)?.into(),
            CssPropertyType::Clear => parse_layout_clear(value)?.into(),

            CssPropertyType::BackgroundContent => {
                parse_style_background_content_multiple(value)?.into()
            }
            CssPropertyType::BackgroundPosition => {
                parse_style_background_position_multiple(value)?.into()
            }
            CssPropertyType::BackgroundSize => parse_style_background_size_multiple(value)?.into(),
            CssPropertyType::BackgroundRepeat => {
                parse_style_background_repeat_multiple(value)?.into()
            }

            CssPropertyType::OverflowX => {
                CssProperty::OverflowX(parse_layout_overflow(value)?.into())
            }
            CssPropertyType::OverflowY => {
                CssProperty::OverflowY(parse_layout_overflow(value)?.into())
            }
            CssPropertyType::OverflowBlock => {
                CssProperty::OverflowBlock(parse_layout_overflow(value)?.into())
            }
            CssPropertyType::OverflowInline => {
                CssProperty::OverflowInline(parse_layout_overflow(value)?.into())
            }

            CssPropertyType::PaddingTop => parse_layout_padding_top(value)?.into(),
            CssPropertyType::PaddingLeft => parse_layout_padding_left(value)?.into(),
            CssPropertyType::PaddingRight => parse_layout_padding_right(value)?.into(),
            CssPropertyType::PaddingBottom => parse_layout_padding_bottom(value)?.into(),
            CssPropertyType::PaddingInlineStart => parse_layout_padding_inline_start(value)?.into(),
            CssPropertyType::PaddingInlineEnd => parse_layout_padding_inline_end(value)?.into(),

            CssPropertyType::MarginTop => parse_layout_margin_top(value)?.into(),
            CssPropertyType::MarginLeft => parse_layout_margin_left(value)?.into(),
            CssPropertyType::MarginRight => parse_layout_margin_right(value)?.into(),
            CssPropertyType::MarginBottom => parse_layout_margin_bottom(value)?.into(),

            CssPropertyType::BorderTopLeftRadius => {
                parse_style_border_top_left_radius(value)?.into()
            }
            CssPropertyType::BorderTopRightRadius => {
                parse_style_border_top_right_radius(value)?.into()
            }
            CssPropertyType::BorderBottomLeftRadius => {
                parse_style_border_bottom_left_radius(value)?.into()
            }
            CssPropertyType::BorderBottomRightRadius => {
                parse_style_border_bottom_right_radius(value)?.into()
            }

            CssPropertyType::BorderTopColor => parse_border_top_color(value)?.into(),
            CssPropertyType::BorderRightColor => parse_border_right_color(value)?.into(),
            CssPropertyType::BorderLeftColor => parse_border_left_color(value)?.into(),
            CssPropertyType::BorderBottomColor => parse_border_bottom_color(value)?.into(),

            CssPropertyType::BorderTopStyle => parse_border_top_style(value)?.into(),
            CssPropertyType::BorderRightStyle => parse_border_right_style(value)?.into(),
            CssPropertyType::BorderLeftStyle => parse_border_left_style(value)?.into(),
            CssPropertyType::BorderBottomStyle => parse_border_bottom_style(value)?.into(),

            CssPropertyType::BorderTopWidth => parse_border_top_width(value)?.into(),
            CssPropertyType::BorderRightWidth => parse_border_right_width(value)?.into(),
            CssPropertyType::BorderLeftWidth => parse_border_left_width(value)?.into(),
            CssPropertyType::BorderBottomWidth => parse_border_bottom_width(value)?.into(),

            CssPropertyType::BoxShadowLeft => CssProperty::BoxShadowLeft(CssPropertyValue::Exact(
                BoxOrStatic::heap(parse_style_box_shadow(value)?),
            )),
            CssPropertyType::BoxShadowRight => CssProperty::BoxShadowRight(
                CssPropertyValue::Exact(BoxOrStatic::heap(parse_style_box_shadow(value)?)),
            ),
            CssPropertyType::BoxShadowTop => CssProperty::BoxShadowTop(CssPropertyValue::Exact(
                BoxOrStatic::heap(parse_style_box_shadow(value)?),
            )),
            CssPropertyType::BoxShadowBottom => CssProperty::BoxShadowBottom(
                CssPropertyValue::Exact(BoxOrStatic::heap(parse_style_box_shadow(value)?)),
            ),

            CssPropertyType::ScrollbarTrack => CssProperty::ScrollbarTrack(
                CssPropertyValue::Exact(parse_style_background_content(value)?),
            ),
            CssPropertyType::ScrollbarThumb => CssProperty::ScrollbarThumb(
                CssPropertyValue::Exact(parse_style_background_content(value)?),
            ),
            CssPropertyType::ScrollbarButton => CssProperty::ScrollbarButton(
                CssPropertyValue::Exact(parse_style_background_content(value)?),
            ),
            CssPropertyType::ScrollbarCorner => CssProperty::ScrollbarCorner(
                CssPropertyValue::Exact(parse_style_background_content(value)?),
            ),
            CssPropertyType::ScrollbarResizer => CssProperty::ScrollbarResizer(
                CssPropertyValue::Exact(parse_style_background_content(value)?),
            ),
            CssPropertyType::ScrollbarWidth => parse_layout_scrollbar_width(value)?.into(),
            CssPropertyType::OverscrollBehaviorX => CssProperty::OverscrollBehaviorX(
                CssPropertyValue::Exact(parse_overscroll_behavior(value)?),
            ),
            CssPropertyType::OverscrollBehaviorY => CssProperty::OverscrollBehaviorY(
                CssPropertyValue::Exact(parse_overscroll_behavior(value)?),
            ),
            CssPropertyType::ScrollbarColor => parse_style_scrollbar_color(value)?.into(),
            CssPropertyType::ScrollbarVisibility => parse_scrollbar_visibility_mode(value)?.into(),
            CssPropertyType::ScrollbarFadeDelay => parse_scrollbar_fade_delay(value)?.into(),
            CssPropertyType::ScrollbarFadeDuration => parse_scrollbar_fade_duration(value)?.into(),
            CssPropertyType::Opacity => parse_style_opacity(value)?.into(),
            CssPropertyType::Visibility => parse_style_visibility(value)?.into(),
            CssPropertyType::Transform => parse_style_transform_vec(value)?.into(),
            CssPropertyType::TransformOrigin => parse_style_transform_origin(value)?.into(),
            CssPropertyType::PerspectiveOrigin => parse_style_perspective_origin(value)?.into(),
            CssPropertyType::BackfaceVisibility => parse_style_backface_visibility(value)?.into(),
            CssPropertyType::AppRegion => parse_style_app_region(value)?.into(),
            CssPropertyType::SpatialNavigationAction => {
                parse_style_spatial_navigation_action(value)?.into()
            }
            CssPropertyType::SpatialNavigationContain => {
                parse_style_spatial_navigation_contain(value)?.into()
            }
            CssPropertyType::SpatialNavigationFunction => {
                parse_style_spatial_navigation_function(value)?.into()
            }

            CssPropertyType::MixBlendMode => parse_style_mix_blend_mode(value)?.into(),
            CssPropertyType::Filter => CssProperty::Filter(parse_style_filter_vec(value)?.into()),
            CssPropertyType::BackdropFilter => {
                CssProperty::BackdropFilter(parse_style_filter_vec(value)?.into())
            }
            CssPropertyType::TextShadow => CssProperty::TextShadow(CssPropertyValue::Exact(
                BoxOrStatic::heap(parse_style_box_shadow(value)?),
            )),

            // DTP properties
            CssPropertyType::BreakBefore => {
                CssProperty::BreakBefore(parse_page_break(value)?.into())
            }
            CssPropertyType::BreakAfter => CssProperty::BreakAfter(parse_page_break(value)?.into()),
            CssPropertyType::BreakInside => {
                CssProperty::BreakInside(parse_break_inside(value)?.into())
            }
            CssPropertyType::Orphans => CssProperty::Orphans(parse_orphans(value)?.into()),
            CssPropertyType::Widows => CssProperty::Widows(parse_widows(value)?.into()),
            CssPropertyType::BoxDecorationBreak => {
                CssProperty::BoxDecorationBreak(parse_box_decoration_break(value)?.into())
            }
            CssPropertyType::ColumnCount => {
                CssProperty::ColumnCount(parse_column_count(value)?.into())
            }
            CssPropertyType::ColumnWidth => {
                CssProperty::ColumnWidth(parse_column_width(value)?.into())
            }
            CssPropertyType::ColumnSpan => {
                CssProperty::ColumnSpan(parse_column_span(value)?.into())
            }
            CssPropertyType::ColumnFill => {
                CssProperty::ColumnFill(parse_column_fill(value)?.into())
            }
            CssPropertyType::ColumnRuleWidth => {
                CssProperty::ColumnRuleWidth(parse_column_rule_width(value)?.into())
            }
            CssPropertyType::ColumnRuleStyle => {
                CssProperty::ColumnRuleStyle(parse_column_rule_style(value)?.into())
            }
            CssPropertyType::ColumnRuleColor => {
                CssProperty::ColumnRuleColor(parse_column_rule_color(value)?.into())
            }
            CssPropertyType::OutlineWidth => {
                CssProperty::OutlineWidth(parse_outline_width(value)?.into())
            }
            CssPropertyType::OutlineStyle => {
                CssProperty::OutlineStyle(parse_outline_style(value)?.into())
            }
            CssPropertyType::OutlineColor => {
                CssProperty::OutlineColor(parse_outline_color(value)?.into())
            }
            CssPropertyType::OutlineOffset => {
                CssProperty::OutlineOffset(parse_outline_offset(value)?.into())
            }
            CssPropertyType::FlowInto => CssProperty::FlowInto(parse_flow_into(value)?.into()),
            CssPropertyType::FlowFrom => CssProperty::FlowFrom(parse_flow_from(value)?.into()),
            CssPropertyType::WrapThrough => {
                CssProperty::WrapThrough(parse_wrap_through(value)?.into())
            }
            CssPropertyType::WrapFlow => CssProperty::WrapFlow(parse_wrap_flow(value)?.into()),
            CssPropertyType::RegionFragment => {
                CssProperty::RegionFragment(parse_region_fragment(value)?.into())
            }
            CssPropertyType::ShapeOutside => CssProperty::ShapeOutside(CssPropertyValue::Exact(
                parse_shape_outside(value).map_err(|_| CssParsingError::GenericParseError)?,
            )),
            CssPropertyType::ShapeInside => CssProperty::ShapeInside(CssPropertyValue::Exact(
                parse_shape_inside(value).map_err(|_| CssParsingError::GenericParseError)?,
            )),
            CssPropertyType::ClipPath => CssProperty::ClipPath(CssPropertyValue::Exact(
                parse_clip_path(value).map_err(|_| CssParsingError::GenericParseError)?,
            )),
            CssPropertyType::ShapeMargin => {
                CssProperty::ShapeMargin(parse_shape_margin(value)?.into())
            }
            CssPropertyType::ShapeImageThreshold => CssProperty::ShapeImageThreshold(
                parse_shape_image_threshold(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::Content => CssProperty::Content(
                parse_content(value)
                    .map_err(|()| CssParsingError::Content)?
                    .into(),
            ),
            CssPropertyType::CounterReset => CssProperty::CounterReset(
                parse_counter_reset(value)
                    .map_err(|()| CssParsingError::Counter)?
                    .into(),
            ),
            CssPropertyType::CounterIncrement => CssProperty::CounterIncrement(
                parse_counter_increment(value)
                    .map_err(|()| CssParsingError::Counter)?
                    .into(),
            ),
            CssPropertyType::CounterSet => CssProperty::CounterSet(
                parse_counter_set(value)
                    .map_err(|()| CssParsingError::Counter)?
                    .into(),
            ),
            CssPropertyType::Quotes => CssProperty::Quotes(
                parse_style_quotes(value)
                    .map_err(|()| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::BackgroundOrigin => CssProperty::BackgroundOrigin(
                parse_style_background_origin_multiple(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::BackgroundColor => {
                CssProperty::BackgroundColor(CssPropertyValue::Exact(background_color_layer(
                    parse_color_or_system(value)?,
                )))
            }
            CssPropertyType::ListStyleType => CssProperty::ListStyleType(
                parse_style_list_style_type(value)
                    .map_err(CssParsingError::ListStyleType)?
                    .into(),
            ),
            CssPropertyType::ListStylePosition => CssProperty::ListStylePosition(
                parse_style_list_style_position(value)
                    .map_err(CssParsingError::ListStylePosition)?
                    .into(),
            ),
            CssPropertyType::StringSet => CssProperty::StringSet(
                parse_string_set(value)
                    .map_err(|()| CssParsingError::StringSet)?
                    .into(),
            ),
            CssPropertyType::Zoom => CssProperty::Zoom(
                parse_style_zoom(value)
                    .map_err(CssParsingError::Zoom)?
                    .into(),
            ),
            CssPropertyType::BackgroundClip => CssProperty::BackgroundClip(
                parse_style_background_clip_multiple(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontVariantNumeric => CssProperty::FontVariantNumeric(
                parse_style_font_variant_numeric(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontVariantCaps => CssProperty::FontVariantCaps(
                parse_style_font_variant_caps(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontFeatureSettings => CssProperty::FontFeatureSettings(
                parse_style_font_feature_settings(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontStretch => CssProperty::FontStretch(
                parse_style_font_stretch(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontVariationSettings => CssProperty::FontVariationSettings(
                parse_style_font_variation_settings(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontOpticalSizing => CssProperty::FontOpticalSizing(
                parse_style_font_optical_sizing(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontKerning => CssProperty::FontKerning(
                parse_style_font_kerning(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TextDecorationStyle => CssProperty::TextDecorationStyle(
                parse_style_text_decoration_style(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TextUnderlineOffset => CssProperty::TextUnderlineOffset(
                parse_style_text_underline_offset(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TextUnderlinePosition => CssProperty::TextUnderlinePosition(
                parse_style_text_underline_position(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TextDecorationColor => CssProperty::TextDecorationColor(
                parse_style_text_decoration_color(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TextDecorationThickness => CssProperty::TextDecorationThickness(
                parse_style_text_decoration_thickness(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TextWrap => CssProperty::TextWrap(
                parse_style_text_wrap(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontVariantPosition => CssProperty::FontVariantPosition(
                parse_style_font_variant_position(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TextRendering => CssProperty::TextRendering(
                parse_style_text_rendering(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontVariantLigatures => CssProperty::FontVariantLigatures(
                parse_style_font_variant_ligatures(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontVariantEastAsian => CssProperty::FontVariantEastAsian(
                parse_style_font_variant_east_asian(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontSynthesisWeight => CssProperty::FontSynthesisWeight(
                parse_style_font_synthesis(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontSynthesisStyle => CssProperty::FontSynthesisStyle(
                parse_style_font_synthesis(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontSynthesisSmallCaps => CssProperty::FontSynthesisSmallCaps(
                parse_style_font_synthesis(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::FontSynthesisPosition => CssProperty::FontSynthesisPosition(
                parse_style_font_synthesis(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::TableLayout => CssProperty::TableLayout(
                parse_table_layout(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::BorderCollapse => CssProperty::BorderCollapse(
                parse_border_collapse(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::BorderSpacing => CssProperty::BorderSpacing(
                parse_border_spacing(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::CaptionSide => CssProperty::CaptionSide(
                parse_caption_side(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
            CssPropertyType::EmptyCells => CssProperty::EmptyCells(
                parse_empty_cells(value)
                    .map_err(|_| CssParsingError::GenericParseError)?
                    .into(),
            ),
        },
    })
}

#[cfg(feature = "parser")]
/// The `background-color` value of a parsed color.
const fn background_color_layer(value: ColorOrSystem) -> StyleBackgroundContent {
    match value {
        ColorOrSystem::Color(color) => StyleBackgroundContent::Color(color),
        ColorOrSystem::System(system) => StyleBackgroundContent::SystemColor(system),
    }
}

/// Parses a combined CSS property or a CSS property shorthand, for example "margin"
/// (as a shorthand for setting all four properties of "margin-top", "margin-bottom",
/// "margin-left" and "margin-right")
///
/// ```rust
/// # extern crate azul_css;
/// # use azul_css::*;
/// # use azul_css::props::style::*;
/// # use azul_css::css::CssPropertyValue;
/// # use azul_css::props::property::*;
/// assert_eq!(
///     parse_combined_css_property(CombinedCssPropertyType::BorderRadius, "10px"),
///     Ok(vec![
///         CssProperty::BorderTopLeftRadius(CssPropertyValue::Exact(
///             StyleBorderTopLeftRadius::px(10.0)
///         )),
///         CssProperty::BorderTopRightRadius(CssPropertyValue::Exact(
///             StyleBorderTopRightRadius::px(10.0)
///         )),
///         CssProperty::BorderBottomLeftRadius(CssPropertyValue::Exact(
///             StyleBorderBottomLeftRadius::px(10.0)
///         )),
///         CssProperty::BorderBottomRightRadius(CssPropertyValue::Exact(
///             StyleBorderBottomRightRadius::px(10.0)
///         )),
///     ])
/// )
/// ```
#[cfg(feature = "parser")]
#[allow(clippy::too_many_lines)]
// large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
// property/variant)
/// # Errors
///
/// Returns an error if `input` is not a valid CSS `combined-css-property` value.
pub fn parse_combined_css_property(
    key: CombinedCssPropertyType,
    value: &str,
) -> Result<Vec<CssProperty>, CssParsingError<'_>> {
    use self::CombinedCssPropertyType::{
        Background, BackgroundColor, BackgroundImage, Border, BorderBottom, BorderColor,
        BorderLeft, BorderRadius, BorderRight, BorderStyle, BorderTop, BorderWidth, BoxShadow,
        ColumnRule, Columns, Flex, Font, Gap, Grid, GridArea, GridGap, InsetBlock, InsetInline,
        Outline, FontSynthesis, FontVariant, ListStyle, Margin, Overflow, OverscrollBehavior, Padding,
        TextBox, TextDecoration,
    };

    macro_rules! convert_value {
        ($thing:expr, $prop_type:ident, $wrapper:ident) => {
            match $thing {
                PixelValueWithAuto::None => CssProperty::none(CssPropertyType::$prop_type),
                PixelValueWithAuto::Initial => CssProperty::initial(CssPropertyType::$prop_type),
                PixelValueWithAuto::Inherit => CssProperty::inherit(CssPropertyType::$prop_type),
                PixelValueWithAuto::Auto => CssProperty::auto(CssPropertyType::$prop_type),
                PixelValueWithAuto::Exact(x) => {
                    CssProperty::$prop_type($wrapper { inner: x }.into())
                }
            }
        };
    }

    let keys = match key {
        BorderRadius => {
            vec![
                CssPropertyType::BorderTopLeftRadius,
                CssPropertyType::BorderTopRightRadius,
                CssPropertyType::BorderBottomLeftRadius,
                CssPropertyType::BorderBottomRightRadius,
            ]
        }
        OverscrollBehavior => {
            vec![
                CssPropertyType::OverscrollBehaviorX,
                CssPropertyType::OverscrollBehaviorY,
            ]
        }
        Overflow => {
            vec![CssPropertyType::OverflowX, CssPropertyType::OverflowY]
        }
        Padding => {
            vec![
                CssPropertyType::PaddingTop,
                CssPropertyType::PaddingBottom,
                CssPropertyType::PaddingLeft,
                CssPropertyType::PaddingRight,
            ]
        }
        Margin => {
            vec![
                CssPropertyType::MarginTop,
                CssPropertyType::MarginBottom,
                CssPropertyType::MarginLeft,
                CssPropertyType::MarginRight,
            ]
        }
        Border => {
            vec![
                CssPropertyType::BorderTopColor,
                CssPropertyType::BorderRightColor,
                CssPropertyType::BorderLeftColor,
                CssPropertyType::BorderBottomColor,
                CssPropertyType::BorderTopStyle,
                CssPropertyType::BorderRightStyle,
                CssPropertyType::BorderLeftStyle,
                CssPropertyType::BorderBottomStyle,
                CssPropertyType::BorderTopWidth,
                CssPropertyType::BorderRightWidth,
                CssPropertyType::BorderLeftWidth,
                CssPropertyType::BorderBottomWidth,
            ]
        }
        BorderLeft => {
            vec![
                CssPropertyType::BorderLeftColor,
                CssPropertyType::BorderLeftStyle,
                CssPropertyType::BorderLeftWidth,
            ]
        }
        BorderRight => {
            vec![
                CssPropertyType::BorderRightColor,
                CssPropertyType::BorderRightStyle,
                CssPropertyType::BorderRightWidth,
            ]
        }
        BorderTop => {
            vec![
                CssPropertyType::BorderTopColor,
                CssPropertyType::BorderTopStyle,
                CssPropertyType::BorderTopWidth,
            ]
        }
        BorderBottom => {
            vec![
                CssPropertyType::BorderBottomColor,
                CssPropertyType::BorderBottomStyle,
                CssPropertyType::BorderBottomWidth,
            ]
        }
        BorderColor => {
            vec![
                CssPropertyType::BorderTopColor,
                CssPropertyType::BorderRightColor,
                CssPropertyType::BorderBottomColor,
                CssPropertyType::BorderLeftColor,
            ]
        }
        BorderStyle => {
            vec![
                CssPropertyType::BorderTopStyle,
                CssPropertyType::BorderRightStyle,
                CssPropertyType::BorderBottomStyle,
                CssPropertyType::BorderLeftStyle,
            ]
        }
        BorderWidth => {
            vec![
                CssPropertyType::BorderTopWidth,
                CssPropertyType::BorderRightWidth,
                CssPropertyType::BorderBottomWidth,
                CssPropertyType::BorderLeftWidth,
            ]
        }
        BoxShadow => {
            vec![
                CssPropertyType::BoxShadowLeft,
                CssPropertyType::BoxShadowRight,
                CssPropertyType::BoxShadowTop,
                CssPropertyType::BoxShadowBottom,
            ]
        }
        BackgroundColor => vec![CssPropertyType::BackgroundColor],
        BackgroundImage => vec![CssPropertyType::BackgroundContent],
        Background => vec![CssPropertyType::BackgroundContent, CssPropertyType::BackgroundColor],
        Flex => {
            vec![
                CssPropertyType::FlexGrow,
                CssPropertyType::FlexShrink,
                CssPropertyType::FlexBasis,
            ]
        }
        Grid => {
            vec![
                CssPropertyType::GridTemplateColumns,
                CssPropertyType::GridTemplateRows,
            ]
        }
        Gap | GridGap => {
            vec![CssPropertyType::RowGap, CssPropertyType::ColumnGap]
        }
        // The `font` shorthand sets (or resets to their initial value) every
        // font longhand, in the order `parse_font_shorthand` returns them.
        Font => {
            vec![
                CssPropertyType::FontStyle,
                CssPropertyType::FontVariantCaps,
                CssPropertyType::FontWeight,
                CssPropertyType::FontStretch,
                CssPropertyType::FontSize,
                CssPropertyType::LineHeight,
                CssPropertyType::FontFamily,
                CssPropertyType::FontVariantNumeric,
                CssPropertyType::FontVariantLigatures,
                CssPropertyType::FontVariantEastAsian,
                CssPropertyType::FontVariantPosition,
                CssPropertyType::FontKerning,
                CssPropertyType::FontOpticalSizing,
                CssPropertyType::FontVariationSettings,
                CssPropertyType::FontFeatureSettings,
                CssPropertyType::FontSynthesisWeight,
                CssPropertyType::FontSynthesisStyle,
                CssPropertyType::FontSynthesisSmallCaps,
                CssPropertyType::FontSynthesisPosition,
            ]
        }
        Columns => {
            vec![CssPropertyType::ColumnWidth, CssPropertyType::ColumnCount]
        }
        GridArea => {
            vec![CssPropertyType::GridRow, CssPropertyType::GridColumn]
        }
        ColumnRule => {
            vec![
                CssPropertyType::ColumnRuleWidth,
                CssPropertyType::ColumnRuleStyle,
                CssPropertyType::ColumnRuleColor,
            ]
        }
        Outline => {
            vec![
                CssPropertyType::OutlineWidth,
                CssPropertyType::OutlineStyle,
                CssPropertyType::OutlineColor,
            ]
        }
        TextBox => {
            vec![CssPropertyType::TextBoxTrim, CssPropertyType::TextBoxEdge]
        }
        // +spec:writing-modes:798cca - inset-block/inset-inline shorthand expansion
        // In horizontal-tb (default), block axis = vertical, inline axis = horizontal.
        // First value = start side, second = end side; if omitted, second defaults to first.
        InsetBlock => {
            vec![CssPropertyType::Top, CssPropertyType::Bottom]
        }
        InsetInline => {
            vec![CssPropertyType::Left, CssPropertyType::Right]
        }
        ListStyle => {
            vec![
                CssPropertyType::ListStyleType,
                CssPropertyType::ListStylePosition,
            ]
        }
        FontVariant => {
            vec![
                CssPropertyType::FontVariantNumeric,
                CssPropertyType::FontVariantCaps,
                CssPropertyType::FontVariantLigatures,
                CssPropertyType::FontVariantEastAsian,
                CssPropertyType::FontVariantPosition,
            ]
        }
        FontSynthesis => {
            vec![
                CssPropertyType::FontSynthesisWeight,
                CssPropertyType::FontSynthesisStyle,
                CssPropertyType::FontSynthesisSmallCaps,
                CssPropertyType::FontSynthesisPosition,
            ]
        }
        TextDecoration => {
            vec![
                CssPropertyType::TextDecoration,
                CssPropertyType::TextDecorationStyle,
                CssPropertyType::TextDecorationColor,
                CssPropertyType::TextDecorationThickness,
            ]
        }
    };

    // `overflow: auto` (`LayoutOverflow::Auto`), `text-decoration: auto` (auto thickness) and
    // `flex: auto` (`1 1 auto`) are typed values handled by their property parsers rather than
    // the CSS-wide `auto` keyword.
    let has_typed_auto = matches!(key, Overflow | TextDecoration | Flex);
    // `list-style: none` and `border*: none` are typed `none` values (`border: none` resets
    // style to `none` with initial width and color per CSS Backgrounds 3 rather than unsetting),
    // and `flex: none` is the typed value `0 0 auto` (CSS Flexbox 1, 7.1.1); the generic arm
    // would give its three longhands `none`, which resolves to their initial values `0 1 auto`
    // (an item that still shrinks).
    let has_typed_none = matches!(
        key,
        ListStyle
            | Border
            | BorderTop
            | BorderRight
            | BorderBottom
            | BorderLeft
            | BorderStyle
            | FontVariant
            | FontSynthesis
            | TextDecoration
            | Flex
    );

    match value {
        "auto" if !has_typed_auto => return Ok(keys.into_iter().map(CssProperty::auto).collect()),
        "none" if !has_typed_none => return Ok(keys.into_iter().map(CssProperty::none).collect()),
        "initial" => {
            return Ok(keys.into_iter().map(CssProperty::initial).collect());
        }
        "inherit" => {
            return Ok(keys.into_iter().map(CssProperty::inherit).collect());
        }
        "unset" => {
            return Ok(keys
                .into_iter()
                .map(|key| css_property_from_type!(key, Unset))
                .collect());
        }
        "revert" => {
            return Ok(keys
                .into_iter()
                .map(|key| css_property_from_type!(key, Revert))
                .collect());
        }
        _ => {}
    }

    match key {
        BorderRadius => {
            let border_radius = parse_style_border_radius(value)?;
            Ok(vec![
                CssProperty::BorderTopLeftRadius(
                    StyleBorderTopLeftRadius {
                        inner: border_radius.top_left,
                    }
                    .into(),
                ),
                CssProperty::BorderTopRightRadius(
                    StyleBorderTopRightRadius {
                        inner: border_radius.top_right,
                    }
                    .into(),
                ),
                CssProperty::BorderBottomLeftRadius(
                    StyleBorderBottomLeftRadius {
                        inner: border_radius.bottom_left,
                    }
                    .into(),
                ),
                CssProperty::BorderBottomRightRadius(
                    StyleBorderBottomRightRadius {
                        inner: border_radius.bottom_right,
                    }
                    .into(),
                ),
            ])
        }
        // +spec:overflow:ff5ea4 - overflow shorthand sets overflow-x and overflow-y; second value
        // copied from first if omitted
        OverscrollBehavior => {
            // Same 1-or-2-value shape as `overflow`: one value applies to both
            // axes, two are `x y`.
            let parts: Vec<&str> = value.split_whitespace().collect();
            match parts.len() {
                1 => {
                    let b = parse_overscroll_behavior(value)?;
                    Ok(vec![
                        CssProperty::OverscrollBehaviorX(b.into()),
                        CssProperty::OverscrollBehaviorY(b.into()),
                    ])
                }
                2 => {
                    let bx = parse_overscroll_behavior(parts[0])?;
                    let by = parse_overscroll_behavior(parts[1])?;
                    Ok(vec![
                        CssProperty::OverscrollBehaviorX(bx.into()),
                        CssProperty::OverscrollBehaviorY(by.into()),
                    ])
                }
                _ => Err(CssParsingError::OverscrollBehavior(
                    OverscrollBehaviorParseError::InvalidValue(value),
                )),
            }
        }
        Overflow => {
            let parts: Vec<&str> = value.split_whitespace().collect();
            match parts.len() {
                1 => {
                    let overflow = parse_layout_overflow(value)?;
                    Ok(vec![
                        CssProperty::OverflowX(overflow.into()),
                        CssProperty::OverflowY(overflow.into()),
                    ])
                }
                2 => {
                    let overflow_x = parse_layout_overflow(parts[0])?;
                    let overflow_y = parse_layout_overflow(parts[1])?;
                    Ok(vec![
                        CssProperty::OverflowX(overflow_x.into()),
                        CssProperty::OverflowY(overflow_y.into()),
                    ])
                }
                _ => Err(CssParsingError::InvalidValue(InvalidValueErr(value))),
            }
        }
        Padding => {
            let padding = parse_layout_padding(value)?;
            Ok(vec![
                convert_value!(padding.top, PaddingTop, LayoutPaddingTop),
                convert_value!(padding.bottom, PaddingBottom, LayoutPaddingBottom),
                convert_value!(padding.left, PaddingLeft, LayoutPaddingLeft),
                convert_value!(padding.right, PaddingRight, LayoutPaddingRight),
            ])
        }
        Margin => {
            let margin = parse_layout_margin(value)?;
            Ok(vec![
                convert_value!(margin.top, MarginTop, LayoutMarginTop),
                convert_value!(margin.bottom, MarginBottom, LayoutMarginBottom),
                convert_value!(margin.left, MarginLeft, LayoutMarginLeft),
                convert_value!(margin.right, MarginRight, LayoutMarginRight),
            ])
        }
        Border => {
            let border = parse_style_border(value)?;
            Ok(vec![
                CssProperty::BorderTopColor(if border.color_given {
                    StyleBorderTopColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderRightColor(if border.color_given {
                    StyleBorderRightColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderLeftColor(if border.color_given {
                    StyleBorderLeftColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderBottomColor(if border.color_given {
                    StyleBorderBottomColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderTopStyle(
                    StyleBorderTopStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderRightStyle(
                    StyleBorderRightStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderLeftStyle(
                    StyleBorderLeftStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderBottomStyle(
                    StyleBorderBottomStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderTopWidth(
                    LayoutBorderTopWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
                CssProperty::BorderRightWidth(
                    LayoutBorderRightWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
                CssProperty::BorderLeftWidth(
                    LayoutBorderLeftWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
                CssProperty::BorderBottomWidth(
                    LayoutBorderBottomWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
            ])
        }
        BorderLeft => {
            let border = parse_style_border(value)?;
            Ok(vec![
                CssProperty::BorderLeftColor(if border.color_given {
                    StyleBorderLeftColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderLeftStyle(
                    StyleBorderLeftStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderLeftWidth(
                    LayoutBorderLeftWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
            ])
        }
        BorderRight => {
            let border = parse_style_border(value)?;
            Ok(vec![
                CssProperty::BorderRightColor(if border.color_given {
                    StyleBorderRightColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderRightStyle(
                    StyleBorderRightStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderRightWidth(
                    LayoutBorderRightWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
            ])
        }
        BorderTop => {
            let border = parse_style_border(value)?;
            Ok(vec![
                CssProperty::BorderTopColor(if border.color_given {
                    StyleBorderTopColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderTopStyle(
                    StyleBorderTopStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderTopWidth(
                    LayoutBorderTopWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
            ])
        }
        BorderBottom => {
            let border = parse_style_border(value)?;
            Ok(vec![
                CssProperty::BorderBottomColor(if border.color_given {
                    StyleBorderBottomColor {
                        inner: border.border_color,
                    }
                    .into()
                } else {
                    // No color: reset to the initial `currentcolor`.
                    CssPropertyValue::Initial
                }),
                CssProperty::BorderBottomStyle(
                    StyleBorderBottomStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::BorderBottomWidth(
                    LayoutBorderBottomWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
            ])
        }
        BorderColor => {
            let colors = parse_style_border_color(value)?;
            // A side that is `currentcolor` is reset to the initial value of the property: no colour of
            // its own, so it is drawn in the text colour as it is when painted.
            Ok(vec![
                CssProperty::BorderTopColor(colors.top.map_or(CssPropertyValue::Initial, |inner| {
                    StyleBorderTopColor { inner }.into()
                })),
                CssProperty::BorderRightColor(colors.right.map_or(
                    CssPropertyValue::Initial,
                    |inner| StyleBorderRightColor { inner }.into(),
                )),
                CssProperty::BorderBottomColor(colors.bottom.map_or(
                    CssPropertyValue::Initial,
                    |inner| StyleBorderBottomColor { inner }.into(),
                )),
                CssProperty::BorderLeftColor(colors.left.map_or(
                    CssPropertyValue::Initial,
                    |inner| StyleBorderLeftColor { inner }.into(),
                )),
            ])
        }
        BorderStyle => {
            let styles = parse_style_border_style(value)?;
            Ok(vec![
                CssProperty::BorderTopStyle(StyleBorderTopStyle { inner: styles.top }.into()),
                CssProperty::BorderRightStyle(
                    StyleBorderRightStyle {
                        inner: styles.right,
                    }
                    .into(),
                ),
                CssProperty::BorderBottomStyle(
                    StyleBorderBottomStyle {
                        inner: styles.bottom,
                    }
                    .into(),
                ),
                CssProperty::BorderLeftStyle(StyleBorderLeftStyle { inner: styles.left }.into()),
            ])
        }
        BorderWidth => {
            let widths = parse_style_border_width(value)?;
            Ok(vec![
                CssProperty::BorderTopWidth(LayoutBorderTopWidth { inner: widths.top }.into()),
                CssProperty::BorderRightWidth(
                    LayoutBorderRightWidth {
                        inner: widths.right,
                    }
                    .into(),
                ),
                CssProperty::BorderBottomWidth(
                    LayoutBorderBottomWidth {
                        inner: widths.bottom,
                    }
                    .into(),
                ),
                CssProperty::BorderLeftWidth(LayoutBorderLeftWidth { inner: widths.left }.into()),
            ])
        }
        BoxShadow => {
            // One shadow or a list: the node's four shadow slots hold up to
            // four, the first of the list in the slot painted on top.
            let list = parse_style_box_shadow_list(value)?;
            let Some([left, right, top, bottom]) = box_shadow_slots(&list) else {
                return Err(CssShadowParseError::TooManyOrTooFewComponents(value).into());
            };
            Ok(vec![
                CssProperty::BoxShadowLeft(CssPropertyValue::Exact(BoxOrStatic::heap(left))),
                CssProperty::BoxShadowRight(CssPropertyValue::Exact(BoxOrStatic::heap(right))),
                CssProperty::BoxShadowTop(CssPropertyValue::Exact(BoxOrStatic::heap(top))),
                CssProperty::BoxShadowBottom(CssPropertyValue::Exact(BoxOrStatic::heap(bottom))),
            ])
        }
        BackgroundColor => {
            // Separate property so later `background-image` declarations keep this color; `system:`
            // keywords remain unresolved references until getter resolution against the active theme.
            // `currentcolor` is the token that the painter replaces by the text colour of the box.
            let layer = if value.trim().eq_ignore_ascii_case("currentcolor") {
                StyleBackgroundContent::Color(crate::props::basic::color::CURRENT_COLOR_TOKEN)
            } else {
                background_color_layer(parse_color_or_system(value)?)
            };
            Ok(vec![CssProperty::BackgroundColor(CssPropertyValue::Exact(layer))])
        }
        BackgroundImage => {
            // One image per layer, as `background-clip` and the other
            // per-layer lists count them.
            let vec = parse_style_background_content_multiple(value)?;
            Ok(vec![CssProperty::BackgroundContent(
                CssPropertyValue::Exact(vec),
            )])
        }
        Background => {
            // A layer may name its box (`<image> padding-box`): the shorthand
            // then sets `background-origin` and `background-clip` as well, one
            // box per layer.
            let layers = parse_style_background_layers(value)?;
            // The shorthand sets `background-color` too: the final layer's
            // color, else transparent.
            let colour = layers
                .colour
                .unwrap_or(StyleBackgroundContent::Color(ColorU::TRANSPARENT));
            let mut props = vec![
                CssProperty::BackgroundContent(CssPropertyValue::Exact(layers.contents)),
                CssProperty::BackgroundColor(CssPropertyValue::Exact(colour)),
            ];
            if let Some((origins, clips)) = layers.boxes {
                props.push(CssProperty::BackgroundOrigin(CssPropertyValue::Exact(origins)));
                props.push(CssProperty::BackgroundClip(CssPropertyValue::Exact(clips)));
            }
            // So does a layer that names its position, size or repeat.
            if let Some(positions) = layers.positions {
                props.push(CssProperty::BackgroundPosition(CssPropertyValue::Exact(positions)));
            }
            if let Some(sizes) = layers.sizes {
                props.push(CssProperty::BackgroundSize(CssPropertyValue::Exact(sizes)));
            }
            if let Some(repeats) = layers.repeats {
                props.push(CssProperty::BackgroundRepeat(CssPropertyValue::Exact(repeats)));
            }
            Ok(props)
        }
        Flex => {
            // parse shorthand into grow/shrink/basis
            let parts: Vec<&str> = value.split_whitespace().collect();
            if parts.len() == 1 && parts[0] == "none" {
                return Ok(vec![
                    CssProperty::FlexGrow(
                        LayoutFlexGrow {
                            inner: crate::props::basic::length::FloatValue::const_new(0),
                        }
                        .into(),
                    ),
                    CssProperty::FlexShrink(
                        LayoutFlexShrink {
                            inner: crate::props::basic::length::FloatValue::const_new(0),
                        }
                        .into(),
                    ),
                    CssProperty::FlexBasis(LayoutFlexBasis::Auto.into()),
                ]);
            }
            if parts.len() == 1 && parts[0] == "auto" {
                // CSS spec: flex: auto => grow: 1, shrink: 1, basis: auto
                return Ok(vec![
                    CssProperty::FlexGrow(
                        LayoutFlexGrow {
                            inner: crate::props::basic::length::FloatValue::const_new(1),
                        }
                        .into(),
                    ),
                    CssProperty::FlexShrink(
                        LayoutFlexShrink {
                            inner: crate::props::basic::length::FloatValue::const_new(1),
                        }
                        .into(),
                    ),
                    CssProperty::FlexBasis(LayoutFlexBasis::Auto.into()),
                ]);
            }
            if parts.len() == 1 {
                // CSS spec: flex: <number> => grow: <number>, shrink: 1, basis: 0
                if let Ok(g) = parse_layout_flex_grow(parts[0]) {
                    return Ok(vec![
                        CssProperty::FlexGrow(g.into()),
                        CssProperty::FlexShrink(
                            LayoutFlexShrink {
                                inner: crate::props::basic::length::FloatValue::const_new(1),
                            }
                            .into(),
                        ),
                        CssProperty::FlexBasis(LayoutFlexBasis::Exact(PixelValue::px(0.0)).into()),
                    ]);
                }
                if let Ok(b) = parse_layout_flex_basis(parts[0]) {
                    return Ok(vec![CssProperty::FlexBasis(b.into())]);
                }
            }
            if parts.len() == 2 {
                // CSS spec: flex: <number> <number> => grow, shrink, basis: 0
                // Try grow+shrink first (two unitless numbers)
                if let (Ok(g), Ok(s)) = (
                    parse_layout_flex_grow(parts[0]),
                    parse_layout_flex_shrink(parts[1]),
                ) {
                    return Ok(vec![
                        CssProperty::FlexGrow(g.into()),
                        CssProperty::FlexShrink(s.into()),
                        CssProperty::FlexBasis(LayoutFlexBasis::Exact(PixelValue::px(0.0)).into()),
                    ]);
                }
                // CSS spec: flex: <number> <width> => grow, shrink: 1, basis: <width>
                if let (Ok(g), Ok(b)) = (
                    parse_layout_flex_grow(parts[0]),
                    parse_layout_flex_basis(parts[1]),
                ) {
                    return Ok(vec![
                        CssProperty::FlexGrow(g.into()),
                        CssProperty::FlexShrink(
                            LayoutFlexShrink {
                                inner: crate::props::basic::length::FloatValue::const_new(1),
                            }
                            .into(),
                        ),
                        CssProperty::FlexBasis(b.into()),
                    ]);
                }
            }
            if parts.len() == 3 {
                let g = parse_layout_flex_grow(parts[0])?;
                let s = parse_layout_flex_shrink(parts[1])?;
                let b = parse_layout_flex_basis(parts[2])?;
                return Ok(vec![
                    CssProperty::FlexGrow(g.into()),
                    CssProperty::FlexShrink(s.into()),
                    CssProperty::FlexBasis(b.into()),
                ]);
            }
            Err(CssParsingError::InvalidValue(InvalidValueErr(value)))
        }
        Grid => {
            // minimal: try to parse as grid-template and set both columns and rows
            let tpl = parse_grid_template(value)?;
            Ok(vec![
                CssProperty::GridTemplateColumns(tpl.clone().into()),
                CssProperty::GridTemplateRows(tpl.into()),
            ])
        }
        Gap | GridGap => {
            let parts: Vec<&str> = value.split_whitespace().collect();
            if parts.len() == 1 {
                let g = parse_layout_gap(parts[0])?;
                Ok(vec![
                    CssProperty::RowGap(LayoutRowGap { inner: g.inner }.into()),
                    CssProperty::ColumnGap(LayoutColumnGap { inner: g.inner }.into()),
                ])
            } else if parts.len() == 2 {
                let row = parse_layout_gap(parts[0])?;
                let col = parse_layout_gap(parts[1])?;
                Ok(vec![
                    CssProperty::RowGap(LayoutRowGap { inner: row.inner }.into()),
                    CssProperty::ColumnGap(LayoutColumnGap { inner: col.inner }.into()),
                ])
            } else {
                Err(CssParsingError::InvalidValue(InvalidValueErr(value)))
            }
        }
        // CSS Fonts 4: sets/resets all font longhands, or emits family-only `CssProperty::Font` for system keywords.
        Font => crate::props::basic::font_shorthand::parse_font_shorthand(value)
            .map_err(CssParsingError::InvalidValue),
        FontSynthesis => crate::props::basic::font_shorthand::parse_font_synthesis_shorthand(value)
            .map_err(CssParsingError::InvalidValue),
        TextDecoration => parse_text_decoration_shorthand(value)
            .map_err(CssParsingError::InvalidValue),
        Columns => {
            let mut props = Vec::new();
            for part in value.split_whitespace() {
                if let Ok(width) = parse_column_width(part) {
                    props.push(CssProperty::ColumnWidth(width.into()));
                } else if let Ok(count) = parse_column_count(part) {
                    props.push(CssProperty::ColumnCount(count.into()));
                } else {
                    return Err(CssParsingError::InvalidValue(InvalidValueErr(value)));
                }
            }
            Ok(props)
        }
        GridArea => {
            // `grid-area: <name>` expands to `<name> / <name>` for both `grid-row` and `grid-column`.
            let parts: Vec<&str> = value.split('/').map(str::trim).collect();
            let (row_start, col_start, row_end, col_end) = match parts.len() {
                1 => (parts[0], parts[0], parts[0], parts[0]),
                2 => (parts[0], parts[1], parts[0], parts[1]),
                3 => (parts[0], parts[1], parts[2], parts[1]),
                4 => (parts[0], parts[1], parts[2], parts[3]),
                _ => return Err(CssParsingError::InvalidValue(InvalidValueErr(value))),
            };
            let parse_line = |s: &str| -> Result<GridLine, CssParsingError<'_>> {
                parse_grid_line_owned(s.trim())
                    .map_err(|()| CssParsingError::InvalidValue(InvalidValueErr(value)))
            };
            Ok(vec![
                CssProperty::GridRow(CssPropertyValue::Exact(GridPlacement {
                    grid_start: parse_line(row_start)?,
                    grid_end: parse_line(row_end)?,
                })),
                CssProperty::GridColumn(CssPropertyValue::Exact(GridPlacement {
                    grid_start: parse_line(col_start)?,
                    grid_end: parse_line(col_end)?,
                })),
            ])
        }
        ColumnRule => {
            let border = parse_style_border(value)?;
            Ok(vec![
                CssProperty::ColumnRuleWidth(
                    ColumnRuleWidth {
                        inner: border.border_width,
                    }
                    .into(),
                ),
                CssProperty::ColumnRuleStyle(
                    ColumnRuleStyle {
                        inner: border.border_style,
                    }
                    .into(),
                ),
                CssProperty::ColumnRuleColor(
                    ColumnRuleColor {
                        inner: border.border_color,
                    }
                    .into(),
                ),
            ])
        }
        Outline => {
            let outline = parse_style_outline(value)?;
            Ok(vec![
                CssProperty::OutlineWidth(
                    OutlineWidth {
                        inner: outline.border_width,
                    }
                    .into(),
                ),
                CssProperty::OutlineStyle(
                    OutlineStyle {
                        inner: outline.border_style,
                    }
                    .into(),
                ),
                CssProperty::OutlineColor(if outline.color_given {
                    OutlineColor {
                        inner: outline.border_color,
                    }
                    .into()
                } else {
                    // No colour, or `currentcolor`: the initial value, the text colour as painted.
                    CssPropertyValue::Initial
                }),
            ])
        }
        // +spec:overflow:33aaf7 - text-box shorthand: "normal" sets trim=none/edge=auto,
        // omitting trim defaults to "both", omitting edge defaults to "auto"
        TextBox => {
            let trimmed = value.trim();
            if trimmed == "normal" {
                return Ok(vec![
                    CssProperty::TextBoxTrim(CssPropertyValue::Exact(StyleTextBoxTrim::None)),
                    CssProperty::TextBoxEdge(CssPropertyValue::Exact(StyleTextBoxEdge::AUTO)),
                ]);
            }
            // Collect non-trim tokens into a single edge slice so two-token edges (e.g. "cap alphabetic") parse together.
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            let mut trim_val = None;
            let mut edge_tokens: Vec<&str> = Vec::new();
            for part in &parts {
                if let Ok(t) = parse_style_text_box_trim(part) {
                    if trim_val.is_some() {
                        return Err(CssParsingError::InvalidValue(InvalidValueErr(value)));
                    }
                    trim_val = Some(t);
                } else {
                    edge_tokens.push(part);
                }
            }
            let edge_val = if edge_tokens.is_empty() {
                None
            } else {
                match parse_style_text_box_edge(&edge_tokens.join(" ")) {
                    Ok(e) => Some(e),
                    Err(_) => return Err(CssParsingError::InvalidValue(InvalidValueErr(value))),
                }
            };
            // Per spec: omitting trim defaults to "both" (not the initial "none")
            let trim = trim_val.unwrap_or(StyleTextBoxTrim::TrimBoth);
            // Per spec: omitting edge defaults to "auto" (the initial value)
            let edge = edge_val.unwrap_or(StyleTextBoxEdge::AUTO);
            Ok(vec![
                CssProperty::TextBoxTrim(CssPropertyValue::Exact(trim)),
                CssProperty::TextBoxEdge(CssPropertyValue::Exact(edge)),
            ])
        }
        // +spec:writing-modes:798cca - inset-block shorthand: first value = start, second = end;
        // if omitted, second defaults to first. Maps to top/bottom in horizontal-tb.
        InsetBlock => {
            let parts: Vec<&str> = value.split_whitespace().collect();
            let start_val = parts
                .first()
                .ok_or(CssParsingError::InvalidValue(InvalidValueErr(value)))?;
            let end_val = parts.get(1).unwrap_or(start_val);
            let start = parse_layout_top(start_val)?;
            let end = parse_layout_bottom(end_val)?;
            Ok(vec![
                CssProperty::Top(start.into()),
                CssProperty::Bottom(end.into()),
            ])
        }
        // +spec:writing-modes:798cca - inset-inline shorthand: first value = start, second = end;
        // if omitted, second defaults to first. Maps to left/right in horizontal-tb.
        InsetInline => {
            let parts: Vec<&str> = value.split_whitespace().collect();
            let start_val = parts
                .first()
                .ok_or(CssParsingError::InvalidValue(InvalidValueErr(value)))?;
            let end_val = parts.get(1).unwrap_or(start_val);
            let start = parse_layout_left(start_val)?;
            let end = parse_layout_right(end_val)?;
            Ok(vec![
                CssProperty::Left(start.into()),
                CssProperty::Right(end.into()),
            ])
        }
        // CSS Lists 3: `<type> || <position> || <image>` (omitted parts reset to `disc`/`outside`; `url()` ignored).
        ListStyle => {
            let mut list_type = None;
            let mut position = None;
            for part in value.split_whitespace() {
                if position.is_none() {
                    if let Ok(p) = parse_style_list_style_position(part) {
                        position = Some(p);
                        continue;
                    }
                }
                if list_type.is_none() {
                    if let Ok(t) = parse_style_list_style_type(part) {
                        list_type = Some(t);
                        continue;
                    }
                }
                if part.starts_with("url(") {
                    continue;
                }
                return Err(CssParsingError::InvalidValue(InvalidValueErr(value)));
            }
            Ok(vec![
                CssProperty::ListStyleType(CssPropertyValue::Exact(list_type.unwrap_or_default())),
                CssProperty::ListStylePosition(CssPropertyValue::Exact(
                    position.unwrap_or_default(),
                )),
            ])
        }
        // CSS Fonts 4: delegates to `parse_font_variant_shorthand` (handles `normal`/`none` and ignored spec sub-keywords).
        FontVariant => crate::props::basic::font_shorthand::parse_font_variant_shorthand(value)
            .map_err(CssParsingError::InvalidValue),
    }
}

// Re-add the From implementations for convenience
macro_rules! impl_from_css_prop {
    ($a:ident, $b:ident:: $enum_type:ident) => {
        impl From<$a> for $b {
            fn from(e: $a) -> Self {
                $b::$enum_type(CssPropertyValue::from(e))
            }
        }
    };
}

impl_from_css_prop!(CaretColor, CssProperty::CaretColor);
impl_from_css_prop!(CaretWidth, CssProperty::CaretWidth);
impl_from_css_prop!(CaretAnimationDuration, CssProperty::CaretAnimationDuration);
impl_from_css_prop!(
    SelectionBackgroundColor,
    CssProperty::SelectionBackgroundColor
);
impl_from_css_prop!(SelectionColor, CssProperty::SelectionColor);
impl_from_css_prop!(SelectionRadius, CssProperty::SelectionRadius);
impl_from_css_prop!(StyleTextColor, CssProperty::TextColor);
impl_from_css_prop!(StyleFontSize, CssProperty::FontSize);
impl_from_css_prop!(StyleFontFamilyVec, CssProperty::FontFamily);
impl_from_css_prop!(StyleTextAlign, CssProperty::TextAlign);
impl_from_css_prop!(LayoutTextJustify, CssProperty::TextJustify);
impl_from_css_prop!(StyleVerticalAlign, CssProperty::VerticalAlign);
impl_from_css_prop!(StyleLetterSpacing, CssProperty::LetterSpacing);
impl_from_css_prop!(StyleTextIndent, CssProperty::TextIndent);
impl_from_css_prop!(StyleInitialLetter, CssProperty::InitialLetter);
impl_from_css_prop!(StyleLineClamp, CssProperty::LineClamp);
impl_from_css_prop!(StyleHangingPunctuation, CssProperty::HangingPunctuation);
impl_from_css_prop!(StyleTextCombineUpright, CssProperty::TextCombineUpright);
impl_from_css_prop!(StyleUnicodeBidi, CssProperty::UnicodeBidi);
impl_from_css_prop!(StyleTextBoxTrim, CssProperty::TextBoxTrim);
impl_from_css_prop!(StyleTextBoxEdge, CssProperty::TextBoxEdge);
impl_from_css_prop!(StyleDominantBaseline, CssProperty::DominantBaseline);
impl_from_css_prop!(StyleAlignmentBaseline, CssProperty::AlignmentBaseline);
impl_from_css_prop!(StyleBaselineSource, CssProperty::BaselineSource);
impl_from_css_prop!(StyleLineFitEdge, CssProperty::LineFitEdge);
impl_from_css_prop!(StyleInitialLetterAlign, CssProperty::InitialLetterAlign);
impl_from_css_prop!(StyleInitialLetterWrap, CssProperty::InitialLetterWrap);
impl_from_css_prop!(StyleScrollbarGutter, CssProperty::ScrollbarGutter);
impl_from_css_prop!(StyleOverflowClipMargin, CssProperty::OverflowClipMargin);
impl_from_css_prop!(StyleClipRect, CssProperty::Clip);
impl_from_css_prop!(StyleExclusionMargin, CssProperty::ExclusionMargin);
impl_from_css_prop!(StyleHyphenationLanguage, CssProperty::HyphenationLanguage);
impl_from_css_prop!(StyleLineHeight, CssProperty::LineHeight);
impl_from_css_prop!(StyleWordSpacing, CssProperty::WordSpacing);
impl_from_css_prop!(StyleTabSize, CssProperty::TabSize);
impl_from_css_prop!(StyleCursor, CssProperty::Cursor);
impl_from_css_prop!(LayoutDisplay, CssProperty::Display);
impl_from_css_prop!(LayoutFloat, CssProperty::Float);
impl_from_css_prop!(LayoutBoxSizing, CssProperty::BoxSizing);
impl_from_css_prop!(LayoutWidth, CssProperty::Width);
impl_from_css_prop!(LayoutHeight, CssProperty::Height);
impl_from_css_prop!(LayoutMinWidth, CssProperty::MinWidth);
impl_from_css_prop!(LayoutMinHeight, CssProperty::MinHeight);
impl_from_css_prop!(LayoutMaxWidth, CssProperty::MaxWidth);
impl_from_css_prop!(LayoutMaxHeight, CssProperty::MaxHeight);
impl_from_css_prop!(LayoutPosition, CssProperty::Position);
impl_from_css_prop!(LayoutTop, CssProperty::Top);
impl_from_css_prop!(LayoutRight, CssProperty::Right);
impl_from_css_prop!(LayoutLeft, CssProperty::Left);
impl_from_css_prop!(LayoutInsetBottom, CssProperty::Bottom);
impl_from_css_prop!(LayoutFlexWrap, CssProperty::FlexWrap);
impl_from_css_prop!(LayoutFlexDirection, CssProperty::FlexDirection);
impl_from_css_prop!(LayoutFlexGrow, CssProperty::FlexGrow);
impl_from_css_prop!(LayoutFlexShrink, CssProperty::FlexShrink);
impl_from_css_prop!(LayoutFlexBasis, CssProperty::FlexBasis);
impl_from_css_prop!(LayoutJustifyContent, CssProperty::JustifyContent);
impl_from_css_prop!(LayoutAlignItems, CssProperty::AlignItems);
impl_from_css_prop!(LayoutAlignContent, CssProperty::AlignContent);
impl_from_css_prop!(LayoutColumnGap, CssProperty::ColumnGap);
impl_from_css_prop!(LayoutRowGap, CssProperty::RowGap);
impl_from_css_prop!(LayoutGridAutoFlow, CssProperty::GridAutoFlow);
impl_from_css_prop!(LayoutJustifySelf, CssProperty::JustifySelf);
impl_from_css_prop!(LayoutJustifyItems, CssProperty::JustifyItems);
impl_from_css_prop!(LayoutGap, CssProperty::Gap);
impl_from_css_prop!(LayoutAlignSelf, CssProperty::AlignSelf);
impl_from_css_prop!(LayoutWritingMode, CssProperty::WritingMode);
impl_from_css_prop!(LayoutClear, CssProperty::Clear);

// BackgroundContent uses the standard From pattern
impl_from_css_prop!(StyleBackgroundContentVec, CssProperty::BackgroundContent);

impl_from_css_prop!(StyleBackgroundPositionVec, CssProperty::BackgroundPosition);
impl_from_css_prop!(StyleBackgroundSizeVec, CssProperty::BackgroundSize);
impl_from_css_prop!(StyleBackgroundRepeatVec, CssProperty::BackgroundRepeat);
impl_from_css_prop!(LayoutPaddingTop, CssProperty::PaddingTop);
impl_from_css_prop!(LayoutPaddingLeft, CssProperty::PaddingLeft);
impl_from_css_prop!(LayoutPaddingRight, CssProperty::PaddingRight);
impl_from_css_prop!(LayoutPaddingBottom, CssProperty::PaddingBottom);
impl_from_css_prop!(LayoutPaddingInlineStart, CssProperty::PaddingInlineStart);
impl_from_css_prop!(LayoutPaddingInlineEnd, CssProperty::PaddingInlineEnd);
impl_from_css_prop!(LayoutMarginTop, CssProperty::MarginTop);
impl_from_css_prop!(LayoutMarginLeft, CssProperty::MarginLeft);
impl_from_css_prop!(LayoutMarginRight, CssProperty::MarginRight);
impl_from_css_prop!(LayoutMarginBottom, CssProperty::MarginBottom);
impl_from_css_prop!(StyleBorderTopLeftRadius, CssProperty::BorderTopLeftRadius);
impl_from_css_prop!(StyleBorderTopRightRadius, CssProperty::BorderTopRightRadius);
impl_from_css_prop!(
    StyleBorderBottomLeftRadius,
    CssProperty::BorderBottomLeftRadius
);
impl_from_css_prop!(
    StyleBorderBottomRightRadius,
    CssProperty::BorderBottomRightRadius
);
impl_from_css_prop!(StyleBorderTopColor, CssProperty::BorderTopColor);
impl_from_css_prop!(StyleBorderRightColor, CssProperty::BorderRightColor);
impl_from_css_prop!(StyleBorderLeftColor, CssProperty::BorderLeftColor);
impl_from_css_prop!(StyleBorderBottomColor, CssProperty::BorderBottomColor);
impl_from_css_prop!(StyleBorderTopStyle, CssProperty::BorderTopStyle);
impl_from_css_prop!(StyleBorderRightStyle, CssProperty::BorderRightStyle);
impl_from_css_prop!(StyleBorderLeftStyle, CssProperty::BorderLeftStyle);
impl_from_css_prop!(StyleBorderBottomStyle, CssProperty::BorderBottomStyle);
impl_from_css_prop!(LayoutBorderTopWidth, CssProperty::BorderTopWidth);
impl_from_css_prop!(LayoutBorderRightWidth, CssProperty::BorderRightWidth);
impl_from_css_prop!(LayoutBorderLeftWidth, CssProperty::BorderLeftWidth);
impl_from_css_prop!(LayoutBorderBottomWidth, CssProperty::BorderBottomWidth);
impl_from_css_prop!(LayoutScrollbarWidth, CssProperty::ScrollbarWidth);
impl_from_css_prop!(StyleScrollbarColor, CssProperty::ScrollbarColor);
impl_from_css_prop!(ScrollbarVisibilityMode, CssProperty::ScrollbarVisibility);
impl_from_css_prop!(ScrollbarFadeDelay, CssProperty::ScrollbarFadeDelay);
impl_from_css_prop!(ScrollbarFadeDuration, CssProperty::ScrollbarFadeDuration);
impl_from_css_prop!(StyleOpacity, CssProperty::Opacity);
impl_from_css_prop!(StyleVisibility, CssProperty::Visibility);
impl_from_css_prop!(StyleTransformVec, CssProperty::Transform);
impl_from_css_prop!(StyleTransformOrigin, CssProperty::TransformOrigin);
impl_from_css_prop!(StylePerspectiveOrigin, CssProperty::PerspectiveOrigin);
impl_from_css_prop!(StyleBackfaceVisibility, CssProperty::BackfaceVisibility);
impl_from_css_prop!(StyleAppRegion, CssProperty::AppRegion);
impl_from_css_prop!(
    StyleSpatialNavigationAction,
    CssProperty::SpatialNavigationAction
);
impl_from_css_prop!(
    StyleSpatialNavigationContain,
    CssProperty::SpatialNavigationContain
);
impl_from_css_prop!(
    StyleSpatialNavigationFunction,
    CssProperty::SpatialNavigationFunction
);
impl_from_css_prop!(StyleMixBlendMode, CssProperty::MixBlendMode);
impl_from_css_prop!(StyleHyphens, CssProperty::Hyphens);
impl_from_css_prop!(StyleWordBreak, CssProperty::WordBreak);
impl_from_css_prop!(StyleOverflowWrap, CssProperty::OverflowWrap);
impl_from_css_prop!(StyleLineBreak, CssProperty::LineBreak);
impl_from_css_prop!(StyleTextOverflow, CssProperty::TextOverflow);
impl_from_css_prop!(StyleObjectFit, CssProperty::ObjectFit);
impl_from_css_prop!(StyleObjectPosition, CssProperty::ObjectPosition);
impl_from_css_prop!(StyleAspectRatio, CssProperty::AspectRatio);
impl_from_css_prop!(StyleTextOrientation, CssProperty::TextOrientation);
impl_from_css_prop!(StyleTextAlignLast, CssProperty::TextAlignLast);
impl_from_css_prop!(StyleTextTransform, CssProperty::TextTransform);
impl_from_css_prop!(StyleDirection, CssProperty::Direction);
impl_from_css_prop!(StyleWhiteSpace, CssProperty::WhiteSpace);
impl_from_css_prop!(PageBreak, CssProperty::BreakBefore);
impl_from_css_prop!(BreakInside, CssProperty::BreakInside);
impl_from_css_prop!(Widows, CssProperty::Widows);
impl_from_css_prop!(Orphans, CssProperty::Orphans);
impl_from_css_prop!(BoxDecorationBreak, CssProperty::BoxDecorationBreak);
impl_from_css_prop!(ColumnCount, CssProperty::ColumnCount);
impl_from_css_prop!(ColumnWidth, CssProperty::ColumnWidth);
impl_from_css_prop!(ColumnSpan, CssProperty::ColumnSpan);
impl_from_css_prop!(ColumnFill, CssProperty::ColumnFill);
impl_from_css_prop!(ColumnRuleWidth, CssProperty::ColumnRuleWidth);
impl_from_css_prop!(ColumnRuleStyle, CssProperty::ColumnRuleStyle);
impl_from_css_prop!(ColumnRuleColor, CssProperty::ColumnRuleColor);
impl_from_css_prop!(OutlineWidth, CssProperty::OutlineWidth);
impl_from_css_prop!(OutlineStyle, CssProperty::OutlineStyle);
impl_from_css_prop!(OutlineColor, CssProperty::OutlineColor);
impl_from_css_prop!(OutlineOffset, CssProperty::OutlineOffset);
impl_from_css_prop!(FlowInto, CssProperty::FlowInto);
impl_from_css_prop!(FlowFrom, CssProperty::FlowFrom);
impl_from_css_prop!(WrapThrough, CssProperty::WrapThrough);
impl_from_css_prop!(WrapFlow, CssProperty::WrapFlow);
impl_from_css_prop!(RegionFragment, CssProperty::RegionFragment);
impl_from_css_prop!(ShapeOutside, CssProperty::ShapeOutside);
impl_from_css_prop!(ShapeInside, CssProperty::ShapeInside);
impl_from_css_prop!(ClipPath, CssProperty::ClipPath);
impl_from_css_prop!(ShapeMargin, CssProperty::ShapeMargin);
impl_from_css_prop!(ShapeImageThreshold, CssProperty::ShapeImageThreshold);
impl_from_css_prop!(Content, CssProperty::Content);
impl_from_css_prop!(CounterReset, CssProperty::CounterReset);
impl_from_css_prop!(CounterIncrement, CssProperty::CounterIncrement);
impl_from_css_prop!(StyleListStyleType, CssProperty::ListStyleType);
impl_from_css_prop!(StyleListStylePosition, CssProperty::ListStylePosition);
impl_from_css_prop!(StringSet, CssProperty::StringSet);
impl_from_css_prop!(StyleZoom, CssProperty::Zoom);
impl_from_css_prop!(StyleBackgroundClipVec, CssProperty::BackgroundClip);
impl_from_css_prop!(StyleFontVariantNumeric, CssProperty::FontVariantNumeric);
impl_from_css_prop!(StyleFontVariantCaps, CssProperty::FontVariantCaps);
impl_from_css_prop!(StyleFontFeatureSettings, CssProperty::FontFeatureSettings);
impl_from_css_prop!(StyleFontStretch, CssProperty::FontStretch);
impl_from_css_prop!(StyleFontVariationSettings, CssProperty::FontVariationSettings);
impl_from_css_prop!(StyleFontOpticalSizing, CssProperty::FontOpticalSizing);
impl_from_css_prop!(StyleFontKerning, CssProperty::FontKerning);
impl_from_css_prop!(StyleTextDecorationStyle, CssProperty::TextDecorationStyle);
impl_from_css_prop!(StyleTextUnderlineOffset, CssProperty::TextUnderlineOffset);
impl_from_css_prop!(StyleTextUnderlinePosition, CssProperty::TextUnderlinePosition);
impl_from_css_prop!(StyleTextDecorationColor, CssProperty::TextDecorationColor);
impl_from_css_prop!(StyleTextDecorationThickness, CssProperty::TextDecorationThickness);
impl_from_css_prop!(StyleTextWrap, CssProperty::TextWrap);
impl_from_css_prop!(StyleFontVariantPosition, CssProperty::FontVariantPosition);
impl_from_css_prop!(StyleTextRendering, CssProperty::TextRendering);
impl_from_css_prop!(StyleFontVariantLigatures, CssProperty::FontVariantLigatures);
impl_from_css_prop!(StyleFontVariantEastAsian, CssProperty::FontVariantEastAsian);
impl_from_css_prop!(CounterSet, CssProperty::CounterSet);
impl_from_css_prop!(StyleQuotes, CssProperty::Quotes);
impl_from_css_prop!(StyleBackgroundOriginVec, CssProperty::BackgroundOrigin);
impl_from_css_prop!(LayoutTableLayout, CssProperty::TableLayout);
impl_from_css_prop!(StyleBorderCollapse, CssProperty::BorderCollapse);
impl_from_css_prop!(LayoutBorderSpacing, CssProperty::BorderSpacing);
impl_from_css_prop!(StyleCaptionSide, CssProperty::CaptionSide);
impl_from_css_prop!(StyleEmptyCells, CssProperty::EmptyCells);

/// Returns the resolved color for `background-color` (transparent for `auto`/`none`/`initial`/`unset`,
/// or `None` for cascade-dependent or non-color values).
const fn background_colour_or_none(v: &CssPropertyValue<StyleBackgroundContent>) -> Option<ColorU> {
    match v {
        CssPropertyValue::Exact(StyleBackgroundContent::Color(c)) => Some(*c),
        CssPropertyValue::Auto
        | CssPropertyValue::None
        | CssPropertyValue::Initial
        | CssPropertyValue::Unset => Some(ColorU::TRANSPARENT),
        _ => None,
    }
}

/// A shadow property's value on its way from `from` to `to` at `t`
/// ([`crate::props::style::box_shadow::interpolate_shadow`]): `none`, a
/// keyword or no value is no shadow, and no shadow is `none`.
fn tween_shadow_value(
    from: &StyleBoxShadowValue,
    to: &StyleBoxShadowValue,
    t: f32,
) -> StyleBoxShadowValue {
    let shadow = |v: &StyleBoxShadowValue| v.get_property().map(|s| **s);
    interpolate_shadow(shadow(from).as_ref(), shadow(to).as_ref(), t)
        .map_or(CssPropertyValue::None, |s| CssPropertyValue::Exact(BoxOrStatic::heap(s)))
}

impl CssProperty {
    #[must_use]
    pub const fn key(&self) -> &'static str {
        self.get_type().to_str()
    }

    /// Formats only the property value portion as CSS text without the property key.
    // Every arm delegates to `v.get_css_value_fmt()`, but each `v` is a different
    // `CssPropertyValue<T>` — the identical bodies cannot merge into one or-pattern
    // (mismatched binding types), so clippy::match_same_arms is a false positive here.
    #[allow(clippy::match_same_arms)]
    #[allow(clippy::too_many_lines)]
    // large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
    // property/variant)
    #[must_use]
    pub fn value(&self) -> String {
        match self {
            Self::CaretColor(v) => v.get_css_value_fmt(),
            Self::CaretWidth(v) => v.get_css_value_fmt(),
            Self::CaretAnimationDuration(v) => v.get_css_value_fmt(),
            Self::Animation(v) => v.get_css_value_fmt(),
            Self::AnimationIn(v) => v.get_css_value_fmt(),
            Self::AnimationOut(v) => v.get_css_value_fmt(),
            Self::SelectionBackgroundColor(v) => v.get_css_value_fmt(),
            Self::SelectionColor(v) => v.get_css_value_fmt(),
            Self::SelectionRadius(v) => v.get_css_value_fmt(),
            Self::TextJustify(v) => v.get_css_value_fmt(),
            Self::TextColor(v) => v.get_css_value_fmt(),
            Self::FontSize(v) => v.get_css_value_fmt(),
            Self::FontFamily(v) => v.get_css_value_fmt(),
            Self::TextAlign(v) => v.get_css_value_fmt(),
            Self::LetterSpacing(v) => v.get_css_value_fmt(),
            Self::TextIndent(v) => v.get_css_value_fmt(),
            Self::InitialLetter(v) => v.get_css_value_fmt(),
            Self::LineClamp(v) => v.get_css_value_fmt(),
            Self::HangingPunctuation(v) => v.get_css_value_fmt(),
            Self::TextCombineUpright(v) => v.get_css_value_fmt(),
            Self::UnicodeBidi(v) => v.get_css_value_fmt(),
            Self::TextBoxTrim(v) => v.get_css_value_fmt(),
            Self::TextBoxEdge(v) => v.get_css_value_fmt(),
            Self::DominantBaseline(v) => v.get_css_value_fmt(),
            Self::AlignmentBaseline(v) => v.get_css_value_fmt(),
            Self::BaselineSource(v) => v.get_css_value_fmt(),
            Self::LineFitEdge(v) => v.get_css_value_fmt(),
            Self::InitialLetterAlign(v) => v.get_css_value_fmt(),
            Self::InitialLetterWrap(v) => v.get_css_value_fmt(),
            Self::ScrollbarGutter(v) => v.get_css_value_fmt(),
            Self::OverflowClipMargin(v) => v.get_css_value_fmt(),
            Self::Clip(v) => v.get_css_value_fmt(),
            Self::ExclusionMargin(v) => v.get_css_value_fmt(),
            Self::HyphenationLanguage(v) => v.get_css_value_fmt(),
            Self::LineHeight(v) => v.get_css_value_fmt(),
            Self::WordSpacing(v) => v.get_css_value_fmt(),
            Self::TabSize(v) => v.get_css_value_fmt(),
            Self::Cursor(v) => v.get_css_value_fmt(),
            Self::Display(v) => v.get_css_value_fmt(),
            Self::Float(v) => v.get_css_value_fmt(),
            Self::BoxSizing(v) => v.get_css_value_fmt(),
            Self::Width(v) => v.get_css_value_fmt(),
            Self::Height(v) => v.get_css_value_fmt(),
            Self::MinWidth(v) => v.get_css_value_fmt(),
            Self::MinHeight(v) => v.get_css_value_fmt(),
            Self::MaxWidth(v) => v.get_css_value_fmt(),
            Self::MaxHeight(v) => v.get_css_value_fmt(),
            Self::Position(v) => v.get_css_value_fmt(),
            Self::Top(v) => v.get_css_value_fmt(),
            Self::Right(v) => v.get_css_value_fmt(),
            Self::Left(v) => v.get_css_value_fmt(),
            Self::Bottom(v) => v.get_css_value_fmt(),
            Self::ZIndex(v) => v.get_css_value_fmt(),
            Self::FlexWrap(v) => v.get_css_value_fmt(),
            Self::FlexDirection(v) => v.get_css_value_fmt(),
            Self::FlexGrow(v) => v.get_css_value_fmt(),
            Self::FlexShrink(v) => v.get_css_value_fmt(),
            Self::FlexBasis(v) => v.get_css_value_fmt(),
            Self::JustifyContent(v) => v.get_css_value_fmt(),
            Self::AlignItems(v) => v.get_css_value_fmt(),
            Self::AlignContent(v) => v.get_css_value_fmt(),
            Self::ColumnGap(v) => v.get_css_value_fmt(),
            Self::RowGap(v) => v.get_css_value_fmt(),
            Self::GridTemplateColumns(v) => v.get_css_value_fmt(),
            Self::GridTemplateRows(v) => v.get_css_value_fmt(),
            Self::GridAutoFlow(v) => v.get_css_value_fmt(),
            Self::JustifySelf(v) => v.get_css_value_fmt(),
            Self::JustifyItems(v) => v.get_css_value_fmt(),
            Self::Gap(v) => v.get_css_value_fmt(),
            Self::GridGap(v) => v.get_css_value_fmt(),
            Self::AlignSelf(v) => v.get_css_value_fmt(),
            Self::Font(v) => v.get_css_value_fmt(),
            Self::GridAutoColumns(v) => v.get_css_value_fmt(),
            Self::GridAutoRows(v) => v.get_css_value_fmt(),
            Self::GridColumn(v) => v.get_css_value_fmt(),
            Self::GridRow(v) => v.get_css_value_fmt(),
            Self::GridTemplateAreas(v) => v.get_css_value_fmt(),
            Self::WritingMode(v) => v.get_css_value_fmt(),
            Self::Clear(v) => v.get_css_value_fmt(),
            Self::BackgroundContent(v) => v.get_css_value_fmt(),
            Self::BackgroundPosition(v) => v.get_css_value_fmt(),
            Self::BackgroundSize(v) => v.get_css_value_fmt(),
            Self::BackgroundRepeat(v) => v.get_css_value_fmt(),
            Self::OverflowX(v) => v.get_css_value_fmt(),
            Self::OverflowY(v) => v.get_css_value_fmt(),
            Self::OverflowBlock(v) => v.get_css_value_fmt(),
            Self::OverflowInline(v) => v.get_css_value_fmt(),
            Self::PaddingTop(v) => v.get_css_value_fmt(),
            Self::PaddingLeft(v) => v.get_css_value_fmt(),
            Self::PaddingRight(v) => v.get_css_value_fmt(),
            Self::PaddingBottom(v) => v.get_css_value_fmt(),
            Self::PaddingInlineStart(v) => v.get_css_value_fmt(),
            Self::PaddingInlineEnd(v) => v.get_css_value_fmt(),
            Self::MarginTop(v) => v.get_css_value_fmt(),
            Self::MarginLeft(v) => v.get_css_value_fmt(),
            Self::MarginRight(v) => v.get_css_value_fmt(),
            Self::MarginBottom(v) => v.get_css_value_fmt(),
            Self::BorderTopLeftRadius(v) => v.get_css_value_fmt(),
            Self::BorderTopRightRadius(v) => v.get_css_value_fmt(),
            Self::BorderBottomLeftRadius(v) => v.get_css_value_fmt(),
            Self::BorderBottomRightRadius(v) => v.get_css_value_fmt(),
            Self::BorderTopColor(v) => v.get_css_value_fmt(),
            Self::BorderRightColor(v) => v.get_css_value_fmt(),
            Self::BorderLeftColor(v) => v.get_css_value_fmt(),
            Self::BorderBottomColor(v) => v.get_css_value_fmt(),
            Self::BorderTopStyle(v) => v.get_css_value_fmt(),
            Self::BorderRightStyle(v) => v.get_css_value_fmt(),
            Self::BorderLeftStyle(v) => v.get_css_value_fmt(),
            Self::BorderBottomStyle(v) => v.get_css_value_fmt(),
            Self::BorderTopWidth(v) => v.get_css_value_fmt(),
            Self::BorderRightWidth(v) => v.get_css_value_fmt(),
            Self::BorderLeftWidth(v) => v.get_css_value_fmt(),
            Self::BorderBottomWidth(v) => v.get_css_value_fmt(),
            Self::BoxShadowLeft(v) => v.get_css_value_fmt(),
            Self::BoxShadowRight(v) => v.get_css_value_fmt(),
            Self::BoxShadowTop(v) => v.get_css_value_fmt(),
            Self::BoxShadowBottom(v) => v.get_css_value_fmt(),
            Self::ScrollbarTrack(v) => v.get_css_value_fmt(),
            Self::ScrollbarThumb(v) => v.get_css_value_fmt(),
            Self::ScrollbarButton(v) => v.get_css_value_fmt(),
            Self::ScrollbarCorner(v) => v.get_css_value_fmt(),
            Self::ScrollbarResizer(v) => v.get_css_value_fmt(),
            Self::ScrollbarWidth(v) => v.get_css_value_fmt(),
            Self::OverscrollBehaviorX(v) | Self::OverscrollBehaviorY(v) => v.get_css_value_fmt(),
            Self::ScrollbarColor(v) => v.get_css_value_fmt(),
            Self::ScrollbarVisibility(v) => v.get_css_value_fmt(),
            Self::ScrollbarFadeDelay(v) => v.get_css_value_fmt(),
            Self::ScrollbarFadeDuration(v) => v.get_css_value_fmt(),
            Self::Opacity(v) => v.get_css_value_fmt(),
            Self::Visibility(v) => v.get_css_value_fmt(),
            Self::Transform(v) => v.get_css_value_fmt(),
            Self::TransformOrigin(v) => v.get_css_value_fmt(),
            Self::PerspectiveOrigin(v) => v.get_css_value_fmt(),
            Self::BackfaceVisibility(v) => v.get_css_value_fmt(),
            Self::AppRegion(v) => v.get_css_value_fmt(),
            Self::SpatialNavigationAction(v) => v.get_css_value_fmt(),
            Self::SpatialNavigationContain(v) => v.get_css_value_fmt(),
            Self::SpatialNavigationFunction(v) => v.get_css_value_fmt(),
            Self::MixBlendMode(v) => v.get_css_value_fmt(),
            Self::Filter(v) => v.get_css_value_fmt(),
            Self::BackdropFilter(v) => v.get_css_value_fmt(),
            Self::TextShadow(v) => v.get_css_value_fmt(),
            Self::Hyphens(v) => v.get_css_value_fmt(),
            Self::WordBreak(v) => v.get_css_value_fmt(),
            Self::OverflowWrap(v) => v.get_css_value_fmt(),
            Self::LineBreak(v) => v.get_css_value_fmt(),
            Self::TextOverflow(v) => v.get_css_value_fmt(),
            Self::ObjectFit(v) => v.get_css_value_fmt(),
            Self::ObjectPosition(v) => v.get_css_value_fmt(),
            Self::AspectRatio(v) => v.get_css_value_fmt(),
            Self::TextOrientation(v) => v.get_css_value_fmt(),
            Self::TextAlignLast(v) => v.get_css_value_fmt(),
            Self::TextTransform(v) => v.get_css_value_fmt(),
            Self::Direction(v) => v.get_css_value_fmt(),
            Self::UserSelect(v) => v.get_css_value_fmt(),
            Self::TextDecoration(v) => v.get_css_value_fmt(),
            Self::WhiteSpace(v) => v.get_css_value_fmt(),
            Self::BreakBefore(v) => v.get_css_value_fmt(),
            Self::BreakAfter(v) => v.get_css_value_fmt(),
            Self::BreakInside(v) => v.get_css_value_fmt(),
            Self::Orphans(v) => v.get_css_value_fmt(),
            Self::Widows(v) => v.get_css_value_fmt(),
            Self::BoxDecorationBreak(v) => v.get_css_value_fmt(),
            Self::ColumnCount(v) => v.get_css_value_fmt(),
            Self::ColumnWidth(v) => v.get_css_value_fmt(),
            Self::ColumnSpan(v) => v.get_css_value_fmt(),
            Self::ColumnFill(v) => v.get_css_value_fmt(),
            Self::ColumnRuleWidth(v) => v.get_css_value_fmt(),
            Self::ColumnRuleStyle(v) => v.get_css_value_fmt(),
            Self::ColumnRuleColor(v) => v.get_css_value_fmt(),
            Self::OutlineWidth(v) => v.get_css_value_fmt(),
            Self::OutlineStyle(v) => v.get_css_value_fmt(),
            Self::OutlineColor(v) => v.get_css_value_fmt(),
            Self::OutlineOffset(v) => v.get_css_value_fmt(),
            Self::FlowInto(v) => v.get_css_value_fmt(),
            Self::FlowFrom(v) => v.get_css_value_fmt(),
            Self::WrapThrough(v) => v.get_css_value_fmt(),
            Self::WrapFlow(v) => v.get_css_value_fmt(),
            Self::RegionFragment(v) => v.get_css_value_fmt(),
            Self::ShapeOutside(v) => v.get_css_value_fmt(),
            Self::ShapeInside(v) => v.get_css_value_fmt(),
            Self::ClipPath(v) => v.get_css_value_fmt(),
            Self::ShapeMargin(v) => v.get_css_value_fmt(),
            Self::ShapeImageThreshold(v) => v.get_css_value_fmt(),
            Self::Content(v) => v.get_css_value_fmt(),
            Self::CounterReset(v) => v.get_css_value_fmt(),
            Self::CounterIncrement(v) => v.get_css_value_fmt(),
            Self::ListStyleType(v) => v.get_css_value_fmt(),
            Self::ListStylePosition(v) => v.get_css_value_fmt(),
            Self::StringSet(v) => v.get_css_value_fmt(),
            Self::Zoom(v) => v.get_css_value_fmt(),
            Self::BackgroundClip(v) => v.get_css_value_fmt(),
            Self::FontVariantNumeric(v) => v.get_css_value_fmt(),
            Self::FontVariantCaps(v) => v.get_css_value_fmt(),
            Self::FontFeatureSettings(v) => v.get_css_value_fmt(),
            Self::FontStretch(v) => v.get_css_value_fmt(),
            Self::FontVariationSettings(v) => v.get_css_value_fmt(),
            Self::FontOpticalSizing(v) => v.get_css_value_fmt(),
            Self::FontKerning(v) => v.get_css_value_fmt(),
            Self::TextDecorationStyle(v) => v.get_css_value_fmt(),
            Self::TextUnderlineOffset(v) => v.get_css_value_fmt(),
            Self::TextUnderlinePosition(v) => v.get_css_value_fmt(),
            Self::TextDecorationColor(v) => v.get_css_value_fmt(),
            Self::TextDecorationThickness(v) => v.get_css_value_fmt(),
            Self::TextWrap(v) => v.get_css_value_fmt(),
            Self::FontVariantPosition(v) => v.get_css_value_fmt(),
            Self::TextRendering(v) => v.get_css_value_fmt(),
            Self::FontVariantLigatures(v) => v.get_css_value_fmt(),
            Self::FontVariantEastAsian(v) => v.get_css_value_fmt(),
            Self::FontSynthesisWeight(v) => v.get_css_value_fmt(),
            Self::FontSynthesisStyle(v) => v.get_css_value_fmt(),
            Self::FontSynthesisSmallCaps(v) => v.get_css_value_fmt(),
            Self::FontSynthesisPosition(v) => v.get_css_value_fmt(),
            Self::CounterSet(v) => v.get_css_value_fmt(),
            Self::Quotes(v) => v.get_css_value_fmt(),
            Self::BackgroundOrigin(v) => v.get_css_value_fmt(),
            Self::BackgroundColor(v) => v.get_css_value_fmt(),
            Self::TableLayout(v) => v.get_css_value_fmt(),
            Self::BorderCollapse(v) => v.get_css_value_fmt(),
            Self::BorderSpacing(v) => v.get_css_value_fmt(),
            Self::CaptionSide(v) => v.get_css_value_fmt(),
            Self::EmptyCells(v) => v.get_css_value_fmt(),
            Self::FontWeight(v) => v.get_css_value_fmt(),
            Self::FontStyle(v) => v.get_css_value_fmt(),
            Self::VerticalAlign(v) => v.get_css_value_fmt(),
        }
    }

    /// Formats this declaration as a CSS `key: value` string.
    #[must_use]
    pub fn format_css(&self) -> String {
        format!("{}: {};", self.key(), self.value())
    }

    #[allow(clippy::too_many_lines)]
    // large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
    // property/variant)
    #[must_use]
    pub fn interpolate(
        &self,
        other: &Self,
        t: f32,
        interpolate_resolver: &InterpolateResolver,
    ) -> Self {
        if t <= 0.0 {
            return self.clone();
        } else if t >= 1.0 {
            return other.clone();
        }

        // Map from linear interpolation function to Easing curve
        let t: f32 = interpolate_resolver.interpolate_func.evaluate(f64::from(t));

        let t = t.clamp(0.0, 1.0);

        match (self, other) {
            // Colours mix premultiplied, as CSS mixes them: an ink or an edge
            // that comes in from `transparent` keeps its hue on the way.
            (Self::TextColor(col_start), Self::TextColor(col_end)) => {
                let col_start = col_start.get_property().copied().unwrap_or_default();
                let col_end = col_end.get_property().copied().unwrap_or_default();
                Self::text_color(StyleTextColor {
                    inner: col_start.inner.interpolate_premultiplied(col_end.inner, t),
                })
            }
            (Self::FontSize(fs_start), Self::FontSize(fs_end)) => {
                let fs_start = fs_start.get_property().copied().unwrap_or_default();
                let fs_end = fs_end.get_property().copied().unwrap_or_default();
                Self::font_size(fs_start.interpolate(&fs_end, t))
            }
            (Self::LetterSpacing(ls_start), Self::LetterSpacing(ls_end)) => {
                let ls_start = ls_start.get_property().copied().unwrap_or_default();
                let ls_end = ls_end.get_property().copied().unwrap_or_default();
                Self::letter_spacing(ls_start.interpolate(&ls_end, t))
            }
            (Self::TextIndent(ti_start), Self::TextIndent(ti_end)) => {
                let ti_start = ti_start.get_property().copied().unwrap_or_default();
                let ti_end = ti_end.get_property().copied().unwrap_or_default();
                Self::text_indent(ti_start.interpolate(&ti_end, t))
            }
            (Self::LineHeight(lh_start), Self::LineHeight(lh_end)) => {
                let lh_start = lh_start.get_property().copied().unwrap_or_default();
                let lh_end = lh_end.get_property().copied().unwrap_or_default();
                Self::line_height(lh_start.interpolate(&lh_end, t))
            }
            (Self::WordSpacing(ws_start), Self::WordSpacing(ws_end)) => {
                let ws_start = ws_start.get_property().copied().unwrap_or_default();
                let ws_end = ws_end.get_property().copied().unwrap_or_default();
                Self::word_spacing(ws_start.interpolate(&ws_end, t))
            }
            (Self::TabSize(tw_start), Self::TabSize(tw_end)) => {
                let tw_start = tw_start.get_property().copied().unwrap_or_default();
                let tw_end = tw_end.get_property().copied().unwrap_or_default();
                Self::tab_size(tw_start.interpolate(&tw_end, t))
            }
            (Self::Width(start), Self::Width(end)) => {
                let start =
                    start
                        .get_property()
                        .cloned()
                        .unwrap_or(LayoutWidth::Px(PixelValue::px(
                            interpolate_resolver.current_rect_width,
                        )));
                let end = end.get_property().cloned().unwrap_or_default();
                Self::Width(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::Height(start), Self::Height(end)) => {
                let start =
                    start
                        .get_property()
                        .cloned()
                        .unwrap_or(LayoutHeight::Px(PixelValue::px(
                            interpolate_resolver.current_rect_height,
                        )));
                let end = end.get_property().cloned().unwrap_or_default();
                Self::Height(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MinWidth(start), Self::MinWidth(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MinWidth(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MinHeight(start), Self::MinHeight(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MinHeight(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MaxWidth(start), Self::MaxWidth(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MaxWidth(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MaxHeight(start), Self::MaxHeight(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MaxHeight(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::Top(start), Self::Top(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::Top(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::Right(start), Self::Right(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::Right(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::Left(start), Self::Left(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::Left(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::Bottom(start), Self::Bottom(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::Bottom(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::FlexGrow(start), Self::FlexGrow(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::FlexGrow(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::FlexShrink(start), Self::FlexShrink(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::FlexShrink(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::PaddingTop(start), Self::PaddingTop(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::PaddingTop(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::PaddingLeft(start), Self::PaddingLeft(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::PaddingLeft(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::PaddingRight(start), Self::PaddingRight(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::PaddingRight(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::PaddingBottom(start), Self::PaddingBottom(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::PaddingBottom(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MarginTop(start), Self::MarginTop(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MarginTop(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MarginLeft(start), Self::MarginLeft(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MarginLeft(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MarginRight(start), Self::MarginRight(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MarginRight(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::MarginBottom(start), Self::MarginBottom(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::MarginBottom(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderTopLeftRadius(start), Self::BorderTopLeftRadius(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderTopLeftRadius(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderTopRightRadius(start), Self::BorderTopRightRadius(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderTopRightRadius(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderBottomLeftRadius(start), Self::BorderBottomLeftRadius(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderBottomLeftRadius(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderBottomRightRadius(start), Self::BorderBottomRightRadius(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderBottomRightRadius(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderTopColor(start), Self::BorderTopColor(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderTopColor(CssPropertyValue::Exact(StyleBorderTopColor {
                    inner: start.inner.interpolate_premultiplied(end.inner, t),
                }))
            }
            (Self::BorderRightColor(start), Self::BorderRightColor(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderRightColor(CssPropertyValue::Exact(StyleBorderRightColor {
                    inner: start.inner.interpolate_premultiplied(end.inner, t),
                }))
            }
            (Self::BorderLeftColor(start), Self::BorderLeftColor(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderLeftColor(CssPropertyValue::Exact(StyleBorderLeftColor {
                    inner: start.inner.interpolate_premultiplied(end.inner, t),
                }))
            }
            (Self::BorderBottomColor(start), Self::BorderBottomColor(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderBottomColor(CssPropertyValue::Exact(StyleBorderBottomColor {
                    inner: start.inner.interpolate_premultiplied(end.inner, t),
                }))
            }
            (Self::BorderTopWidth(start), Self::BorderTopWidth(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderTopWidth(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderRightWidth(start), Self::BorderRightWidth(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderRightWidth(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderLeftWidth(start), Self::BorderLeftWidth(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderLeftWidth(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::BorderBottomWidth(start), Self::BorderBottomWidth(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::BorderBottomWidth(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::Opacity(start), Self::Opacity(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::Opacity(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::Zoom(start), Self::Zoom(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::Zoom(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::TransformOrigin(start), Self::TransformOrigin(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::TransformOrigin(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            (Self::PerspectiveOrigin(start), Self::PerspectiveOrigin(end)) => {
                let start = start.get_property().copied().unwrap_or_default();
                let end = end.get_property().copied().unwrap_or_default();
                Self::PerspectiveOrigin(CssPropertyValue::Exact(start.interpolate(&end, t)))
            }
            // Interpolates solid/system colors (unresolved `system:` colors switch discretely;
            // missing values fade against transparent) and background layers via `interpolate_background_layers`.
            (Self::BackgroundColor(start), Self::BackgroundColor(end))
                if matches!(
                    (start, end),
                    (CssPropertyValue::Exact(StyleBackgroundContent::Color(_)), _)
                        | (_, CssPropertyValue::Exact(StyleBackgroundContent::Color(_)))
                ) =>
            {
                match (background_colour_or_none(start), background_colour_or_none(end)) {
                    (Some(a), Some(b)) => Self::background_color(StyleBackgroundContent::Color(
                        a.interpolate_premultiplied(b, t),
                    )),
                    _ if t > 0.5 => other.clone(),
                    _ => self.clone(),
                }
            }
            (Self::BackgroundContent(start), Self::BackgroundContent(end)) => {
                // A fn, not a closure: the returned slice borrows the argument
                // (closures get no input-to-output lifetime elision).
                fn layers(v: &StyleBackgroundContentVecValue) -> &[StyleBackgroundContent] {
                    match v.get_property() {
                        Some(layers) => layers.as_slice(),
                        None => &[],
                    }
                }
                match interpolate_background_layers(
                    layers(start),
                    layers(end),
                    t,
                ) {
                    Some(mid) => Self::background_content(mid.into()),
                    None if t > 0.5 => other.clone(),
                    None => self.clone(),
                }
            }
            // Interpolates box-shadow values (fading added/removed shadows via zero-size transparent twins).
            (Self::BoxShadowLeft(start), Self::BoxShadowLeft(end)) => {
                Self::BoxShadowLeft(tween_shadow_value(start, end, t))
            }
            (Self::BoxShadowRight(start), Self::BoxShadowRight(end)) => {
                Self::BoxShadowRight(tween_shadow_value(start, end, t))
            }
            (Self::BoxShadowTop(start), Self::BoxShadowTop(end)) => {
                Self::BoxShadowTop(tween_shadow_value(start, end, t))
            }
            (Self::BoxShadowBottom(start), Self::BoxShadowBottom(end)) => {
                Self::BoxShadowBottom(tween_shadow_value(start, end, t))
            }
            (Self::TextShadow(start), Self::TextShadow(end)) => {
                Self::TextShadow(tween_shadow_value(start, end, t))
            }
            // Interpolates matching transform function lists per-function; mismatched lists switch at t = 0.5.
            (Self::Transform(start), Self::Transform(end)) => {
                let from: &[StyleTransform] = match start.get_property() {
                    Some(list) => list.as_ref(),
                    None => &[],
                };
                let to: &[StyleTransform] = match end.get_property() {
                    Some(list) => list.as_ref(),
                    None => &[],
                };
                interpolate_transform_lists(from, to, t).map_or_else(
                    || if t > 0.5 { other.clone() } else { self.clone() },
                    |list| {
                        Self::Transform(CssPropertyValue::Exact(StyleTransformVec::from_vec(list)))
                    },
                )
            }
            // BackgroundPosition and BackgroundSize are not interpolated yet.
            (_, _) => {
                // not animatable, fallback
                if t > 0.5 {
                    other.clone()
                } else {
                    self.clone()
                }
            }
        }
    }

    /// The CSS-wide keyword (`initial`, `inherit`, `unset`, `revert`) this declaration's value
    /// is, if it is one.
    #[allow(clippy::too_many_lines)] // one arm per property
    #[allow(clippy::match_same_arms)] // one arm per property in variant order, as `get_type` has
    #[must_use]
    pub const fn css_wide_keyword(&self) -> Option<crate::css::CssWideKeyword> {
        match self {
            Self::CaretColor(v) => v.css_wide_keyword(),
            Self::CaretWidth(v) => v.css_wide_keyword(),
            Self::CaretAnimationDuration(v) => v.css_wide_keyword(),
            Self::Animation(v) => v.css_wide_keyword(),
            Self::AnimationIn(v) => v.css_wide_keyword(),
            Self::AnimationOut(v) => v.css_wide_keyword(),
            Self::SelectionBackgroundColor(v) => v.css_wide_keyword(),
            Self::SelectionColor(v) => v.css_wide_keyword(),
            Self::SelectionRadius(v) => v.css_wide_keyword(),
            Self::TextJustify(v) => v.css_wide_keyword(),
            Self::TextColor(v) => v.css_wide_keyword(),
            Self::FontSize(v) => v.css_wide_keyword(),
            Self::FontFamily(v) => v.css_wide_keyword(),
            Self::FontWeight(v) => v.css_wide_keyword(),
            Self::FontStyle(v) => v.css_wide_keyword(),
            Self::TextAlign(v) => v.css_wide_keyword(),
            Self::VerticalAlign(v) => v.css_wide_keyword(),
            Self::LetterSpacing(v) => v.css_wide_keyword(),
            Self::TextIndent(v) => v.css_wide_keyword(),
            Self::InitialLetter(v) => v.css_wide_keyword(),
            Self::LineClamp(v) => v.css_wide_keyword(),
            Self::HangingPunctuation(v) => v.css_wide_keyword(),
            Self::TextCombineUpright(v) => v.css_wide_keyword(),
            Self::UnicodeBidi(v) => v.css_wide_keyword(),
            Self::TextBoxTrim(v) => v.css_wide_keyword(),
            Self::TextBoxEdge(v) => v.css_wide_keyword(),
            Self::DominantBaseline(v) => v.css_wide_keyword(),
            Self::AlignmentBaseline(v) => v.css_wide_keyword(),
            Self::BaselineSource(v) => v.css_wide_keyword(),
            Self::LineFitEdge(v) => v.css_wide_keyword(),
            Self::InitialLetterAlign(v) => v.css_wide_keyword(),
            Self::InitialLetterWrap(v) => v.css_wide_keyword(),
            Self::ScrollbarGutter(v) => v.css_wide_keyword(),
            Self::OverflowClipMargin(v) => v.css_wide_keyword(),
            Self::Clip(v) => v.css_wide_keyword(),
            Self::ExclusionMargin(v) => v.css_wide_keyword(),
            Self::HyphenationLanguage(v) => v.css_wide_keyword(),
            Self::LineHeight(v) => v.css_wide_keyword(),
            Self::WordSpacing(v) => v.css_wide_keyword(),
            Self::TabSize(v) => v.css_wide_keyword(),
            Self::Cursor(v) => v.css_wide_keyword(),
            Self::Display(v) => v.css_wide_keyword(),
            Self::Float(v) => v.css_wide_keyword(),
            Self::BoxSizing(v) => v.css_wide_keyword(),
            Self::Width(v) => v.css_wide_keyword(),
            Self::Height(v) => v.css_wide_keyword(),
            Self::MinWidth(v) => v.css_wide_keyword(),
            Self::MinHeight(v) => v.css_wide_keyword(),
            Self::MaxWidth(v) => v.css_wide_keyword(),
            Self::MaxHeight(v) => v.css_wide_keyword(),
            Self::Position(v) => v.css_wide_keyword(),
            Self::Top(v) => v.css_wide_keyword(),
            Self::Right(v) => v.css_wide_keyword(),
            Self::Left(v) => v.css_wide_keyword(),
            Self::Bottom(v) => v.css_wide_keyword(),
            Self::ZIndex(v) => v.css_wide_keyword(),
            Self::FlexWrap(v) => v.css_wide_keyword(),
            Self::FlexDirection(v) => v.css_wide_keyword(),
            Self::FlexGrow(v) => v.css_wide_keyword(),
            Self::FlexShrink(v) => v.css_wide_keyword(),
            Self::FlexBasis(v) => v.css_wide_keyword(),
            Self::JustifyContent(v) => v.css_wide_keyword(),
            Self::AlignItems(v) => v.css_wide_keyword(),
            Self::AlignContent(v) => v.css_wide_keyword(),
            Self::ColumnGap(v) => v.css_wide_keyword(),
            Self::RowGap(v) => v.css_wide_keyword(),
            Self::GridTemplateColumns(v) => v.css_wide_keyword(),
            Self::GridTemplateRows(v) => v.css_wide_keyword(),
            Self::GridAutoColumns(v) => v.css_wide_keyword(),
            Self::GridAutoRows(v) => v.css_wide_keyword(),
            Self::GridColumn(v) => v.css_wide_keyword(),
            Self::GridAutoFlow(v) => v.css_wide_keyword(),
            Self::JustifySelf(v) => v.css_wide_keyword(),
            Self::JustifyItems(v) => v.css_wide_keyword(),
            Self::Gap(v) => v.css_wide_keyword(),
            Self::GridGap(v) => v.css_wide_keyword(),
            Self::AlignSelf(v) => v.css_wide_keyword(),
            Self::Font(v) => v.css_wide_keyword(),
            Self::GridRow(v) => v.css_wide_keyword(),
            Self::GridTemplateAreas(v) => v.css_wide_keyword(),
            Self::WritingMode(v) => v.css_wide_keyword(),
            Self::Clear(v) => v.css_wide_keyword(),
            Self::BackgroundContent(v) => v.css_wide_keyword(),
            Self::BackgroundPosition(v) => v.css_wide_keyword(),
            Self::BackgroundSize(v) => v.css_wide_keyword(),
            Self::BackgroundRepeat(v) => v.css_wide_keyword(),
            Self::OverflowX(v) => v.css_wide_keyword(),
            Self::OverflowY(v) => v.css_wide_keyword(),
            Self::OverflowBlock(v) => v.css_wide_keyword(),
            Self::OverflowInline(v) => v.css_wide_keyword(),
            Self::PaddingTop(v) => v.css_wide_keyword(),
            Self::PaddingLeft(v) => v.css_wide_keyword(),
            Self::PaddingRight(v) => v.css_wide_keyword(),
            Self::PaddingBottom(v) => v.css_wide_keyword(),
            Self::PaddingInlineStart(v) => v.css_wide_keyword(),
            Self::PaddingInlineEnd(v) => v.css_wide_keyword(),
            Self::MarginTop(v) => v.css_wide_keyword(),
            Self::MarginLeft(v) => v.css_wide_keyword(),
            Self::MarginRight(v) => v.css_wide_keyword(),
            Self::MarginBottom(v) => v.css_wide_keyword(),
            Self::BorderTopLeftRadius(v) => v.css_wide_keyword(),
            Self::BorderTopRightRadius(v) => v.css_wide_keyword(),
            Self::BorderBottomLeftRadius(v) => v.css_wide_keyword(),
            Self::BorderBottomRightRadius(v) => v.css_wide_keyword(),
            Self::BorderTopColor(v) => v.css_wide_keyword(),
            Self::BorderRightColor(v) => v.css_wide_keyword(),
            Self::BorderLeftColor(v) => v.css_wide_keyword(),
            Self::BorderBottomColor(v) => v.css_wide_keyword(),
            Self::BorderTopStyle(v) => v.css_wide_keyword(),
            Self::BorderRightStyle(v) => v.css_wide_keyword(),
            Self::BorderLeftStyle(v) => v.css_wide_keyword(),
            Self::BorderBottomStyle(v) => v.css_wide_keyword(),
            Self::BorderTopWidth(v) => v.css_wide_keyword(),
            Self::BorderRightWidth(v) => v.css_wide_keyword(),
            Self::BorderLeftWidth(v) => v.css_wide_keyword(),
            Self::BorderBottomWidth(v) => v.css_wide_keyword(),
            Self::BoxShadowLeft(v) => v.css_wide_keyword(),
            Self::BoxShadowRight(v) => v.css_wide_keyword(),
            Self::BoxShadowTop(v) => v.css_wide_keyword(),
            Self::BoxShadowBottom(v) => v.css_wide_keyword(),
            Self::ScrollbarTrack(v) => v.css_wide_keyword(),
            Self::ScrollbarThumb(v) => v.css_wide_keyword(),
            Self::ScrollbarButton(v) => v.css_wide_keyword(),
            Self::ScrollbarCorner(v) => v.css_wide_keyword(),
            Self::ScrollbarResizer(v) => v.css_wide_keyword(),
            Self::ScrollbarWidth(v) => v.css_wide_keyword(),
            Self::OverscrollBehaviorX(v) => v.css_wide_keyword(),
            Self::OverscrollBehaviorY(v) => v.css_wide_keyword(),
            Self::ScrollbarColor(v) => v.css_wide_keyword(),
            Self::ScrollbarVisibility(v) => v.css_wide_keyword(),
            Self::ScrollbarFadeDelay(v) => v.css_wide_keyword(),
            Self::ScrollbarFadeDuration(v) => v.css_wide_keyword(),
            Self::Opacity(v) => v.css_wide_keyword(),
            Self::Visibility(v) => v.css_wide_keyword(),
            Self::Transform(v) => v.css_wide_keyword(),
            Self::PerspectiveOrigin(v) => v.css_wide_keyword(),
            Self::TransformOrigin(v) => v.css_wide_keyword(),
            Self::BackfaceVisibility(v) => v.css_wide_keyword(),
            Self::AppRegion(v) => v.css_wide_keyword(),
            Self::SpatialNavigationAction(v) => v.css_wide_keyword(),
            Self::SpatialNavigationContain(v) => v.css_wide_keyword(),
            Self::SpatialNavigationFunction(v) => v.css_wide_keyword(),
            Self::MixBlendMode(v) => v.css_wide_keyword(),
            Self::Filter(v) => v.css_wide_keyword(),
            Self::BackdropFilter(v) => v.css_wide_keyword(),
            Self::TextShadow(v) => v.css_wide_keyword(),
            Self::WhiteSpace(v) => v.css_wide_keyword(),
            Self::Hyphens(v) => v.css_wide_keyword(),
            Self::WordBreak(v) => v.css_wide_keyword(),
            Self::OverflowWrap(v) => v.css_wide_keyword(),
            Self::LineBreak(v) => v.css_wide_keyword(),
            Self::TextOverflow(v) => v.css_wide_keyword(),
            Self::ObjectFit(v) => v.css_wide_keyword(),
            Self::ObjectPosition(v) => v.css_wide_keyword(),
            Self::AspectRatio(v) => v.css_wide_keyword(),
            Self::TextOrientation(v) => v.css_wide_keyword(),
            Self::TextAlignLast(v) => v.css_wide_keyword(),
            Self::TextTransform(v) => v.css_wide_keyword(),
            Self::Direction(v) => v.css_wide_keyword(),
            Self::UserSelect(v) => v.css_wide_keyword(),
            Self::TextDecoration(v) => v.css_wide_keyword(),
            Self::BreakBefore(v) => v.css_wide_keyword(),
            Self::BreakAfter(v) => v.css_wide_keyword(),
            Self::BreakInside(v) => v.css_wide_keyword(),
            Self::Orphans(v) => v.css_wide_keyword(),
            Self::Widows(v) => v.css_wide_keyword(),
            Self::BoxDecorationBreak(v) => v.css_wide_keyword(),
            Self::ColumnCount(v) => v.css_wide_keyword(),
            Self::ColumnWidth(v) => v.css_wide_keyword(),
            Self::ColumnSpan(v) => v.css_wide_keyword(),
            Self::ColumnFill(v) => v.css_wide_keyword(),
            Self::ColumnRuleWidth(v) => v.css_wide_keyword(),
            Self::ColumnRuleStyle(v) => v.css_wide_keyword(),
            Self::ColumnRuleColor(v) => v.css_wide_keyword(),
            Self::OutlineWidth(v) => v.css_wide_keyword(),
            Self::OutlineStyle(v) => v.css_wide_keyword(),
            Self::OutlineColor(v) => v.css_wide_keyword(),
            Self::OutlineOffset(v) => v.css_wide_keyword(),
            Self::FlowInto(v) => v.css_wide_keyword(),
            Self::FlowFrom(v) => v.css_wide_keyword(),
            Self::WrapThrough(v) => v.css_wide_keyword(),
            Self::WrapFlow(v) => v.css_wide_keyword(),
            Self::RegionFragment(v) => v.css_wide_keyword(),
            Self::ShapeOutside(v) => v.css_wide_keyword(),
            Self::ShapeInside(v) => v.css_wide_keyword(),
            Self::ClipPath(v) => v.css_wide_keyword(),
            Self::ShapeMargin(v) => v.css_wide_keyword(),
            Self::ShapeImageThreshold(v) => v.css_wide_keyword(),
            Self::Content(v) => v.css_wide_keyword(),
            Self::CounterReset(v) => v.css_wide_keyword(),
            Self::CounterIncrement(v) => v.css_wide_keyword(),
            Self::ListStyleType(v) => v.css_wide_keyword(),
            Self::ListStylePosition(v) => v.css_wide_keyword(),
            Self::StringSet(v) => v.css_wide_keyword(),
            Self::Zoom(v) => v.css_wide_keyword(),
            Self::BackgroundClip(v) => v.css_wide_keyword(),
            Self::FontVariantNumeric(v) => v.css_wide_keyword(),
            Self::FontVariantCaps(v) => v.css_wide_keyword(),
            Self::FontFeatureSettings(v) => v.css_wide_keyword(),
            Self::FontStretch(v) => v.css_wide_keyword(),
            Self::FontVariationSettings(v) => v.css_wide_keyword(),
            Self::FontOpticalSizing(v) => v.css_wide_keyword(),
            Self::FontKerning(v) => v.css_wide_keyword(),
            Self::TextDecorationStyle(v) => v.css_wide_keyword(),
            Self::TextUnderlineOffset(v) => v.css_wide_keyword(),
            Self::TextUnderlinePosition(v) => v.css_wide_keyword(),
            Self::TextDecorationColor(v) => v.css_wide_keyword(),
            Self::TextDecorationThickness(v) => v.css_wide_keyword(),
            Self::TextWrap(v) => v.css_wide_keyword(),
            Self::FontVariantPosition(v) => v.css_wide_keyword(),
            Self::TextRendering(v) => v.css_wide_keyword(),
            Self::FontVariantLigatures(v) => v.css_wide_keyword(),
            Self::FontVariantEastAsian(v) => v.css_wide_keyword(),
            Self::FontSynthesisWeight(v) => v.css_wide_keyword(),
            Self::FontSynthesisStyle(v) => v.css_wide_keyword(),
            Self::FontSynthesisSmallCaps(v) => v.css_wide_keyword(),
            Self::FontSynthesisPosition(v) => v.css_wide_keyword(),
            Self::CounterSet(v) => v.css_wide_keyword(),
            Self::Quotes(v) => v.css_wide_keyword(),
            Self::BackgroundOrigin(v) => v.css_wide_keyword(),
            Self::BackgroundColor(v) => v.css_wide_keyword(),
            Self::TableLayout(v) => v.css_wide_keyword(),
            Self::BorderCollapse(v) => v.css_wide_keyword(),
            Self::BorderSpacing(v) => v.css_wide_keyword(),
            Self::CaptionSide(v) => v.css_wide_keyword(),
            Self::EmptyCells(v) => v.css_wide_keyword(),
        }
    }

    /// Return the type (key) of this property as a statically typed enum
    #[allow(clippy::too_many_lines)]
    // large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
    // property/variant)
    #[must_use]
    pub const fn get_type(&self) -> CssPropertyType {
        match &self {
            Self::CaretColor(_) => CssPropertyType::CaretColor,
            Self::CaretWidth(_) => CssPropertyType::CaretWidth,
            Self::CaretAnimationDuration(_) => CssPropertyType::CaretAnimationDuration,
            Self::Animation(_) => CssPropertyType::Animation,
            Self::AnimationIn(_) => CssPropertyType::AnimationIn,
            Self::AnimationOut(_) => CssPropertyType::AnimationOut,
            Self::SelectionBackgroundColor(_) => CssPropertyType::SelectionBackgroundColor,
            Self::SelectionColor(_) => CssPropertyType::SelectionColor,
            Self::SelectionRadius(_) => CssPropertyType::SelectionRadius,

            Self::TextJustify(_) => CssPropertyType::TextJustify,
            Self::TextColor(_) => CssPropertyType::TextColor,
            Self::FontSize(_) => CssPropertyType::FontSize,
            Self::FontFamily(_) => CssPropertyType::FontFamily,
            Self::FontWeight(_) => CssPropertyType::FontWeight,
            Self::FontStyle(_) => CssPropertyType::FontStyle,
            Self::TextAlign(_) => CssPropertyType::TextAlign,
            Self::VerticalAlign(_) => CssPropertyType::VerticalAlign,
            Self::LetterSpacing(_) => CssPropertyType::LetterSpacing,
            Self::TextIndent(_) => CssPropertyType::TextIndent,
            Self::InitialLetter(_) => CssPropertyType::InitialLetter,
            Self::LineClamp(_) => CssPropertyType::LineClamp,
            Self::HangingPunctuation(_) => CssPropertyType::HangingPunctuation,
            Self::TextCombineUpright(_) => CssPropertyType::TextCombineUpright,
            Self::UnicodeBidi(_) => CssPropertyType::UnicodeBidi,
            Self::TextBoxTrim(_) => CssPropertyType::TextBoxTrim,
            Self::TextBoxEdge(_) => CssPropertyType::TextBoxEdge,
            Self::DominantBaseline(_) => CssPropertyType::DominantBaseline,
            Self::AlignmentBaseline(_) => CssPropertyType::AlignmentBaseline,
            Self::BaselineSource(_) => CssPropertyType::BaselineSource,
            Self::LineFitEdge(_) => CssPropertyType::LineFitEdge,
            Self::InitialLetterAlign(_) => CssPropertyType::InitialLetterAlign,
            Self::InitialLetterWrap(_) => CssPropertyType::InitialLetterWrap,
            Self::ScrollbarGutter(_) => CssPropertyType::ScrollbarGutter,
            Self::OverflowClipMargin(_) => CssPropertyType::OverflowClipMargin,
            Self::Clip(_) => CssPropertyType::Clip,
            Self::ExclusionMargin(_) => CssPropertyType::ExclusionMargin,
            Self::HyphenationLanguage(_) => CssPropertyType::HyphenationLanguage,
            Self::LineHeight(_) => CssPropertyType::LineHeight,
            Self::WordSpacing(_) => CssPropertyType::WordSpacing,
            Self::TabSize(_) => CssPropertyType::TabSize,
            Self::Cursor(_) => CssPropertyType::Cursor,
            Self::Display(_) => CssPropertyType::Display,
            Self::Float(_) => CssPropertyType::Float,
            Self::BoxSizing(_) => CssPropertyType::BoxSizing,
            Self::Width(_) => CssPropertyType::Width,
            Self::Height(_) => CssPropertyType::Height,
            Self::MinWidth(_) => CssPropertyType::MinWidth,
            Self::MinHeight(_) => CssPropertyType::MinHeight,
            Self::MaxWidth(_) => CssPropertyType::MaxWidth,
            Self::MaxHeight(_) => CssPropertyType::MaxHeight,
            Self::Position(_) => CssPropertyType::Position,
            Self::Top(_) => CssPropertyType::Top,
            Self::Right(_) => CssPropertyType::Right,
            Self::Left(_) => CssPropertyType::Left,
            Self::Bottom(_) => CssPropertyType::Bottom,
            Self::ZIndex(_) => CssPropertyType::ZIndex,
            Self::FlexWrap(_) => CssPropertyType::FlexWrap,
            Self::FlexDirection(_) => CssPropertyType::FlexDirection,
            Self::FlexGrow(_) => CssPropertyType::FlexGrow,
            Self::FlexShrink(_) => CssPropertyType::FlexShrink,
            Self::FlexBasis(_) => CssPropertyType::FlexBasis,
            Self::JustifyContent(_) => CssPropertyType::JustifyContent,
            Self::AlignItems(_) => CssPropertyType::AlignItems,
            Self::AlignContent(_) => CssPropertyType::AlignContent,
            Self::ColumnGap(_) => CssPropertyType::ColumnGap,
            Self::RowGap(_) => CssPropertyType::RowGap,
            Self::GridTemplateColumns(_) => CssPropertyType::GridTemplateColumns,
            Self::GridTemplateRows(_) => CssPropertyType::GridTemplateRows,
            Self::GridAutoColumns(_) => CssPropertyType::GridAutoColumns,
            Self::GridAutoRows(_) => CssPropertyType::GridAutoRows,
            Self::GridColumn(_) => CssPropertyType::GridColumn,
            Self::GridAutoFlow(_) => CssPropertyType::GridAutoFlow,
            Self::JustifySelf(_) => CssPropertyType::JustifySelf,
            Self::JustifyItems(_) => CssPropertyType::JustifyItems,
            Self::Gap(_) => CssPropertyType::Gap,
            Self::GridGap(_) => CssPropertyType::GridGap,
            Self::AlignSelf(_) => CssPropertyType::AlignSelf,
            Self::Font(_) => CssPropertyType::Font,
            Self::GridRow(_) => CssPropertyType::GridRow,
            Self::GridTemplateAreas(_) => CssPropertyType::GridTemplateAreas,
            Self::WritingMode(_) => CssPropertyType::WritingMode,
            Self::Clear(_) => CssPropertyType::Clear,
            Self::BackgroundContent(_) => CssPropertyType::BackgroundContent,
            Self::BackgroundPosition(_) => CssPropertyType::BackgroundPosition,
            Self::BackgroundSize(_) => CssPropertyType::BackgroundSize,
            Self::BackgroundRepeat(_) => CssPropertyType::BackgroundRepeat,
            Self::OverflowX(_) => CssPropertyType::OverflowX,
            Self::OverflowY(_) => CssPropertyType::OverflowY,
            Self::OverflowBlock(_) => CssPropertyType::OverflowBlock,
            Self::OverflowInline(_) => CssPropertyType::OverflowInline,
            Self::PaddingTop(_) => CssPropertyType::PaddingTop,
            Self::PaddingLeft(_) => CssPropertyType::PaddingLeft,
            Self::PaddingRight(_) => CssPropertyType::PaddingRight,
            Self::PaddingBottom(_) => CssPropertyType::PaddingBottom,
            Self::PaddingInlineStart(_) => CssPropertyType::PaddingInlineStart,
            Self::PaddingInlineEnd(_) => CssPropertyType::PaddingInlineEnd,
            Self::MarginTop(_) => CssPropertyType::MarginTop,
            Self::MarginLeft(_) => CssPropertyType::MarginLeft,
            Self::MarginRight(_) => CssPropertyType::MarginRight,
            Self::MarginBottom(_) => CssPropertyType::MarginBottom,
            Self::BorderTopLeftRadius(_) => CssPropertyType::BorderTopLeftRadius,
            Self::BorderTopRightRadius(_) => CssPropertyType::BorderTopRightRadius,
            Self::BorderBottomLeftRadius(_) => CssPropertyType::BorderBottomLeftRadius,
            Self::BorderBottomRightRadius(_) => CssPropertyType::BorderBottomRightRadius,
            Self::BorderTopColor(_) => CssPropertyType::BorderTopColor,
            Self::BorderRightColor(_) => CssPropertyType::BorderRightColor,
            Self::BorderLeftColor(_) => CssPropertyType::BorderLeftColor,
            Self::BorderBottomColor(_) => CssPropertyType::BorderBottomColor,
            Self::BorderTopStyle(_) => CssPropertyType::BorderTopStyle,
            Self::BorderRightStyle(_) => CssPropertyType::BorderRightStyle,
            Self::BorderLeftStyle(_) => CssPropertyType::BorderLeftStyle,
            Self::BorderBottomStyle(_) => CssPropertyType::BorderBottomStyle,
            Self::BorderTopWidth(_) => CssPropertyType::BorderTopWidth,
            Self::BorderRightWidth(_) => CssPropertyType::BorderRightWidth,
            Self::BorderLeftWidth(_) => CssPropertyType::BorderLeftWidth,
            Self::BorderBottomWidth(_) => CssPropertyType::BorderBottomWidth,
            Self::BoxShadowLeft(_) => CssPropertyType::BoxShadowLeft,
            Self::BoxShadowRight(_) => CssPropertyType::BoxShadowRight,
            Self::BoxShadowTop(_) => CssPropertyType::BoxShadowTop,
            Self::BoxShadowBottom(_) => CssPropertyType::BoxShadowBottom,
            Self::ScrollbarTrack(_) => CssPropertyType::ScrollbarTrack,
            Self::ScrollbarThumb(_) => CssPropertyType::ScrollbarThumb,
            Self::ScrollbarButton(_) => CssPropertyType::ScrollbarButton,
            Self::ScrollbarCorner(_) => CssPropertyType::ScrollbarCorner,
            Self::ScrollbarResizer(_) => CssPropertyType::ScrollbarResizer,
            Self::ScrollbarWidth(_) => CssPropertyType::ScrollbarWidth,
            Self::OverscrollBehaviorX(_) => CssPropertyType::OverscrollBehaviorX,
            Self::OverscrollBehaviorY(_) => CssPropertyType::OverscrollBehaviorY,
            Self::ScrollbarColor(_) => CssPropertyType::ScrollbarColor,
            Self::ScrollbarVisibility(_) => CssPropertyType::ScrollbarVisibility,
            Self::ScrollbarFadeDelay(_) => CssPropertyType::ScrollbarFadeDelay,
            Self::ScrollbarFadeDuration(_) => CssPropertyType::ScrollbarFadeDuration,
            Self::Opacity(_) => CssPropertyType::Opacity,
            Self::Visibility(_) => CssPropertyType::Visibility,
            Self::Transform(_) => CssPropertyType::Transform,
            Self::PerspectiveOrigin(_) => CssPropertyType::PerspectiveOrigin,
            Self::TransformOrigin(_) => CssPropertyType::TransformOrigin,
            Self::BackfaceVisibility(_) => CssPropertyType::BackfaceVisibility,
            Self::AppRegion(_) => CssPropertyType::AppRegion,
            Self::SpatialNavigationAction(_) => CssPropertyType::SpatialNavigationAction,
            Self::SpatialNavigationContain(_) => CssPropertyType::SpatialNavigationContain,
            Self::SpatialNavigationFunction(_) => CssPropertyType::SpatialNavigationFunction,
            Self::MixBlendMode(_) => CssPropertyType::MixBlendMode,
            Self::Filter(_) => CssPropertyType::Filter,
            Self::BackdropFilter(_) => CssPropertyType::BackdropFilter,
            Self::TextShadow(_) => CssPropertyType::TextShadow,
            Self::WhiteSpace(_) => CssPropertyType::WhiteSpace,
            Self::Hyphens(_) => CssPropertyType::Hyphens,
            Self::WordBreak(_) => CssPropertyType::WordBreak,
            Self::OverflowWrap(_) => CssPropertyType::OverflowWrap,
            Self::LineBreak(_) => CssPropertyType::LineBreak,
            Self::TextOverflow(_) => CssPropertyType::TextOverflow,
            Self::ObjectFit(_) => CssPropertyType::ObjectFit,
            Self::ObjectPosition(_) => CssPropertyType::ObjectPosition,
            Self::AspectRatio(_) => CssPropertyType::AspectRatio,
            Self::TextOrientation(_) => CssPropertyType::TextOrientation,
            Self::TextAlignLast(_) => CssPropertyType::TextAlignLast,
            Self::TextTransform(_) => CssPropertyType::TextTransform,
            Self::Direction(_) => CssPropertyType::Direction,
            Self::UserSelect(_) => CssPropertyType::UserSelect,
            Self::TextDecoration(_) => CssPropertyType::TextDecoration,
            Self::BreakBefore(_) => CssPropertyType::BreakBefore,
            Self::BreakAfter(_) => CssPropertyType::BreakAfter,
            Self::BreakInside(_) => CssPropertyType::BreakInside,
            Self::Orphans(_) => CssPropertyType::Orphans,
            Self::Widows(_) => CssPropertyType::Widows,
            Self::BoxDecorationBreak(_) => CssPropertyType::BoxDecorationBreak,
            Self::ColumnCount(_) => CssPropertyType::ColumnCount,
            Self::ColumnWidth(_) => CssPropertyType::ColumnWidth,
            Self::ColumnSpan(_) => CssPropertyType::ColumnSpan,
            Self::ColumnFill(_) => CssPropertyType::ColumnFill,
            Self::ColumnRuleWidth(_) => CssPropertyType::ColumnRuleWidth,
            Self::ColumnRuleStyle(_) => CssPropertyType::ColumnRuleStyle,
            Self::ColumnRuleColor(_) => CssPropertyType::ColumnRuleColor,
            Self::OutlineWidth(_) => CssPropertyType::OutlineWidth,
            Self::OutlineStyle(_) => CssPropertyType::OutlineStyle,
            Self::OutlineColor(_) => CssPropertyType::OutlineColor,
            Self::OutlineOffset(_) => CssPropertyType::OutlineOffset,
            Self::FlowInto(_) => CssPropertyType::FlowInto,
            Self::FlowFrom(_) => CssPropertyType::FlowFrom,
            Self::WrapThrough(_) => CssPropertyType::WrapThrough,
            Self::WrapFlow(_) => CssPropertyType::WrapFlow,
            Self::RegionFragment(_) => CssPropertyType::RegionFragment,
            Self::ShapeOutside(_) => CssPropertyType::ShapeOutside,
            Self::ShapeInside(_) => CssPropertyType::ShapeInside,
            Self::ClipPath(_) => CssPropertyType::ClipPath,
            Self::ShapeMargin(_) => CssPropertyType::ShapeMargin,
            Self::ShapeImageThreshold(_) => CssPropertyType::ShapeImageThreshold,
            Self::Content(_) => CssPropertyType::Content,
            Self::CounterReset(_) => CssPropertyType::CounterReset,
            Self::CounterIncrement(_) => CssPropertyType::CounterIncrement,
            Self::ListStyleType(_) => CssPropertyType::ListStyleType,
            Self::ListStylePosition(_) => CssPropertyType::ListStylePosition,
            Self::StringSet(_) => CssPropertyType::StringSet,
            Self::Zoom(_) => CssPropertyType::Zoom,
            Self::BackgroundClip(_) => CssPropertyType::BackgroundClip,
            Self::FontVariantNumeric(_) => CssPropertyType::FontVariantNumeric,
            Self::FontVariantCaps(_) => CssPropertyType::FontVariantCaps,
            Self::FontFeatureSettings(_) => CssPropertyType::FontFeatureSettings,
            Self::FontStretch(_) => CssPropertyType::FontStretch,
            Self::FontVariationSettings(_) => CssPropertyType::FontVariationSettings,
            Self::FontOpticalSizing(_) => CssPropertyType::FontOpticalSizing,
            Self::FontKerning(_) => CssPropertyType::FontKerning,
            Self::TextDecorationStyle(_) => CssPropertyType::TextDecorationStyle,
            Self::TextUnderlineOffset(_) => CssPropertyType::TextUnderlineOffset,
            Self::TextUnderlinePosition(_) => CssPropertyType::TextUnderlinePosition,
            Self::TextDecorationColor(_) => CssPropertyType::TextDecorationColor,
            Self::TextDecorationThickness(_) => CssPropertyType::TextDecorationThickness,
            Self::TextWrap(_) => CssPropertyType::TextWrap,
            Self::FontVariantPosition(_) => CssPropertyType::FontVariantPosition,
            Self::TextRendering(_) => CssPropertyType::TextRendering,
            Self::FontVariantLigatures(_) => CssPropertyType::FontVariantLigatures,
            Self::FontVariantEastAsian(_) => CssPropertyType::FontVariantEastAsian,
            Self::FontSynthesisWeight(_) => CssPropertyType::FontSynthesisWeight,
            Self::FontSynthesisStyle(_) => CssPropertyType::FontSynthesisStyle,
            Self::FontSynthesisSmallCaps(_) => CssPropertyType::FontSynthesisSmallCaps,
            Self::FontSynthesisPosition(_) => CssPropertyType::FontSynthesisPosition,
            Self::CounterSet(_) => CssPropertyType::CounterSet,
            Self::Quotes(_) => CssPropertyType::Quotes,
            Self::BackgroundOrigin(_) => CssPropertyType::BackgroundOrigin,
            Self::BackgroundColor(_) => CssPropertyType::BackgroundColor,
            Self::TableLayout(_) => CssPropertyType::TableLayout,
            Self::BorderCollapse(_) => CssPropertyType::BorderCollapse,
            Self::BorderSpacing(_) => CssPropertyType::BorderSpacing,
            Self::CaptionSide(_) => CssPropertyType::CaptionSide,
            Self::EmptyCells(_) => CssPropertyType::EmptyCells,
        }
    }

    // const constructors for easier API access

    /// Constructs a `CssProperty` with `CssPropertyValue::None` for `prop_type`.
    #[must_use]
    pub const fn none(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, None)
    }
    /// Constructs a `CssProperty` with `CssPropertyValue::Auto` for `prop_type`.
    #[must_use]
    pub const fn auto(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, Auto)
    }
    /// Constructs a `CssProperty` reset to `CssPropertyValue::Initial` for `prop_type`.
    #[must_use]
    pub const fn initial(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, Initial)
    }
    /// Constructs a `CssProperty` set to `CssPropertyValue::Inherit` for `prop_type`.
    #[must_use]
    pub const fn inherit(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, Inherit)
    }

    /// Constructs an explicit `CssProperty` declaration for CSS `text_color`.
    #[must_use]
    pub const fn text_color(input: StyleTextColor) -> Self {
        Self::TextColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `font_size`.
    #[must_use]
    pub const fn font_size(input: StyleFontSize) -> Self {
        Self::FontSize(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `font_family`.
    #[must_use]
    pub const fn font_family(input: StyleFontFamilyVec) -> Self {
        Self::FontFamily(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `font_weight`.
    #[must_use]
    pub const fn font_weight(input: StyleFontWeight) -> Self {
        Self::FontWeight(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `font_style`.
    #[must_use]
    pub const fn font_style(input: StyleFontStyle) -> Self {
        Self::FontStyle(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `text_align`.
    #[must_use]
    pub const fn text_align(input: StyleTextAlign) -> Self {
        Self::TextAlign(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `text_justify`.
    #[must_use]
    pub const fn text_justify(input: LayoutTextJustify) -> Self {
        Self::TextJustify(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `vertical_align`.
    #[must_use]
    pub const fn vertical_align(input: StyleVerticalAlign) -> Self {
        Self::VerticalAlign(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `letter_spacing`.
    #[must_use]
    pub const fn letter_spacing(input: StyleLetterSpacing) -> Self {
        Self::LetterSpacing(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `text_indent`.
    #[must_use]
    pub const fn text_indent(input: StyleTextIndent) -> Self {
        Self::TextIndent(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `line_height`.
    #[must_use]
    pub const fn line_height(input: StyleLineHeight) -> Self {
        Self::LineHeight(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `word_spacing`.
    #[must_use]
    pub const fn word_spacing(input: StyleWordSpacing) -> Self {
        Self::WordSpacing(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `tab_size`.
    #[must_use]
    pub const fn tab_size(input: StyleTabSize) -> Self {
        Self::TabSize(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `cursor`.
    #[must_use]
    pub const fn cursor(input: StyleCursor) -> Self {
        Self::Cursor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `user_select`.
    #[must_use]
    pub const fn user_select(input: StyleUserSelect) -> Self {
        Self::UserSelect(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `text_decoration`.
    #[must_use]
    pub const fn text_decoration(input: StyleTextDecoration) -> Self {
        Self::TextDecoration(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `display`.
    #[must_use]
    pub const fn display(input: LayoutDisplay) -> Self {
        Self::Display(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `box_sizing`.
    #[must_use]
    pub const fn box_sizing(input: LayoutBoxSizing) -> Self {
        Self::BoxSizing(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `width`.
    #[must_use]
    pub const fn width(input: LayoutWidth) -> Self {
        Self::Width(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `height`.
    #[must_use]
    pub const fn height(input: LayoutHeight) -> Self {
        Self::Height(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `min_width`.
    #[must_use]
    pub const fn min_width(input: LayoutMinWidth) -> Self {
        Self::MinWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `caret_color`.
    #[must_use]
    pub const fn caret_color(input: CaretColor) -> Self {
        Self::CaretColor(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn caret_width(input: CaretWidth) -> Self {
        Self::CaretWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `caret_animation_duration`.
    #[must_use]
    pub const fn caret_animation_duration(input: CaretAnimationDuration) -> Self {
        Self::CaretAnimationDuration(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `selection_background_color`.
    #[must_use]
    pub const fn selection_background_color(input: SelectionBackgroundColor) -> Self {
        Self::SelectionBackgroundColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `selection_color`.
    #[must_use]
    pub const fn selection_color(input: SelectionColor) -> Self {
        Self::SelectionColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `min_height`.
    #[must_use]
    pub const fn min_height(input: LayoutMinHeight) -> Self {
        Self::MinHeight(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `max_width`.
    #[must_use]
    pub const fn max_width(input: LayoutMaxWidth) -> Self {
        Self::MaxWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `max_height`.
    #[must_use]
    pub const fn max_height(input: LayoutMaxHeight) -> Self {
        Self::MaxHeight(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `position`.
    #[must_use]
    pub const fn position(input: LayoutPosition) -> Self {
        Self::Position(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `top`.
    #[must_use]
    pub const fn top(input: LayoutTop) -> Self {
        Self::Top(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `right`.
    #[must_use]
    pub const fn right(input: LayoutRight) -> Self {
        Self::Right(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `left`.
    #[must_use]
    pub const fn left(input: LayoutLeft) -> Self {
        Self::Left(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `bottom`.
    #[must_use]
    pub const fn bottom(input: LayoutInsetBottom) -> Self {
        Self::Bottom(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `z_index`.
    #[must_use]
    pub const fn z_index(input: LayoutZIndex) -> Self {
        Self::ZIndex(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `flex_wrap`.
    #[must_use]
    pub const fn flex_wrap(input: LayoutFlexWrap) -> Self {
        Self::FlexWrap(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `flex_direction`.
    #[must_use]
    pub const fn flex_direction(input: LayoutFlexDirection) -> Self {
        Self::FlexDirection(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `flex_grow`.
    #[must_use]
    pub const fn flex_grow(input: LayoutFlexGrow) -> Self {
        Self::FlexGrow(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `flex_shrink`.
    #[must_use]
    pub const fn flex_shrink(input: LayoutFlexShrink) -> Self {
        Self::FlexShrink(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `justify_content`.
    #[must_use]
    pub const fn justify_content(input: LayoutJustifyContent) -> Self {
        Self::JustifyContent(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `grid_auto_flow`.
    #[must_use]
    pub const fn grid_auto_flow(input: LayoutGridAutoFlow) -> Self {
        Self::GridAutoFlow(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `justify_self`.
    #[must_use]
    pub const fn justify_self(input: LayoutJustifySelf) -> Self {
        Self::JustifySelf(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `justify_items`.
    #[must_use]
    pub const fn justify_items(input: LayoutJustifyItems) -> Self {
        Self::JustifyItems(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `gap`.
    #[must_use]
    pub const fn gap(input: LayoutGap) -> Self {
        Self::Gap(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `grid_gap`.
    #[must_use]
    pub const fn grid_gap(input: LayoutGap) -> Self {
        Self::GridGap(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `align_self`.
    #[must_use]
    pub const fn align_self(input: LayoutAlignSelf) -> Self {
        Self::AlignSelf(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `font`.
    #[must_use]
    pub const fn font(input: StyleFontFamilyVec) -> Self {
        Self::Font(StyleFontValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `align_items`.
    #[must_use]
    pub const fn align_items(input: LayoutAlignItems) -> Self {
        Self::AlignItems(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `align_content`.
    #[must_use]
    pub const fn align_content(input: LayoutAlignContent) -> Self {
        Self::AlignContent(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `background_content`.
    #[must_use]
    pub const fn background_content(input: StyleBackgroundContentVec) -> Self {
        Self::BackgroundContent(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `background_position`.
    #[must_use]
    pub const fn background_position(input: StyleBackgroundPositionVec) -> Self {
        Self::BackgroundPosition(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `background_size`.
    #[must_use]
    pub const fn background_size(input: StyleBackgroundSizeVec) -> Self {
        Self::BackgroundSize(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `background_repeat`.
    #[must_use]
    pub const fn background_repeat(input: StyleBackgroundRepeatVec) -> Self {
        Self::BackgroundRepeat(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `overflow_x`.
    #[must_use]
    pub const fn overflow_x(input: LayoutOverflow) -> Self {
        Self::OverflowX(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `overflow_y`.
    #[must_use]
    pub const fn overflow_y(input: LayoutOverflow) -> Self {
        Self::OverflowY(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn overflow_block(input: LayoutOverflow) -> Self {
        Self::OverflowBlock(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn overflow_inline(input: LayoutOverflow) -> Self {
        Self::OverflowInline(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `padding_top`.
    #[must_use]
    pub const fn padding_top(input: LayoutPaddingTop) -> Self {
        Self::PaddingTop(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `padding_left`.
    #[must_use]
    pub const fn padding_left(input: LayoutPaddingLeft) -> Self {
        Self::PaddingLeft(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `padding_right`.
    #[must_use]
    pub const fn padding_right(input: LayoutPaddingRight) -> Self {
        Self::PaddingRight(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `padding_bottom`.
    #[must_use]
    pub const fn padding_bottom(input: LayoutPaddingBottom) -> Self {
        Self::PaddingBottom(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `margin_top`.
    #[must_use]
    pub const fn margin_top(input: LayoutMarginTop) -> Self {
        Self::MarginTop(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `margin_left`.
    #[must_use]
    pub const fn margin_left(input: LayoutMarginLeft) -> Self {
        Self::MarginLeft(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `margin_right`.
    #[must_use]
    pub const fn margin_right(input: LayoutMarginRight) -> Self {
        Self::MarginRight(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `margin_bottom`.
    #[must_use]
    pub const fn margin_bottom(input: LayoutMarginBottom) -> Self {
        Self::MarginBottom(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_top_left_radius`.
    #[must_use]
    pub const fn border_top_left_radius(input: StyleBorderTopLeftRadius) -> Self {
        Self::BorderTopLeftRadius(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_top_right_radius`.
    #[must_use]
    pub const fn border_top_right_radius(input: StyleBorderTopRightRadius) -> Self {
        Self::BorderTopRightRadius(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_bottom_left_radius`.
    #[must_use]
    pub const fn border_bottom_left_radius(input: StyleBorderBottomLeftRadius) -> Self {
        Self::BorderBottomLeftRadius(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_bottom_right_radius`.
    #[must_use]
    pub const fn border_bottom_right_radius(input: StyleBorderBottomRightRadius) -> Self {
        Self::BorderBottomRightRadius(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_top_color`.
    #[must_use]
    pub const fn border_top_color(input: StyleBorderTopColor) -> Self {
        Self::BorderTopColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_right_color`.
    #[must_use]
    pub const fn border_right_color(input: StyleBorderRightColor) -> Self {
        Self::BorderRightColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_left_color`.
    #[must_use]
    pub const fn border_left_color(input: StyleBorderLeftColor) -> Self {
        Self::BorderLeftColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_bottom_color`.
    #[must_use]
    pub const fn border_bottom_color(input: StyleBorderBottomColor) -> Self {
        Self::BorderBottomColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_top_style`.
    #[must_use]
    pub const fn border_top_style(input: StyleBorderTopStyle) -> Self {
        Self::BorderTopStyle(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_right_style`.
    #[must_use]
    pub const fn border_right_style(input: StyleBorderRightStyle) -> Self {
        Self::BorderRightStyle(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_left_style`.
    #[must_use]
    pub const fn border_left_style(input: StyleBorderLeftStyle) -> Self {
        Self::BorderLeftStyle(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_bottom_style`.
    #[must_use]
    pub const fn border_bottom_style(input: StyleBorderBottomStyle) -> Self {
        Self::BorderBottomStyle(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_top_width`.
    #[must_use]
    pub const fn border_top_width(input: LayoutBorderTopWidth) -> Self {
        Self::BorderTopWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_right_width`.
    #[must_use]
    pub const fn border_right_width(input: LayoutBorderRightWidth) -> Self {
        Self::BorderRightWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_left_width`.
    #[must_use]
    pub const fn border_left_width(input: LayoutBorderLeftWidth) -> Self {
        Self::BorderLeftWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_bottom_width`.
    #[must_use]
    pub const fn border_bottom_width(input: LayoutBorderBottomWidth) -> Self {
        Self::BorderBottomWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `box_shadow_left`.
    #[must_use]
    pub fn box_shadow_left(input: StyleBoxShadow) -> Self {
        Self::BoxShadowLeft(CssPropertyValue::Exact(BoxOrStatic::heap(input)))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `box_shadow_right`.
    #[must_use]
    pub fn box_shadow_right(input: StyleBoxShadow) -> Self {
        Self::BoxShadowRight(CssPropertyValue::Exact(BoxOrStatic::heap(input)))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `box_shadow_top`.
    #[must_use]
    pub fn box_shadow_top(input: StyleBoxShadow) -> Self {
        Self::BoxShadowTop(CssPropertyValue::Exact(BoxOrStatic::heap(input)))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `box_shadow_bottom`.
    #[must_use]
    pub fn box_shadow_bottom(input: StyleBoxShadow) -> Self {
        Self::BoxShadowBottom(CssPropertyValue::Exact(BoxOrStatic::heap(input)))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `opacity`.
    #[must_use]
    pub const fn opacity(input: StyleOpacity) -> Self {
        Self::Opacity(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `visibility`.
    #[must_use]
    pub const fn visibility(input: StyleVisibility) -> Self {
        Self::Visibility(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `transform`.
    #[must_use]
    pub const fn transform(input: StyleTransformVec) -> Self {
        Self::Transform(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `transform_origin`.
    #[must_use]
    pub const fn transform_origin(input: StyleTransformOrigin) -> Self {
        Self::TransformOrigin(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `perspective_origin`.
    #[must_use]
    pub const fn perspective_origin(input: StylePerspectiveOrigin) -> Self {
        Self::PerspectiveOrigin(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `backface_visibility`.
    #[must_use]
    pub const fn backface_visibility(input: StyleBackfaceVisibility) -> Self {
        Self::BackfaceVisibility(CssPropertyValue::Exact(input))
    }

    /// Constructs an explicit `CssProperty` declaration for CSS `break_before`.
    // New DTP const fn constructors
    #[must_use]
    pub const fn break_before(input: PageBreak) -> Self {
        Self::BreakBefore(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `break_after`.
    #[must_use]
    pub const fn break_after(input: PageBreak) -> Self {
        Self::BreakAfter(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `break_inside`.
    #[must_use]
    pub const fn break_inside(input: BreakInside) -> Self {
        Self::BreakInside(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `orphans`.
    #[must_use]
    pub const fn orphans(input: Orphans) -> Self {
        Self::Orphans(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `widows`.
    #[must_use]
    pub const fn widows(input: Widows) -> Self {
        Self::Widows(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `box_decoration_break`.
    #[must_use]
    pub const fn box_decoration_break(input: BoxDecorationBreak) -> Self {
        Self::BoxDecorationBreak(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `column_count`.
    #[must_use]
    pub const fn column_count(input: ColumnCount) -> Self {
        Self::ColumnCount(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `column_width`.
    #[must_use]
    pub const fn column_width(input: ColumnWidth) -> Self {
        Self::ColumnWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `column_span`.
    #[must_use]
    pub const fn column_span(input: ColumnSpan) -> Self {
        Self::ColumnSpan(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `column_fill`.
    #[must_use]
    pub const fn column_fill(input: ColumnFill) -> Self {
        Self::ColumnFill(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `column_rule_width`.
    #[must_use]
    pub const fn column_rule_width(input: ColumnRuleWidth) -> Self {
        Self::ColumnRuleWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `column_rule_style`.
    #[must_use]
    pub const fn column_rule_style(input: ColumnRuleStyle) -> Self {
        Self::ColumnRuleStyle(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `column_rule_color`.
    #[must_use]
    pub const fn column_rule_color(input: ColumnRuleColor) -> Self {
        Self::ColumnRuleColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `outline_width`.
    #[must_use]
    pub const fn outline_width(input: OutlineWidth) -> Self {
        Self::OutlineWidth(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `outline_style`.
    #[must_use]
    pub const fn outline_style(input: OutlineStyle) -> Self {
        Self::OutlineStyle(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `outline_color`.
    #[must_use]
    pub const fn outline_color(input: OutlineColor) -> Self {
        Self::OutlineColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `outline_offset`.
    #[must_use]
    pub const fn outline_offset(input: OutlineOffset) -> Self {
        Self::OutlineOffset(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `flow_into`.
    #[must_use]
    pub const fn flow_into(input: FlowInto) -> Self {
        Self::FlowInto(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `flow_from`.
    #[must_use]
    pub const fn flow_from(input: FlowFrom) -> Self {
        Self::FlowFrom(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `wrap_through`.
    #[must_use]
    pub const fn wrap_through(input: WrapThrough) -> Self {
        Self::WrapThrough(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `wrap_flow`.
    #[must_use]
    pub const fn wrap_flow(input: WrapFlow) -> Self {
        Self::WrapFlow(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `region_fragment`.
    #[must_use]
    pub const fn region_fragment(input: RegionFragment) -> Self {
        Self::RegionFragment(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `shape_outside`.
    #[must_use]
    pub const fn shape_outside(input: ShapeOutside) -> Self {
        Self::ShapeOutside(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `shape_inside`.
    #[must_use]
    pub const fn shape_inside(input: ShapeInside) -> Self {
        Self::ShapeInside(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `clip_path`.
    #[must_use]
    pub const fn clip_path(input: ClipPath) -> Self {
        Self::ClipPath(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `shape_margin`.
    #[must_use]
    pub const fn shape_margin(input: ShapeMargin) -> Self {
        Self::ShapeMargin(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `shape_image_threshold`.
    #[must_use]
    pub const fn shape_image_threshold(input: ShapeImageThreshold) -> Self {
        Self::ShapeImageThreshold(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `content`.
    #[must_use]
    pub const fn content(input: Content) -> Self {
        Self::Content(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `counter_reset`.
    #[must_use]
    pub const fn counter_reset(input: CounterReset) -> Self {
        Self::CounterReset(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `counter_increment`.
    #[must_use]
    pub const fn counter_increment(input: CounterIncrement) -> Self {
        Self::CounterIncrement(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `counter_set`.
    #[must_use]
    pub const fn counter_set(input: CounterSet) -> Self {
        Self::CounterSet(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `quotes`.
    #[must_use]
    pub const fn quotes(input: StyleQuotes) -> Self {
        Self::Quotes(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `background_origin`.
    #[must_use]
    pub const fn background_origin(input: StyleBackgroundOriginVec) -> Self {
        Self::BackgroundOrigin(CssPropertyValue::Exact(input))
    }
    /// `background-color`: `input` is a `Color` or a `SystemColor`.
    #[must_use]
    pub const fn background_color(input: StyleBackgroundContent) -> Self {
        Self::BackgroundColor(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `list_style_type`.
    #[must_use]
    pub const fn list_style_type(input: StyleListStyleType) -> Self {
        Self::ListStyleType(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `list_style_position`.
    #[must_use]
    pub const fn list_style_position(input: StyleListStylePosition) -> Self {
        Self::ListStylePosition(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `string_set`.
    #[must_use]
    pub const fn string_set(input: StringSet) -> Self {
        Self::StringSet(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn zoom(input: StyleZoom) -> Self {
        Self::Zoom(CssPropertyValue::Exact(input))
    }
    /// `background-clip`: one box per layer, in the layers' paint order.
    #[must_use]
    pub const fn background_clip(input: StyleBackgroundClipVec) -> Self {
        Self::BackgroundClip(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `font_variant_numeric`.
    #[must_use]
    pub const fn font_variant_numeric(input: StyleFontVariantNumeric) -> Self {
        Self::FontVariantNumeric(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_variant_caps(input: StyleFontVariantCaps) -> Self {
        Self::FontVariantCaps(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_feature_settings(input: StyleFontFeatureSettings) -> Self {
        Self::FontFeatureSettings(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_stretch(input: StyleFontStretch) -> Self {
        Self::FontStretch(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_variation_settings(input: StyleFontVariationSettings) -> Self {
        Self::FontVariationSettings(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_optical_sizing(input: StyleFontOpticalSizing) -> Self {
        Self::FontOpticalSizing(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_kerning(input: StyleFontKerning) -> Self {
        Self::FontKerning(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn text_decoration_style(input: StyleTextDecorationStyle) -> Self {
        Self::TextDecorationStyle(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn text_underline_offset(input: StyleTextUnderlineOffset) -> Self {
        Self::TextUnderlineOffset(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn text_underline_position(input: StyleTextUnderlinePosition) -> Self {
        Self::TextUnderlinePosition(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn text_decoration_color(input: StyleTextDecorationColor) -> Self {
        Self::TextDecorationColor(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn text_decoration_thickness(input: StyleTextDecorationThickness) -> Self {
        Self::TextDecorationThickness(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn text_wrap(input: StyleTextWrap) -> Self {
        Self::TextWrap(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_variant_position(input: StyleFontVariantPosition) -> Self {
        Self::FontVariantPosition(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn text_rendering(input: StyleTextRendering) -> Self {
        Self::TextRendering(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_variant_ligatures(input: StyleFontVariantLigatures) -> Self {
        Self::FontVariantLigatures(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_variant_east_asian(input: StyleFontVariantEastAsian) -> Self {
        Self::FontVariantEastAsian(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_synthesis_weight(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisWeight(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_synthesis_style(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisStyle(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_synthesis_small_caps(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisSmallCaps(CssPropertyValue::Exact(input))
    }
    #[must_use]
    pub const fn font_synthesis_position(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisPosition(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `table_layout`.
    #[must_use]
    pub const fn table_layout(input: LayoutTableLayout) -> Self {
        Self::TableLayout(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_collapse`.
    #[must_use]
    pub const fn border_collapse(input: StyleBorderCollapse) -> Self {
        Self::BorderCollapse(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `border_spacing`.
    #[must_use]
    pub const fn border_spacing(input: LayoutBorderSpacing) -> Self {
        Self::BorderSpacing(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `caption_side`.
    #[must_use]
    pub const fn caption_side(input: StyleCaptionSide) -> Self {
        Self::CaptionSide(CssPropertyValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `empty_cells`.
    #[must_use]
    pub const fn empty_cells(input: StyleEmptyCells) -> Self {
        Self::EmptyCells(CssPropertyValue::Exact(input))
    }

    #[must_use]
    pub const fn as_z_index(&self) -> Option<&LayoutZIndexValue> {
        match self {
            Self::ZIndex(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_flex_basis(&self) -> Option<&LayoutFlexBasisValue> {
        match self {
            Self::FlexBasis(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_column_gap(&self) -> Option<&LayoutColumnGapValue> {
        match self {
            Self::ColumnGap(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_row_gap(&self) -> Option<&LayoutRowGapValue> {
        match self {
            Self::RowGap(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_grid_template_columns(&self) -> Option<&LayoutGridTemplateColumnsValue> {
        match self {
            Self::GridTemplateColumns(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_grid_template_rows(&self) -> Option<&LayoutGridTemplateRowsValue> {
        match self {
            Self::GridTemplateRows(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_grid_auto_columns(&self) -> Option<&LayoutGridAutoColumnsValue> {
        match self {
            Self::GridAutoColumns(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_grid_auto_rows(&self) -> Option<&LayoutGridAutoRowsValue> {
        match self {
            Self::GridAutoRows(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_grid_column(&self) -> Option<&LayoutGridColumnValue> {
        match self {
            Self::GridColumn(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_grid_row(&self) -> Option<&LayoutGridRowValue> {
        match self {
            Self::GridRow(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_writing_mode(&self) -> Option<&LayoutWritingModeValue> {
        match self {
            Self::WritingMode(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_clear(&self) -> Option<&LayoutClearValue> {
        match self {
            Self::Clear(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_track(&self) -> Option<&StyleBackgroundContentValue> {
        match self {
            Self::ScrollbarTrack(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_thumb(&self) -> Option<&StyleBackgroundContentValue> {
        match self {
            Self::ScrollbarThumb(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_button(&self) -> Option<&StyleBackgroundContentValue> {
        match self {
            Self::ScrollbarButton(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_corner(&self) -> Option<&StyleBackgroundContentValue> {
        match self {
            Self::ScrollbarCorner(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_resizer(&self) -> Option<&StyleBackgroundContentValue> {
        match self {
            Self::ScrollbarResizer(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_visibility(&self) -> Option<&StyleVisibilityValue> {
        match self {
            Self::Visibility(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_background_content(&self) -> Option<&StyleBackgroundContentVecValue> {
        match self {
            Self::BackgroundContent(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_justify(&self) -> Option<&LayoutTextJustifyValue> {
        match self {
            Self::TextJustify(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_caret_color(&self) -> Option<&CaretColorValue> {
        match self {
            Self::CaretColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_caret_width(&self) -> Option<&CaretWidthValue> {
        match self {
            Self::CaretWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_caret_animation_duration(&self) -> Option<&CaretAnimationDurationValue> {
        match self {
            Self::CaretAnimationDuration(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_selection_background_color(&self) -> Option<&SelectionBackgroundColorValue> {
        match self {
            Self::SelectionBackgroundColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_selection_color(&self) -> Option<&SelectionColorValue> {
        match self {
            Self::SelectionColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_selection_radius(&self) -> Option<&SelectionRadiusValue> {
        match self {
            Self::SelectionRadius(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_background_position(&self) -> Option<&StyleBackgroundPositionVecValue> {
        match self {
            Self::BackgroundPosition(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_background_size(&self) -> Option<&StyleBackgroundSizeVecValue> {
        match self {
            Self::BackgroundSize(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_background_repeat(&self) -> Option<&StyleBackgroundRepeatVecValue> {
        match self {
            Self::BackgroundRepeat(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_grid_auto_flow(&self) -> Option<&LayoutGridAutoFlowValue> {
        match self {
            Self::GridAutoFlow(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_justify_self(&self) -> Option<&LayoutJustifySelfValue> {
        match self {
            Self::JustifySelf(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_justify_items(&self) -> Option<&LayoutJustifyItemsValue> {
        match self {
            Self::JustifyItems(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_gap(&self) -> Option<&LayoutGapValue> {
        match self {
            Self::Gap(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_grid_gap(&self) -> Option<&LayoutGapValue> {
        match self {
            Self::GridGap(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_align_self(&self) -> Option<&LayoutAlignSelfValue> {
        match self {
            Self::AlignSelf(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font(&self) -> Option<&StyleFontValue> {
        match self {
            Self::Font(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_size(&self) -> Option<&StyleFontSizeValue> {
        match self {
            Self::FontSize(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_family(&self) -> Option<&StyleFontFamilyVecValue> {
        match self {
            Self::FontFamily(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_weight(&self) -> Option<&StyleFontWeightValue> {
        match self {
            Self::FontWeight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_style(&self) -> Option<&StyleFontStyleValue> {
        match self {
            Self::FontStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_color(&self) -> Option<&StyleTextColorValue> {
        match self {
            Self::TextColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_align(&self) -> Option<&StyleTextAlignValue> {
        match self {
            Self::TextAlign(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_vertical_align(&self) -> Option<&StyleVerticalAlignValue> {
        match self {
            Self::VerticalAlign(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_line_height(&self) -> Option<&StyleLineHeightValue> {
        match self {
            Self::LineHeight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_indent(&self) -> Option<&StyleTextIndentValue> {
        match self {
            Self::TextIndent(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_initial_letter(&self) -> Option<&StyleInitialLetterValue> {
        match self {
            Self::InitialLetter(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_line_clamp(&self) -> Option<&StyleLineClampValue> {
        match self {
            Self::LineClamp(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_hanging_punctuation(&self) -> Option<&StyleHangingPunctuationValue> {
        match self {
            Self::HangingPunctuation(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_combine_upright(&self) -> Option<&StyleTextCombineUprightValue> {
        match self {
            Self::TextCombineUpright(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_unicode_bidi(&self) -> Option<&StyleUnicodeBidiValue> {
        match self {
            Self::UnicodeBidi(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_box_trim(&self) -> Option<&StyleTextBoxTrimValue> {
        match self {
            Self::TextBoxTrim(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_box_edge(&self) -> Option<&StyleTextBoxEdgeValue> {
        match self {
            Self::TextBoxEdge(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_dominant_baseline(&self) -> Option<&StyleDominantBaselineValue> {
        match self {
            Self::DominantBaseline(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_alignment_baseline(&self) -> Option<&StyleAlignmentBaselineValue> {
        match self {
            Self::AlignmentBaseline(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_baseline_source(&self) -> Option<&StyleBaselineSourceValue> {
        match self {
            Self::BaselineSource(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_line_fit_edge(&self) -> Option<&StyleLineFitEdgeValue> {
        match self {
            Self::LineFitEdge(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_initial_letter_align(&self) -> Option<&StyleInitialLetterAlignValue> {
        match self {
            Self::InitialLetterAlign(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_initial_letter_wrap(&self) -> Option<&StyleInitialLetterWrapValue> {
        match self {
            Self::InitialLetterWrap(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_scrollbar_gutter(&self) -> Option<&StyleScrollbarGutterValue> {
        match self {
            Self::ScrollbarGutter(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_overflow_clip_margin(&self) -> Option<&StyleOverflowClipMarginValue> {
        match self {
            Self::OverflowClipMargin(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_clip(&self) -> Option<&StyleClipRectValue> {
        match self {
            Self::Clip(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_exclusion_margin(&self) -> Option<&StyleExclusionMarginValue> {
        match self {
            Self::ExclusionMargin(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_hyphenation_language(&self) -> Option<&StyleHyphenationLanguageValue> {
        match self {
            Self::HyphenationLanguage(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_letter_spacing(&self) -> Option<&StyleLetterSpacingValue> {
        match self {
            Self::LetterSpacing(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_word_spacing(&self) -> Option<&StyleWordSpacingValue> {
        match self {
            Self::WordSpacing(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_tab_size(&self) -> Option<&StyleTabSizeValue> {
        match self {
            Self::TabSize(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_cursor(&self) -> Option<&StyleCursorValue> {
        match self {
            Self::Cursor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_box_shadow_left(&self) -> Option<&StyleBoxShadowValue> {
        match self {
            Self::BoxShadowLeft(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_box_shadow_right(&self) -> Option<&StyleBoxShadowValue> {
        match self {
            Self::BoxShadowRight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_box_shadow_top(&self) -> Option<&StyleBoxShadowValue> {
        match self {
            Self::BoxShadowTop(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_box_shadow_bottom(&self) -> Option<&StyleBoxShadowValue> {
        match self {
            Self::BoxShadowBottom(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_top_color(&self) -> Option<&StyleBorderTopColorValue> {
        match self {
            Self::BorderTopColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_left_color(&self) -> Option<&StyleBorderLeftColorValue> {
        match self {
            Self::BorderLeftColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_right_color(&self) -> Option<&StyleBorderRightColorValue> {
        match self {
            Self::BorderRightColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_bottom_color(&self) -> Option<&StyleBorderBottomColorValue> {
        match self {
            Self::BorderBottomColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_top_style(&self) -> Option<&StyleBorderTopStyleValue> {
        match self {
            Self::BorderTopStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_left_style(&self) -> Option<&StyleBorderLeftStyleValue> {
        match self {
            Self::BorderLeftStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_right_style(&self) -> Option<&StyleBorderRightStyleValue> {
        match self {
            Self::BorderRightStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_bottom_style(&self) -> Option<&StyleBorderBottomStyleValue> {
        match self {
            Self::BorderBottomStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_top_left_radius(&self) -> Option<&StyleBorderTopLeftRadiusValue> {
        match self {
            Self::BorderTopLeftRadius(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_top_right_radius(&self) -> Option<&StyleBorderTopRightRadiusValue> {
        match self {
            Self::BorderTopRightRadius(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_bottom_left_radius(&self) -> Option<&StyleBorderBottomLeftRadiusValue> {
        match self {
            Self::BorderBottomLeftRadius(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_bottom_right_radius(
        &self,
    ) -> Option<&StyleBorderBottomRightRadiusValue> {
        match self {
            Self::BorderBottomRightRadius(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_opacity(&self) -> Option<&StyleOpacityValue> {
        match self {
            Self::Opacity(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_transform(&self) -> Option<&StyleTransformVecValue> {
        match self {
            Self::Transform(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_transform_origin(&self) -> Option<&StyleTransformOriginValue> {
        match self {
            Self::TransformOrigin(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_perspective_origin(&self) -> Option<&StylePerspectiveOriginValue> {
        match self {
            Self::PerspectiveOrigin(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_backface_visibility(&self) -> Option<&StyleBackfaceVisibilityValue> {
        match self {
            Self::BackfaceVisibility(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_spatial_navigation_action(&self) -> Option<&StyleSpatialNavigationActionValue> {
        match self {
            Self::SpatialNavigationAction(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_spatial_navigation_contain(
        &self,
    ) -> Option<&StyleSpatialNavigationContainValue> {
        match self {
            Self::SpatialNavigationContain(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_spatial_navigation_function(
        &self,
    ) -> Option<&StyleSpatialNavigationFunctionValue> {
        match self {
            Self::SpatialNavigationFunction(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_app_region(&self) -> Option<&StyleAppRegionValue> {
        match self {
            Self::AppRegion(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_mix_blend_mode(&self) -> Option<&StyleMixBlendModeValue> {
        match self {
            Self::MixBlendMode(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_filter(&self) -> Option<&StyleFilterVecValue> {
        match self {
            Self::Filter(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_backdrop_filter(&self) -> Option<&StyleFilterVecValue> {
        match self {
            Self::BackdropFilter(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_shadow(&self) -> Option<&StyleBoxShadowValue> {
        match self {
            Self::TextShadow(f) => Some(f),
            _ => None,
        }
    }

    // functions that downcast to the concrete CSS type (layout)

    #[must_use]
    pub const fn as_display(&self) -> Option<&LayoutDisplayValue> {
        match self {
            Self::Display(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_float(&self) -> Option<&LayoutFloatValue> {
        match self {
            Self::Float(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_box_sizing(&self) -> Option<&LayoutBoxSizingValue> {
        match self {
            Self::BoxSizing(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_width(&self) -> Option<&LayoutWidthValue> {
        match self {
            Self::Width(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_height(&self) -> Option<&LayoutHeightValue> {
        match self {
            Self::Height(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_min_width(&self) -> Option<&LayoutMinWidthValue> {
        match self {
            Self::MinWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_min_height(&self) -> Option<&LayoutMinHeightValue> {
        match self {
            Self::MinHeight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_max_width(&self) -> Option<&LayoutMaxWidthValue> {
        match self {
            Self::MaxWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_max_height(&self) -> Option<&LayoutMaxHeightValue> {
        match self {
            Self::MaxHeight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_position(&self) -> Option<&LayoutPositionValue> {
        match self {
            Self::Position(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_top(&self) -> Option<&LayoutTopValue> {
        match self {
            Self::Top(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_bottom(&self) -> Option<&LayoutInsetBottomValue> {
        match self {
            Self::Bottom(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_right(&self) -> Option<&LayoutRightValue> {
        match self {
            Self::Right(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_left(&self) -> Option<&LayoutLeftValue> {
        match self {
            Self::Left(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_padding_top(&self) -> Option<&LayoutPaddingTopValue> {
        match self {
            Self::PaddingTop(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_padding_bottom(&self) -> Option<&LayoutPaddingBottomValue> {
        match self {
            Self::PaddingBottom(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_padding_left(&self) -> Option<&LayoutPaddingLeftValue> {
        match self {
            Self::PaddingLeft(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_padding_right(&self) -> Option<&LayoutPaddingRightValue> {
        match self {
            Self::PaddingRight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_margin_top(&self) -> Option<&LayoutMarginTopValue> {
        match self {
            Self::MarginTop(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_margin_bottom(&self) -> Option<&LayoutMarginBottomValue> {
        match self {
            Self::MarginBottom(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_margin_left(&self) -> Option<&LayoutMarginLeftValue> {
        match self {
            Self::MarginLeft(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_margin_right(&self) -> Option<&LayoutMarginRightValue> {
        match self {
            Self::MarginRight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_top_width(&self) -> Option<&LayoutBorderTopWidthValue> {
        match self {
            Self::BorderTopWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_left_width(&self) -> Option<&LayoutBorderLeftWidthValue> {
        match self {
            Self::BorderLeftWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_right_width(&self) -> Option<&LayoutBorderRightWidthValue> {
        match self {
            Self::BorderRightWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_bottom_width(&self) -> Option<&LayoutBorderBottomWidthValue> {
        match self {
            Self::BorderBottomWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_overflow_x(&self) -> Option<&LayoutOverflowValue> {
        match self {
            Self::OverflowX(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_overflow_y(&self) -> Option<&LayoutOverflowValue> {
        match self {
            Self::OverflowY(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_overflow_block(&self) -> Option<&LayoutOverflowValue> {
        match self {
            Self::OverflowBlock(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_overflow_inline(&self) -> Option<&LayoutOverflowValue> {
        match self {
            Self::OverflowInline(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_flex_direction(&self) -> Option<&LayoutFlexDirectionValue> {
        match self {
            Self::FlexDirection(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_direction(&self) -> Option<&StyleDirectionValue> {
        match self {
            Self::Direction(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_user_select(&self) -> Option<&StyleUserSelectValue> {
        match self {
            Self::UserSelect(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_decoration(&self) -> Option<&StyleTextDecorationValue> {
        match self {
            Self::TextDecoration(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_hyphens(&self) -> Option<&StyleHyphensValue> {
        match self {
            Self::Hyphens(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_word_break(&self) -> Option<&StyleWordBreakValue> {
        match self {
            Self::WordBreak(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_overflow_wrap(&self) -> Option<&StyleOverflowWrapValue> {
        match self {
            Self::OverflowWrap(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_line_break(&self) -> Option<&StyleLineBreakValue> {
        match self {
            Self::LineBreak(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_object_fit(&self) -> Option<&StyleObjectFitValue> {
        match self {
            Self::ObjectFit(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_overflow(&self) -> Option<&StyleTextOverflowValue> {
        match self {
            Self::TextOverflow(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_object_position(&self) -> Option<&StyleObjectPositionValue> {
        match self {
            Self::ObjectPosition(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_aspect_ratio(&self) -> Option<&StyleAspectRatioValue> {
        match self {
            Self::AspectRatio(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_orientation(&self) -> Option<&StyleTextOrientationValue> {
        match self {
            Self::TextOrientation(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_transform(&self) -> Option<&StyleTextTransformValue> {
        match self {
            Self::TextTransform(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_align_last(&self) -> Option<&StyleTextAlignLastValue> {
        match self {
            Self::TextAlignLast(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_white_space(&self) -> Option<&StyleWhiteSpaceValue> {
        match self {
            Self::WhiteSpace(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_flex_wrap(&self) -> Option<&LayoutFlexWrapValue> {
        match self {
            Self::FlexWrap(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_flex_grow(&self) -> Option<&LayoutFlexGrowValue> {
        match self {
            Self::FlexGrow(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_flex_shrink(&self) -> Option<&LayoutFlexShrinkValue> {
        match self {
            Self::FlexShrink(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_justify_content(&self) -> Option<&LayoutJustifyContentValue> {
        match self {
            Self::JustifyContent(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_align_items(&self) -> Option<&LayoutAlignItemsValue> {
        match self {
            Self::AlignItems(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_align_content(&self) -> Option<&LayoutAlignContentValue> {
        match self {
            Self::AlignContent(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_break_before(&self) -> Option<&PageBreakValue> {
        match self {
            Self::BreakBefore(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_break_after(&self) -> Option<&PageBreakValue> {
        match self {
            Self::BreakAfter(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_break_inside(&self) -> Option<&BreakInsideValue> {
        match self {
            Self::BreakInside(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_orphans(&self) -> Option<&OrphansValue> {
        match self {
            Self::Orphans(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_widows(&self) -> Option<&WidowsValue> {
        match self {
            Self::Widows(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_box_decoration_break(&self) -> Option<&BoxDecorationBreakValue> {
        match self {
            Self::BoxDecorationBreak(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_column_count(&self) -> Option<&ColumnCountValue> {
        match self {
            Self::ColumnCount(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_column_width(&self) -> Option<&ColumnWidthValue> {
        match self {
            Self::ColumnWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_column_span(&self) -> Option<&ColumnSpanValue> {
        match self {
            Self::ColumnSpan(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_column_fill(&self) -> Option<&ColumnFillValue> {
        match self {
            Self::ColumnFill(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_column_rule_width(&self) -> Option<&ColumnRuleWidthValue> {
        match self {
            Self::ColumnRuleWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_column_rule_style(&self) -> Option<&ColumnRuleStyleValue> {
        match self {
            Self::ColumnRuleStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_column_rule_color(&self) -> Option<&ColumnRuleColorValue> {
        match self {
            Self::ColumnRuleColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_outline_width(&self) -> Option<&OutlineWidthValue> {
        match self {
            Self::OutlineWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_outline_style(&self) -> Option<&OutlineStyleValue> {
        match self {
            Self::OutlineStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_outline_color(&self) -> Option<&OutlineColorValue> {
        match self {
            Self::OutlineColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_outline_offset(&self) -> Option<&OutlineOffsetValue> {
        match self {
            Self::OutlineOffset(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_flow_into(&self) -> Option<&FlowIntoValue> {
        match self {
            Self::FlowInto(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_flow_from(&self) -> Option<&FlowFromValue> {
        match self {
            Self::FlowFrom(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_wrap_through(&self) -> Option<&WrapThroughValue> {
        match self {
            Self::WrapThrough(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_wrap_flow(&self) -> Option<&WrapFlowValue> {
        match self {
            Self::WrapFlow(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_region_fragment(&self) -> Option<&RegionFragmentValue> {
        match self {
            Self::RegionFragment(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_shape_outside(&self) -> Option<&ShapeOutsideValue> {
        match self {
            Self::ShapeOutside(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_shape_inside(&self) -> Option<&ShapeInsideValue> {
        match self {
            Self::ShapeInside(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_clip_path(&self) -> Option<&ClipPathValue> {
        match self {
            Self::ClipPath(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_shape_margin(&self) -> Option<&ShapeMarginValue> {
        match self {
            Self::ShapeMargin(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_shape_image_threshold(&self) -> Option<&ShapeImageThresholdValue> {
        match self {
            Self::ShapeImageThreshold(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_content(&self) -> Option<&ContentValue> {
        match self {
            Self::Content(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_counter_reset(&self) -> Option<&CounterResetValue> {
        match self {
            Self::CounterReset(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_counter_increment(&self) -> Option<&CounterIncrementValue> {
        match self {
            Self::CounterIncrement(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_counter_set(&self) -> Option<&CounterSetValue> {
        match self {
            Self::CounterSet(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_quotes(&self) -> Option<&StyleQuotesValue> {
        match self {
            Self::Quotes(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_background_origin(&self) -> Option<&StyleBackgroundOriginVecValue> {
        match self {
            Self::BackgroundOrigin(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_background_color(&self) -> Option<&StyleBackgroundContentValue> {
        match self {
            Self::BackgroundColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_list_style_type(&self) -> Option<&StyleListStyleTypeValue> {
        match self {
            Self::ListStyleType(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_list_style_position(&self) -> Option<&StyleListStylePositionValue> {
        match self {
            Self::ListStylePosition(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_string_set(&self) -> Option<&StringSetValue> {
        match self {
            Self::StringSet(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_zoom(&self) -> Option<&StyleZoomValue> {
        match self {
            Self::Zoom(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_background_clip(&self) -> Option<&StyleBackgroundClipVecValue> {
        match self {
            Self::BackgroundClip(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_variant_numeric(&self) -> Option<&StyleFontVariantNumericValue> {
        match self {
            Self::FontVariantNumeric(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_variant_caps(&self) -> Option<&StyleFontVariantCapsValue> {
        match self {
            Self::FontVariantCaps(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_feature_settings(&self) -> Option<&StyleFontFeatureSettingsValue> {
        match self {
            Self::FontFeatureSettings(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_stretch(&self) -> Option<&StyleFontStretchValue> {
        match self {
            Self::FontStretch(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_variation_settings(&self) -> Option<&StyleFontVariationSettingsValue> {
        match self {
            Self::FontVariationSettings(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_optical_sizing(&self) -> Option<&StyleFontOpticalSizingValue> {
        match self {
            Self::FontOpticalSizing(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_kerning(&self) -> Option<&StyleFontKerningValue> {
        match self {
            Self::FontKerning(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_decoration_style(&self) -> Option<&StyleTextDecorationStyleValue> {
        match self {
            Self::TextDecorationStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_underline_offset(&self) -> Option<&StyleTextUnderlineOffsetValue> {
        match self {
            Self::TextUnderlineOffset(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_underline_position(&self) -> Option<&StyleTextUnderlinePositionValue> {
        match self {
            Self::TextUnderlinePosition(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_decoration_color(&self) -> Option<&StyleTextDecorationColorValue> {
        match self {
            Self::TextDecorationColor(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_decoration_thickness(&self) -> Option<&StyleTextDecorationThicknessValue> {
        match self {
            Self::TextDecorationThickness(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_wrap(&self) -> Option<&StyleTextWrapValue> {
        match self {
            Self::TextWrap(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_variant_position(&self) -> Option<&StyleFontVariantPositionValue> {
        match self {
            Self::FontVariantPosition(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_text_rendering(&self) -> Option<&StyleTextRenderingValue> {
        match self {
            Self::TextRendering(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_variant_ligatures(&self) -> Option<&StyleFontVariantLigaturesValue> {
        match self {
            Self::FontVariantLigatures(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_variant_east_asian(&self) -> Option<&StyleFontVariantEastAsianValue> {
        match self {
            Self::FontVariantEastAsian(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_synthesis_weight(&self) -> Option<&StyleFontSynthesisValue> {
        match self {
            Self::FontSynthesisWeight(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_synthesis_style(&self) -> Option<&StyleFontSynthesisValue> {
        match self {
            Self::FontSynthesisStyle(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_synthesis_small_caps(&self) -> Option<&StyleFontSynthesisValue> {
        match self {
            Self::FontSynthesisSmallCaps(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_font_synthesis_position(&self) -> Option<&StyleFontSynthesisValue> {
        match self {
            Self::FontSynthesisPosition(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_table_layout(&self) -> Option<&LayoutTableLayoutValue> {
        match self {
            Self::TableLayout(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_collapse(&self) -> Option<&StyleBorderCollapseValue> {
        match self {
            Self::BorderCollapse(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_border_spacing(&self) -> Option<&LayoutBorderSpacingValue> {
        match self {
            Self::BorderSpacing(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_caption_side(&self) -> Option<&StyleCaptionSideValue> {
        match self {
            Self::CaptionSide(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_empty_cells(&self) -> Option<&StyleEmptyCellsValue> {
        match self {
            Self::EmptyCells(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_overscroll_behavior_x(&self) -> Option<&OverscrollBehaviorValue> {
        match self {
            Self::OverscrollBehaviorX(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_overscroll_behavior_y(&self) -> Option<&OverscrollBehaviorValue> {
        match self {
            Self::OverscrollBehaviorY(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_scrollbar_width(&self) -> Option<&LayoutScrollbarWidthValue> {
        match self {
            Self::ScrollbarWidth(f) => Some(f),
            _ => None,
        }
    }
    #[must_use]
    pub const fn as_scrollbar_color(&self) -> Option<&StyleScrollbarColorValue> {
        match self {
            Self::ScrollbarColor(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_visibility(&self) -> Option<&ScrollbarVisibilityModeValue> {
        match self {
            Self::ScrollbarVisibility(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_fade_delay(&self) -> Option<&ScrollbarFadeDelayValue> {
        match self {
            Self::ScrollbarFadeDelay(f) => Some(f),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_scrollbar_fade_duration(&self) -> Option<&ScrollbarFadeDurationValue> {
        match self {
            Self::ScrollbarFadeDuration(f) => Some(f),
            _ => None,
        }
    }

    /// Returns `true` if this `CssProperty` holds `CssPropertyValue::Initial`.
    // Cross-type dispatch: each `c` is a different `CssPropertyValue<T>`, so the
    // identical `c.is_initial()` bodies can't merge (clippy::match_same_arms FP).
    #[allow(clippy::match_same_arms)]
    #[allow(clippy::too_many_lines)]
    // large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
    // property/variant)
    #[must_use]
    pub const fn is_initial(&self) -> bool {
        use self::CssProperty::{
            AlignContent, AlignItems, AlignSelf, AlignmentBaseline, Animation, AnimationIn,
            AnimationOut, AppRegion, AspectRatio, BackdropFilter, BackfaceVisibility,
            BackgroundContent, BackgroundPosition, BackgroundRepeat, BackgroundSize,
            BaselineSource, BorderBottomColor, BorderBottomLeftRadius, BorderBottomRightRadius,
            BorderBottomStyle, BorderBottomWidth, BorderCollapse, BorderLeftColor, BorderLeftStyle,
            BorderLeftWidth, BorderRightColor, BorderRightStyle, BorderRightWidth, BorderSpacing,
            BorderTopColor, BorderTopLeftRadius, BorderTopRightRadius, BorderTopStyle,
            BorderTopWidth, Bottom, BoxDecorationBreak, BoxShadowBottom, BoxShadowLeft,
            BoxShadowRight, BoxShadowTop, BoxSizing, BreakAfter, BreakBefore, BreakInside,
            CaptionSide, CaretAnimationDuration, CaretColor, CaretWidth, Clear, Clip, ClipPath,
            ColumnCount, ColumnFill, ColumnGap, ColumnRuleColor, ColumnRuleStyle, ColumnRuleWidth,
            ColumnSpan, ColumnWidth, Content, CounterIncrement, CounterReset, Cursor, Direction,
            OutlineColor, OutlineOffset, OutlineStyle, OutlineWidth,
            Display, DominantBaseline, EmptyCells, ExclusionMargin, Filter, FlexBasis,
            FlexDirection, FlexGrow, FlexShrink, FlexWrap, Float, FlowFrom, FlowInto, Font,
            FontFamily, FontSize, FontStyle, FontWeight, Gap, GridAutoColumns, GridAutoFlow,
            GridAutoRows, GridColumn, GridGap, GridRow, GridTemplateAreas, GridTemplateColumns,
            GridTemplateRows, HangingPunctuation, Height, HyphenationLanguage, Hyphens,
            InitialLetter, InitialLetterAlign, InitialLetterWrap, JustifyContent, JustifyItems,
            JustifySelf, Left, LetterSpacing, LineBreak, LineClamp, LineFitEdge, LineHeight,
            ListStylePosition, ListStyleType, MarginBottom, MarginLeft, MarginRight, MarginTop,
            MaxHeight, MaxWidth, MinHeight, MinWidth, MixBlendMode, ObjectFit, ObjectPosition,
            Opacity, Orphans, OverflowBlock, OverflowClipMargin, OverflowInline, OverflowWrap,
            OverflowX, OverflowY, OverscrollBehaviorX, OverscrollBehaviorY, PaddingBottom,
            PaddingInlineEnd, PaddingInlineStart, PaddingLeft, PaddingRight, PaddingTop,
            PerspectiveOrigin, Position, RegionFragment, Right, RowGap, ScrollbarButton,
            ScrollbarColor,
            ScrollbarCorner, ScrollbarFadeDelay, ScrollbarFadeDuration, ScrollbarGutter,
            ScrollbarResizer, ScrollbarThumb, ScrollbarTrack, ScrollbarVisibility, ScrollbarWidth,
            SelectionBackgroundColor, SelectionColor, SelectionRadius, ShapeImageThreshold,
            ShapeInside, ShapeMargin, ShapeOutside, SpatialNavigationAction,
            SpatialNavigationContain, SpatialNavigationFunction, StringSet, TabSize, TableLayout,
            TextAlign, TextAlignLast,
            TextBoxEdge, TextBoxTrim, TextColor, TextCombineUpright, TextDecoration, TextIndent,
            TextJustify, TextOrientation, TextOverflow, TextShadow, TextTransform, Top, Transform,
            TransformOrigin, UnicodeBidi, UserSelect, VerticalAlign, Visibility, WhiteSpace,
            Widows, Width, WordBreak, WordSpacing, WrapFlow, WrapThrough, WritingMode, ZIndex,
            Zoom, BackgroundClip, FontVariantNumeric, FontVariantCaps, FontFeatureSettings, CounterSet,
            Quotes, BackgroundOrigin, BackgroundColor, FontStretch, FontVariationSettings, FontOpticalSizing, FontKerning, TextDecorationStyle, TextUnderlineOffset, TextUnderlinePosition, TextDecorationColor, TextDecorationThickness, TextWrap, FontVariantPosition, TextRendering, FontVariantLigatures, FontVariantEastAsian, FontSynthesisWeight, FontSynthesisStyle, FontSynthesisSmallCaps, FontSynthesisPosition,
        };
        match self {
            CaretColor(c) => c.is_initial(),
            CaretWidth(c) => c.is_initial(),
            CaretAnimationDuration(c) => c.is_initial(),
            Animation(c) => c.is_initial(),
            AnimationIn(c) => c.is_initial(),
            AnimationOut(c) => c.is_initial(),
            SelectionBackgroundColor(c) => c.is_initial(),
            SelectionColor(c) => c.is_initial(),
            SelectionRadius(c) => c.is_initial(),
            TextJustify(c) => c.is_initial(),
            TextColor(c) => c.is_initial(),
            FontSize(c) => c.is_initial(),
            FontFamily(c) => c.is_initial(),
            TextAlign(c) => c.is_initial(),
            LetterSpacing(c) => c.is_initial(),
            TextIndent(c) => c.is_initial(),
            InitialLetter(c) => c.is_initial(),
            LineClamp(c) => c.is_initial(),
            HangingPunctuation(c) => c.is_initial(),
            TextCombineUpright(c) => c.is_initial(),
            UnicodeBidi(c) => c.is_initial(),
            TextBoxTrim(c) => c.is_initial(),
            TextBoxEdge(c) => c.is_initial(),
            DominantBaseline(c) => c.is_initial(),
            AlignmentBaseline(c) => c.is_initial(),
            BaselineSource(c) => c.is_initial(),
            LineFitEdge(c) => c.is_initial(),
            InitialLetterAlign(c) => c.is_initial(),
            InitialLetterWrap(c) => c.is_initial(),
            ScrollbarGutter(c) => c.is_initial(),
            OverflowClipMargin(c) => c.is_initial(),
            Clip(c) => c.is_initial(),
            ExclusionMargin(c) => c.is_initial(),
            HyphenationLanguage(c) => c.is_initial(),
            LineHeight(c) => c.is_initial(),
            WordSpacing(c) => c.is_initial(),
            TabSize(c) => c.is_initial(),
            Cursor(c) => c.is_initial(),
            Display(c) => c.is_initial(),
            Float(c) => c.is_initial(),
            BoxSizing(c) => c.is_initial(),
            Width(c) => c.is_initial(),
            Height(c) => c.is_initial(),
            MinWidth(c) => c.is_initial(),
            MinHeight(c) => c.is_initial(),
            MaxWidth(c) => c.is_initial(),
            MaxHeight(c) => c.is_initial(),
            Position(c) => c.is_initial(),
            Top(c) => c.is_initial(),
            Right(c) => c.is_initial(),
            Left(c) => c.is_initial(),
            Bottom(c) => c.is_initial(),
            ZIndex(c) => c.is_initial(),
            FlexWrap(c) => c.is_initial(),
            FlexDirection(c) => c.is_initial(),
            FlexGrow(c) => c.is_initial(),
            FlexShrink(c) => c.is_initial(),
            FlexBasis(c) => c.is_initial(),
            JustifyContent(c) => c.is_initial(),
            AlignItems(c) => c.is_initial(),
            AlignContent(c) => c.is_initial(),
            ColumnGap(c) => c.is_initial(),
            RowGap(c) => c.is_initial(),
            GridTemplateColumns(c) => c.is_initial(),
            GridTemplateRows(c) => c.is_initial(),
            GridAutoFlow(c) => c.is_initial(),
            JustifySelf(c) => c.is_initial(),
            JustifyItems(c) => c.is_initial(),
            Gap(c) => c.is_initial(),
            GridGap(c) => c.is_initial(),
            AlignSelf(c) => c.is_initial(),
            Font(c) => c.is_initial(),
            GridAutoColumns(c) => c.is_initial(),
            GridAutoRows(c) => c.is_initial(),
            GridColumn(c) => c.is_initial(),
            GridRow(c) => c.is_initial(),
            GridTemplateAreas(c) => c.is_initial(),
            WritingMode(c) => c.is_initial(),
            Clear(c) => c.is_initial(),
            BackgroundContent(c) => c.is_initial(),
            BackgroundPosition(c) => c.is_initial(),
            BackgroundSize(c) => c.is_initial(),
            BackgroundRepeat(c) => c.is_initial(),
            OverflowX(c) => c.is_initial(),
            OverflowY(c) => c.is_initial(),
            OverflowBlock(c) => c.is_initial(),
            OverflowInline(c) => c.is_initial(),
            PaddingTop(c) => c.is_initial(),
            PaddingLeft(c) => c.is_initial(),
            PaddingRight(c) => c.is_initial(),
            PaddingBottom(c) => c.is_initial(),
            PaddingInlineStart(c) => c.is_initial(),
            PaddingInlineEnd(c) => c.is_initial(),
            MarginTop(c) => c.is_initial(),
            MarginLeft(c) => c.is_initial(),
            MarginRight(c) => c.is_initial(),
            MarginBottom(c) => c.is_initial(),
            BorderTopLeftRadius(c) => c.is_initial(),
            BorderTopRightRadius(c) => c.is_initial(),
            BorderBottomLeftRadius(c) => c.is_initial(),
            BorderBottomRightRadius(c) => c.is_initial(),
            BorderTopColor(c) => c.is_initial(),
            BorderRightColor(c) => c.is_initial(),
            BorderLeftColor(c) => c.is_initial(),
            BorderBottomColor(c) => c.is_initial(),
            BorderTopStyle(c) => c.is_initial(),
            BorderRightStyle(c) => c.is_initial(),
            BorderLeftStyle(c) => c.is_initial(),
            BorderBottomStyle(c) => c.is_initial(),
            BorderTopWidth(c) => c.is_initial(),
            BorderRightWidth(c) => c.is_initial(),
            BorderLeftWidth(c) => c.is_initial(),
            BorderBottomWidth(c) => c.is_initial(),
            BoxShadowLeft(c) => c.is_initial(),
            BoxShadowRight(c) => c.is_initial(),
            BoxShadowTop(c) => c.is_initial(),
            BoxShadowBottom(c) => c.is_initial(),
            ScrollbarTrack(c) => c.is_initial(),
            ScrollbarThumb(c) => c.is_initial(),
            ScrollbarButton(c) => c.is_initial(),
            ScrollbarCorner(c) => c.is_initial(),
            ScrollbarResizer(c) => c.is_initial(),
            ScrollbarWidth(c) => c.is_initial(),
            OverscrollBehaviorX(c) | OverscrollBehaviorY(c) => c.is_initial(),
            ScrollbarColor(c) => c.is_initial(),
            ScrollbarVisibility(c) => c.is_initial(),
            ScrollbarFadeDelay(c) => c.is_initial(),
            ScrollbarFadeDuration(c) => c.is_initial(),
            Opacity(c) => c.is_initial(),
            Visibility(c) => c.is_initial(),
            Transform(c) => c.is_initial(),
            TransformOrigin(c) => c.is_initial(),
            PerspectiveOrigin(c) => c.is_initial(),
            AppRegion(c) => c.is_initial(),
            SpatialNavigationAction(c) => c.is_initial(),
            SpatialNavigationContain(c) => c.is_initial(),
            SpatialNavigationFunction(c) => c.is_initial(),
            BackfaceVisibility(c) => c.is_initial(),
            MixBlendMode(c) => c.is_initial(),
            Filter(c) => c.is_initial(),
            BackdropFilter(c) => c.is_initial(),
            TextShadow(c) => c.is_initial(),
            WhiteSpace(c) => c.is_initial(),
            Direction(c) => c.is_initial(),
            UserSelect(c) => c.is_initial(),
            TextDecoration(c) => c.is_initial(),
            Hyphens(c) => c.is_initial(),
            WordBreak(c) => c.is_initial(),
            OverflowWrap(c) => c.is_initial(),
            LineBreak(c) => c.is_initial(),
            TextOverflow(c) => c.is_initial(),
            ObjectFit(c) => c.is_initial(),
            ObjectPosition(c) => c.is_initial(),
            AspectRatio(c) => c.is_initial(),
            TextOrientation(c) => c.is_initial(),
            TextAlignLast(c) => c.is_initial(),
            TextTransform(c) => c.is_initial(),
            BreakBefore(c) => c.is_initial(),
            BreakAfter(c) => c.is_initial(),
            BreakInside(c) => c.is_initial(),
            Orphans(c) => c.is_initial(),
            Widows(c) => c.is_initial(),
            BoxDecorationBreak(c) => c.is_initial(),
            ColumnCount(c) => c.is_initial(),
            ColumnWidth(c) => c.is_initial(),
            ColumnSpan(c) => c.is_initial(),
            ColumnFill(c) => c.is_initial(),
            ColumnRuleWidth(c) => c.is_initial(),
            ColumnRuleStyle(c) => c.is_initial(),
            ColumnRuleColor(c) => c.is_initial(),
            OutlineWidth(c) => c.is_initial(),
            OutlineStyle(c) => c.is_initial(),
            OutlineColor(c) => c.is_initial(),
            OutlineOffset(c) => c.is_initial(),
            FlowInto(c) => c.is_initial(),
            FlowFrom(c) => c.is_initial(),
            WrapThrough(c) => c.is_initial(),
            WrapFlow(c) => c.is_initial(),
            RegionFragment(c) => c.is_initial(),
            ShapeOutside(c) => c.is_initial(),
            ShapeInside(c) => c.is_initial(),
            ClipPath(c) => c.is_initial(),
            ShapeMargin(c) => c.is_initial(),
            ShapeImageThreshold(c) => c.is_initial(),
            Content(c) => c.is_initial(),
            CounterReset(c) => c.is_initial(),
            CounterIncrement(c) => c.is_initial(),
            ListStyleType(c) => c.is_initial(),
            ListStylePosition(c) => c.is_initial(),
            StringSet(c) => c.is_initial(),
            Zoom(c) => c.is_initial(),
            BackgroundClip(c) => c.is_initial(),
            FontVariantNumeric(c) => c.is_initial(),
            FontVariantCaps(c) => c.is_initial(),
            FontFeatureSettings(c) => c.is_initial(),
            FontStretch(c) => c.is_initial(),
            FontVariationSettings(c) => c.is_initial(),
            FontOpticalSizing(c) => c.is_initial(),
            FontKerning(c) => c.is_initial(),
            TextDecorationStyle(c) => c.is_initial(),
            TextUnderlineOffset(c) => c.is_initial(),
            TextUnderlinePosition(c) => c.is_initial(),
            TextDecorationColor(c) => c.is_initial(),
            TextDecorationThickness(c) => c.is_initial(),
            TextWrap(c) => c.is_initial(),
            FontVariantPosition(c) => c.is_initial(),
            TextRendering(c) => c.is_initial(),
            FontVariantLigatures(c) => c.is_initial(),
            FontVariantEastAsian(c) => c.is_initial(),
            FontSynthesisWeight(c) => c.is_initial(),
            FontSynthesisStyle(c) => c.is_initial(),
            FontSynthesisSmallCaps(c) => c.is_initial(),
            FontSynthesisPosition(c) => c.is_initial(),
            CounterSet(c) => c.is_initial(),
            Quotes(c) => c.is_initial(),
            BackgroundOrigin(c) => c.is_initial(),
            BackgroundColor(c) => c.is_initial(),
            TableLayout(c) => c.is_initial(),
            BorderCollapse(c) => c.is_initial(),
            BorderSpacing(c) => c.is_initial(),
            CaptionSide(c) => c.is_initial(),
            EmptyCells(c) => c.is_initial(),
            FontWeight(c) => c.is_initial(),
            FontStyle(c) => c.is_initial(),
            VerticalAlign(c) => c.is_initial(),
        }
    }

    #[must_use]
    pub const fn const_none(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, None)
    }
    #[must_use]
    pub const fn const_auto(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, Auto)
    }
    #[must_use]
    pub const fn const_initial(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, Initial)
    }
    #[must_use]
    pub const fn const_inherit(prop_type: CssPropertyType) -> Self {
        css_property_from_type!(prop_type, Inherit)
    }

    #[must_use]
    pub const fn const_text_color(input: StyleTextColor) -> Self {
        Self::TextColor(StyleTextColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_size(input: StyleFontSize) -> Self {
        Self::FontSize(StyleFontSizeValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_family(input: StyleFontFamilyVec) -> Self {
        Self::FontFamily(StyleFontFamilyVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_align(input: StyleTextAlign) -> Self {
        Self::TextAlign(StyleTextAlignValue::Exact(input))
    }
    #[must_use]
    pub const fn const_vertical_align(input: StyleVerticalAlign) -> Self {
        Self::VerticalAlign(StyleVerticalAlignValue::Exact(input))
    }
    #[must_use]
    pub const fn const_letter_spacing(input: StyleLetterSpacing) -> Self {
        Self::LetterSpacing(StyleLetterSpacingValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_indent(input: StyleTextIndent) -> Self {
        Self::TextIndent(StyleTextIndentValue::Exact(input))
    }
    #[must_use]
    pub const fn const_line_height(input: StyleLineHeight) -> Self {
        Self::LineHeight(StyleLineHeightValue::Exact(input))
    }
    #[must_use]
    pub const fn const_word_spacing(input: StyleWordSpacing) -> Self {
        Self::WordSpacing(StyleWordSpacingValue::Exact(input))
    }
    #[must_use]
    pub const fn const_tab_size(input: StyleTabSize) -> Self {
        Self::TabSize(StyleTabSizeValue::Exact(input))
    }
    #[must_use]
    pub const fn const_cursor(input: StyleCursor) -> Self {
        Self::Cursor(StyleCursorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_display(input: LayoutDisplay) -> Self {
        Self::Display(LayoutDisplayValue::Exact(input))
    }
    /// Constructs an explicit `CssProperty` declaration for CSS `float`.
    #[must_use]
    pub const fn const_float(input: LayoutFloat) -> Self {
        Self::Float(LayoutFloatValue::Exact(input))
    }
    #[must_use]
    pub const fn const_box_sizing(input: LayoutBoxSizing) -> Self {
        Self::BoxSizing(LayoutBoxSizingValue::Exact(input))
    }
    #[must_use]
    pub const fn const_width(input: LayoutWidth) -> Self {
        Self::Width(LayoutWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_height(input: LayoutHeight) -> Self {
        Self::Height(LayoutHeightValue::Exact(input))
    }
    #[must_use]
    pub const fn const_min_width(input: LayoutMinWidth) -> Self {
        Self::MinWidth(LayoutMinWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_min_height(input: LayoutMinHeight) -> Self {
        Self::MinHeight(LayoutMinHeightValue::Exact(input))
    }
    #[must_use]
    pub const fn const_max_width(input: LayoutMaxWidth) -> Self {
        Self::MaxWidth(LayoutMaxWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_max_height(input: LayoutMaxHeight) -> Self {
        Self::MaxHeight(LayoutMaxHeightValue::Exact(input))
    }
    #[must_use]
    pub const fn const_position(input: LayoutPosition) -> Self {
        Self::Position(LayoutPositionValue::Exact(input))
    }
    #[must_use]
    pub const fn const_z_index(input: LayoutZIndex) -> Self {
        Self::ZIndex(LayoutZIndexValue::Exact(input))
    }
    #[must_use]
    pub const fn const_top(input: LayoutTop) -> Self {
        Self::Top(LayoutTopValue::Exact(input))
    }
    #[must_use]
    pub const fn const_right(input: LayoutRight) -> Self {
        Self::Right(LayoutRightValue::Exact(input))
    }
    #[must_use]
    pub const fn const_left(input: LayoutLeft) -> Self {
        Self::Left(LayoutLeftValue::Exact(input))
    }
    #[must_use]
    pub const fn const_bottom(input: LayoutInsetBottom) -> Self {
        Self::Bottom(LayoutInsetBottomValue::Exact(input))
    }
    #[must_use]
    pub const fn const_flex_wrap(input: LayoutFlexWrap) -> Self {
        Self::FlexWrap(LayoutFlexWrapValue::Exact(input))
    }
    #[must_use]
    pub const fn const_flex_direction(input: LayoutFlexDirection) -> Self {
        Self::FlexDirection(LayoutFlexDirectionValue::Exact(input))
    }
    #[must_use]
    pub const fn const_flex_grow(input: LayoutFlexGrow) -> Self {
        Self::FlexGrow(LayoutFlexGrowValue::Exact(input))
    }
    #[must_use]
    pub const fn const_flex_shrink(input: LayoutFlexShrink) -> Self {
        Self::FlexShrink(LayoutFlexShrinkValue::Exact(input))
    }
    #[must_use]
    pub const fn const_justify_content(input: LayoutJustifyContent) -> Self {
        Self::JustifyContent(LayoutJustifyContentValue::Exact(input))
    }
    #[must_use]
    pub const fn const_align_items(input: LayoutAlignItems) -> Self {
        Self::AlignItems(LayoutAlignItemsValue::Exact(input))
    }
    #[must_use]
    pub const fn const_align_content(input: LayoutAlignContent) -> Self {
        Self::AlignContent(LayoutAlignContentValue::Exact(input))
    }
    #[must_use]
    pub const fn const_background_content(input: StyleBackgroundContentVec) -> Self {
        Self::BackgroundContent(StyleBackgroundContentVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_background_position(input: StyleBackgroundPositionVec) -> Self {
        Self::BackgroundPosition(StyleBackgroundPositionVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_background_size(input: StyleBackgroundSizeVec) -> Self {
        Self::BackgroundSize(StyleBackgroundSizeVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_background_repeat(input: StyleBackgroundRepeatVec) -> Self {
        Self::BackgroundRepeat(StyleBackgroundRepeatVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_overflow_x(input: LayoutOverflow) -> Self {
        Self::OverflowX(LayoutOverflowValue::Exact(input))
    }
    #[must_use]
    pub const fn const_overflow_y(input: LayoutOverflow) -> Self {
        Self::OverflowY(LayoutOverflowValue::Exact(input))
    }
    #[must_use]
    pub const fn const_overflow_block(input: LayoutOverflow) -> Self {
        Self::OverflowBlock(LayoutOverflowValue::Exact(input))
    }
    #[must_use]
    pub const fn const_overflow_inline(input: LayoutOverflow) -> Self {
        Self::OverflowInline(LayoutOverflowValue::Exact(input))
    }
    #[must_use]
    pub const fn const_padding_top(input: LayoutPaddingTop) -> Self {
        Self::PaddingTop(LayoutPaddingTopValue::Exact(input))
    }
    #[must_use]
    pub const fn const_padding_left(input: LayoutPaddingLeft) -> Self {
        Self::PaddingLeft(LayoutPaddingLeftValue::Exact(input))
    }
    #[must_use]
    pub const fn const_padding_right(input: LayoutPaddingRight) -> Self {
        Self::PaddingRight(LayoutPaddingRightValue::Exact(input))
    }
    #[must_use]
    pub const fn const_padding_bottom(input: LayoutPaddingBottom) -> Self {
        Self::PaddingBottom(LayoutPaddingBottomValue::Exact(input))
    }
    #[must_use]
    pub const fn const_margin_top(input: LayoutMarginTop) -> Self {
        Self::MarginTop(LayoutMarginTopValue::Exact(input))
    }
    #[must_use]
    pub const fn const_margin_left(input: LayoutMarginLeft) -> Self {
        Self::MarginLeft(LayoutMarginLeftValue::Exact(input))
    }
    #[must_use]
    pub const fn const_margin_right(input: LayoutMarginRight) -> Self {
        Self::MarginRight(LayoutMarginRightValue::Exact(input))
    }
    #[must_use]
    pub const fn const_margin_bottom(input: LayoutMarginBottom) -> Self {
        Self::MarginBottom(LayoutMarginBottomValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_top_left_radius(input: StyleBorderTopLeftRadius) -> Self {
        Self::BorderTopLeftRadius(StyleBorderTopLeftRadiusValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_top_right_radius(input: StyleBorderTopRightRadius) -> Self {
        Self::BorderTopRightRadius(StyleBorderTopRightRadiusValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_bottom_left_radius(input: StyleBorderBottomLeftRadius) -> Self {
        Self::BorderBottomLeftRadius(StyleBorderBottomLeftRadiusValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_bottom_right_radius(input: StyleBorderBottomRightRadius) -> Self {
        Self::BorderBottomRightRadius(StyleBorderBottomRightRadiusValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_top_color(input: StyleBorderTopColor) -> Self {
        Self::BorderTopColor(StyleBorderTopColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_right_color(input: StyleBorderRightColor) -> Self {
        Self::BorderRightColor(StyleBorderRightColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_left_color(input: StyleBorderLeftColor) -> Self {
        Self::BorderLeftColor(StyleBorderLeftColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_bottom_color(input: StyleBorderBottomColor) -> Self {
        Self::BorderBottomColor(StyleBorderBottomColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_top_style(input: StyleBorderTopStyle) -> Self {
        Self::BorderTopStyle(StyleBorderTopStyleValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_right_style(input: StyleBorderRightStyle) -> Self {
        Self::BorderRightStyle(StyleBorderRightStyleValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_left_style(input: StyleBorderLeftStyle) -> Self {
        Self::BorderLeftStyle(StyleBorderLeftStyleValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_bottom_style(input: StyleBorderBottomStyle) -> Self {
        Self::BorderBottomStyle(StyleBorderBottomStyleValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_top_width(input: LayoutBorderTopWidth) -> Self {
        Self::BorderTopWidth(LayoutBorderTopWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_right_width(input: LayoutBorderRightWidth) -> Self {
        Self::BorderRightWidth(LayoutBorderRightWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_left_width(input: LayoutBorderLeftWidth) -> Self {
        Self::BorderLeftWidth(LayoutBorderLeftWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_bottom_width(input: LayoutBorderBottomWidth) -> Self {
        Self::BorderBottomWidth(LayoutBorderBottomWidthValue::Exact(input))
    }
    #[must_use]
    pub fn const_box_shadow_left(input: StyleBoxShadow) -> Self {
        Self::BoxShadowLeft(StyleBoxShadowValue::Exact(BoxOrStatic::heap(input)))
    }
    #[must_use]
    pub fn const_box_shadow_right(input: StyleBoxShadow) -> Self {
        Self::BoxShadowRight(StyleBoxShadowValue::Exact(BoxOrStatic::heap(input)))
    }
    #[must_use]
    pub fn const_box_shadow_top(input: StyleBoxShadow) -> Self {
        Self::BoxShadowTop(StyleBoxShadowValue::Exact(BoxOrStatic::heap(input)))
    }
    #[must_use]
    pub fn const_box_shadow_bottom(input: StyleBoxShadow) -> Self {
        Self::BoxShadowBottom(StyleBoxShadowValue::Exact(BoxOrStatic::heap(input)))
    }
    #[must_use]
    pub const fn const_opacity(input: StyleOpacity) -> Self {
        Self::Opacity(StyleOpacityValue::Exact(input))
    }
    #[must_use]
    pub const fn const_transform(input: StyleTransformVec) -> Self {
        Self::Transform(StyleTransformVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_transform_origin(input: StyleTransformOrigin) -> Self {
        Self::TransformOrigin(StyleTransformOriginValue::Exact(input))
    }
    #[must_use]
    pub const fn const_perspective_origin(input: StylePerspectiveOrigin) -> Self {
        Self::PerspectiveOrigin(StylePerspectiveOriginValue::Exact(input))
    }
    #[must_use]
    pub const fn const_backface_visibility(input: StyleBackfaceVisibility) -> Self {
        Self::BackfaceVisibility(StyleBackfaceVisibilityValue::Exact(input))
    }
    #[must_use]
    pub const fn const_break_before(input: PageBreak) -> Self {
        Self::BreakBefore(PageBreakValue::Exact(input))
    }
    #[must_use]
    pub const fn const_break_after(input: PageBreak) -> Self {
        Self::BreakAfter(PageBreakValue::Exact(input))
    }
    #[must_use]
    pub const fn const_break_inside(input: BreakInside) -> Self {
        Self::BreakInside(BreakInsideValue::Exact(input))
    }
    #[must_use]
    pub const fn const_orphans(input: Orphans) -> Self {
        Self::Orphans(OrphansValue::Exact(input))
    }
    #[must_use]
    pub const fn const_widows(input: Widows) -> Self {
        Self::Widows(WidowsValue::Exact(input))
    }
    #[must_use]
    pub const fn const_box_decoration_break(input: BoxDecorationBreak) -> Self {
        Self::BoxDecorationBreak(BoxDecorationBreakValue::Exact(input))
    }
    #[must_use]
    pub const fn const_column_count(input: ColumnCount) -> Self {
        Self::ColumnCount(ColumnCountValue::Exact(input))
    }
    #[must_use]
    pub const fn const_column_width(input: ColumnWidth) -> Self {
        Self::ColumnWidth(ColumnWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_column_span(input: ColumnSpan) -> Self {
        Self::ColumnSpan(ColumnSpanValue::Exact(input))
    }
    #[must_use]
    pub const fn const_column_fill(input: ColumnFill) -> Self {
        Self::ColumnFill(ColumnFillValue::Exact(input))
    }
    #[must_use]
    pub const fn const_column_rule_width(input: ColumnRuleWidth) -> Self {
        Self::ColumnRuleWidth(ColumnRuleWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_column_rule_style(input: ColumnRuleStyle) -> Self {
        Self::ColumnRuleStyle(ColumnRuleStyleValue::Exact(input))
    }
    #[must_use]
    pub const fn const_column_rule_color(input: ColumnRuleColor) -> Self {
        Self::ColumnRuleColor(ColumnRuleColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_outline_width(input: OutlineWidth) -> Self {
        Self::OutlineWidth(OutlineWidthValue::Exact(input))
    }
    #[must_use]
    pub const fn const_outline_style(input: OutlineStyle) -> Self {
        Self::OutlineStyle(OutlineStyleValue::Exact(input))
    }
    #[must_use]
    pub const fn const_outline_color(input: OutlineColor) -> Self {
        Self::OutlineColor(OutlineColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_outline_offset(input: OutlineOffset) -> Self {
        Self::OutlineOffset(OutlineOffsetValue::Exact(input))
    }
    #[must_use]
    pub const fn const_flow_into(input: FlowInto) -> Self {
        Self::FlowInto(FlowIntoValue::Exact(input))
    }
    #[must_use]
    pub const fn const_flow_from(input: FlowFrom) -> Self {
        Self::FlowFrom(FlowFromValue::Exact(input))
    }
    #[must_use]
    pub const fn const_wrap_through(input: WrapThrough) -> Self {
        Self::WrapThrough(WrapThroughValue::Exact(input))
    }
    #[must_use]
    pub const fn const_wrap_flow(input: WrapFlow) -> Self {
        Self::WrapFlow(WrapFlowValue::Exact(input))
    }
    #[must_use]
    pub const fn const_region_fragment(input: RegionFragment) -> Self {
        Self::RegionFragment(RegionFragmentValue::Exact(input))
    }
    #[must_use]
    pub const fn const_shape_outside(input: ShapeOutside) -> Self {
        Self::ShapeOutside(ShapeOutsideValue::Exact(input))
    }
    #[must_use]
    pub const fn const_shape_inside(input: ShapeInside) -> Self {
        Self::ShapeInside(ShapeInsideValue::Exact(input))
    }
    #[must_use]
    pub const fn const_clip_path(input: ClipPath) -> Self {
        Self::ClipPath(ClipPathValue::Exact(input))
    }
    #[must_use]
    pub const fn const_shape_margin(input: ShapeMargin) -> Self {
        Self::ShapeMargin(ShapeMarginValue::Exact(input))
    }
    #[must_use]
    pub const fn const_shape_image_threshold(input: ShapeImageThreshold) -> Self {
        Self::ShapeImageThreshold(ShapeImageThresholdValue::Exact(input))
    }
    #[must_use]
    pub const fn const_content(input: Content) -> Self {
        Self::Content(ContentValue::Exact(input))
    }
    #[must_use]
    pub const fn const_counter_reset(input: CounterReset) -> Self {
        Self::CounterReset(CounterResetValue::Exact(input))
    }
    #[must_use]
    pub const fn const_counter_increment(input: CounterIncrement) -> Self {
        Self::CounterIncrement(CounterIncrementValue::Exact(input))
    }
    #[must_use]
    pub const fn const_counter_set(input: CounterSet) -> Self {
        Self::CounterSet(CounterSetValue::Exact(input))
    }
    #[must_use]
    pub const fn const_quotes(input: StyleQuotes) -> Self {
        Self::Quotes(StyleQuotesValue::Exact(input))
    }
    #[must_use]
    pub const fn const_background_origin(input: StyleBackgroundOriginVec) -> Self {
        Self::BackgroundOrigin(StyleBackgroundOriginVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_background_color(input: StyleBackgroundContent) -> Self {
        Self::BackgroundColor(StyleBackgroundContentValue::Exact(input))
    }
    #[must_use]
    pub const fn const_list_style_type(input: StyleListStyleType) -> Self {
        Self::ListStyleType(StyleListStyleTypeValue::Exact(input))
    }
    #[must_use]
    pub const fn const_list_style_position(input: StyleListStylePosition) -> Self {
        Self::ListStylePosition(StyleListStylePositionValue::Exact(input))
    }
    #[must_use]
    pub const fn const_string_set(input: StringSet) -> Self {
        Self::StringSet(StringSetValue::Exact(input))
    }
    #[must_use]
    pub const fn const_zoom(input: StyleZoom) -> Self {
        Self::Zoom(StyleZoomValue::Exact(input))
    }
    #[must_use]
    pub const fn const_background_clip(input: StyleBackgroundClipVec) -> Self {
        Self::BackgroundClip(StyleBackgroundClipVecValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_variant_numeric(input: StyleFontVariantNumeric) -> Self {
        Self::FontVariantNumeric(StyleFontVariantNumericValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_variant_caps(input: StyleFontVariantCaps) -> Self {
        Self::FontVariantCaps(StyleFontVariantCapsValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_feature_settings(input: StyleFontFeatureSettings) -> Self {
        Self::FontFeatureSettings(StyleFontFeatureSettingsValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_stretch(input: StyleFontStretch) -> Self {
        Self::FontStretch(StyleFontStretchValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_variation_settings(input: StyleFontVariationSettings) -> Self {
        Self::FontVariationSettings(StyleFontVariationSettingsValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_optical_sizing(input: StyleFontOpticalSizing) -> Self {
        Self::FontOpticalSizing(StyleFontOpticalSizingValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_kerning(input: StyleFontKerning) -> Self {
        Self::FontKerning(StyleFontKerningValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_decoration_style(input: StyleTextDecorationStyle) -> Self {
        Self::TextDecorationStyle(StyleTextDecorationStyleValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_underline_offset(input: StyleTextUnderlineOffset) -> Self {
        Self::TextUnderlineOffset(StyleTextUnderlineOffsetValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_underline_position(input: StyleTextUnderlinePosition) -> Self {
        Self::TextUnderlinePosition(StyleTextUnderlinePositionValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_decoration_color(input: StyleTextDecorationColor) -> Self {
        Self::TextDecorationColor(StyleTextDecorationColorValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_decoration_thickness(input: StyleTextDecorationThickness) -> Self {
        Self::TextDecorationThickness(StyleTextDecorationThicknessValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_wrap(input: StyleTextWrap) -> Self {
        Self::TextWrap(StyleTextWrapValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_variant_position(input: StyleFontVariantPosition) -> Self {
        Self::FontVariantPosition(StyleFontVariantPositionValue::Exact(input))
    }
    #[must_use]
    pub const fn const_text_rendering(input: StyleTextRendering) -> Self {
        Self::TextRendering(StyleTextRenderingValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_variant_ligatures(input: StyleFontVariantLigatures) -> Self {
        Self::FontVariantLigatures(StyleFontVariantLigaturesValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_variant_east_asian(input: StyleFontVariantEastAsian) -> Self {
        Self::FontVariantEastAsian(StyleFontVariantEastAsianValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_synthesis_weight(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisWeight(StyleFontSynthesisValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_synthesis_style(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisStyle(StyleFontSynthesisValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_synthesis_small_caps(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisSmallCaps(StyleFontSynthesisValue::Exact(input))
    }
    #[must_use]
    pub const fn const_font_synthesis_position(input: StyleFontSynthesis) -> Self {
        Self::FontSynthesisPosition(StyleFontSynthesisValue::Exact(input))
    }
    #[must_use]
    pub const fn const_table_layout(input: LayoutTableLayout) -> Self {
        Self::TableLayout(LayoutTableLayoutValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_collapse(input: StyleBorderCollapse) -> Self {
        Self::BorderCollapse(StyleBorderCollapseValue::Exact(input))
    }
    #[must_use]
    pub const fn const_border_spacing(input: LayoutBorderSpacing) -> Self {
        Self::BorderSpacing(LayoutBorderSpacingValue::Exact(input))
    }
    #[must_use]
    pub const fn const_caption_side(input: StyleCaptionSide) -> Self {
        Self::CaptionSide(StyleCaptionSideValue::Exact(input))
    }
    #[must_use]
    pub const fn const_empty_cells(input: StyleEmptyCells) -> Self {
        Self::EmptyCells(StyleEmptyCellsValue::Exact(input))
    }
}

// Cross-type dispatch over CssProperty variants; identical format! bodies bind
// different value types and can't merge (clippy::match_same_arms false positive).
#[allow(clippy::match_same_arms)]
#[allow(clippy::too_many_lines)]
// large but cohesive: single-purpose CSS parser/formatter/dispatch table (one branch per
// property/variant)
#[cfg(feature = "codegen")]
#[must_use]
pub fn format_static_css_prop(prop: &CssProperty, tabs: usize) -> String {
    match prop {
        CssProperty::CaretColor(p) => format!(
            "CssProperty::CaretColor({})",
            print_css_property_value(p, tabs, "CaretColor")
        ),
        CssProperty::CaretWidth(p) => format!(
            "CssProperty::CaretWidth({})",
            print_css_property_value(p, tabs, "CaretWidth")
        ),
        CssProperty::CaretAnimationDuration(p) => format!(
            "CssProperty::CaretAnimationDuration({})",
            print_css_property_value(p, tabs, "CaretAnimationDuration")
        ),
        CssProperty::Animation(p) => format!(
            "CssProperty::Animation({})",
            print_css_property_value(p, tabs, "StyleAnimation")
        ),
        CssProperty::AnimationIn(p) => format!(
            "CssProperty::AnimationIn({})",
            print_css_property_value(p, tabs, "StyleAnimation")
        ),
        CssProperty::AnimationOut(p) => format!(
            "CssProperty::AnimationOut({})",
            print_css_property_value(p, tabs, "StyleAnimation")
        ),
        CssProperty::SelectionBackgroundColor(p) => format!(
            "CssProperty::SelectionBackgroundColor({})",
            print_css_property_value(p, tabs, "SelectionBackgroundColor")
        ),
        CssProperty::SelectionColor(p) => format!(
            "CssProperty::SelectionColor({})",
            print_css_property_value(p, tabs, "SelectionColor")
        ),
        CssProperty::SelectionRadius(p) => format!(
            "CssProperty::SelectionRadius({})",
            print_css_property_value(p, tabs, "SelectionRadius")
        ),
        CssProperty::TextJustify(p) => format!(
            "CssProperty::TextJustify({})",
            print_css_property_value(p, tabs, "LayoutTextJustify")
        ),
        CssProperty::TextColor(p) => format!(
            "CssProperty::TextColor({})",
            print_css_property_value(p, tabs, "StyleTextColor")
        ),
        CssProperty::FontSize(p) => format!(
            "CssProperty::FontSize({})",
            print_css_property_value(p, tabs, "StyleFontSize")
        ),
        CssProperty::FontFamily(p) => format!(
            "CssProperty::FontFamily({})",
            print_css_property_value(p, tabs, "StyleFontFamilyVec")
        ),
        CssProperty::TextAlign(p) => format!(
            "CssProperty::TextAlign({})",
            print_css_property_value(p, tabs, "StyleTextAlign")
        ),
        CssProperty::VerticalAlign(p) => format!(
            "CssProperty::VerticalAlign({})",
            print_css_property_value(p, tabs, "StyleVerticalAlign")
        ),
        CssProperty::LetterSpacing(p) => format!(
            "CssProperty::LetterSpacing({})",
            print_css_property_value(p, tabs, "StyleLetterSpacing")
        ),
        CssProperty::TextIndent(p) => format!(
            "CssProperty::TextIndent({})",
            print_css_property_value(p, tabs, "StyleTextIndent")
        ),
        CssProperty::InitialLetter(p) => format!(
            "CssProperty::InitialLetter({})",
            print_css_property_value(p, tabs, "StyleInitialLetter")
        ),
        CssProperty::LineClamp(p) => format!(
            "CssProperty::LineClamp({})",
            print_css_property_value(p, tabs, "StyleLineClamp")
        ),
        CssProperty::HangingPunctuation(p) => format!(
            "CssProperty::HangingPunctuation({})",
            print_css_property_value(p, tabs, "StyleHangingPunctuation")
        ),
        CssProperty::TextCombineUpright(p) => format!(
            "CssProperty::TextCombineUpright({})",
            print_css_property_value(p, tabs, "StyleTextCombineUpright")
        ),
        CssProperty::UnicodeBidi(p) => format!(
            "CssProperty::UnicodeBidi({})",
            print_css_property_value(p, tabs, "StyleUnicodeBidi")
        ),
        CssProperty::TextBoxTrim(p) => format!(
            "CssProperty::TextBoxTrim({})",
            print_css_property_value(p, tabs, "StyleTextBoxTrim")
        ),
        CssProperty::TextBoxEdge(p) => format!(
            "CssProperty::TextBoxEdge({})",
            print_css_property_value(p, tabs, "StyleTextBoxEdge")
        ),
        CssProperty::DominantBaseline(p) => format!(
            "CssProperty::DominantBaseline({})",
            print_css_property_value(p, tabs, "StyleDominantBaseline")
        ),
        CssProperty::AlignmentBaseline(p) => format!(
            "CssProperty::AlignmentBaseline({})",
            print_css_property_value(p, tabs, "StyleAlignmentBaseline")
        ),
        CssProperty::BaselineSource(p) => format!(
            "CssProperty::BaselineSource({})",
            print_css_property_value(p, tabs, "StyleBaselineSource")
        ),
        CssProperty::LineFitEdge(p) => format!(
            "CssProperty::LineFitEdge({})",
            print_css_property_value(p, tabs, "StyleLineFitEdge")
        ),
        CssProperty::InitialLetterAlign(p) => format!(
            "CssProperty::InitialLetterAlign({})",
            print_css_property_value(p, tabs, "StyleInitialLetterAlign")
        ),
        CssProperty::InitialLetterWrap(p) => format!(
            "CssProperty::InitialLetterWrap({})",
            print_css_property_value(p, tabs, "StyleInitialLetterWrap")
        ),
        CssProperty::ScrollbarGutter(p) => format!(
            "CssProperty::ScrollbarGutter({})",
            print_css_property_value(p, tabs, "StyleScrollbarGutter")
        ),
        CssProperty::OverflowClipMargin(p) => format!(
            "CssProperty::OverflowClipMargin({})",
            print_css_property_value(p, tabs, "StyleOverflowClipMargin")
        ),
        CssProperty::Clip(p) => format!(
            "CssProperty::Clip({})",
            print_css_property_value(p, tabs, "StyleClipRect")
        ),
        CssProperty::ExclusionMargin(p) => format!(
            "CssProperty::ExclusionMargin({})",
            print_css_property_value(p, tabs, "StyleExclusionMargin")
        ),
        CssProperty::HyphenationLanguage(p) => format!(
            "CssProperty::HyphenationLanguage({})",
            print_css_property_value(p, tabs, "StyleHyphenationLanguage")
        ),
        CssProperty::LineHeight(p) => format!(
            "CssProperty::LineHeight({})",
            print_css_property_value(p, tabs, "StyleLineHeight")
        ),
        CssProperty::WordSpacing(p) => format!(
            "CssProperty::WordSpacing({})",
            print_css_property_value(p, tabs, "StyleWordSpacing")
        ),
        CssProperty::TabSize(p) => format!(
            "CssProperty::TabSize({})",
            print_css_property_value(p, tabs, "StyleTabSize")
        ),
        CssProperty::Cursor(p) => format!(
            "CssProperty::Cursor({})",
            print_css_property_value(p, tabs, "StyleCursor")
        ),
        CssProperty::Display(p) => format!(
            "CssProperty::Display({})",
            print_css_property_value(p, tabs, "LayoutDisplay")
        ),
        CssProperty::Float(p) => format!(
            "CssProperty::Float({})",
            print_css_property_value(p, tabs, "LayoutFloat")
        ),
        CssProperty::BoxSizing(p) => format!(
            "CssProperty::BoxSizing({})",
            print_css_property_value(p, tabs, "LayoutBoxSizing")
        ),
        CssProperty::Width(p) => format!(
            "CssProperty::Width({})",
            print_css_property_value(p, tabs, "LayoutWidth")
        ),
        CssProperty::Height(p) => format!(
            "CssProperty::Height({})",
            print_css_property_value(p, tabs, "LayoutHeight")
        ),
        CssProperty::MinWidth(p) => format!(
            "CssProperty::MinWidth({})",
            print_css_property_value(p, tabs, "LayoutMinWidth")
        ),
        CssProperty::MinHeight(p) => format!(
            "CssProperty::MinHeight({})",
            print_css_property_value(p, tabs, "LayoutMinHeight")
        ),
        CssProperty::MaxWidth(p) => format!(
            "CssProperty::MaxWidth({})",
            print_css_property_value(p, tabs, "LayoutMaxWidth")
        ),
        CssProperty::MaxHeight(p) => format!(
            "CssProperty::MaxHeight({})",
            print_css_property_value(p, tabs, "LayoutMaxHeight")
        ),
        CssProperty::Position(p) => format!(
            "CssProperty::Position({})",
            print_css_property_value(p, tabs, "LayoutPosition")
        ),
        CssProperty::Top(p) => format!(
            "CssProperty::Top({})",
            print_css_property_value(p, tabs, "LayoutTop")
        ),
        CssProperty::Right(p) => format!(
            "CssProperty::Right({})",
            print_css_property_value(p, tabs, "LayoutRight")
        ),
        CssProperty::Left(p) => format!(
            "CssProperty::Left({})",
            print_css_property_value(p, tabs, "LayoutLeft")
        ),
        CssProperty::Bottom(p) => format!(
            "CssProperty::Bottom({})",
            print_css_property_value(p, tabs, "LayoutInsetBottom")
        ),
        CssProperty::ZIndex(p) => format!(
            "CssProperty::ZIndex({})",
            print_css_property_value(p, tabs, "LayoutZIndex")
        ),
        CssProperty::FlexWrap(p) => format!(
            "CssProperty::FlexWrap({})",
            print_css_property_value(p, tabs, "LayoutFlexWrap")
        ),
        CssProperty::FlexDirection(p) => format!(
            "CssProperty::FlexDirection({})",
            print_css_property_value(p, tabs, "LayoutFlexDirection")
        ),
        CssProperty::FlexGrow(p) => format!(
            "CssProperty::FlexGrow({})",
            print_css_property_value(p, tabs, "LayoutFlexGrow")
        ),
        CssProperty::FlexShrink(p) => format!(
            "CssProperty::FlexShrink({})",
            print_css_property_value(p, tabs, "LayoutFlexShrink")
        ),
        CssProperty::JustifyContent(p) => format!(
            "CssProperty::JustifyContent({})",
            print_css_property_value(p, tabs, "LayoutJustifyContent")
        ),
        CssProperty::AlignItems(p) => format!(
            "CssProperty::AlignItems({})",
            print_css_property_value(p, tabs, "LayoutAlignItems")
        ),
        CssProperty::AlignContent(p) => format!(
            "CssProperty::AlignContent({})",
            print_css_property_value(p, tabs, "LayoutAlignContent")
        ),
        CssProperty::BackgroundContent(p) => format!(
            "CssProperty::BackgroundContent({})",
            print_css_property_value(p, tabs, "StyleBackgroundContentVec")
        ),
        CssProperty::BackgroundPosition(p) => format!(
            "CssProperty::BackgroundPosition({})",
            print_css_property_value(p, tabs, "StyleBackgroundPositionVec")
        ),
        CssProperty::BackgroundSize(p) => format!(
            "CssProperty::BackgroundSize({})",
            print_css_property_value(p, tabs, "StyleBackgroundSizeVec")
        ),
        CssProperty::BackgroundRepeat(p) => format!(
            "CssProperty::BackgroundRepeat({})",
            print_css_property_value(p, tabs, "StyleBackgroundRepeatVec")
        ),
        CssProperty::OverflowX(p) => format!(
            "CssProperty::OverflowX({})",
            print_css_property_value(p, tabs, "LayoutOverflow")
        ),
        CssProperty::OverflowY(p) => format!(
            "CssProperty::OverflowY({})",
            print_css_property_value(p, tabs, "LayoutOverflow")
        ),
        CssProperty::OverflowBlock(p) => format!(
            "CssProperty::OverflowBlock({})",
            print_css_property_value(p, tabs, "LayoutOverflow")
        ),
        CssProperty::OverflowInline(p) => format!(
            "CssProperty::OverflowInline({})",
            print_css_property_value(p, tabs, "LayoutOverflow")
        ),
        CssProperty::PaddingTop(p) => format!(
            "CssProperty::PaddingTop({})",
            print_css_property_value(p, tabs, "LayoutPaddingTop")
        ),
        CssProperty::PaddingLeft(p) => format!(
            "CssProperty::PaddingLeft({})",
            print_css_property_value(p, tabs, "LayoutPaddingLeft")
        ),
        CssProperty::PaddingRight(p) => format!(
            "CssProperty::PaddingRight({})",
            print_css_property_value(p, tabs, "LayoutPaddingRight")
        ),
        CssProperty::PaddingBottom(p) => format!(
            "CssProperty::PaddingBottom({})",
            print_css_property_value(p, tabs, "LayoutPaddingBottom")
        ),
        CssProperty::PaddingInlineStart(p) => format!(
            "CssProperty::PaddingInlineStart({})",
            print_css_property_value(p, tabs, "LayoutPaddingInlineStart")
        ),
        CssProperty::PaddingInlineEnd(p) => format!(
            "CssProperty::PaddingInlineEnd({})",
            print_css_property_value(p, tabs, "LayoutPaddingInlineEnd")
        ),
        CssProperty::MarginTop(p) => format!(
            "CssProperty::MarginTop({})",
            print_css_property_value(p, tabs, "LayoutMarginTop")
        ),
        CssProperty::MarginLeft(p) => format!(
            "CssProperty::MarginLeft({})",
            print_css_property_value(p, tabs, "LayoutMarginLeft")
        ),
        CssProperty::MarginRight(p) => format!(
            "CssProperty::MarginRight({})",
            print_css_property_value(p, tabs, "LayoutMarginRight")
        ),
        CssProperty::MarginBottom(p) => format!(
            "CssProperty::MarginBottom({})",
            print_css_property_value(p, tabs, "LayoutMarginBottom")
        ),
        CssProperty::BorderTopLeftRadius(p) => format!(
            "CssProperty::BorderTopLeftRadius({})",
            print_css_property_value(p, tabs, "StyleBorderTopLeftRadius")
        ),
        CssProperty::BorderTopRightRadius(p) => format!(
            "CssProperty::BorderTopRightRadius({})",
            print_css_property_value(p, tabs, "StyleBorderTopRightRadius")
        ),
        CssProperty::BorderBottomLeftRadius(p) => format!(
            "CssProperty::BorderBottomLeftRadius({})",
            print_css_property_value(p, tabs, "StyleBorderBottomLeftRadius")
        ),
        CssProperty::BorderBottomRightRadius(p) => format!(
            "CssProperty::BorderBottomRightRadius({})",
            print_css_property_value(p, tabs, "StyleBorderBottomRightRadius")
        ),
        CssProperty::BorderTopColor(p) => format!(
            "CssProperty::BorderTopColor({})",
            print_css_property_value(p, tabs, "StyleBorderTopColor")
        ),
        CssProperty::BorderRightColor(p) => format!(
            "CssProperty::BorderRightColor({})",
            print_css_property_value(p, tabs, "StyleBorderRightColor")
        ),
        CssProperty::BorderLeftColor(p) => format!(
            "CssProperty::BorderLeftColor({})",
            print_css_property_value(p, tabs, "StyleBorderLeftColor")
        ),
        CssProperty::BorderBottomColor(p) => format!(
            "CssProperty::BorderBottomColor({})",
            print_css_property_value(p, tabs, "StyleBorderBottomColor")
        ),
        CssProperty::BorderTopStyle(p) => format!(
            "CssProperty::BorderTopStyle({})",
            print_css_property_value(p, tabs, "StyleBorderTopStyle")
        ),
        CssProperty::BorderRightStyle(p) => format!(
            "CssProperty::BorderRightStyle({})",
            print_css_property_value(p, tabs, "StyleBorderRightStyle")
        ),
        CssProperty::BorderLeftStyle(p) => format!(
            "CssProperty::BorderLeftStyle({})",
            print_css_property_value(p, tabs, "StyleBorderLeftStyle")
        ),
        CssProperty::BorderBottomStyle(p) => format!(
            "CssProperty::BorderBottomStyle({})",
            print_css_property_value(p, tabs, "StyleBorderBottomStyle")
        ),
        CssProperty::BorderTopWidth(p) => format!(
            "CssProperty::BorderTopWidth({})",
            print_css_property_value(p, tabs, "LayoutBorderTopWidth")
        ),
        CssProperty::BorderRightWidth(p) => format!(
            "CssProperty::BorderRightWidth({})",
            print_css_property_value(p, tabs, "LayoutBorderRightWidth")
        ),
        CssProperty::BorderLeftWidth(p) => format!(
            "CssProperty::BorderLeftWidth({})",
            print_css_property_value(p, tabs, "LayoutBorderLeftWidth")
        ),
        CssProperty::BorderBottomWidth(p) => format!(
            "CssProperty::BorderBottomWidth({})",
            print_css_property_value(p, tabs, "LayoutBorderBottomWidth")
        ),
        CssProperty::BoxShadowLeft(p) => format!(
            "CssProperty::BoxShadowLeft({})",
            print_css_property_value(p, tabs, "StyleBoxShadow")
        ),
        CssProperty::BoxShadowRight(p) => format!(
            "CssProperty::BoxShadowRight({})",
            print_css_property_value(p, tabs, "StyleBoxShadow")
        ),
        CssProperty::BoxShadowTop(p) => format!(
            "CssProperty::BoxShadowTop({})",
            print_css_property_value(p, tabs, "StyleBoxShadow")
        ),
        CssProperty::BoxShadowBottom(p) => format!(
            "CssProperty::BoxShadowBottom({})",
            print_css_property_value(p, tabs, "StyleBoxShadow")
        ),
        CssProperty::OverscrollBehaviorX(p) => format!(
            "CssProperty::OverscrollBehaviorX({})",
            print_css_property_value(p, tabs, "OverscrollBehavior")
        ),
        CssProperty::OverscrollBehaviorY(p) => format!(
            "CssProperty::OverscrollBehaviorY({})",
            print_css_property_value(p, tabs, "OverscrollBehavior")
        ),
        CssProperty::ScrollbarWidth(p) => format!(
            "CssProperty::ScrollbarWidth({})",
            print_css_property_value(p, tabs, "LayoutScrollbarWidth")
        ),
        CssProperty::ScrollbarColor(p) => format!(
            "CssProperty::ScrollbarColor({})",
            print_css_property_value(p, tabs, "StyleScrollbarColor")
        ),
        CssProperty::ScrollbarVisibility(p) => format!(
            "CssProperty::ScrollbarVisibility({})",
            print_css_property_value(p, tabs, "ScrollbarVisibilityMode")
        ),
        CssProperty::ScrollbarFadeDelay(p) => format!(
            "CssProperty::ScrollbarFadeDelay({})",
            print_css_property_value(p, tabs, "ScrollbarFadeDelay")
        ),
        CssProperty::ScrollbarFadeDuration(p) => format!(
            "CssProperty::ScrollbarFadeDuration({})",
            print_css_property_value(p, tabs, "ScrollbarFadeDuration")
        ),
        CssProperty::ScrollbarTrack(p) => format!(
            "CssProperty::ScrollbarTrack({})",
            print_css_property_value(p, tabs, "StyleBackgroundContent")
        ),
        CssProperty::ScrollbarThumb(p) => format!(
            "CssProperty::ScrollbarThumb({})",
            print_css_property_value(p, tabs, "StyleBackgroundContent")
        ),
        CssProperty::ScrollbarButton(p) => format!(
            "CssProperty::ScrollbarButton({})",
            print_css_property_value(p, tabs, "StyleBackgroundContent")
        ),
        CssProperty::ScrollbarCorner(p) => format!(
            "CssProperty::ScrollbarCorner({})",
            print_css_property_value(p, tabs, "StyleBackgroundContent")
        ),
        CssProperty::ScrollbarResizer(p) => format!(
            "CssProperty::ScrollbarResizer({})",
            print_css_property_value(p, tabs, "StyleBackgroundContent")
        ),
        CssProperty::Opacity(p) => format!(
            "CssProperty::Opacity({})",
            print_css_property_value(p, tabs, "StyleOpacity")
        ),
        CssProperty::Visibility(p) => format!(
            "CssProperty::Visibility({})",
            print_css_property_value(p, tabs, "StyleVisibility")
        ),
        CssProperty::Transform(p) => format!(
            "CssProperty::Transform({})",
            print_css_property_value(p, tabs, "StyleTransformVec")
        ),
        CssProperty::TransformOrigin(p) => format!(
            "CssProperty::TransformOrigin({})",
            print_css_property_value(p, tabs, "StyleTransformOrigin")
        ),
        CssProperty::PerspectiveOrigin(p) => format!(
            "CssProperty::PerspectiveOrigin({})",
            print_css_property_value(p, tabs, "StylePerspectiveOrigin")
        ),
        CssProperty::BackfaceVisibility(p) => format!(
            "CssProperty::BackfaceVisibility({})",
            print_css_property_value(p, tabs, "StyleBackfaceVisibility")
        ),
        CssProperty::SpatialNavigationAction(p) => format!(
            "CssProperty::SpatialNavigationAction({})",
            print_css_property_value(p, tabs, "StyleSpatialNavigationAction")
        ),
        CssProperty::SpatialNavigationContain(p) => format!(
            "CssProperty::SpatialNavigationContain({})",
            print_css_property_value(p, tabs, "StyleSpatialNavigationContain")
        ),
        CssProperty::SpatialNavigationFunction(p) => format!(
            "CssProperty::SpatialNavigationFunction({})",
            print_css_property_value(p, tabs, "StyleSpatialNavigationFunction")
        ),
        CssProperty::AppRegion(p) => format!(
            "CssProperty::AppRegion({})",
            print_css_property_value(p, tabs, "StyleAppRegion")
        ),
        CssProperty::MixBlendMode(p) => format!(
            "CssProperty::MixBlendMode({})",
            print_css_property_value(p, tabs, "StyleMixBlendMode")
        ),
        CssProperty::Filter(p) => format!(
            "CssProperty::Filter({})",
            print_css_property_value(p, tabs, "StyleFilterVec")
        ),
        CssProperty::BackdropFilter(p) => format!(
            "CssProperty::Filter({})",
            print_css_property_value(p, tabs, "StyleFilterVec")
        ),
        CssProperty::TextShadow(p) => format!(
            "CssProperty::TextShadow({})",
            print_css_property_value(p, tabs, "StyleBoxShadow")
        ),
        CssProperty::Hyphens(p) => format!(
            "CssProperty::Hyphens({})",
            print_css_property_value(p, tabs, "StyleHyphens")
        ),
        CssProperty::WordBreak(p) => format!(
            "CssProperty::WordBreak({})",
            print_css_property_value(p, tabs, "StyleWordBreak")
        ),
        CssProperty::OverflowWrap(p) => format!(
            "CssProperty::OverflowWrap({})",
            print_css_property_value(p, tabs, "StyleOverflowWrap")
        ),
        CssProperty::LineBreak(p) => format!(
            "CssProperty::LineBreak({})",
            print_css_property_value(p, tabs, "StyleLineBreak")
        ),
        CssProperty::TextOverflow(p) => format!(
            "CssProperty::TextOverflow({})",
            print_css_property_value(p, tabs, "StyleTextOverflow")
        ),
        CssProperty::ObjectFit(p) => format!(
            "CssProperty::ObjectFit({})",
            print_css_property_value(p, tabs, "StyleObjectFit")
        ),
        CssProperty::ObjectPosition(p) => format!(
            "CssProperty::ObjectPosition({})",
            print_css_property_value(p, tabs, "StyleObjectPosition")
        ),
        CssProperty::AspectRatio(p) => format!(
            "CssProperty::AspectRatio({})",
            print_css_property_value(p, tabs, "StyleAspectRatio")
        ),
        CssProperty::TextOrientation(p) => format!(
            "CssProperty::TextOrientation({})",
            print_css_property_value(p, tabs, "StyleTextOrientation")
        ),
        CssProperty::TextAlignLast(p) => format!(
            "CssProperty::TextAlignLast({})",
            print_css_property_value(p, tabs, "StyleTextAlignLast")
        ),
        CssProperty::TextTransform(p) => format!(
            "CssProperty::TextTransform({})",
            print_css_property_value(p, tabs, "StyleTextTransform")
        ),
        CssProperty::Direction(p) => format!(
            "CssProperty::Direction({})",
            print_css_property_value(p, tabs, "Direction")
        ),
        CssProperty::UserSelect(p) => format!(
            "CssProperty::UserSelect({})",
            print_css_property_value(p, tabs, "StyleUserSelect")
        ),
        CssProperty::TextDecoration(p) => format!(
            "CssProperty::TextDecoration({})",
            print_css_property_value(p, tabs, "StyleTextDecoration")
        ),
        CssProperty::WhiteSpace(p) => format!(
            "CssProperty::WhiteSpace({})",
            print_css_property_value(p, tabs, "WhiteSpace")
        ),
        CssProperty::FlexBasis(p) => format!(
            "CssProperty::FlexBasis({})",
            print_css_property_value(p, tabs, "LayoutFlexBasis")
        ),
        CssProperty::ColumnGap(p) => format!(
            "CssProperty::ColumnGap({})",
            print_css_property_value(p, tabs, "LayoutColumnGap")
        ),
        CssProperty::RowGap(p) => format!(
            "CssProperty::RowGap({})",
            print_css_property_value(p, tabs, "LayoutRowGap")
        ),
        CssProperty::GridTemplateColumns(p) => format!(
            "CssProperty::GridTemplateColumns({})",
            print_css_property_value(p, tabs, "LayoutGridTemplateColumns")
        ),
        CssProperty::GridTemplateRows(p) => format!(
            "CssProperty::GridTemplateRows({})",
            print_css_property_value(p, tabs, "LayoutGridTemplateRows")
        ),
        CssProperty::GridAutoFlow(p) => format!(
            "CssProperty::GridAutoFlow({})",
            print_css_property_value(p, tabs, "LayoutGridAutoFlow")
        ),
        CssProperty::JustifySelf(p) => format!(
            "CssProperty::JustifySelf({})",
            print_css_property_value(p, tabs, "LayoutJustifySelf")
        ),
        CssProperty::JustifyItems(p) => format!(
            "CssProperty::JustifyItems({})",
            print_css_property_value(p, tabs, "LayoutJustifyItems")
        ),
        CssProperty::Gap(p) => format!(
            "CssProperty::Gap({})",
            print_css_property_value(p, tabs, "LayoutGap")
        ),
        CssProperty::GridGap(p) => format!(
            "CssProperty::GridGap({})",
            print_css_property_value(p, tabs, "LayoutGap")
        ),
        CssProperty::AlignSelf(p) => format!(
            "CssProperty::AlignSelf({})",
            print_css_property_value(p, tabs, "LayoutAlignSelf")
        ),
        CssProperty::Font(p) => format!(
            "CssProperty::Font({})",
            print_css_property_value(p, tabs, "StyleFontFamilyVec")
        ),
        CssProperty::GridAutoRows(p) => format!(
            "CssProperty::GridAutoRows({})",
            print_css_property_value(p, tabs, "LayoutGridAutoRows")
        ),
        CssProperty::GridAutoColumns(p) => format!(
            "CssProperty::GridAutoColumns({})",
            print_css_property_value(p, tabs, "LayoutGridAutoColumns")
        ),
        CssProperty::GridRow(p) => format!(
            "CssProperty::GridRow({})",
            print_css_property_value(p, tabs, "LayoutGridRow")
        ),
        CssProperty::GridColumn(p) => format!(
            "CssProperty::GridColumn({})",
            print_css_property_value(p, tabs, "LayoutGridColumn")
        ),
        CssProperty::GridTemplateAreas(p) => format!(
            "CssProperty::GridTemplateAreas({})",
            print_css_property_value(p, tabs, "GridTemplateAreas")
        ),
        CssProperty::WritingMode(p) => format!(
            "CssProperty::WritingMode({})",
            print_css_property_value(p, tabs, "LayoutWritingMode")
        ),
        CssProperty::Clear(p) => format!(
            "CssProperty::Clear({})",
            print_css_property_value(p, tabs, "LayoutClear")
        ),
        CssProperty::BreakBefore(p) => format!(
            "CssProperty::BreakBefore({})",
            print_css_property_value(p, tabs, "PageBreak")
        ),
        CssProperty::BreakAfter(p) => format!(
            "CssProperty::BreakAfter({})",
            print_css_property_value(p, tabs, "PageBreak")
        ),
        CssProperty::BreakInside(p) => format!(
            "CssProperty::BreakInside({})",
            print_css_property_value(p, tabs, "BreakInside")
        ),
        CssProperty::Orphans(p) => format!(
            "CssProperty::Orphans({})",
            print_css_property_value(p, tabs, "Orphans")
        ),
        CssProperty::Widows(p) => format!(
            "CssProperty::Widows({})",
            print_css_property_value(p, tabs, "Widows")
        ),
        CssProperty::BoxDecorationBreak(p) => format!(
            "CssProperty::BoxDecorationBreak({})",
            print_css_property_value(p, tabs, "BoxDecorationBreak")
        ),
        CssProperty::ColumnCount(p) => format!(
            "CssProperty::ColumnCount({})",
            print_css_property_value(p, tabs, "ColumnCount")
        ),
        CssProperty::ColumnWidth(p) => format!(
            "CssProperty::ColumnWidth({})",
            print_css_property_value(p, tabs, "ColumnWidth")
        ),
        CssProperty::ColumnSpan(p) => format!(
            "CssProperty::ColumnSpan({})",
            print_css_property_value(p, tabs, "ColumnSpan")
        ),
        CssProperty::ColumnFill(p) => format!(
            "CssProperty::ColumnFill({})",
            print_css_property_value(p, tabs, "ColumnFill")
        ),
        CssProperty::ColumnRuleWidth(p) => format!(
            "CssProperty::ColumnRuleWidth({})",
            print_css_property_value(p, tabs, "ColumnRuleWidth")
        ),
        CssProperty::ColumnRuleStyle(p) => format!(
            "CssProperty::ColumnRuleStyle({})",
            print_css_property_value(p, tabs, "ColumnRuleStyle")
        ),
        CssProperty::ColumnRuleColor(p) => format!(
            "CssProperty::ColumnRuleColor({})",
            print_css_property_value(p, tabs, "ColumnRuleColor")
        ),
        CssProperty::OutlineWidth(p) => format!(
            "CssProperty::OutlineWidth({})",
            print_css_property_value(p, tabs, "OutlineWidth")
        ),
        CssProperty::OutlineStyle(p) => format!(
            "CssProperty::OutlineStyle({})",
            print_css_property_value(p, tabs, "OutlineStyle")
        ),
        CssProperty::OutlineColor(p) => format!(
            "CssProperty::OutlineColor({})",
            print_css_property_value(p, tabs, "OutlineColor")
        ),
        CssProperty::OutlineOffset(p) => format!(
            "CssProperty::OutlineOffset({})",
            print_css_property_value(p, tabs, "OutlineOffset")
        ),
        CssProperty::FlowInto(p) => format!(
            "CssProperty::FlowInto({})",
            print_css_property_value(p, tabs, "FlowInto")
        ),
        CssProperty::FlowFrom(p) => format!(
            "CssProperty::FlowFrom({})",
            print_css_property_value(p, tabs, "FlowFrom")
        ),
        CssProperty::WrapThrough(p) => format!(
            "CssProperty::WrapThrough({})",
            print_css_property_value(p, tabs, "WrapThrough")
        ),
        CssProperty::WrapFlow(p) => format!(
            "CssProperty::WrapFlow({})",
            print_css_property_value(p, tabs, "WrapFlow")
        ),
        CssProperty::RegionFragment(p) => format!(
            "CssProperty::RegionFragment({})",
            print_css_property_value(p, tabs, "RegionFragment")
        ),
        CssProperty::ShapeOutside(p) => format!(
            "CssProperty::ShapeOutside({})",
            print_css_property_value(p, tabs, "ShapeOutside")
        ),
        CssProperty::ShapeInside(p) => format!(
            "CssProperty::ShapeInside({})",
            print_css_property_value(p, tabs, "ShapeInside")
        ),
        CssProperty::ClipPath(p) => format!(
            "CssProperty::ClipPath({})",
            print_css_property_value(p, tabs, "ClipPath")
        ),
        CssProperty::ShapeMargin(p) => format!(
            "CssProperty::ShapeMargin({})",
            print_css_property_value(p, tabs, "ShapeMargin")
        ),
        CssProperty::ShapeImageThreshold(p) => format!(
            "CssProperty::ShapeImageThreshold({})",
            print_css_property_value(p, tabs, "ShapeImageThreshold")
        ),
        CssProperty::Content(p) => format!(
            "CssProperty::Content({})",
            print_css_property_value(p, tabs, "Content")
        ),
        CssProperty::CounterReset(p) => format!(
            "CssProperty::CounterReset({})",
            print_css_property_value(p, tabs, "CounterReset")
        ),
        CssProperty::CounterIncrement(p) => format!(
            "CssProperty::CounterIncrement({})",
            print_css_property_value(p, tabs, "CounterIncrement")
        ),
        CssProperty::ListStyleType(p) => format!(
            "CssProperty::ListStyleType({})",
            print_css_property_value(p, tabs, "StyleListStyleType")
        ),
        CssProperty::ListStylePosition(p) => format!(
            "CssProperty::ListStylePosition({})",
            print_css_property_value(p, tabs, "StyleListStylePosition")
        ),
        CssProperty::StringSet(p) => format!(
            "CssProperty::StringSet({})",
            print_css_property_value(p, tabs, "StringSet")
        ),
        CssProperty::Zoom(p) => format!(
            "CssProperty::Zoom({})",
            print_css_property_value(p, tabs, "StyleZoom")
        ),
        CssProperty::BackgroundClip(p) => format!(
            "CssProperty::BackgroundClip({})",
            print_css_property_value(p, tabs, "StyleBackgroundClipVec")
        ),
        CssProperty::FontVariantNumeric(p) => format!(
            "CssProperty::FontVariantNumeric({})",
            print_css_property_value(p, tabs, "StyleFontVariantNumeric")
        ),
        CssProperty::FontVariantCaps(p) => format!(
            "CssProperty::FontVariantCaps({})",
            print_css_property_value(p, tabs, "StyleFontVariantCaps")
        ),
        CssProperty::FontFeatureSettings(p) => format!(
            "CssProperty::FontFeatureSettings({})",
            print_css_property_value(p, tabs, "StyleFontFeatureSettings")
        ),
        CssProperty::FontStretch(p) => format!(
            "CssProperty::FontStretch({})",
            print_css_property_value(p, tabs, "StyleFontStretch")
        ),
        CssProperty::FontVariationSettings(p) => format!(
            "CssProperty::FontVariationSettings({})",
            print_css_property_value(p, tabs, "StyleFontVariationSettings")
        ),
        CssProperty::FontOpticalSizing(p) => format!(
            "CssProperty::FontOpticalSizing({})",
            print_css_property_value(p, tabs, "StyleFontOpticalSizing")
        ),
        CssProperty::FontKerning(p) => format!(
            "CssProperty::FontKerning({})",
            print_css_property_value(p, tabs, "StyleFontKerning")
        ),
        CssProperty::TextDecorationStyle(p) => format!(
            "CssProperty::TextDecorationStyle({})",
            print_css_property_value(p, tabs, "StyleTextDecorationStyle")
        ),
        CssProperty::TextUnderlineOffset(p) => format!(
            "CssProperty::TextUnderlineOffset({})",
            print_css_property_value(p, tabs, "StyleTextUnderlineOffset")
        ),
        CssProperty::TextUnderlinePosition(p) => format!(
            "CssProperty::TextUnderlinePosition({})",
            print_css_property_value(p, tabs, "StyleTextUnderlinePosition")
        ),
        CssProperty::TextDecorationColor(p) => format!(
            "CssProperty::TextDecorationColor({})",
            print_css_property_value(p, tabs, "StyleTextDecorationColor")
        ),
        CssProperty::TextDecorationThickness(p) => format!(
            "CssProperty::TextDecorationThickness({})",
            print_css_property_value(p, tabs, "StyleTextDecorationThickness")
        ),
        CssProperty::TextWrap(p) => format!(
            "CssProperty::TextWrap({})",
            print_css_property_value(p, tabs, "StyleTextWrap")
        ),
        CssProperty::FontVariantPosition(p) => format!(
            "CssProperty::FontVariantPosition({})",
            print_css_property_value(p, tabs, "StyleFontVariantPosition")
        ),
        CssProperty::TextRendering(p) => format!(
            "CssProperty::TextRendering({})",
            print_css_property_value(p, tabs, "StyleTextRendering")
        ),
        CssProperty::FontVariantLigatures(p) => format!(
            "CssProperty::FontVariantLigatures({})",
            print_css_property_value(p, tabs, "StyleFontVariantLigatures")
        ),
        CssProperty::FontVariantEastAsian(p) => format!(
            "CssProperty::FontVariantEastAsian({})",
            print_css_property_value(p, tabs, "StyleFontVariantEastAsian")
        ),
        CssProperty::FontSynthesisWeight(p) => format!(
            "CssProperty::FontSynthesisWeight({})",
            print_css_property_value(p, tabs, "StyleFontSynthesis")
        ),
        CssProperty::FontSynthesisStyle(p) => format!(
            "CssProperty::FontSynthesisStyle({})",
            print_css_property_value(p, tabs, "StyleFontSynthesis")
        ),
        CssProperty::FontSynthesisSmallCaps(p) => format!(
            "CssProperty::FontSynthesisSmallCaps({})",
            print_css_property_value(p, tabs, "StyleFontSynthesis")
        ),
        CssProperty::FontSynthesisPosition(p) => format!(
            "CssProperty::FontSynthesisPosition({})",
            print_css_property_value(p, tabs, "StyleFontSynthesis")
        ),
        CssProperty::CounterSet(p) => format!(
            "CssProperty::CounterSet({})",
            print_css_property_value(p, tabs, "CounterSet")
        ),
        CssProperty::Quotes(p) => format!(
            "CssProperty::Quotes({})",
            print_css_property_value(p, tabs, "StyleQuotes")
        ),
        CssProperty::BackgroundOrigin(p) => format!(
            "CssProperty::BackgroundOrigin({})",
            print_css_property_value(p, tabs, "StyleBackgroundOriginVec")
        ),
        CssProperty::BackgroundColor(p) => format!(
            "CssProperty::BackgroundColor({})",
            print_css_property_value(p, tabs, "StyleBackgroundContent")
        ),
        CssProperty::TableLayout(p) => format!(
            "CssProperty::TableLayout({})",
            print_css_property_value(p, tabs, "LayoutTableLayout")
        ),
        CssProperty::BorderCollapse(p) => format!(
            "CssProperty::BorderCollapse({})",
            print_css_property_value(p, tabs, "StyleBorderCollapse")
        ),
        CssProperty::BorderSpacing(p) => format!(
            "CssProperty::BorderSpacing({})",
            print_css_property_value(p, tabs, "LayoutBorderSpacing")
        ),
        CssProperty::CaptionSide(p) => format!(
            "CssProperty::CaptionSide({})",
            print_css_property_value(p, tabs, "StyleCaptionSide")
        ),
        CssProperty::EmptyCells(p) => format!(
            "CssProperty::EmptyCells({})",
            print_css_property_value(p, tabs, "StyleEmptyCells")
        ),
        CssProperty::FontWeight(p) => format!(
            "CssProperty::FontWeight({})",
            print_css_property_value(p, tabs, "StyleFontWeight")
        ),
        CssProperty::FontStyle(p) => format!(
            "CssProperty::FontStyle({})",
            print_css_property_value(p, tabs, "StyleFontStyle")
        ),
    }
}

#[cfg(feature = "codegen")]
fn print_css_property_value<T: FormatAsRustCode>(
    prop_val: &CssPropertyValue<T>,
    tabs: usize,
    property_value_type: &'static str,
) -> String {
    match prop_val {
        CssPropertyValue::Auto => format!("{property_value_type}Value::Auto"),
        CssPropertyValue::None => format!("{property_value_type}Value::None"),
        CssPropertyValue::Initial => format!("{property_value_type}Value::Initial"),
        CssPropertyValue::Inherit => format!("{property_value_type}Value::Inherit"),
        CssPropertyValue::Revert => format!("{property_value_type}Value::Revert"),
        CssPropertyValue::Unset => format!("{property_value_type}Value::Unset"),
        CssPropertyValue::Exact(t) => format!(
            "{}Value::Exact({})",
            property_value_type,
            t.format_as_rust_code(tabs)
        ),
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod autotest_generated {
    use super::*;
    use crate::props::basic::animation::AnimationInterpolationFunction;

    // helpers

    fn resolver() -> InterpolateResolver {
        InterpolateResolver {
            interpolate_func: AnimationInterpolationFunction::Linear,
            parent_rect_width: 800.0,
            parent_rect_height: 600.0,
            current_rect_width: 400.0,
            current_rect_height: 300.0,
        }
    }

    fn font_size(px: f32) -> CssProperty {
        CssProperty::font_size(StyleFontSize {
            inner: PixelValue::px(px),
        })
    }

    fn font_size_px_of(prop: &CssProperty) -> f32 {
        match prop {
            CssProperty::FontSize(CssPropertyValue::Exact(fs)) => fs.inner.number.get(),
            other => panic!("expected an exact FontSize, got {other:?}"),
        }
    }

    /// The five CSS table properties that `CssPropertyType::to_str()` names but
    /// `CSS_PROPERTY_KEY_MAP` never registers, so `from_str` can't find them.
    /// See `bug_table_properties_are_unreachable_from_stylesheet_text`.
    // Every property type now resolves through CSS_PROPERTY_KEY_MAP.
    const KEYS_MISSING_FROM_KEY_MAP: &[CssPropertyType] = &[];

    // CssKeyMap / get_css_key_map

    #[test]
    fn key_map_is_populated_and_deterministic() {
        let a = get_css_key_map();
        let b = CssKeyMap::get();
        assert_eq!(a, b, "CssKeyMap::get() must equal get_css_key_map()");
        assert!(!a.non_shorthands.is_empty());
        assert!(!a.shorthands.is_empty());
        // Every registered key resolves back to the type it was registered under.
        for (k, v) in &a.non_shorthands {
            assert_eq!(CssPropertyType::from_str(k, &a), Some(*v), "key {k}");
        }
        for (k, v) in &a.shorthands {
            assert_eq!(
                CombinedCssPropertyType::from_str(k, &a),
                Some(*v),
                "shorthand {k}"
            );
        }
    }

    // from_str: malformed / boundary / unicode

    #[test]
    fn from_str_empty_input_returns_none() {
        let map = get_css_key_map();
        assert_eq!(CssPropertyType::from_str("", &map), None);
        assert_eq!(CombinedCssPropertyType::from_str("", &map), None);
    }

    #[test]
    fn from_str_whitespace_only_returns_none() {
        let map = get_css_key_map();
        for input in ["   ", "\t", "\n", "\r\n", " \t \n \r ", "\u{a0}"] {
            assert_eq!(CssPropertyType::from_str(input, &map), None, "{input:?}");
            assert_eq!(
                CombinedCssPropertyType::from_str(input, &map),
                None,
                "{input:?}"
            );
        }
    }

    #[test]
    fn from_str_trims_surrounding_whitespace() {
        let map = get_css_key_map();
        assert_eq!(
            CssPropertyType::from_str("  \t width \n ", &map),
            Some(CssPropertyType::Width)
        );
        assert_eq!(
            CombinedCssPropertyType::from_str("\n border \t", &map),
            Some(CombinedCssPropertyType::Border)
        );
    }

    #[test]
    fn from_str_garbage_returns_none() {
        let map = get_css_key_map();
        for input in [
            "asdfasdfasdf",
            ";",
            "{}",
            "widthh",
            "wid th",
            "width:",
            "width;garbage",
            "width!important",
            "\0",
            "\u{0}width\u{0}",
            "../../etc/passwd",
            "%s%s%s%n",
            "-",
            "--",
            "--custom-property",
        ] {
            assert_eq!(CssPropertyType::from_str(input, &map), None, "{input:?}");
            assert_eq!(
                CombinedCssPropertyType::from_str(input, &map),
                None,
                "{input:?}"
            );
        }
    }

    #[test]
    fn from_str_is_case_sensitive() {
        // CSS keys are case-insensitive per spec, but these lookups are raw map
        // hits: normalization is the caller's job (see parser2). Locked in so a
        // future change to the casing contract is a deliberate, visible one.
        let map = get_css_key_map();
        for input in ["WIDTH", "Width", "wIdTh"] {
            assert_eq!(CssPropertyType::from_str(input, &map), None, "{input:?}");
        }
        assert_eq!(
            CssPropertyType::from_str("width", &map),
            Some(CssPropertyType::Width)
        );
    }

    #[test]
    fn from_str_boundary_number_strings_return_none() {
        let map = get_css_key_map();
        for input in [
            "0",
            "-0",
            "NaN",
            "nan",
            "inf",
            "-inf",
            "Infinity",
            "9223372036854775807",                     // i64::MAX
            "-9223372036854775808",                    // i64::MIN
            "340282350000000000000000000000000000000", // ~f32::MAX
            "1e309",                                   // overflows f64
            "0.00000000000000000001",
        ] {
            assert_eq!(CssPropertyType::from_str(input, &map), None, "{input:?}");
            assert_eq!(
                CombinedCssPropertyType::from_str(input, &map),
                None,
                "{input:?}"
            );
        }
    }

    #[test]
    fn from_str_unicode_does_not_panic() {
        let map = get_css_key_map();
        for input in [
            "\u{1F600}",                // emoji
            "wi\u{0301}dth",            // combining acute accent
            "\u{202E}width",            // RTL override
            "ｗｉｄｔｈ",               // fullwidth latin
            "width\u{FEFF}",            // BOM suffix
            "𝓌𝒾𝒹𝓉𝒽",                    // mathematical script
            "ширина",                   // cyrillic
            "\u{0301}\u{0301}\u{0301}", // lone combining marks
        ] {
            assert_eq!(CssPropertyType::from_str(input, &map), None, "{input:?}");
            assert_eq!(
                CombinedCssPropertyType::from_str(input, &map),
                None,
                "{input:?}"
            );
        }
    }

    #[test]
    fn from_str_extremely_long_input_does_not_panic_or_hang() {
        let map = get_css_key_map();
        let huge = "width".repeat(200_000); // 1_000_000 chars
        assert_eq!(huge.len(), 1_000_000);
        assert_eq!(CssPropertyType::from_str(&huge, &map), None);
        assert_eq!(CombinedCssPropertyType::from_str(&huge, &map), None);

        // A valid key buried in a megabyte of padding is still not a valid key.
        let padded = format!("{}width{}", "x".repeat(500_000), "x".repeat(500_000));
        assert_eq!(CssPropertyType::from_str(&padded, &map), None);
    }

    #[test]
    fn from_str_deeply_nested_brackets_do_not_stack_overflow() {
        let map = get_css_key_map();
        let nested = format!("{}{}", "(".repeat(10_000), ")".repeat(10_000));
        assert_eq!(CssPropertyType::from_str(&nested, &map), None);
        assert_eq!(CombinedCssPropertyType::from_str(&nested, &map), None);
    }

    #[test]
    fn from_str_valid_minimal_positive_control() {
        let map = get_css_key_map();
        assert_eq!(
            CssPropertyType::from_str("width", &map),
            Some(CssPropertyType::Width)
        );
        assert_eq!(
            CssPropertyType::from_str("justify-content", &map),
            Some(CssPropertyType::JustifyContent)
        );
        assert_eq!(
            CombinedCssPropertyType::from_str("border", &map),
            Some(CombinedCssPropertyType::Border)
        );
    }

    #[test]
    fn word_wrap_is_a_registered_alias_for_overflow_wrap() {
        let map = get_css_key_map();
        assert_eq!(
            CssPropertyType::from_str("word-wrap", &map),
            Some(CssPropertyType::OverflowWrap)
        );
        assert_eq!(
            CssPropertyType::from_str("overflow-wrap", &map),
            Some(CssPropertyType::OverflowWrap)
        );
        // The alias is not the canonical name.
        assert_eq!(CssPropertyType::OverflowWrap.to_str(), "overflow-wrap");
    }

    #[test]
    fn keys_present_in_both_maps_are_shorthand_shadowed() {
        // These four strings are registered in *both* key maps. parser2 consults
        // the shorthand map first, so the CombinedCssPropertyType always wins and
        // the same-named CssPropertyType is never reached from stylesheet text.
        let map = get_css_key_map();
        for k in ["background", "font", "gap", "grid-gap"] {
            assert!(
                CssPropertyType::from_str(k, &map).is_some(),
                "{k} should be in the non-shorthand map"
            );
            assert!(
                CombinedCssPropertyType::from_str(k, &map).is_some(),
                "{k} should be in the shorthand map"
            );
        }
    }

    // to_str / Display / Debug round-trips

    #[test]
    fn css_property_type_to_str_is_non_empty_and_unique() {
        let mut seen = BTreeMap::new();
        for t in CssPropertyType::iter() {
            let s = t.to_str();
            assert!(!s.is_empty(), "{t:?} has an empty to_str()");
            assert!(
                !s.contains(' '),
                "{t:?} to_str() contains whitespace: {s:?}"
            );
            assert_eq!(s.trim(), s, "{t:?} to_str() is not trimmed: {s:?}");
            if let Some(prev) = seen.insert(s, t) {
                panic!("to_str() collision: {prev:?} and {t:?} both return {s:?}");
            }
        }
        assert_eq!(seen.len(), CssPropertyType::ALL.len());
    }

    #[test]
    fn css_property_type_display_and_debug_agree_with_to_str() {
        for t in CssPropertyType::iter() {
            assert_eq!(format!("{t}"), t.to_str());
            assert_eq!(format!("{t:?}"), t.to_str());
        }
    }

    #[test]
    fn css_property_type_iter_matches_all() {
        let collected: Vec<CssPropertyType> = CssPropertyType::iter().collect();
        assert_eq!(collected.as_slice(), CssPropertyType::ALL);
        // Iteration is repeatable (no interior state).
        let again: Vec<CssPropertyType> = CssPropertyType::iter().collect();
        assert_eq!(collected, again);
    }

    #[test]
    fn css_property_type_to_str_round_trips_except_known_gap() {
        // parse(serialize(x)) == x for every property type that is actually
        // registered in the key map. The set that fails to round-trip is pinned
        // to the five table properties below; a sixth regression fails here.
        let map = get_css_key_map();
        let mut unreachable = Vec::new();
        for t in CssPropertyType::iter() {
            match CssPropertyType::from_str(t.to_str(), &map) {
                Some(back) => assert_eq!(back, t, "{t:?} round-tripped to the wrong type"),
                None => unreachable.push(t),
            }
        }
        assert_eq!(
            unreachable.as_slice(),
            KEYS_MISSING_FROM_KEY_MAP,
            "the set of property types missing from CSS_PROPERTY_KEY_MAP changed"
        );
    }

    #[test]
    fn bug_table_properties_are_unreachable_from_stylesheet_text() {
        let map = get_css_key_map();
        for t in KEYS_MISSING_FROM_KEY_MAP {
            assert_eq!(
                CssPropertyType::from_str(t.to_str(), &map),
                Some(*t),
                "`{}` has a to_str() name and a working value parser, but no key-map entry, so \
                 parser2 rejects the declaration outright",
                t.to_str()
            );
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn table_property_value_parsers_work_even_though_the_keys_do_not_resolve() {
        // Proves the gap above is purely in CSS_PROPERTY_KEY_MAP: given the key
        // *type*, every one of these values parses fine. Only the string -> type
        // lookup is missing.
        for (t, value) in [
            (CssPropertyType::TableLayout, "fixed"),
            (CssPropertyType::BorderCollapse, "collapse"),
            (CssPropertyType::CaptionSide, "top"),
            (CssPropertyType::EmptyCells, "hide"),
        ] {
            let parsed = parse_css_property(t, value)
                .unwrap_or_else(|e| panic!("`{}: {value}` should parse: {e}", t.to_str()));
            assert_eq!(parsed.get_type(), t);
        }
    }

    #[test]
    fn combined_css_property_type_round_trips_and_display_agrees() {
        let map = get_css_key_map();
        for t in map.shorthands.values() {
            let s = t.to_str(&map);
            assert!(!s.is_empty());
            assert_eq!(
                CombinedCssPropertyType::from_str(s, &map),
                Some(*t),
                "{t:?} did not round-trip"
            );
            // Display is derived from the static array, to_str from the map:
            // the two sources must not drift apart.
            assert_eq!(format!("{t}"), s, "Display disagrees with to_str for {t:?}");
        }
        assert_eq!(map.shorthands.len(), COMBINED_CSS_PROPERTIES_KEY_MAP.len());
    }

    // predicates: totality + known true/false

    #[test]
    fn is_inheritable_matches_the_css_spec_for_known_properties() {
        for t in [
            CssPropertyType::TextColor,
            CssPropertyType::FontFamily,
            CssPropertyType::FontSize,
            CssPropertyType::LineHeight,
            CssPropertyType::Visibility,
            CssPropertyType::Cursor,
            CssPropertyType::WritingMode,
        ] {
            assert!(t.is_inheritable(), "{t:?} is inherited per CSS spec");
        }
        for t in [
            CssPropertyType::Width,
            CssPropertyType::Height,
            CssPropertyType::Display,
            CssPropertyType::Position,
            CssPropertyType::Opacity,
            CssPropertyType::Transform,
            CssPropertyType::BackgroundContent,
            CssPropertyType::UnicodeBidi, // explicitly non-inherited, see +spec:display-property
        ] {
            assert!(!t.is_inheritable(), "{t:?} is NOT inherited per CSS spec");
        }
    }

    #[test]
    fn predicates_are_total_over_every_property_type() {
        // Every predicate must return a deterministic bool for all 180 variants
        // without panicking, and must be pure (same answer twice).
        for t in CssPropertyType::iter() {
            assert_eq!(t.is_inheritable(), t.is_inheritable());
            assert_eq!(t.has_compact_encoding(), t.has_compact_encoding());
            assert_eq!(t.can_trigger_relayout(), t.can_trigger_relayout());
            assert_eq!(t.is_gpu_only_property(), t.is_gpu_only_property());
            assert_eq!(t.get_category(), t.get_category());
            assert_eq!(t.relayout_scope(false), t.relayout_scope(false));
            assert_eq!(t.relayout_scope(true), t.relayout_scope(true));
        }
    }

    #[test]
    fn is_gpu_only_property_is_exactly_opacity_and_transform() {
        let gpu: Vec<CssPropertyType> = CssPropertyType::iter()
            .filter(CssPropertyType::is_gpu_only_property)
            .collect();
        assert_eq!(
            gpu,
            vec![CssPropertyType::Opacity, CssPropertyType::Transform]
        );
    }

    #[test]
    fn has_compact_encoding_known_true_false() {
        assert!(CssPropertyType::Display.has_compact_encoding());
        assert!(CssPropertyType::Width.has_compact_encoding());
        assert!(CssPropertyType::FlexGrow.has_compact_encoding());
        assert!(!CssPropertyType::Transform.has_compact_encoding());
        assert!(!CssPropertyType::Filter.has_compact_encoding());
        assert!(!CssPropertyType::Content.has_compact_encoding());
    }

    #[test]
    fn can_trigger_relayout_known_true_false() {
        for t in [
            CssPropertyType::Width,
            CssPropertyType::Display,
            CssPropertyType::FontSize,
            CssPropertyType::MarginTop,
        ] {
            assert!(t.can_trigger_relayout(), "{t:?} affects geometry");
        }
        for t in [
            CssPropertyType::TextColor,
            CssPropertyType::Opacity,
            CssPropertyType::Transform,
            CssPropertyType::BackgroundContent,
        ] {
            assert!(!t.can_trigger_relayout(), "{t:?} is paint-only");
        }
    }

    #[test]
    fn get_category_is_derived_consistently_from_the_predicates() {
        for t in CssPropertyType::iter() {
            let expected = if t.is_gpu_only_property() {
                CssPropertyCategory::GpuOnly
            } else {
                match (t.is_inheritable(), t.can_trigger_relayout()) {
                    (true, true) => CssPropertyCategory::InheritedLayout,
                    (true, false) => CssPropertyCategory::InheritedPaint,
                    (false, true) => CssPropertyCategory::Layout,
                    (false, false) => CssPropertyCategory::Paint,
                }
            };
            assert_eq!(t.get_category(), expected, "{t:?}");
        }
        assert_eq!(
            CssPropertyType::Opacity.get_category(),
            CssPropertyCategory::GpuOnly
        );
        assert_eq!(
            CssPropertyType::Width.get_category(),
            CssPropertyCategory::Layout
        );
        assert_eq!(
            CssPropertyType::FontSize.get_category(),
            CssPropertyCategory::InheritedLayout
        );
    }

    // relayout_scope

    #[test]
    fn relayout_scope_never_contradicts_can_trigger_relayout() {
        // Any property where `can_trigger_relayout()` is false must map to `RelayoutScope::None`.
        for t in CssPropertyType::iter() {
            if !t.can_trigger_relayout() {
                for ifc in [false, true] {
                    assert_eq!(
                        t.relayout_scope(ifc),
                        RelayoutScope::None,
                        "{t:?} is paint-only but claims a relayout scope (ifc={ifc})"
                    );
                }
            }
        }
    }

    #[test]
    fn relayout_scope_paint_only_ignores_the_ifc_flag() {
        for t in [
            CssPropertyType::TextColor,
            CssPropertyType::Opacity,
            CssPropertyType::Transform,
            CssPropertyType::BackgroundContent,
            CssPropertyType::CaretColor,
            CssPropertyType::ObjectFit,
        ] {
            assert_eq!(t.relayout_scope(false), RelayoutScope::None, "{t:?}");
            assert_eq!(t.relayout_scope(true), RelayoutScope::None, "{t:?}");
        }
    }

    #[test]
    fn relayout_scope_upgrades_text_properties_only_inside_an_ifc() {
        // Font/text changes reflow an inline formatting context but do not
        // resize a block container that has only block children.
        for t in [
            CssPropertyType::FontSize,
            CssPropertyType::FontFamily,
            CssPropertyType::LineHeight,
            CssPropertyType::LetterSpacing,
        ] {
            assert_eq!(t.relayout_scope(true), RelayoutScope::IfcOnly, "{t:?}");
            assert_ne!(t.relayout_scope(false), RelayoutScope::IfcOnly, "{t:?}");
        }
    }

    // CssProperty keyword constructors: totality over all 180 variants

    #[test]
    fn keyword_constructors_preserve_the_property_type_for_every_variant() {
        // css_property_from_type! is a 180-arm hand-written macro: a single
        // copy-paste slip would silently build the wrong variant.
        for t in CssPropertyType::iter() {
            assert_eq!(CssProperty::none(t).get_type(), t, "none({t:?})");
            assert_eq!(CssProperty::auto(t).get_type(), t, "auto({t:?})");
            assert_eq!(CssProperty::initial(t).get_type(), t, "initial({t:?})");
            assert_eq!(CssProperty::inherit(t).get_type(), t, "inherit({t:?})");
        }
    }

    #[test]
    fn key_agrees_with_get_type_for_every_variant() {
        for t in CssPropertyType::iter() {
            assert_eq!(CssProperty::none(t).key(), t.to_str(), "{t:?}");
        }
    }

    #[test]
    fn value_and_format_css_are_well_formed_for_every_keyword_variant() {
        for t in CssPropertyType::iter() {
            for (ctor, keyword) in [
                (
                    CssProperty::none as fn(CssPropertyType) -> CssProperty,
                    "none",
                ),
                (CssProperty::auto, "auto"),
                (CssProperty::initial, "initial"),
                (CssProperty::inherit, "inherit"),
            ] {
                let prop = ctor(t);
                assert_eq!(prop.value(), keyword, "{t:?} {keyword}");
                assert!(!prop.value().is_empty());
                assert_eq!(
                    prop.format_css(),
                    format!("{}: {keyword};", t.to_str()),
                    "{t:?} {keyword}"
                );
            }
        }
    }

    #[test]
    fn format_css_does_not_panic_on_extreme_and_non_finite_numbers() {
        for px in [
            0.0,
            -0.0,
            1.0,
            -1.0,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            f32::EPSILON,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            let prop = font_size(px);
            let css = prop.format_css();
            assert!(!css.is_empty(), "empty css for font-size {px}");
            assert!(css.starts_with("font-size: "), "malformed: {css:?}");
            assert!(css.ends_with(';'), "malformed: {css:?}");
            assert_eq!(prop.get_type(), CssPropertyType::FontSize);
        }
    }

    #[test]
    fn extreme_float_inputs_saturate_rather_than_wrap() {
        // FloatValue stores a fixed-point isize; `f32 as isize` saturates, so
        // huge magnitudes must clamp and NaN must land on a defined value.
        assert!(font_size_px_of(&font_size(f32::INFINITY)) > 0.0);
        assert!(font_size_px_of(&font_size(f32::NEG_INFINITY)) < 0.0);
        assert_eq!(font_size_px_of(&font_size(f32::NAN)), 0.0);
        assert_eq!(font_size_px_of(&font_size(0.0)), 0.0);
        assert_eq!(font_size_px_of(&font_size(16.0)), 16.0);
        assert_eq!(font_size_px_of(&font_size(-16.0)), -16.0);
    }

    // interpolate

    #[test]
    fn interpolate_at_and_beyond_the_endpoints() {
        let r = resolver();
        let a = font_size(10.0);
        let b = font_size(20.0);

        assert_eq!(a.interpolate(&b, 0.0, &r), a, "t=0 must return self");
        assert_eq!(a.interpolate(&b, 1.0, &r), b, "t=1 must return other");
        assert_eq!(a.interpolate(&b, -0.0, &r), a);
        assert_eq!(a.interpolate(&b, -5.0, &r), a, "t<0 clamps to self");
        assert_eq!(a.interpolate(&b, 5.0, &r), b, "t>1 clamps to other");
        assert_eq!(a.interpolate(&b, f32::NEG_INFINITY, &r), a);
        assert_eq!(a.interpolate(&b, f32::INFINITY, &r), b);
        assert_eq!(a.interpolate(&b, f32::MIN, &r), a);
        assert_eq!(a.interpolate(&b, f32::MAX, &r), b);
    }

    #[test]
    fn interpolate_midpoint_is_the_linear_average() {
        let r = resolver();
        let out = font_size(0.0).interpolate(&font_size(100.0), 0.5, &r);
        let px = font_size_px_of(&out);
        assert!(
            (px - 50.0).abs() < 1.0,
            "linear midpoint of 0px..100px should be ~50px, got {px}"
        );
    }

    #[test]
    fn interpolate_a_solid_background_colour_tweens_and_a_stopless_gradient_jumps() {
        use crate::props::style::background::{LinearGradient, StyleBackgroundContent as B};
        let r = resolver();
        let solid = |c: ColorU| CssProperty::background_content(vec![B::Color(c)].into());
        let off = ColorU {
            r: 200,
            g: 200,
            b: 200,
            a: 255,
        };
        let on = ColorU {
            r: 0,
            g: 100,
            b: 255,
            a: 255,
        };

        // A switch track fading from its off to its on color passes through
        // the colors in between instead of snapping at the half-way mark.
        let mid = solid(off).interpolate(&solid(on), 0.5, &r);
        let CssProperty::BackgroundContent(CssPropertyValue::Exact(layers)) = &mid else {
            panic!("expected an exact background, got {mid:?}");
        };
        let [B::Color(c)] = layers.as_slice() else {
            panic!("expected one solid colour layer, got {layers:?}");
        };
        assert!(
            (99..=101).contains(&c.r) && (149..=151).contains(&c.g) && (227..=228).contains(&c.b),
            "the half-way colour lies between the ends, got {c:?}"
        );

        // Stop-less gradients cannot interpolate smoothly and fall back to the discrete midpoint switch.
        let gradient = CssProperty::background_content(
            vec![B::LinearGradient(LinearGradient::default())].into(),
        );
        assert_eq!(solid(off).interpolate(&gradient, 0.25, &r), solid(off));
        assert_eq!(solid(off).interpolate(&gradient, 0.75, &r), gradient);
    }

    #[test]
    fn a_background_colour_fades_to_and_from_no_background() {
        use crate::props::style::background::StyleBackgroundContent as B;
        let r = resolver();
        let blue = ColorU {
            r: 11,
            g: 94,
            b: 215,
            a: 255,
        };
        let colour = CssProperty::background_color(B::Color(blue));
        let unset = CssProperty::auto(CssPropertyType::BackgroundColor);
        // Unset `background-color` fades to/from transparent with the active color's RGB preserved.
        for (from, to, alpha) in [(&colour, &unset, 191), (&unset, &colour, 64)] {
            let quarter = from.interpolate(to, 0.25, &r);
            let CssProperty::BackgroundColor(CssPropertyValue::Exact(B::Color(c))) = quarter else {
                panic!("expected a colour a quarter of the way, got {quarter:?}");
            };
            assert!(
                c.a.abs_diff(alpha) <= 1 && (c.r, c.g, c.b) == (11, 94, 215),
                "a quarter of the way the colour shows at alpha {alpha}, got {c:?}"
            );
        }
        // The ends are the ends.
        assert_eq!(colour.interpolate(&unset, 1.0, &r), unset);
        assert_eq!(unset.interpolate(&colour, 0.0, &r), unset);
    }

    #[test]
    fn interpolate_nan_t_does_not_panic_and_keeps_the_property_type() {
        let r = resolver();
        let a = font_size(10.0);
        let b = font_size(20.0);
        // NaN fails both the `t <= 0.0` and `t >= 1.0` guards and survives
        // f32::clamp, so it reaches the per-property interpolators.
        let out = a.interpolate(&b, f32::NAN, &r);
        assert_eq!(out.get_type(), CssPropertyType::FontSize);
        assert!(!out.format_css().is_empty());
    }

    #[test]
    fn interpolate_extreme_endpoints_do_not_panic() {
        let r = resolver();
        for (from, to) in [
            (f32::MAX, f32::MIN),
            (f32::MIN, f32::MAX),
            (f32::INFINITY, f32::NEG_INFINITY),
            (f32::NAN, 10.0),
            (10.0, f32::NAN),
            (0.0, 0.0),
        ] {
            for t in [0.25, 0.5, 0.75] {
                let out = font_size(from).interpolate(&font_size(to), t, &r);
                assert_eq!(out.get_type(), CssPropertyType::FontSize);
                assert!(!out.format_css().is_empty());
            }
        }
    }

    #[test]
    fn interpolate_between_mismatched_types_falls_back_without_panic() {
        let r = resolver();
        let width = CssProperty::width(LayoutWidth::Px(PixelValue::px(10.0)));
        let height = CssProperty::height(LayoutHeight::Px(PixelValue::px(20.0)));

        // Not animatable across types: snaps to the nearer endpoint.
        assert_eq!(width.interpolate(&height, 0.25, &r), width);
        assert_eq!(width.interpolate(&height, 0.75, &r), height);
        // NaN takes neither branch of `t > 0.5`, so it must fall back to self.
        assert_eq!(width.interpolate(&height, f32::NAN, &r), width);
    }

    #[test]
    fn interpolate_keyword_operands_fall_back_to_defaults_without_panic() {
        let r = resolver();
        // `auto`/`inherit` carry no concrete value; interpolating them must not
        // unwrap a missing property.
        let auto = CssProperty::auto(CssPropertyType::FontSize);
        let inherit = CssProperty::inherit(CssPropertyType::FontSize);
        let exact = font_size(24.0);

        for (a, b) in [
            (&auto, &exact),
            (&exact, &auto),
            (&inherit, &exact),
            (&auto, &inherit),
        ] {
            let out = a.interpolate(b, 0.5, &r);
            assert_eq!(out.get_type(), CssPropertyType::FontSize);
            assert!(!out.format_css().is_empty());
        }
    }

    // parse_css_property

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_keyword_shortcut_works_for_every_property_type() {
        // `initial` / `inherit` short-circuit before any key-specific parsing,
        // so they must succeed for all 180 types and keep the requested type.
        for t in CssPropertyType::iter() {
            for keyword in ["initial", "inherit"] {
                let parsed = parse_css_property(t, keyword)
                    .unwrap_or_else(|e| panic!("{}: {keyword} failed: {e}", t.to_str()));
                assert_eq!(parsed.get_type(), t, "{t:?} {keyword}");
                assert_eq!(parsed.value(), keyword);
            }
            // Surrounding whitespace is trimmed before the keyword match.
            let parsed = parse_css_property(t, "  \t initial \n ")
                .unwrap_or_else(|e| panic!("{}: padded initial failed: {e}", t.to_str()));
            assert_eq!(parsed, CssProperty::initial(t), "{t:?}");
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_valid_minimal_positive_control() {
        let width = parse_css_property(CssPropertyType::Width, "100px").expect("100px is valid");
        assert_eq!(width.get_type(), CssPropertyType::Width);
        assert_eq!(width.value(), "100px");
        assert_eq!(width.format_css(), "width: 100px;");

        let display =
            parse_css_property(CssPropertyType::Display, "flex").expect("flex is valid display");
        assert_eq!(display.get_type(), CssPropertyType::Display);

        // text-overflow: full dispatch through parse_css_property -> typed CssProperty,
        // correct type mapping, and canonical serialization.
        let text_overflow = parse_css_property(CssPropertyType::TextOverflow, "ellipsis")
            .expect("ellipsis is valid text-overflow");
        assert_eq!(text_overflow.get_type(), CssPropertyType::TextOverflow);
        assert_eq!(
            text_overflow,
            CssProperty::TextOverflow(CssPropertyValue::Exact(StyleTextOverflow::Ellipsis))
        );
        assert_eq!(text_overflow.value(), "ellipsis");
        assert_eq!(text_overflow.format_css(), "text-overflow: ellipsis;");
        assert!(parse_css_property(CssPropertyType::TextOverflow, "bogus").is_err());
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_empty_and_whitespace_only_are_rejected() {
        for value in ["", " ", "\t", "\n", "   \t\n  "] {
            assert!(
                parse_css_property(CssPropertyType::Width, value).is_err(),
                "width: {value:?} should not parse"
            );
            assert!(
                parse_css_property(CssPropertyType::TextColor, value).is_err(),
                "color: {value:?} should not parse"
            );
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_garbage_is_rejected_without_panicking() {
        for value in [
            "!!!",
            "not-a-value",
            "100pxx",
            "px100",
            "100 px",
            ";",
            "}",
            "100px;",
            "100px !important",
            "\0",
            "#gg0000",
            "rgb(",
            "rgb(1,2",
        ] {
            assert!(
                parse_css_property(CssPropertyType::Width, value).is_err()
                    || parse_css_property(CssPropertyType::TextColor, value).is_err(),
                "{value:?} parsed as both a width and a color"
            );
        }
        // Spot-check the ones that must be rejected by *both* parsers.
        for value in ["!!!", "not-a-value", "\0", ";"] {
            assert!(parse_css_property(CssPropertyType::Width, value).is_err());
            assert!(parse_css_property(CssPropertyType::TextColor, value).is_err());
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_unicode_is_rejected_without_panicking() {
        for value in [
            "\u{1F600}",
            "100\u{0301}px",
            "\u{202E}100px",
            "１００ｐｘ",
            "100px\u{FEFF}",
            "红色",
        ] {
            // Must not panic; a multibyte slice must never be cut mid-codepoint.
            let _ = parse_css_property(CssPropertyType::Width, value).is_err();
            let _ = parse_css_property(CssPropertyType::TextColor, value).is_err();
            let _ = parse_css_property(CssPropertyType::FontFamily, value).is_ok();
        }
        assert!(parse_css_property(CssPropertyType::Width, "\u{1F600}").is_err());
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_boundary_numbers_do_not_panic() {
        for value in [
            "0",
            "0px",
            "-0px",
            "-1px",
            "2147483647px",
            "-2147483648px",
            "9223372036854775807px",
            "340282350000000000000000000000000000000px",
            "1e309px",
            "NaNpx",
            "infpx",
            "0.00000000000000000001px",
            "99999999999999999999999999999999999999999999px",
        ] {
            // The contract is "no panic, no overflow trap" — a saturating Ok or a
            // clean Err are both acceptable, a debug-overflow panic is not.
            let parsed = parse_css_property(CssPropertyType::Width, value);
            if let Ok(p) = parsed {
                assert_eq!(p.get_type(), CssPropertyType::Width, "{value:?}");
                assert!(!p.format_css().is_empty(), "{value:?}");
            }
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_extremely_long_input_does_not_hang() {
        // Long *digit* runs stay at 100k: the float parser is the expensive part
        // and the point is to prove it terminates, not to benchmark it.
        let huge = "1".repeat(100_000);
        if let Ok(p) = parse_css_property(CssPropertyType::Width, &huge) {
            assert_eq!(p.get_type(), CssPropertyType::Width);
        }
        let huge_px = format!("{}px", "9".repeat(100_000));
        let _ = parse_css_property(CssPropertyType::Width, &huge_px);

        // Pure garbage is rejected on the first byte, so a full megabyte is cheap.
        let huge_garbage = "z".repeat(1_000_000);
        assert!(parse_css_property(CssPropertyType::Width, &huge_garbage).is_err());
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_deeply_nested_calc_does_not_stack_overflow() {
        // parse_calc_expression is an iterative stack machine, not a recursive
        // descent parser, so deep nesting must stay on the heap.
        let depth = 10_000;
        let nested = format!("calc({}1px{})", "(".repeat(depth), ")".repeat(depth));
        let _ = parse_css_property(CssPropertyType::Width, &nested);

        let unbalanced = format!("calc({})", "(".repeat(depth));
        let _ = parse_css_property(CssPropertyType::Width, &unbalanced);
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_css_property_leading_trailing_junk_is_handled_deterministically() {
        // Padding is trimmed...
        let padded = parse_css_property(CssPropertyType::Width, "  \t 100px \n ")
            .expect("surrounding whitespace should be trimmed");
        assert_eq!(padded.value(), "100px");
        assert_eq!(
            padded,
            parse_css_property(CssPropertyType::Width, "100px").unwrap()
        );
        // ...but embedded junk is not silently dropped.
        assert!(parse_css_property(CssPropertyType::Width, "100px;garbage").is_err());
        assert!(parse_css_property(CssPropertyType::Width, "garbage 100px").is_err());
    }

    // parse_combined_css_property

    #[test]
    #[cfg(feature = "parser")]
    fn parse_combined_css_property_valid_minimal_positive_control() {
        let props = parse_combined_css_property(CombinedCssPropertyType::Margin, "10px")
            .expect("margin: 10px is valid");
        let types: Vec<CssPropertyType> = props.iter().map(CssProperty::get_type).collect();
        assert_eq!(
            types,
            vec![
                CssPropertyType::MarginTop,
                CssPropertyType::MarginBottom,
                CssPropertyType::MarginLeft,
                CssPropertyType::MarginRight,
            ]
        );
        for p in &props {
            assert_eq!(p.value(), "10px");
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_combined_css_property_expands_every_shorthand_or_errors_cleanly() {
        // `initial` short-circuits ahead of every value parser, so all 27
        // shorthands must expand to a non-empty list of `initial` longhands.
        let map = get_css_key_map();
        for key in map.shorthands.values() {
            let props = parse_combined_css_property(*key, "initial")
                .unwrap_or_else(|e| panic!("{key:?}: initial failed: {e}"));
            assert!(
                !props.is_empty(),
                "{key:?} expanded to an empty property list"
            );
            for p in &props {
                assert_eq!(p.value(), "initial", "{key:?} -> {:?}", p.get_type());
                assert_eq!(*p, CssProperty::initial(p.get_type()), "{key:?}");
            }
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_combined_css_property_empty_and_whitespace_are_rejected() {
        for value in ["", " ", "\t\n", "    "] {
            assert!(
                parse_combined_css_property(CombinedCssPropertyType::Margin, value).is_err(),
                "margin: {value:?} should not parse"
            );
            assert!(
                parse_combined_css_property(CombinedCssPropertyType::BorderRadius, value).is_err(),
                "border-radius: {value:?} should not parse"
            );
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_combined_css_property_garbage_is_rejected_without_panicking() {
        for value in [
            "!!!",
            "not-a-value",
            "10pxx",
            ";",
            "\0",
            "10px 20px 30px 40px 50px",
        ] {
            assert!(
                parse_combined_css_property(CombinedCssPropertyType::Margin, value).is_err(),
                "margin: {value:?} should not parse"
            );
        }
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_combined_css_property_unicode_and_long_input_do_not_panic() {
        for value in ["\u{1F600}", "1\u{0301}0px", "１０ｐｘ", "红色"] {
            let _ = parse_combined_css_property(CombinedCssPropertyType::Margin, value).is_err();
            let _ =
                parse_combined_css_property(CombinedCssPropertyType::Background, value).is_err();
        }
        // The padding/margin parser parses every value before it counts them, so
        // 20k values already exercises the TooManyValues path without a long run.
        let many = "10px ".repeat(20_000);
        assert!(
            parse_combined_css_property(CombinedCssPropertyType::Margin, &many).is_err(),
            "20_000 margin values should be TooManyValues, not a panic"
        );
        let huge_garbage = "z".repeat(1_000_000);
        assert!(
            parse_combined_css_property(CombinedCssPropertyType::Margin, &huge_garbage).is_err()
        );
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parse_combined_css_property_nested_parens_do_not_stack_overflow() {
        let nested = format!("{}10px{}", "(".repeat(1_000), ")".repeat(1_000));
        let _ = parse_combined_css_property(CombinedCssPropertyType::Margin, &nested);
        let _ = parse_combined_css_property(CombinedCssPropertyType::Border, &nested);
    }

    // CssParsingError round-trip

    #[test]
    #[cfg(feature = "parser")]
    fn parsing_error_survives_the_owned_round_trip() {
        let err = parse_css_property(CssPropertyType::Width, "definitely-not-a-width")
            .expect_err("garbage width must fail");

        let owned = err.to_contained();
        let shared = owned.to_shared();

        // to_contained/to_shared must preserve the error, not flatten it to a
        // generic variant: the rendered message is the observable contract.
        assert_eq!(format!("{err}"), format!("{shared}"));
        assert!(!format!("{err}").is_empty());
        // ...and the round-trip is idempotent.
        let owned_again = shared.to_contained();
        assert_eq!(format!("{}", owned_again.to_shared()), format!("{err}"));
    }

    #[test]
    #[cfg(feature = "parser")]
    fn parsing_errors_round_trip_for_a_spread_of_property_kinds() {
        for t in [
            CssPropertyType::Width,
            CssPropertyType::TextColor,
            CssPropertyType::FontSize,
            CssPropertyType::Opacity,
            CssPropertyType::Transform,
            CssPropertyType::BackgroundContent,
        ] {
            let Err(err) = parse_css_property(t, "\u{1F600}not-valid\u{1F600}") else {
                continue;
            };
            let owned = err.to_contained();
            let round_tripped = owned.to_shared();
            assert_eq!(
                format!("{err}"),
                format!("{round_tripped}"),
                "{} error lost information in to_contained()",
                t.to_str()
            );
        }
    }
}

/// Verifies function-by-function `transform` interpolation per CSS Transforms 1 section 9 (`none`
/// acts as identity for the paired list).
#[cfg(test)]
mod transform_tween_tests {
    use super::*;
    use crate::props::basic::{
        angle::AngleValue, animation::AnimationInterpolationFunction, pixel::PixelValue,
    };

    fn linear() -> InterpolateResolver {
        InterpolateResolver {
            interpolate_func: AnimationInterpolationFunction::Linear,
            parent_rect_width: 100.0,
            parent_rect_height: 100.0,
            current_rect_width: 100.0,
            current_rect_height: 100.0,
        }
    }

    fn transform(list: Vec<StyleTransform>) -> CssProperty {
        CssProperty::const_transform(StyleTransformVec::from_vec(list))
    }

    fn rotate(deg: isize) -> CssProperty {
        transform(vec![StyleTransform::Rotate(AngleValue::const_deg(deg))])
    }

    fn functions(p: &CssProperty) -> Vec<StyleTransform> {
        match p {
            CssProperty::Transform(v) => v
                .get_property()
                .map(|l| l.as_ref().to_vec())
                .unwrap_or_default(),
            other => panic!("not a transform: {other:?}"),
        }
    }

    fn degrees(p: &CssProperty) -> f32 {
        match functions(p).as_slice() {
            [StyleTransform::Rotate(a)] => a.to_degrees_raw(),
            other => panic!("expected one rotate(), got {other:?}"),
        }
    }

    #[test]
    fn a_rotation_turns_through_the_angles_between() {
        let r = linear();
        let (closed, open) = (rotate(0), rotate(180));
        for (t, want) in [(0.25, 45.0), (0.5, 90.0), (0.75, 135.0)] {
            let got = degrees(&closed.interpolate(&open, t, &r));
            assert!((got - want).abs() < 0.01, "t={t}: {got} deg, want {want}");
        }
        // ...and back, the same way round (no shortest-path folding).
        let got = degrees(&open.interpolate(&closed, 0.25, &r));
        assert!((got - 135.0).abs() < 0.01, "closing, t=0.25: {got}");
    }

    #[test]
    fn a_rotation_past_a_full_turn_is_not_folded() {
        let got = degrees(&rotate(0).interpolate(&rotate(720), 0.5, &linear()));
        assert!((got - 360.0).abs() < 0.01, "half of two turns is one turn, got {got}");
    }

    /// No declared transform (`none`, or no value at all - what a transition
    /// seeded from a node without one starts at) tweens from the identity.
    #[test]
    fn none_tweens_from_the_identity_of_the_other_side() {
        let r = linear();
        let none = CssProperty::auto(CssPropertyType::Transform);
        let got = degrees(&none.interpolate(&rotate(180), 0.25, &r));
        assert!((got - 45.0).abs() < 0.01, "none -> rotate(180deg) at 1/4: {got}");
        let got = degrees(&rotate(180).interpolate(&none, 0.25, &r));
        assert!((got - 135.0).abs() < 0.01, "rotate(180deg) -> none at 1/4: {got}");
    }

    #[test]
    fn matching_translations_tween_per_function() {
        let from = transform(vec![
            StyleTransform::TranslateX(PixelValue::px(0.0)),
            StyleTransform::Rotate(AngleValue::const_deg(0)),
        ]);
        let to = transform(vec![
            StyleTransform::TranslateX(PixelValue::px(10.0)),
            StyleTransform::Rotate(AngleValue::const_deg(90)),
        ]);
        match functions(&from.interpolate(&to, 0.5, &linear())).as_slice() {
            [StyleTransform::TranslateX(x), StyleTransform::Rotate(a)] => {
                assert!((x.number.get() - 5.0).abs() < 0.01, "{x:?}");
                assert!((a.to_degrees_raw() - 45.0).abs() < 0.01, "{a:?}");
            }
            other => panic!("the function list must keep its shape: {other:?}"),
        }
    }

    /// Verifies that lists of differing transform functions fall back to a discrete midpoint switch.
    #[test]
    fn mismatched_lists_still_switch_half_way() {
        let r = linear();
        let turn = rotate(90);
        let shift = transform(vec![StyleTransform::TranslateY(PixelValue::px(10.0))]);
        assert_eq!(turn.interpolate(&shift, 0.25, &r), turn);
        assert_eq!(turn.interpolate(&shift, 0.75, &r), shift);
    }
}

/// Verifies layer-by-layer background interpolation: matching colors, matching gradient shapes/stop
/// counts, solid-to-gradient promotion, and cross-fade fallback for mismatched shapes or layer counts.
#[cfg(test)]
mod background_face_tween_tests {
    use super::*;
    use crate::props::{
        basic::{
            angle::AngleValue,
            animation::AnimationInterpolationFunction,
            color::{ColorOrSystem, ColorU},
            direction::{Direction, DirectionCorner, DirectionCorners},
            length::PercentageValue,
            pixel::PixelValue,
        },
        style::background::{
            BackgroundPositionHorizontal, BackgroundPositionVertical, ExtendMode, LinearGradient,
            NormalizedLinearColorStop, NormalizedLinearColorStopVec, RadialGradient,
            RadialGradientSize, Shape, StyleBackgroundContent as B, StyleBackgroundPosition,
        },
    };

    fn linear() -> InterpolateResolver {
        InterpolateResolver {
            interpolate_func: AnimationInterpolationFunction::Linear,
            parent_rect_width: 100.0,
            parent_rect_height: 100.0,
            current_rect_width: 100.0,
            current_rect_height: 100.0,
        }
    }

    fn rgb(r: u8, g: u8, b: u8) -> ColorU {
        ColorU { r, g, b, a: 255 }
    }

    /// A top-to-bottom face, `top` at 0 % and `bottom` at `at` %.
    fn face(top: ColorU, bottom: ColorU, at: isize) -> B {
        B::LinearGradient(LinearGradient {
            direction: Direction::FromTo(DirectionCorners {
                dir_from: DirectionCorner::Top,
                dir_to: DirectionCorner::Bottom,
            }),
            extend_mode: ExtendMode::Clamp,
            stops: NormalizedLinearColorStopVec::from_vec(vec![
                NormalizedLinearColorStop::new(PercentageValue::const_new(0), top),
                NormalizedLinearColorStop::new(PercentageValue::const_new(at), bottom),
            ]),
        })
    }

    fn background(layers: Vec<B>) -> CssProperty {
        CssProperty::background_content(layers.into())
    }

    #[test]
    fn two_faces_of_the_same_shape_tween_layer_by_layer() {
        let rest = background(vec![
            face(rgb(0, 0, 0), rgb(100, 100, 100), 100),
            B::Color(rgb(200, 0, 0)),
        ]);
        let hover = background(vec![
            face(rgb(200, 200, 200), rgb(0, 0, 0), 100),
            B::Color(rgb(0, 0, 200)),
        ]);
        assert_eq!(
            rest.interpolate(&hover, 0.5, &linear()),
            background(vec![
                face(rgb(100, 100, 100), rgb(50, 50, 50), 100),
                B::Color(rgb(100, 0, 100)),
            ]),
            "half way, every stop and every colour layer is half way"
        );
        assert_eq!(rest.interpolate(&hover, 0.0, &linear()), rest);
        assert_eq!(rest.interpolate(&hover, 1.0, &linear()), hover);
    }

    fn stops_of(stops: &[(isize, ColorU)]) -> NormalizedLinearColorStopVec {
        NormalizedLinearColorStopVec::from_vec(
            stops
                .iter()
                .map(|(at, c)| NormalizedLinearColorStop::new(PercentageValue::const_new(*at), *c))
                .collect(),
        )
    }

    /// A linear gradient raked at `deg` degrees.
    fn raked(deg: isize, stops: &[(isize, ColorU)]) -> B {
        B::LinearGradient(LinearGradient {
            direction: Direction::Angle(AngleValue::const_deg(deg)),
            extend_mode: ExtendMode::Clamp,
            stops: stops_of(stops),
        })
    }

    /// An elliptical radial gradient centered at (`x` %, `y` %).
    fn radial_at(x: isize, y: isize, stops: &[(isize, ColorU)]) -> B {
        B::RadialGradient(RadialGradient {
            shape: Shape::Ellipse,
            size: RadialGradientSize::FarthestCorner,
            position: StyleBackgroundPosition {
                horizontal: BackgroundPositionHorizontal::Exact(PixelValue::const_percent(x)),
                vertical: BackgroundPositionVertical::Exact(PixelValue::const_percent(y)),
            },
            extend_mode: ExtendMode::Clamp,
            stops: stops_of(stops),
        })
    }

    /// The layers of a `background` value.
    fn layers_of(p: &CssProperty) -> Vec<B> {
        match p {
            CssProperty::BackgroundContent(v) => v
                .get_property()
                .map(|l| l.as_ref().to_vec())
                .unwrap_or_default(),
            other => panic!("not a background: {other:?}"),
        }
    }

    /// `(offset in %, color)` of every stop of a linear or radial layer.
    fn stops(layer: &B) -> Vec<(f32, ColorU)> {
        let of = |s: &[NormalizedLinearColorStop]| {
            s.iter()
                .map(|s| match s.color {
                    ColorOrSystem::Color(c) => (s.offset.normalized() * 100.0, c),
                    ColorOrSystem::System(_) => panic!("a system colour in a tweened stop"),
                })
                .collect::<Vec<_>>()
        };
        match layer {
            B::LinearGradient(g) => of(g.stops.as_ref()),
            B::RadialGradient(g) => of(g.stops.as_ref()),
            other => panic!("not a linear or radial gradient: {other:?}"),
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    /// `c` at strength `a` (255 is opaque).
    fn alpha(c: ColorU, a: u8) -> ColorU {
        ColorU { a, ..c }
    }

    #[test]
    fn faces_whose_stops_moved_tween_the_stop_positions_too() {
        let r = linear();
        let one = background(vec![face(rgb(0, 0, 0), rgb(100, 100, 100), 100)]);
        let moved = background(vec![face(rgb(200, 200, 200), rgb(0, 0, 0), 50)]);
        let mid = one.interpolate(&moved, 0.5, &r);
        let [layer] = layers_of(&mid)
            .try_into()
            .expect("one layer, as on both ends");
        let s = stops(&layer);
        assert_eq!(s.len(), 2, "two stops, as on both ends: {s:?}");
        assert!(
            near(s[0].0, 0.0) && near(s[1].0, 75.0),
            "the stop half way from 100% to 50%: {s:?}"
        );
        assert_eq!((s[0].1, s[1].1), (rgb(100, 100, 100), rgb(50, 50, 50)));
    }

    #[test]
    fn a_stone_of_radial_layers_tweens_every_layer_and_its_streak_moves() {
        // Two-layer gradient fixture: stationary radial layer plus a linear streak that shifts stops on hover.
        let gem = radial_at(
            30,
            12,
            &[
                (0, rgb(122, 147, 198)),
                (48, rgb(47, 74, 133)),
                (100, rgb(30, 50, 96)),
            ],
        );
        let sheen = ColorU::new(255, 248, 215, 0);
        let rest = background(vec![
            gem.clone(),
            raked(
                115,
                &[
                    (6, sheen),
                    (15, alpha(sheen, 51)),
                    (22, alpha(sheen, 15)),
                    (32, sheen),
                ],
            ),
        ]);
        let hover = background(vec![
            gem.clone(),
            raked(
                115,
                &[
                    (4, sheen),
                    (14, alpha(sheen, 87)),
                    (23, alpha(sheen, 26)),
                    (34, sheen),
                ],
            ),
        ]);
        let mid = rest.interpolate(&hover, 0.5, &linear());
        let layers = layers_of(&mid);
        assert_eq!(
            layers.len(),
            2,
            "every layer pairs with its twin: {layers:?}"
        );
        assert_eq!(
            layers[0], gem,
            "a layer that does not change stays as it is"
        );
        let s = stops(&layers[1]);
        let offsets: Vec<f32> = s.iter().map(|(at, _)| *at).collect();
        assert!(
            near(offsets[0], 5.0)
                && near(offsets[1], 14.5)
                && near(offsets[2], 22.5)
                && near(offsets[3], 33.0),
            "half way, every stop is half way to where the hovered streak has it: {offsets:?}"
        );
        assert_eq!(s[1].1, alpha(sheen, 69), "and half as much brighter: {s:?}");
    }

    #[test]
    fn two_radial_gradients_tween_their_colours_and_their_centre() {
        let rest = background(vec![radial_at(
            30,
            12,
            &[(0, rgb(200, 0, 0)), (100, rgb(0, 0, 0))],
        )]);
        let lit = background(vec![radial_at(
            40,
            20,
            &[(0, rgb(0, 200, 0)), (100, rgb(0, 0, 100))],
        )]);
        let mid = rest.interpolate(&lit, 0.5, &linear());
        let [layer] = layers_of(&mid).try_into().expect("one layer");
        let B::RadialGradient(g) = &layer else {
            panic!("a radial gradient stays radial: {layer:?}");
        };
        assert_eq!(
            (g.position.horizontal, g.position.vertical),
            (
                BackgroundPositionHorizontal::Exact(PixelValue::const_percent(35)),
                BackgroundPositionVertical::Exact(PixelValue::const_percent(16)),
            ),
            "the light moves half way"
        );
        let s = stops(&layer);
        assert_eq!((s[0].1, s[1].1), (rgb(100, 100, 0), rgb(0, 0, 50)), "{s:?}");
    }

    #[test]
    fn a_colour_fades_into_a_gradient_and_back() {
        // flat's neutral button on a dark desktop rests on the desktop's
        // button face (one color) and hovers to Office's gradient.
        let r = linear();
        let solid = background(vec![B::Color(rgb(100, 0, 0))]);
        let gradient = background(vec![face(rgb(200, 0, 0), rgb(0, 0, 100), 100)]);
        let half = background(vec![face(rgb(150, 0, 0), rgb(50, 0, 50), 100)]);
        assert_eq!(
            solid.interpolate(&gradient, 0.5, &r),
            half,
            "the colour is the gradient's shape in one colour, and that shape tweens"
        );
        assert_eq!(
            gradient.interpolate(&solid, 0.5, &r),
            half,
            "and back the same way"
        );
    }

    #[test]
    fn faces_of_another_layer_count_cross_fade() {
        let r = linear();
        let one = face(rgb(0, 0, 0), rgb(100, 100, 100), 100);
        let two = vec![
            face(rgb(200, 200, 200), rgb(0, 0, 0), 100),
            B::Color(rgb(0, 0, 200)),
        ];
        let mid = background(vec![one.clone()]).interpolate(&background(two), 0.5, &r);
        let layers = layers_of(&mid);
        assert_eq!(
            layers.len(),
            3,
            "the new face lies over the old one: {layers:?}"
        );
        assert_eq!(
            layers[0], one,
            "the new face is opaque, so the old one stays whole under it"
        );
        let s = stops(&layers[1]);
        assert_eq!(
            (s[0].1, s[1].1),
            (ColorU::new(200, 200, 200, 128), ColorU::new(0, 0, 0, 128))
        );
        assert_eq!(
            layers[2],
            B::Color(ColorU::new(0, 0, 200, 128)),
            "every new layer at half strength"
        );
    }

    #[test]
    fn a_cross_fade_into_a_translucent_face_fades_the_old_face_out() {
        // Incompatible gradient shapes cross-fade rather than snapping at the end.
        let r = linear();
        let paper = face(rgb(250, 250, 250), rgb(230, 230, 230), 100);
        let glow = radial_at(
            50,
            50,
            &[
                (0, ColorU::new(255, 255, 0, 200)),
                (100, ColorU::new(255, 255, 0, 0)),
            ],
        );
        let mid = background(vec![paper]).interpolate(&background(vec![glow]), 0.5, &r);
        let layers = layers_of(&mid);
        assert_eq!(layers.len(), 2, "{layers:?}");
        let old = stops(&layers[0]);
        assert_eq!(
            (old[0].1.a, old[1].1.a),
            (128, 128),
            "the old face at half strength: {old:?}"
        );
        let new = stops(&layers[1]);
        assert_eq!(
            (new[0].1.a, new[1].1.a),
            (100, 0),
            "the new face at half strength: {new:?}"
        );
    }

    #[test]
    fn a_layer_the_hover_adds_fades_in_and_out() {
        let r = linear();
        let paper = face(rgb(250, 250, 250), rgb(230, 230, 230), 100);
        let rest = background(vec![paper.clone()]);
        let lit = background(vec![
            paper.clone(),
            B::Color(ColorU::new(255, 255, 255, 100)),
        ]);
        let half = background(vec![paper, B::Color(ColorU::new(255, 255, 255, 50))]);
        assert_eq!(rest.interpolate(&lit, 0.5, &r), half);
        assert_eq!(lit.interpolate(&rest, 0.5, &r), half);
    }

    #[test]
    fn a_background_fades_in_from_none() {
        let r = linear();
        let none = CssProperty::auto(CssPropertyType::BackgroundContent);
        let wash = background(vec![B::Color(ColorU::new(180, 135, 44, 20))]);
        assert_eq!(
            none.interpolate(&wash, 0.5, &r),
            background(vec![B::Color(ColorU::new(180, 135, 44, 10))])
        );
        assert_eq!(
            wash.interpolate(&none, 0.5, &r),
            background(vec![B::Color(ColorU::new(180, 135, 44, 10))])
        );
    }

    #[test]
    fn faces_of_images_keep_the_half_way_switch() {
        // Images have no color stops to fade and switch discretely at the midpoint.
        let r = linear();
        let a = background(vec![B::Image(AzString::from_const_str("a.png"))]);
        let b = background(vec![B::Image(AzString::from_const_str("b.png"))]);
        assert_eq!(a.interpolate(&b, 0.25, &r), a);
        assert_eq!(a.interpolate(&b, 0.75, &r), b);
    }
}

/// Verifies box-shadow list interpolation per CSS Backgrounds 3 section 7.1 (paired shadows tween
/// lengths and color; added/removed shadows fade via zero-size transparent twins; inset/outset pairs switch).
#[cfg(test)]
mod shadow_tween_tests {
    use super::*;
    use crate::props::{
        basic::{
            animation::AnimationInterpolationFunction,
            color::ColorU,
            pixel::{PixelValue, PixelValueNoPercent},
        },
        style::box_shadow::{BoxShadowClipMode, StyleBoxShadow},
    };

    fn linear() -> InterpolateResolver {
        InterpolateResolver {
            interpolate_func: AnimationInterpolationFunction::Linear,
            parent_rect_width: 100.0,
            parent_rect_height: 100.0,
            current_rect_width: 100.0,
            current_rect_height: 100.0,
        }
    }

    fn px(v: f32) -> PixelValueNoPercent {
        PixelValueNoPercent {
            inner: PixelValue::px(v),
        }
    }

    /// `[inset] 0 <y>px <blur>px <spread>px <color>`.
    fn shadow(y: f32, blur: f32, spread: f32, color: ColorU, inset: bool) -> StyleBoxShadow {
        StyleBoxShadow {
            offset_x: px(0.0),
            offset_y: px(y),
            blur_radius: px(blur),
            spread_radius: px(spread),
            clip_mode: if inset {
                BoxShadowClipMode::Inset
            } else {
                BoxShadowClipMode::Outset
            },
            color,
        }
    }

    /// The shadow a shadow property holds, `None` for none.
    fn shown(p: &CssProperty) -> Option<StyleBoxShadow> {
        match p {
            CssProperty::BoxShadowLeft(v)
            | CssProperty::BoxShadowRight(v)
            | CssProperty::BoxShadowTop(v)
            | CssProperty::BoxShadowBottom(v)
            | CssProperty::TextShadow(v) => v.get_property().map(|s| **s),
            other => panic!("not a shadow: {other:?}"),
        }
    }

    /// `(y, blur, spread)` of `s` in px, and whether its lengths are `want`.
    fn lengths_are(s: &StyleBoxShadow, want: (f32, f32, f32)) -> bool {
        let near = |a: PixelValueNoPercent, b: f32| (a.inner.number.get() - b).abs() < 0.01;
        near(s.offset_x, 0.0)
            && near(s.offset_y, want.0)
            && near(s.blur_radius, want.1)
            && near(s.spread_radius, want.2)
    }

    /// flora's gold rim: `0 0 0 1px rgba(214, 197, 140, .55)`, here 2px.
    const GOLD: ColorU = ColorU::new(214, 197, 140, 140);

    #[test]
    fn a_glow_fades_in_from_no_shadow_and_out_again() {
        let r = linear();
        let rim = CssProperty::box_shadow_left(shadow(0.0, 0.0, 2.0, GOLD, false));
        for none in [
            CssProperty::auto(CssPropertyType::BoxShadowLeft),
            CssProperty::none(CssPropertyType::BoxShadowLeft),
        ] {
            for mid in [
                none.interpolate(&rim, 0.5, &r),
                rim.interpolate(&none, 0.5, &r),
            ] {
                let s = shown(&mid).expect("half way, the glow is half there");
                assert!(lengths_are(&s, (0.0, 0.0, 1.0)), "half its spread: {s:?}");
                assert_eq!(
                    s.color,
                    ColorU::new(214, 197, 140, 70),
                    "half its strength, in its own colour"
                );
                assert_eq!(s.clip_mode, BoxShadowClipMode::Outset);
            }
        }
    }

    #[test]
    fn two_shadows_tween_every_length_and_their_colour() {
        // flora's stone under the pointer: the cast shadow becomes the bloom.
        let cast = CssProperty::box_shadow_bottom(shadow(
            1.0,
            2.0,
            0.0,
            ColorU::new(48, 45, 38, 36),
            false,
        ));
        let bloom = CssProperty::box_shadow_bottom(shadow(
            0.0,
            14.0,
            0.0,
            ColorU::new(214, 197, 140, 82),
            false,
        ));
        let s = shown(&cast.interpolate(&bloom, 0.5, &linear())).expect("a shadow");
        assert!(lengths_are(&s, (0.5, 8.0, 0.0)), "{s:?}");
        // The colours mix premultiplied, as CSS mixes them: each weighed by
        // its alpha, so the stronger gold leads (a plain mix of the channels
        // would be 131, 121, 89).
        assert_eq!(s.color, ColorU::new(163, 151, 109, 59));
    }

    #[test]
    fn a_colour_that_comes_from_transparent_keeps_its_hue() {
        // A hover wash over a transparent rest (a toolbar key, a list row, a
        // tab): half way it is the wash at half strength, not a darker grey
        // dragged toward transparent's black.
        use crate::props::style::background::StyleBackgroundContent as B;
        let r = linear();
        let fill = |c: ColorU| CssProperty::background_content(vec![B::Color(c)].into());
        let wash = ColorU::new(204, 232, 255, 255);
        assert_eq!(
            fill(ColorU::TRANSPARENT).interpolate(&fill(wash), 0.5, &r),
            fill(ColorU::new(204, 232, 255, 128)),
            "half way, the wash at half strength"
        );
        let edge = |c: ColorU| {
            CssProperty::BorderTopColor(CssPropertyValue::Exact(StyleBorderTopColor { inner: c }))
        };
        assert_eq!(
            edge(ColorU::TRANSPARENT).interpolate(&edge(wash), 0.5, &r),
            edge(ColorU::new(204, 232, 255, 128)),
            "an edge that is there, transparent, at rest comes in in its own colour"
        );
    }

    #[test]
    fn an_inset_and_an_outset_shadow_fade_through_no_shadow() {
        let r = linear();
        let well =
            CssProperty::box_shadow_top(shadow(2.0, 6.0, 0.0, ColorU::new(0, 0, 0, 120), true));
        let lift =
            CssProperty::box_shadow_top(shadow(4.0, 8.0, 0.0, ColorU::new(0, 0, 0, 60), false));
        let early = shown(&well.interpolate(&lift, 0.25, &r)).expect("the well, going");
        assert_eq!(early.clip_mode, BoxShadowClipMode::Inset);
        assert!(lengths_are(&early, (1.0, 3.0, 0.0)), "{early:?}");
        assert_eq!(
            early.color.a, 60,
            "half way to nothing at a quarter of the way"
        );
        let late = shown(&well.interpolate(&lift, 0.75, &r)).expect("the lift, coming");
        assert_eq!(late.clip_mode, BoxShadowClipMode::Outset);
        assert!(lengths_are(&late, (2.0, 4.0, 0.0)), "{late:?}");
        assert_eq!(late.color.a, 30);
    }

    #[test]
    fn a_text_shadow_tweens_like_a_box_shadow() {
        let r = linear();
        let none = CssProperty::auto(CssPropertyType::TextShadow);
        let cut = CssProperty::TextShadow(CssPropertyValue::Exact(BoxOrStatic::heap(shadow(
            1.0,
            1.0,
            0.0,
            ColorU::new(0, 0, 0, 78),
            false,
        ))));
        let s = shown(&none.interpolate(&cut, 0.5, &r)).expect("half there");
        assert!(lengths_are(&s, (0.5, 0.5, 0.0)), "{s:?}");
        assert_eq!(s.color, ColorU::new(0, 0, 0, 39));
    }
}

/// Tests `font-variant-numeric` (CSS Fonts 4 section 6.7) parsing and OpenType feature mapping.
#[cfg(test)]
mod font_variant_numeric_tests {
    use super::*;

    fn property_type() -> CssPropertyType {
        CssPropertyType::from_str("font-variant-numeric", &CssKeyMap::get())
            .expect("font-variant-numeric is a CSS property")
    }

    #[test]
    fn font_variant_numeric_is_an_inherited_property() {
        let ty = property_type();
        assert_eq!(ty.to_str(), "font-variant-numeric");
        assert!(ty.is_inheritable(), "font-variant-numeric is inherited");
    }

    #[test]
    fn font_variant_numeric_parses_each_group_once_and_prints_back() {
        let ty = property_type();
        for (input, printed) in [
            ("tabular-nums", "tabular-nums"),
            ("normal", "normal"),
            ("lining-nums", "lining-nums"),
            ("oldstyle-nums", "oldstyle-nums"),
            ("proportional-nums", "proportional-nums"),
            ("diagonal-fractions", "diagonal-fractions"),
            ("stacked-fractions", "stacked-fractions"),
            ("ordinal", "ordinal"),
            ("slashed-zero", "slashed-zero"),
            // `||`: any order, printed in the grammar's.
            ("slashed-zero tabular-nums", "tabular-nums slashed-zero"),
            (
                "ordinal slashed-zero diagonal-fractions tabular-nums oldstyle-nums",
                "oldstyle-nums tabular-nums diagonal-fractions ordinal slashed-zero",
            ),
            ("  Tabular-Nums  ", "tabular-nums"),
        ] {
            let prop = parse_css_property(ty, input)
                .unwrap_or_else(|e| panic!("`{input}` must parse: {e:?}"));
            assert_eq!(prop.get_type(), ty, "`{input}`");
            assert_eq!(prop.value(), printed, "`{input}`");
        }
    }

    #[test]
    fn font_variant_numeric_rejects_two_values_of_one_group() {
        let ty = property_type();
        for bad in [
            "lining-nums oldstyle-nums",
            "proportional-nums tabular-nums",
            "diagonal-fractions stacked-fractions",
            "tabular-nums tabular-nums",
            "ordinal ordinal",
            "normal tabular-nums",
            "tabular",
            "",
        ] {
            assert!(
                parse_css_property(ty, bad).is_err(),
                "`{bad}` is not a font-variant-numeric value"
            );
        }
    }
}

/// Tests `font-variant` shorthand (CSS Fonts 4 section 6.11) parsing, longhand resets, and
/// ignored spec sub-keywords.
#[cfg(test)]
mod font_variant_shorthand_tests {
    use super::*;

    fn expand(value: &str) -> Result<Vec<String>, ()> {
        let key = CombinedCssPropertyType::from_str("font-variant", &CssKeyMap::get())
            .expect("font-variant is a shorthand");
        parse_combined_css_property(key, value)
            .map(|props| {
                props
                    .iter()
                    .map(|p| format!("{}: {}", p.get_type().to_str(), p.value()))
                    .collect()
            })
            .map_err(|_| ())
    }

    #[test]
    fn font_variant_sets_the_caps_and_the_numeric_forms() {
        assert_eq!(
            expand("small-caps tabular-nums"),
            Ok(vec![
                "font-variant-numeric: tabular-nums".to_string(),
                "font-variant-caps: small-caps".to_string(),
                "font-variant-ligatures: normal".to_string(),
                "font-variant-east-asian: normal".to_string(),
                "font-variant-position: normal".to_string(),
            ])
        );
        assert_eq!(
            expand("Small-Caps"),
            Ok(vec![
                "font-variant-numeric: normal".to_string(),
                "font-variant-caps: small-caps".to_string(),
                "font-variant-ligatures: normal".to_string(),
                "font-variant-east-asian: normal".to_string(),
                "font-variant-position: normal".to_string(),
            ]),
            "a longhand left out is reset, keywords ignore case"
        );
        assert_eq!(
            expand("oldstyle-nums slashed-zero"),
            Ok(vec![
                "font-variant-numeric: oldstyle-nums slashed-zero".to_string(),
                "font-variant-caps: normal".to_string(),
                "font-variant-ligatures: normal".to_string(),
                "font-variant-east-asian: normal".to_string(),
                "font-variant-position: normal".to_string(),
            ])
        );
        assert_eq!(
            expand("normal"),
            Ok(vec![
                "font-variant-numeric: normal".to_string(),
                "font-variant-caps: normal".to_string(),
                "font-variant-ligatures: normal".to_string(),
                "font-variant-east-asian: normal".to_string(),
                "font-variant-position: normal".to_string(),
            ])
        );
        // `none` is the ligatures' `none`: the other longhands are `normal`.
        assert_eq!(
            expand("none"),
            Ok(vec![
                "font-variant-numeric: normal".to_string(),
                "font-variant-caps: normal".to_string(),
                "font-variant-ligatures: none".to_string(),
                "font-variant-east-asian: normal".to_string(),
                "font-variant-position: normal".to_string(),
            ])
        );
    }

    #[test]
    fn font_variant_sets_ligatures_east_asian_and_position_and_takes_the_keywords_azul_has_not() {
        assert_eq!(
            expand("no-common-ligatures all-small-caps jis78 super styleset(ss01, ss02)"),
            Ok(vec![
                "font-variant-numeric: normal".to_string(),
                "font-variant-caps: all-small-caps".to_string(),
                "font-variant-ligatures: no-common-ligatures".to_string(),
                "font-variant-east-asian: jis78".to_string(),
                "font-variant-position: super".to_string(),
            ]),
            "`super` is `font-variant-position`, `styleset()` belongs to a longhand azul has not: taken, sets nothing"
        );
    }

    #[test]
    fn font_variant_rejects_what_is_not_its_value() {
        for bad in [
            "small-caps all-small-caps",
            "lining-nums oldstyle-nums",
            "normal small-caps",
            "none tabular-nums",
            "small-caps small-caps",
            "common-ligatures no-common-ligatures",
            "jis78 jis83",
            "bold",
            "",
        ] {
            assert!(expand(bad).is_err(), "`{bad}` is no font-variant value");
        }
    }
}

/// Tests `font-feature-settings` (CSS Fonts 4 section 6.12): 4-byte ASCII tags, `on`/`off`/integer
/// values, and last-wins duplicate tags.
#[cfg(test)]
mod font_feature_settings_tests {
    use super::*;

    fn property_type() -> CssPropertyType {
        CssPropertyType::from_str("font-feature-settings", &CssKeyMap::get())
            .expect("font-feature-settings is a CSS property")
    }

    #[test]
    fn font_feature_settings_is_an_inherited_property() {
        let ty = property_type();
        assert_eq!(ty.to_str(), "font-feature-settings");
        assert!(ty.is_inheritable(), "font-feature-settings is inherited");
    }

    #[test]
    fn font_feature_settings_parses_tags_with_their_values_and_prints_them_back() {
        let ty = property_type();
        for (input, printed) in [
            ("normal", "normal"),
            ("  NORMAL  ", "normal"),
            ("\"tnum\"", "\"tnum\""),
            ("'tnum'", "\"tnum\""),
            ("\"tnum\" 1", "\"tnum\""),
            ("\"tnum\" on", "\"tnum\""),
            ("\"liga\" 0", "\"liga\" 0"),
            ("\"liga\" OFF", "\"liga\" 0"),
            ("\"salt\" 2", "\"salt\" 2"),
            ("\"ss01\", \"dlig\"", "\"ss01\", \"dlig\""),
            ("\"tnum\",\"liga\" 0", "\"tnum\", \"liga\" 0"),
            // A tag given twice takes its last value, where it last stands.
            ("\"liga\" 0, \"tnum\", \"liga\"", "\"tnum\", \"liga\""),
        ] {
            let prop = parse_css_property(ty, input)
                .unwrap_or_else(|e| panic!("`{input}` must parse: {e:?}"));
            assert_eq!(prop.get_type(), ty, "`{input}`");
            assert_eq!(prop.value(), printed, "`{input}`");
        }
    }

    #[test]
    fn font_feature_settings_rejects_what_is_not_a_list_of_four_letter_tags() {
        let ty = property_type();
        for bad in [
            "tnum",
            "\"tnu\"",
            "\"tnums\"",
            "\"t\u{e9}st\"",
            "\"tnum\" -1",
            "\"tnum\" 1.5",
            "\"tnum\" yes",
            "\"tnum\" 1 2",
            "normal, \"tnum\"",
            "\"tnum\",",
            ", \"tnum\"",
            "",
        ] {
            assert!(
                parse_css_property(ty, bad).is_err(),
                "`{bad}` is not a font-feature-settings value"
            );
        }
    }
}

/// Tests `font-variant-caps` (CSS Fonts 4 section 6.6) keywords (`small-caps`, `all-small-caps`, etc.).
#[cfg(test)]
mod font_variant_caps_tests {
    use super::*;

    fn property_type() -> CssPropertyType {
        CssPropertyType::from_str("font-variant-caps", &CssKeyMap::get())
            .expect("font-variant-caps is a CSS property")
    }

    #[test]
    fn font_variant_caps_is_an_inherited_property() {
        let ty = property_type();
        assert_eq!(ty.to_str(), "font-variant-caps");
        assert!(ty.is_inheritable(), "font-variant-caps is inherited");
    }

    #[test]
    fn font_variant_caps_parses_every_keyword_and_prints_it_back() {
        let ty = property_type();
        for keyword in [
            "normal",
            "small-caps",
            "all-small-caps",
            "petite-caps",
            "all-petite-caps",
            "unicase",
            "titling-caps",
        ] {
            let prop = parse_css_property(ty, keyword)
                .unwrap_or_else(|e| panic!("`{keyword}` must parse: {e:?}"));
            assert_eq!(prop.get_type(), ty, "`{keyword}`");
            assert_eq!(prop.value(), keyword);
        }
        let prop = parse_css_property(ty, "  All-Small-Caps ").expect("case-insensitive");
        assert_eq!(prop.value(), "all-small-caps");
    }

    #[test]
    fn font_variant_caps_rejects_anything_else() {
        let ty = property_type();
        for bad in ["small", "small-caps all-small-caps", "smcp", ""] {
            assert!(
                parse_css_property(ty, bad).is_err(),
                "`{bad}` is not a font-variant-caps value"
            );
        }
    }
}

#[cfg(test)]
#[path = "property_font_test.rs"]
mod property_font_test;

#[cfg(test)]
#[path = "property_scrollbar_test.rs"]
mod property_scrollbar_test;
