//! Internal macros (`impl_pixel_value!`, `impl_percentage_value!`,
//! `css_property_from_type!`) for CSS property definitions.

/// Creates `pt`, `px` and `em` constructors for any struct that has a
/// `PixelValue` as its `self.inner` field.
macro_rules! impl_pixel_value {
    ($struct:ident) => {
        impl $struct {
            #[inline]
            #[must_use]
            pub const fn zero() -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::zero(),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_px(value: isize) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_px(value),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_em(value: isize) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_em(value),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_pt(value: isize) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_pt(value),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_percent(value: isize) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_percent(value),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_in(value: isize) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_in(value),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_cm(value: isize) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_cm(value),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_mm(value: isize) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_mm(value),
                }
            }

            #[inline]
            #[must_use]
            pub const fn const_from_metric(
                metric: crate::props::basic::length::SizeMetric,
                value: isize,
            ) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::const_from_metric(metric, value),
                }
            }

            #[inline]
            #[must_use]
            pub fn px(value: f32) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::px(value),
                }
            }

            #[inline]
            #[must_use]
            pub fn em(value: f32) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::em(value),
                }
            }

            #[inline]
            #[must_use]
            pub fn pt(value: f32) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::pt(value),
                }
            }

            #[inline]
            #[must_use]
            pub fn percent(value: f32) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::percent(value),
                }
            }

            #[inline]
            #[must_use]
            pub fn from_metric(
                metric: crate::props::basic::length::SizeMetric,
                value: f32,
            ) -> Self {
                Self {
                    inner: crate::props::basic::pixel::PixelValue::from_metric(metric, value),
                }
            }

            #[inline]
            #[must_use]
            pub fn interpolate(&self, other: &Self, t: f32) -> Self {
                $struct {
                    inner: self.inner.interpolate(&other.inner, t),
                }
            }
        }
    };
}

macro_rules! impl_percentage_value {
    ($struct:ident) => {
        impl ::core::fmt::Display for $struct {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                write!(f, "{}%", self.inner.normalized() * 100.0)
            }
        }

        impl ::core::fmt::Debug for $struct {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                write!(f, "{}%", self.inner.normalized() * 100.0)
            }
        }

        impl $struct {
            /// Same as `PercentageValue::new()`, but only accepts whole numbers
            /// in order to be usable in `const` context.
            #[inline]
            #[must_use]
            pub const fn const_new(value: isize) -> Self {
                Self {
                    inner: PercentageValue::const_new(value),
                }
            }

            #[inline]
            #[must_use]
            pub fn new(value: f32) -> Self {
                Self {
                    inner: PercentageValue::new(value),
                }
            }

            #[inline]
            #[must_use]
            pub fn interpolate(&self, other: &Self, t: f32) -> Self {
                $struct {
                    inner: self.inner.interpolate(&other.inner, t),
                }
            }
        }
    };
}

/// Converts a `PixelValue` into a typed dimension wrapper, used by the layout solver.
pub trait PixelValueTaker {
    fn from_pixel_value(inner: crate::props::basic::pixel::PixelValue) -> Self;
}

macro_rules! css_property_from_type {
    ($prop_type:expr, $content_type:ident) => {{
        match $prop_type {
            CssPropertyType::CaretColor => CssProperty::CaretColor(CssPropertyValue::$content_type),
            CssPropertyType::CaretWidth => CssProperty::CaretWidth(CssPropertyValue::$content_type),
            CssPropertyType::CaretAnimationDuration => {
                CssProperty::CaretAnimationDuration(CssPropertyValue::$content_type)
            }
            CssPropertyType::Animation => CssProperty::Animation(CssPropertyValue::$content_type),
            CssPropertyType::AnimationIn => {
                CssProperty::AnimationIn(CssPropertyValue::$content_type)
            }
            CssPropertyType::AnimationOut => {
                CssProperty::AnimationOut(CssPropertyValue::$content_type)
            }
            CssPropertyType::SelectionBackgroundColor => {
                CssProperty::SelectionBackgroundColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::SelectionColor => {
                CssProperty::SelectionColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::SelectionRadius => {
                CssProperty::SelectionRadius(CssPropertyValue::$content_type)
            }

            CssPropertyType::TextColor => CssProperty::TextColor(CssPropertyValue::$content_type),
            CssPropertyType::FontSize => CssProperty::FontSize(CssPropertyValue::$content_type),
            CssPropertyType::FontFamily => CssProperty::FontFamily(CssPropertyValue::$content_type),
            CssPropertyType::TextAlign => CssProperty::TextAlign(CssPropertyValue::$content_type),
            CssPropertyType::VerticalAlign => {
                CssProperty::VerticalAlign(CssPropertyValue::$content_type)
            }
            CssPropertyType::LetterSpacing => {
                CssProperty::LetterSpacing(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextIndent => CssProperty::TextIndent(CssPropertyValue::$content_type),
            CssPropertyType::InitialLetter => {
                CssProperty::InitialLetter(CssPropertyValue::$content_type)
            }
            CssPropertyType::LineClamp => CssProperty::LineClamp(CssPropertyValue::$content_type),
            CssPropertyType::HangingPunctuation => {
                CssProperty::HangingPunctuation(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextCombineUpright => {
                CssProperty::TextCombineUpright(CssPropertyValue::$content_type)
            }
            CssPropertyType::ExclusionMargin => {
                CssProperty::ExclusionMargin(CssPropertyValue::$content_type)
            }
            CssPropertyType::HyphenationLanguage => {
                CssProperty::HyphenationLanguage(CssPropertyValue::$content_type)
            }
            CssPropertyType::LineHeight => CssProperty::LineHeight(CssPropertyValue::$content_type),
            CssPropertyType::WordSpacing => {
                CssProperty::WordSpacing(CssPropertyValue::$content_type)
            }
            CssPropertyType::TabSize => CssProperty::TabSize(CssPropertyValue::$content_type),
            CssPropertyType::Cursor => CssProperty::Cursor(CssPropertyValue::$content_type),
            CssPropertyType::Display => CssProperty::Display(CssPropertyValue::$content_type),
            CssPropertyType::Float => CssProperty::Float(CssPropertyValue::$content_type),
            CssPropertyType::BoxSizing => CssProperty::BoxSizing(CssPropertyValue::$content_type),
            CssPropertyType::Width => CssProperty::Width(CssPropertyValue::$content_type),
            CssPropertyType::Height => CssProperty::Height(CssPropertyValue::$content_type),
            CssPropertyType::MinWidth => CssProperty::MinWidth(CssPropertyValue::$content_type),
            CssPropertyType::MinHeight => CssProperty::MinHeight(CssPropertyValue::$content_type),
            CssPropertyType::MaxWidth => CssProperty::MaxWidth(CssPropertyValue::$content_type),
            CssPropertyType::MaxHeight => CssProperty::MaxHeight(CssPropertyValue::$content_type),
            CssPropertyType::Position => CssProperty::Position(CssPropertyValue::$content_type),
            CssPropertyType::Top => CssProperty::Top(CssPropertyValue::$content_type),
            CssPropertyType::Right => CssProperty::Right(CssPropertyValue::$content_type),
            CssPropertyType::Left => CssProperty::Left(CssPropertyValue::$content_type),
            CssPropertyType::Bottom => CssProperty::Bottom(CssPropertyValue::$content_type),
            CssPropertyType::ZIndex => CssProperty::ZIndex(CssPropertyValue::$content_type),
            CssPropertyType::FlexWrap => CssProperty::FlexWrap(CssPropertyValue::$content_type),
            CssPropertyType::FlexDirection => {
                CssProperty::FlexDirection(CssPropertyValue::$content_type)
            }
            CssPropertyType::FlexGrow => CssProperty::FlexGrow(CssPropertyValue::$content_type),
            CssPropertyType::FlexShrink => CssProperty::FlexShrink(CssPropertyValue::$content_type),
            CssPropertyType::FlexBasis => CssProperty::FlexBasis(CssPropertyValue::$content_type),
            CssPropertyType::JustifyContent => {
                CssProperty::JustifyContent(CssPropertyValue::$content_type)
            }
            CssPropertyType::AlignItems => CssProperty::AlignItems(CssPropertyValue::$content_type),
            CssPropertyType::AlignContent => {
                CssProperty::AlignContent(CssPropertyValue::$content_type)
            }
            CssPropertyType::ColumnGap => CssProperty::ColumnGap(CssPropertyValue::$content_type),
            CssPropertyType::RowGap => CssProperty::RowGap(CssPropertyValue::$content_type),
            CssPropertyType::GridTemplateColumns => {
                CssProperty::GridTemplateColumns(CssPropertyValue::$content_type)
            }
            CssPropertyType::GridTemplateRows => {
                CssProperty::GridTemplateRows(CssPropertyValue::$content_type)
            }
            CssPropertyType::GridAutoColumns => {
                CssProperty::GridAutoColumns(CssPropertyValue::$content_type)
            }
            CssPropertyType::GridAutoFlow => {
                CssProperty::GridAutoFlow(CssPropertyValue::$content_type)
            }
            CssPropertyType::JustifySelf => {
                CssProperty::JustifySelf(CssPropertyValue::$content_type)
            }
            CssPropertyType::JustifyItems => {
                CssProperty::JustifyItems(CssPropertyValue::$content_type)
            }
            CssPropertyType::Gap => CssProperty::Gap(CssPropertyValue::$content_type),
            CssPropertyType::GridGap => CssProperty::GridGap(CssPropertyValue::$content_type),
            CssPropertyType::AlignSelf => CssProperty::AlignSelf(CssPropertyValue::$content_type),
            CssPropertyType::Font => CssProperty::Font(CssPropertyValue::$content_type),
            CssPropertyType::GridAutoRows => {
                CssProperty::GridAutoRows(CssPropertyValue::$content_type)
            }
            CssPropertyType::GridColumn => CssProperty::GridColumn(CssPropertyValue::$content_type),
            CssPropertyType::GridRow => CssProperty::GridRow(CssPropertyValue::$content_type),
            CssPropertyType::GridTemplateAreas => {
                CssProperty::GridTemplateAreas(CssPropertyValue::$content_type)
            }
            CssPropertyType::WritingMode => {
                CssProperty::WritingMode(CssPropertyValue::$content_type)
            }
            CssPropertyType::Clear => CssProperty::Clear(CssPropertyValue::$content_type),
            CssPropertyType::OverflowX => CssProperty::OverflowX(CssPropertyValue::$content_type),
            CssPropertyType::OverflowY => CssProperty::OverflowY(CssPropertyValue::$content_type),
            CssPropertyType::OverflowBlock => {
                CssProperty::OverflowBlock(CssPropertyValue::$content_type)
            }
            CssPropertyType::OverflowInline => {
                CssProperty::OverflowInline(CssPropertyValue::$content_type)
            }
            CssPropertyType::PaddingTop => CssProperty::PaddingTop(CssPropertyValue::$content_type),
            CssPropertyType::PaddingLeft => {
                CssProperty::PaddingLeft(CssPropertyValue::$content_type)
            }
            CssPropertyType::PaddingRight => {
                CssProperty::PaddingRight(CssPropertyValue::$content_type)
            }
            CssPropertyType::PaddingBottom => {
                CssProperty::PaddingBottom(CssPropertyValue::$content_type)
            }
            CssPropertyType::PaddingInlineStart => {
                CssProperty::PaddingInlineStart(CssPropertyValue::$content_type)
            }
            CssPropertyType::PaddingInlineEnd => {
                CssProperty::PaddingInlineEnd(CssPropertyValue::$content_type)
            }
            CssPropertyType::MarginTop => CssProperty::MarginTop(CssPropertyValue::$content_type),
            CssPropertyType::MarginLeft => CssProperty::MarginLeft(CssPropertyValue::$content_type),
            CssPropertyType::MarginRight => {
                CssProperty::MarginRight(CssPropertyValue::$content_type)
            }
            CssPropertyType::MarginBottom => {
                CssProperty::MarginBottom(CssPropertyValue::$content_type)
            }
            CssPropertyType::BackgroundContent => {
                CssProperty::BackgroundContent(CssPropertyValue::$content_type)
            }
            CssPropertyType::BackgroundPosition => {
                CssProperty::BackgroundPosition(CssPropertyValue::$content_type)
            }
            CssPropertyType::BackgroundSize => {
                CssProperty::BackgroundSize(CssPropertyValue::$content_type)
            }
            CssPropertyType::BackgroundRepeat => {
                CssProperty::BackgroundRepeat(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderTopLeftRadius => {
                CssProperty::BorderTopLeftRadius(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderTopRightRadius => {
                CssProperty::BorderTopRightRadius(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderBottomLeftRadius => {
                CssProperty::BorderBottomLeftRadius(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderBottomRightRadius => {
                CssProperty::BorderBottomRightRadius(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderTopColor => {
                CssProperty::BorderTopColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderRightColor => {
                CssProperty::BorderRightColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderLeftColor => {
                CssProperty::BorderLeftColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderBottomColor => {
                CssProperty::BorderBottomColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderTopStyle => {
                CssProperty::BorderTopStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderRightStyle => {
                CssProperty::BorderRightStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderLeftStyle => {
                CssProperty::BorderLeftStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderBottomStyle => {
                CssProperty::BorderBottomStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderTopWidth => {
                CssProperty::BorderTopWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderRightWidth => {
                CssProperty::BorderRightWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderLeftWidth => {
                CssProperty::BorderLeftWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderBottomWidth => {
                CssProperty::BorderBottomWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::BoxShadowLeft => {
                CssProperty::BoxShadowLeft(CssPropertyValue::$content_type)
            }
            CssPropertyType::BoxShadowRight => {
                CssProperty::BoxShadowRight(CssPropertyValue::$content_type)
            }
            CssPropertyType::BoxShadowTop => {
                CssProperty::BoxShadowTop(CssPropertyValue::$content_type)
            }
            CssPropertyType::BoxShadowBottom => {
                CssProperty::BoxShadowBottom(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarTrack => {
                CssProperty::ScrollbarTrack(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarThumb => {
                CssProperty::ScrollbarThumb(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarButton => {
                CssProperty::ScrollbarButton(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarCorner => {
                CssProperty::ScrollbarCorner(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarResizer => {
                CssProperty::ScrollbarResizer(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarWidth => {
                CssProperty::ScrollbarWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::OverscrollBehaviorX => {
                CssProperty::OverscrollBehaviorX(CssPropertyValue::$content_type)
            }
            CssPropertyType::OverscrollBehaviorY => {
                CssProperty::OverscrollBehaviorY(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarColor => {
                CssProperty::ScrollbarColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarVisibility => {
                CssProperty::ScrollbarVisibility(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarFadeDelay => {
                CssProperty::ScrollbarFadeDelay(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarFadeDuration => {
                CssProperty::ScrollbarFadeDuration(CssPropertyValue::$content_type)
            }
            CssPropertyType::Opacity => CssProperty::Opacity(CssPropertyValue::$content_type),
            CssPropertyType::Visibility => CssProperty::Visibility(CssPropertyValue::$content_type),
            CssPropertyType::Transform => CssProperty::Transform(CssPropertyValue::$content_type),
            CssPropertyType::PerspectiveOrigin => {
                CssProperty::PerspectiveOrigin(CssPropertyValue::$content_type)
            }
            CssPropertyType::TransformOrigin => {
                CssProperty::TransformOrigin(CssPropertyValue::$content_type)
            }
            CssPropertyType::AppRegion => CssProperty::AppRegion(CssPropertyValue::$content_type),
            CssPropertyType::SpatialNavigationAction => {
                CssProperty::SpatialNavigationAction(CssPropertyValue::$content_type)
            }
            CssPropertyType::SpatialNavigationContain => {
                CssProperty::SpatialNavigationContain(CssPropertyValue::$content_type)
            }
            CssPropertyType::SpatialNavigationFunction => {
                CssProperty::SpatialNavigationFunction(CssPropertyValue::$content_type)
            }
            CssPropertyType::BackfaceVisibility => {
                CssProperty::BackfaceVisibility(CssPropertyValue::$content_type)
            }
            CssPropertyType::MixBlendMode => {
                CssProperty::MixBlendMode(CssPropertyValue::$content_type)
            }
            CssPropertyType::Filter => CssProperty::Filter(CssPropertyValue::$content_type),
            CssPropertyType::BackdropFilter => {
                CssProperty::BackdropFilter(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextShadow => CssProperty::TextShadow(CssPropertyValue::$content_type),
            CssPropertyType::Direction => CssProperty::Direction(CssPropertyValue::$content_type),
            CssPropertyType::Hyphens => CssProperty::Hyphens(CssPropertyValue::$content_type),
            CssPropertyType::WordBreak => CssProperty::WordBreak(CssPropertyValue::$content_type),
            CssPropertyType::OverflowWrap => {
                CssProperty::OverflowWrap(CssPropertyValue::$content_type)
            }
            CssPropertyType::LineBreak => CssProperty::LineBreak(CssPropertyValue::$content_type),
            CssPropertyType::TextOverflow => {
                CssProperty::TextOverflow(CssPropertyValue::$content_type)
            }
            CssPropertyType::ObjectFit => CssProperty::ObjectFit(CssPropertyValue::$content_type),
            CssPropertyType::ObjectPosition => {
                CssProperty::ObjectPosition(CssPropertyValue::$content_type)
            }
            CssPropertyType::AspectRatio => {
                CssProperty::AspectRatio(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextOrientation => {
                CssProperty::TextOrientation(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextAlignLast => {
                CssProperty::TextAlignLast(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextTransform => {
                CssProperty::TextTransform(CssPropertyValue::$content_type)
            }
            CssPropertyType::WhiteSpace => CssProperty::WhiteSpace(CssPropertyValue::$content_type),
            CssPropertyType::UserSelect => CssProperty::UserSelect(CssPropertyValue::$content_type),
            CssPropertyType::TextDecoration => {
                CssProperty::TextDecoration(CssPropertyValue::$content_type)
            }
            // Fragmentation / Columns / Flow / Shape / Content
            CssPropertyType::TextJustify => {
                CssProperty::TextJustify(CssPropertyValue::$content_type)
            }
            CssPropertyType::BreakBefore => {
                CssProperty::BreakBefore(CssPropertyValue::$content_type)
            }
            CssPropertyType::BreakAfter => CssProperty::BreakAfter(CssPropertyValue::$content_type),
            CssPropertyType::BreakInside => {
                CssProperty::BreakInside(CssPropertyValue::$content_type)
            }
            CssPropertyType::Widows => CssProperty::Widows(CssPropertyValue::$content_type),
            CssPropertyType::Orphans => CssProperty::Orphans(CssPropertyValue::$content_type),
            CssPropertyType::BoxDecorationBreak => {
                CssProperty::BoxDecorationBreak(CssPropertyValue::$content_type)
            }
            CssPropertyType::ColumnCount => {
                CssProperty::ColumnCount(CssPropertyValue::$content_type)
            }
            CssPropertyType::ColumnWidth => {
                CssProperty::ColumnWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::ColumnSpan => CssProperty::ColumnSpan(CssPropertyValue::$content_type),
            CssPropertyType::ColumnFill => CssProperty::ColumnFill(CssPropertyValue::$content_type),
            CssPropertyType::ColumnRuleWidth => {
                CssProperty::ColumnRuleWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::ColumnRuleStyle => {
                CssProperty::ColumnRuleStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::ColumnRuleColor => {
                CssProperty::ColumnRuleColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::OutlineWidth => {
                CssProperty::OutlineWidth(CssPropertyValue::$content_type)
            }
            CssPropertyType::OutlineStyle => {
                CssProperty::OutlineStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::OutlineColor => {
                CssProperty::OutlineColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::OutlineOffset => {
                CssProperty::OutlineOffset(CssPropertyValue::$content_type)
            }
            CssPropertyType::FlowInto => CssProperty::FlowInto(CssPropertyValue::$content_type),
            CssPropertyType::FlowFrom => CssProperty::FlowFrom(CssPropertyValue::$content_type),
            CssPropertyType::WrapThrough => {
                CssProperty::WrapThrough(CssPropertyValue::$content_type)
            }
            CssPropertyType::WrapFlow => CssProperty::WrapFlow(CssPropertyValue::$content_type),
            CssPropertyType::RegionFragment => {
                CssProperty::RegionFragment(CssPropertyValue::$content_type)
            }
            CssPropertyType::ShapeOutside => {
                CssProperty::ShapeOutside(CssPropertyValue::$content_type)
            }
            CssPropertyType::ShapeInside => {
                CssProperty::ShapeInside(CssPropertyValue::$content_type)
            }
            CssPropertyType::ClipPath => CssProperty::ClipPath(CssPropertyValue::$content_type),
            CssPropertyType::ShapeMargin => {
                CssProperty::ShapeMargin(CssPropertyValue::$content_type)
            }
            CssPropertyType::ShapeImageThreshold => {
                CssProperty::ShapeImageThreshold(CssPropertyValue::$content_type)
            }
            CssPropertyType::Content => CssProperty::Content(CssPropertyValue::$content_type),
            CssPropertyType::CounterReset => {
                CssProperty::CounterReset(CssPropertyValue::$content_type)
            }
            CssPropertyType::CounterIncrement => {
                CssProperty::CounterIncrement(CssPropertyValue::$content_type)
            }
            CssPropertyType::ListStyleType => {
                CssProperty::ListStyleType(CssPropertyValue::$content_type)
            }
            CssPropertyType::ListStylePosition => {
                CssProperty::ListStylePosition(CssPropertyValue::$content_type)
            }
            CssPropertyType::StringSet => CssProperty::StringSet(CssPropertyValue::$content_type),
            CssPropertyType::Zoom => CssProperty::Zoom(CssPropertyValue::$content_type),
            CssPropertyType::BackgroundClip => {
                CssProperty::BackgroundClip(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontVariantNumeric => {
                CssProperty::FontVariantNumeric(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontVariantCaps => {
                CssProperty::FontVariantCaps(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontFeatureSettings => {
                CssProperty::FontFeatureSettings(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontStretch => {
                CssProperty::FontStretch(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontVariationSettings => {
                CssProperty::FontVariationSettings(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontOpticalSizing => {
                CssProperty::FontOpticalSizing(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontKerning => {
                CssProperty::FontKerning(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextDecorationStyle => {
                CssProperty::TextDecorationStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextUnderlineOffset => {
                CssProperty::TextUnderlineOffset(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextUnderlinePosition => {
                CssProperty::TextUnderlinePosition(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextDecorationColor => {
                CssProperty::TextDecorationColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextDecorationThickness => {
                CssProperty::TextDecorationThickness(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextWrap => {
                CssProperty::TextWrap(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontVariantPosition => {
                CssProperty::FontVariantPosition(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextRendering => {
                CssProperty::TextRendering(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontVariantLigatures => {
                CssProperty::FontVariantLigatures(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontVariantEastAsian => {
                CssProperty::FontVariantEastAsian(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontSynthesisWeight => {
                CssProperty::FontSynthesisWeight(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontSynthesisStyle => {
                CssProperty::FontSynthesisStyle(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontSynthesisSmallCaps => {
                CssProperty::FontSynthesisSmallCaps(CssPropertyValue::$content_type)
            }
            CssPropertyType::FontSynthesisPosition => {
                CssProperty::FontSynthesisPosition(CssPropertyValue::$content_type)
            }
            CssPropertyType::CounterSet => {
                CssProperty::CounterSet(CssPropertyValue::$content_type)
            }
            CssPropertyType::Quotes => CssProperty::Quotes(CssPropertyValue::$content_type),
            CssPropertyType::BackgroundOrigin => {
                CssProperty::BackgroundOrigin(CssPropertyValue::$content_type)
            }
            CssPropertyType::BackgroundColor => {
                CssProperty::BackgroundColor(CssPropertyValue::$content_type)
            }
            CssPropertyType::TableLayout => {
                CssProperty::TableLayout(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderCollapse => {
                CssProperty::BorderCollapse(CssPropertyValue::$content_type)
            }
            CssPropertyType::BorderSpacing => {
                CssProperty::BorderSpacing(CssPropertyValue::$content_type)
            }
            CssPropertyType::CaptionSide => {
                CssProperty::CaptionSide(CssPropertyValue::$content_type)
            }
            CssPropertyType::EmptyCells => CssProperty::EmptyCells(CssPropertyValue::$content_type),
            CssPropertyType::FontWeight => CssProperty::FontWeight(CssPropertyValue::$content_type),
            CssPropertyType::FontStyle => CssProperty::FontStyle(CssPropertyValue::$content_type),
            CssPropertyType::UnicodeBidi => {
                CssProperty::UnicodeBidi(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextBoxTrim => {
                CssProperty::TextBoxTrim(CssPropertyValue::$content_type)
            }
            CssPropertyType::TextBoxEdge => {
                CssProperty::TextBoxEdge(CssPropertyValue::$content_type)
            }
            CssPropertyType::DominantBaseline => {
                CssProperty::DominantBaseline(CssPropertyValue::$content_type)
            }
            CssPropertyType::AlignmentBaseline => {
                CssProperty::AlignmentBaseline(CssPropertyValue::$content_type)
            }
            CssPropertyType::BaselineSource => {
                CssProperty::BaselineSource(CssPropertyValue::$content_type)
            }
            CssPropertyType::LineFitEdge => {
                CssProperty::LineFitEdge(CssPropertyValue::$content_type)
            }
            CssPropertyType::InitialLetterAlign => {
                CssProperty::InitialLetterAlign(CssPropertyValue::$content_type)
            }
            CssPropertyType::InitialLetterWrap => {
                CssProperty::InitialLetterWrap(CssPropertyValue::$content_type)
            }
            CssPropertyType::ScrollbarGutter => {
                CssProperty::ScrollbarGutter(CssPropertyValue::$content_type)
            }
            CssPropertyType::OverflowClipMargin => {
                CssProperty::OverflowClipMargin(CssPropertyValue::$content_type)
            }
            CssPropertyType::Clip => CssProperty::Clip(CssPropertyValue::$content_type),
        }
    }};
}
