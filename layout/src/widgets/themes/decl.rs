//! Declaration builders shared by the theme modules.
//!
//! A theme function is a list of decisions - this surface, that ink, a
//! hairline here, a ring on focus - and every one of them is a handful of
//! nested constructors when spelled out (`CssPropertyWithConditions::simple(
//! CssProperty::const_border_top_color(StyleBorderTopColor { inner: .. }))`,
//! four times, then again for the dark twin). These helpers are those
//! shapes, named, so the flat and flora sections read as the decisions they
//! make.
//!
//! Two rules they keep so a caller cannot get them wrong:
//!
//! * A dark twin always comes RIGHT AFTER its light value, in the same state
//!   (`widgets::theme_pairs` rejects anything else): every `themed_*` helper
//!   returns `[light, dark]` pairs in that order, edge by edge.
//! * A focus ring is either a border colour change ([`focus_ring`], only
//!   visible on a node that HAS a border) or a halo ([`focus_halo`], a spread
//!   shadow, for a node without one - it moves nothing).
//!
//! One name per meaning (this module absorbed `style_kit`'s twins): [`fill`] is a background paint (`themed_fill`,
//! `hover_fill`, `active_fill` its states), [`fill_box`] is `width/height:
//! 100%`. A shadow helper names its slot: the plain ones ([`shadow`],
//! [`themed_shadow`], [`focus_halo`], [`focus_halo_inset`]) share the bottom
//! slot, so a `:focus` halo REPLACES a resting shadow; the `_stacked` focus
//! halos sit in the left slot and [`themed_inset_shadow`] in the top one, so
//! they ADD to it.

use alloc::vec::Vec;

use azul_css::{
    dynamic_selector::{CssPropertyWithConditions, DynamicSelector, OsCondition},
    props::{
        basic::{
            color::ColorU, pixel::PixelValue, pixel::PixelValueNoPercent, Direction,
            DirectionCorner, DirectionCorners, PercentageValue, StyleFontSize, StyleFontWeight,
        },
        layout::{
            LayoutMarginBottom, LayoutMarginLeft, LayoutMarginRight, LayoutMarginTop, LayoutMinHeight,
            LayoutPaddingBottom, LayoutPaddingLeft, LayoutPaddingRight, LayoutPaddingTop,
        },
        property::CssProperty,
        style::{
            BorderStyle, BoxShadowClipMode, ExtendMode, LayoutBorderBottomWidth, LayoutBorderLeftWidth,
            LayoutBorderRightWidth, LayoutBorderTopWidth, StyleBackgroundContent,
            StyleBackgroundContentVec, StyleBorderBottomColor, StyleBorderBottomLeftRadius,
            StyleBorderBottomRightRadius, StyleBorderBottomStyle, StyleBorderLeftColor,
            StyleBorderLeftStyle, StyleBorderRightColor, StyleBorderRightStyle,
            StyleBorderTopColor, StyleBorderTopLeftRadius, StyleBorderTopRightRadius,
            StyleBorderTopStyle, StyleBoxShadow, StyleLetterSpacing, StyleTextColor,
            StyleTextDecoration, LinearGradient, NormalizedLinearColorStop,
            NormalizedLinearColorStopVec, BackgroundPositionHorizontal, BackgroundPositionVertical,
            PixelValueSize, StyleBackgroundPosition,
            StyleBackgroundRepeat, StyleBackgroundSize,
        },
    },
};

/// Adds the theme's dark `twin` to a widget part's `style`, the caller's
/// style first - unless the caller already declared that property under the
/// same conditions: the twin, pushed after it, would win (the last matching
/// inline declaration does), and a field on paper (a PDF form's) could not
/// keep its look in the dark mode.
pub(crate) fn push_dark_twin(
    style: &mut Vec<CssPropertyWithConditions>,
    twin: CssPropertyWithConditions,
) {
    let kind = twin.property.get_type();
    let declared = style
        .iter()
        .any(|p| p.property.get_type() == kind && p.apply_if == twin.apply_if);
    if !declared {
        style.push(twin);
    }
}

/// `background: <color>`, one solid layer.
#[must_use]
pub(crate) fn fill(color: ColorU) -> CssProperty {
    CssProperty::const_background_content(StyleBackgroundContentVec::from_vec(alloc::vec![
        StyleBackgroundContent::Color(color),
    ]))
}

/// `background` built from layers, painted first to last (the base colour
/// goes FIRST - the reverse of a CSS comma list).
#[must_use]
pub(crate) const fn layers(list: Vec<StyleBackgroundContent>) -> CssProperty {
    CssProperty::const_background_content(StyleBackgroundContentVec::from_vec(list))
}

/// `color: <color>`.
#[must_use]
pub(crate) const fn ink(color: ColorU) -> CssProperty {
    CssProperty::const_text_color(StyleTextColor { inner: color })
}

/// A resting surface with its dark twin: `[simple(light), dark_theme(dark)]`.
#[must_use]
pub(crate) fn themed_fill(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed(fill(light), fill(dark))
}

/// The side of the tile a [`corner_cross`] is painted on, px: the cross's arms are as long as the tile, one px thick. Five: a mark of
/// the corner that stays clear of the cell's text (nine came near the digits on a phone).
pub(crate) const CORNER_CROSS_PX: f32 = 5.0;
/// The px of the tile the cross's lines stand on: the middle one of the odd tile.
pub(crate) const CORNER_CROSS_MID_PX: f32 = (CORNER_CROSS_PX - 1.0) / 2.0;

/// A small thin cross in the bottom-right corner of a box, with its dark twin: what a grid draws instead of its lines, at the
/// place where the corners of four cells meet (every cell has one, standing a few px inside its own corner, so each corner of the
/// grid has exactly one).
///
/// TWO background layers, so a cell needs no node of its own for it: a horizontal and a vertical line of one px, each a hard-stopped
/// linear gradient on a [`CORNER_CROSS_PX`] tile that stands in the corner of the padding box and does not repeat. The tile is odd, so
/// the line stands exactly on its middle px and the cross is centred. The light value comes first and the dark one right after it, as
/// every `themed_*` helper has it; the tile's size, place and repeat are the same in both modes.
#[must_use]
pub(crate) fn corner_cross(light: ColorU, dark: ColorU) -> Vec<CssPropertyWithConditions> {
    // the line fills the middle px of the tile
    let from = 100.0 * CORNER_CROSS_MID_PX / CORNER_CROSS_PX;
    let to = 100.0 * (CORNER_CROSS_MID_PX + 1.0) / CORNER_CROSS_PX;
    let line = |color: ColorU, start: DirectionCorner, end: DirectionCorner| {
        let clear = ColorU::new(color.r, color.g, color.b, 0);
        StyleBackgroundContent::LinearGradient(LinearGradient {
            direction: Direction::FromTo(DirectionCorners { dir_from: start, dir_to: end }),
            extend_mode: ExtendMode::Clamp,
            stops: NormalizedLinearColorStopVec::from_vec(alloc::vec![
                NormalizedLinearColorStop::new(PercentageValue::const_new(0), clear),
                NormalizedLinearColorStop::new(PercentageValue::new(from), clear),
                NormalizedLinearColorStop::new(PercentageValue::new(from), color),
                NormalizedLinearColorStop::new(PercentageValue::new(to), color),
                NormalizedLinearColorStop::new(PercentageValue::new(to), clear),
                NormalizedLinearColorStop::new(PercentageValue::const_new(100), clear),
            ]),
        })
    };
    let both = |color: ColorU| {
        alloc::vec![
            line(color, DirectionCorner::Top, DirectionCorner::Bottom),
            line(color, DirectionCorner::Left, DirectionCorner::Right),
        ]
    };
    let mut v = CssPropertyWithConditions::themed(layers(both(light)), layers(both(dark))).to_vec();
    let tile = StyleBackgroundSize::ExactSize(PixelValueSize {
        width: PixelValue::px(CORNER_CROSS_PX),
        height: PixelValue::px(CORNER_CROSS_PX),
    });
    let corner = StyleBackgroundPosition {
        horizontal: BackgroundPositionHorizontal::Right,
        vertical: BackgroundPositionVertical::Bottom,
    };
    v.push(CssPropertyWithConditions::simple(CssProperty::const_background_size(
        alloc::vec![tile.clone(), tile].into(),
    )));
    v.push(CssPropertyWithConditions::simple(CssProperty::const_background_position(
        alloc::vec![corner.clone(), corner].into(),
    )));
    v.push(CssPropertyWithConditions::simple(CssProperty::const_background_repeat(
        alloc::vec![StyleBackgroundRepeat::NoRepeat, StyleBackgroundRepeat::NoRepeat].into(),
    )));
    v
}

/// A resting ink with its dark twin (`const`: usable in a `static` base).
#[must_use]
pub(crate) const fn themed_ink(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::simple(ink(light)),
        CssPropertyWithConditions::dark_mode(ink(dark)),
    ]
}

/// A layered resting surface (a gradient face, a stone) with its dark twin.
#[must_use]
pub(crate) fn themed_layers(
    light: Vec<StyleBackgroundContent>,
    dark: Vec<StyleBackgroundContent>,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed(layers(light), layers(dark))
}

/// The four border-colour properties, top / right / bottom / left.
#[must_use]
pub(crate) const fn border_colors(color: ColorU) -> [CssProperty; 4] {
    [
        CssProperty::const_border_top_color(StyleBorderTopColor { inner: color }),
        CssProperty::const_border_right_color(StyleBorderRightColor { inner: color }),
        CssProperty::const_border_bottom_color(StyleBorderBottomColor { inner: color }),
        CssProperty::const_border_left_color(StyleBorderLeftColor { inner: color }),
    ]
}

/// `border: <width>px solid` on all four edges, no colour (pair it with
/// [`themed_border_color`]).
#[must_use]
pub(crate) const fn border(width_px: isize) -> [CssPropertyWithConditions; 8] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_border_top_width(
            LayoutBorderTopWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_width(
            LayoutBorderRightWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_width(
            LayoutBorderBottomWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_width(
            LayoutBorderLeftWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_style(
            StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
            StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(
            StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            },
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_style(
            StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            },
        )),
    ]
}

/// One solid edge: `border-<side>: <width>px solid`, no colour.
#[must_use]
pub(crate) const fn border_bottom(width_px: isize) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_width(
            LayoutBorderBottomWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(
            StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            },
        )),
    ]
}

/// See [`border_bottom`].
#[must_use]
pub(crate) const fn border_left(width_px: isize) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_border_left_width(
            LayoutBorderLeftWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_left_style(
            StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            },
        )),
    ]
}

/// All four border colours with their dark twins, each twin right after its
/// light value.
#[must_use]
pub(crate) fn themed_border_color(light: ColorU, dark: ColorU) -> Vec<CssPropertyWithConditions> {
    let mut out = Vec::with_capacity(8);
    for (l, d) in border_colors(light).into_iter().zip(border_colors(dark)) {
        out.extend(CssPropertyWithConditions::themed(l, d));
    }
    out
}

/// One edge's colour with its dark twin.
#[must_use]
pub(crate) fn themed_border_bottom_color(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed(
        CssProperty::const_border_bottom_color(StyleBorderBottomColor { inner: light }),
        CssProperty::const_border_bottom_color(StyleBorderBottomColor { inner: dark }),
    )
}

/// See [`themed_border_bottom_color`].
#[must_use]
pub(crate) fn themed_border_top_color(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed(
        CssProperty::const_border_top_color(StyleBorderTopColor { inner: light }),
        CssProperty::const_border_top_color(StyleBorderTopColor { inner: dark }),
    )
}

/// See [`themed_border_bottom_color`].
#[must_use]
pub(crate) fn themed_border_left_color(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed(
        CssProperty::const_border_left_color(StyleBorderLeftColor { inner: light }),
        CssProperty::const_border_left_color(StyleBorderLeftColor { inner: dark }),
    )
}

/// See [`themed_border_bottom_color`].
#[must_use]
pub(crate) fn themed_border_right_color(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed(
        CssProperty::const_border_right_color(StyleBorderRightColor { inner: light }),
        CssProperty::const_border_right_color(StyleBorderRightColor { inner: dark }),
    )
}

/// The focus ring: all four border colours on `:focus-visible`, each with
/// its dark twin right after it. Only visible on a node with a border (see
/// the module note) - pair it with [`ring_slot`] or the part's own border.
///
/// Every ring in the themes is rung on `:focus-visible`, never `:focus`: a
/// click focuses a control without a ring, the keyboard rings it, as in a
/// browser.
#[must_use]
pub(crate) const fn focus_ring(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 8] {
    type C = CssPropertyWithConditions;
    [
        C::on_focus_visible(CssProperty::const_border_top_color(StyleBorderTopColor {
            inner: light,
        })),
        C::dark_on_focus_visible(CssProperty::const_border_top_color(StyleBorderTopColor {
            inner: dark,
        })),
        C::on_focus_visible(CssProperty::const_border_right_color(StyleBorderRightColor {
            inner: light,
        })),
        C::dark_on_focus_visible(CssProperty::const_border_right_color(StyleBorderRightColor {
            inner: dark,
        })),
        C::on_focus_visible(CssProperty::const_border_bottom_color(StyleBorderBottomColor {
            inner: light,
        })),
        C::dark_on_focus_visible(CssProperty::const_border_bottom_color(
            StyleBorderBottomColor { inner: dark },
        )),
        C::on_focus_visible(CssProperty::const_border_left_color(StyleBorderLeftColor {
            inner: light,
        })),
        C::dark_on_focus_visible(CssProperty::const_border_left_color(StyleBorderLeftColor {
            inner: dark,
        })),
    ]
}

/// [`focus_ring`] for a field that takes typed text (a text input, a text
/// area, a combo box's field): rung on `:focus`, so a field a click focused
/// shows where the typing goes. Browsers do the same - `:focus-visible`
/// matches every element that takes keyboard input, however it was focused.
#[must_use]
pub(crate) const fn text_field_focus_ring(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 8] {
    type C = CssPropertyWithConditions;
    [
        C::on_focus(CssProperty::const_border_top_color(StyleBorderTopColor { inner: light })),
        C::dark_on_focus(CssProperty::const_border_top_color(StyleBorderTopColor { inner: dark })),
        C::on_focus(CssProperty::const_border_right_color(StyleBorderRightColor { inner: light })),
        C::dark_on_focus(CssProperty::const_border_right_color(StyleBorderRightColor {
            inner: dark,
        })),
        C::on_focus(CssProperty::const_border_bottom_color(StyleBorderBottomColor {
            inner: light,
        })),
        C::dark_on_focus(CssProperty::const_border_bottom_color(StyleBorderBottomColor {
            inner: dark,
        })),
        C::on_focus(CssProperty::const_border_left_color(StyleBorderLeftColor { inner: light })),
        C::dark_on_focus(CssProperty::const_border_left_color(StyleBorderLeftColor { inner: dark })),
    ]
}

/// All four border colours on `:hover`, each with its dark twin right after it.
#[must_use]
pub(crate) const fn hover_border_color(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 8] {
    type C = CssPropertyWithConditions;
    [
        C::on_hover(CssProperty::const_border_top_color(StyleBorderTopColor { inner: light })),
        C::dark_on_hover(CssProperty::const_border_top_color(StyleBorderTopColor { inner: dark })),
        C::on_hover(CssProperty::const_border_right_color(StyleBorderRightColor { inner: light })),
        C::dark_on_hover(CssProperty::const_border_right_color(StyleBorderRightColor {
            inner: dark,
        })),
        C::on_hover(CssProperty::const_border_bottom_color(StyleBorderBottomColor {
            inner: light,
        })),
        C::dark_on_hover(CssProperty::const_border_bottom_color(StyleBorderBottomColor {
            inner: dark,
        })),
        C::on_hover(CssProperty::const_border_left_color(StyleBorderLeftColor { inner: light })),
        C::dark_on_hover(CssProperty::const_border_left_color(StyleBorderLeftColor { inner: dark })),
    ]
}

/// All four border colours while pressed (`:active`), each with its dark twin
/// right after it - the rim of a pressed face (Office 2010's brown one).
#[must_use]
pub(crate) const fn active_border_color(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 8] {
    type C = CssPropertyWithConditions;
    [
        C::on_active(CssProperty::const_border_top_color(StyleBorderTopColor { inner: light })),
        C::dark_on_active(CssProperty::const_border_top_color(StyleBorderTopColor { inner: dark })),
        C::on_active(CssProperty::const_border_right_color(StyleBorderRightColor {
            inner: light,
        })),
        C::dark_on_active(CssProperty::const_border_right_color(StyleBorderRightColor {
            inner: dark,
        })),
        C::on_active(CssProperty::const_border_bottom_color(StyleBorderBottomColor {
            inner: light,
        })),
        C::dark_on_active(CssProperty::const_border_bottom_color(StyleBorderBottomColor {
            inner: dark,
        })),
        C::on_active(CssProperty::const_border_left_color(StyleBorderLeftColor { inner: light })),
        C::dark_on_active(CssProperty::const_border_left_color(StyleBorderLeftColor {
            inner: dark,
        })),
    ]
}

/// A surface on `:hover`, with its dark twin.
#[must_use]
pub(crate) fn hover_fill(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed_on_hover(fill(light), fill(dark))
}

/// A layered surface on `:hover`, with its dark twin.
#[must_use]
pub(crate) fn hover_layers(
    light: Vec<StyleBackgroundContent>,
    dark: Vec<StyleBackgroundContent>,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed_on_hover(layers(light), layers(dark))
}

/// A surface while pressed, with its dark twin.
#[must_use]
pub(crate) fn active_fill(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed_on_active(fill(light), fill(dark))
}

/// A layered surface while pressed, with its dark twin.
#[must_use]
pub(crate) fn active_layers(
    light: Vec<StyleBackgroundContent>,
    dark: Vec<StyleBackgroundContent>,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed_on_active(layers(light), layers(dark))
}

/// An ink on `:hover`, with its dark twin.
#[must_use]
pub(crate) const fn hover_ink(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::on_hover(ink(light)),
        CssPropertyWithConditions::dark_on_hover(ink(dark)),
    ]
}

/// [`focus_halo`] drawn INSIDE the node: for a node whose parent clips
/// (`overflow: hidden`), where an outer halo would be cut off at the edge -
/// an accordion header inside its rounded panel, a menu item in its bar.
#[must_use]
pub(crate) fn focus_halo_inset(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed_on_focus_visible(
        shadow(0, 0, 2, light, true),
        shadow(0, 0, 2, dark, true),
    )
}

/// A link's underline under the pointer. An underline has no colour of its
/// own, so the dark twin repeats it - emitted anyway so every state rule has
/// its twin (the rule `widgets::theme_pairs` checks).
#[must_use]
pub(crate) fn hover_underline() -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed_on_hover(
        CssProperty::text_decoration(StyleTextDecoration::Underline),
        CssProperty::text_decoration(StyleTextDecoration::Underline),
    )
}

/// `border-radius: <px>` on all four corners.
#[must_use]
pub(crate) const fn radius(px: isize) -> [CssPropertyWithConditions; 4] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_border_top_left_radius(
            StyleBorderTopLeftRadius::const_px(px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_right_radius(
            StyleBorderTopRightRadius::const_px(px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_left_radius(
            StyleBorderBottomLeftRadius::const_px(px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_bottom_right_radius(
            StyleBorderBottomRightRadius::const_px(px),
        )),
    ]
}

/// `padding: <top> <right> <bottom> <left>`, in px.
#[must_use]
pub(crate) const fn padding(
    top: isize,
    right: isize,
    bottom: isize,
    left: isize,
) -> [CssPropertyWithConditions; 4] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_padding_top(
            LayoutPaddingTop::const_px(top),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_right(
            LayoutPaddingRight::const_px(right),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
            LayoutPaddingBottom::const_px(bottom),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_padding_left(
            LayoutPaddingLeft::const_px(left),
        )),
    ]
}

/// `margin: <top> <right> <bottom> <left>`, in px.
#[must_use]
pub(crate) const fn margin(
    top: isize,
    right: isize,
    bottom: isize,
    left: isize,
) -> [CssPropertyWithConditions; 4] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_margin_top(
            LayoutMarginTop::const_px(top),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_margin_right(
            LayoutMarginRight::const_px(right),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_margin_bottom(
            LayoutMarginBottom::const_px(bottom),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_margin_left(
            LayoutMarginLeft::const_px(left),
        )),
    ]
}

/// `box-shadow: 0 <offset_y>px <blur>px <spread>px <color> [inset]`, as ONE
/// declaration: the bottom one of a node's four shadow slots.
///
/// azul keeps a node's shadows in four slots (`-azul-box-shadow-left/right/
/// top/bottom`) and paints each DISTINCT one once (`getters::get_box_shadows`),
/// so this one slot paints exactly what the `box-shadow` shorthand (the same
/// shadow in all four) paints. Every shadow of this module sits in the same
/// slot, so a `:focus` halo replaces the resting shadow, as a CSS `:focus {
/// box-shadow: .. }` does.
#[must_use]
pub(crate) fn shadow(
    offset_y: isize,
    blur: isize,
    spread: isize,
    color: ColorU,
    inset: bool,
) -> CssProperty {
    CssProperty::box_shadow_bottom(box_shadow(offset_y, blur, spread, color, inset))
}

/// The one `StyleBoxShadow` the shadow helpers build, whatever slot carries
/// it: `0 <offset_y>px <blur>px <spread>px <color> [inset]`.
const fn box_shadow(
    offset_y: isize,
    blur: isize,
    spread: isize,
    color: ColorU,
    inset: bool,
) -> StyleBoxShadow {
    StyleBoxShadow {
        offset_x: PixelValueNoPercent {
            inner: PixelValue::const_px(0),
        },
        offset_y: PixelValueNoPercent {
            inner: PixelValue::const_px(offset_y),
        },
        blur_radius: PixelValueNoPercent {
            inner: PixelValue::const_px(blur),
        },
        spread_radius: PixelValueNoPercent {
            inner: PixelValue::const_px(spread),
        },
        clip_mode: if inset {
            BoxShadowClipMode::Inset
        } else {
            BoxShadowClipMode::Outset
        },
        color,
    }
}

/// A drop shadow with its dark twin (flora's shadows are warm in light mode
/// and near-black at night).
#[must_use]
pub(crate) fn themed_shadow(
    offset_y: isize,
    blur: isize,
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed(
        shadow(offset_y, blur, 0, light, false),
        shadow(offset_y, blur, 0, dark, false),
    )
}

/// The bar at the left edge of a selected row, for a person who has the system
/// tell things apart without colour (`differentiate-without-color: active`): the
/// selection is a shape then too. Inside the row, so nothing moves.
#[must_use]
pub(crate) fn selected_mark() -> [CssPropertyWithConditions; 2] {
    use azul_css::{accessibility::AccessibilityCondition, dynamic_selector::{BoolCondition, DynamicSelectorVec, ModeCondition}};
    static LIGHT: &[DynamicSelector] =
        &[DynamicSelector::Accessibility(AccessibilityCondition::DifferentiateWithoutColor(BoolCondition::True))];
    static DARK: &[DynamicSelector] = &[
        DynamicSelector::Mode(ModeCondition::Dark),
        DynamicSelector::Accessibility(AccessibilityCondition::DifferentiateWithoutColor(BoolCondition::True)),
    ];
    let bar = |ink: ColorU| {
        CssProperty::box_shadow_left(StyleBoxShadow {
            offset_x: PixelValueNoPercent {
                inner: PixelValue::const_px(4),
            },
            ..box_shadow(0, 0, 0, ink, true)
        })
    };
    [
        CssPropertyWithConditions::with_conditions(bar(ColorU::rgb(0, 0, 0)), DynamicSelectorVec::from_const_slice(LIGHT)),
        CssPropertyWithConditions::with_conditions(bar(ColorU::rgb(255, 255, 255)), DynamicSelectorVec::from_const_slice(DARK)),
    ]
}

/// The focus ring for a node WITHOUT a border: a 2px halo on
/// `:focus-visible` (a spread shadow, so it follows the corner radius and
/// moves nothing), with its dark twin. The keyboard-only `outline: 2px solid var(--focus-color)`
/// of flora.css, in the one shape azul can draw it.
#[must_use]
pub(crate) fn focus_halo(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    CssPropertyWithConditions::themed_on_focus_visible(
        shadow(0, 0, 2, light, false),
        shadow(0, 0, 2, dark, false),
    )
}

/// `font-weight: bold`.
#[must_use]
pub(crate) const fn bold() -> CssPropertyWithConditions {
    weight(StyleFontWeight::BOLD)
}

/// `font-weight: 600`.
#[must_use]
pub(crate) const fn semibold() -> CssPropertyWithConditions {
    weight(StyleFontWeight::W600)
}

/// `font-weight: <w>`.
#[must_use]
pub(crate) const fn weight(w: StyleFontWeight) -> CssPropertyWithConditions {
    CssPropertyWithConditions::simple(CssProperty::font_weight(w))
}

/// `font-size: <px>px`.
#[must_use]
pub(crate) const fn font_size(px: isize) -> CssPropertyWithConditions {
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(px)))
}

/// `letter-spacing: <em>em` - flora tracks its small labels out.
#[must_use]
pub(crate) fn letter_spacing_em(em: f32) -> CssPropertyWithConditions {
    CssPropertyWithConditions::simple(CssProperty::const_letter_spacing(StyleLetterSpacing {
        inner: PixelValue::em(em),
    }))
}

// ==== R5-A: a part's base, then its skin ====

/// A widget part's declarations: its BASE - the structure, the same in every
/// theme, declared once in the widget's own file - then a theme's SKIN (its
/// paint and metrics). Base first: the structure both looks share then leads
/// both orders, and the merge (`theme_blocks`) declares it once, outside
/// every `@theme` block, so it also holds under a theme no widget knows.
///
/// For the parts of ONE list, before the merge. Stacking two parts a merge
/// already went through (a base part and a state part) is
/// `theme_blocks::stack_parts`'s job.
#[must_use]
pub(crate) fn on_base(
    base: &[CssPropertyWithConditions],
    skin: &[CssPropertyWithConditions],
) -> Vec<CssPropertyWithConditions> {
    let mut part = Vec::with_capacity(base.len() + skin.len());
    part.extend_from_slice(base);
    part.extend_from_slice(skin);
    part
}

// ==== mail widgets: a top rule ====

/// `border-top: <width>px solid`, no colour (pair it with
/// [`themed_border_top_color`]): the hairline over a footer or a button
/// row - [`border_bottom`]'s twin for the other edge.
#[must_use]
pub(crate) const fn border_top(width_px: isize) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_border_top_width(
            LayoutBorderTopWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_top_style(
            StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            },
        )),
    ]
}

// ==== cell_grid: a right rule ====

/// `border-right: <width>px solid`, no colour (pair it with
/// [`themed_border_right_color`]): [`border_left`]'s twin for the other
/// edge - a grid line between two cells, a header's divider.
#[must_use]
pub(crate) const fn border_right(width_px: isize) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::simple(CssProperty::const_border_right_width(
            LayoutBorderRightWidth::const_px(width_px),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
            StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            },
        )),
    ]
}

// ==== layout: one-property declarations ====
//
// The single structural declarations a widget's BASE parts are built from.
// timeline.rs, cell_grid.rs, dialog_kit.rs and shells/mod.rs each carried
// private copies of these; they are the shared ones now.

use azul_css::props::{
    basic::length::FloatValue,
    layout::{
        LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow, LayoutFlexShrink, LayoutHeight,
        LayoutInsetBottom, LayoutLeft, LayoutMinWidth, LayoutOverflow, LayoutPosition, LayoutTop,
        LayoutWidth,
    },
    basic::StyleFontStyle,
    property::{StyleTextTransformValue, StyleWhiteSpaceValue},
    style::{StyleLineHeight, StyleTextAlign, StyleTextTransform, StyleWhiteSpace},
};

/// An unconditional declaration - `CssPropertyWithConditions::simple`, for
/// the `static` base lists that are written as one call per property.
#[must_use]
pub(crate) const fn simple(property: CssProperty) -> CssPropertyWithConditions {
    CssPropertyWithConditions::simple(property)
}

/// `display: flex`.
#[must_use]
pub(crate) const fn display_flex() -> CssPropertyWithConditions {
    simple(CssProperty::const_display(LayoutDisplay::Flex))
}

/// `flex-direction: <direction>`.
#[must_use]
pub(crate) const fn flex_direction(direction: LayoutFlexDirection) -> CssPropertyWithConditions {
    simple(CssProperty::const_flex_direction(direction))
}

/// `flex-grow: <n>`.
#[must_use]
pub(crate) const fn grow(n: isize) -> CssPropertyWithConditions {
    simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(n)))
}

/// `flex-shrink: 0`.
#[must_use]
pub(crate) const fn no_shrink() -> CssPropertyWithConditions {
    simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    }))
}

/// `position: <position>`.
#[must_use]
pub(crate) const fn position(position: LayoutPosition) -> CssPropertyWithConditions {
    simple(CssProperty::const_position(position))
}

/// `overflow-x: hidden`.
#[must_use]
pub(crate) const fn overflow_x_hidden() -> CssPropertyWithConditions {
    simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden))
}

/// `overflow-y: hidden`.
#[must_use]
pub(crate) const fn overflow_y_hidden() -> CssPropertyWithConditions {
    simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden))
}

/// `white-space: nowrap`.
#[must_use]
pub(crate) const fn nowrap() -> CssPropertyWithConditions {
    simple(CssProperty::WhiteSpace(StyleWhiteSpaceValue::Exact(
        StyleWhiteSpace::Nowrap,
    )))
}

/// The inherited text properties at their initial values, for the root of a popup hung on a
/// control. CSS inheritance follows the DOM, not the window a popup shows in (a popover in
/// Chrome inherits from its DOM parent the same way), so a menu hung on a flora button would
/// set every row in the button's capitals, tracking and line height. The popup's skin sets
/// its own size, face and ink on top.
#[must_use]
pub(crate) const fn own_type() -> [CssPropertyWithConditions; 7] {
    [
        simple(CssProperty::TextTransform(StyleTextTransformValue::Exact(
            StyleTextTransform::None,
        ))),
        simple(CssProperty::const_letter_spacing(StyleLetterSpacing {
            inner: PixelValue::const_px(0),
        })),
        simple(CssProperty::font_weight(StyleFontWeight::NORMAL)),
        simple(CssProperty::font_style(StyleFontStyle::Normal)),
        simple(CssProperty::const_line_height(StyleLineHeight::Normal)),
        simple(CssProperty::const_text_align(StyleTextAlign::Start)),
        simple(CssProperty::WhiteSpace(StyleWhiteSpaceValue::Exact(
            StyleWhiteSpace::Normal,
        ))),
    ]
}

/// `width: <px>px`, fractional.
#[must_use]
pub(crate) fn px_width(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_width(LayoutWidth::px(px)))
}

/// `height: <px>px`, fractional.
#[must_use]
pub(crate) fn px_height(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_height(LayoutHeight::px(px)))
}

/// `min-width: <px>px`, fractional.
#[must_use]
pub(crate) fn px_min_width(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_min_width(LayoutMinWidth::px(px)))
}

/// `left: <px>px`, fractional.
#[must_use]
pub(crate) fn px_left(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_left(LayoutLeft::px(px)))
}

/// `top: <px>px`, fractional.
#[must_use]
pub(crate) fn px_top(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_top(LayoutTop::px(px)))
}

/// `bottom: <px>px`, fractional.
#[must_use]
pub(crate) fn px_bottom(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_bottom(LayoutInsetBottom::px(px)))
}

/// `padding-right: <px>px`, fractional.
#[must_use]
pub(crate) fn px_padding_right(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_padding_right(LayoutPaddingRight::px(px)))
}

/// `padding-left: <px>px`, fractional.
#[must_use]
pub(crate) fn px_padding_left(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_padding_left(LayoutPaddingLeft::px(px)))
}

/// `margin-right: <px>px`, fractional (negative pulls the next box closer).
#[must_use]
pub(crate) fn px_margin_right(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_margin_right(LayoutMarginRight::px(px)))
}

/// `margin-left: <px>px`, fractional.
#[must_use]
pub(crate) fn px_margin_left(px: f32) -> CssPropertyWithConditions {
    simple(CssProperty::const_margin_left(LayoutMarginLeft::px(px)))
}

/// The tracking `em` adds after the last glyph of a label set at `font_px`,
/// in px. The text tracks every glyph, the last one too (as Chrome does), so
/// a tracked label sits that much left of its box's centre unless its box
/// takes it back on the right (the demo's `margin-right: -tracking`).
#[must_use]
pub(crate) fn trailing_tracking_px(font_px: f32, em: f32) -> f32 {
    font_px * em
}

// ==== from style_kit: the builders that had no twin here ====

/// `border-radius` per corner: top-left, top-right, bottom-right, bottom-left.
#[must_use]
pub(crate) const fn radius_corners(
    tl: isize,
    tr: isize,
    br: isize,
    bl: isize,
) -> [CssPropertyWithConditions; 4] {
    [
        simple(CssProperty::const_border_top_left_radius(
            StyleBorderTopLeftRadius::const_px(tl),
        )),
        simple(CssProperty::const_border_top_right_radius(
            StyleBorderTopRightRadius::const_px(tr),
        )),
        simple(CssProperty::const_border_bottom_right_radius(
            StyleBorderBottomRightRadius::const_px(br),
        )),
        simple(CssProperty::const_border_bottom_left_radius(
            StyleBorderBottomLeftRadius::const_px(bl),
        )),
    ]
}

/// `width: 100%; height: 100%` - a part that fills its box. Not a paint:
/// a background is [`fill`].
#[must_use]
pub(crate) fn fill_box() -> [CssPropertyWithConditions; 2] {
    [
        simple(CssProperty::const_width(LayoutWidth::Px(PixelValue::percent(100.0)))),
        simple(CssProperty::const_height(LayoutHeight::Px(PixelValue::percent(100.0)))),
    ]
}

/// Which edges [`themed_border`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per box edge, as CSS names them
pub(crate) struct Edges {
    pub(crate) top: bool,
    pub(crate) right: bool,
    pub(crate) bottom: bool,
    pub(crate) left: bool,
}

impl Edges {
    /// All four edges.
    pub(crate) const ALL: Self = Self {
        top: true,
        right: true,
        bottom: true,
        left: true,
    };
    /// The bottom edge only (a rule under a heading).
    pub(crate) const BOTTOM: Self = Self {
        top: false,
        right: false,
        bottom: true,
        left: false,
    };
    /// The top edge only (a rule over a footer).
    pub(crate) const TOP: Self = Self {
        top: true,
        right: false,
        bottom: false,
        left: false,
    };
}

/// A solid border of `width` px on `edges`, colour included: per edge its
/// width, its style, the light colour and - right after it - the colour's
/// dark twin. Without a colour it is [`border`] (+ [`themed_border_color`]).
#[must_use]
pub(crate) fn themed_border(
    edges: Edges,
    width: isize,
    light: ColorU,
    dark: ColorU,
) -> Vec<CssPropertyWithConditions> {
    type P = CssPropertyWithConditions;
    let solid = BorderStyle::Solid;
    let mut v = Vec::with_capacity(16);
    if edges.top {
        v.push(P::simple(CssProperty::const_border_top_width(
            LayoutBorderTopWidth::const_px(width),
        )));
        v.push(P::simple(CssProperty::const_border_top_style(StyleBorderTopStyle {
            inner: solid,
        })));
        v.push(P::simple(CssProperty::const_border_top_color(StyleBorderTopColor {
            inner: light,
        })));
        v.push(P::dark_mode(CssProperty::const_border_top_color(StyleBorderTopColor {
            inner: dark,
        })));
    }
    if edges.right {
        v.push(P::simple(CssProperty::const_border_right_width(
            LayoutBorderRightWidth::const_px(width),
        )));
        v.push(P::simple(CssProperty::const_border_right_style(
            StyleBorderRightStyle { inner: solid },
        )));
        v.push(P::simple(CssProperty::const_border_right_color(
            StyleBorderRightColor { inner: light },
        )));
        v.push(P::dark_mode(CssProperty::const_border_right_color(
            StyleBorderRightColor { inner: dark },
        )));
    }
    if edges.bottom {
        v.push(P::simple(CssProperty::const_border_bottom_width(
            LayoutBorderBottomWidth::const_px(width),
        )));
        v.push(P::simple(CssProperty::const_border_bottom_style(
            StyleBorderBottomStyle { inner: solid },
        )));
        v.push(P::simple(CssProperty::const_border_bottom_color(
            StyleBorderBottomColor { inner: light },
        )));
        v.push(P::dark_mode(CssProperty::const_border_bottom_color(
            StyleBorderBottomColor { inner: dark },
        )));
    }
    if edges.left {
        v.push(P::simple(CssProperty::const_border_left_width(
            LayoutBorderLeftWidth::const_px(width),
        )));
        v.push(P::simple(CssProperty::const_border_left_style(StyleBorderLeftStyle {
            inner: solid,
        })));
        v.push(P::simple(CssProperty::const_border_left_color(StyleBorderLeftColor {
            inner: light,
        })));
        v.push(P::dark_mode(CssProperty::const_border_left_color(
            StyleBorderLeftColor { inner: dark },
        )));
    }
    v
}

/// The width in px of the border [`ring_slot`] reserves.
pub(crate) const RING_SLOT_PX: isize = 1;

/// A border of [`RING_SLOT_PX`] that is invisible at rest in both modes: the box a
/// [`focus_ring`] colours in, so the ring costs no layout when it appears.
#[must_use]
pub(crate) fn ring_slot() -> Vec<CssPropertyWithConditions> {
    themed_border(Edges::ALL, RING_SLOT_PX, ColorU::TRANSPARENT, ColorU::TRANSPARENT)
}

/// An inset shadow along the top edge (a sunken well), light then dark. In
/// the TOP slot, so it adds to a resting [`themed_shadow`] (bottom slot).
#[must_use]
pub(crate) fn themed_inset_shadow(
    offset_y: isize,
    blur: isize,
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::simple(CssProperty::box_shadow_top(box_shadow(
            offset_y, blur, 0, light, true,
        ))),
        CssPropertyWithConditions::dark_mode(CssProperty::box_shadow_top(box_shadow(
            offset_y, blur, 0, dark, true,
        ))),
    ]
}

/// [`focus_halo_inset`] in the LEFT shadow slot: the focus ring of an item
/// in a joined bar (a pagination button, a segment) whose inner items share
/// their side borders, so a border ring would miss an edge. In its own slot
/// it ADDS to a resting [`themed_shadow`] / [`themed_inset_shadow`] instead
/// of replacing it.
#[must_use]
pub(crate) fn focus_halo_inset_stacked(
    light: ColorU,
    dark: ColorU,
) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::on_focus_visible(CssProperty::box_shadow_left(box_shadow(
            0, 0, 2, light, true,
        ))),
        CssPropertyWithConditions::dark_on_focus_visible(CssProperty::box_shadow_left(
            box_shadow(0, 0, 2, dark, true),
        )),
    ]
}

/// [`focus_halo`] in the LEFT shadow slot: the focus ring of a bare glyph
/// button (a "x" with no box of its own to ring and no border to colour),
/// a 2px halo just outside its box on `:focus-visible`, declared for the
/// state only.
/// In its own slot it ADDS to a resting shadow instead of replacing it.
#[must_use]
pub(crate) fn focus_halo_stacked(light: ColorU, dark: ColorU) -> [CssPropertyWithConditions; 2] {
    [
        CssPropertyWithConditions::on_focus_visible(CssProperty::box_shadow_left(box_shadow(
            0, 0, 2, light, false,
        ))),
        CssPropertyWithConditions::dark_on_focus_visible(CssProperty::box_shadow_left(
            box_shadow(0, 0, 2, dark, false),
        )),
    ]
}

/// A two-stop vertical gradient face (`linear-gradient(top, bottom)`), one
/// layer for [`layers`] / [`themed_layers`].
#[must_use]
pub(crate) fn face(top: ColorU, bottom: ColorU) -> StyleBackgroundContent {
    StyleBackgroundContent::LinearGradient(LinearGradient {
        direction: Direction::FromTo(DirectionCorners {
            dir_from: DirectionCorner::Top,
            dir_to: DirectionCorner::Bottom,
        }),
        extend_mode: ExtendMode::Clamp,
        stops: NormalizedLinearColorStopVec::from_vec(alloc::vec![
            NormalizedLinearColorStop::new(PercentageValue::const_new(0), top),
            NormalizedLinearColorStop::new(PercentageValue::const_new(100), bottom),
        ]),
    })
}

/// Appends `items` to `v` - `Vec::extend` for the fixed-size pairs above.
pub(crate) fn push<const N: usize>(v: &mut Vec<CssPropertyWithConditions>, items: [CssPropertyWithConditions; N]) {
    v.extend(items);
}

// ==== state fades: a control's face fades between pointer states (ANIM8) ====

/// The pointer-state fade a control declares: the `props` it names (CSS
/// names: `background`, `border-top-color`, ...) tween over `ms` (ease-out)
/// when the pointer enters or leaves (`:hover`) and when a press ends - and a
/// PRESS shows at once: `:active` declares the same list at 0 ms, and the
/// after-change style governs (`LayoutWindow::seed_state_change_transitions`,
/// the engine half). That is how a native button reacts: it lights up under
/// the pointer, darkens the instant it is pressed, and eases back.
///
/// Push it with the control's state declarations; a disabled control (no
/// states) and a link (an underline - discrete, nothing to fade) need none.
#[must_use]
pub(crate) fn state_fade(props: &[&'static str], ms: u32) -> [CssPropertyWithConditions; 2] {
    use azul_css::{
        props::{
            basic::{
                animation::{
                    AnimationIterationCount, AnimationTiming, StyleAnimation, StyleAnimationVec,
                },
                time::CssDuration,
            },
            property::StyleAnimationVecValue,
        },
        AzString,
    };
    let list = |duration: u32| {
        CssProperty::Animation(StyleAnimationVecValue::Exact(StyleAnimationVec::from_vec(
            props
                .iter()
                .map(|name| StyleAnimation {
                    name: AzString::from_const_str(name),
                    duration: CssDuration::from_millis(duration),
                    delay: CssDuration::from_millis(0),
                    iterations: AnimationIterationCount::Count(1),
                    timing: AnimationTiming::EaseOut,
                    clip: true,
                })
                .collect(),
        )))
    };
    [
        CssPropertyWithConditions::simple(list(ms)),
        CssPropertyWithConditions::on_active(list(0)),
    ]
}

// ==== a label that does not fade with its face ====

/// The ink of a command's label, for the one step it makes when its face changes.
///
/// It is what the ink is on a face of the command's own kind: a paper (or a metal-edged command) wears
/// dark ink on a light face, a stone wears light ink on a dark one. The rule is shared by the themes:
/// [`fade_switching_the_label`] builds the table, each theme gives its numbers ([`LabelHold`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LabelInk {
    /// Dark ink on a light face.
    Dark,
    /// Light ink on a dark face.
    Light,
}

/// The ink of a command's label in the light mode and in the dark mode.
///
/// Most kinds wear the same ink in both (a stone's white, the black of a yellow face); a command on the
/// neutral surface wears dark ink on its light face and light ink on its night face, and a table that is
/// right for one is wrong for the other (a night face is the darkest a label is ever held on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LabelInks {
    /// The ink in the light mode.
    pub(crate) light_mode: LabelInk,
    /// The ink in the dark mode.
    pub(crate) dark_mode: LabelInk,
}

impl LabelInks {
    /// The same ink in both modes.
    #[must_use]
    pub(crate) const fn same(ink: LabelInk) -> Self {
        Self {
            light_mode: ink,
            dark_mode: ink,
        }
    }

    /// `light_mode` ink by day, `dark_mode` ink by night.
    #[must_use]
    pub(crate) const fn themed(light_mode: LabelInk, dark_mode: LabelInk) -> Self {
        Self {
            light_mode,
            dark_mode,
        }
    }
}

/// How far into the time of its face's change a label holds its old colour, per ink, in permille.
///
/// A rebuild reads the transitions from the node it REPLACES (`begin_reconciliation`), so the table of
/// the old kind is the one in force when a button changes kind. The label must not fade with the face
/// - dark to light ink under a face that goes light to dark crosses it at one frame, where the ink IS the
/// colour of the face (1.08:1 in flora's paper to stone) - and must not snap at the first frame either (a
/// white label on a face that is still cream). It holds its old colour and takes the new one at once where
/// the old ink and the new one read equally well on the face as it is by then: a DARK label that becomes
/// light is held until the face has gone most of its way (the face has to be dark before white can be
/// read), a LIGHT one that becomes dark only a short while (the face lightens, and white loses its
/// contrast first). The number is one per OLD ink, whatever the face becomes: it has to serve every kind
/// the node can change to (the faces a LIGHT label can be held on run from a mid blue to the night's
/// near-black, and the nearer to black the later the step: black ink reads from a tenth of luminance up).
/// Each theme measures its own faces and curve:
/// `layout/tests/a_buttons_label_never_loses_its_contrast_while_its_face_changes.rs` holds every frame
/// of every change, kind to kind, light and dark, to 3:1.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LabelHold {
    /// The share of a DARK label (that becomes light), permille of its face's time.
    pub(crate) dark: u32,
    /// The share of a LIGHT label (that becomes dark), permille of its face's time.
    pub(crate) light: u32,
}

impl LabelHold {
    /// The share for `ink`.
    #[must_use]
    pub(crate) const fn permille(self, ink: LabelInk) -> u32 {
        match ink {
            LabelInk::Dark => self.dark,
            LabelInk::Light => self.light,
        }
    }
}

/// The curve of the label's step, `cubic-bezier(1, 0, 1, 0)`: a transition has no duration of zero, so the
/// step takes one millisecond, and this curve keeps the old colour for nearly all of it (a tenth of the way
/// at nine tenths of the time, the new colour only in the last hundredth): a frame that falls inside it
/// shows the old colour or the new one, not a grey between two inks.
pub(crate) const LABEL_STEP: azul_css::props::basic::animation::AnimationTiming =
    azul_css::props::basic::animation::AnimationTiming::CubicBezier(
        azul_css::props::basic::animation::AnimationTimingBezier {
            x1: 1000,
            y1: 0,
            x2: 1000,
            y2: 0,
        },
    );

/// A face's fade over `ms` whose LABEL changes colour with it: the `tweens` move the face, the label steps.
///
/// The label's `color` is not faded with the face: it has an entry of its own that holds the old colour for
/// `hold`'s share of the face's time and then takes the new one at once. A `color` among `tweens` is
/// dropped: the label has one entry, here. `pressed_ms` is the face's time while the control is pressed
/// (the label's step with it, in the same proportion). The table is the one of `inks.light_mode` by day;
/// where the ink is another by night it has a night twin.
#[must_use]
pub(crate) fn fade_switching_the_label(
    tweens: &[(&'static str, azul_css::props::basic::animation::AnimationTiming)],
    ms: u32,
    pressed_ms: u32,
    inks: LabelInks,
    hold: LabelHold,
) -> Vec<CssPropertyWithConditions> {
    use azul_css::{
        props::{
            basic::{
                animation::{AnimationIterationCount, StyleAnimation, StyleAnimationVec},
                time::CssDuration,
            },
            property::StyleAnimationVecValue,
        },
        AzString,
    };
    let list = |duration: u32, ink: LabelInk| {
        let mut entries: Vec<StyleAnimation> = tweens
            .iter()
            .filter(|&&(name, _)| name != "color")
            .map(|&(name, timing)| StyleAnimation {
                name: AzString::from_const_str(name),
                duration: CssDuration::from_millis(duration),
                delay: CssDuration::from_millis(0),
                iterations: AnimationIterationCount::Count(1),
                timing,
                clip: true,
            })
            .collect();
        // The step: a transition of one millisecond that starts when the label's time has come.
        entries.push(StyleAnimation {
            name: AzString::from_const_str("color"),
            duration: CssDuration::from_millis(1),
            delay: CssDuration::from_millis(duration * hold.permille(ink) / 1000),
            iterations: AnimationIterationCount::Count(1),
            timing: LABEL_STEP,
            clip: true,
        });
        CssProperty::Animation(StyleAnimationVecValue::Exact(StyleAnimationVec::from_vec(entries)))
    };
    let mut table = vec![CssPropertyWithConditions::simple(list(ms, inks.light_mode))];
    if inks.dark_mode != inks.light_mode {
        table.push(CssPropertyWithConditions::dark_mode(list(ms, inks.dark_mode)));
    }
    // A press last: it wins in either mode (a dark twin matches in every pseudo-state).
    table.push(CssPropertyWithConditions::on_active(list(pressed_ms, inks.light_mode)));
    if inks.dark_mode != inks.light_mode {
        table.push(CssPropertyWithConditions::dark_on_active(list(pressed_ms, inks.dark_mode)));
    }
    table
}

/// What a button's face is made of: the properties [`state_fade`] tweens for
/// flat's Button and its toolbar keys (the fill and the four border colours;
/// flora's commands name their shadows too - `flora::FLORA_FACE`,
/// `flora::LIT_FACE`).
pub(crate) static BUTTON_FACE: &[&str] = &[
    "background",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
];

/// How long a button's face takes to follow the pointer.
pub(crate) const BUTTON_FADE_MS: u32 = 120;

/// The least a tappable control is, in each direction, on Android (Material's touch target, 48 dp)
/// and on iOS (Apple's, 44 pt). A desktop button is 29 px tall (6 px of padding round a 14 px line):
/// the zoom buttons of `AzMaps` measured 41 x 29 dp on the Android emulator, which a finger misses.
pub(crate) const ANDROID_TOUCH_TARGET: isize = 48;
/// See [`ANDROID_TOUCH_TARGET`].
pub(crate) const IOS_TOUCH_TARGET: isize = 44;

/// `min-width` and `min-height` of a touch target, for Android and iOS only: nothing on a desktop,
/// where a pointer is as precise as a pixel. The floor of the controls a finger presses (a button);
/// a control that owns its whole style (a ribbon's key) does not take it.
#[must_use]
pub(crate) fn touch_target_floor() -> [CssPropertyWithConditions; 4] {
    let on = |os: OsCondition| DynamicSelector::Os(os);
    [
        CssPropertyWithConditions::with_condition(
            CssProperty::const_min_width(LayoutMinWidth::const_px(ANDROID_TOUCH_TARGET)),
            on(OsCondition::Android),
        ),
        CssPropertyWithConditions::with_condition(
            CssProperty::const_min_height(LayoutMinHeight::const_px(ANDROID_TOUCH_TARGET)),
            on(OsCondition::Android),
        ),
        CssPropertyWithConditions::with_condition(
            CssProperty::const_min_width(LayoutMinWidth::const_px(IOS_TOUCH_TARGET)),
            on(OsCondition::IOS),
        ),
        CssPropertyWithConditions::with_condition(
            CssProperty::const_min_height(LayoutMinHeight::const_px(IOS_TOUCH_TARGET)),
            on(OsCondition::IOS),
        ),
    ]
}

/// `min-width` alone of a touch target, for Android and iOS only: a column of cells a finger presses is as wide as the floor whatever a
/// cell holds (the weekday names over the day cells of a calendar).
#[must_use]
pub(crate) fn touch_target_floor_across() -> [CssPropertyWithConditions; 2] {
    let on = |os: OsCondition| DynamicSelector::Os(os);
    [
        CssPropertyWithConditions::with_condition(
            CssProperty::const_min_width(LayoutMinWidth::const_px(ANDROID_TOUCH_TARGET)),
            on(OsCondition::Android),
        ),
        CssPropertyWithConditions::with_condition(
            CssProperty::const_min_width(LayoutMinWidth::const_px(IOS_TOUCH_TARGET)),
            on(OsCondition::IOS),
        ),
    ]
}

/// A `line-height` as tall as the floor, for Android and iOS only: the number of a cell that [`touch_target_floor`] made as tall as the floor
/// stays in its middle (its line box is the cell).
#[must_use]
pub(crate) fn touch_target_line_height() -> [CssPropertyWithConditions; 2] {
    let line = |px: isize| {
        CssProperty::const_line_height(StyleLineHeight::Length(PixelValue::const_px(px)))
    };
    [
        CssPropertyWithConditions::with_condition(line(ANDROID_TOUCH_TARGET), DynamicSelector::Os(OsCondition::Android)),
        CssPropertyWithConditions::with_condition(line(IOS_TOUCH_TARGET), DynamicSelector::Os(OsCondition::IOS)),
    ]
}

// ==== shadow slots, by name (FLORA11) ====

/// The four box-shadow slots a node keeps (`-azul-box-shadow-left/right/top/
/// bottom`), named by what a stone puts in them. The display list paints a
/// node's DISTINCT shadows in slot order - left, right, top, bottom - the
/// outset ones under the background and the inset ones over it, so a later
/// slot lies ON an earlier one: flora's double focus ring is the accent ring
/// in `Left` under the gap ring in `Bottom` (`getters::get_box_shadows`,
/// `display_list::paint_box_decorations`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShadowSlot {
    /// Painted first: a focus ring's outer band, a metal rim.
    Left,
    /// A raised face's lower shade (`inset 0 -2px 3px`).
    Right,
    /// A raised face's lit lip, a well's near-lip shadow (insets).
    Top,
    /// Painted last: the cast shadow, a hover glow, a focus ring's gap.
    Bottom,
}

/// `<slot>: 0 <offset_y>px <blur>px <spread>px <color> [inset]`.
#[must_use]
pub(crate) fn shadow_in(
    slot: ShadowSlot,
    offset_y: isize,
    blur: isize,
    spread: isize,
    color: ColorU,
    inset: bool,
) -> CssProperty {
    let s = box_shadow(offset_y, blur, spread, color, inset);
    match slot {
        ShadowSlot::Left => CssProperty::box_shadow_left(s),
        ShadowSlot::Right => CssProperty::box_shadow_right(s),
        ShadowSlot::Top => CssProperty::box_shadow_top(s),
        ShadowSlot::Bottom => CssProperty::box_shadow_bottom(s),
    }
}

/// `<slot>: none` - a state that takes a resting shadow away (a pressed
/// face has no lip and casts nothing).
#[must_use]
pub(crate) const fn no_shadow_in(slot: ShadowSlot) -> CssProperty {
    use azul_css::css::CssPropertyValue;
    match slot {
        ShadowSlot::Left => CssProperty::BoxShadowLeft(CssPropertyValue::None),
        ShadowSlot::Right => CssProperty::BoxShadowRight(CssPropertyValue::None),
        ShadowSlot::Top => CssProperty::BoxShadowTop(CssPropertyValue::None),
        ShadowSlot::Bottom => CssProperty::BoxShadowBottom(CssPropertyValue::None),
    }
}

// ==== class lists ====

/// One class list: `names`, in order (the widgets that build a node's
/// classes from static names - the chart, the timeline).
#[must_use]
pub(crate) fn classes(names: &[&'static str]) -> azul_core::dom::IdOrClassVec {
    azul_core::dom::IdOrClassVec::from_vec(
        names
            .iter()
            .map(|n| azul_core::dom::IdOrClass::Class(azul_css::AzString::from_const_str(n)))
            .collect(),
    )
}

#[cfg(test)]
#[path = "decl_test.rs"]
mod decl_test;
