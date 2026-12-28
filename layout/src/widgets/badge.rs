//! Badge widget — a small rounded "pill" showing a short count or status string
//! (e.g. a notification count or a status label). A stateless, single styled
//! text node with no callback — a near-clone of [`crate::widgets::label::Label`]
//! restyled as a coloured pill, with an optional [`BadgeKind`] colour variant
//! (mirroring `button::ButtonType`).
//!
//! Key types: [`Badge`], [`BadgeKind`].

use azul_core::dom::{Dom, IdOrClass, IdOrClass::Class, IdOrClassVec};
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{color::ColorU, StyleFontSize},
        layout::{
            LayoutAlignItems, LayoutAlignSelf, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow,
            LayoutJustifyContent, LayoutPaddingBottom, LayoutPaddingLeft, LayoutPaddingRight,
            LayoutPaddingTop,
        },
        property::{CssProperty, *},
        style::{
            StyleBackgroundContent, StyleBackgroundContentVec, StyleBorderBottomLeftRadius,
            StyleBorderBottomRightRadius, StyleBorderTopLeftRadius, StyleBorderTopRightRadius,
            StyleTextAlign, StyleTextColor,
        },
    },
    AzString,
};

use crate::widgets::themes::{OptionUiTheme, UiTheme};

/// The semantic colour variant of a `Badge` (mirrors `button::ButtonType`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
#[repr(C)]
pub enum BadgeKind {
    /// Neutral grey badge - the default.
    #[default]
    Default,
    /// Blue "primary" badge.
    Primary,
    /// Green "success" badge.
    Success,
    /// Red "danger" badge.
    Danger,
    /// Yellow "warning" badge (uses dark text).
    Warning,
    /// Cyan "info" badge (uses dark text).
    Info,
}

impl BadgeKind {
    /// Returns the `(background, text)` colours for this badge kind.
    #[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                                 // pixel/coord path or to avoid churning call sites
                                                 // for a perf-neutral change)
    const fn colors(&self) -> (ColorU, ColorU) {
        const WHITE: ColorU = ColorU {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        };
        const DARK: ColorU = ColorU {
            r: 33,
            g: 37,
            b: 41,
            a: 255,
        };
        match self {
            Self::Default => (
                ColorU {
                    r: 108,
                    g: 117,
                    b: 125,
                    a: 255,
                },
                WHITE,
            ),
            Self::Primary => (
                ColorU {
                    r: 13,
                    g: 110,
                    b: 253,
                    a: 255,
                },
                WHITE,
            ),
            Self::Success => (
                ColorU {
                    r: 25,
                    g: 135,
                    b: 84,
                    a: 255,
                },
                WHITE,
            ),
            Self::Danger => (
                ColorU {
                    r: 220,
                    g: 53,
                    b: 69,
                    a: 255,
                },
                WHITE,
            ),
            Self::Warning => (
                ColorU {
                    r: 255,
                    g: 193,
                    b: 7,
                    a: 255,
                },
                DARK,
            ),
            Self::Info => (
                ColorU {
                    r: 13,
                    g: 202,
                    b: 240,
                    a: 255,
                },
                DARK,
            ),
        }
    }

    /// CSS class name for this badge kind (mirrors `ButtonType::class_name`).
    #[must_use]
    pub const fn class_name(&self) -> &'static str {
        match self {
            Self::Default => "__azul-badge-default",
            Self::Primary => "__azul-badge-primary",
            Self::Success => "__azul-badge-success",
            Self::Danger => "__azul-badge-danger",
            Self::Warning => "__azul-badge-warning",
            Self::Info => "__azul-badge-info",
        }
    }
}

/// A small rounded pill showing a short status/count string. Stateless;
/// renders a single styled text node.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Badge {
    /// The text shown inside the pill.
    pub string: AzString,
    /// The colour variant.
    pub kind: BadgeKind,
    /// Custom CSS properties for the pill container (`None` derives styling from `kind`; `Some` of an empty list clears default styling).
    pub badge_style: OptionCssPropertyWithConditionsVec,
    /// Widget theme pinned via `with_theme`, or `None` to follow the application theme (`AppConfig::with_theme` / `CallbackInfo::set_theme`, defaulting to `Flat`); changing theme rebuilds the badge DOM.
    pub theme: OptionUiTheme,
}

/// The class every badge pill carries, in every theme.
pub(crate) static BADGE_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-badge"))];

/// The pill's structure, in every theme: a row that centres its label and
/// hugs it rather than stretch across a flex parent's cross axis. Every
/// theme's pill starts with it (R5: never inside a `@theme` block).
pub(crate) static BADGE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
    CssPropertyWithConditions::simple(CssProperty::const_justify_content(
        LayoutJustifyContent::Center,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
    // Hug the content, on a flex parent's cross axis and in a block parent alike.
    CssPropertyWithConditions::simple(CssProperty::align_self(LayoutAlignSelf::Start)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    crate::widgets::hug_content(),
];

/// Builds the pill style for a given [`BadgeKind`]: the flat pill,
/// [`BADGE_BASE`] then the flat skin. The colours are the only
/// kind-dependent properties, so the style is built at runtime per the recipe's
/// "runtime vec when param-dependent" path (see `switch::build_track_style`).
fn build_badge_style(kind: BadgeKind) -> CssPropertyWithConditionsVec {
    let (bg, text) = kind.colors();
    let bg_vec =
        StyleBackgroundContentVec::from_vec(alloc::vec![StyleBackgroundContent::Color(bg)]);
    let mut style = BADGE_BASE.to_vec();
    style.extend(alloc::vec![
        // padding: 2px 8px
        CssPropertyWithConditions::simple(CssProperty::const_padding_top(
            LayoutPaddingTop::const_px(2,)
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
            LayoutPaddingBottom::const_px(2),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_left(
            LayoutPaddingLeft::const_px(8),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_right(
            LayoutPaddingRight::const_px(8),
        )),
        // border-radius: 10px (pill)
        CssPropertyWithConditions::simple(CssProperty::const_border_top_left_radius(
            StyleBorderTopLeftRadius::const_px(10),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_right_radius(
            StyleBorderTopRightRadius::const_px(10),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_left_radius(
            StyleBorderBottomLeftRadius::const_px(10),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_right_radius(
            StyleBorderBottomRightRadius::const_px(10),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(
            12
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Center)),
        CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
            inner: text,
        })),
        CssPropertyWithConditions::simple(CssProperty::const_background_content(bg_vec)),
    ]);
    CssPropertyWithConditionsVec::from_vec(style)
}

impl Badge {
    /// Creates a new badge with the given text and the default (grey) kind.
    ///
    /// # Arguments
    ///
    /// * `string` - String string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Badge` instance ready for configuration or use.
    #[inline]
    #[must_use]
    pub const fn create(string: AzString) -> Self {
        Self::with_kind(string, BadgeKind::Default)
    }

    /// Creates a new badge with the given text and color variant.
    ///
    /// # Arguments
    ///
    /// * `string` - String string (for example `"Hello"`).
    /// * `kind` - Kind parameter (`BadgeKind`, passed as `BadgeKind`).
    ///
    /// # Returns
    ///
    /// A new `Badge` instance initialized via `with_kind` (for example `Badge::with_kind(...)`).
    #[inline]
    #[must_use]
    pub const fn with_kind(string: AzString, kind: BadgeKind) -> Self {
        Self {
            string,
            kind,
            badge_style: OptionCssPropertyWithConditionsVec::None,
            theme: OptionUiTheme::None,
        }
    }

    /// The pill CSS this badge renders with.
    ///
    /// `None` means no opinion, so the kind's default applies — the same answer
    /// both themes give, asked in one place so they cannot drift.
    #[must_use]
    pub fn resolved_badge_style(&self) -> CssPropertyWithConditionsVec {
        self.badge_style
            .clone()
            .into_option()
            .unwrap_or_else(|| build_badge_style(self.kind))
    }

    /// Sets the color variant, recomputing the style.
    #[inline]
    pub const fn set_kind(&mut self, kind: BadgeKind) {
        self.kind = kind;
    }

    /// Builder-style setter for the color variant.
    #[inline]
    #[must_use]
    pub const fn with_badge_kind(mut self, kind: BadgeKind) -> Self {
        self.set_kind(kind);
        self
    }

    /// Replaces `self` with an empty default badge and returns the original.
    #[inline]
    #[must_use]
    pub const fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(AzString::from_const_str(""));
        core::mem::swap(&mut s, self);
        s
    }

    /// Sets the widget theme (uses the default UI theme when unset).
    #[inline]
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[inline]
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Renders this badge as a `<p>` pill with class `__azul-native-badge` wrapping a text node.
    ///
    /// - Places background, padding, and border-radius on `<p>` because inline `NodeType::Text` nodes have no box to paint on.
    /// - Uses `themes::flat::badge` or `themes::flora::badge`; when `theme` is `None`, embeds both looks in `@theme(<name>)` blocks for runtime selection.
    ///
    /// # Returns
    ///
    /// Rendered `Dom` subtree for this `Badge`.
    #[inline]
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(match self.theme.into_option() {
            Some(UiTheme::Flora) => crate::widgets::themes::flora::badge(self),
            Some(UiTheme::Flat) => crate::widgets::themes::flat::badge(self),
            // No theme: follow the app theme - both looks in one DOM, each
            // inside its `@theme(<name>)` block, and the app theme picks.
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                crate::widgets::themes::flat::badge,
                crate::widgets::themes::flora::badge,
            ),
        })
    }
}

/// A badge with `text`, followed by the icon of its `kind`: `<p><span>Paid</span>(icon)</p>` for a success. The `<span>`
/// makes the text an item of the flex row, next to the icon. A `kind` without an icon gives `<p>Paid</p>`.
pub(crate) fn pill(text: AzString, kind: BadgeKind, classes: &'static [IdOrClass], style: CssPropertyWithConditionsVec) -> Dom {
    let pill = match sign_of(kind) {
        Some(sign) => crate::widgets::widget_p_chrome()
            .with_child(Dom::create_span_with_text(text))
            .with_child(sign),
        None => crate::widgets::widget_p_with_text(text),
    };
    pill.with_ids_and_classes(IdOrClassVec::from_const_slice(classes)).with_css_props(style)
}

/// The sign of a pill whose colour says something (a success, a warning, a danger), after its text (`alert::kind_sign`).
fn sign_of(kind: BadgeKind) -> Option<Dom> {
    use crate::widgets::alert::AlertKind;
    let kind = match kind {
        BadgeKind::Success => AlertKind::Success,
        BadgeKind::Warning => AlertKind::Warning,
        BadgeKind::Danger => AlertKind::Danger,
        BadgeKind::Default | BadgeKind::Primary | BadgeKind::Info => return None,
    };
    crate::widgets::alert::kind_sign_in(kind, "font-size: 12px; margin-left: 3px;")
}

impl Default for Badge {
    fn default() -> Self {
        Self::create(AzString::from_const_str(""))
    }
}

impl From<Badge> for Dom {
    fn from(b: Badge) -> Self {
        b.dom()
    }
}

#[cfg(test)]
mod autotest_generated {
    use std::collections::HashSet;

    use azul_core::dom::NodeType;
    use azul_css::props::basic::{length::SizeMetric, pixel::PixelValue};

    use super::*;

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    /// Every variant of `BadgeKind` — the complete input domain of `colors`,
    /// `class_name` and `build_badge_style`.
    const ALL_KINDS: [BadgeKind; 6] = [
        BadgeKind::Default,
        BadgeKind::Primary,
        BadgeKind::Success,
        BadgeKind::Danger,
        BadgeKind::Warning,
        BadgeKind::Info,
    ];

    const WHITE: ColorU = ColorU {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    const DARK: ColorU = ColorU {
        r: 33,
        g: 37,
        b: 41,
        a: 255,
    };

    /// The declared properties of a style vec, in declaration order.
    fn properties(v: &CssPropertyWithConditionsVec) -> Vec<CssProperty> {
        v.as_ref().iter().map(|p| p.property.clone()).collect()
    }

    /// The `f32` of a `PixelValue`, asserting it is an absolute `px` length — an
    /// `em`/`%` slipping into the pill geometry would resolve against the parent
    /// font/box instead of the intended fixed padding or radius.
    fn px(pv: &PixelValue) -> f32 {
        assert_eq!(
            pv.metric,
            SizeMetric::Px,
            "badge geometry must be absolute px, got {:?}",
            pv.metric
        );
        pv.number.get()
    }

    /// The four paddings in `(top, bottom, left, right)` order.
    fn padding_px(
        v: &CssPropertyWithConditionsVec,
    ) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>) {
        let find = |f: &dyn Fn(&CssProperty) -> Option<f32>| {
            v.as_ref().iter().find_map(|p| f(&p.property))
        };
        (
            find(&|p| match p {
                CssProperty::PaddingTop(x) => x.get_property().map(|x| px(&x.inner)),
                _ => None,
            }),
            find(&|p| match p {
                CssProperty::PaddingBottom(x) => x.get_property().map(|x| px(&x.inner)),
                _ => None,
            }),
            find(&|p| match p {
                CssProperty::PaddingLeft(x) => x.get_property().map(|x| px(&x.inner)),
                _ => None,
            }),
            find(&|p| match p {
                CssProperty::PaddingRight(x) => x.get_property().map(|x| px(&x.inner)),
                _ => None,
            }),
        )
    }

    /// The four corner radii, in declaration order.
    fn radii_px(v: &CssPropertyWithConditionsVec) -> Vec<f32> {
        v.as_ref()
            .iter()
            .filter_map(|p| match &p.property {
                CssProperty::BorderTopLeftRadius(r) => r.get_property().map(|r| px(&r.inner)),
                CssProperty::BorderTopRightRadius(r) => r.get_property().map(|r| px(&r.inner)),
                CssProperty::BorderBottomLeftRadius(r) => r.get_property().map(|r| px(&r.inner)),
                CssProperty::BorderBottomRightRadius(r) => r.get_property().map(|r| px(&r.inner)),
                _ => None,
            })
            .collect()
    }

    fn font_size_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::FontSize(f) => f.get_property().map(|f| px(&f.inner)),
            _ => None,
        })
    }

    fn text_color(v: &CssPropertyWithConditionsVec) -> Option<ColorU> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::TextColor(c) => c.get_property().map(|c| c.inner),
            _ => None,
        })
    }

    /// The single background layer of a style vec, asserting there is exactly one
    /// and that it is a flat colour (a gradient would not be a `Color`).
    fn background_color(v: &CssPropertyWithConditionsVec) -> Option<ColorU> {
        let bg = v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::BackgroundContent(b) => b.get_property(),
            _ => None,
        })?;
        assert_eq!(
            bg.as_ref().len(),
            1,
            "a badge must declare exactly one background layer"
        );
        match &bg.as_ref()[0] {
            StyleBackgroundContent::Color(c) => Some(*c),
            other => panic!("badge background is not a flat colour: {other:?}"),
        }
    }

    /// Every `PixelValue` a style vec mentions (paddings, radii, font size).
    fn all_pixel_values(v: &CssPropertyWithConditionsVec) -> Vec<PixelValue> {
        v.as_ref()
            .iter()
            .filter_map(|p| match &p.property {
                CssProperty::PaddingTop(x) => x.get_property().map(|x| x.inner),
                CssProperty::PaddingBottom(x) => x.get_property().map(|x| x.inner),
                CssProperty::PaddingLeft(x) => x.get_property().map(|x| x.inner),
                CssProperty::PaddingRight(x) => x.get_property().map(|x| x.inner),
                CssProperty::BorderTopLeftRadius(r) => r.get_property().map(|r| r.inner),
                CssProperty::BorderTopRightRadius(r) => r.get_property().map(|r| r.inner),
                CssProperty::BorderBottomLeftRadius(r) => r.get_property().map(|r| r.inner),
                CssProperty::BorderBottomRightRadius(r) => r.get_property().map(|r| r.inner),
                CssProperty::FontSize(f) => f.get_property().map(|f| f.inner),
                _ => None,
            })
            .collect()
    }

    /// Perceived brightness (0..=255) of an sRGB colour, Rec.709 weights. Kept to
    /// plain `+`/`*` (no gamma expansion) so the readability assertions below stay
    /// exact and toolchain-independent.
    fn luma(c: ColorU) -> f32 {
        0.2126 * f32::from(c.r) + 0.7152 * f32::from(c.g) + 0.0722 * f32::from(c.b)
    }

    /// True if `node` carries the CSS class `name`.
    fn has_class(node: &Dom, name: &str) -> bool {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, Class(s) if s.as_str() == name))
    }

    /// The properties of a rendered node's *inline* style, in declaration order.
    fn inline_properties(node: &Dom) -> Vec<CssProperty> {
        crate::widgets::themes::theme_blocks::checks::live_inline(node).iter()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// The text carried by a text node, looking through the `<p>` block
    /// wrapper the label convention mandates (`p > text`), or the span beside a sign (`p > span > text`).
    fn text_of(node: &Dom) -> Option<&str> {
        match node.root.get_node_type() {
            NodeType::Text(s) => Some(s.as_ref().as_str()),
            NodeType::P | NodeType::Span => match node.children.as_ref() {
                [text] | [text, _] => text_of(text),
                _ => None,
            },
            _ => None,
        }
    }

    /// Adversarial badge texts: empty, whitespace, combining marks, ZWJ emoji,
    /// RTL, embedded NULs (`AzString` is length-based, so a NUL must not
    /// truncate) and a string far longer than any plausible badge label.
    fn adversarial_strings() -> Vec<String> {
        let mut v: Vec<String> = [
            "",
            "9",
            "99+",
            " ",
            "e\u{0301}",                                   // e + combining acute
            "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}", // ZWJ family emoji
            "\u{5E9}\u{5DC}\u{5D5}\u{5DD}",                // RTL Hebrew
            "\0",                                          // a single NUL
            "a\0b",                                        // embedded NUL
            "\u{FFFD}\u{202E}\u{200B}",                    // replacement char, RTL override, ZWSP
            "-9223372036854775808",                        // i64::MIN as a "count"
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        v.push("x".repeat(100_000));
        v
    }

    // ------------------------------------------------------------------
    // BadgeKind::colors  (getter)
    // ------------------------------------------------------------------

    #[test]
    fn colors_returns_the_documented_constants_for_every_kind() {
        let expected = [
            (
                BadgeKind::Default,
                ColorU {
                    r: 108,
                    g: 117,
                    b: 125,
                    a: 255,
                },
                WHITE,
            ),
            (
                BadgeKind::Primary,
                ColorU {
                    r: 13,
                    g: 110,
                    b: 253,
                    a: 255,
                },
                WHITE,
            ),
            (
                BadgeKind::Success,
                ColorU {
                    r: 25,
                    g: 135,
                    b: 84,
                    a: 255,
                },
                WHITE,
            ),
            (
                BadgeKind::Danger,
                ColorU {
                    r: 220,
                    g: 53,
                    b: 69,
                    a: 255,
                },
                WHITE,
            ),
            (
                BadgeKind::Warning,
                ColorU {
                    r: 255,
                    g: 193,
                    b: 7,
                    a: 255,
                },
                DARK,
            ),
            (
                BadgeKind::Info,
                ColorU {
                    r: 13,
                    g: 202,
                    b: 240,
                    a: 255,
                },
                DARK,
            ),
        ];
        for (kind, bg, text) in expected {
            assert_eq!(
                kind.colors(),
                (bg, text),
                "{kind:?}: wrong (background, text) pair"
            );
        }
        // The doc comments promise Warning/Info are the dark-text kinds and no
        // others: a fifth white-text kind sneaking in here is a regression.
        for kind in ALL_KINDS {
            let (_, text) = kind.colors();
            let dark_text = matches!(kind, BadgeKind::Warning | BadgeKind::Info);
            assert_eq!(
                text == DARK,
                dark_text,
                "{kind:?}: text colour contradicts the documented variant"
            );
        }
    }

    #[test]
    fn colors_are_fully_opaque_on_every_kind() {
        // A non-opaque pill would let the page background bleed through and
        // silently destroy the contrast the kind was chosen for.
        for kind in ALL_KINDS {
            let (bg, text) = kind.colors();
            assert_eq!(bg.a, 255, "{kind:?}: translucent background {bg:?}");
            assert_eq!(text.a, 255, "{kind:?}: translucent text colour {text:?}");
        }
    }

    #[test]
    fn colors_give_every_kind_a_distinguishable_background() {
        // Two kinds that render identically make the semantic variant useless.
        let mut seen = HashSet::new();
        for kind in ALL_KINDS {
            let (bg, _) = kind.colors();
            assert!(
                seen.insert((bg.r, bg.g, bg.b, bg.a)),
                "{kind:?}: duplicate background colour {bg:?}"
            );
        }
        assert_eq!(seen.len(), ALL_KINDS.len());
    }

    #[test]
    fn colors_pick_the_more_readable_of_the_two_text_colours() {
        // The only real invariant of `colors()`: the text must be legible on the
        // pill. For each kind the chosen text colour must be further from the
        // background (in perceived brightness) than the rejected alternative,
        // and light backgrounds must take the dark text.
        for kind in ALL_KINDS {
            let (bg, text) = kind.colors();
            let other = if text == WHITE { DARK } else { WHITE };

            let chosen = (luma(bg) - luma(text)).abs();
            let rejected = (luma(bg) - luma(other)).abs();
            assert!(
                chosen > rejected,
                "{kind:?}: text {text:?} (Δluma {chosen:.1}) is less readable on {bg:?} than \
                 {other:?} (Δluma {rejected:.1})"
            );
            assert!(
                chosen >= 60.0,
                "{kind:?}: text/background brightness gap {chosen:.1} is too low to read"
            );

            // Mid-grey split: a light pill must not carry white text.
            let light_bg = luma(bg) >= 128.0;
            assert_eq!(
                text == DARK,
                light_bg,
                "{kind:?}: bg luma {:.1} but text is {text:?}",
                luma(bg)
            );
        }
    }

    #[test]
    fn colors_is_pure_and_the_default_kind_is_grey() {
        assert_eq!(BadgeKind::default(), BadgeKind::Default);
        assert_eq!(BadgeKind::default().colors(), BadgeKind::Default.colors());
        // `colors()` takes `&self` on a `Copy` enum: repeated calls, and calls
        // through a copy, must be side-effect free and identical.
        for kind in ALL_KINDS {
            let copy = kind;
            assert_eq!(
                kind.colors(),
                kind.colors(),
                "{kind:?}: colors() is not pure"
            );
            assert_eq!(
                kind.colors(),
                copy.colors(),
                "{kind:?}: a copy disagrees with the original"
            );
        }
    }

    // ------------------------------------------------------------------
    // BadgeKind::class_name  (getter)
    // ------------------------------------------------------------------

    #[test]
    fn class_name_returns_the_documented_string_for_every_kind() {
        assert_eq!(BadgeKind::Default.class_name(), "__azul-badge-default");
        assert_eq!(BadgeKind::Primary.class_name(), "__azul-badge-primary");
        assert_eq!(BadgeKind::Success.class_name(), "__azul-badge-success");
        assert_eq!(BadgeKind::Danger.class_name(), "__azul-badge-danger");
        assert_eq!(BadgeKind::Warning.class_name(), "__azul-badge-warning");
        assert_eq!(BadgeKind::Info.class_name(), "__azul-badge-info");
        assert_eq!(BadgeKind::default().class_name(), "__azul-badge-default");
    }

    #[test]
    fn class_name_is_unique_per_kind_and_a_usable_css_identifier() {
        let mut seen = HashSet::new();
        for kind in ALL_KINDS {
            let name = kind.class_name();
            assert!(
                seen.insert(name),
                "{kind:?}: class name {name:?} collides with another kind"
            );
            assert!(!name.is_empty(), "{kind:?}: empty class name");
            assert!(
                name.starts_with("__azul-badge-"),
                "{kind:?}: unnamespaced class {name:?}"
            );
            assert!(name.is_ascii(), "{kind:?}: non-ASCII class name {name:?}");
            // A space, a dot or a `#` would silently split/re-target the selector.
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
                "{kind:?}: class name {name:?} contains a CSS-significant character"
            );
            // The returned `&'static str` must be stable across calls.
            assert_eq!(
                name.as_ptr(),
                kind.class_name().as_ptr(),
                "{kind:?}: class_name() is not a stable constant"
            );
        }
        assert_eq!(seen.len(), ALL_KINDS.len());
    }

    // ------------------------------------------------------------------
    // build_badge_style
    // ------------------------------------------------------------------

    #[test]
    fn build_badge_style_emits_the_documented_pill_geometry() {
        for kind in ALL_KINDS {
            let style = build_badge_style(kind);
            assert_eq!(
                padding_px(&style),
                (Some(2.0), Some(2.0), Some(8.0), Some(8.0)),
                "{kind:?}: padding is not 2px 8px"
            );
            assert_eq!(
                radii_px(&style),
                vec![10.0, 10.0, 10.0, 10.0],
                "{kind:?}: all four corners must carry a 10px radius"
            );
            assert_eq!(
                font_size_px(&style),
                Some(12.0),
                "{kind:?}: wrong font size"
            );
        }
    }

    #[test]
    fn build_badge_style_radius_actually_rounds_the_pill_to_a_semicircle() {
        // The widget's premise: the corner radius must reach at least half the
        // content height (font + vertical padding), otherwise it renders as a
        // rounded rectangle rather than a pill.
        for kind in ALL_KINDS {
            let style = build_badge_style(kind);
            let (top, bottom, ..) = padding_px(&style);
            let height = font_size_px(&style).expect("a font size must be declared")
                + top.expect("padding-top")
                + bottom.expect("padding-bottom");
            for r in radii_px(&style) {
                assert!(
                    r * 2.0 >= height,
                    "{kind:?}: radius {r} does not reach half of the {height}px pill height"
                );
            }
        }
    }

    #[test]
    fn build_badge_style_hugs_its_content_and_centres_the_text() {
        for kind in ALL_KINDS {
            let props = properties(&build_badge_style(kind));
            let has = |p: &CssProperty| props.contains(p);

            assert!(
                has(&CssProperty::const_display(LayoutDisplay::Flex)),
                "{kind:?}: not a flex box"
            );
            assert!(
                has(&CssProperty::const_flex_direction(LayoutFlexDirection::Row)),
                "{kind:?}: wrong flex direction"
            );
            assert!(
                has(&CssProperty::const_justify_content(
                    LayoutJustifyContent::Center
                )),
                "{kind:?}: text not centred"
            );
            assert!(
                has(&CssProperty::const_align_items(LayoutAlignItems::Center)),
                "{kind:?}: text not centred"
            );
            assert!(
                has(&CssProperty::const_text_align(StyleTextAlign::Center)),
                "{kind:?}: text not centred"
            );
            // align-self: start + flex-grow: 0 — without both, the pill stretches
            // across a flex parent instead of hugging its label.
            assert!(
                has(&CssProperty::align_self(LayoutAlignSelf::Start)),
                "{kind:?}: badge stretches on the cross axis"
            );
            assert!(
                has(&CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
                "{kind:?}: badge grows on the main axis"
            );
        }
    }

    #[test]
    fn build_badge_style_colours_track_the_kind() {
        for kind in ALL_KINDS {
            let style = build_badge_style(kind);
            let (bg, text) = kind.colors();
            assert_eq!(
                background_color(&style),
                Some(bg),
                "{kind:?}: emitted background != colors().0"
            );
            assert_eq!(
                text_color(&style),
                Some(text),
                "{kind:?}: emitted text colour != colors().1"
            );
        }
    }

    #[test]
    fn build_badge_style_declares_every_property_at_most_once() {
        // A duplicated declaration is a last-one-wins ambiguity: two backgrounds
        // would make one of them silently dead.
        for kind in ALL_KINDS {
            let props = properties(&build_badge_style(kind));
            let mut seen = HashSet::new();
            for p in &props {
                assert!(
                    seen.insert(core::mem::discriminant(p)),
                    "{kind:?}: duplicate declaration of {p:?}"
                );
            }
            assert_eq!(seen.len(), props.len());
        }
    }

    #[test]
    fn build_badge_style_properties_are_all_unconditional() {
        // A badge is stateless — a declaration gated on `:hover`/`:active` would
        // simply never paint.
        for kind in ALL_KINDS {
            for p in build_badge_style(kind).as_ref() {
                assert!(
                    p.apply_if.as_ref().is_empty(),
                    "{kind:?}: {:?} is conditional on a stateless widget",
                    p.property
                );
            }
        }
    }

    #[test]
    fn build_badge_style_is_deterministic_and_kind_dependent() {
        let len = build_badge_style(BadgeKind::Default).as_ref().len();
        for kind in ALL_KINDS {
            assert_eq!(
                properties(&build_badge_style(kind)),
                properties(&build_badge_style(kind)),
                "{kind:?}: two builds of the same kind disagree"
            );
            assert_eq!(
                build_badge_style(kind).as_ref().len(),
                len,
                "{kind:?}: emits a different number of declarations than Default"
            );
        }
        // No two kinds may collapse onto the same style, or the variant is a no-op.
        for (i, a) in ALL_KINDS.iter().enumerate() {
            for b in &ALL_KINDS[i + 1..] {
                assert_ne!(
                    properties(&build_badge_style(*a)),
                    properties(&build_badge_style(*b)),
                    "{a:?} and {b:?} produce an identical style"
                );
            }
        }
    }

    #[test]
    fn build_badge_style_emits_only_finite_non_negative_px_lengths() {
        // Guard the one numeric conversion in this file (`isize` -> `PixelValue`):
        // a NaN/inf/negative length must never reach the layout solver.
        for kind in ALL_KINDS {
            let values = all_pixel_values(&build_badge_style(kind));
            assert_eq!(
                values.len(),
                9,
                "{kind:?}: expected 4 paddings + 4 radii + 1 font size"
            );
            for pv in values {
                let n = px(&pv); // also asserts SizeMetric::Px
                assert!(n.is_finite(), "{kind:?}: non-finite length {n}");
                assert!(n >= 0.0, "{kind:?}: negative length {n}");
                assert!(
                    n <= 128.0,
                    "{kind:?}: implausibly large length {n} for a badge"
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // Badge::create / Badge::with_kind  (constructors)
    // ------------------------------------------------------------------

    #[test]
    fn create_defaults_to_grey_and_keeps_the_text_verbatim() {
        for s in adversarial_strings() {
            let b = Badge::create(AzString::from(s.clone()));
            assert_eq!(
                b.string.as_str(),
                s.as_str(),
                "the label was not preserved verbatim"
            );
            assert_eq!(
                b.string.len(),
                s.len(),
                "byte length changed (NUL truncation?)"
            );
            assert_eq!(
                b.kind,
                BadgeKind::Default,
                "create() must use the grey default kind"
            );
            assert_eq!(
                properties(&b.resolved_badge_style()),
                properties(&build_badge_style(BadgeKind::Default))
            );
        }
    }

    #[test]
    fn with_kind_stores_both_arguments_and_the_matching_style() {
        for kind in ALL_KINDS {
            for s in adversarial_strings() {
                let b = Badge::with_kind(AzString::from(s.clone()), kind);
                assert_eq!(
                    b.string.as_str(),
                    s.as_str(),
                    "{kind:?}: label not preserved"
                );
                assert_eq!(b.string.len(), s.len(), "{kind:?}: byte length changed");
                assert_eq!(
                    b.kind, kind,
                    "{kind:?}: kind field does not match the argument"
                );
                // The resolver has to answer from `kind`, not from a stored vec.
                assert_eq!(
                    properties(&b.resolved_badge_style()),
                    properties(&build_badge_style(kind))
                );
                assert_eq!(
                    background_color(&b.resolved_badge_style()),
                    Some(kind.colors().0)
                );
            }
        }
    }

    #[test]
    fn create_is_with_kind_default() {
        for s in ["", "99+", "\u{1F600}"] {
            assert_eq!(
                Badge::create(AzString::from_const_str(s)),
                Badge::with_kind(AzString::from_const_str(s), BadgeKind::Default)
            );
        }
    }

    #[test]
    fn default_badge_is_an_empty_grey_badge_and_equality_sees_every_field() {
        let d = Badge::default();
        assert_eq!(d, Badge::create(AzString::from_const_str("")));
        assert_eq!(d.string.as_str(), "");
        assert_eq!(d.kind, BadgeKind::Default);
        assert_eq!(d.clone(), d, "Clone must preserve equality");

        assert_ne!(
            d,
            Badge::create(AzString::from_const_str("9")),
            "the label must affect equality"
        );
        assert_ne!(
            Badge::with_kind(AzString::from_const_str("9"), BadgeKind::Danger),
            Badge::with_kind(AzString::from_const_str("9"), BadgeKind::Success),
            "badges of different kinds must not compare equal"
        );
    }

    // ------------------------------------------------------------------
    // Badge::set_kind / with_badge_kind  (setters)
    // ------------------------------------------------------------------

    #[test]
    fn set_kind_recomputes_the_style_without_growing_it() {
        // A push-instead-of-replace bug would grow the style vec on every call and
        // leave stale (earlier-kind) colour declarations behind, which then win or
        // lose the cascade by accident.
        let mut b = Badge::create(AzString::from_const_str("99+"));
        let expected_len = build_badge_style(BadgeKind::Default).as_ref().len();

        for round in 0..50 {
            let kind = ALL_KINDS[round % ALL_KINDS.len()];
            b.set_kind(kind);

            assert_eq!(b.kind, kind, "round {round}: kind field not updated");
            assert_eq!(
                b.resolved_badge_style().as_slice().len(),
                expected_len,
                "round {round}: style vec changed length — stale declarations?"
            );
            assert_eq!(
                properties(&b.resolved_badge_style()),
                properties(&build_badge_style(kind)),
                "round {round}: style does not match a freshly built one"
            );
            assert_eq!(
                background_color(&b.resolved_badge_style()),
                Some(kind.colors().0),
                "round {round}: stale background"
            );
            assert_eq!(
                b.string.as_str(),
                "99+",
                "round {round}: set_kind ate the label"
            );
        }
    }

    #[test]
    fn with_badge_kind_agrees_with_set_kind_and_is_last_call_wins() {
        let chained = Badge::create(AzString::from_const_str("9"))
            .with_badge_kind(BadgeKind::Danger)
            .with_badge_kind(BadgeKind::Warning)
            .with_badge_kind(BadgeKind::Info);

        let mut mutated = Badge::create(AzString::from_const_str("9"));
        mutated.set_kind(BadgeKind::Danger);
        mutated.set_kind(BadgeKind::Warning);
        mutated.set_kind(BadgeKind::Info);

        assert_eq!(chained, mutated, "the builder and the mutator must agree");
        assert_eq!(chained.kind, BadgeKind::Info);
        assert_eq!(chained.string.as_str(), "9");
        assert_eq!(
            properties(&chained.resolved_badge_style()),
            properties(&build_badge_style(BadgeKind::Info))
        );
        // In particular the Danger red must be completely gone.
        assert_eq!(
            background_color(&chained.resolved_badge_style()),
            Some(BadgeKind::Info.colors().0)
        );
    }

    #[test]
    fn setting_the_same_kind_twice_is_idempotent() {
        for kind in ALL_KINDS {
            let once = Badge::with_kind(AzString::from_const_str("x"), kind);
            let twice = once.clone().with_badge_kind(kind);
            assert_eq!(
                once, twice,
                "{kind:?}: re-setting the same kind changed the badge"
            );
        }
    }

    // ------------------------------------------------------------------
    // Badge::swap_with_default
    // ------------------------------------------------------------------

    #[test]
    fn swap_with_default_returns_the_original_and_leaves_a_default_behind() {
        let mut b = Badge::with_kind(AzString::from_const_str("99+"), BadgeKind::Danger);
        let taken = b.swap_with_default();

        // The returned value is the *original*, intact.
        assert_eq!(taken.string.as_str(), "99+");
        assert_eq!(taken.kind, BadgeKind::Danger);
        assert_eq!(
            properties(&taken.resolved_badge_style()),
            properties(&build_badge_style(BadgeKind::Danger))
        );

        // What is left behind is a *default* badge — in particular its style must
        // be the grey one and not a stale Danger red.
        assert_eq!(b, Badge::default());
        assert_eq!(b.string.as_str(), "");
        assert_eq!(b.kind, BadgeKind::Default);
        assert_eq!(
            background_color(&b.resolved_badge_style()),
            Some(BadgeKind::Default.colors().0),
            "the red survived the swap"
        );
    }

    #[test]
    fn swap_with_default_is_idempotent_on_an_already_default_badge() {
        let mut b = Badge::default();
        let first = b.swap_with_default();
        let second = b.swap_with_default();
        assert_eq!(first, Badge::default());
        assert_eq!(second, Badge::default());
        assert_eq!(b, Badge::default());
    }

    #[test]
    fn swap_with_default_survives_a_huge_label_and_repeated_swaps() {
        let long = "x".repeat(100_000);
        let mut b = Badge::with_kind(AzString::from(long.clone()), BadgeKind::Success);
        for round in 0..10 {
            let taken = b.swap_with_default();
            if round == 0 {
                assert_eq!(
                    taken.string.len(),
                    long.len(),
                    "the long label was truncated"
                );
                assert_eq!(taken.kind, BadgeKind::Success);
            } else {
                assert_eq!(
                    taken,
                    Badge::default(),
                    "round {round}: the emptied badge is not a default"
                );
            }
            assert_eq!(
                b,
                Badge::default(),
                "round {round}: what was left behind is not a default"
            );
        }
    }

    // ------------------------------------------------------------------
    // Badge::dom  (round-trip: badge -> DOM)
    // ------------------------------------------------------------------

    #[test]
    fn dom_is_a_single_classed_pill_carrying_the_computed_style() {
        for kind in ALL_KINDS {
            let badge = Badge::with_kind(AzString::from_const_str("99+"), kind);
            let expected = properties(&badge.resolved_badge_style());
            let dom = badge.dom();

            assert!(
                has_class(&dom, "__azul-native-badge"),
                "{kind:?}: missing the widget class"
            );
            assert!(
                matches!(dom.root.get_node_type(), NodeType::P),
                "{kind:?}: the pill box must be the <p>, not a rect-less text node"
            );
            let has_sign = matches!(kind, BadgeKind::Success | BadgeKind::Warning | BadgeKind::Danger);
            assert_eq!(
                dom.children.as_ref().len(),
                1 + usize::from(has_sign),
                "{kind:?}: a badge is one <p> with its text, and with a sign where its colour says something"
            );
            assert_eq!(
                inline_properties(&dom),
                expected,
                "{kind:?}: the pill lost its computed style"
            );
            assert!(
                inline_properties(&dom.children.as_ref()[0]).is_empty(),
                "{kind:?}: styling belongs on the <p>, not on the text node"
            );

            assert_eq!(
                text_of(&dom),
                Some("99+"),
                "{kind:?}: the label was mangled"
            );
        }
    }

    #[test]
    fn dom_renders_the_kind_the_badge_was_last_set_to() {
        // `dom()` consumes the *cached* style, so a `set_kind` that forgot to
        // recompute would paint the previous colour here and nowhere else.
        for kind in ALL_KINDS {
            let mut badge = Badge::create(AzString::from_const_str("9"));
            badge.set_kind(BadgeKind::Danger);
            badge.set_kind(kind);
            let expected = properties(&build_badge_style(kind));
            assert_eq!(
                inline_properties(&badge.dom()),
                expected,
                "{kind:?}: the DOM does not show the current kind"
            );
        }
    }

    #[test]
    fn dom_holds_adversarial_labels_as_the_input_rule_reads_them() {
        for s in adversarial_strings() {
            // The DOM holds a text as the input rule reads it (NUL, controls and U+FFFE /
            // U+FFFF as U+FFFD, CR LF as LF); nothing else of the label may change.
            let ruled = azul_css::input_chars::normalize_input_text(&s);
            let dom = Badge::create(AzString::from(s.clone())).dom();
            match dom.children.as_ref() {
                [only] => match only.root.get_node_type() {
                    NodeType::Text(t) => {
                        assert_eq!(
                            t.as_ref().as_str(),
                            &*ruled,
                            "the label changed on its way into the DOM"
                        );
                        assert_eq!(
                            t.as_ref().len(),
                            ruled.len(),
                            "byte length changed (NUL truncation?)"
                        );
                    }
                    other => panic!("expected a text node, got {other:?}"),
                },
                other => panic!(
                    "expected exactly one text child, got {} children",
                    other.len()
                ),
            }
            assert!(has_class(&dom, "__azul-native-badge"));
        }
    }

    #[test]
    fn from_badge_for_dom_is_exactly_dom() {
        for kind in ALL_KINDS {
            let badge = Badge::with_kind(AzString::from_const_str("ok"), kind);
            let via_into: Dom = badge.clone().into();
            let via_dom = badge.dom();
            assert_eq!(
                inline_properties(&via_into),
                inline_properties(&via_dom),
                "{kind:?}: `From` diverges from `dom()`"
            );
            assert_eq!(
                via_into.root.get_node_type(),
                via_dom.root.get_node_type(),
                "{kind:?}: `From` built a different node"
            );
        }
    }
}

/// The theme option: which look a badge renders in, and what each look is.
#[cfg(test)]
mod theme_tests {
    use azul_css::props::basic::pixel::PixelValue;

    use super::*;
    use crate::widgets::{theme_probe, themes::flora};

    const COLOURED: [BadgeKind; 5] = [
        BadgeKind::Primary,
        BadgeKind::Success,
        BadgeKind::Danger,
        BadgeKind::Warning,
        BadgeKind::Info,
    ];

    fn badge(kind: BadgeKind, theme: UiTheme) -> Dom {
        Badge::with_kind(AzString::from_const_str("New"), kind)
            .with_theme(theme)
            .dom()
    }

    /// The declaration that wins: the LAST one `f` picks out (inline
    /// declarations resolve last-match-wins).
    fn last<T>(props: &[CssProperty], f: impl Fn(&CssProperty) -> Option<T>) -> Option<T> {
        props.iter().rev().find_map(f)
    }

    fn bg(p: &CssProperty) -> Option<Vec<StyleBackgroundContent>> {
        match p {
            CssProperty::BackgroundContent(v) => v.get_property().map(|v| v.as_ref().to_vec()),
            _ => None,
        }
    }

    fn ink(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::TextColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        }
    }

    fn top_edge(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        }
    }

    fn inline(dom: &Dom) -> Vec<CssProperty> {
        crate::widgets::themes::theme_blocks::checks::live_inline(dom).iter()
            .map(|(p, _)| p.clone())
            .collect()
    }

    fn has_class(dom: &Dom, name: &str) -> bool {
        dom.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, Class(s) if s.as_str() == name))
    }

    #[test]
    fn a_badge_without_a_theme_renders_flat() {
        let plain = Badge::create(AzString::from_const_str("9"));
        assert_eq!(plain.theme, OptionUiTheme::None, "no opinion by default");
        assert_eq!(
            inline(&plain.clone().dom()),
            inline(&plain.with_theme(UiTheme::Flat).dom()),
            "an unset theme is the flat look"
        );
    }

    #[test]
    fn set_theme_and_with_theme_record_the_same_theme() {
        let mut set = Badge::create(AzString::from_const_str("9"));
        set.set_theme(UiTheme::Flora);
        assert_eq!(set.theme, OptionUiTheme::Some(UiTheme::Flora));
        assert_eq!(
            Badge::create(AzString::from_const_str("9")).with_theme(UiTheme::Flora),
            set
        );
    }

    #[test]
    fn a_flat_badge_is_the_established_pill_in_both_modes() {
        for kind in [BadgeKind::Default, BadgeKind::Primary, BadgeKind::Warning] {
            let b = Badge::with_kind(AzString::from_const_str("New"), kind);
            let expected: Vec<CssProperty> = b
                .resolved_badge_style()
                .as_ref()
                .iter()
                .map(|p| p.property.clone())
                .collect();
            let dom = b.with_theme(UiTheme::Flat).dom();
            assert_eq!(inline(&dom), expected, "{kind:?}: the flat pill moved");
            assert!(
                theme_probe::dark(&dom).is_empty(),
                "{kind:?}: a badge's colour is its meaning - the same pill at night"
            );
        }
    }

    #[test]
    fn a_flora_badge_is_a_flat_paper_pill_with_a_hairline_border() {
        let dom = badge(BadgeKind::Default, UiTheme::Flora);
        let rest = theme_probe::unconditional(&dom);
        assert_eq!(
            last(&rest, bg),
            Some(vec![StyleBackgroundContent::Color(flora::LIGHT_FLD)]),
            "W2: the paper of a field, flat - no raised face, no streak"
        );
        assert_eq!(
            last(&rest, top_edge),
            Some(flora::LIGHT_BD2),
            "`.pill`: 1px solid --fl-bd2"
        );
        assert_eq!(last(&rest, ink), Some(flora::LIGHT_SOFT1), "`.pill`: --fl-soft1");
        assert!(
            rest.iter().any(|p| matches!(
                p,
                CssProperty::BorderTopLeftRadius(r)
                    if r.get_property().map(|r| r.inner) == Some(PixelValue::const_px(3))
            )),
            "the house radius, --fl-r: 3px"
        );
    }

    #[test]
    fn a_flora_badge_in_dark_mode_uses_the_dark_surface() {
        let dark = theme_probe::dark(&badge(BadgeKind::Default, UiTheme::Flora));
        assert_eq!(last(&dark, bg), Some(vec![StyleBackgroundContent::Color(flora::DARK_FLD)]));
        assert_eq!(last(&dark, top_edge), Some(flora::DARK_BD2));
        assert_eq!(last(&dark, ink), Some(flora::DARK_SOFT1));
    }

    #[test]
    fn a_flora_coloured_badge_is_a_stone_that_keeps_its_colour_at_night() {
        // `.pill-live`: the accent stone for Primary; the other kinds are cut
        // from the alternates flora.css lists as holding up against the ground
        // (leaf, clay, slate) and an amber for warnings.
        let stones = [
            (BadgeKind::Primary, flora::LIGHT_ACC, flora::LIGHT_DEEP),
            (
                BadgeKind::Success,
                ColorU::rgb(0x44, 0x68, 0x4F),
                ColorU::rgb(0x2F, 0x4C, 0x39),
            ),
            (
                BadgeKind::Danger,
                ColorU::rgb(0x7E, 0x4A, 0x42),
                ColorU::rgb(0x5E, 0x33, 0x2D),
            ),
            (
                BadgeKind::Warning,
                ColorU::rgb(0x8A, 0x5A, 0x1E),
                ColorU::rgb(0x6B, 0x44, 0x15),
            ),
            (
                BadgeKind::Info,
                ColorU::rgb(0x4A, 0x5C, 0x6B),
                ColorU::rgb(0x35, 0x45, 0x51),
            ),
        ];
        for (kind, stone, deep) in stones {
            let dom = badge(kind, UiTheme::Flora);
            let rest = theme_probe::unconditional(&dom);
            let face = last(&rest, bg).expect("a stone has a face");
            assert_eq!(
                face,
                vec![StyleBackgroundContent::Color(stone)],
                "{kind:?}: W2: the stone's own colour, flat - no streak over it"
            );
            assert_eq!(last(&rest, top_edge), Some(deep), "{kind:?}: a deep edge");
            assert_eq!(last(&rest, ink), Some(flora::LIGHT_ON_ACC), "{kind:?}");
            let dark = theme_probe::dark(&dom);
            assert!(
                last(&dark, bg).is_none() && last(&dark, ink).is_none(),
                "{kind:?}: a stone is its own colour in both modes"
            );
        }
    }

    #[test]
    fn every_coloured_flora_badge_is_a_different_stone() {
        let faces: Vec<_> = COLOURED
            .iter()
            .map(|k| last(&theme_probe::unconditional(&badge(*k, UiTheme::Flora)), bg))
            .collect();
        for (i, a) in faces.iter().enumerate() {
            for b in &faces[i + 1..] {
                assert_ne!(a, b, "two badge kinds share a stone");
            }
        }
    }

    #[test]
    fn a_flora_badge_carries_the_flora_theme_marker() {
        let dom = badge(BadgeKind::Default, UiTheme::Flora);
        assert!(has_class(&dom, "__azul-native-badge"));
        assert!(has_class(&dom, "__azul-theme-flora"));
    }

    #[test]
    fn a_callers_badge_style_wins_over_the_flora_look() {
        let custom = CssPropertyWithConditionsVec::from_vec(alloc::vec![
            CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
                inner: ColorU::rgb(1, 2, 3),
            }))
        ]);
        let mut b = Badge::create(AzString::from_const_str("9")).with_theme(UiTheme::Flora);
        b.badge_style = OptionCssPropertyWithConditionsVec::Some(custom.clone());
        let expected: Vec<CssProperty> = custom
            .as_ref()
            .iter()
            .map(|p| p.property.clone())
            .collect();
        assert_eq!(inline(&b.dom()), expected, "the caller chose every property");
    }
}

/// Following the app theme (`theme: None`): the DOM carries every widget
/// theme's `@theme(<name>)` block and renders the app theme's; a pinned
/// widget (`with_theme`) ignores the app theme (T2 migration, T1 report
/// section 4).
#[cfg(test)]
mod app_theme_tests {
    use super::*;
    use crate::widgets::themes::{theme_blocks::checks, UiTheme};

    const KINDS: [BadgeKind; 6] = [
        BadgeKind::Default,
        BadgeKind::Primary,
        BadgeKind::Success,
        BadgeKind::Danger,
        BadgeKind::Warning,
        BadgeKind::Info,
    ];

    #[test]
    fn a_badge_without_a_theme_follows_the_app_theme() {
        for kind in KINDS {
            checks::assert_follows_the_app_theme(
                &format!("badge {kind:?}"),
                || Badge::with_kind(AzString::from("99+"), kind).dom(),
                |t: UiTheme| Badge::with_kind(AzString::from("99+"), kind).with_theme(t).dom(),
            );
        }
    }

    /// R5: the pill's centred, hugging row is the badge's BASE, declared once
    /// outside every `@theme` block. Every kind.
    #[test]
    fn a_badge_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::theme_checks::assert_structure_is_shared;
        for t in checks::BOTH {
            for kind in KINDS {
                let dom = checks::under(t, || Badge::with_kind(AzString::from("99+"), kind).dom());
                assert_structure_is_shared(
                    &format!("badge {kind:?} built for {}", t.name()),
                    &dom,
                    &[],
                );
            }
        }
    }
}
