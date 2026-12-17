//! Generates a renderer-agnostic display list from a laid-out tree.
//!
//! This module is the bridge between the layout solver and the compositor/renderer.
//! Key types:
//! - [`DisplayList`] — flat, paint-order-sorted list of drawing commands
//! - [`DisplayListItem`] — a single drawing primitive or state-management command
//! - [`DisplayListBuilder`] — internal builder that accumulates items during generation
//!
//! Entry points:
//! - [`generate_display_list`] — converts a laid-out [`LayoutTree`] into a [`DisplayList`]
//! - [`paginate_display_list_with_slicer_and_breaks`] — slices a display list into pages
//!
//! Coordinates are in **absolute window-logical pixels** ([`WindowLogicalRect`]).
//! `HiDPI` scaling and scroll-offset conversion happen in the compositor.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use azul_core::{
    dom::{DomId, FormattingContext, NodeId, NodeType, ScrollbarOrientation},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    gpu::GpuValueCache,
    hit_test::{CursorType, ScrollPosition, TAG_TYPE_CURSOR, TAG_TYPE_DOM_NODE},
    resources::{
        ColorKey, IdNamespace, ImageRef, ImageRefHash, OpacityKey, RendererResources, TransformKey,
    },
    selection::{Selection, SelectionRange, TextSelection},
    styled_dom::StyledDom,
    transform::ComputedTransform3D,
    ui_solver::GlyphInstance,
};
use azul_css::{
    css::CssPropertyValue,
    hash::GetHash,
    props::{
        basic::{ColorU, FontRef, PixelValue},
        layout::{LayoutDisplay, LayoutOverflow, LayoutPosition},
        property::{CssProperty, CssPropertyType},
        style::{
            background::{ConicGradient, ExtendMode, LinearGradient, RadialGradient},
            border_radius::StyleBorderRadius,
            box_shadow::{BoxShadowClipMode, StyleBoxShadow},
            effects::StyleMixBlendMode,
            filter::{StyleFilter, StyleFilterVec},
            BorderStyle, LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
            LayoutBorderTopWidth, StyleBorderBottomColor, StyleBorderBottomStyle,
            StyleBorderLeftColor, StyleBorderLeftStyle, StyleBorderRightColor,
            StyleBorderRightStyle, StyleBorderTopColor, StyleBorderTopStyle,
        },
    },
    AzString, LayoutDebugMessage,
};

#[cfg(feature = "text_layout")]
use crate::text3;
#[cfg(feature = "text_layout")]
use crate::text3::cache::{
    DecorationColor, DecorationLine, InlineShape, LineKind, LineOffset, LinePaint, LineStand,
    DecorationStyle, LineThickness, PositionedItem, UnderlineBase,
};
use crate::{
    debug_info,
    font_traits::{
        FontHash, FontLoaderTrait, ImageSource, InlineContent, ParsedFontTrait, ShapedItem,
        UnifiedLayout,
    },
    solver3::{
        getters::{
            get_background_color, get_background_contents, get_border_info, get_border_radius,
            get_break_after, get_break_before, get_caret_style, get_overflow_clip_margin_property,
            get_overflow_x, get_overflow_y, get_scrollbar_gutter_property,
            get_scrollbar_info_from_layout, get_scrollbar_style, get_selection_style,
            get_style_border_radius, get_visibility, get_z_index, is_forced_page_break, BorderInfo,
            CaretStyle, ComputedScrollbarStyle, SelectionStyle,
        },
        layout_tree::{LayoutNode, LayoutNodeHot, LayoutNodeId, LayoutNodeWarm, LayoutTree},
        positioning::get_position_type,
        scrollbar::{compute_scrollbar_geometry_with_button_size, ScrollbarRequirements},
        LayoutContext, LayoutError, Result,
    },
};

// One node's background and border painted again into a list that is kept (a `:hover` colour).
pub(crate) mod node_patch;

/// Fill the unknown grid lines of a table: linear interpolation between
/// the known ones, the nearest known one past either end (0 without any).
#[allow(clippy::cast_precision_loss)] // grid line indices are small
fn fill_grid_lines(lines: &[Option<f32>]) -> Vec<f32> {
    let known: Vec<(usize, f32)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .collect();
    (0..lines.len())
        .map(|i| {
            if let Some(v) = lines[i] {
                return v;
            }
            let before = known.iter().rev().find(|(k, _)| *k < i);
            let after = known.iter().find(|(k, _)| *k > i);
            match (before, after) {
                (Some(&(a, va)), Some(&(b, vb))) => {
                    (vb - va).mul_add((i - a) as f32 / (b - a) as f32, va)
                }
                (Some(&(_, v)), None) | (None, Some(&(_, v))) => v,
                (None, None) => 0.0,
            }
        })
        .collect()
}

/// Two winners of collapsed grid edges paint the same (one strip for both).
#[allow(clippy::float_cmp)] // the same resolved width, not a computed one
fn same_collapsed_border(
    a: &crate::solver3::fc::BorderInfo,
    b: &crate::solver3::fc::BorderInfo,
) -> bool {
    a.width == b.width && a.style == b.style && a.color == b.color
}

/// `rect` shrunk by `edges` on every side (a box's padding box from its
/// border box, its content box from its padding box), never below empty.
fn inset_rect(rect: LogicalRect, edges: &crate::solver3::geometry::EdgeSizes) -> LogicalRect {
    LogicalRect::new(
        LogicalPosition::new(rect.origin.x + edges.left, rect.origin.y + edges.top),
        LogicalSize::new(
            (rect.size.width - edges.left - edges.right).max(0.0),
            (rect.size.height - edges.top - edges.bottom).max(0.0),
        ),
    )
}

/// The corner radii of a box inset by `edges` - the inner curve (CSS
/// Backgrounds 3 s5.2: the outer radius minus the widths beside the corner,
/// never below 0; one radius per corner, so the larger width).
fn inset_radius(radius: BorderRadius, edges: &crate::solver3::geometry::EdgeSizes) -> BorderRadius {
    let inner = |r: f32, a: f32, b: f32| (r - a.max(b)).max(0.0);
    BorderRadius {
        top_left: inner(radius.top_left, edges.top, edges.left),
        top_right: inner(radius.top_right, edges.top, edges.right),
        bottom_left: inner(radius.bottom_left, edges.bottom, edges.left),
        bottom_right: inner(radius.bottom_right, edges.bottom, edges.right),
    }
}

/// At most this many tiles of one background layer: a hairline tile over a
/// window would be thousands of items.
const MAX_BACKGROUND_TILES: i64 = 1024;

/// The tiles of a background layer whose image fills `tile`, repeated per
/// `repeat` over `area` (CSS Backgrounds 3 s3.4 `background-repeat`): `tile`
/// itself plus every whole step of its size - left and right, up and down,
/// as `repeat` allows - that overlaps `area`. Past
/// [`MAX_BACKGROUND_TILES`] (or for a tile with no area) only `tile` itself.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // bounded tile counts
pub(crate) fn background_tiles(
    tile: LogicalRect,
    area: LogicalRect,
    repeat: azul_css::props::style::StyleBackgroundRepeat,
) -> Vec<LogicalRect> {
    use azul_css::props::style::StyleBackgroundRepeat;

    let (w, h) = (tile.size.width, tile.size.height);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return vec![tile];
    }
    let (repeat_x, repeat_y) = match repeat {
        StyleBackgroundRepeat::NoRepeat => (false, false),
        StyleBackgroundRepeat::PatternRepeat => (true, true),
        StyleBackgroundRepeat::RepeatX => (true, false),
        StyleBackgroundRepeat::RepeatY => (false, true),
    };
    // The whole steps from the tile's own position that reach `lo..hi`.
    let steps = |on: bool, origin: f32, size: f32, lo: f32, hi: f32| -> (i64, i64) {
        if !on {
            return (0, 0);
        }
        let first = ((lo - origin) / size).floor();
        let last = ((hi - origin) / size).ceil() - 1.0;
        if !(first.is_finite() && last.is_finite()) || last < first {
            return (0, 0);
        }
        (first as i64, last as i64)
    };
    let (x0, x1) = steps(
        repeat_x,
        tile.origin.x,
        w,
        area.origin.x,
        area.origin.x + area.size.width,
    );
    let (y0, y1) = steps(
        repeat_y,
        tile.origin.y,
        h,
        area.origin.y,
        area.origin.y + area.size.height,
    );
    let count = (x1.saturating_sub(x0).saturating_add(1))
        .saturating_mul(y1.saturating_sub(y0).saturating_add(1));
    if count > MAX_BACKGROUND_TILES {
        return vec![tile];
    }
    let mut tiles = Vec::with_capacity(count.max(0) as usize);
    for j in y0..=y1 {
        for i in x0..=x1 {
            tiles.push(LogicalRect::new(
                LogicalPosition::new(
                    (i as f32).mul_add(w, tile.origin.x),
                    (j as f32).mul_add(h, tile.origin.y),
                ),
                tile.size,
            ));
        }
    }
    tiles
}

/// Where one tile of a background image goes (CSS Backgrounds 3 s3.6 and
/// s3.9): sized by `size` - the image's `intrinsic` size when none is given
/// (the positioning area's for an image without one, a gradient), `contain`
/// / `cover` scaled to fit inside / cover the area with the image's
/// proportions, lengths and percentages of the area - and placed in
/// `positioning` (the padding box) by `position`, a percentage aligning that
/// point of the tile with the same point of the area. `None` when the tile
/// has no area: the layer is not drawn.
#[must_use]
pub(crate) fn background_tile(
    positioning: LogicalRect,
    intrinsic: Option<LogicalSize>,
    size: Option<azul_css::props::style::StyleBackgroundSize>,
    position: Option<azul_css::props::style::StyleBackgroundPosition>,
) -> Option<LogicalRect> {
    use azul_css::props::{
        basic::pixel::DEFAULT_FONT_SIZE,
        style::{
            BackgroundPositionHorizontal, BackgroundPositionVertical, StyleBackgroundSize,
        },
    };

    let area = positioning.size;
    let intrinsic = intrinsic.filter(|s| s.width > 0.0 && s.height > 0.0);
    let width = |v: PixelValue| v.to_pixels_internal(area.width, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE);
    let height =
        |v: PixelValue| v.to_pixels_internal(area.height, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE);
    let tile = match (size, intrinsic) {
        (Some(StyleBackgroundSize::ExactSize(exact)), _) => {
            LogicalSize::new(width(exact.width), height(exact.height))
        }
        // `auto` on one axis keeps the image's proportions from the other;
        // an image without proportions (a gradient) fills the area there.
        (Some(StyleBackgroundSize::AutoHeight(w)), own) => {
            let w = width(w);
            LogicalSize::new(w, own.map_or(area.height, |own| w * own.height / own.width))
        }
        (Some(StyleBackgroundSize::AutoWidth(h)), own) => {
            let h = height(h);
            LogicalSize::new(own.map_or(area.width, |own| h * own.width / own.height), h)
        }
        (Some(StyleBackgroundSize::Contain | StyleBackgroundSize::Cover), Some(own)) => {
            let fit_x = area.width / own.width;
            let fit_y = area.height / own.height;
            let scale = if matches!(size, Some(StyleBackgroundSize::Cover)) {
                fit_x.max(fit_y)
            } else {
                fit_x.min(fit_y)
            };
            LogicalSize::new(own.width * scale, own.height * scale)
        }
        (_, Some(own)) => own,
        (_, None) => area,
    };
    if !(tile.width.is_finite() && tile.height.is_finite())
        || tile.width <= 0.0
        || tile.height <= 0.0
    {
        return None;
    }
    // A percentage `p` puts the tile's point at `p` on the area's point at
    // `p`: an offset of `p * (area - tile)`. A length is the offset itself.
    let offset = |value: PixelValue, free: f32| {
        value.to_percent().map_or_else(
            || value.to_pixels_internal(0.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE),
            |p| p.get() * free,
        )
    };
    let free_x = area.width - tile.width;
    let free_y = area.height - tile.height;
    let (x, y) = match position {
        None => (0.0, 0.0),
        Some(pos) => (
            match pos.horizontal {
                BackgroundPositionHorizontal::Left => 0.0,
                BackgroundPositionHorizontal::Center => free_x * 0.5,
                BackgroundPositionHorizontal::Right => free_x,
                BackgroundPositionHorizontal::Exact(v) => offset(v, free_x),
            },
            match pos.vertical {
                BackgroundPositionVertical::Top => 0.0,
                BackgroundPositionVertical::Center => free_y * 0.5,
                BackgroundPositionVertical::Bottom => free_y,
                BackgroundPositionVertical::Exact(v) => offset(v, free_y),
            },
        ),
    };
    if !(x.is_finite() && y.is_finite()) {
        return None;
    }
    Some(LogicalRect::new(
        LogicalPosition::new(positioning.origin.x + x, positioning.origin.y + y),
        tile,
    ))
}

/// The declared `background-size`, `-position` and `-repeat` lists of a
/// box with image or gradient layers, and each image layer's own size,
/// read once per box for all of its layers.
pub(crate) struct BackgroundPlacement {
    /// `background-size`, one per layer in layer order (empty: none declared).
    sizes: Vec<azul_css::props::style::StyleBackgroundSize>,
    /// `background-position`, one per layer in layer order (empty: none declared).
    positions: Vec<azul_css::props::style::StyleBackgroundPosition>,
    /// `background-repeat`, one per layer in layer order (empty: `repeat`).
    repeats: Vec<azul_css::props::style::StyleBackgroundRepeat>,
    /// Each layer's intrinsic size: an image's pixels as CSS px, `None` for
    /// a colour, a gradient and a callback image (which is drawn at the size
    /// it is asked for).
    intrinsic: Vec<Option<LogicalSize>>,
}

impl BackgroundPlacement {
    /// The placement lists of `node_id`, `None` when all of `layers` are
    /// colours.
    pub(crate) fn of(
        styled_dom: &StyledDom,
        node_id: NodeId,
        node_state: &azul_core::styled_dom::StyledNodeState,
        layers: &[azul_css::props::style::StyleBackgroundContent],
        image_cache: &azul_core::resources::ImageCache,
    ) -> Option<Self> {
        use azul_css::props::style::StyleBackgroundContent;

        let placed = |l: &StyleBackgroundContent| {
            !matches!(
                l,
                StyleBackgroundContent::Color(_) | StyleBackgroundContent::SystemColor(_)
            )
        };
        if !layers.iter().any(placed) {
            return None;
        }
        let intrinsic = layers
            .iter()
            .map(|l| match l {
                StyleBackgroundContent::Image(id) => image_cache
                    .get_css_image_id(id)
                    .filter(|image| !image.is_callback())
                    .map(ImageRef::get_size)
                    .filter(|s| s.width > 0.0 && s.height > 0.0),
                _ => None,
            })
            .collect();
        Some(Self {
            sizes: super::getters::get_background_sizes(styled_dom, node_id, node_state),
            positions: super::getters::get_background_positions(styled_dom, node_id, node_state),
            repeats: super::getters::get_background_repeats(styled_dom, node_id, node_state),
            intrinsic,
        })
    }

    /// The first tile of layer `i` of `layers` placed in `positioning` and
    /// how it repeats; `None` to draw the layer over its painting area as one
    /// item. That is a colour, and an image without an intrinsic size (a
    /// gradient, a material) for which no size and no position is declared:
    /// filling the area keeps such a layer one seamless item.
    pub(crate) fn tile(
        &self,
        positioning: LogicalRect,
        layer: &azul_css::props::style::StyleBackgroundContent,
        i: usize,
        layers: usize,
    ) -> Option<(LogicalRect, azul_css::props::style::StyleBackgroundRepeat)> {
        use azul_css::props::style::{StyleBackgroundContent, StyleBackgroundRepeat};

        if matches!(
            layer,
            StyleBackgroundContent::Color(_) | StyleBackgroundContent::SystemColor(_)
        ) {
            return None;
        }
        let size = layer_value(&self.sizes, layers, i);
        let position = layer_value(&self.positions, layers, i);
        let intrinsic = self.intrinsic.get(i).copied().flatten();
        if intrinsic.is_none() && size.is_none() && position.is_none() {
            return None;
        }
        let repeat =
            layer_value(&self.repeats, layers, i).unwrap_or(StyleBackgroundRepeat::PatternRepeat);
        // A tile with no area draws nothing: an empty tile list says so.
        let tile = background_tile(positioning, intrinsic, size, position).unwrap_or_else(|| {
            LogicalRect::new(positioning.origin, LogicalSize::new(0.0, 0.0))
        });
        Some((tile, repeat))
    }
}

/// The value a per-layer background list (`background-clip`,
/// `background-repeat`, ...) gives layer `layer` of `layers`; `None` for an
/// empty list (every layer then takes the property's initial value).
///
/// The layers and their lists are stored in paint order, the bottom layer
/// first (`parse_style_background_content_multiple`). CSS lists both from the
/// TOP layer and repeats a list shorter than the layers from there, dropping
/// the excess of a longer one (CSS Backgrounds 3 s2.2): the list is aligned
/// at its end with the top layer. Lists of the layers' own length - what a
/// theme builds - pair up index by index.
#[must_use]
pub(crate) fn layer_value<T: Copy>(values: &[T], layers: usize, layer: usize) -> Option<T> {
    let count = values.len();
    if count == 0 || layer >= layers {
        return None;
    }
    let from_top = layers - 1 - layer;
    values.get(count - 1 - from_top % count).copied()
}

/// The most rectangles a dotted or dashed decoration line is cut into: a line that would need
/// more is drawn solid.
const MAX_DECORATION_PIECES: f32 = 4096.0;

/// The pieces of a dotted or dashed decoration line `thickness` thick from `start_x` to `end_x`
/// (`x_range`): the `(x, width)` of each rectangle; `None` for the other styles and for a line
/// that would need more than [`MAX_DECORATION_PIECES`], which are one solid rectangle.
///
/// A dot is a square with a gap as wide as itself, a dash is three thicknesses long with a gap of
/// two; the last piece is cut where the line ends.
fn dash_pieces(style: DecorationStyle, thickness: f32, x_range: (f32, f32)) -> Option<Vec<(f32, f32)>> {
    let (length, gap) = match style {
        DecorationStyle::Dotted => (thickness, thickness),
        DecorationStyle::Dashed => (3.0 * thickness, 2.0 * thickness),
        DecorationStyle::Solid | DecorationStyle::Double | DecorationStyle::Wavy => return None,
    };
    let (start_x, end_x) = x_range;
    let period = length + gap;
    if !(thickness > 0.0 && period.is_finite() && end_x > start_x) {
        return None;
    }
    if ((end_x - start_x) / period).ceil() > MAX_DECORATION_PIECES {
        return None;
    }
    Some(
        core::iter::successors(Some(start_x), |x| Some(x + period))
            .take_while(|x| *x < end_x)
            .map(|x| (x, length.min(end_x - x)))
            .collect(),
    )
}

const APPROX_ASCENT_RATIO: f32 = 0.8;
const APPROX_UNDERLINE_THICKNESS_RATIO: f32 = 0.08;
const APPROX_UNDERLINE_OFFSET_RATIO: f32 = 0.12;
/// Where the em box ends, below the baseline: the top of an underline set `under` the descenders.
const APPROX_UNDER_POSITION_RATIO: f32 = 1.0 - APPROX_ASCENT_RATIO;
const APPROX_STRIKETHROUGH_OFFSET_RATIO: f32 = 0.3;
const APPROX_OVERLINE_OFFSET_RATIO: f32 = 0.85;
const DEFAULT_A4_WIDTH_PT: f32 = 595.0;
const DEFAULT_SHADOW_FONT_SIZE_PX: f32 = 16.0;

/// Border widths for all four sides.
///
/// Each field is optional to allow partial border specifications.
/// Used in [`DisplayListItem::Border`] to specify per-side border widths.
#[derive(Debug, Clone, Copy)]
pub struct StyleBorderWidths {
    /// Top border width (CSS `border-top-width`)
    pub top: Option<CssPropertyValue<LayoutBorderTopWidth>>,
    /// Right border width (CSS `border-right-width`)
    pub right: Option<CssPropertyValue<LayoutBorderRightWidth>>,
    /// Bottom border width (CSS `border-bottom-width`)
    pub bottom: Option<CssPropertyValue<LayoutBorderBottomWidth>>,
    /// Left border width (CSS `border-left-width`)
    pub left: Option<CssPropertyValue<LayoutBorderLeftWidth>>,
}

/// Border colors for all four sides.
///
/// Each field is optional to allow partial border specifications.
/// Used in [`DisplayListItem::Border`] to specify per-side border colors.
#[derive(Debug, Clone, Copy)]
pub struct StyleBorderColors {
    /// Top border color (CSS `border-top-color`)
    pub top: Option<CssPropertyValue<StyleBorderTopColor>>,
    /// Right border color (CSS `border-right-color`)
    pub right: Option<CssPropertyValue<StyleBorderRightColor>>,
    /// Bottom border color (CSS `border-bottom-color`)
    pub bottom: Option<CssPropertyValue<StyleBorderBottomColor>>,
    /// Left border color (CSS `border-left-color`)
    pub left: Option<CssPropertyValue<StyleBorderLeftColor>>,
}

/// Which painted colour [`DisplayList::patch_paint_colors`] rewrites in place:
/// the per-frame fast path of a colour `animation` transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintColorSlot {
    /// Text runs and their underline / strikethrough (`color`).
    Text,
    /// A solid background fill (`background` of one colour layer).
    Background,
    /// The top side of a border (`border-top-color`).
    BorderTop,
    /// The right side of a border (`border-right-color`).
    BorderRight,
    /// The bottom side of a border (`border-bottom-color`).
    BorderBottom,
    /// The left side of a border (`border-left-color`).
    BorderLeft,
}

/// Border styles for all four sides.
///
/// Each field is optional to allow partial border specifications.
/// Used in [`DisplayListItem::Border`] to specify per-side border styles
/// (solid, dashed, dotted, none, etc.).
#[derive(Debug, Clone, Copy)]
pub struct StyleBorderStyles {
    /// Top border style (CSS `border-top-style`)
    pub top: Option<CssPropertyValue<StyleBorderTopStyle>>,
    /// Right border style (CSS `border-right-style`)
    pub right: Option<CssPropertyValue<StyleBorderRightStyle>>,
    /// Bottom border style (CSS `border-bottom-style`)
    pub bottom: Option<CssPropertyValue<StyleBorderBottomStyle>>,
    /// Left border style (CSS `border-left-style`)
    pub left: Option<CssPropertyValue<StyleBorderLeftStyle>>,
}

/// A rectangle in border-box coordinates (includes padding and border).
/// This is what layout calculates and stores in `used_size` and absolute positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BorderBoxRect(pub LogicalRect);

/// A `LogicalRect` known to be in **absolute window coordinates** (as output
/// by the layout engine).
///
/// All spatial bounds stored in [`DisplayListItem`] use
/// this type so that the compositor is *forced* to convert them to
/// frame-relative coordinates before passing them to `WebRender`.
///
/// ## Coordinate-space contract
///
/// * **Layout engine** produces `WindowLogicalRect` values.
/// * **Compositor** converts via `resolve_rect()` → `WebRender` `LayoutRect`.
/// * Passing a `WindowLogicalRect` directly to a `WebRender` push function is a **type error** (it
///   wraps `LogicalRect`, not `LayoutRect`).
#[derive(Debug, Copy, Clone, Default, PartialEq, PartialOrd, Eq, Ord, Hash)]
pub struct WindowLogicalRect(pub LogicalRect);

/// Anything at or below this is the unassigned-position sentinel, not geometry.
///
/// The sentinel is exactly `f32::MIN`; the threshold is deliberately a little
/// looser so a sentinel that has been through one offset addition (which barely
/// moves a value of that magnitude) is still recognised.
const UNASSIGNED_POSITION_LIMIT: f32 = f32::MIN / 2.0;

impl WindowLogicalRect {
    #[inline]
    #[must_use]
    pub const fn new(origin: LogicalPosition, size: LogicalSize) -> Self {
        Self(LogicalRect::new(origin, size))
    }

    #[inline]
    #[must_use]
    pub const fn zero() -> Self {
        Self(LogicalRect::zero())
    }

    /// Access the inner `LogicalRect` (still in window space – the caller is
    /// responsible for applying any offset conversion).
    #[inline]
    #[must_use]
    pub const fn inner(&self) -> &LogicalRect {
        &self.0
    }

    #[inline]
    #[must_use]
    pub const fn into_inner(self) -> LogicalRect {
        self.0
    }

    // Convenience accessors
    #[inline]
    #[must_use]
    pub const fn origin(&self) -> LogicalPosition {
        self.0.origin
    }
    #[inline]
    #[must_use]
    pub const fn size(&self) -> LogicalSize {
        self.0.size
    }
}

impl From<LogicalRect> for WindowLogicalRect {
    #[inline]
    fn from(r: LogicalRect) -> Self {
        Self(r)
    }
}

impl From<WindowLogicalRect> for LogicalRect {
    #[inline]
    fn from(w: WindowLogicalRect) -> Self {
        w.0
    }
}

/// Simple struct for passing element dimensions to border-radius calculation
#[derive(Debug, Clone, Copy)]
pub struct PhysicalSizeImport {
    pub width: f32,
    pub height: f32,
}

/// Complete drawing information for a scrollbar with all visual components.
///
/// This contains the resolved geometry and colors for all scrollbar parts:
/// - Track: The background area where the thumb slides
/// - Thumb: The draggable indicator showing current scroll position
/// - Buttons: Optional up/down or left/right arrow buttons
/// - Corner: The area where horizontal and vertical scrollbars meet
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollbarDrawInfo {
    /// Overall bounds of the entire scrollbar (including track and buttons)
    pub bounds: WindowLogicalRect,
    /// Scrollbar orientation (horizontal or vertical)
    pub orientation: ScrollbarOrientation,

    // Track area (the background rail)
    /// Bounds of the track area
    pub track_bounds: WindowLogicalRect,
    /// Color of the track background
    pub track_color: ColorU,

    // Thumb (the draggable part)
    /// Bounds of the thumb
    pub thumb_bounds: WindowLogicalRect,
    /// Color of the thumb
    pub thumb_color: ColorU,
    /// Border radius for rounded thumb corners
    pub thumb_border_radius: BorderRadius,

    // Optional buttons (arrows at ends)
    /// Optional decrement button bounds (up/left arrow)
    pub button_decrement_bounds: Option<WindowLogicalRect>,
    /// Optional increment button bounds (down/right arrow)
    pub button_increment_bounds: Option<WindowLogicalRect>,
    /// Color for buttons
    pub button_color: ColorU,

    /// Optional opacity key for GPU-side fading animation.
    pub opacity_key: Option<OpacityKey>,
    /// Optional transform key for GPU-side scrollbar thumb positioning.
    /// When present, the compositor will wrap the thumb in a `PushReferenceFrame`
    /// with `PropertyBinding::Binding` so `WebRender` can animate the thumb position
    /// without rebuilding the display list.
    pub thumb_transform_key: Option<TransformKey>,
    /// Initial transform for the scrollbar thumb (current scroll position).
    /// This is the transform applied when the display list is first built.
    /// During GPU-only scroll, `synchronize_gpu_values` updates this dynamically.
    pub thumb_initial_transform: ComputedTransform3D,
    /// Optional hit-test ID for `WebRender` hit-testing.
    pub hit_id: Option<azul_core::hit_test::ScrollbarHitId>,
    /// Whether to clip scrollbar to container's border-radius
    pub clip_to_container_border: bool,
    /// Container's border-radius (for clipping)
    pub container_border_radius: BorderRadius,
    /// Scrollbar visibility mode — used by back-registration to choose initial opacity.
    /// `Always` → initial opacity 1.0; `WhenScrolling` → initial opacity 0.0.
    pub visibility: azul_css::props::style::scrollbar::ScrollbarVisibilityMode,
}

impl BorderBoxRect {
    /// Convert border-box to content-box by subtracting padding and border.
    /// Content-box is where inline layout and text actually render.
    #[must_use]
    pub fn to_content_box(
        self,
        padding: &crate::solver3::geometry::EdgeSizes,
        border: &crate::solver3::geometry::EdgeSizes,
    ) -> ContentBoxRect {
        ContentBoxRect(LogicalRect {
            origin: LogicalPosition {
                x: self.0.origin.x + padding.left + border.left,
                y: self.0.origin.y + padding.top + border.top,
            },
            size: LogicalSize {
                width: self.0.size.width
                    - padding.left
                    - padding.right
                    - border.left
                    - border.right,
                height: self.0.size.height
                    - padding.top
                    - padding.bottom
                    - border.top
                    - border.bottom,
            },
        })
    }

    /// Convert border-box to padding-box by subtracting only the border.
    ///
    /// THE SCROLLPORT. CSS Overflow 3 §2: "scrolling occurs within the padding
    /// box", and azul measures overflow content against the padding box too
    /// (`compute_scrollbar_geometry`, `register_scroll_nodes`), so the clamp
    /// range `max_scroll = content − scrollport` is only self-consistent if
    /// every consumer takes ORIGIN AND SIZE off this box.
    #[must_use]
    pub fn to_padding_box(self, border: &crate::solver3::geometry::EdgeSizes) -> PaddingBoxRect {
        PaddingBoxRect(LogicalRect {
            origin: LogicalPosition {
                x: self.0.origin.x + border.left,
                y: self.0.origin.y + border.top,
            },
            size: LogicalSize {
                width: self.0.size.width - border.left - border.right,
                height: self.0.size.height - border.top - border.bottom,
            },
        })
    }

    /// Get the inner `LogicalRect`
    #[must_use]
    pub const fn rect(&self) -> LogicalRect {
        self.0
    }
}

/// A rectangle in padding-box coordinates (excludes border, includes padding).
///
/// This is the CSS **scrollport**: the box a scroll container's content is
/// clipped to and scrolls within.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaddingBoxRect(pub LogicalRect);

impl PaddingBoxRect {
    /// Get the inner `LogicalRect`
    #[must_use]
    pub const fn rect(&self) -> LogicalRect {
        self.0
    }
}

/// A rectangle in content-box coordinates (excludes padding and border).
/// This is where text and inline content is positioned by the inline formatter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentBoxRect(pub LogicalRect);

impl ContentBoxRect {
    /// Get the inner `LogicalRect`
    #[must_use]
    pub const fn rect(&self) -> LogicalRect {
        self.0
    }
}

/// The final, renderer-agnostic output of the layout engine.
///
/// This is a flat list of drawing and state-management commands, already sorted
/// according to the CSS paint order. A renderer can consume this list directly.
/// A CSS-forced page break recorded while building the display list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForcedBreak {
    /// Absolute document-space Y of the break.
    pub y: f32,
    /// The node whose `break-before`/`break-after` property forced it.
    /// `None` only for synthetic inputs (tests, hand-built lists).
    pub causing_node: Option<NodeId>,
}

/// The ink of a text run - where its glyphs can put pixels - RELATIVE to the pen position of
/// its first glyph, with the number of glyphs it was taken for ([`DisplayList::text_ink`]).
///
/// Relative, so that a run that is moved as a whole (a patch that translates a node's items,
/// a cached run copied at a delta) keeps its ink without anyone touching the entry; with the
/// glyph count, so that an entry that got out of step with its item is not taken for the
/// item's ([`DisplayList::visual_bounds_of`] then answers with the item's own estimate).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextInk {
    /// The ink's near corner less the first glyph's pen position, logical px.
    pub min: (f32, f32),
    /// Its far corner less the same.
    pub max: (f32, f32),
    /// How many glyphs the run had.
    pub glyphs: u32,
}

/// What [`text_ink_of_run`] grows the box of a run's glyphs by on every side, logical px: a
/// pixel and a tenth of the em. A reader that wants the glyphs' boxes themselves (does a
/// clip cut the glyphs?) takes it off again.
pub(crate) fn text_ink_pad(font_size_px: f32) -> f32 {
    1.0 + 0.1 * font_size_px
}

/// The ink of the run `glyphs` at `font_size_px` in a face of `units_per_em` units to the em
/// whose glyph `id` has the outline box `glyph_box(id)` (font units, y up: `[x_min, y_min,
/// x_max, y_max]`; all zero: no outline): the union of `pen + box x font_size / units_per_em`
/// (y down on screen: the top is `pen.y - y_max x scale`), grown by a pixel and a tenth of
/// the em - the LCD filter's pad, a hinted or emboldened outline, a pen on a quarter pixel -
/// relative to the first pen. `None` when the run is empty, a glyph's box is not known, or
/// the numbers are not finite: no ink is claimed.
///
/// Example: one glyph with the box [50, -200, 1150, 700] of a 1000-unit face at 20 px, pen
/// (100, 50): x 101 .. 123, y 36 .. 54; grown by 1 + 2 = 3: x 98 .. 126, y 33 .. 57; relative
/// to the pen: min (-2, -17), max (26, 7).
pub(crate) fn text_ink_of_run(
    glyphs: &[GlyphInstance],
    font_size_px: f32,
    units_per_em: f32,
    mut glyph_box: impl FnMut(u16) -> Option<[i16; 4]>,
) -> Option<TextInk> {
    let first = glyphs.first()?;
    if !(units_per_em > 0.0 && font_size_px.is_finite() && font_size_px > 0.0) {
        return None;
    }
    let scale = font_size_px / units_per_em;
    let (mut x0, mut y0) = (f32::INFINITY, f32::INFINITY);
    let (mut x1, mut y1) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for glyph in glyphs {
        let [bx0, by0, bx1, by1] = glyph_box(u16::try_from(glyph.index).ok()?)?;
        if bx0 == bx1 && by0 == by1 {
            continue;
        }
        x0 = x0.min(glyph.point.x + f32::from(bx0) * scale);
        x1 = x1.max(glyph.point.x + f32::from(bx1) * scale);
        y0 = y0.min(glyph.point.y - f32::from(by1) * scale);
        y1 = y1.max(glyph.point.y - f32::from(by0) * scale);
    }
    // A run of spaces: nothing but the pad, at its first pen.
    if x1 < x0 || y1 < y0 {
        (x0, y0, x1, y1) = (first.point.x, first.point.y, first.point.x, first.point.y);
    }
    let pad = text_ink_pad(font_size_px);
    let ink = TextInk {
        min: (x0 - pad - first.point.x, y0 - pad - first.point.y),
        max: (x1 + pad - first.point.x, y1 + pad - first.point.y),
        glyphs: u32::try_from(glyphs.len()).ok()?,
    };
    [ink.min.0, ink.min.1, ink.max.0, ink.max.1]
        .iter()
        .all(|v| v.is_finite())
        .then_some(ink)
}

#[derive(Debug, Default, Clone)]
pub struct DisplayList {
    pub items: Vec<DisplayListItem>,
    /// Optional mapping from item index to the DOM `NodeId` that generated it.
    /// Used for pagination to look up CSS break properties.
    /// Not all items have a source node (e.g., synthesized decorations).
    pub node_mapping: Vec<Option<NodeId>>,
    /// Forced page breaks (from break-before/break-after: always), with the
    /// node whose break property caused each one. Y coordinates are absolute
    /// in the infinite canvas coordinate system; the slicer aligns page
    /// boundaries with these positions.
    pub forced_page_breaks: Vec<ForcedBreak>,
    /// Index ranges (start, end) of display list items that belong to fixed-position elements.
    /// In paged media, these items are replicated on every page (CSS Positioned Layout §2.1).
    pub fixed_position_item_ranges: Vec<(usize, usize)>,
    /// Per-item uniform background HINT (Text items only, None elsewhere):
    /// the opaque colour of the nearest ancestor that paints one, with that
    /// ancestor's rect. Not a proof: whatever else is painted under the text
    /// (an earlier positioned sibling, an image) is not looked at, and a
    /// reader has to check the pixels before it relies on the colour, as the
    /// CPU rasteriser does (`backdrop_is_colour`).
    /// Parallel to `items` like `node_mapping`. Lives on the LIST rather
    /// than in the `Text` variant because printpdf (crates.io, immutable)
    /// pattern-matches the variant exhaustively — a new variant field is a
    /// downstream semver break; a new list field is not. See
    /// `compute_uniform_text_bg` for what the hint covers and the raster's
    /// pre-blended tile path for what it buys (~6 ms/repaint of per-pixel
    /// linear LCD compositing).
    pub uniform_text_bgs: Vec<Option<(ColorU, WindowLogicalRect)>>,
    /// Per-item ink of a `Text` item ([`TextInk`]), `None` elsewhere and for a run whose
    /// face could not say: where the run's glyphs can put pixels, from the face's glyph
    /// boxes. Read through [`Self::visual_bounds_of`]. The item itself can only estimate
    /// (`DisplayListItem::visual_bounds`: an em to the sides of the pens, 1.5 em up, 0.75 em
    /// down), and a glyph that paints past the estimate - a wide last glyph, a tall mark -
    /// left pixels no damage rect covered (A3-core-26). Parallel to `items` and, like the
    /// other side tables, allowed to be shorter. On the list for the reason
    /// `uniform_text_bgs` is.
    pub text_ink: Vec<Option<TextInk>>,
    /// Per-item `(unselected, selected)` text colours of a `Text` item emitted
    /// under a `::selection` recolour, `None` elsewhere. Parallel to `items`.
    ///
    /// The list carries each run in ONE colour — its final selection state.
    /// While the selection highlight glides (`LayoutWindow::apply_text_tweens`)
    /// the glyphs its edge crosses must be painted in BOTH colours, split at
    /// the animated edge, or white text shows on the background (or black text
    /// inside the highlight) until the glide ends. This table is where the
    /// post-pass finds the colour the run is NOT painted in. It lives on the
    /// list, like `uniform_text_bgs`, so the `Text` variant stays unchanged.
    pub text_selection_colors: Vec<Option<(ColorU, ColorU)>>,
    /// Per-item (layout-tree index, emission phase) — the DL-PATCHING key.
    /// `node_mapping` attributes items to DOM ids, but patching substitutes
    /// per LAYOUT-NODE PAINT CALL: on a resize-skip pass the tree object and
    /// its indices are unchanged, so a node's cached items can replace a
    /// paint call — IF the run for the bg/border call can be told apart from
    /// the run for the content call and from items the SC walk itself pushes
    /// (scroll-frame hit areas, clips, scrollbars — those always re-emit
    /// fresh). Parallel to `items`, like `node_mapping`.
    pub layout_node_mapping: Vec<Option<(usize, EmitPhase)>>,
    /// Per-item colour key of a `Rect` that is a node's solid background
    /// while its colour fades (`GpuValueCache::color_keys`), `None`
    /// elsewhere. Parallel to `items`. Both renderers paint a bound rect in
    /// the key's current value (`WebRender` as a colour binding of the
    /// rect), so a fade frame changes a property, not the list; the item's
    /// own `color` is the colour when the list was built, which a renderer
    /// shows while the key has no value. A table on the list, like
    /// `uniform_text_bgs`, so the `Rect` variant stays unchanged.
    pub color_bindings: Vec<Option<ColorKey>>,
    /// The carets of the list: `(index of its ``CursorRect`` item, the colour the
    /// caret is painted in while it shows)`, in list order. The blink flips the
    /// item's alpha between that colour's and 0 IN PLACE
    /// ([`Self::set_carets_visible`]) instead of building the whole list again
    /// every ~530 ms. A list of its own, like `color_bindings`, so the
    /// `CursorRect` variant stays unchanged for printpdf.
    pub carets: Vec<(usize, ColorU)>,
    /// Where the reference frames of the list end and what they paint, found once for the whole
    /// list ([`FrameIndex`]) and kept with it. Not part of the list's content: a copy starts
    /// without it, and anything that changes the items drops it ([`Self::insert_item`]).
    pub frame_index: FrameIndexCell,
    /// The layout boxes whose runs in this list are NOT where a paint put them: a patched
    /// build that was a frame of a layout tween copied them from the list before with every
    /// coordinate shifted by the box's move (`DisplayListGenerator::try_copy_cached_run`),
    /// which is up to a rounding per frame away from what a paint from the box's position
    /// makes. The first build from this list that is no such frame paints each of them anew,
    /// moved or not, so a list at rest holds none. Empty for every list a build painted in
    /// full. Kept with the list it describes: it goes where the list goes, and with it.
    pub translated_since_painted: std::collections::BTreeSet<usize>,
}

impl DisplayList {
    /// Whether [`Self::set_carets_visible`] would change an item: `Some(true)`
    /// when some caret is not in the state `visible` names, `Some(false)` when
    /// all are, `None` when the list cannot be patched (it has no recorded caret,
    /// or an index no longer holds a `CursorRect`: the caller rebuilds).
    #[must_use]
    pub fn caret_patch_needed(&self, visible: bool) -> Option<bool> {
        if self.carets.is_empty() {
            return None;
        }
        // Every caret item of the list is a recorded one: a list that holds a
        // `CursorRect` this table does not know (spliced in from another list) is
        // rebuilt, or that caret would keep its phase.
        let in_list = self
            .items
            .iter()
            .filter(|item| matches!(item, DisplayListItem::CursorRect { .. }))
            .count();
        if in_list != self.carets.len() {
            return None;
        }
        let mut needed = false;
        for (index, shown) in &self.carets {
            let Some(DisplayListItem::CursorRect { color, .. }) = self.items.get(*index) else {
                return None;
            };
            let want = if visible { *shown } else { ColorU { a: 0, ..*shown } };
            needed |= *color != want;
        }
        Some(needed)
    }

    /// Show or hide every caret of the list in place: the blink's whole effect on
    /// the list. The item stays in the list in both phases (its count is the
    /// same, so the damage diff is a caret-sized rect). Returns `false` and
    /// changes nothing when the list cannot be patched
    /// ([`Self::caret_patch_needed`] is `None`).
    pub fn set_carets_visible(&mut self, visible: bool) -> bool {
        if self.caret_patch_needed(visible).is_none() {
            return false;
        }
        for (index, shown) in &self.carets {
            if let Some(DisplayListItem::CursorRect { color, .. }) = self.items.get_mut(*index) {
                *color = if visible { *shown } else { ColorU { a: 0, ..*shown } };
            }
        }
        true
    }

    /// The colour key item `index` is bound to (see
    /// [`Self::color_bindings`]).
    #[must_use]
    pub fn color_binding(&self, index: usize) -> Option<ColorKey> {
        self.color_bindings.get(index).copied().flatten()
    }

    /// The ink of the text run at `index` as the list knows it ([`Self::text_ink`]):
    /// `(x0, y0, x1, y1)` in list space, not cut to the run's clip. `None`: the item is no
    /// text run, the list has no entry for it, or the entry is not this run's (another
    /// number of glyphs).
    #[must_use]
    pub fn text_ink_at(&self, index: usize) -> Option<(f32, f32, f32, f32)> {
        let DisplayListItem::Text { glyphs, .. } = self.items.get(index)? else {
            return None;
        };
        let ink = self.text_ink.get(index).copied().flatten()?;
        let first = glyphs.first()?;
        if ink.glyphs as usize != glyphs.len() {
            return None;
        }
        let at = (
            first.point.x + ink.min.0,
            first.point.y + ink.min.1,
            first.point.x + ink.max.0,
            first.point.y + ink.max.1,
        );
        (at.0.is_finite() && at.1.is_finite() && at.2.is_finite() && at.3.is_finite() && at.2 >= at.0 && at.3 >= at.1)
            .then_some(at)
    }

    /// Where item `index` paints: [`DisplayListItem::visual_bounds`], with the ink the list
    /// knows for a text run in place of the item's estimate ([`Self::text_ink_at`], cut to
    /// the run's clip as the estimate is). What the damage and the culls of a renderer ask.
    #[must_use]
    pub fn visual_bounds_of(&self, index: usize) -> Option<LogicalRect> {
        let item = self.items.get(index)?;
        if let (DisplayListItem::Text { clip_rect, .. }, Some((x0, y0, x1, y1))) =
            (item, self.text_ink_at(index))
        {
            let ink = LogicalRect {
                origin: LogicalPosition { x: x0, y: y0 },
                size: LogicalSize { width: x1 - x0, height: y1 - y0 },
            };
            // Ink the run's clip does not reach is never painted: no pixels, no damage.
            return intersect_rects(ink, *clip_rect.inner());
        }
        item.visual_bounds()
    }

    /// Insert one item at `at`, keeping EVERY parallel array and index range
    /// consistent.
    ///
    /// `items` has four vectors parallel to it (`node_mapping`,
    /// `uniform_text_bgs`, `layout_node_mapping`) plus
    /// `fixed_position_item_ranges`, which stores INDEX RANGES into `items`.
    /// A bare `items.insert(at, x)` therefore misaligns the per-item side
    /// tables from `at` onwards — the raster then reads another item's proven
    /// background, and the patch key attributes an item to the wrong layout
    /// node — and silently moves every fixed-position range off its items.
    /// Appending at the END is the only insertion that gets away with it, which
    /// is why this was not needed until the focus ring had to go INSIDE a
    /// scroll frame.
    ///
    /// `at` is clamped to the end, so an index computed from a stale view of
    /// the list cannot panic here.
    pub fn insert_item(&mut self, at: usize, item: DisplayListItem, node: Option<NodeId>) {
        self.frame_index.clear();
        let at = at.min(self.items.len());
        self.items.insert(at, item);
        // The side tables are allowed to be SHORTER than `items` (older code
        // appended without extending them), so grow before indexing.
        Self::insert_parallel(&mut self.node_mapping, at, node);
        Self::insert_parallel(&mut self.uniform_text_bgs, at, None);
        Self::insert_parallel(&mut self.text_ink, at, None);
        Self::insert_parallel(&mut self.text_selection_colors, at, None);
        Self::insert_parallel(&mut self.layout_node_mapping, at, None);
        Self::insert_parallel(&mut self.color_bindings, at, None);
        for (index, _) in &mut self.carets {
            if *index >= at {
                *index += 1;
            }
        }
        for (start, end) in &mut self.fixed_position_item_ranges {
            // A range that CONTAINS the insertion point grows; one entirely
            // after it slides. `end` is exclusive, so `at == *end` is "after".
            if *start >= at {
                *start += 1;
            }
            if *end > at {
                *end += 1;
            }
        }
    }

    /// Insert into a side table that may be shorter than `items`, padding with
    /// the default first so the entry lands at the right index.
    fn insert_parallel<T: Clone + Default>(v: &mut Vec<T>, at: usize, value: T) {
        if v.len() < at {
            v.resize(at, T::default());
        }
        v.insert(at, value);
    }

    /// Replace item `at` with `replacement` (each with its own proven text
    /// background), keeping every parallel table and every fixed-position
    /// range aligned. The new items inherit the replaced item's DOM and
    /// layout attribution and its selection colours: they are pieces of the
    /// same paint call. An empty `replacement` removes the item.
    ///
    /// For post-passes that split one item (the tween's glyph reveal and
    /// selection split). Splicing from the BACK of the list keeps the
    /// indices of earlier items valid.
    pub fn splice_item(
        &mut self,
        at: usize,
        replacement: Vec<(DisplayListItem, Option<(ColorU, WindowLogicalRect)>)>,
    ) {
        if at >= self.items.len() {
            return;
        }
        let n = replacement.len();
        let node = self.node_mapping.get(at).copied().flatten();
        let layout = self.layout_node_mapping.get(at).copied().flatten();
        let colors = self.text_selection_colors.get(at).copied().flatten();
        let binding = self.color_binding(at);
        // Side tables may be shorter than `items`; pad before splicing.
        let len = self.items.len();
        if self.node_mapping.len() < len {
            self.node_mapping.resize(len, None);
        }
        if self.uniform_text_bgs.len() < len {
            self.uniform_text_bgs.resize(len, None);
        }
        if self.text_selection_colors.len() < len {
            self.text_selection_colors.resize(len, None);
        }
        if self.layout_node_mapping.len() < len {
            self.layout_node_mapping.resize(len, None);
        }
        if self.color_bindings.len() < len {
            self.color_bindings.resize(len, None);
        }
        // A piece of a run paints inside the run's ink: each piece gets that ink, taken
        // from its own first pen.
        let ink = self.text_ink_at(at);
        let inks: Vec<Option<TextInk>> = replacement
            .iter()
            .map(|(piece, _)| match (piece, ink) {
                (DisplayListItem::Text { glyphs, .. }, Some((x0, y0, x1, y1))) => {
                    glyphs.first().and_then(|first| {
                        Some(TextInk {
                            min: (x0 - first.point.x, y0 - first.point.y),
                            max: (x1 - first.point.x, y1 - first.point.y),
                            glyphs: u32::try_from(glyphs.len()).ok()?,
                        })
                    })
                }
                _ => None,
            })
            .collect();
        if self.text_ink.len() < len {
            self.text_ink.resize(len, None);
        }
        let (items, bgs): (Vec<DisplayListItem>, Vec<Option<(ColorU, WindowLogicalRect)>>) =
            replacement.into_iter().unzip();
        self.frame_index.clear();
        self.items.splice(at..=at, items);
        self.node_mapping.splice(at..=at, core::iter::repeat_n(node, n));
        self.uniform_text_bgs.splice(at..=at, bgs);
        self.text_ink.splice(at..=at, inks);
        self.text_selection_colors
            .splice(at..=at, core::iter::repeat_n(colors, n));
        self.layout_node_mapping
            .splice(at..=at, core::iter::repeat_n(layout, n));
        self.color_bindings
            .splice(at..=at, core::iter::repeat_n(binding, n));
        // One item became `n`: ranges after it slide by n - 1, a range
        // containing it grows (or shrinks) by the same amount.
        let grow = n as isize - 1;
        if grow != 0 {
            for (start, end) in &mut self.fixed_position_item_ranges {
                if *start > at {
                    *start = start.saturating_add_signed(grow);
                }
                if *end > at {
                    *end = end.saturating_add_signed(grow);
                }
            }
        }
    }

    /// Approximate heap bytes retained by this display list — the
    /// item vec + parallel vecs + every item's owned heap. The memory
    /// report used to charge a FLAT 2 KiB for a cached display list;
    /// on a paginated document the `Text` items alone hold an offset
    /// COPY of every painted glyph (20 B each), which made the single
    /// biggest DL cost invisible ("a zero is not a measurement" — and
    /// so is a constant).
    ///
    /// Returns `(bytes, text_instances, item_count)` — the counters that
    /// explain the byte figure (glyph copies vs item slots), same pattern
    /// as the cluster counters on the tree report.
    #[must_use]
    pub fn retained_bytes(&self) -> (usize, usize, usize) {
        use core::mem::size_of;
        let mut bytes = self.items.capacity() * size_of::<DisplayListItem>()
            + self.node_mapping.capacity() * size_of::<Option<NodeId>>()
            + self.forced_page_breaks.capacity() * size_of::<ForcedBreak>()
            + self.fixed_position_item_ranges.capacity() * size_of::<(usize, usize)>()
            + self.uniform_text_bgs.capacity() * size_of::<Option<(ColorU, WindowLogicalRect)>>()
            + self.text_ink.capacity() * size_of::<Option<TextInk>>()
            + self.text_selection_colors.capacity() * size_of::<Option<(ColorU, ColorU)>>()
            + self.layout_node_mapping.capacity() * size_of::<Option<(usize, EmitPhase)>>()
            + self.color_bindings.capacity() * size_of::<Option<ColorKey>>();
        let mut text_instances = 0usize;
        for item in &self.items {
            bytes += Self::item_heap_bytes(item, &mut text_instances);
        }
        (bytes, text_instances, self.items.len())
    }

    /// Owned heap hanging off one item. EXHAUSTIVE on purpose — a new
    /// variant must fail this match so its heap gets classified rather
    /// than silently uncounted. `Arc`/`ImageRef` fields are CLONES of
    /// allocations owned (and counted) elsewhere → 0 here.
    const fn item_heap_bytes(item: &DisplayListItem, text_instances: &mut usize) -> usize {
        use core::mem::size_of;

        use DisplayListItem as I;
        match item {
            I::Text { glyphs, .. } => {
                *text_instances += glyphs.len();
                glyphs.capacity() * size_of::<GlyphInstance>()
            }
            I::ScrollBarStyled { .. } => size_of::<ScrollbarDrawInfo>(),
            // The rings the stroke walks. Bounded by the path, not the
            // document, and cloned from the DOM's own geometry.
            I::StrokedPath { .. } => 0,
            I::LinearGradient { gradient, .. } => {
                gradient.stops.len()
                    * size_of::<azul_css::props::style::NormalizedLinearColorStop>()
            }
            I::RadialGradient { gradient, .. } => {
                gradient.stops.len()
                    * size_of::<azul_css::props::style::NormalizedLinearColorStop>()
            }
            I::ConicGradient { gradient, .. } => {
                gradient.stops.len()
                    * size_of::<azul_css::props::style::NormalizedRadialColorStop>()
            }
            I::PushFilter { filters, .. } | I::PushBackdropFilter { filters, .. } => {
                filters.capacity() * size_of::<StyleFilter>()
            }
            // The `href` and the `id`, copied from the DOM for the item.
            I::Hyperlink { href: text, .. } | I::LinkTarget { id: text, .. } => text.len(),
            // Arc / ImageRef clones — owned and counted elsewhere.
            I::TextLayout { .. } | I::Image { .. } | I::PushImageMaskClip { .. } => 0,
            // Flat payloads: everything lives inline in the enum variant,
            // already covered by `items.capacity() * size_of::<DisplayListItem>()`.
            I::Rect { .. }
            | I::SelectionRect { .. }
            | I::CursorRect { .. }
            | I::Border { .. }
            | I::Underline { .. }
            | I::Strikethrough { .. }
            | I::Overline { .. }
            | I::ScrollBar { .. }
            | I::VirtualView { .. }
            | I::VirtualViewPlaceholder { .. }
            | I::WebView { .. }
            | I::PushClip { .. }
            | I::PopClip
            | I::PopImageMaskClip
            | I::PushScrollFrame { .. }
            | I::PopScrollFrame
            | I::PushStackingContext { .. }
            | I::PopStackingContext
            | I::PushReferenceFrame { .. }
            | I::PopReferenceFrame
            | I::HitTestArea { .. }
            | I::BoxShadow { .. }
            | I::PopFilter
            | I::PopBackdropFilter
            | I::PushOpacity { .. }
            | I::PopOpacity
            | I::PushTextShadow { .. }
            | I::PopTextShadow => 0,
        }
    }
}

/// Translate a display-list item's geometry by `delta` (DL patching:
/// same item content, moved node). Every variant the two paint fns can
/// emit is handled; variants outside `patchable_item` never reach this
/// (`PatchState::build` forces their node into the re-emit set).
#[must_use]
pub(crate) fn translate_item(mut item: DisplayListItem, delta: LogicalPosition) -> DisplayListItem {
    use DisplayListItem as I;
    if delta.x == 0.0 && delta.y == 0.0 {
        return item;
    }
    let shift = |b: &mut WindowLogicalRect| {
        b.0.origin.x += delta.x;
        b.0.origin.y += delta.y;
    };
    match &mut item {
        I::Rect { bounds, .. }
        | I::SelectionRect { bounds, .. }
        | I::CursorRect { bounds, .. }
        | I::Border { bounds, .. }
        | I::TextLayout { bounds, .. }
        | I::Underline { bounds, .. }
        | I::Strikethrough { bounds, .. }
        | I::Overline { bounds, .. }
        | I::Image { bounds, .. }
        | I::LinearGradient { bounds, .. }
        | I::RadialGradient { bounds, .. }
        | I::ConicGradient { bounds, .. }
        | I::BoxShadow { bounds, .. }
        | I::HitTestArea { bounds, .. }
        | I::Hyperlink { bounds, .. }
        | I::LinkTarget { bounds, .. } => shift(bounds),
        I::Text {
            glyphs,
            clip_rect,
            line_box,
            ..
        } => {
            for g in glyphs.iter_mut() {
                g.point.x += delta.x;
                g.point.y += delta.y;
            }
            shift(clip_rect);
            shift(line_box);
        }
        // The state items: never spliced into a patched run (`patchable_item`),
        // translated for the damage diff, which asks whether an item is the
        // previous frame's moved by a blit's delta.
        I::PushClip { bounds, .. }
        | I::PushStackingContext { bounds, .. }
        | I::PushOpacity { bounds, .. } => shift(bounds),
        I::PushImageMaskClip {
            bounds, mask_rect, ..
        } => {
            shift(bounds);
            shift(mask_rect);
        }
        I::PushScrollFrame { clip_bounds, .. } => shift(clip_bounds),
        // The child content rides the view's box (`content_offset` is
        // relative to it).
        I::VirtualView {
            bounds, clip_rect, ..
        } => {
            shift(bounds);
            shift(clip_rect);
        }
        // No geometry of their own.
        I::PushTextShadow { .. } | I::PopTextShadow => {}
        // Anything else is not translatable (see patchable_item).
        _ => {}
    }
    item
}

/// Paint the glyphs a gliding caret or selection edge is crossing in BOTH of
/// their configurations, split exactly at the animated edge.
///
/// The display list holds text in its FINAL state, while
/// `LayoutWindow::apply_text_tweens` animates only the caret and highlight
/// rects. Without this, a typed glyph appeared whole while the caret was
/// still sliding towards it, and a glyph changed colour the moment a
/// selection started to grow, long before the highlight reached it (white on
/// the page, or black inside the blue).
///
/// * `caret` = `(from, to, rendered)` of a glide caused by TYPING
///   ([`crate::managers::text_edit::CaretTweenTrack::reveal`]). On the caret's
///   line, glyphs whose origin lies in `[from.x - font_size, to.x)` are the
///   ones being revealed: they are clipped at the rendered caret's CENTRE and
///   appear as it passes over them. The `font_size` margin keeps a glyph that
///   straddled an earlier glide's edge continuous across a retarget.
/// * `selection` = `(current, rendered)` highlight bands, one pair per line.
///   Glyphs near an edge that moves get three pieces clipped at the rendered
///   band: unselected colour left of it, `::selection` colour inside it,
///   unselected colour right of it. The colours come from
///   [`DisplayList::text_selection_colors`]; a run without them is left
///   alone.
///
/// Only the x extent of a piece is clipped. Its glyphs are filtered to one
/// line, so ink above or below the line box is untouched.
#[allow(clippy::too_many_lines)]
pub fn split_text_for_glides(
    dl: &mut DisplayList,
    caret: Option<(LogicalRect, LogicalRect, LogicalRect)>,
    selection: Option<(&[LogicalRect], &[LogicalRect])>,
) {
    type Piece = (Vec<GlyphInstance>, ColorU, LogicalRect, Option<(ColorU, WindowLogicalRect)>);

    /// `clip` narrowed to `[x0, x1)`, or `None` when nothing is left.
    fn clip_x(clip: LogicalRect, x0: f32, x1: f32) -> Option<LogicalRect> {
        let left = clip.origin.x.max(x0);
        let right = (clip.origin.x + clip.size.width).min(x1);
        (right > left).then_some(LogicalRect {
            origin: LogicalPosition {
                x: left,
                y: clip.origin.y,
            },
            size: LogicalSize {
                width: right - left,
                height: clip.size.height,
            },
        })
    }
    fn on_line(g: &GlyphInstance, top: f32, bottom: f32) -> bool {
        g.point.y >= top && g.point.y <= bottom
    }

    // A caret glide reveals only on its own line and only while moving
    // forward: text typed at a caret pushes it right, and the glyphs behind a
    // backward move were deleted, not hidden.
    // A reveal glide runs along one line to the right, or - a WRAP - down onto
    // the next line, where the target sits left of where the caret took off.
    // A glide upwards or backwards (a deletion, an arrow key) reveals nothing.
    let same_line = |from: &LogicalRect, to: &LogicalRect| {
        (from.origin.y - to.origin.y).abs() < to.size.height * 0.5
    };
    let caret = caret.filter(|(from, to, _)| {
        if same_line(from, to) {
            to.origin.x > from.origin.x + 0.5
        } else {
            to.origin.y > from.origin.y
        }
    });
    let selection = selection.filter(|(current, rendered)| {
        current.len() == rendered.len() && current.iter().zip(rendered.iter()).any(|(c, r)| c != r)
    });
    if caret.is_none() && selection.is_none() {
        return;
    }

    for i in (0..dl.items.len()).rev() {
        let DisplayListItem::Text {
            glyphs,
            font_hash,
            font_size_px,
            color,
            clip_rect,
            line_box,
            source_node_index,
        } = &dl.items[i]
        else {
            continue;
        };
        let line_box = *line_box;
        let (font_hash, font_size, source_node_index) = (*font_hash, *font_size_px, *source_node_index);
        let margin = font_size.max(1.0);
        let bg = dl.uniform_text_bgs.get(i).copied().flatten();
        let mut pieces: Vec<Piece> = vec![(glyphs.clone(), *color, clip_rect.0, bg)];
        let mut changed = false;

        if let (Some((current, rendered)), Some((unselected, selected))) =
            (selection, dl.text_selection_colors.get(i).copied().flatten())
        {
            let mut next: Vec<Piece> = Vec::new();
            for (piece_glyphs, piece_color, clip, piece_bg) in pieces {
                let mut rest = Vec::new();
                let mut per_band: Vec<Vec<GlyphInstance>> = vec![Vec::new(); current.len()];
                for g in piece_glyphs {
                    let band = current.iter().zip(rendered.iter()).position(|(c, r)| {
                        if c == r {
                            return false;
                        }
                        // The glyph's OWN line: the final band's line box. A
                        // band sliding in from another line overlaps this one
                        // mid-glide, and matching glyphs to it split them at
                        // that band's edges, painting a selected line's glyphs
                        // unselected over their own highlight.
                        if !on_line(&g, c.origin.y, c.origin.y + c.size.height) {
                            return false;
                        }
                        // The x ranges where the rendered band disagrees
                        // with the final one: between the two left edges
                        // and between the two right edges.
                        let (cl, rl) = (c.origin.x, r.origin.x);
                        let (cr, rr) = (c.origin.x + c.size.width, r.origin.x + r.size.width);
                        let in_zone = |a: f32, b: f32| {
                            let (lo, hi) = (a.min(b), a.max(b));
                            hi - lo > 0.01 && g.point.x >= lo - margin && g.point.x < hi
                        };
                        in_zone(cl, rl) || in_zone(cr, rr)
                    });
                    match band {
                        Some(b) => per_band[b].push(g),
                        None => rest.push(g),
                    }
                }
                if !rest.is_empty() {
                    next.push((rest, piece_color, clip, piece_bg));
                }
                for (b, band_glyphs) in per_band.into_iter().enumerate() {
                    if band_glyphs.is_empty() {
                        continue;
                    }
                    changed = true;
                    let r = rendered[b];
                    let (left, right) = (r.origin.x, r.origin.x + r.size.width);
                    // The proven background under an unselected glyph is the
                    // run's own, under a selected one the highlight.
                    let unselected_bg = if piece_color == unselected { piece_bg } else { None };
                    if let Some(c) = clip_x(clip, f32::NEG_INFINITY, left) {
                        next.push((band_glyphs.clone(), unselected, c, unselected_bg));
                    }
                    if let Some(c) = clip_x(clip, left, right) {
                        next.push((band_glyphs.clone(), selected, c, None));
                    }
                    if let Some(c) = clip_x(clip, right, f32::INFINITY) {
                        next.push((band_glyphs, unselected, c, unselected_bg));
                    }
                }
            }
            pieces = next;
        }

        if let Some((from, to, rendered)) = caret {
            let edge = rendered.origin.x + rendered.size.width * 0.5;
            let (top, bottom) = (to.origin.y, to.origin.y + to.size.height);
            // The band the glide reveals, on the TARGET line: everything from
            // the old caret on a same-line glide; across a wrap, the last em
            // before the target - the glyph the wrapping keystroke typed (the
            // rest of that line was on screen already, so it stays).
            let lo = if same_line(&from, &to) {
                from.origin.x - margin
            } else {
                to.origin.x - margin
            };
            // Across a wrap the caret flies in diagonally; until it has
            // LANDED on the target line the band stays hidden altogether.
            // (On a same-line glide it has "landed" from the start.)
            let landed = (rendered.origin.y - to.origin.y).abs() < to.size.height * 0.5;
            let mut next: Vec<Piece> = Vec::new();
            for (piece_glyphs, piece_color, clip, piece_bg) in pieces {
                let (revealing, rest): (Vec<GlyphInstance>, Vec<GlyphInstance>) =
                    piece_glyphs.into_iter().partition(|g| {
                        on_line(g, top, bottom) && g.point.x >= lo && g.point.x < to.origin.x
                    });
                if !rest.is_empty() {
                    next.push((rest, piece_color, clip, piece_bg));
                }
                if !revealing.is_empty() {
                    changed = true;
                    if !landed {
                        continue;
                    }
                    if let Some(c) = clip_x(clip, f32::NEG_INFINITY, edge) {
                        next.push((revealing, piece_color, c, piece_bg));
                    }
                }
            }
            pieces = next;
        }

        if changed {
            let replacement = pieces
                .into_iter()
                .map(|(glyphs, color, clip, bg)| {
                    (
                        DisplayListItem::Text {
                            glyphs,
                            font_hash,
                            font_size_px: font_size,
                            color,
                            clip_rect: clip.into(),
                            // The pieces share the run's lines.
                            line_box,
                            source_node_index,
                        },
                        bg,
                    )
                })
                .collect();
            dl.splice_item(i, replacement);
        }
    }
}

/// Whether an item may appear in a PATCHED (copied+translated) run. The
/// build step forces nodes emitting anything else into the re-emit set —
/// scroll frames, clips, stacking contexts, virtual views, filters and
/// scrollbars all carry state beyond a rect and must re-emit fresh.
#[must_use]
pub(crate) const fn patchable_item(item: &DisplayListItem) -> bool {
    use DisplayListItem as I;
    matches!(
        item,
        I::Rect { .. }
            | I::SelectionRect { .. }
            | I::CursorRect { .. }
            | I::Border { .. }
            | I::TextLayout { .. }
            | I::Text { .. }
            | I::Underline { .. }
            | I::Strikethrough { .. }
            | I::Overline { .. }
            | I::Image { .. }
            | I::LinearGradient { .. }
            | I::RadialGradient { .. }
            | I::ConicGradient { .. }
            | I::BoxShadow { .. }
            | I::HitTestArea { .. }
            | I::Hyperlink { .. }
            | I::LinkTarget { .. }
            | I::PushTextShadow { .. }
            | I::PopTextShadow
    )
}

/// What a patched build does with the cached run of a box that MOVED since
/// the list was built (`DisplayListGenerator::try_copy_cached_run`, which
/// says why a translated copy is not the item a paint makes). Defined with the
/// other settings of the solver: [`crate::settings::MovedRunPolicy`].
pub use crate::settings::MovedRunPolicy;

/// Which emission site produced a display-list item. See
/// [`DisplayList::layout_node_mapping`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum EmitPhase {
    /// Pushed by the stacking-context walk itself (clips, scroll frames,
    /// scrollable hit areas, scrollbars) — never substituted from cache.
    ScWalk,
    /// Pushed by `paint_node_background_and_border`.
    BgBorder,
    /// Pushed by `paint_node_content`.
    Content,
    /// Pushed by `paint_selections` for the text block whose IFC root is
    /// the box: the highlight rects of the local and the remote ranges and
    /// the selection handles, painted between the box's clips and its
    /// content run. Tagged so that a patch can find the old run of a block
    /// whose selection changed (the drag highlight); never substituted
    /// from a cached list: a build decides it from the selection as it is.
    Selection,
}

impl DisplayList {
    /// THE display-list ↔ DOM identity invariant, checkable after every
    /// build or patch.
    ///
    /// `node_mapping` is how thirty-plus consumers (damage attribution,
    /// pagination break lookup, hit-testing, the coming display-list PATCHING)
    /// resolve an item back to the DOM. A stale or out-of-range id does not
    /// fail — it succeeds at describing the WRONG node, which is the silent
    /// corruption class `assert_dom_ids_are_in_range` documents on the tree
    /// side (a ribbon tab click once repainted rects of unrelated nodes; it
    /// was only caught because an index happened to trip a bounds check).
    /// This is the missing display-list-side counterpart, and the hard gate
    /// the DL-patching work patches AGAINST: every patch must leave this
    /// invariant intact.
    ///
    /// Checks: (1) `node_mapping` covers `items` 1:1; (2) every mapped id
    /// indexes into `styled_dom`; (3) every item's bounds, where it has any,
    /// is finite (a NaN origin poisons every damage union it touches).
    /// Deliberately NOT checked: bounds-within-node-rect — decorations
    /// (shadows, outlines, selection) legitimately paint outside their node.
    ///
    /// # Errors
    /// Returns a message naming the first offending item index.
    pub fn validate_node_mapping(
        &self,
        styled_dom: &StyledDom,
    ) -> core::result::Result<(), String> {
        if self.node_mapping.len() != self.items.len() {
            return Err(format!(
                "node_mapping covers {} items but the list has {}",
                self.node_mapping.len(),
                self.items.len()
            ));
        }
        let dom_len = styled_dom.node_data.as_ref().len();
        for (i, (item, mapping)) in self.items.iter().zip(self.node_mapping.iter()).enumerate() {
            if let Some(node_id) = mapping {
                if node_id.index() >= dom_len {
                    return Err(format!(
                        "item {i} maps to NodeId {} but the DOM has {dom_len} nodes",
                        node_id.index()
                    ));
                }
            }
            if let Some(b) = item.bounds() {
                if !b.origin.x.is_finite()
                    || !b.origin.y.is_finite()
                    || !b.size.width.is_finite()
                    || !b.size.height.is_finite()
                {
                    return Err(format!("item {i} has non-finite bounds {b:?}"));
                }
            }
        }
        Ok(())
    }

    /// Patch text glyph data for a specific layout node without rebuilding
    /// the entire display list. Returns the damage rect covering all
    /// affected text items, or None if no matching items found.
    ///
    /// Used for `GlyphSwap` incremental relayout: glyphs changed but
    /// positions are identical, so only the glyph IDs need updating.
    pub(crate) fn patch_text_glyphs(
        &mut self,
        node_index: usize,
        new_glyphs_by_run: &[Vec<GlyphInstance>],
    ) -> Option<LogicalRect> {
        let mut run_idx = 0;
        let mut damage: Option<LogicalRect> = None;

        for item in &mut self.items {
            if let DisplayListItem::Text {
                ref mut glyphs,
                ref clip_rect,
                source_node_index: Some(src_idx),
                ..
            } = item
            {
                if *src_idx == node_index && run_idx < new_glyphs_by_run.len() {
                    glyphs.clone_from(&new_glyphs_by_run[run_idx]);
                    let bounds = *clip_rect.inner();
                    damage = Some(damage.map_or(bounds, |d| {
                        // rect union (was crate::cpurender::union_rect, which
                        // is gated behind the `cpurender` feature; inlined here
                        // so display-list damage tracking works without it / on WASM)
                        let x = d.origin.x.min(bounds.origin.x);
                        let y = d.origin.y.min(bounds.origin.y);
                        let right =
                            (d.origin.x + d.size.width).max(bounds.origin.x + bounds.size.width);
                        let bottom =
                            (d.origin.y + d.size.height).max(bounds.origin.y + bounds.size.height);
                        LogicalRect {
                            origin: LogicalPosition { x, y },
                            size: LogicalSize {
                                width: right - x,
                                height: bottom - y,
                            },
                        }
                    }));
                    run_idx += 1;
                }
            }
        }

        damage
    }

    /// Bind the solid background rects of `node` that show `shown` to the
    /// colour `key` ([`Self::color_bindings`]): from now on both renderers
    /// paint them in the key's current value. The first frame of a
    /// background fade binds the list it patched, so every later frame is a
    /// property value. Returns how many rects were bound.
    pub fn bind_background_color(&mut self, node: NodeId, shown: ColorU, key: ColorKey) -> usize {
        self.frame_index.clear();
        if self.color_bindings.len() < self.items.len() {
            self.color_bindings.resize(self.items.len(), None);
        }
        let mut bound = 0usize;
        for (idx, item) in self.items.iter().enumerate() {
            if self.node_mapping.get(idx).copied().flatten() != Some(node) {
                continue;
            }
            if matches!(item, DisplayListItem::Rect { color, .. } if *color == shown) {
                self.color_bindings[idx] = Some(key);
                bound += 1;
            }
        }
        bound
    }

    /// Rewrite the `ImageRef` of every `Image` item generated by `node`
    /// without rebuilding the display list, returning the union of the
    /// patched bounds (None if the node produced no image items).
    ///
    /// The single caller is the content chokepoint
    /// (`LayoutWindow::apply_content_change`, paint tier): geometry is
    /// unchanged, only the content identity moves — the backend display-list
    /// diff sees the `ImageRef` id change and damages exactly these bounds.
    /// Patch PAINT COLOURS in place for a node's SUBTREE — the per-tick fast
    /// path of a paint-only `animation` transition. Items attributed (via
    /// `node_mapping`) to a node id in `range` whose colour equals `from`
    /// take `to`; the from-match is what implements inheritance without a
    /// cascade pass (a descendant with its OWN explicit colour differs from
    /// `from` and is untouched). Returns the damage union, `None` when
    /// nothing matched (the caller falls back to a full rebuild).
    ///
    /// `slot` names the painted colour: text (runs and their decorations), a
    /// solid background fill, or one side of a border - a flat Button's face
    /// fade tweens its background AND its four border colours, and one
    /// unpatchable side used to force the whole tick onto a display-list
    /// rebuild plus a whole-DOM restyle per side.
    pub fn patch_paint_colors(
        &mut self,
        range: core::ops::Range<usize>,
        from: ColorU,
        to: ColorU,
        slot: PaintColorSlot,
    ) -> Option<LogicalRect> {
        self.frame_index.clear();
        let patch_text = slot == PaintColorSlot::Text;
        let patch_background = slot == PaintColorSlot::Background;
        let mut damage: Option<LogicalRect> = None;
        let mut grow = |bounds: LogicalRect| {
            damage = Some(damage.map_or(bounds, |d| {
                let x = d.origin.x.min(bounds.origin.x);
                let y = d.origin.y.min(bounds.origin.y);
                let right = (d.origin.x + d.size.width).max(bounds.origin.x + bounds.size.width);
                let bottom = (d.origin.y + d.size.height).max(bounds.origin.y + bounds.size.height);
                LogicalRect {
                    origin: LogicalPosition { x, y },
                    size: LogicalSize {
                        width: right - x,
                        height: bottom - y,
                    },
                }
            }));
        };
        for (idx, item) in self.items.iter_mut().enumerate() {
            let Some(node) = self.node_mapping.get(idx).copied().flatten() else {
                continue;
            };
            if !range.contains(&node.index()) {
                continue;
            }
            match item {
                DisplayListItem::Text {
                    color, clip_rect, ..
                } if patch_text && *color == from => {
                    *color = to;
                    grow(*clip_rect.inner());
                }
                DisplayListItem::Underline { color, bounds, .. }
                | DisplayListItem::Strikethrough { color, bounds, .. }
                    if patch_text && *color == from =>
                {
                    *color = to;
                    grow(*bounds.inner());
                }
                DisplayListItem::Rect { color, bounds, .. }
                    if patch_background && *color == from =>
                {
                    *color = to;
                    grow(*bounds.inner());
                }
                DisplayListItem::Border { colors, bounds, .. } => {
                    // The side's colour as the list carries it: an exact
                    // colour equal to `from` (a token or an unset side does
                    // not match, and the caller rebuilds instead).
                    let hit = match slot {
                        PaintColorSlot::BorderTop => match &mut colors.top {
                            Some(CssPropertyValue::Exact(c)) if c.inner == from => {
                                c.inner = to;
                                true
                            }
                            _ => false,
                        },
                        PaintColorSlot::BorderRight => match &mut colors.right {
                            Some(CssPropertyValue::Exact(c)) if c.inner == from => {
                                c.inner = to;
                                true
                            }
                            _ => false,
                        },
                        PaintColorSlot::BorderBottom => match &mut colors.bottom {
                            Some(CssPropertyValue::Exact(c)) if c.inner == from => {
                                c.inner = to;
                                true
                            }
                            _ => false,
                        },
                        PaintColorSlot::BorderLeft => match &mut colors.left {
                            Some(CssPropertyValue::Exact(c)) if c.inner == from => {
                                c.inner = to;
                                true
                            }
                            _ => false,
                        },
                        PaintColorSlot::Text | PaintColorSlot::Background => false,
                    };
                    if hit {
                        grow(*bounds.inner());
                    }
                }
                _ => {}
            }
        }
        damage
    }

    /// Patch a node's BACKGROUND in place, layer by layer - the per-tick fast
    /// path of a fade between two backgrounds of one shape: a gradient face
    /// (flora paints its faces as two-stop gradients, `themes::decl::face`) or
    /// a list of colour layers. Every item `node` paints for a layer of `from`
    /// takes the layer of `to` at the same position: a colour layer is a
    /// `Rect`, a gradient layer its gradient item. Neither item's bounds depend
    /// on the layer's colours, so only the paint moves and the backend's
    /// display-list diff damages exactly these items.
    ///
    /// Only the node's OWN items are rewritten: a background is not
    /// inherited, so a descendant painting an equal face paints its own.
    ///
    /// Returns the damage union, or `None` when the list cannot be patched and
    /// the caller must rebuild it: the two lists do not pair up kind for kind,
    /// a layer is an image (where its tiles go may depend on what it shows),
    /// two layers of `from` are equal (the match could not tell their items
    /// apart), or a layer that changes paints nothing this walk can find (a
    /// transparent colour is not drawn at all).
    pub fn patch_background_layers(
        &mut self,
        node: NodeId,
        from: &[azul_css::props::style::StyleBackgroundContent],
        to: &[azul_css::props::style::StyleBackgroundContent],
    ) -> Option<LogicalRect> {
        self.frame_index.clear();
        use azul_css::props::style::StyleBackgroundContent as B;
        if from.is_empty() || from.len() != to.len() {
            return None;
        }
        for (i, pair) in from.iter().zip(to).enumerate() {
            let same_kind = matches!(
                pair,
                (B::Color(_), B::Color(_))
                    | (B::LinearGradient(_), B::LinearGradient(_))
                    | (B::RadialGradient(_), B::RadialGradient(_))
                    | (B::ConicGradient(_), B::ConicGradient(_))
            );
            if !same_kind || from[..i].contains(pair.0) {
                return None;
            }
        }
        let mut found = vec![false; from.len()];
        let mut damage: Option<LogicalRect> = None;
        for (idx, item) in self.items.iter_mut().enumerate() {
            if self.node_mapping.get(idx).copied().flatten() != Some(node) {
                continue;
            }
            let bounds = match item {
                DisplayListItem::Rect { color, bounds, .. } => {
                    let Some(i) = from.iter().position(|f| *f == B::Color(*color)) else {
                        continue;
                    };
                    let B::Color(next) = &to[i] else {
                        continue;
                    };
                    *color = *next;
                    found[i] = true;
                    *bounds.inner()
                }
                DisplayListItem::LinearGradient {
                    gradient, bounds, ..
                } => {
                    let Some(i) = from
                        .iter()
                        .position(|f| matches!(f, B::LinearGradient(g) if g == gradient))
                    else {
                        continue;
                    };
                    let B::LinearGradient(next) = &to[i] else {
                        continue;
                    };
                    *gradient = next.clone();
                    found[i] = true;
                    *bounds.inner()
                }
                DisplayListItem::RadialGradient {
                    gradient, bounds, ..
                } => {
                    let Some(i) = from
                        .iter()
                        .position(|f| matches!(f, B::RadialGradient(g) if g == gradient))
                    else {
                        continue;
                    };
                    let B::RadialGradient(next) = &to[i] else {
                        continue;
                    };
                    *gradient = next.clone();
                    found[i] = true;
                    *bounds.inner()
                }
                DisplayListItem::ConicGradient {
                    gradient, bounds, ..
                } => {
                    let Some(i) = from
                        .iter()
                        .position(|f| matches!(f, B::ConicGradient(g) if g == gradient))
                    else {
                        continue;
                    };
                    let B::ConicGradient(next) = &to[i] else {
                        continue;
                    };
                    *gradient = next.clone();
                    found[i] = true;
                    *bounds.inner()
                }
                _ => continue,
            };
            damage = Some(damage.map_or(bounds, |d| {
                let x = d.origin.x.min(bounds.origin.x);
                let y = d.origin.y.min(bounds.origin.y);
                let right = (d.origin.x + d.size.width).max(bounds.origin.x + bounds.size.width);
                let bottom = (d.origin.y + d.size.height).max(bounds.origin.y + bounds.size.height);
                LogicalRect {
                    origin: LogicalPosition { x, y },
                    size: LogicalSize {
                        width: right - x,
                        height: bottom - y,
                    },
                }
            }));
        }
        // A layer that moves must have been found: one the walk missed would
        // keep painting its old face while the rest of the background fades.
        let missed = from
            .iter()
            .zip(to)
            .zip(&found)
            .any(|((f, t), seen)| !*seen && f != t);
        if missed {
            return None;
        }
        Some(damage.unwrap_or_else(LogicalRect::zero))
    }

    /// Point the image items of a background layer at a new frame of its
    /// render callback: every `Image` item painted for `node` (`None`: the
    /// canvas) that draws one of `replaced` - the callback the layer
    /// declares, or the layer's frame before this one. Their geometry stays,
    /// so the backend's display-list diff damages exactly them; the union of
    /// their bounds is returned, `None` when no item paints the layer
    /// (`LayoutWindow::apply_content_change`, the background arm).
    pub fn patch_background_image(
        &mut self,
        node: Option<NodeId>,
        replaced: &[ImageRefHash],
        image: &ImageRef,
    ) -> Option<LogicalRect> {
        self.patch_images(
            |item_node, current| item_node == node && replaced.contains(&current.get_hash()),
            image,
        )
    }

    /// Point every `Image` item painted for `node` at `image` (a node's
    /// swapped image or its callback's frame); the union of their bounds is
    /// returned, `None` when the node paints no image.
    pub fn patch_node_image(&mut self, node: NodeId, image: &ImageRef) -> Option<LogicalRect> {
        self.patch_images(|item_node, _| item_node == Some(node), image)
    }

    /// Point the `Image` items `wanted` picks (by the node an item is painted
    /// for and the image it draws now) at `image`, and return the union of
    /// their bounds.
    fn patch_images(
        &mut self,
        wanted: impl Fn(Option<NodeId>, &ImageRef) -> bool,
        image: &ImageRef,
    ) -> Option<LogicalRect> {
        self.frame_index.clear();
        let mut damage: Option<LogicalRect> = None;

        for (idx, item) in self.items.iter_mut().enumerate() {
            let DisplayListItem::Image {
                bounds,
                image: item_image,
                ..
            } = item
            else {
                continue;
            };
            if !wanted(self.node_mapping.get(idx).copied().flatten(), &*item_image) {
                continue;
            }
            *item_image = image.clone();
            let bounds = *bounds.inner();
            damage = Some(damage.map_or(bounds, |d| {
                let x = d.origin.x.min(bounds.origin.x);
                let y = d.origin.y.min(bounds.origin.y);
                let right = (d.origin.x + d.size.width).max(bounds.origin.x + bounds.size.width);
                let bottom =
                    (d.origin.y + d.size.height).max(bounds.origin.y + bounds.size.height);
                LogicalRect {
                    origin: LogicalPosition { x, y },
                    size: LogicalSize {
                        width: right - x,
                        height: bottom - y,
                    },
                }
            }));
        }

        damage
    }

    /// Compute a damage rect from the difference between old and new text
    /// layout results, starting from a given line index.
    #[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
    pub(crate) fn compute_text_damage_rect(
        old_items: &[PositionedItem],
        new_items: &[PositionedItem],
        container_origin: LogicalPosition,
        affected_line: usize,
    ) -> LogicalRect {
        let expand = |items: &[PositionedItem]| -> (f32, f32, f32, f32) {
            let mut lx = f32::MAX;
            let mut ly = f32::MAX;
            let mut rx = f32::MIN;
            let mut ry = f32::MIN;
            for item in items {
                if item.line_index >= affected_line {
                    let bounds = item.item.bounds();
                    let x = container_origin.x + item.position.x;
                    let y = container_origin.y + item.position.y;
                    lx = lx.min(x);
                    ly = ly.min(y);
                    rx = rx.max(x + bounds.width);
                    ry = ry.max(y + bounds.height);
                }
            }
            (lx, ly, rx, ry)
        };

        let (olx, oly, orx, ory) = expand(old_items);
        let (nlx, nly, nrx, nry) = expand(new_items);
        let min_x = olx.min(nlx);
        let min_y = oly.min(nly);
        let max_x = orx.max(nrx);
        let max_y = ory.max(nry);

        if min_x > max_x || min_y > max_y {
            return LogicalRect::default();
        }

        LogicalRect {
            origin: LogicalPosition { x: min_x, y: min_y },
            size: LogicalSize {
                width: max_x - min_x,
                height: max_y - min_y,
            },
        }
    }

    /// Generates a JSON representation of the display list for debugging.
    /// This includes clip chain analysis showing how clips are stacked.
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
    #[must_use]
    pub fn to_debug_json(&self) -> String {
        use std::fmt::Write;
        let mut json = String::new();
        writeln!(json, "{{").unwrap();
        writeln!(json, "  \"total_items\": {},", self.items.len()).unwrap();
        writeln!(json, "  \"items\": [").unwrap();

        let mut clip_depth = 0i32;
        let mut scroll_depth = 0i32;
        let mut stacking_depth = 0i32;

        for (i, item) in self.items.iter().enumerate() {
            let comma = if i < self.items.len() - 1 { "," } else { "" };
            let node_id = self.node_mapping.get(i).and_then(|n| *n);

            match item {
                DisplayListItem::PushClip {
                    bounds,
                    border_radius,
                } => {
                    clip_depth += 1;
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"PushClip\",").unwrap();
                    writeln!(json, "      \"clip_depth\": {clip_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth\": {scroll_depth},").unwrap();
                    writeln!(
                        json,
                        "      \"bounds\": {{ \"x\": {:.1}, \"y\": {:.1}, \"w\": {:.1}, \"h\": \
                         {:.1} }},",
                        bounds.0.origin.x,
                        bounds.0.origin.y,
                        bounds.0.size.width,
                        bounds.0.size.height
                    )
                    .unwrap();
                    writeln!(
                        json,
                        "      \"border_radius\": {{ \"tl\": {:.1}, \"tr\": {:.1}, \"bl\": {:.1}, \
                         \"br\": {:.1} }},",
                        border_radius.top_left,
                        border_radius.top_right,
                        border_radius.bottom_left,
                        border_radius.bottom_right
                    )
                    .unwrap();
                    writeln!(json, "      \"node_id\": {node_id:?}").unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
                DisplayListItem::PopClip => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"PopClip\",").unwrap();
                    writeln!(json, "      \"clip_depth_before\": {clip_depth},").unwrap();
                    writeln!(json, "      \"clip_depth_after\": {}", clip_depth - 1).unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                    clip_depth -= 1;
                }
                DisplayListItem::PushScrollFrame {
                    clip_bounds,
                    content_size,
                    scroll_id,
                } => {
                    scroll_depth += 1;
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"PushScrollFrame\",").unwrap();
                    writeln!(json, "      \"clip_depth\": {clip_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth\": {scroll_depth},").unwrap();
                    writeln!(
                        json,
                        "      \"clip_bounds\": {{ \"x\": {:.1}, \"y\": {:.1}, \"w\": {:.1}, \
                         \"h\": {:.1} }},",
                        clip_bounds.0.origin.x,
                        clip_bounds.0.origin.y,
                        clip_bounds.0.size.width,
                        clip_bounds.0.size.height
                    )
                    .unwrap();
                    writeln!(
                        json,
                        "      \"content_size\": {{ \"w\": {:.1}, \"h\": {:.1} }},",
                        content_size.width, content_size.height
                    )
                    .unwrap();
                    writeln!(json, "      \"scroll_id\": {scroll_id},").unwrap();
                    writeln!(json, "      \"node_id\": {node_id:?}").unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
                DisplayListItem::PopScrollFrame => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"PopScrollFrame\",").unwrap();
                    writeln!(json, "      \"scroll_depth_before\": {scroll_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth_after\": {}", scroll_depth - 1).unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                    scroll_depth -= 1;
                }
                DisplayListItem::PushStackingContext { z_index, bounds } => {
                    stacking_depth += 1;
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"PushStackingContext\",").unwrap();
                    writeln!(json, "      \"stacking_depth\": {stacking_depth},").unwrap();
                    writeln!(json, "      \"z_index\": {z_index},").unwrap();
                    writeln!(
                        json,
                        "      \"bounds\": {{ \"x\": {:.1}, \"y\": {:.1}, \"w\": {:.1}, \"h\": \
                         {:.1} }}",
                        bounds.0.origin.x,
                        bounds.0.origin.y,
                        bounds.0.size.width,
                        bounds.0.size.height
                    )
                    .unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
                DisplayListItem::PopStackingContext => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"PopStackingContext\",").unwrap();
                    writeln!(json, "      \"stacking_depth_before\": {stacking_depth},").unwrap();
                    writeln!(
                        json,
                        "      \"stacking_depth_after\": {}",
                        stacking_depth - 1
                    )
                    .unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                    stacking_depth -= 1;
                }
                DisplayListItem::Rect {
                    bounds,
                    color,
                    border_radius,
                } => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"Rect\",").unwrap();
                    writeln!(json, "      \"clip_depth\": {clip_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth\": {scroll_depth},").unwrap();
                    writeln!(
                        json,
                        "      \"bounds\": {{ \"x\": {:.1}, \"y\": {:.1}, \"w\": {:.1}, \"h\": \
                         {:.1} }},",
                        bounds.0.origin.x,
                        bounds.0.origin.y,
                        bounds.0.size.width,
                        bounds.0.size.height
                    )
                    .unwrap();
                    writeln!(
                        json,
                        "      \"color\": \"rgba({},{},{},{})\",",
                        color.r, color.g, color.b, color.a
                    )
                    .unwrap();
                    writeln!(json, "      \"node_id\": {node_id:?}").unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
                DisplayListItem::Border { bounds, .. } => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"Border\",").unwrap();
                    writeln!(json, "      \"clip_depth\": {clip_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth\": {scroll_depth},").unwrap();
                    writeln!(
                        json,
                        "      \"bounds\": {{ \"x\": {:.1}, \"y\": {:.1}, \"w\": {:.1}, \"h\": \
                         {:.1} }},",
                        bounds.0.origin.x,
                        bounds.0.origin.y,
                        bounds.0.size.width,
                        bounds.0.size.height
                    )
                    .unwrap();
                    writeln!(json, "      \"node_id\": {node_id:?}").unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
                DisplayListItem::ScrollBarStyled { info } => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"ScrollBarStyled\",").unwrap();
                    writeln!(json, "      \"clip_depth\": {clip_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth\": {scroll_depth},").unwrap();
                    writeln!(json, "      \"orientation\": \"{:?}\",", info.orientation).unwrap();
                    writeln!(
                        json,
                        "      \"bounds\": {{ \"x\": {:.1}, \"y\": {:.1}, \"w\": {:.1}, \"h\": \
                         {:.1} }}",
                        info.bounds.0.origin.x,
                        info.bounds.0.origin.y,
                        info.bounds.0.size.width,
                        info.bounds.0.size.height
                    )
                    .unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
                DisplayListItem::Text {
                    glyphs,
                    font_size_px,
                    clip_rect,
                    source_node_index,
                    ..
                } => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(json, "      \"type\": \"Text\",").unwrap();
                    writeln!(json, "      \"clip_depth\": {clip_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth\": {scroll_depth},").unwrap();
                    writeln!(json, "      \"glyphs\": {},", glyphs.len()).unwrap();
                    writeln!(json, "      \"font_size_px\": {font_size_px},").unwrap();
                    writeln!(
                        json,
                        "      \"clip_rect\": {{ \"x\": {:.1}, \"y\": {:.1}, \"w\": {:.1}, \"h\": \
                         {:.1} }},",
                        clip_rect.0.origin.x,
                        clip_rect.0.origin.y,
                        clip_rect.0.size.width,
                        clip_rect.0.size.height
                    )
                    .unwrap();
                    writeln!(json, "      \"source_node_index\": {source_node_index:?},").unwrap();
                    writeln!(json, "      \"node_id\": {node_id:?}").unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
                _ => {
                    writeln!(json, "    {{").unwrap();
                    writeln!(json, "      \"index\": {i},").unwrap();
                    writeln!(
                        json,
                        "      \"type\": \"{:?}\",",
                        std::mem::discriminant(item)
                    )
                    .unwrap();
                    writeln!(json, "      \"clip_depth\": {clip_depth},").unwrap();
                    writeln!(json, "      \"scroll_depth\": {scroll_depth},").unwrap();
                    writeln!(json, "      \"node_id\": {node_id:?}").unwrap();
                    writeln!(json, "    }}{comma}").unwrap();
                }
            }
        }

        writeln!(json, "  ],").unwrap();
        writeln!(json, "  \"final_clip_depth\": {clip_depth},").unwrap();
        writeln!(json, "  \"final_scroll_depth\": {scroll_depth},").unwrap();
        writeln!(json, "  \"final_stacking_depth\": {stacking_depth},").unwrap();
        writeln!(
            json,
            "  \"balanced\": {}",
            clip_depth == 0 && scroll_depth == 0 && stacking_depth == 0
        )
        .unwrap();
        writeln!(json, "}}").unwrap();

        json
    }
}

/// How an SVG shape's outline is stroked besides its colour and width (SVG 2
/// s13.5): the caps, the joins and the dash pattern, in the shape's user
/// space. Each from the shape's own attribute, else from the nearest `<g>` or
/// `<svg>` above it that sets one (they inherit); else the initial value:
/// `butt` caps, `miter` joins with a limit of 4, a solid line.
/// The path an image mask was rasterised from.
///
/// A raster mask has the resolution it was made at. A renderer that can clip to
/// a path - a PDF writer, a vector exporter - uses this instead and gets an edge
/// that is sharp at any zoom. Mapped into the item's `bounds` exactly as a
/// [`DisplayListItem::StrokedPath`] is.
#[derive(Debug, Clone, PartialEq)]
pub struct MaskGeometry {
    /// The path, in the user space `view_box` describes, with the transforms of
    /// the shape and its groups applied.
    pub path: azul_core::svg::SvgMultiPolygon,
    /// `(min_x, min_y, width, height)` of the enclosing `<svg>`, or `None`
    /// when the geometry is already in px relative to `bounds`.
    pub view_box: Option<(f32, f32, f32, f32)>,
    /// The even-odd fill rule decides what is inside; non-zero otherwise.
    pub even_odd: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrokeOutline {
    /// The shape at both ends of an open subpath and of every dash.
    pub cap: azul_core::svg::SvgLineCap,
    /// The shape at each corner.
    pub join: azul_core::svg::SvgLineJoin,
    /// How long a miter may grow, in stroke widths, before it is cut.
    pub miter_limit: f32,
    /// `(dash, gap)` lengths; empty for a solid line.
    pub dashes: Vec<(f32, f32)>,
    /// How far into the pattern the line starts.
    pub dash_offset: f32,
}

impl Default for StrokeOutline {
    fn default() -> Self {
        Self {
            cap: azul_core::svg::SvgLineCap::Butt,
            join: azul_core::svg::SvgLineJoin::Miter,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
        }
    }
}

impl StrokeOutline {
    /// The outline of the SVG shape `node` (its kept presentation
    /// attributes, inherited through its groups).
    #[must_use]
    pub fn of(styled_dom: &StyledDom, node: NodeId) -> Self {
        use azul_core::{
            layout_inputs::LayoutAttribute,
            svg::{SvgLineCap, SvgLineJoin},
        };
        let lookup = |attribute: LayoutAttribute| {
            super::svg::inherited_svg_attribute(styled_dom, node, attribute)
        };
        let number = |attribute: LayoutAttribute| {
            lookup(attribute)
                .and_then(|v| v.trim().trim_end_matches("px").trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
        };
        let cap = match lookup(LayoutAttribute::SvgStrokeLinecap).as_deref().map(str::trim) {
            Some("round") => SvgLineCap::Round,
            Some("square") => SvgLineCap::Square,
            _ => SvgLineCap::Butt,
        };
        let join = match lookup(LayoutAttribute::SvgStrokeLinejoin).as_deref().map(str::trim) {
            Some("round") => SvgLineJoin::Round,
            Some("bevel") => SvgLineJoin::Bevel,
            Some("miter-clip") => SvgLineJoin::MiterClip,
            // `miter`, and `arcs`, which falls back to it.
            _ => SvgLineJoin::Miter,
        };
        Self {
            cap,
            join,
            miter_limit: number(LayoutAttribute::SvgStrokeMiterlimit)
                .filter(|m| *m >= 1.0)
                .unwrap_or(4.0),
            dashes: parse_dash_array(lookup(LayoutAttribute::SvgStrokeDasharray).as_deref()),
            dash_offset: number(LayoutAttribute::SvgStrokeDashoffset).unwrap_or(0.0),
        }
    }

    /// The outline with its lengths scaled by `scale` (a user space mapped
    /// into its parent's).
    #[must_use]
    pub fn scaled(self, scale: f32) -> Self {
        Self {
            dashes: self
                .dashes
                .iter()
                .map(|(dash, gap)| (dash * scale, gap * scale))
                .collect(),
            dash_offset: self.dash_offset * scale,
            ..self
        }
    }

    /// A hash of the outline, for the stroke mask memo.
    #[must_use]
    pub fn memo_hash(&self) -> u64 {
        use core::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.cap.hash(&mut h);
        self.join.hash(&mut h);
        self.miter_limit.to_bits().hash(&mut h);
        for (dash, gap) in &self.dashes {
            dash.to_bits().hash(&mut h);
            gap.to_bits().hash(&mut h);
        }
        self.dash_offset.to_bits().hash(&mut h);
        h.finish()
    }
}

/// `stroke-dasharray` as `(dash, gap)` pairs (SVG 2 s13.5.6): lengths
/// separated by commas and / or spaces, an odd list repeated to make it even.
/// Empty - a solid line - for `none`, a negative or unreadable entry, or a
/// pattern whose lengths sum to (almost) zero; at most 16 pairs, as many as
/// the dasher holds.
fn parse_dash_array(value: Option<&str>) -> Vec<(f32, f32)> {
    let Some(value) = value.map(str::trim) else {
        return Vec::new();
    };
    if value.is_empty() || value == "none" {
        return Vec::new();
    }
    let mut lengths = Vec::new();
    for part in value.split(|c: char| c == ',' || c.is_whitespace()) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.trim_end_matches("px").parse::<f32>() {
            Ok(v) if v.is_finite() && v >= 0.0 => lengths.push(v),
            _ => return Vec::new(),
        }
    }
    if lengths.len() % 2 == 1 {
        lengths.extend_from_within(..);
    }
    let period: f32 = lengths.iter().sum();
    if period < 1e-3 || lengths.len() > 32 {
        return Vec::new();
    }
    lengths.as_chunks::<2>().0.iter().map(|p| (*p).into()).collect()
}

/// A command in the display list. Can be either a drawing primitive or a
/// state-management instruction for the renderer's graphics context.
#[derive(Debug, Clone)]
pub enum DisplayListItem {
    // Drawing Primitives
    /// A filled rectangle with optional rounded corners.
    /// Used for backgrounds, colored boxes, and other solid fills.
    Rect {
        /// The rectangle bounds in absolute window coordinates
        bounds: WindowLogicalRect,
        /// The fill color (RGBA)
        color: ColorU,
        /// Corner radii for rounded rectangles
        border_radius: BorderRadius,
    },
    /// A selection highlight rectangle (e.g., for text selection).
    /// Rendered behind text to show selected regions.
    SelectionRect {
        /// The rectangle bounds in absolute window coordinates
        bounds: WindowLogicalRect,
        /// Corner radii for rounded selection
        border_radius: BorderRadius,
        /// The selection highlight color (typically semi-transparent)
        color: ColorU,
    },
    /// A text cursor (caret) rectangle.
    /// Typically a thin vertical line indicating text insertion point.
    CursorRect {
        /// The cursor bounds (usually narrow width)
        bounds: WindowLogicalRect,
        /// The cursor color
        color: ColorU,
    },
    /// A CSS border with per-side widths, colors, and styles.
    /// Supports different styles per side (solid, dashed, dotted, etc.).
    Border {
        /// The border-box bounds
        bounds: WindowLogicalRect,
        /// Border widths for each side
        widths: StyleBorderWidths,
        /// Border colors for each side
        colors: StyleBorderColors,
        /// Border styles for each side (solid, dashed, etc.)
        styles: StyleBorderStyles,
        /// Corner radii for rounded borders
        border_radius: StyleBorderRadius,
    },
    /// Text layout with full metadata (for PDF, accessibility, etc.)
    /// This is pushed BEFORE the individual Text items and contains
    /// the original text, glyph-to-unicode mapping, and positioning info
    TextLayout {
        layout: Arc<dyn std::any::Any + Send + Sync>, // Type-erased UnifiedLayout
        bounds: WindowLogicalRect,
        font_hash: FontHash,
        font_size_px: f32,
        color: ColorU,
    },
    /// Text rendered with individual glyph positioning (for simple renderers)
    Text {
        glyphs: Vec<GlyphInstance>,
        font_hash: FontHash,
        font_size_px: f32,
        color: ColorU,
        /// What the run is PAINTED under. On an axis that clips (`overflow`
        /// hidden, scroll or auto) this is the box's content edge. On a visible
        /// axis it is wider than the lines by an allowance for glyph ink, which
        /// reaches past the advances and past the line box: a descender under a
        /// `line-height: 1` line, a side bearing, an italic overhang.
        clip_rect: WindowLogicalRect,
        /// The lines of the inline formatting context this run belongs to: what
        /// pagination must not cut through (`atomic_lines`, widows and orphans,
        /// the avoid-range of the node), and the item's [`Self::bounds`]. Never
        /// widened for ink, or the ranges of neighbouring lines would overlap
        /// (azul#478).
        line_box: WindowLogicalRect,
        /// Layout node index that produced this text run.
        /// Enables patching glyphs without full display list regeneration.
        source_node_index: Option<usize>,
    },
    /// Underline decoration for text (CSS text-decoration: underline)
    Underline {
        bounds: WindowLogicalRect,
        color: ColorU,
        thickness: f32,
    },
    /// Strikethrough decoration for text (CSS text-decoration: line-through)
    Strikethrough {
        bounds: WindowLogicalRect,
        color: ColorU,
        thickness: f32,
    },
    /// Overline decoration for text (CSS text-decoration: overline)
    Overline {
        bounds: WindowLogicalRect,
        color: ColorU,
        thickness: f32,
    },
    Image {
        bounds: WindowLogicalRect,
        image: ImageRef,
        border_radius: BorderRadius,
    },
    /// A dedicated primitive for a scrollbar with optional GPU-animated opacity.
    /// This is a simple single-color scrollbar used for basic rendering.
    ScrollBar {
        bounds: WindowLogicalRect,
        color: ColorU,
        orientation: ScrollbarOrientation,
        /// Optional opacity key for GPU-side fading animation.
        /// If present, the renderer will use this key to look up dynamic opacity.
        /// If None, the alpha channel of `color` is used directly.
        opacity_key: Option<OpacityKey>,
        /// Optional hit-test ID for `WebRender` hit-testing.
        /// If present, allows event handlers to identify which scrollbar component was clicked.
        hit_id: Option<azul_core::hit_test::ScrollbarHitId>,
    },
    /// A fully styled scrollbar with separate track, thumb, and optional buttons.
    /// Used when CSS scrollbar properties are specified.
    ScrollBarStyled {
        /// Complete drawing information for all scrollbar components
        info: Box<ScrollbarDrawInfo>,
    },

    /// An embedded `VirtualView` that references a child DOM with its own display list.
    /// The renderer will look up the child display list by `child_dom_id` and
    /// render it within the bounds. The `VirtualView` viewport is rendered in parent
    /// coordinate space (NOT inside a scroll frame) so it stays stationary.
    /// Scroll offset is communicated to the `VirtualView` callback, not via `WebRender`.
    VirtualView {
        /// The `DomId` of the child DOM (similar to webrender's `pipeline_id`)
        child_dom_id: DomId,
        /// The bounds where the `VirtualView` should be rendered
        bounds: WindowLogicalRect,
        /// The clip rect for the `VirtualView` content
        clip_rect: WindowLogicalRect,
        /// How far to shift the child content inside `bounds`, in logical px:
        /// `materialized_window_origin - current_scroll_offset`.
        ///
        /// This is what makes a `VirtualView` SCROLL rather than merely
        /// re-materialize. It is deliberately derived from the materialized
        /// window's origin and the live scroll offset ONLY — never from the
        /// virtual document size — so refining the document estimate (as
        /// background pagination lands) resizes the scrollbar and moves
        /// nothing on screen.
        content_offset: LogicalPosition,
    },

    /// Placeholder emitted during display list generation for `VirtualView` nodes.
    /// `window.rs` replaces this with a real `VirtualView` item after invoking
    /// the `VirtualView` callback. This avoids the need for post-hoc scroll frame
    /// scanning — `window.rs` simply finds the placeholder by `node_id`.
    ///
    /// Unlike regular scrollable nodes, `VirtualView` nodes do NOT get a
    /// PushScrollFrame/PopScrollFrame pair. Scroll state is managed by
    /// `ScrollManager` and passed to the `VirtualView` callback as `scroll_offset`.
    VirtualViewPlaceholder {
        /// The DOM `NodeId` of the `VirtualView` element in the parent DOM
        node_id: NodeId,
        /// The layout bounds of the `VirtualView` container
        bounds: WindowLogicalRect,
        /// The clip rect (same as bounds initially, may be adjusted)
        clip_rect: WindowLogicalRect,
    },

    /// The rect a native web view is shown in (`<webview>`,
    /// `NodeType::WebView`): its node's CONTENT box, in this list's
    /// coordinates like every other item - so the scroll frames and clips it
    /// sits in move and cut it exactly as they do the boxes around it.
    ///
    /// It paints NOTHING. The platform's web view is a native child view the
    /// window composites over its own content; this item reserves its place
    /// and tells the window backend where that place is right now
    /// (`crate::headless::painted_webviews` resolves it against the live
    /// scroll offsets and the enclosing clips, every frame).
    WebView {
        /// The `<webview>` node.
        node_id: NodeId,
        /// Its content box.
        bounds: WindowLogicalRect,
    },

    // --- State-Management Commands ---
    /// Pushes a new clipping rectangle onto the renderer's clip stack.
    /// All subsequent primitives will be clipped by this rect until a `PopClip`.
    PushClip {
        bounds: WindowLogicalRect,
        border_radius: BorderRadius,
    },
    /// Pops the current clip from the renderer's clip stack.
    PopClip,

    /// Pushes an image-based clip mask onto the renderer's clip stack.
    /// The mask image should be R8 format: white (255) = visible, black (0) = clipped.
    /// All subsequent primitives will be masked until `PopImageMaskClip`.
    PushImageMaskClip {
        /// The bounds of the element being clipped
        bounds: WindowLogicalRect,
        /// The mask image (R8 format). `None` when the mask is a path and the
        /// build has no rasteriser to turn it into an image: a renderer that
        /// clips to `geometry` still clips, one that needs the image does not.
        mask_image: Option<ImageRef>,
        /// The rect within which the mask is applied
        mask_rect: WindowLogicalRect,
        /// The path the mask was made from, for a renderer that clips to paths.
        /// `None` for a mask that is an image to begin with.
        geometry: Option<MaskGeometry>,
    },
    /// Pops the current image mask clip from the renderer's clip stack.
    PopImageMaskClip,

    /// A STROKED vector path - SVG's `stroke`, and the PDF model's second
    /// paint operator.
    ///
    /// Not a `Border`: a border follows the box, a stroke follows the
    /// GEOMETRY. Drawing a stroked outline as a rectangle inside the shape's
    /// own clip leaves a hairline at the corners and nothing anywhere else,
    /// which is what a line drawn with `fill="none"` looked like.
    ///
    /// The geometry is carried in USER SPACE with the `<svg>`'s `view_box`, so
    /// the renderer maps it into `bounds` itself - a stroke scaled by
    /// pre-transforming the points would scale the WIDTH with them, and a 2px
    /// rule in a 16-unit icon would come out 8px wide in a 64px slot.
    ///
    /// A CPU renderer strokes this directly; a GPU one rasterises it into a
    /// mask and paints `color` through it.
    StrokedPath {
        /// The box the geometry maps into, in absolute window coordinates.
        bounds: WindowLogicalRect,
        /// The path, in the user space `view_box` describes.
        path: azul_core::svg::SvgMultiPolygon,
        /// `(min_x, min_y, width, height)` of the enclosing `<svg>`, or `None`
        /// when the geometry is already in window-logical px.
        view_box: Option<(f32, f32, f32, f32)>,
        /// The stroke colour.
        color: ColorU,
        /// The stroke width, in the same user space as the geometry.
        width: f32,
        /// The caps, joins and dash pattern, in that user space too.
        outline: StrokeOutline,
        /// The stroke, pre-rasterised as an R8 coverage mask over `bounds`.
        ///
        /// For the GPU backend, which has no vector rasteriser: it paints
        /// `color` through this mask. The CPU backend IGNORES it and strokes
        /// the real outline, which has no resolution ceiling. `None` when the
        /// build has no rasteriser at all - the CPU path still draws, the GPU
        /// path draws nothing rather than something wrong.
        mask: Option<ImageRef>,
    },

    /// Defines a scrollable area. This is a specialized clip that also
    /// establishes a new coordinate system for its children, which can be offset.
    PushScrollFrame {
        /// The clip rect in the parent's coordinate space.
        clip_bounds: WindowLogicalRect,
        /// The total size of the scrollable content.
        content_size: LogicalSize,
        /// An ID for the renderer to track this scrollable area between frames.
        scroll_id: LocalScrollId,
    },
    /// Pops the current scroll frame.
    PopScrollFrame,

    /// Pushes a new stacking context for proper z-index layering.
    /// All subsequent primitives until `PopStackingContext` will be in this stacking context.
    PushStackingContext {
        /// The z-index for this stacking context (for debugging/validation)
        z_index: i32,
        /// The bounds of the stacking context root element
        bounds: WindowLogicalRect,
    },
    /// Pops the current stacking context.
    PopStackingContext,

    /// Pushes a reference frame with a GPU-accelerated transform.
    /// Used for CSS transforms and drag visual offsets.
    /// Creates a new spatial coordinate system for all children.
    PushReferenceFrame {
        /// The transform key for GPU-animated property binding
        transform_key: TransformKey,
        /// The initial transform value (identity for drag, computed for CSS transform)
        initial_transform: ComputedTransform3D,
        /// The bounds of the reference frame (origin = transform origin)
        bounds: WindowLogicalRect,
    },
    /// Pops the current reference frame.
    PopReferenceFrame,

    /// Defines a region for hit-testing.
    HitTestArea {
        bounds: WindowLogicalRect,
        tag: DisplayListTagId, // This would be a renderer-agnostic ID type
    },

    /// The area of a hyperlink, an `<a>` with a non-empty `href`: the border
    /// box of a link that is a box of its own, or the part of a link that is
    /// an inline box on one line (one item per line it spans). Paints
    /// nothing.
    ///
    /// Only a paged list carries it (the fragmentation context is set, as for
    /// [`Self::TextLayout`]): the slicer clips and moves it with the content it
    /// covers, and a PDF writer turns it into a link annotation on the page it
    /// lands on. A screen list has none.
    Hyperlink {
        bounds: WindowLogicalRect,
        /// The `href` as written: a URL, or `#id` for a [`Self::LinkTarget`]
        /// of the same document.
        href: AzString,
    },
    /// Where an element begins that a link of the same document points at
    /// (`<a href="#id">`): its border box, or its part on the first line it
    /// is on when it is an inline box. Paints nothing; paged lists only, like
    /// [`Self::Hyperlink`].
    LinkTarget {
        bounds: WindowLogicalRect,
        /// The element's `id`, without the `#`.
        id: AzString,
    },

    // --- Gradient Primitives ---
    /// A linear gradient fill.
    LinearGradient {
        bounds: WindowLogicalRect,
        gradient: LinearGradient,
        border_radius: BorderRadius,
    },
    /// A radial gradient fill.
    RadialGradient {
        bounds: WindowLogicalRect,
        gradient: RadialGradient,
        border_radius: BorderRadius,
    },
    /// A conic (angular) gradient fill.
    ConicGradient {
        bounds: WindowLogicalRect,
        gradient: ConicGradient,
        border_radius: BorderRadius,
    },

    // --- Shadow Effects ---
    /// A box shadow (either outset or inset).
    BoxShadow {
        bounds: WindowLogicalRect,
        shadow: StyleBoxShadow,
        border_radius: BorderRadius,
    },

    // --- Filter Effects ---
    /// Push a filter effect that applies to subsequent content.
    PushFilter {
        bounds: WindowLogicalRect,
        filters: Vec<StyleFilter>,
    },
    /// Pop a previously pushed filter.
    PopFilter,

    /// Push a backdrop filter (applies to content behind the element).
    PushBackdropFilter {
        bounds: WindowLogicalRect,
        filters: Vec<StyleFilter>,
    },
    /// Pop a previously pushed backdrop filter.
    PopBackdropFilter,

    /// Push an opacity layer.
    PushOpacity {
        bounds: WindowLogicalRect,
        /// The BAKED (CSS) opacity — the value at display-list build time.
        opacity: f32,
        /// GPU binding for ANIMATED opacity (enter/exit fades, diff-driven
        /// animation). Same contract as `PushReferenceFrame.transform_key`:
        /// the display list carries the KEY, the per-tick value lives in the
        /// `GpuValueCache` animation channel, so the cached list serves every
        /// tick while the fade advances. `None` for plain CSS opacity.
        opacity_key: Option<OpacityKey>,
        /// How the group is put onto what is below it (CSS
        /// `mix-blend-mode`): `Normal` is source-over. A node that blends
        /// pushes the group at its opacity, 1.0 included.
        mix_blend_mode: StyleMixBlendMode,
    },
    /// Pop an opacity layer.
    PopOpacity,

    /// Push a text shadow that applies to subsequent text content.
    PushTextShadow { shadow: StyleBoxShadow },
    /// Pop all text shadows.
    PopTextShadow,
}

/// Intersect `a` with `b`; if they do not overlap, fall back to `b`.
///
/// Used to clamp a computed ink extent to its clip rect. The fallback is
/// deliberately the CLIP and not an empty rect: a non-overlapping result
/// means the extent was computed wrongly, and in that case damaging too
/// much is recoverable while damaging nothing leaves stale pixels.
/// The caret of an editable that has no text yet, in the node's CONTENT-BOX
/// space: at the origin, one used line-height tall (`line_height_px`, from
/// `getters::get_used_line_height`, `normal` as 1.2em), one pixel wide - the
/// line box the first character will create. Height is floored at 1 px so a
/// zero font never produces an invisible caret.
#[must_use]
pub const fn empty_editable_caret_rect(line_height_px: f32) -> LogicalRect {
    let height = line_height_px.max(1.0);
    let height = if height.is_finite() { height } else { 1.0 };
    LogicalRect {
        origin: LogicalPosition::zero(),
        size: LogicalSize { width: 1.0, height },
    }
}

/// The common area of `a` and `b`; `None` when they share no area (touching
/// edges, a degenerate or NaN rect).
fn intersect_rects(a: LogicalRect, b: LogicalRect) -> Option<LogicalRect> {
    let x0 = a.origin.x.max(b.origin.x);
    let y0 = a.origin.y.max(b.origin.y);
    let x1 = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
    let y1 = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
    (x1 > x0 && y1 > y0).then_some(LogicalRect {
        origin: LogicalPosition { x: x0, y: y0 },
        size: LogicalSize {
            width: x1 - x0,
            height: y1 - y0,
        },
    })
}

impl DisplayListItem {
    /// Compare two display list items for visual equality (same appearance when rendered).
    /// Used by damage computation to detect content changes within the same bounds.
    /// Conservative: returns `false` (assumes different) for complex types like Arc<dyn Any>.
    // Exact float equality is intentional: this is frame-to-frame damage detection,
    // so any bit-level change in a coordinate/color/thickness SHOULD force a redraw.
    // An epsilon comparison would wrongly skip sub-epsilon visual updates.
    #[allow(clippy::float_cmp)]
    #[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
    #[allow(clippy::match_same_arms)]
    // enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that
    // can't merge)
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
    /// Is this a structure-opening marker (clip / scroll frame / stacking
    /// context / text shadow / image mask)? Paired with [`Self::is_pop_marker`]
    /// and [`Self::matching_pop`] by the page slicer's E17 re-derivation.
    #[must_use]
    pub const fn is_push_marker(&self) -> bool {
        matches!(
            self,
            Self::PushClip { .. }
                | Self::PushScrollFrame { .. }
                | Self::PushStackingContext { .. }
                | Self::PushTextShadow { .. }
                | Self::PushImageMaskClip { .. }
        )
    }

    /// Is this a structure-closing marker?
    #[must_use]
    pub const fn is_pop_marker(&self) -> bool {
        matches!(
            self,
            Self::PopClip
                | Self::PopScrollFrame
                | Self::PopStackingContext
                | Self::PopTextShadow
                | Self::PopImageMaskClip
        )
    }

    /// The Pop item that closes this Push marker (None for non-markers).
    #[must_use]
    pub const fn matching_pop(&self) -> Option<Self> {
        match self {
            Self::PushClip { .. } => Some(Self::PopClip),
            Self::PushScrollFrame { .. } => Some(Self::PopScrollFrame),
            Self::PushStackingContext { .. } => Some(Self::PopStackingContext),
            Self::PushTextShadow { .. } => Some(Self::PopTextShadow),
            Self::PushImageMaskClip { .. } => Some(Self::PopImageMaskClip),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_visually_equal(&self, other: &Self) -> bool {
        if std::mem::discriminant(self) != std::mem::discriminant(other) {
            return false;
        }
        match (self, other) {
            (
                Self::Rect {
                    bounds: b1,
                    color: c1,
                    border_radius: br1,
                },
                Self::Rect {
                    bounds: b2,
                    color: c2,
                    border_radius: br2,
                },
            ) => {
                b1 == b2
                    && c1 == c2
                    && br1.top_left == br2.top_left
                    && br1.top_right == br2.top_right
                    && br1.bottom_left == br2.bottom_left
                    && br1.bottom_right == br2.bottom_right
            }
            (
                Self::SelectionRect {
                    bounds: b1,
                    border_radius: br1,
                    color: c1,
                },
                Self::SelectionRect {
                    bounds: b2,
                    border_radius: br2,
                    color: c2,
                },
            ) => {
                b1 == b2
                    && c1 == c2
                    && br1.top_left == br2.top_left
                    && br1.top_right == br2.top_right
                    && br1.bottom_left == br2.bottom_left
                    && br1.bottom_right == br2.bottom_right
            }
            (
                Self::CursorRect {
                    bounds: b1,
                    color: c1,
                },
                Self::CursorRect {
                    bounds: b2,
                    color: c2,
                },
            ) => b1 == b2 && c1 == c2,
            (
                Self::Text {
                    glyphs: g1,
                    font_hash: fh1,
                    font_size_px: fs1,
                    color: c1,
                    clip_rect: cr1,
                    line_box: lb1,
                    ..
                },
                Self::Text {
                    glyphs: g2,
                    font_hash: fh2,
                    font_size_px: fs2,
                    color: c2,
                    clip_rect: cr2,
                    line_box: lb2,
                    ..
                },
            ) => {
                cr1 == cr2
                    && lb1 == lb2
                    && c1 == c2
                    && fh1 == fh2
                    && fs1 == fs2
                    && g1.len() == g2.len()
                    && g1.iter().zip(g2.iter()).all(|(a, b)| {
                        a.index == b.index && a.point.x == b.point.x && a.point.y == b.point.y
                    })
            }
            (
                Self::Underline {
                    bounds: b1,
                    color: c1,
                    thickness: t1,
                },
                Self::Underline {
                    bounds: b2,
                    color: c2,
                    thickness: t2,
                },
            ) => b1 == b2 && c1 == c2 && t1 == t2,
            (
                Self::Strikethrough {
                    bounds: b1,
                    color: c1,
                    thickness: t1,
                },
                Self::Strikethrough {
                    bounds: b2,
                    color: c2,
                    thickness: t2,
                },
            ) => b1 == b2 && c1 == c2 && t1 == t2,
            (
                Self::Overline {
                    bounds: b1,
                    color: c1,
                    thickness: t1,
                },
                Self::Overline {
                    bounds: b2,
                    color: c2,
                    thickness: t2,
                },
            ) => b1 == b2 && c1 == c2 && t1 == t2,
            (
                Self::Border {
                    bounds: b1,
                    widths: w1,
                    colors: c1,
                    styles: s1,
                    border_radius: r1,
                },
                Self::Border {
                    bounds: b2,
                    widths: w2,
                    colors: c2,
                    styles: s2,
                    border_radius: r2,
                },
            ) => {
                b1 == b2
                    && r1 == r2
                    && w1.top == w2.top
                    && w1.right == w2.right
                    && w1.bottom == w2.bottom
                    && w1.left == w2.left
                    && c1.top == c2.top
                    && c1.right == c2.right
                    && c1.bottom == c2.bottom
                    && c1.left == c2.left
                    && s1.top == s2.top
                    && s1.right == s2.right
                    && s1.bottom == s2.bottom
                    && s1.left == s2.left
            }
            (
                Self::Image {
                    bounds: b1,
                    image: i1,
                    border_radius: br1,
                },
                Self::Image {
                    bounds: b2,
                    image: i2,
                    border_radius: br2,
                },
            ) => {
                b1 == b2
                    // Compare the never-reused ImageRef identity, NOT the data
                    // pointer: `id` exists precisely because heap addresses
                    // get reused (core/resources.rs), and pointer identity
                    // also can't see "same image object, new pixels" swaps
                    // (per-frame producers replacing an ImageRef with an
                    // equal-address reallocation reported no damage).
                    && i1.get_hash() == i2.get_hash()
                    && br1.top_left == br2.top_left && br1.top_right == br2.top_right
                    && br1.bottom_left == br2.bottom_left && br1.bottom_right == br2.bottom_right
            }
            (
                Self::BoxShadow {
                    bounds: b1,
                    shadow: s1,
                    border_radius: br1,
                },
                Self::BoxShadow {
                    bounds: b2,
                    shadow: s2,
                    border_radius: br2,
                },
            ) => {
                b1 == b2
                    && s1 == s2
                    && br1.top_left == br2.top_left
                    && br1.top_right == br2.top_right
                    && br1.bottom_left == br2.bottom_left
                    && br1.bottom_right == br2.bottom_right
            }
            (
                Self::LinearGradient {
                    bounds: b1,
                    gradient: g1,
                    border_radius: br1,
                },
                Self::LinearGradient {
                    bounds: b2,
                    gradient: g2,
                    border_radius: br2,
                },
            ) => {
                b1 == b2
                    && g1 == g2
                    && br1.top_left == br2.top_left
                    && br1.top_right == br2.top_right
                    && br1.bottom_left == br2.bottom_left
                    && br1.bottom_right == br2.bottom_right
            }
            (
                Self::RadialGradient {
                    bounds: b1,
                    gradient: g1,
                    border_radius: br1,
                },
                Self::RadialGradient {
                    bounds: b2,
                    gradient: g2,
                    border_radius: br2,
                },
            ) => {
                b1 == b2
                    && g1 == g2
                    && br1.top_left == br2.top_left
                    && br1.top_right == br2.top_right
                    && br1.bottom_left == br2.bottom_left
                    && br1.bottom_right == br2.bottom_right
            }
            (
                Self::ConicGradient {
                    bounds: b1,
                    gradient: g1,
                    border_radius: br1,
                },
                Self::ConicGradient {
                    bounds: b2,
                    gradient: g2,
                    border_radius: br2,
                },
            ) => {
                b1 == b2
                    && g1 == g2
                    && br1.top_left == br2.top_left
                    && br1.top_right == br2.top_right
                    && br1.bottom_left == br2.bottom_left
                    && br1.bottom_right == br2.bottom_right
            }
            (
                Self::ScrollBar {
                    bounds: b1,
                    color: c1,
                    ..
                },
                Self::ScrollBar {
                    bounds: b2,
                    color: c2,
                    ..
                },
            ) => b1 == b2 && c1 == c2,
            // The corners of a clip are what it clips: a box whose radius changed shows the
            // content at its corners in another shape.
            (
                Self::PushClip { bounds: b1, border_radius: r1 },
                Self::PushClip { bounds: b2, border_radius: r2 },
            ) => b1 == b2 && r1 == r2,
            (
                Self::PushScrollFrame {
                    clip_bounds: b1,
                    scroll_id: s1,
                    ..
                },
                Self::PushScrollFrame {
                    clip_bounds: b2,
                    scroll_id: s2,
                    ..
                },
            ) => b1 == b2 && s1 == s2,
            (
                Self::PushStackingContext {
                    z_index: z1,
                    bounds: b1,
                },
                Self::PushStackingContext {
                    z_index: z2,
                    bounds: b2,
                },
            ) => z1 == z2 && b1 == b2,
            (
                Self::PushOpacity {
                    bounds: b1,
                    opacity: o1,
                    opacity_key: k1,
                    mix_blend_mode: m1,
                },
                Self::PushOpacity {
                    bounds: b2,
                    opacity: o2,
                    opacity_key: k2,
                    mix_blend_mode: m2,
                },
            ) => {
                // The key participates: two lists binding different keys draw
                // from different animation channels and are NOT interchangeable
                // (same rule the GPU-damage diff relies on).
                b1 == b2 && o1 == o2 && k1 == k2 && m1 == m2
            }
            // Pop items with no fields are always equal (discriminant already matched)
            (Self::PopClip, Self::PopClip)
            | (Self::PopImageMaskClip, Self::PopImageMaskClip)
            | (Self::PopScrollFrame, Self::PopScrollFrame)
            | (Self::PopStackingContext, Self::PopStackingContext)
            | (Self::PopReferenceFrame, Self::PopReferenceFrame)
            | (Self::PopFilter, Self::PopFilter)
            | (Self::PopBackdropFilter, Self::PopBackdropFilter)
            | (Self::PopOpacity, Self::PopOpacity)
            | (Self::PopTextShadow, Self::PopTextShadow) => true,
            // HitTestArea paints NO pixels (hit-testing only), so two of them are
            // always visually equal — a moved/changed hit region never needs a
            // repaint on its own. Without this it hit `_ => false` and forced
            // false-positive damage on every relayout (#12).
            (Self::HitTestArea { .. }, Self::HitTestArea { .. }) => true,
            // Link areas paint no pixels either.
            (Self::Hyperlink { .. }, Self::Hyperlink { .. })
            | (Self::LinkTarget { .. }, Self::LinkTarget { .. }) => true,
            // A web view's item paints no pixels either (the platform draws
            // the view); where it goes reaches the backend through the
            // placement sync, never through damage.
            (Self::WebView { .. }, Self::WebView { .. }) => true,
            // TextLayout: visually equal iff same box / font / colour AND the same
            // underlying (type-erased) layout allocation. A no-op relayout reuses
            // the cached layout Arc (pointer identity holds); a real text change
            // reshapes into a new Arc. Without this it hit `_ => false` and
            // reported damage every frame (#12).
            (
                Self::TextLayout {
                    layout: l1,
                    bounds: b1,
                    font_hash: fh1,
                    font_size_px: fs1,
                    color: c1,
                },
                Self::TextLayout {
                    layout: l2,
                    bounds: b2,
                    font_hash: fh2,
                    font_size_px: fs2,
                    color: c2,
                },
            ) => b1 == b2 && fh1 == fh2 && fs1 == fs2 && c1 == c2 && Arc::ptr_eq(l1, l2),
            // ScrollBarStyled: equal iff the STATIC drawing info matches. The
            // LIVE thumb position/opacity are read from the GPU value cache at
            // raster time (thumb_transform_key/opacity_key) — value changes are
            // damaged by the render_frame GPU-value diff, NOT by this item
            // comparison. Without this arm every scrollbar'd window re-damaged
            // its bar every frame (`_ => false`), so `FrameDamage::None` was
            // unreachable and idle windows re-rendered + re-presented forever.
            (Self::ScrollBarStyled { info: i1 }, Self::ScrollBarStyled { info: i2 }) => i1 == i2,
            // VirtualView: the item carries WHERE the child renders - its
            // box, and `content_offset`, which IS the view's scroll (a view
            // has no scroll frame; the lightweight scroll path re-points
            // this field alone, see `patch_virtual_view_content_offset`).
            // The child DOM's own content changes are detected by
            // compute_virtual_view_damage (child display-list diff).
            // Comparing without the offset made a scrolled view "unchanged":
            // the diff produced no damage, and the content stayed where it
            // was while the scrollbar moved.
            (
                Self::VirtualView {
                    child_dom_id: d1,
                    bounds: b1,
                    clip_rect: c1,
                    content_offset: o1,
                },
                Self::VirtualView {
                    child_dom_id: d2,
                    bounds: b2,
                    clip_rect: c2,
                    content_offset: o2,
                },
            ) => d1 == d2 && b1 == b2 && c1 == c2 && o1 == o2,
            (
                Self::VirtualViewPlaceholder { bounds: b1, .. },
                Self::VirtualViewPlaceholder { bounds: b2, .. },
            ) => b1 == b2,
            // PushReferenceFrame: the LIVE transform (drag, animation) is a GPU
            // cache value keyed by transform_key — covered by the GPU-value
            // diff, same as the scrollbar thumb.
            (
                Self::PushReferenceFrame {
                    transform_key: k1,
                    initial_transform: t1,
                    bounds: b1,
                },
                Self::PushReferenceFrame {
                    transform_key: k2,
                    initial_transform: t2,
                    bounds: b2,
                },
            ) => k1 == k2 && t1 == t2 && b1 == b2,
            (
                Self::PushFilter {
                    bounds: b1,
                    filters: f1,
                },
                Self::PushFilter {
                    bounds: b2,
                    filters: f2,
                },
            ) => b1 == b2 && f1 == f2,
            (
                Self::PushBackdropFilter {
                    bounds: b1,
                    filters: f1,
                },
                Self::PushBackdropFilter {
                    bounds: b2,
                    filters: f2,
                },
            ) => b1 == b2 && f1 == f2,
            // PushImageMaskClip: ImageRef comparison is by underlying data hash
            // (cheap identity), so a swapped mask image reports unequal.
            (
                Self::PushImageMaskClip {
                    bounds: b1,
                    mask_image: m1,
                    mask_rect: r1,
                    geometry: g1,
                },
                Self::PushImageMaskClip {
                    bounds: b2,
                    mask_image: m2,
                    mask_rect: r2,
                    geometry: g2,
                },
            ) => {
                b1 == b2
                    && r1 == r2
                    && m1.as_ref().map(ImageRef::get_hash) == m2.as_ref().map(ImageRef::get_hash)
                    && g1 == g2
            }
            (Self::PushTextShadow { shadow: s1 }, Self::PushTextShadow { shadow: s2 }) => s1 == s2,
            // For other complex types (Image, gradients, etc.),
            // conservatively assume different
            _ => false,
        }
    }

    /// Returns true if this item is a state-management command (Push/Pop)
    /// that must always be processed to maintain correct stacks.
    #[must_use]
    pub const fn is_state_management(&self) -> bool {
        matches!(
            self,
            Self::PushClip { .. }
                | Self::PopClip
                | Self::PushImageMaskClip { .. }
                | Self::PopImageMaskClip
                | Self::PushScrollFrame { .. }
                | Self::PopScrollFrame
                | Self::PushStackingContext { .. }
                | Self::PopStackingContext
                | Self::PushReferenceFrame { .. }
                | Self::PopReferenceFrame
                | Self::PushFilter { .. }
                | Self::PopFilter
                | Self::PushBackdropFilter { .. }
                | Self::PopBackdropFilter
                | Self::PushOpacity { .. }
                | Self::PopOpacity
                | Self::PushTextShadow { .. }
                | Self::PopTextShadow
        )
    }

    /// Return the visual bounding rect including effects that extend beyond
    /// content bounds (e.g. box-shadow spread/blur/offset). Used for damage
    /// rect computation where we need the full repaint area.
    #[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
    #[must_use]
    pub fn visual_bounds(&self) -> Option<LogicalRect> {
        match self {
            // TextLayout paints NOTHING — `render_single_item` skips it
            // outright ("metadata for PDF/accessibility"). So it must not
            // contribute damage either.
            //
            // It did. Its bounds is the enclosing node's whole content box
            // and its payload (the unified layout) changes on every edit, so
            // `is_visually_equal` said "changed" and the damage diff unioned
            // that box in — repainting the entire editor for a one-character
            // keystroke. It dominated the union completely: measured on a
            // 400x300 contenteditable, the two items that differ per
            // keystroke are this one at 356x65 (identical before and after)
            // and the caret at 2x22. Tightening TEXT damage could never show
            // up while a non-painting item was damaging everything.
            //
            // `None` here is what push/pop items already return: no pixels,
            // no damage. `bounds()` is left alone — it is the item filter in
            // the damaged renderer, and the render arm for TextLayout is a
            // no-op either way.
            Self::TextLayout { .. } => None,
            // A web view's pixels are the PLATFORM's (a native child view
            // composited over the window): the raster paints nothing for it,
            // so moving or resizing it damages nothing of ours.
            Self::WebView { .. } => None,
            // Link areas paint nothing (a PDF writer reads them).
            Self::Hyperlink { .. } | Self::LinkTarget { .. } => None,
            // Text damages only where its GLYPHS are, not its whole clip box.
            //
            // `bounds()` reports a text run's `clip_rect`, and the emission
            // site sets that to the node's entire viewport-sized content box.
            // Since `compute_display_list_damage` unions `visual_bounds()`,
            // that made damage for a text change as coarse as the enclosing
            // text node however little of it changed — measured at 384x48 for
            // a one-character edit, i.e. every line of the paragraph.
            //
            // `bounds()` deliberately keeps returning the clip rect: it is the
            // item filter in `render_display_list_damaged`, where being too
            // WIDE only costs a redundant intersection test, while being too
            // narrow would skip an item that should have painted. Only the
            // damage side is tightened here.
            //
            // The extent is padded generously and then clamped to the clip.
            // Ink routinely exceeds the advance box — diacritics, italic
            // overhang, `f`/`j` descenders, emoji — and under-damaging leaves
            // stale pixels on screen, which is worse than the coarseness this
            // replaces. The padding is in em, so it scales with the font.
            Self::Text {
                glyphs,
                clip_rect,
                font_size_px,
                ..
            } => {
                let clip = *clip_rect.inner();
                if glyphs.is_empty() {
                    return Some(clip);
                }
                let em = *font_size_px;
                let mut min_x = f32::MAX;
                let mut max_x = f32::MIN;
                let mut min_y = f32::MAX;
                let mut max_y = f32::MIN;
                for g in glyphs {
                    min_x = min_x.min(g.point.x);
                    max_x = max_x.max(g.point.x);
                    min_y = min_y.min(g.point.y);
                    max_y = max_y.max(g.point.y);
                }
                // `point` is the pen position ON the baseline, so the box has
                // to grow upward by the ascent and downward by the descent;
                // 1.5em/0.75em covers every Latin face plus stacked marks.
                // Horizontally the last glyph's own advance is still to come,
                // hence the extra em on the right.
                let ink = LogicalRect {
                    origin: LogicalPosition {
                        x: min_x - em,
                        y: min_y - em * 1.5,
                    },
                    size: LogicalSize {
                        width: (max_x - min_x) + em * 2.0,
                        height: (max_y - min_y) + em * 2.25,
                    },
                };
                // A run whose ink lies wholly outside its clip paints nothing (a huge
                // `text-indent`, a run scrolled out of its box): no pixels, no damage.
                intersect_rects(ink, clip)
            }
            Self::BoxShadow { bounds, shadow, .. } => {
                let b = *bounds.inner();
                // Shadow can extend beyond element bounds by offset + spread + blur
                let ox = shadow
                    .offset_x
                    .to_pixels_internal(DEFAULT_SHADOW_FONT_SIZE_PX, DEFAULT_SHADOW_FONT_SIZE_PX)
                    .abs();
                let oy = shadow
                    .offset_y
                    .to_pixels_internal(DEFAULT_SHADOW_FONT_SIZE_PX, DEFAULT_SHADOW_FONT_SIZE_PX)
                    .abs();
                let blur = shadow
                    .blur_radius
                    .to_pixels_internal(DEFAULT_SHADOW_FONT_SIZE_PX, DEFAULT_SHADOW_FONT_SIZE_PX)
                    .abs();
                let spread = shadow
                    .spread_radius
                    .to_pixels_internal(DEFAULT_SHADOW_FONT_SIZE_PX, DEFAULT_SHADOW_FONT_SIZE_PX)
                    .abs();
                let expand = ox + oy + blur + spread;
                Some(LogicalRect {
                    origin: LogicalPosition {
                        x: b.origin.x - expand,
                        y: b.origin.y - expand,
                    },
                    size: LogicalSize {
                        width: b.size.width + expand * 2.0,
                        height: b.size.height + expand * 2.0,
                    },
                })
            }
            _ => self.bounds(),
        }
    }

    /// Return the bounding rect of this item, or None for push/pop commands
    /// that don't have their own visual bounds.
    #[allow(clippy::match_same_arms)]
    // enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that
    // can't merge)
    #[must_use]
    pub fn bounds(&self) -> Option<LogicalRect> {
        match self {
            Self::Rect { bounds, .. }
            | Self::SelectionRect { bounds, .. }
            | Self::CursorRect { bounds, .. }
            | Self::Border { bounds, .. }
            // A text run's box is its lines; `visual_bounds` is its ink.
            | Self::Text {
                line_box: bounds, ..
            }
            | Self::TextLayout { bounds, .. }
            | Self::Underline { bounds, .. }
            | Self::Strikethrough { bounds, .. }
            | Self::Overline { bounds, .. }
            | Self::Image { bounds, .. }
            | Self::ScrollBar { bounds, .. }
            | Self::StrokedPath { bounds, .. }
            | Self::LinearGradient { bounds, .. }
            | Self::RadialGradient { bounds, .. }
            | Self::ConicGradient { bounds, .. }
            | Self::BoxShadow { bounds, .. }
            | Self::VirtualView { bounds, .. }
            | Self::VirtualViewPlaceholder { bounds, .. }
            | Self::WebView { bounds, .. }
            | Self::HitTestArea { bounds, .. }
            | Self::Hyperlink { bounds, .. }
            | Self::LinkTarget { bounds, .. }
            | Self::PushClip { bounds, .. }
            | Self::PushImageMaskClip { bounds, .. }
            | Self::PushScrollFrame {
                clip_bounds: bounds,
                ..
            }
            | Self::PushStackingContext { bounds, .. }
            | Self::PushReferenceFrame { bounds, .. }
            | Self::PushFilter { bounds, .. }
            | Self::PushBackdropFilter { bounds, .. }
            | Self::PushOpacity { bounds, .. } => Some(*bounds.inner()),
            Self::ScrollBarStyled { info, .. } => Some(*info.bounds.inner()),
            Self::PushTextShadow { .. } => None, /* text shadow has no bounds, affects following
                                                   * text */
            Self::PopClip
            | Self::PopImageMaskClip
            | Self::PopScrollFrame
            | Self::PopStackingContext
            | Self::PopReferenceFrame
            | Self::PopFilter
            | Self::PopBackdropFilter
            | Self::PopOpacity
            | Self::PopTextShadow => None,
        }
    }
}

// Helper structs for the DisplayList
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct BorderRadius {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_left: f32,
    pub bottom_right: f32,
}

impl BorderRadius {
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.top_left == 0.0
            && self.top_right == 0.0
            && self.bottom_left == 0.0
            && self.bottom_right == 0.0
    }
}

// Dummy types for compilation
pub type LocalScrollId = u64;
/// Display list tag ID as (payload, `type_marker`) tuple.
/// The u16 field is used as a namespace marker:
/// - 0x0100 = DOM Node (regular interactive elements)
/// - 0x0200 = Scrollbar component
pub(crate) type DisplayListTagId = (u64, u16);

/// The union of two rects.
fn rect_union(a: LogicalRect, b: LogicalRect) -> LogicalRect {
    let (x0, y0) = (a.min_x().min(b.min_x()), a.min_y().min(b.min_y()));
    let (x1, y1) = (a.max_x().max(b.max_x()), a.max_y().max(b.max_y()));
    LogicalRect::new(LogicalPosition::new(x0, y0), LogicalSize::new(x1 - x0, y1 - y0))
}

/// The part of `a` inside `b` (empty when they do not meet).
fn rect_intersection(a: LogicalRect, b: LogicalRect) -> LogicalRect {
    let (x0, y0) = (a.min_x().max(b.min_x()), a.min_y().max(b.min_y()));
    let (x1, y1) = (a.max_x().min(b.max_x()), a.max_y().min(b.max_y()));
    LogicalRect::new(
        LogicalPosition::new(x0, y0),
        LogicalSize::new((x1 - x0).max(0.0), (y1 - y0).max(0.0)),
    )
}

/// Where the items of a group paint: the union of their visual bounds
/// (box-shadows included) inside the clips open around each, with a scroll
/// frame counted as its clip, however far its content runs. Hit-test areas
/// and the structural items paint nothing. `None` when nothing paints.
fn group_paint_bounds(items: &[DisplayListItem]) -> Option<LogicalRect> {
    let mut bounds = GroupBounds::default();
    for item in items {
        bounds.step(item, GroupBounds::visual_of(item));
    }
    bounds.finish()
}

/// [`group_paint_bounds`] one item at a time, so the bounds of every group of a list can be
/// gathered in one walk ([`FrameIndex::of`]): each open group steps over the same items with its
/// own clips and scroll frames, counted from its first item.
#[derive(Default)]
struct GroupBounds {
    union: Option<LogicalRect>,
    clips: Vec<Option<LogicalRect>>,
    in_scroll_frames: usize,
    /// How far each text shadow open here paints past the ink of a run under it
    /// ([`text_shadow_reach`]): a run's bounds are widened by the largest (A2-cpu-R05). The
    /// ink alone left the halo out of a frame's extent: a moved frame's damage missed the
    /// ring of the halo, and a group's surface cut it.
    shadows: Vec<f32>,
    /// The reference frames open inside the group, outermost first: each frame's origin, the
    /// matrix its push was built with, and the clip that was open around it. What is painted
    /// inside a frame counts where the frame's matrix puts it ([`frame_image`]), not where it
    /// is laid out (A1-60): a child moved by `translate(-100px)` was missing from every
    /// bound that is gathered here - a frame's laid-out extent, an opacity group's extent,
    /// the bounds the builder gives a `PushOpacity`.
    frames: Vec<(LogicalPosition, [[f32; 4]; 4], Option<LogicalRect>)>,
}

/// Whether `m` is the identity, exactly: content in such a frame is where it is laid out, and
/// is not put through the arithmetic of [`frame_image`] (which may round its last bit).
fn is_exact_identity(m: &[[f32; 4]; 4]) -> bool {
    (0..4).all(|row| (0..4).all(|col| m[row][col] == if row == col { 1.0 } else { 0.0 }))
}

/// The box of `inside` - a rect in the space of a reference frame with the origin `o` - where
/// the frame's matrix `m` paints it: each corner `q` goes to `o + (L (q - o) + t) / w`, `w =
/// m03 qx + m13 qy + m33` (1 for an affine matrix), as the rasteriser composites the frame.
/// `None` when a corner is at or behind the eye (`w <= 0`) or is not finite: no box bounds it.
// pixel and geometry math keeps the names of its formulas: x, y, w, h, r, g, b, a
#[allow(clippy::many_single_char_names)]
// `!(x > 0.0)` is meant: it holds for NaN too (a NaN size or scale is none)
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn frame_image(o: LogicalPosition, m: &[[f32; 4]; 4], inside: LogicalRect) -> Option<LogicalRect> {
    let (mut x0, mut y0) = (f32::INFINITY, f32::INFINITY);
    let (mut x1, mut y1) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for (cx, cy) in [
        (inside.origin.x, inside.origin.y),
        (inside.origin.x + inside.size.width, inside.origin.y),
        (inside.origin.x, inside.origin.y + inside.size.height),
        (inside.origin.x + inside.size.width, inside.origin.y + inside.size.height),
    ] {
        let (qx, qy) = (cx - o.x, cy - o.y);
        let w = qx * m[0][3] + qy * m[1][3] + m[3][3];
        if !(w > 1e-6) {
            return None;
        }
        let x = o.x + (qx * m[0][0] + qy * m[1][0] + m[3][0]) / w;
        let y = o.y + (qx * m[0][1] + qy * m[1][1] + m[3][1]) / w;
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(LogicalRect {
        origin: LogicalPosition { x: x0, y: y0 },
        size: LogicalSize { width: x1 - x0, height: y1 - y0 },
    })
}

/// A point of the hull of what a reference frame paints, with how far around it pixels can
/// be painted: `(x, y, reach)` ([`FrameIndex::hull_with`]).
pub(crate) type HullPoint = (f32, f32, f32);

/// How many points the hull of a frame keeps; past them the corners of the box around them
/// stand in (a frame with hundreds of frames inside it: a map's label layer).
const MAX_HULL_POINTS: usize = 256;

/// The corners of `r` as hull points that reach no further.
pub(crate) const fn hull_of_rect(r: LogicalRect) -> [HullPoint; 4] {
    let (x0, y0) = (r.origin.x, r.origin.y);
    let (x1, y1) = (r.origin.x + r.size.width, r.origin.y + r.size.height);
    [(x0, y0, 0.0), (x1, y0, 0.0), (x0, y1, 0.0), (x1, y1, 0.0)]
}

/// The box around hull points, each with its reach on every side. `None` for no points and
/// for points that are not finite.
pub(crate) fn hull_box(points: &[HullPoint]) -> Option<LogicalRect> {
    let (mut x0, mut y0) = (f32::INFINITY, f32::INFINITY);
    let (mut x1, mut y1) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for (x, y, reach) in points {
        x0 = x0.min(x - reach);
        y0 = y0.min(y - reach);
        x1 = x1.max(x + reach);
        y1 = y1.max(y + reach);
    }
    if points.is_empty() || ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(LogicalRect {
        origin: LogicalPosition { x: x0, y: y0 },
        size: LogicalSize { width: x1 - x0, height: y1 - y0 },
    })
}

/// Takes hull points through the matrix `m` of a reference frame with the origin `o`, where
/// the frame paints what lies at them: a point `q` goes to `o + L (q - o) + t`. `None`, and
/// the points are left as they were, for a matrix that is not affine (a perspective part).
/// `Some(composited)` otherwise: whether the frame is more than a move (the test of
/// `cpurender::compositor::translation_2d`), i.e. painted into a surface and resampled where
/// it lands.
///
/// A composited frame paints up to `reach` px past its content on both axes, in its own
/// space (the resampling's taps and the surface's whole pixels). Every point therefore
/// carries a radius: before the matrix it grows by `reach x sqrt 2` (the corner of that
/// square), and the matrix stretches it by at most its largest singular value (1 for a
/// turn, `k` for `scale(k)`). The points themselves are never replaced by a box, so a turn
/// inside a turn inside a turn stays three turns of one box and not a box around a box
/// around a box.
///
/// Example: the corner (16, 16) of a box about the origin, `reach` 2, through `rotate(45
/// deg)`: the point goes to (0, 22.63), its radius is (0 + 2.83) x 1 = 2.83. Through a
/// second `rotate(45 deg)`: (-16, 16), radius 5.66. The box of a point (x, y, r) is x - r
/// .. x + r: here -21.66 .. -10.34, 10.34 .. 21.66.
// pixel and geometry math keeps the names of its formulas: x, y, w, h, r, g, b, a
#[allow(clippy::many_single_char_names)]
pub(crate) fn hull_through(
    points: &mut [HullPoint],
    o: LogicalPosition,
    m: &[[f32; 4]; 4],
    reach: f32,
) -> Option<bool> {
    // The tolerance of `cpurender::compositor::translation_2d` (`IDENTITY_EPSILON`).
    const MOVE_EPSILON: f32 = 0.0001;
    let affine = m[0][2] == 0.0
        && m[0][3] == 0.0
        && m[1][2] == 0.0
        && m[1][3] == 0.0
        && (m[3][3] - 1.0).abs() < f32::EPSILON;
    if !affine {
        return None;
    }
    let (a, b, c, d) = (m[0][0], m[0][1], m[1][0], m[1][1]);
    let moves_only = (a - 1.0).abs() < MOVE_EPSILON
        && b.abs() < MOVE_EPSILON
        && c.abs() < MOVE_EPSILON
        && (d - 1.0).abs() < MOVE_EPSILON;
    // The largest singular value of [[a, c], [b, d]]: the square root of the larger
    // eigenvalue of its Gram matrix [[a a + b b, a c + b d], [a c + b d, c c + d d]].
    let stretch = {
        let (sum, difference, mixed) = (a * a + b * b + c * c + d * d, a * a + b * b - c * c - d * d, a * c + b * d);
        f32::midpoint(sum, (difference * difference + 4.0 * mixed * mixed).sqrt()).max(0.0).sqrt()
    };
    for point in points.iter_mut() {
        let (px, py) = (point.0 - o.x, point.1 - o.y);
        point.0 = px * a + py * c + m[3][0] + o.x;
        point.1 = px * b + py * d + m[3][1] + o.y;
        if !moves_only {
            point.2 = (point.2 + reach * core::f32::consts::SQRT_2) * stretch;
        }
    }
    Some(!moves_only)
}

impl GroupBounds {
    /// The visual bounds `step` wants for `item`: only an item that paints has any.
    fn visual_of(item: &DisplayListItem) -> Option<LogicalRect> {
        match item {
            DisplayListItem::PushScrollFrame { .. }
            | DisplayListItem::PopScrollFrame
            | DisplayListItem::PushClip { .. }
            | DisplayListItem::PushImageMaskClip { .. }
            | DisplayListItem::PopClip
            | DisplayListItem::PopImageMaskClip
            | DisplayListItem::HitTestArea { .. }
            | DisplayListItem::PushStackingContext { .. }
            | DisplayListItem::PopStackingContext
            | DisplayListItem::PushReferenceFrame { .. }
            | DisplayListItem::PopReferenceFrame
            | DisplayListItem::PushFilter { .. }
            | DisplayListItem::PopFilter
            | DisplayListItem::PushBackdropFilter { .. }
            | DisplayListItem::PopBackdropFilter
            | DisplayListItem::PushOpacity { .. }
            | DisplayListItem::PopOpacity => None,
            other => other.visual_bounds(),
        }
    }

    /// [`Self::visual_of`] the item `index` of `list`, with the ink the list knows for a
    /// text run ([`DisplayList::visual_bounds_of`]) in place of the item's estimate.
    fn visual_at(list: &DisplayList, index: usize) -> Option<LogicalRect> {
        match list.items.get(index)? {
            DisplayListItem::Text { .. } => list.visual_bounds_of(index),
            other => Self::visual_of(other),
        }
    }

    fn add(&mut self, clip: Option<LogicalRect>, r: LogicalRect) {
        let mut r = clip.map_or(r, |c| rect_intersection(r, c));
        // Out through the frames open around the item, innermost first: through each frame's
        // matrix, then under the clip that was open around that frame. A frame without a
        // bounded image (a corner behind the eye) counts where it is laid out, as before.
        for (origin, m, around) in self.frames.iter().rev() {
            if !(r.size.width > 0.0 && r.size.height > 0.0) {
                return;
            }
            if !is_exact_identity(m) {
                r = frame_image(*origin, m, r).unwrap_or(r);
            }
            r = around.map_or(r, |c| rect_intersection(r, c));
        }
        if r.size.width > 0.0 && r.size.height > 0.0 {
            self.union = Some(self.union.map_or(r, |u| rect_union(u, r)));
        }
    }

    /// Count `item`; `visual` is [`Self::visual_of`] it.
    fn step(&mut self, item: &DisplayListItem, visual: Option<LogicalRect>) {
        let clip = self.clips.last().copied().flatten();
        match item {
            DisplayListItem::PushScrollFrame { clip_bounds, .. } => {
                if self.in_scroll_frames == 0 {
                    self.add(clip, *clip_bounds.inner());
                }
                self.in_scroll_frames += 1;
            }
            DisplayListItem::PopScrollFrame => {
                self.in_scroll_frames = self.in_scroll_frames.saturating_sub(1);
            }
            _ if self.in_scroll_frames > 0 => {}
            DisplayListItem::PushReferenceFrame { bounds, initial_transform, .. } => {
                self.frames.push((bounds.inner().origin, initial_transform.m, clip));
                // The clips opened inside the frame are in the frame's space: a chain of their
                // own, from nothing.
                self.clips.push(None);
            }
            DisplayListItem::PopReferenceFrame => {
                // (A pop of a frame opened before the group has nothing to close here.)
                if self.frames.pop().is_some() {
                    self.clips.pop();
                }
            }
            DisplayListItem::PushClip { bounds, .. }
            | DisplayListItem::PushImageMaskClip { bounds, .. } => {
                let b = *bounds.inner();
                self.clips.push(Some(clip.map_or(b, |c| rect_intersection(b, c))));
            }
            DisplayListItem::PopClip | DisplayListItem::PopImageMaskClip => {
                self.clips.pop();
            }
            DisplayListItem::PushTextShadow { shadow } => {
                self.shadows.push(text_shadow_reach(shadow));
            }
            DisplayListItem::PopTextShadow => {
                self.shadows.pop();
            }
            _ => {
                if let Some(b) = visual {
                    let reach = if matches!(item, DisplayListItem::Text { .. }) {
                        self.shadows.iter().copied().fold(0.0_f32, f32::max)
                    } else {
                        0.0
                    };
                    let b = if reach > 0.0 {
                        LogicalRect {
                            origin: LogicalPosition {
                                x: b.origin.x - reach,
                                y: b.origin.y - reach,
                            },
                            size: LogicalSize {
                                width: b.size.width + 2.0 * reach,
                                height: b.size.height + 2.0 * reach,
                            },
                        }
                    } else {
                        b
                    };
                    self.add(clip, b);
                }
            }
        }
    }

    fn finish(self) -> Option<LogicalRect> {
        self.union
    }
}

/// Where the reference frame pushed at `idx` paints, in its own untransformed
/// space: its box and what everything down to its matching pop paints
/// ([`group_paint_bounds`]). The rasterizer's surface for the frame and the
/// compositor's layer for it are this big, and what it damages is this,
/// moved by its matrix. `None` when `idx` opens no reference frame.
///
/// From the list's [`FrameIndex`]: the first ask of a list walks it once for every frame in it,
/// the next ones are lookups. (Walking to the pop on every ask took a third of a Berlin zoom
/// step's scans: the list is asked about every frame several times a frame.)
pub(crate) fn reference_frame_extent(list: &DisplayList, idx: usize) -> Option<LogicalRect> {
    if !matches!(list.items.get(idx)?, DisplayListItem::PushReferenceFrame { .. }) {
        return None;
    }
    list.frame_index().extent_of(idx)
}

/// [`reference_frame_extent`] of one frame by walking `items` from its push to its pop: what
/// the index must agree with, and the answer for a bare slice.
pub(crate) fn reference_frame_extent_walked(
    items: &[DisplayListItem],
    idx: usize,
) -> Option<LogicalRect> {
    reference_frame_extent_walked_counted(items, idx).map(|(extent, _)| extent)
}

/// [`reference_frame_extent_walked`] with how many items the walk read: the frame's own, from its
/// push to its pop. What a test pins to say the index reads each item of a list once and not once
/// per frame.
pub(crate) fn reference_frame_extent_walked_counted(
    items: &[DisplayListItem],
    idx: usize,
) -> Option<(LogicalRect, u64)> {
    let DisplayListItem::PushReferenceFrame { bounds, .. } = items.get(idx)? else {
        return None;
    };
    let mut depth = 0usize;
    let end = items[idx..]
        .iter()
        .position(|item| {
            match item {
                DisplayListItem::PushReferenceFrame { .. } => depth += 1,
                DisplayListItem::PopReferenceFrame => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0
        })
        .map_or(items.len(), |at| idx + at);
    let frame_box = *bounds.inner();
    Some((
        group_paint_bounds(&items[idx + 1..end]).map_or(frame_box, |c| rect_union(frame_box, c)),
        (end - idx) as u64,
    ))
}

/// One reference frame of a list: where it ends and what it paints.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FrameEntry {
    /// The index of its `PushReferenceFrame`.
    pub(crate) push: usize,
    /// The index of its matching `PopReferenceFrame` (the list's length when it has none).
    pub(crate) end: usize,
    /// Its box and everything down to the pop, in its own space.
    pub(crate) extent: LogicalRect,
    /// Every scope opened between the push and the pop (a clip, a mask, a scroll frame, an
    /// opacity or filter group, a text shadow, a frame) is closed there, innermost first, and
    /// the pop closes nothing opened before the push: a walk that steps from the push to past
    /// the pop leaves its stacks as a walk through the frame does. `false` for a frame that is
    /// never popped.
    pub(crate) self_contained: bool,
    /// No reference frame, scroll frame or view inside: everything the frame paints is placed
    /// by the frame's own matrix alone, inside `extent` widened by `shadow_reach`.
    pub(crate) leaf: bool,
    /// How far past the ink of a text run a text shadow pushed inside the frame paints (the
    /// largest offset + blur + spread, logical px): `extent` counts the ink alone.
    pub(crate) shadow_reach: f32,
    /// Text inside, and nothing but text, text shadows, fills, stacking contexts and hit-test
    /// areas: no clip, mask, opacity or filter group, image, border or gradient. A renderer
    /// may draw such a frame through its matrix item by item instead of into a surface.
    pub(crate) text_only: bool,
}

/// What the picture of a reference frame depends on besides the items between its push and its
/// pop: the keys bound there (their live values are read when the frame is painted) and the
/// scroll frames there (their offsets are). A renderer that keeps a frame's picture keeps it
/// for one set of these values. Kept only for frames that have any.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FrameInner {
    /// The keys of the frames and scrollbar thumbs inside, in list order.
    pub(crate) transform_keys: Vec<usize>,
    /// The keys of the opacity groups and scrollbars inside.
    pub(crate) opacity_keys: Vec<usize>,
    /// The colour keys bound to fills inside.
    pub(crate) color_keys: Vec<usize>,
    /// The scroll frames inside.
    pub(crate) scroll_ids: Vec<LocalScrollId>,
    /// A view inside: the picture depends on another list.
    pub(crate) has_view: bool,
}

impl FrameInner {
    const fn is_empty(&self) -> bool {
        self.transform_keys.is_empty()
            && self.opacity_keys.is_empty()
            && self.color_keys.is_empty()
            && self.scroll_ids.is_empty()
            && !self.has_view
    }
}

/// One opacity group of a list that a walk may step over, from its `PushOpacity` to past its
/// `PopOpacity`: every scope opened between the two is closed there, innermost first, the pop
/// closes the push, and no reference frame that was open at the push is closed in between (the
/// rule of [`FrameEntry::self_contained`], for a group). A renderer that keeps the group's
/// picture and blends it again at another opacity (a fade is a write of one value) needs
/// both: where the group ends, and what its picture depends on besides its items.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpacityScope {
    /// The index of the group's `PopOpacity`.
    pub(crate) end: usize,
    /// The keys bound and the scroll frames opened between the push and the pop. The group's
    /// OWN opacity key is not among them: its value is what the kept picture is blended with.
    pub(crate) inner: FrameInner,
}

/// Count into `inner` what `item` binds: the live values a picture that holds the item depends
/// on ([`FrameInner`]). `color` is the colour key bound to the item, if any.
fn bind_inside(inner: &mut FrameInner, item: &DisplayListItem, color: Option<ColorKey>) {
    match item {
        DisplayListItem::PushReferenceFrame { transform_key, .. } => {
            inner.transform_keys.push(transform_key.id);
        }
        DisplayListItem::PushOpacity { opacity_key: Some(k), .. } => {
            inner.opacity_keys.push(k.id);
        }
        DisplayListItem::ScrollBarStyled { info } => {
            if let Some(k) = info.thumb_transform_key {
                inner.transform_keys.push(k.id);
            }
            if let Some(k) = info.opacity_key {
                inner.opacity_keys.push(k.id);
            }
        }
        DisplayListItem::PushScrollFrame { scroll_id, .. } => inner.scroll_ids.push(*scroll_id),
        DisplayListItem::VirtualView { .. } => inner.has_view = true,
        _ => {}
    }
    if let Some(key) = color {
        inner.color_keys.push(key.id);
    }
}

/// The kinds of scope a display list opens and closes ([`FrameEntry::self_contained`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeKind {
    Clip,
    ImageMask,
    ScrollFrame,
    StackingContext,
    Frame,
    Filter,
    BackdropFilter,
    Opacity,
    TextShadow,
}

/// `(kind, true)` for an item that opens a scope, `(kind, false)` for one that closes one.
pub(crate) const fn scope_of(item: &DisplayListItem) -> Option<(ScopeKind, bool)> {
    Some(match item {
        DisplayListItem::PushClip { .. } => (ScopeKind::Clip, true),
        DisplayListItem::PopClip => (ScopeKind::Clip, false),
        DisplayListItem::PushImageMaskClip { .. } => (ScopeKind::ImageMask, true),
        DisplayListItem::PopImageMaskClip => (ScopeKind::ImageMask, false),
        DisplayListItem::PushScrollFrame { .. } => (ScopeKind::ScrollFrame, true),
        DisplayListItem::PopScrollFrame => (ScopeKind::ScrollFrame, false),
        DisplayListItem::PushStackingContext { .. } => (ScopeKind::StackingContext, true),
        DisplayListItem::PopStackingContext => (ScopeKind::StackingContext, false),
        DisplayListItem::PushReferenceFrame { .. } => (ScopeKind::Frame, true),
        DisplayListItem::PopReferenceFrame => (ScopeKind::Frame, false),
        DisplayListItem::PushFilter { .. } => (ScopeKind::Filter, true),
        DisplayListItem::PopFilter => (ScopeKind::Filter, false),
        DisplayListItem::PushBackdropFilter { .. } => (ScopeKind::BackdropFilter, true),
        DisplayListItem::PopBackdropFilter => (ScopeKind::BackdropFilter, false),
        DisplayListItem::PushOpacity { .. } => (ScopeKind::Opacity, true),
        DisplayListItem::PopOpacity => (ScopeKind::Opacity, false),
        DisplayListItem::PushTextShadow { .. } => (ScopeKind::TextShadow, true),
        DisplayListItem::PopTextShadow => (ScopeKind::TextShadow, false),
        _ => return None,
    })
}

/// How far a text shadow paints past the ink of the text under it: the larger offset, the
/// blur and the spread, logical px (what the rasteriser's cull widens a run by).
pub(crate) fn text_shadow_reach(shadow: &StyleBoxShadow) -> f32 {
    use azul_css::props::basic::pixel::DEFAULT_FONT_SIZE;
    let length = |v: &PixelValue| v.to_pixels_internal(0.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE);
    length(&shadow.offset_x.inner).abs().max(length(&shadow.offset_y.inner).abs())
        + length(&shadow.blur_radius.inner).max(0.0)
        + length(&shadow.spread_radius.inner).max(0.0)
}

/// The reference frames of one list, found in one walk: where each ends and what it paints
/// ([`reference_frame_extent`]). Every ask used to walk from the push to the pop again, and
/// the rasterizer and the damage producers ask about each frame of the list several times per
/// frame. Valid for the `items` it was made from (their buffer and length are checked).
#[derive(Debug)]
pub(crate) struct FrameIndex {
    items_ptr: usize,
    items_len: usize,
    /// In push order.
    frames: Vec<FrameEntry>,
    /// The keys the list binds: a value that changed under a key the list does not bind
    /// changes none of its pixels (and the walks that look for them can be skipped).
    transform_keys: std::collections::HashSet<usize>,
    opacity_keys: std::collections::HashSet<usize>,
    color_keys: std::collections::HashSet<usize>,
    /// The `VirtualView` items, in list order.
    views: Vec<usize>,
    /// The bounds of the fully opaque, square-cornered rect fills, in list order.
    opaque_fills: Vec<LogicalRect>,
    /// For each of `opaque_fills`, the pushes of the reference frames open around it,
    /// outermost first: a fill inside a frame is painted where the frame's matrix puts it.
    opaque_fill_frames: Vec<Vec<usize>>,
    /// By the index of a frame's push: what its picture depends on besides its items, for the
    /// frames that bind anything inside ([`FrameInner`]).
    inner: HashMap<usize, FrameInner>,
    /// By the index of a frame's push, for the frames that hold frames: what the frame paints
    /// itself and the frames directly inside it ([`FrameIndex::extent_with`]).
    nesting: HashMap<usize, FrameNest>,
    /// By the index of a `PushOpacity`, for the groups whose content paints past the group's
    /// own box: the box united with what the items down to the pop paint
    /// ([`FrameIndex::opacity_extent`]).
    opacity_extents: HashMap<usize, LogicalRect>,
    /// By the index of a `PushOpacity`, for the groups that hold reference frames: the group's
    /// box and what its own items paint, and the frames directly inside it
    /// ([`FrameIndex::opacity_extent_with`]).
    opacity_nesting: HashMap<usize, FrameNest>,
    /// By the index of a `PushOpacity`, for the groups a walk may step over
    /// ([`OpacityScope`], [`FrameIndex::opacity_scope_at`]).
    opacity_scopes: HashMap<usize, OpacityScope>,
    /// What a renderer derives from the same items once and asks about per pass (the CPU
    /// renderer's `item_grid`): made by its first ask, and dropped with this index - that
    /// is, with the items it describes.
    pub(crate) derived: std::sync::OnceLock<Arc<dyn core::any::Any + Send + Sync>>,
}

/// A frame that holds frames: `own` is its box and what its own items paint (not what is
/// inside a frame inside it), in its space; `children` are the pushes of the frames directly
/// inside it, in list order.
#[derive(Debug, Clone)]
struct FrameNest {
    own: LogicalRect,
    children: Vec<usize>,
}

impl FrameIndex {
    /// One walk of `items`: every open frame counts each item that follows its push, as
    /// [`group_paint_bounds`] counts a frame's range, so the extents are the walked ones.
    fn of(list: &DisplayList) -> Self {
        let items = &list.items;
        let mut transform_keys = std::collections::HashSet::new();
        let mut opacity_keys = std::collections::HashSet::new();
        let mut views = Vec::new();
        let mut opaque_fills = Vec::new();
        let mut opaque_fill_frames: Vec<Vec<usize>> = Vec::new();
        // plain flags, set and read one by one: a state enum would not be simpler
        #[allow(clippy::struct_excessive_bools)]
        struct Open {
            push: usize,
            frame_box: LogicalRect,
            bounds: GroupBounds,
            /// How many scopes were open at the push.
            scopes_before: usize,
            well_formed: bool,
            leaf: bool,
            shadow_reach: f32,
            text_only: bool,
            has_text: bool,
            inner: FrameInner,
            /// As `bounds`, counting only the items that are in no frame inside this one.
            own: GroupBounds,
            children: Vec<usize>,
        }
        let mut open: Vec<Open> = Vec::new();
        let mut frames: Vec<FrameEntry> = Vec::new();
        let mut inner: HashMap<usize, FrameInner> = HashMap::new();
        let mut nesting: HashMap<usize, FrameNest> = HashMap::new();
        // The opacity groups open at the item.
        struct Fading {
            push: usize,
            group_box: LogicalRect,
            /// What its items paint.
            bounds: GroupBounds,
            /// As `bounds`, counting only the items in no frame opened inside the group.
            own: GroupBounds,
            /// How many frames were open at the group's push.
            frames_before: usize,
            /// The pushes of the frames opened directly inside the group.
            children: Vec<usize>,
            /// Where the group's own scope is in `scopes` (its push put it there).
            scope_at: usize,
            /// No pop since the push closed anything but its own push, and no frame that was
            /// open at the push was closed ([`OpacityScope`]).
            well_formed: bool,
            /// What is bound inside the group ([`OpacityScope::inner`]).
            inner: FrameInner,
        }
        let mut fading: Vec<Fading> = Vec::new();
        let mut opacity_scopes: HashMap<usize, OpacityScope> =
            HashMap::new();
        let mut opacity_extents: HashMap<usize, LogicalRect> =
            HashMap::new();
        let mut opacity_nesting: HashMap<usize, FrameNest> =
            HashMap::new();
        // The scopes open at the item, outermost first: a frame is self-contained when the
        // scopes opened inside it are closed inside it, innermost first.
        let mut scopes: Vec<ScopeKind> = Vec::new();
        for (i, item) in items.iter().enumerate() {
            // Whether this item is a pop that closed the scope its own push opened.
            let mut pop_closed_its_own = false;
            match scope_of(item) {
                // A frame's own push and pop are counted where the frame opens and closes.
                Some((ScopeKind::Frame, _)) | None => {}
                Some((kind, true)) => scopes.push(kind),
                Some((kind, false)) => {
                    let closes_its_own = scopes.last() == Some(&kind)
                        && open.last().is_none_or(|frame| scopes.len() > frame.scopes_before + 1);
                    if closes_its_own {
                        scopes.pop();
                        pop_closed_its_own = true;
                    } else {
                        // A pop without its push, or across a frame's edge: no frame open here
                        // can be stepped over, and no opacity group.
                        for frame in &mut open {
                            frame.well_formed = false;
                        }
                        for group in &mut fading {
                            group.well_formed = false;
                        }
                    }
                }
            }
            match item {
                DisplayListItem::PushReferenceFrame { .. }
                | DisplayListItem::PushScrollFrame { .. }
                | DisplayListItem::VirtualView { .. } => {
                    for frame in &mut open {
                        frame.leaf = false;
                    }
                }
                DisplayListItem::PushTextShadow { shadow } => {
                    let reach = text_shadow_reach(shadow);
                    for frame in &mut open {
                        frame.shadow_reach = frame.shadow_reach.max(reach);
                    }
                }
                _ => {}
            }
            if !open.is_empty()
                && !matches!(
                    item,
                    DisplayListItem::Text { .. }
                        | DisplayListItem::TextLayout { .. }
                        | DisplayListItem::Rect { .. }
                        | DisplayListItem::PushTextShadow { .. }
                        | DisplayListItem::PopTextShadow
                        | DisplayListItem::PushStackingContext { .. }
                        | DisplayListItem::PopStackingContext
                        | DisplayListItem::HitTestArea { .. }
                        | DisplayListItem::Hyperlink { .. }
                        | DisplayListItem::LinkTarget { .. }
                        | DisplayListItem::PopReferenceFrame
                )
            {
                // (A frame inside is no text either; the pop is the open frame's own or an
                // inner one's, whose push already said so.)
                for frame in &mut open {
                    frame.text_only = false;
                }
            }
            if matches!(item, DisplayListItem::Text { .. }) {
                for frame in &mut open {
                    frame.has_text = true;
                }
            }
            // What each open opacity group paints (A2-gpu-06: a group fades all of it, not only
            // what lies in its node's box).
            if matches!(item, DisplayListItem::PopOpacity) {
                if let Some(group) = fading.pop() {
                    let group_box = group.group_box;
                    if let Some(content) = group.bounds.finish() {
                        let extent = rect_union(group_box, content);
                        if extent != group_box {
                            opacity_extents.insert(group.push, extent);
                        }
                    }
                    if !group.children.is_empty() {
                        let own = group.own.finish().map_or(group_box, |c| rect_union(group_box, c));
                        opacity_nesting.insert(group.push, FrameNest { own, children: group.children });
                    }
                    // The pop closed a scope of its own, and that scope is this group's (the
                    // scopes above it were closed before, so the stack is as long as it was
                    // before the group's push).
                    if group.well_formed && pop_closed_its_own && scopes.len() == group.scope_at {
                        opacity_scopes.insert(group.push, OpacityScope { end: i, inner: group.inner });
                    }
                }
            }
            if !fading.is_empty() {
                let visual = GroupBounds::visual_at(list, i);
                // `open` holds the frames open BEFORE this item: a push here is directly inside
                // every group that no frame was opened in since.
                let frames_open = open.len();
                for group in &mut fading {
                    group.bounds.step(item, visual);
                    let its_own = frames_open <= group.frames_before;
                    group.own.step(item, if its_own { visual } else { None });
                    if its_own && matches!(item, DisplayListItem::PushReferenceFrame { .. }) {
                        group.children.push(i);
                    }
                    // What the group's picture depends on besides its items. (A group's own
                    // push is not counted for it: the group is pushed below.)
                    bind_inside(&mut group.inner, item, list.color_binding(i));
                }
            }
            if let DisplayListItem::PushOpacity { bounds, .. } = item {
                fading.push(Fading {
                    push: i,
                    group_box: *bounds.inner(),
                    bounds: GroupBounds::default(),
                    own: GroupBounds::default(),
                    frames_before: open.len(),
                    children: Vec::new(),
                    scope_at: scopes.len().saturating_sub(1),
                    well_formed: true,
                    inner: FrameInner::default(),
                });
            }
            // What the open frames' pictures depend on besides their items.
            if !open.is_empty() {
                match item {
                    DisplayListItem::PushReferenceFrame { transform_key, .. } => {
                        for frame in &mut open {
                            frame.inner.transform_keys.push(transform_key.id);
                        }
                    }
                    DisplayListItem::PushOpacity { opacity_key: Some(k), .. } => {
                        for frame in &mut open {
                            frame.inner.opacity_keys.push(k.id);
                        }
                    }
                    DisplayListItem::ScrollBarStyled { info } => {
                        for frame in &mut open {
                            if let Some(k) = info.thumb_transform_key {
                                frame.inner.transform_keys.push(k.id);
                            }
                            if let Some(k) = info.opacity_key {
                                frame.inner.opacity_keys.push(k.id);
                            }
                        }
                    }
                    DisplayListItem::PushScrollFrame { scroll_id, .. } => {
                        for frame in &mut open {
                            frame.inner.scroll_ids.push(*scroll_id);
                        }
                    }
                    DisplayListItem::VirtualView { .. } => {
                        for frame in &mut open {
                            frame.inner.has_view = true;
                        }
                    }
                    _ => {}
                }
                if let Some(key) = list.color_binding(i) {
                    for frame in &mut open {
                        frame.inner.color_keys.push(key.id);
                    }
                }
            }
            match item {
                DisplayListItem::PushReferenceFrame { transform_key, .. } => {
                    transform_keys.insert(transform_key.id);
                }
                DisplayListItem::PushOpacity { opacity_key: Some(k), .. } => {
                    opacity_keys.insert(k.id);
                }
                DisplayListItem::ScrollBarStyled { info } => {
                    if let Some(k) = info.thumb_transform_key {
                        transform_keys.insert(k.id);
                    }
                    if let Some(k) = info.opacity_key {
                        opacity_keys.insert(k.id);
                    }
                }
                DisplayListItem::VirtualView { .. } => views.push(i),
                // Not a rect bound to a colour key: it is painted in the key's value, which
                // may be see-through while the item's own colour is not (A4-23).
                DisplayListItem::Rect { bounds, color, border_radius }
                    if color.a == 255 && border_radius.is_zero() && list.color_binding(i).is_none() =>
                {
                    opaque_fills.push(*bounds.inner());
                    opaque_fill_frames.push(open.iter().map(|frame| frame.push).collect());
                }
                _ => {}
            }
            if matches!(item, DisplayListItem::PopReferenceFrame) {
                // An opacity group cannot be stepped over when this pop closes a frame that
                // was open at the group's push (`open` is one shorter than it was then), a
                // frame that left a scope open, or no frame at all.
                let frames_left = open.len().saturating_sub(1);
                let orderly = open.last().is_some_and(|done| scopes.len() == done.scopes_before + 1);
                for group in &mut fading {
                    if !orderly || group.frames_before > frames_left {
                        group.well_formed = false;
                    }
                }
                // Closes the innermost open frame; the pop is not in that frame's range.
                if let Some(done) = open.pop() {
                    // Its own push is the innermost scope still open: nothing inside it was
                    // left open. Otherwise the frames around it cannot be stepped over either.
                    let closed = scopes.len() == done.scopes_before + 1;
                    if !closed {
                        for frame in &mut open {
                            frame.well_formed = false;
                        }
                    }
                    scopes.truncate(done.scopes_before);
                    let extent = done
                        .bounds
                        .finish()
                        .map_or(done.frame_box, |c| rect_union(done.frame_box, c));
                    frames.push(FrameEntry {
                        push: done.push,
                        end: i,
                        extent,
                        self_contained: closed && done.well_formed,
                        leaf: done.leaf,
                        shadow_reach: done.shadow_reach,
                        text_only: done.text_only && done.has_text,
                    });
                    if !done.inner.is_empty() {
                        inner.insert(done.push, done.inner);
                    }
                    if !done.children.is_empty() {
                        let own = done.own.finish().map_or(done.frame_box, |c| rect_union(done.frame_box, c));
                        nesting.insert(done.push, FrameNest { own, children: done.children });
                    }
                }
            }
            if !open.is_empty() {
                let visual = GroupBounds::visual_at(list, i);
                let innermost = open.len() - 1;
                for (depth, frame) in open.iter_mut().enumerate() {
                    frame.bounds.step(item, visual);
                    // Its own items only: what a frame inside it paints is placed by that
                    // frame's matrix (`extent_with`).
                    frame.own.step(item, if depth == innermost { visual } else { None });
                }
            }
            if let DisplayListItem::PushReferenceFrame { bounds, .. } = item {
                if let Some(parent) = open.last_mut() {
                    parent.children.push(i);
                }
                open.push(Open {
                    push: i,
                    frame_box: *bounds.inner(),
                    bounds: GroupBounds::default(),
                    scopes_before: scopes.len(),
                    well_formed: true,
                    leaf: true,
                    shadow_reach: 0.0,
                    text_only: true,
                    has_text: false,
                    inner: FrameInner::default(),
                    own: GroupBounds::default(),
                    children: Vec::new(),
                });
                scopes.push(ScopeKind::Frame);
            }
        }
        // A frame that is never popped runs to the end of the list.
        while let Some(done) = open.pop() {
            let extent = done
                .bounds
                .finish()
                .map_or(done.frame_box, |c| rect_union(done.frame_box, c));
            frames.push(FrameEntry {
                push: done.push,
                end: items.len(),
                extent,
                self_contained: false,
                leaf: done.leaf,
                shadow_reach: done.shadow_reach,
                text_only: done.text_only && done.has_text,
            });
        }
        frames.sort_by_key(|f| f.push);
        Self {
            items_ptr: items.as_ptr() as usize,
            items_len: items.len(),
            frames,
            transform_keys,
            opacity_keys,
            color_keys: list.color_bindings.iter().flatten().map(|k| k.id).collect(),
            views,
            opaque_fills,
            opaque_fill_frames,
            inner,
            nesting,
            opacity_extents,
            opacity_nesting,
            opacity_scopes,
            derived: std::sync::OnceLock::new(),
        }
    }

    /// Does the list bind any of these transform keys (a frame's, a scrollbar thumb's)?
    pub(crate) fn binds_a_transform_key(&self, keys: &std::collections::HashSet<usize>) -> bool {
        keys.iter().any(|k| self.transform_keys.contains(k))
    }

    /// Does the list bind any of these opacity keys (a group's, a scrollbar's)?
    pub(crate) fn binds_an_opacity_key(&self, keys: &std::collections::HashSet<usize>) -> bool {
        keys.iter().any(|k| self.opacity_keys.contains(k))
    }

    /// Does the list bind this colour key to a background?
    pub(crate) fn binds_a_color_key(&self, key: usize) -> bool {
        self.color_keys.contains(&key)
    }

    /// Is any colour key bound in the list?
    pub(crate) fn has_color_keys(&self) -> bool {
        !self.color_keys.is_empty()
    }

    /// The indices of the list's `VirtualView` items.
    pub(crate) fn views(&self) -> &[usize] {
        &self.views
    }

    /// The bounds of the list's opaque, square-cornered rect fills.
    pub(crate) fn opaque_fills(&self) -> &[LogicalRect] {
        &self.opaque_fills
    }

    /// [`Self::opaque_fills`], each with the pushes of the reference frames open around it
    /// (outermost first; none for a fill in no frame).
    pub(crate) fn opaque_fills_in_frames(&self) -> impl Iterator<Item = (&LogicalRect, &[usize])> {
        self.opaque_fills
            .iter()
            .zip(self.opaque_fill_frames.iter().map(Vec::as_slice))
    }

    fn entry(&self, push: usize) -> Option<&FrameEntry> {
        self.frames
            .binary_search_by_key(&push, |f| f.push)
            .ok()
            .map(|at| &self.frames[at])
    }

    /// What the frame pushed at `push` paints.
    pub(crate) fn extent_of(&self, push: usize) -> Option<LogicalRect> {
        self.entry(push).map(|f| f.extent)
    }

    /// The frame pushed at `push`: where it ends, what it paints, whether a walk may step over it.
    pub(crate) fn frame_at(&self, push: usize) -> Option<FrameEntry> {
        self.entry(push).copied()
    }

    /// What the frame pushed at `push` of `items` paints with the frames inside it moved by
    /// their matrices (`transforms`: the live values by key; a key without one is painted
    /// with its push's own matrix): its own items' bounds united with the box of each inner
    /// frame's extent, turned about that frame's origin `o` by its matrix, `o + M (q - o)`
    /// (A2-cpu-04: [`Self::extent_of`] takes the inner frames' items where they are laid out,
    /// so a card moved by `translate(-100, 0)` inside a column was missing from the column's
    /// extent by 100 px). `None` when an inner matrix has a perspective part: unbounded.
    ///
    /// Example: a column, box (0, 0) 200 x 400, holds a card, box (0, 0) 200 x 80 with
    /// `translate(-100, 0)`: the card paints x -100 .. 100, the column's extent is
    /// (-100, 0) 300 x 400, where `extent_of` says (0, 0) 200 x 400.
    pub(crate) fn extent_with(
        &self,
        items: &[DisplayListItem],
        push: usize,
        transforms: &HashMap<usize, ComputedTransform3D>,
    ) -> Option<LogicalRect> {
        let frame = self.entry(push)?;
        let Some(nest) = self.nesting.get(&push) else {
            return Some(frame.extent);
        };
        let mut extent = nest.own;
        for child in &nest.children {
            let Some(DisplayListItem::PushReferenceFrame { transform_key, initial_transform, bounds }) =
                items.get(*child)
            else {
                return Some(frame.extent);
            };
            let inside = self.extent_with(items, *child, transforms)?;
            let m = transforms.get(&transform_key.id).map_or(&initial_transform.m, |t| &t.m);
            // A matrix with a perspective part maps a point `q` about `o` to
            // `o + (L q + t) / w`, `w = m03 qx + m13 qy + m33` (A2-cpu-R01): the corners are
            // mapped that way, as the rasteriser composites the group. `w` is linear, so with
            // four corners in front of the eye (`w > 0`) the box's image is the quad of the
            // mapped corners; a corner at or behind the eye has no bound (`None`). For an
            // affine matrix `w` is 1.0 exactly and nothing changes. (The test used to be
            // `|m03| <= 1e-6`, another tolerance than the rasteriser's, with the laid-out
            // extent as the answer above it: a tilted card's surface was cut.)
            extent = rect_union(extent, frame_image(bounds.inner().origin, m, inside)?);
        }
        Some(extent)
    }

    /// [`Self::extent_with`] as the POINTS a box is to be taken around ([`HullPoint`]), for
    /// a caller that takes the frame's content through MORE matrices - the damage of a frame
    /// whose own matrix changed (`cpurender::compositor::FrameStack::map_hull`). The corners
    /// of the frame's own extent, and those of every frame inside it taken through that
    /// frame's matrix ([`hull_through`], with `reach` px around what a composited frame
    /// paints), level by level, as points.
    ///
    /// `extent_with` answers with a BOX at every level, which is what a surface needs (it is
    /// a box in its frame's space). Taken through another turn, a box around a turned box
    /// is larger than the turned box turned again: a 32 px box turned by -134 degrees has
    /// the box 45.25 (16 x 1.414 a side of its centre), and that box turned by 21.9 degrees
    /// has the box 58.9 (22.63 x 1.3007 = 29.4 a side), where the 32 px box turned by -134
    /// + 21.9 = -112.1 degrees reaches 16 x (0.376 + 0.927) = 20.8 a side. A spinner's arc -
    /// a turning frame in a turning frame in a turning frame - was damaged 66 px wide per
    /// animation frame for its 32 px.
    ///
    /// `None` when a matrix inside it has a perspective part that puts a corner at or behind
    /// the eye (as `extent_with`); a perspective matrix that keeps the content in front of
    /// the eye contributes the corners of the box of its image.
    pub(crate) fn hull_with(
        &self,
        items: &[DisplayListItem],
        push: usize,
        transforms: &HashMap<usize, ComputedTransform3D>,
        reach: f32,
    ) -> Option<Vec<HullPoint>> {
        let mut out = Vec::new();
        self.hull_into(items, push, transforms, reach, &mut out)?;
        Some(out)
    }

    /// [`Self::hull_with`]: appends the hull of the frame pushed at `push` to `out`, in the
    /// frame's own space.
    fn hull_into(
        &self,
        items: &[DisplayListItem],
        push: usize,
        transforms: &HashMap<usize, ComputedTransform3D>,
        reach: f32,
        out: &mut Vec<HullPoint>,
    ) -> Option<()> {
        let frame = self.entry(push)?;
        let start = out.len();
        let Some(nest) = self.nesting.get(&push) else {
            out.extend(hull_of_rect(frame.extent));
            return Some(());
        };
        out.extend(hull_of_rect(nest.own));
        for child in &nest.children {
            if !self.framed_hull_into(items, *child, transforms, reach, out)? {
                // (As `extent_with`: the index is not this list's; the laid-out extent.)
                out.truncate(start);
                out.extend(hull_of_rect(frame.extent));
                return Some(());
            }
            if out.len() - start > MAX_HULL_POINTS {
                let around = hull_box(&out[start..])?;
                out.truncate(start);
                out.extend(hull_of_rect(around));
            }
        }
        Some(())
    }

    /// Appends the hull of the frame pushed at `child` WHERE ITS MATRIX PAINTS IT - in the
    /// space around the frame - to `out` ([`Self::hull_into`], then [`hull_through`] with the
    /// frame's live matrix). `Some(false)`, and nothing appended, when `child` is no frame
    /// push of `items`; `None` when no box bounds the frame's image.
    fn framed_hull_into(
        &self,
        items: &[DisplayListItem],
        child: usize,
        transforms: &HashMap<usize, ComputedTransform3D>,
        reach: f32,
        out: &mut Vec<HullPoint>,
    ) -> Option<bool> {
        let Some(DisplayListItem::PushReferenceFrame { transform_key, initial_transform, bounds }) =
            items.get(child)
        else {
            return Some(false);
        };
        let at = out.len();
        self.hull_into(items, child, transforms, reach, out)?;
        let m = transforms.get(&transform_key.id).map_or(&initial_transform.m, |t| &t.m);
        let origin = bounds.inner().origin;
        if hull_through(&mut out[at..], origin, m, reach).is_none() {
            // A perspective part: the box of the frame's content through it, as
            // `extent_with` takes it.
            let image = frame_image(origin, m, hull_box(&out[at..])?)?;
            out.truncate(at);
            out.extend(hull_of_rect(image));
        }
        Some(true)
    }

    /// [`Self::opacity_extent_with`] as points ([`Self::hull_with`]): the corners of what
    /// the opacity group pushed at `push` paints itself, and the hull of each frame directly
    /// inside it where its live matrix paints it. For the damage of a group whose opacity
    /// changed (the region the group is blended over stays the box of
    /// `opacity_extent_with`). `None`: the group holds no frame, or one of them has no
    /// bounded image - the caller takes the group's extent.
    pub(crate) fn opacity_hull_with(
        &self,
        items: &[DisplayListItem],
        push: usize,
        transforms: &HashMap<usize, ComputedTransform3D>,
        reach: f32,
    ) -> Option<Vec<HullPoint>> {
        let nest = self.opacity_nesting.get(&push)?;
        let mut out: Vec<HullPoint> = hull_of_rect(nest.own).to_vec();
        for child in &nest.children {
            if !self.framed_hull_into(items, *child, transforms, reach, &mut out)? {
                return None;
            }
            if out.len() > MAX_HULL_POINTS {
                out = hull_of_rect(hull_box(&out)?).to_vec();
            }
        }
        Some(out)
    }

    /// What the opacity group pushed at `push` paints when that is more than the group's own
    /// box: the box united with the visual bounds of its items (shadows and overflowing
    /// children included), in list space. `None`: the box is all of it. Content inside a
    /// reference frame of the group is counted where the matrix the frame's push was built
    /// with paints it; [`Self::opacity_extent_with`] takes the live matrices.
    pub(crate) fn opacity_extent(&self, push: usize) -> Option<LogicalRect> {
        self.opacity_extents.get(&push).copied()
    }

    /// [`Self::opacity_extent`] with the frames inside the group where their LIVE matrices
    /// paint them (`transforms` by key; a key without a value is painted with its push's
    /// matrix), as [`Self::extent_with`] does for a frame: the group's own items united with
    /// the image of each frame directly inside it (A1-60). A child of a faded panel that an
    /// animation or a drag moves out of the panel's laid-out extent was painted outside the
    /// group's region: at full opacity, and never cleared by the group. An inner matrix
    /// without a bounded image falls back to the laid-out answer.
    pub(crate) fn opacity_extent_with(
        &self,
        items: &[DisplayListItem],
        push: usize,
        transforms: &HashMap<usize, ComputedTransform3D>,
    ) -> Option<LogicalRect> {
        let Some(nest) = self.opacity_nesting.get(&push) else {
            return self.opacity_extent(push);
        };
        let mut extent = nest.own;
        for child in &nest.children {
            let Some(DisplayListItem::PushReferenceFrame { transform_key, initial_transform, bounds }) =
                items.get(*child)
            else {
                return self.opacity_extent(push);
            };
            let m = transforms.get(&transform_key.id).map_or(&initial_transform.m, |t| &t.m);
            let image = self
                .extent_with(items, *child, transforms)
                .and_then(|inside| frame_image(bounds.inner().origin, m, inside));
            let Some(image) = image else {
                return self.opacity_extent(push);
            };
            extent = rect_union(extent, image);
        }
        Some(extent)
    }

    /// What the picture of the frame pushed at `push` depends on besides its items; `None`
    /// when nothing is bound inside it.
    pub(crate) fn inner_of(&self, push: usize) -> Option<&FrameInner> {
        self.inner.get(&push)
    }

    /// The opacity group pushed at `push`, when a walk may step from its push to past its pop
    /// ([`OpacityScope`]); `None` for a group that is not self-contained or is never popped,
    /// and for an item that is no `PushOpacity`.
    pub(crate) fn opacity_scope_at(&self, push: usize) -> Option<&OpacityScope> {
        self.opacity_scopes.get(&push)
    }

    /// The index of the pop of the frame pushed at `push`.
    pub(crate) fn end_of(&self, push: usize) -> Option<usize> {
        self.entry(push).map(|f| f.end)
    }

    /// How many frames the list has.
    pub(crate) const fn len(&self) -> usize {
        self.frames.len()
    }
}

/// The [`FrameIndex`] a [`DisplayList`] keeps, and how many items the scans that made the
/// indexes of this list have read in all (a number the list keeps, so that a frame can say how
/// much scanning it owed: [`DisplayList::index_items_scanned`]).
#[derive(Default)]
pub struct FrameIndexCell(
    std::sync::Mutex<Option<Arc<FrameIndex>>>,
    std::sync::atomic::AtomicU64,
);

impl FrameIndexCell {
    /// Drop the index: the items changed.
    pub fn clear(&self) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = None;
        }
    }

    /// An index of `items` items was made.
    fn note_scanned(&self, items: usize) {
        self.1.fetch_add(items as u64, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A copy of a list starts without the index: its items may change before they are asked about.
impl Clone for FrameIndexCell {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl core::fmt::Debug for FrameIndexCell {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("FrameIndexCell")
    }
}

impl DisplayList {
    /// The list's [`FrameIndex`], made on the first ask (and again when the items were replaced
    /// behind the list's back: another buffer or length).
    pub(crate) fn frame_index(&self) -> Arc<FrameIndex> {
        let (ptr, len) = (self.items.as_ptr() as usize, self.items.len());
        if let Ok(mut slot) = self.frame_index.0.lock() {
            if let Some(index) = slot.as_ref() {
                if index.items_ptr == ptr && index.items_len == len {
                    return Arc::clone(index);
                }
            }
            let index = Arc::new(FrameIndex::of(self));
            self.frame_index.note_scanned(len);
            *slot = Some(Arc::clone(&index));
            return index;
        }
        self.frame_index.note_scanned(len);
        Arc::new(FrameIndex::of(self))
    }

    /// How many items the scans that made this list's frame indexes have read since the list was
    /// made: one pass over the items each time an index is made (the first ask, and again after
    /// the items changed). A frame that asks a list nothing new adds nothing to it.
    #[must_use]
    pub(crate) fn index_items_scanned(&self) -> u64 {
        self.frame_index.1.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Internal builder to accumulate display list items during generation.
#[derive(Debug, Default)]
struct DisplayListBuilder {
    items: Vec<DisplayListItem>,
    node_mapping: Vec<Option<NodeId>>,
    /// Current node being processed (set by generator)
    current_node: Option<NodeId>,
    /// Collected debug messages (transferred to ctx on finalize)
    debug_messages: Vec<LayoutDebugMessage>,
    /// Whether debug logging is enabled
    debug_enabled: bool,
    /// Y-positions where forced page breaks should occur
    forced_page_breaks: Vec<ForcedBreak>,
    /// Index ranges of items from fixed-position elements (for paged media replication)
    fixed_position_item_ranges: Vec<(usize, usize)>,
    /// Start index of the current fixed-position element being built, if any
    fixed_position_start: Option<usize>,
    /// Current (layout index, phase) for `layout_node_mapping` — see
    /// [`DisplayList::layout_node_mapping`].
    current_layout: Option<(usize, EmitPhase)>,
    layout_node_mapping: Vec<Option<(usize, EmitPhase)>>,
    /// One-shot: the uniform background for the NEXT pushed item (set by
    /// `push_text_run` / the patch copy just before pushing a Text item).
    next_text_bg: Option<(ColorU, WindowLogicalRect)>,
    uniform_text_bgs: Vec<Option<(ColorU, WindowLogicalRect)>>,
    /// The ink of the NEXT pushed item, a text run ([`DisplayList::text_ink`]): one-shot,
    /// like `next_text_bg`.
    pub(crate) next_text_ink: Option<TextInk>,
    text_ink: Vec<Option<TextInk>>,
    /// One-shot: the `(unselected, selected)` colours for the NEXT pushed
    /// item — see [`DisplayList::text_selection_colors`].
    pub(crate) next_text_selection_colors: Option<(ColorU, ColorU)>,
    text_selection_colors: Vec<Option<(ColorU, ColorU)>>,
    /// The nodes whose solid background is bound to a colour key while it
    /// fades (`GpuValueCache::color_keys` of the DOM being built): their
    /// background rect carries the key ([`DisplayList::color_bindings`]).
    bound_colors: BTreeMap<NodeId, ColorKey>,
    /// The ids of the keys of `bound_colors`: what a run copied from the list before asks
    /// for each of its bound rects (`try_copy_cached_run`). It asked every key of
    /// `bound_colors` per copied rect: with a key per label that has a `:hover` background
    /// (audit A4-23) that is labels x labels per pass.
    bound_color_ids: std::collections::BTreeSet<usize>,
    /// One-shot: the colour key of the NEXT pushed item.
    next_color_binding: Option<ColorKey>,
    color_bindings: Vec<Option<ColorKey>>,
    /// The carets pushed so far ([`DisplayList::carets`]).
    carets: Vec<(usize, ColorU)>,
    /// The indices of the opacity groups open around the next item: each
    /// `PopOpacity` widens its push to what the group painted
    /// ([`group_paint_bounds`]).
    open_opacity_groups: Vec<usize>,
    /// The outlines painted in the boxes' own decorations of the stacking context being built,
    /// held back to its end ([`DeferredOutline`]).
    deferred_outlines: Vec<DeferredOutline>,
    /// The layout box whose decorations are painted now, when its outline waits for the end of
    /// its stacking context; `None` paints the outline where the decorations are.
    defer_outline_of: Option<usize>,
}

/// An outline waiting for the end of the stacking context its box is painted in: CSS 2.2
/// Appendix E paints the outlines of a context last, over everything the context holds, the
/// boxes that come after the one they belong to included.
#[derive(Debug, Clone)]
struct DeferredOutline {
    /// The layout box the outline belongs to: it is painted in the clips and scroll frames
    /// the box is.
    node_index: usize,
    dom_id: Option<NodeId>,
    border_box: LogicalRect,
    radius: StyleBorderRadius,
    outline: super::getters::OutlineInfo,
}

impl DisplayListBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) const fn with_debug(debug_enabled: bool) -> Self {
        Self {
            items: Vec::new(),
            node_mapping: Vec::new(),
            current_node: None,
            debug_messages: Vec::new(),
            debug_enabled,
            forced_page_breaks: Vec::new(),
            fixed_position_item_ranges: Vec::new(),
            fixed_position_start: None,
            current_layout: None,
            layout_node_mapping: Vec::new(),
            next_text_bg: None,
            uniform_text_bgs: Vec::new(),
            next_text_ink: None,
            text_ink: Vec::new(),
            next_text_selection_colors: None,
            text_selection_colors: Vec::new(),
            bound_colors: BTreeMap::new(),
            bound_color_ids: std::collections::BTreeSet::new(),
            next_color_binding: None,
            color_bindings: Vec::new(),
            carets: Vec::new(),
            open_opacity_groups: Vec::new(),
            deferred_outlines: Vec::new(),
            defer_outline_of: None,
        }
    }

    /// Binds the backgrounds this builder paints to the colour keys of `cache`
    /// ([`Self::bound_colors`]).
    pub(crate) fn bind_colors_of(&mut self, cache: &GpuValueCache) {
        self.bound_colors = cache.color_keys.iter().map(|(n, k)| (*n, *k)).collect();
        self.bound_color_ids = self.bound_colors.values().map(|key| key.id).collect();
    }

    /// Log a debug message if debug is enabled
    fn debug_log(&mut self, message: String) {
        if self.debug_enabled {
            self.debug_messages.push(LayoutDebugMessage::info(message));
        }
    }

    /// Build the display list and transfer debug messages to the provided option
    pub(crate) fn build_with_debug(
        mut self,
        debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
    ) -> DisplayList {
        // Transfer collected debug messages to the context
        if let Some(msgs) = debug_messages.as_mut() {
            msgs.append(&mut self.debug_messages);
        }
        DisplayList {
            items: self.items,
            node_mapping: self.node_mapping,
            forced_page_breaks: self.forced_page_breaks,
            fixed_position_item_ranges: self.fixed_position_item_ranges,
            layout_node_mapping: self.layout_node_mapping,
            uniform_text_bgs: self.uniform_text_bgs,
            text_ink: self.text_ink,
            text_selection_colors: self.text_selection_colors,
            color_bindings: self.color_bindings,
            carets: self.carets,
            frame_index: FrameIndexCell::default(),
            translated_since_painted: std::collections::BTreeSet::new(),
        }
    }

    /// Set the current node context for subsequent push operations
    pub(crate) const fn set_current_node(&mut self, node_id: Option<NodeId>) {
        self.current_node = node_id;
    }

    /// Tag subsequent pushes with (layout index, phase). `None` = untagged
    /// (equivalent to `ScWalk` for patching purposes — never substituted).
    pub(crate) const fn set_current_layout(&mut self, tag: Option<(usize, EmitPhase)>) {
        self.current_layout = tag;
    }

    /// The current node context (to save/restore around pushes that must be
    /// attributed to a DIFFERENT node, e.g. inline images inside an IFC).
    pub(crate) const fn current_node(&self) -> Option<NodeId> {
        self.current_node
    }

    /// Mark the start of a fixed-position element's display items.
    pub(crate) const fn begin_fixed_position_element(&mut self) {
        self.fixed_position_start = Some(self.items.len());
    }

    /// Mark the end of a fixed-position element's display items.
    /// Records the (start, end) index range for paged media replication.
    pub(crate) fn end_fixed_position_element(&mut self) {
        if let Some(start) = self.fixed_position_start.take() {
            let end = self.items.len();
            if end > start {
                self.fixed_position_item_ranges.push((start, end));
            }
        }
    }

    /// Register a forced page break at the given Y position, remembering the
    /// node whose break property caused it (diagnostics: surfaces in
    /// `PageBreakPosition::causing_node`).
    /// This is used for CSS break-before: always and break-after: always.
    pub(crate) fn add_forced_page_break(&mut self, y_position: f32, causing_node: Option<NodeId>) {
        // No duplicates, sorted by Y. The list is kept that way, so the
        // place of a break - or the break that is already there - is found
        // by bisection; it was a scan for the duplicate and a sort of the
        // whole list per break (quadratic in the breaks of a long document:
        // 10,000 forced breaks were 50 million compares and 10,000 sorts).
        //
        // A position that is not a number equals no break, itself included:
        // it is recorded on every call, as it always was, behind the numbers
        // (which stay sorted among themselves).
        let numbers = self.forced_page_breaks.len()
            - self
                .forced_page_breaks
                .iter()
                .rev()
                .take_while(|b| b.y.is_nan())
                .count();
        let new_break = ForcedBreak {
            y: y_position,
            causing_node,
        };
        if y_position.is_nan() {
            self.forced_page_breaks.push(new_break);
            return;
        }
        let place = self.forced_page_breaks[..numbers].binary_search_by(|b| {
            b.y.partial_cmp(&y_position)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        if let Err(at) = place {
            self.forced_page_breaks.insert(at, new_break);
        }
    }

    /// Push an item and record its node mapping.
    ///
    /// Drops items whose geometry is still the UNASSIGNED-POSITION SENTINEL.
    ///
    /// `calculated_positions` seeds entries with `f32::MIN`, and an inline text
    /// node's own box position is never assigned — see the comment on
    /// `paint_text_selection`, which anchors to the IFC root precisely because
    /// "the node's OWN box position is never assigned (stays the `f32::MIN`
    /// sentinel)". That workaround is local to one caller; the other thirteen
    /// readers of `calculated_positions` get the raw sentinel.
    ///
    /// The published 0.2.0 azul-self-test-linux display list carried 24 of
    /// them, e.g.
    ///
    /// ```text
    /// Border      { bounds: WindowLogicalRect(624x0 @ (-3.4028235e38, -3.4028235e38)) }
    /// HitTestArea { bounds: WindowLogicalRect(624x0 @ (-3.4028235e38, -3.4028235e38)) }
    /// ```
    ///
    /// A `Border` at -3.4e38 is merely invisible. A `HitTestArea` there is
    /// ACTIVELY WRONG: it is a live hit-test rectangle at a coordinate no
    /// pointer can reach, and any arithmetic on it (offsetting into a parent
    /// space, unioning a bounding box) produces infinities that then propagate
    /// into rects that ARE on screen.
    ///
    /// Dropping is right rather than clamping to the origin: the item has no
    /// position, and inventing (0,0) would put a phantom border and a live
    /// hit target in the top-left corner of the window. An item nobody can
    /// see and nobody can click is exactly what an unpositioned node should
    /// contribute.
    fn push_item(&mut self, item: DisplayListItem) {
        // The ink announced for this item (a text run): taken here, so that an item that is
        // dropped below does not leave it for the next one.
        let ink = self.next_text_ink.take();
        // A TextLayout carrying `FontHash::invalid()` (0) describes text in a
        // font that does not exist. Verified before dropping it, because
        // "harmless metadata" is a claim that has to be checked:
        //   * compositor2.rs   — explicit no-op, "handled elsewhere (via PushCachedTextRuns)"; the
        //     GPU path never draws it
        //   * cpurender/raster — "TextLayout is metadata for PDF/accessibility - skip in CPU
        //     rendering"
        //   * hit-testing      — uses separate HitTestArea items
        //   * selection        — uses get_selection_rects on the inline layout, not display-list
        //     items
        //   * scan_used_fonts  — reads font_hash (fixed separately: 0 was being turned into a
        //     phantom FontKey and marked live)
        //   * PDF export       — cannot render text in a font it cannot resolve
        // So nothing draws, hits, or selects it, and the one consumer that read
        // it was harmed by doing so.
        if let DisplayListItem::TextLayout { font_hash, .. } = &item {
            if font_hash.font_hash == 0 {
                #[cfg(debug_assertions)]
                eprintln!(
                    "[azul][displaylist] dropping a TextLayout with FontHash::invalid() — its \
                     font never resolved, so no renderer would have drawn it"
                );
                return;
            }
        }
        if let Some(b) = item.bounds() {
            let unassigned = |v: f32| !v.is_finite() || v <= UNASSIGNED_POSITION_LIMIT;
            if unassigned(b.origin.x) || unassigned(b.origin.y) {
                #[cfg(debug_assertions)]
                eprintln!(
                    "[azul][displaylist] dropping {item:?} at an unassigned position ({}, {}) — \
                     its layout node never received a computed position",
                    b.origin.x, b.origin.y,
                );
                return;
            }
        }
        // Structural push/pop items get NO node attribution. Before this,
        // they inherited whatever `current_node` the LAST paint call leaked —
        // a PopStackingContext attributed to some text node that happened to
        // paint last. No consumer legitimately reads a break property or a
        // damage source off a Push/Pop, and the leak made attribution
        // pass-history-dependent (the DL-patch golden test caught patched
        // and full passes disagreeing about it).
        let attr = if matches!(
            item,
            DisplayListItem::PushClip { .. }
                | DisplayListItem::PopClip
                | DisplayListItem::PushImageMaskClip { .. }
                | DisplayListItem::PopImageMaskClip
                | DisplayListItem::PushScrollFrame { .. }
                | DisplayListItem::PopScrollFrame
                | DisplayListItem::PushStackingContext { .. }
                | DisplayListItem::PopStackingContext
                | DisplayListItem::PushReferenceFrame { .. }
                | DisplayListItem::PopReferenceFrame
                | DisplayListItem::PushFilter { .. }
                | DisplayListItem::PopFilter
                | DisplayListItem::PushBackdropFilter { .. }
                | DisplayListItem::PopBackdropFilter
                | DisplayListItem::PushOpacity { .. }
                | DisplayListItem::PopOpacity
        ) {
            None
        } else {
            self.current_node
        };
        // An opacity group fades everything it paints, its box-shadow and
        // the children that overflow its box included, so its push carries
        // the bounds of that paint rather than of its box: the renderers blend
        // (incremental CPU) or allocate the layer (compositor) over them.
        match &item {
            DisplayListItem::PushOpacity { .. } => self.open_opacity_groups.push(self.items.len()),
            DisplayListItem::PopOpacity => {
                if let Some(start) = self.open_opacity_groups.pop() {
                    let painted = group_paint_bounds(&self.items[start + 1..]);
                    if let Some(DisplayListItem::PushOpacity { bounds, .. }) =
                        self.items.get_mut(start)
                    {
                        if let Some(painted) = painted {
                            *bounds = rect_union(*bounds.inner(), painted).into();
                        }
                    }
                }
            }
            _ => {}
        }
        self.items.push(item);
        self.node_mapping.push(attr);
        self.layout_node_mapping.push(self.current_layout);
        self.uniform_text_bgs.push(self.next_text_bg.take());
        // (Only a text run has ink.)
        self.text_ink.push(
            ink.filter(|_| matches!(self.items.last(), Some(DisplayListItem::Text { .. }))),
        );
        self.text_selection_colors
            .push(self.next_text_selection_colors.take());
        self.color_bindings.push(self.next_color_binding.take());
    }

    pub(crate) fn build(self) -> DisplayList {
        DisplayList {
            items: self.items,
            node_mapping: self.node_mapping,
            forced_page_breaks: self.forced_page_breaks,
            fixed_position_item_ranges: self.fixed_position_item_ranges,
            layout_node_mapping: self.layout_node_mapping,
            uniform_text_bgs: self.uniform_text_bgs,
            text_ink: self.text_ink,
            text_selection_colors: self.text_selection_colors,
            color_bindings: self.color_bindings,
            carets: self.carets,
            frame_index: FrameIndexCell::default(),
            translated_since_painted: std::collections::BTreeSet::new(),
        }
    }

    pub(crate) fn push_hit_test_area(&mut self, bounds: LogicalRect, tag: DisplayListTagId) {
        self.push_item(DisplayListItem::HitTestArea {
            bounds: bounds.into(),
            tag,
        });
    }

    /// Push a simple single-color scrollbar (legacy method).
    pub(crate) fn push_scrollbar(
        &mut self,
        bounds: LogicalRect,
        color: ColorU,
        orientation: ScrollbarOrientation,
        opacity_key: Option<OpacityKey>,
        hit_id: Option<azul_core::hit_test::ScrollbarHitId>,
    ) {
        if color.a > 0 || opacity_key.is_some() {
            // Optimization: Don't draw fully transparent items without opacity keys.
            self.push_item(DisplayListItem::ScrollBar {
                bounds: bounds.into(),
                color,
                orientation,
                opacity_key,
                hit_id,
            });
        }
    }

    /// Push a fully styled scrollbar with track, thumb, and optional buttons.
    pub(crate) fn push_scrollbar_styled(&mut self, info: ScrollbarDrawInfo) {
        // Only push if at least the thumb or track is visible
        if info.thumb_color.a > 0 || info.track_color.a > 0 || info.opacity_key.is_some() {
            self.push_item(DisplayListItem::ScrollBarStyled {
                info: Box::new(info),
            });
        }
    }

    pub(crate) fn push_rect(
        &mut self,
        bounds: LogicalRect,
        color: ColorU,
        border_radius: BorderRadius,
    ) {
        if color.a > 0 {
            // Optimization: Don't draw fully transparent items.
            self.push_item(DisplayListItem::Rect {
                bounds: bounds.into(),
                color,
                border_radius,
            });
        }
    }

    /// One background layer over `bounds`: a colour fills it, a gradient or an
    /// image is drawn to it. The one place a `StyleBackgroundContent` becomes
    /// a display item. An image resolves through `content`: a render callback
    /// paints the frame it last drew for this layer (the content overlay),
    /// so the list draws a picture, not the callback.
    pub(crate) fn push_background_layer(
        &mut self,
        bounds: LogicalRect,
        layer: &azul_css::props::style::StyleBackgroundContent,
        border_radius: BorderRadius,
        content: &crate::overlay::ResolvedContent<'_>,
    ) {
        use azul_css::props::style::StyleBackgroundContent;

        match layer {
            StyleBackgroundContent::Color(color) => {
                // A background whose colour fades is bound to its key, and
                // pushed even while transparent: a fade in from transparent
                // has a rect to bind from its first frame.
                match self.current_node.and_then(|n| self.bound_colors.get(&n).copied()) {
                    Some(key) => {
                        self.next_color_binding = Some(key);
                        self.push_item(DisplayListItem::Rect {
                            bounds: bounds.into(),
                            color: *color,
                            border_radius,
                        });
                    }
                    None => self.push_rect(bounds, *color, border_radius),
                }
            }
            StyleBackgroundContent::LinearGradient(gradient) => {
                self.push_linear_gradient(bounds, gradient.clone(), border_radius);
            }
            StyleBackgroundContent::RadialGradient(gradient) => {
                self.push_radial_gradient(bounds, gradient.clone(), border_radius);
            }
            StyleBackgroundContent::ConicGradient(gradient) => {
                self.push_conic_gradient(bounds, gradient.clone(), border_radius);
            }
            StyleBackgroundContent::Image(image_id) => {
                if let Some(image_ref) = content.background_image(image_id, self.current_node) {
                    self.push_image(bounds, image_ref, border_radius);
                }
            }
            StyleBackgroundContent::SystemColor(_s) => {
                // Never reached from the generator: `get_background_contents`
                // resolves every `system:` colour against the cascade's context
                // before a layer gets here. A caller that bypasses the getter
                // gets nothing painted rather than a colour of the wrong theme.
            }
        }
    }

    /// One background layer over `area`, drawn from tiles of `tile` repeated
    /// per `repeat` (CSS Backgrounds 3 s3.4, [`background_tiles`]). How the
    /// canvas paints the root's background: over the whole window, with a
    /// gradient or an image sized and anchored by the root's box. A colour
    /// has no tile, it fills `area`.
    pub(crate) fn push_background_layer_tiled(
        &mut self,
        area: LogicalRect,
        tile: LogicalRect,
        repeat: azul_css::props::style::StyleBackgroundRepeat,
        layer: &azul_css::props::style::StyleBackgroundContent,
        content: &crate::overlay::ResolvedContent<'_>,
    ) {
        use azul_css::props::style::StyleBackgroundContent;

        if matches!(
            layer,
            StyleBackgroundContent::Color(_) | StyleBackgroundContent::SystemColor(_)
        ) {
            self.push_background_layer(area, layer, BorderRadius::default(), content);
            return;
        }
        for t in background_tiles(tile, area, repeat) {
            self.push_background_layer(t, layer, BorderRadius::default(), content);
        }
    }

    /// One image or gradient layer drawn from `tile` (placed by
    /// [`background_tile`]), repeated per `repeat` over its painting area
    /// `area` and cut to it with the area's `radius`. A tile that is exactly
    /// the area is drawn as one item, rounded like the area, without a clip.
    pub(crate) fn push_background_layer_placed(
        &mut self,
        area: LogicalRect,
        radius: BorderRadius,
        tile: LogicalRect,
        repeat: azul_css::props::style::StyleBackgroundRepeat,
        layer: &azul_css::props::style::StyleBackgroundContent,
        content: &crate::overlay::ResolvedContent<'_>,
    ) {
        let overlaps = |t: &LogicalRect| {
            t.origin.x < area.origin.x + area.size.width
                && t.origin.x + t.size.width > area.origin.x
                && t.origin.y < area.origin.y + area.size.height
                && t.origin.y + t.size.height > area.origin.y
        };
        let tiles: Vec<LogicalRect> = background_tiles(tile, area, repeat)
            .into_iter()
            .filter(|t| t.size.width > 0.0 && t.size.height > 0.0 && overlaps(t))
            .collect();
        let same = |a: f32, b: f32| (a - b).abs() < 0.001;
        match tiles.as_slice() {
            [] => {}
            [only]
                if same(only.origin.x, area.origin.x)
                    && same(only.origin.y, area.origin.y)
                    && same(only.size.width, area.size.width)
                    && same(only.size.height, area.size.height) =>
            {
                self.push_background_layer(area, layer, radius, content);
            }
            _ => {
                self.push_clip(area, radius);
                for t in tiles {
                    self.push_background_layer(t, layer, BorderRadius::default(), content);
                }
                self.pop_clip();
            }
        }
    }

    /// Paint backgrounds and border for inline text elements.
    ///
    /// Similar to `DisplayListGenerator::paint_box_decorations` (a box's
    /// shadows, backgrounds and border) but uses `InlineBorderInfo` which stores
    /// pre-resolved pixel values instead of CSS property values. This is used for
    /// inline (display: inline) elements where the border info is computed during
    /// text layout and stored in the glyph runs.
    pub(crate) fn push_inline_backgrounds_and_border(
        &mut self,
        bounds: LogicalRect,
        background_color: Option<ColorU>,
        background_contents: &[azul_css::props::style::StyleBackgroundContent],
        border: Option<&text3::cache::InlineBorderInfo>,
        content: &crate::overlay::ResolvedContent<'_>,
    ) {
        // The layers hold the solid colour too (`background_color` is their
        // first `Color` layer, kept for the PDF runs): painting both drew a
        // span's background twice, a translucent one twice as dark. The
        // colour alone only when there are no layers.
        if background_contents.is_empty() {
            if let Some(bg_color) = background_color {
                self.push_rect(bounds, bg_color, BorderRadius::default());
            }
        }

        // Paint all background layers in order (CSS paints backgrounds back to front)
        for bg in background_contents {
            self.push_background_layer(bounds, bg, BorderRadius::default(), content);
        }

        // Paint border if present
        // CSS 2.2 §8.6: suppress left/right borders at split points, respecting direction
        if let Some(border) = border {
            let effective_left = if border.left_inset() > 0.0 {
                border.left
            } else {
                0.0
            };
            let effective_right = if border.right_inset() > 0.0 {
                border.right
            } else {
                0.0
            };
            if border.top > 0.0
                || effective_right > 0.0
                || border.bottom > 0.0
                || effective_left > 0.0
            {
                let border_widths = StyleBorderWidths {
                    top: Some(CssPropertyValue::Exact(LayoutBorderTopWidth {
                        inner: PixelValue::px(border.top),
                    })),
                    right: Some(CssPropertyValue::Exact(LayoutBorderRightWidth {
                        inner: PixelValue::px(effective_right),
                    })),
                    bottom: Some(CssPropertyValue::Exact(LayoutBorderBottomWidth {
                        inner: PixelValue::px(border.bottom),
                    })),
                    left: Some(CssPropertyValue::Exact(LayoutBorderLeftWidth {
                        inner: PixelValue::px(effective_left),
                    })),
                };
                let border_colors = StyleBorderColors {
                    top: Some(CssPropertyValue::Exact(StyleBorderTopColor {
                        inner: border.top_color,
                    })),
                    right: Some(CssPropertyValue::Exact(StyleBorderRightColor {
                        inner: border.right_color,
                    })),
                    bottom: Some(CssPropertyValue::Exact(StyleBorderBottomColor {
                        inner: border.bottom_color,
                    })),
                    left: Some(CssPropertyValue::Exact(StyleBorderLeftColor {
                        inner: border.left_color,
                    })),
                };
                let border_styles = StyleBorderStyles {
                    top: Some(CssPropertyValue::Exact(StyleBorderTopStyle {
                        inner: BorderStyle::Solid,
                    })),
                    right: Some(CssPropertyValue::Exact(StyleBorderRightStyle {
                        inner: BorderStyle::Solid,
                    })),
                    bottom: Some(CssPropertyValue::Exact(StyleBorderBottomStyle {
                        inner: BorderStyle::Solid,
                    })),
                    left: Some(CssPropertyValue::Exact(StyleBorderLeftStyle {
                        inner: BorderStyle::Solid,
                    })),
                };
                let radius_px = PixelValue::px(border.radius.unwrap_or(0.0));
                let border_radius = StyleBorderRadius {
                    top_left: radius_px,
                    top_right: radius_px,
                    bottom_left: radius_px,
                    bottom_right: radius_px,
                };

                self.push_border(
                    bounds,
                    border_widths,
                    border_colors,
                    border_styles,
                    border_radius,
                );
            }
        }
    }

    /// Push a linear gradient background
    pub(crate) fn push_linear_gradient(
        &mut self,
        bounds: LogicalRect,
        gradient: LinearGradient,
        border_radius: BorderRadius,
    ) {
        self.push_item(DisplayListItem::LinearGradient {
            bounds: bounds.into(),
            gradient,
            border_radius,
        });
    }

    /// Push a radial gradient background
    pub(crate) fn push_radial_gradient(
        &mut self,
        bounds: LogicalRect,
        gradient: RadialGradient,
        border_radius: BorderRadius,
    ) {
        self.push_item(DisplayListItem::RadialGradient {
            bounds: bounds.into(),
            gradient,
            border_radius,
        });
    }

    /// Push a conic gradient background
    pub(crate) fn push_conic_gradient(
        &mut self,
        bounds: LogicalRect,
        gradient: ConicGradient,
        border_radius: BorderRadius,
    ) {
        self.push_item(DisplayListItem::ConicGradient {
            bounds: bounds.into(),
            gradient,
            border_radius,
        });
    }

    pub(crate) fn push_selection_rect(
        &mut self,
        bounds: LogicalRect,
        color: ColorU,
        border_radius: BorderRadius,
    ) {
        if color.a > 0 {
            self.push_item(DisplayListItem::SelectionRect {
                bounds: bounds.into(),
                color,
                border_radius,
            });
        }
    }

    /// `color` is the colour the caret is painted in NOW (alpha 0 in the
    /// blink-off phase), `shown` the one it has while it shows: the blink
    /// flips between them in place ([`DisplayList::set_carets_visible`]).
    pub(crate) fn push_cursor_rect(&mut self, bounds: LogicalRect, color: ColorU, shown: ColorU) {
        // Always emit the caret item — even with alpha == 0 in the blink-off phase — so
        // the display-list item COUNT stays stable across blink phases. That lets
        // compute_display_list_damage diff it down to a caret-sized rect instead of
        // falling back to a full-window repaint every ~530ms.
        self.carets.push((self.items.len(), shown));
        self.push_item(DisplayListItem::CursorRect {
            bounds: bounds.into(),
            color,
        });
    }
    pub(crate) fn push_clip(&mut self, bounds: LogicalRect, border_radius: BorderRadius) {
        self.push_item(DisplayListItem::PushClip {
            bounds: bounds.into(),
            border_radius,
        });
    }
    pub(crate) fn pop_clip(&mut self) {
        self.push_item(DisplayListItem::PopClip);
    }
    pub(crate) fn push_image_mask_clip(
        &mut self,
        bounds: LogicalRect,
        mask_image: Option<ImageRef>,
        mask_rect: LogicalRect,
        geometry: Option<MaskGeometry>,
    ) {
        self.push_item(DisplayListItem::PushImageMaskClip {
            bounds: bounds.into(),
            mask_image,
            mask_rect: mask_rect.into(),
            geometry,
        });
    }
    pub(crate) fn pop_image_mask_clip(&mut self) {
        self.push_item(DisplayListItem::PopImageMaskClip);
    }
    pub(crate) fn push_scroll_frame(
        &mut self,
        clip_bounds: LogicalRect,
        content_size: LogicalSize,
        scroll_id: LocalScrollId,
    ) {
        self.push_item(DisplayListItem::PushScrollFrame {
            clip_bounds: clip_bounds.into(),
            content_size,
            scroll_id,
        });
    }
    pub(crate) fn pop_scroll_frame(&mut self) {
        self.push_item(DisplayListItem::PopScrollFrame);
    }
    /// The view's place in the list, attributed to its HOST (`node_id`,
    /// layout node `layout_index`): it is the host's content. Pushed after the
    /// host's descendants, it took whatever node painted last - so a host
    /// whose own first item came after it (a scroll box's bar) ranked over its
    /// own page in hit testing, and took the page's clicks (`AzMonitor`'s
    /// process table).
    pub(crate) fn push_virtual_view_placeholder(
        &mut self,
        node_id: NodeId,
        layout_index: usize,
        bounds: LogicalRect,
        clip_rect: LogicalRect,
    ) {
        let (node, layout) = (self.current_node, self.current_layout);
        self.current_node = Some(node_id);
        self.current_layout = Some((layout_index, EmitPhase::Content));
        self.push_item(DisplayListItem::VirtualViewPlaceholder {
            node_id,
            bounds: bounds.into(),
            clip_rect: clip_rect.into(),
        });
        self.current_node = node;
        self.current_layout = layout;
    }
    /// A `<webview>`'s reserved rect (`DisplayListItem::WebView`),
    /// attributed to its node like a view placeholder: it is the node's own
    /// content. A composited web view's last `frame` is drawn there first,
    /// as an image of the node (patched in place by the next one).
    pub(crate) fn push_webview(
        &mut self,
        node_id: NodeId,
        layout_index: usize,
        bounds: LogicalRect,
        frame: Option<ImageRef>,
    ) {
        let (node, layout) = (self.current_node, self.current_layout);
        self.current_node = Some(node_id);
        self.current_layout = Some((layout_index, EmitPhase::Content));
        if let Some(frame) = frame {
            self.push_image(bounds, frame, BorderRadius::default());
        }
        self.push_item(DisplayListItem::WebView {
            node_id,
            bounds: bounds.into(),
        });
        self.current_node = node;
        self.current_layout = layout;
    }
    pub(crate) fn push_border(
        &mut self,
        bounds: LogicalRect,
        widths: StyleBorderWidths,
        colors: StyleBorderColors,
        styles: StyleBorderStyles,
        border_radius: StyleBorderRadius,
    ) {
        // A `Border` item exists only when some side actually PAINTS: a
        // positive width AND a style other than `none` / `hidden` on that
        // side (CSS Backgrounds 3 §4.2: `border-style: none` computes the
        // width to 0). "Any width is Some and any style is Some" was not
        // that test — the compact property cache answers `Some(0px)` and
        // `Some(none)` for every UNSET border, so every node in its normal
        // state carried an invisible zero-width Border item, while the same
        // node in a `:hover` / `:focus` / `:active` state (resolved through
        // the slow path, which answers `None`) carried none. A pseudo-state
        // flip therefore changed the item list without any restyle, and the
        // patched display list drifted from the wholesale build by exactly
        // those phantoms (`bug-scroll-offsets-hit-test` under
        // AZ_PATCH_VERIFY).
        let has_visible_border = Self::border_side_paints(
            widths
                .top
                .as_ref()
                .and_then(|w| w.get_property())
                .map(|w| w.inner),
            styles
                .top
                .as_ref()
                .and_then(|s| s.get_property())
                .map(|s| s.inner),
        ) || Self::border_side_paints(
            widths
                .right
                .as_ref()
                .and_then(|w| w.get_property())
                .map(|w| w.inner),
            styles
                .right
                .as_ref()
                .and_then(|s| s.get_property())
                .map(|s| s.inner),
        ) || Self::border_side_paints(
            widths
                .bottom
                .as_ref()
                .and_then(|w| w.get_property())
                .map(|w| w.inner),
            styles
                .bottom
                .as_ref()
                .and_then(|s| s.get_property())
                .map(|s| s.inner),
        ) || Self::border_side_paints(
            widths
                .left
                .as_ref()
                .and_then(|w| w.get_property())
                .map(|w| w.inner),
            styles
                .left
                .as_ref()
                .and_then(|s| s.get_property())
                .map(|s| s.inner),
        );

        if has_visible_border {
            self.push_item(DisplayListItem::Border {
                bounds: bounds.into(),
                widths,
                colors,
                styles,
                border_radius,
            });
        }
    }

    /// One border side paints when its width resolves above zero and its
    /// style draws something (`none` and `hidden` never do). Widths are
    /// resolved the way the rasterizer resolves them (no percentage basis,
    /// the default font size for em).
    fn border_side_paints(width: Option<PixelValue>, style: Option<BorderStyle>) -> bool {
        let width = width.map_or(0.0, |w| {
            w.to_pixels_internal(
                0.0,
                azul_css::props::basic::pixel::DEFAULT_FONT_SIZE,
                azul_css::props::basic::pixel::DEFAULT_FONT_SIZE,
            )
        });
        width > 0.0 && style.is_some_and(|s| !matches!(s, BorderStyle::None | BorderStyle::Hidden))
    }

    /// An outline (CSS UI 4 s4): a ring drawn outside the border box `border_box`,
    /// `outline.offset` away from the border edge and `outline.width` thick, in every line
    /// style a border has. It takes no room, so it is a plain `Border` item around the border
    /// box grown by the offset and the width, with the box's corner radii grown by the same
    /// distance (a square corner stays square). A radius given in percent stays one when it is
    /// half or more, the shape of a pill or a circle, and is resolved against the box's width
    /// otherwise.
    pub(crate) fn push_outline(
        &mut self,
        border_box: LogicalRect,
        radius: StyleBorderRadius,
        outline: &super::getters::OutlineInfo,
    ) {
        let reach = outline.offset + outline.width;
        let outer = LogicalRect::new(
            LogicalPosition::new(border_box.origin.x - reach, border_box.origin.y - reach),
            LogicalSize::new(
                reach.mul_add(2.0, border_box.size.width),
                reach.mul_add(2.0, border_box.size.height),
            ),
        );
        if outer.size.width <= 0.0 || outer.size.height <= 0.0 {
            return;
        }
        let grown = |corner: PixelValue| -> PixelValue {
            let px = if corner.metric == azul_css::props::basic::SizeMetric::Percent {
                if corner.number.get() >= 50.0 {
                    return corner;
                }
                corner.number.get() / 100.0 * border_box.size.width
            } else {
                corner.to_pixels_internal(0.0, 0.0, 0.0)
            };
            if px > 0.0 {
                PixelValue::px((px + reach).max(0.0))
            } else {
                PixelValue::zero()
            }
        };
        let width = PixelValue::px(outline.width);
        let style = outline.style;
        let color = outline.color;
        self.push_border(
            outer,
            StyleBorderWidths {
                top: Some(CssPropertyValue::Exact(LayoutBorderTopWidth { inner: width })),
                right: Some(CssPropertyValue::Exact(LayoutBorderRightWidth { inner: width })),
                bottom: Some(CssPropertyValue::Exact(LayoutBorderBottomWidth { inner: width })),
                left: Some(CssPropertyValue::Exact(LayoutBorderLeftWidth { inner: width })),
            },
            StyleBorderColors {
                top: Some(CssPropertyValue::Exact(StyleBorderTopColor { inner: color })),
                right: Some(CssPropertyValue::Exact(StyleBorderRightColor { inner: color })),
                bottom: Some(CssPropertyValue::Exact(StyleBorderBottomColor { inner: color })),
                left: Some(CssPropertyValue::Exact(StyleBorderLeftColor { inner: color })),
            },
            StyleBorderStyles {
                top: Some(CssPropertyValue::Exact(StyleBorderTopStyle { inner: style })),
                right: Some(CssPropertyValue::Exact(StyleBorderRightStyle { inner: style })),
                bottom: Some(CssPropertyValue::Exact(StyleBorderBottomStyle { inner: style })),
                left: Some(CssPropertyValue::Exact(StyleBorderLeftStyle { inner: style })),
            },
            StyleBorderRadius {
                top_left: grown(radius.top_left),
                top_right: grown(radius.top_right),
                bottom_left: grown(radius.bottom_left),
                bottom_right: grown(radius.bottom_right),
            },
        );
    }

    pub(crate) fn push_stacking_context(&mut self, z_index: i32, bounds: LogicalRect) {
        self.push_item(DisplayListItem::PushStackingContext {
            z_index,
            bounds: bounds.into(),
        });
    }

    pub(crate) fn pop_stacking_context(&mut self) {
        self.push_item(DisplayListItem::PopStackingContext);
    }

    /// A reference frame for the transform of `owner` - the node whose
    /// transform it applies. Structural items get no node attribution from
    /// the leaked `current_node` (see `push_item`), but a reference frame's
    /// OWNER is part of what it is: the `VirtualView` placement walk
    /// (`headless::resolve_virtual_view_placements`) resolves the frame's
    /// live matrix by it, and without it a transformed host's child dom was
    /// placed (and hit-tested) untransformed.
    pub(crate) fn push_reference_frame(
        &mut self,
        transform_key: TransformKey,
        initial_transform: ComputedTransform3D,
        bounds: LogicalRect,
        owner: Option<NodeId>,
    ) {
        self.push_item(DisplayListItem::PushReferenceFrame {
            transform_key,
            initial_transform,
            bounds: bounds.into(),
        });
        if let Some(slot) = self.node_mapping.last_mut() {
            *slot = owner;
        }
    }

    pub(crate) fn pop_reference_frame(&mut self) {
        self.push_item(DisplayListItem::PopReferenceFrame);
    }

    pub(crate) fn push_text_run(
        &mut self,
        glyphs: Vec<GlyphInstance>,
        font_hash: FontHash, // Just the hash, not the full FontRef
        font_size_px: f32,
        color: ColorU,
        clip_rect: LogicalRect,
        line_box: LogicalRect,
        source_node_index: Option<usize>,
        uniform_bg: Option<(ColorU, WindowLogicalRect)>,
    ) {
        self.debug_log(format!(
            "[push_text_run] {} glyphs, font_size={}px, color=({},{},{},{}), clip={:?}",
            glyphs.len(),
            font_size_px,
            color.r,
            color.g,
            color.b,
            color.a,
            clip_rect
        ));

        if !glyphs.is_empty() && color.a > 0 {
            self.next_text_bg = uniform_bg;
            self.push_item(DisplayListItem::Text {
                glyphs,
                font_hash,
                font_size_px,
                color,
                clip_rect: clip_rect.into(),
                line_box: line_box.into(),
                source_node_index,
            });
        } else {
            // Nothing pushed: the one-shot must not land on the next item.
            self.next_text_selection_colors = None;
            self.next_text_ink = None;
            self.debug_log(format!(
                "[push_text_run] SKIPPED: glyphs.is_empty()={}, color.a={}",
                glyphs.is_empty(),
                color.a
            ));
        }
    }

    pub(crate) fn push_text_layout(
        &mut self,
        layout: Arc<dyn std::any::Any + Send + Sync>,
        bounds: LogicalRect,
        font_hash: FontHash,
        font_size_px: f32,
        color: ColorU,
    ) {
        if color.a > 0 {
            self.push_item(DisplayListItem::TextLayout {
                layout,
                bounds: bounds.into(),
                font_hash,
                font_size_px,
                color,
            });
        }
    }

    pub(crate) fn push_underline(&mut self, bounds: LogicalRect, color: ColorU, thickness: f32) {
        if color.a > 0 && thickness > 0.0 {
            self.push_item(DisplayListItem::Underline {
                bounds: bounds.into(),
                color,
                thickness,
            });
        }
    }

    pub(crate) fn push_strikethrough(
        &mut self,
        bounds: LogicalRect,
        color: ColorU,
        thickness: f32,
    ) {
        if color.a > 0 && thickness > 0.0 {
            self.push_item(DisplayListItem::Strikethrough {
                bounds: bounds.into(),
                color,
                thickness,
            });
        }
    }

    pub(crate) fn push_overline(&mut self, bounds: LogicalRect, color: ColorU, thickness: f32) {
        if color.a > 0 && thickness > 0.0 {
            self.push_item(DisplayListItem::Overline {
                bounds: bounds.into(),
                color,
                thickness,
            });
        }
    }

    pub(crate) fn push_image(
        &mut self,
        bounds: LogicalRect,
        image: ImageRef,
        border_radius: BorderRadius,
    ) {
        self.push_item(DisplayListItem::Image {
            bounds: bounds.into(),
            image,
            border_radius,
        });
    }
}

/// Main entry point for generating the display list.
#[allow(clippy::implicit_hasher)] // internal helper; only ever called with the default-hasher HashMap/HashSet
/// # Errors
///
/// Returns a `LayoutError` if display-list generation fails.
pub fn generate_display_list<T: ParsedFontTrait + Sync + 'static>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &super::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    scroll_ids: &HashMap<LayoutNodeId, u64>,
    gpu_value_cache: Option<&GpuValueCache>,
    renderer_resources: &RendererResources,
    id_namespace: IdNamespace,
    dom_id: DomId,
) -> Result<DisplayList> {
    generate_display_list_impl(
        ctx,
        tree,
        calculated_positions,
        scroll_offsets,
        scroll_ids,
        gpu_value_cache,
        renderer_resources,
        id_namespace,
        dom_id,
        None,
    )
}

/// [`generate_display_list`] + the DL-PATCHING source. With `patch` armed
/// (resize-skip passes), unchanged nodes' paint calls are substituted by
/// their previous items translated by the node's position delta — only
/// re-flowed IFCs and size-changed nodes actually re-emit.
#[allow(clippy::too_many_arguments)]
pub fn generate_display_list_impl<T: ParsedFontTrait + Sync + 'static>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &super::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    scroll_ids: &HashMap<LayoutNodeId, u64>,
    gpu_value_cache: Option<&GpuValueCache>,
    renderer_resources: &RendererResources,
    id_namespace: IdNamespace,
    dom_id: DomId,
    patch: Option<PatchState<'_>>,
) -> Result<DisplayList> {
    debug_info!(
        ctx,
        "[DisplayList] generate_display_list: tree has {} nodes, {} positions calculated",
        tree.nodes.len(),
        calculated_positions.len()
    );
    // AZ_PROFILE=cpu breakdown of the DL build. Inert (one relaxed load)
    // unless recording is on — see probe::set_recording.
    let _dl_span = crate::probe::Probe::span("dl_generate");

    debug_info!(ctx, "Starting display list generation");
    debug_info!(
        ctx,
        "Collecting stacking contexts from root node {}",
        tree.root
    );

    let positioned_tree = PositionedTree {
        tree,
        calculated_positions,
    };
    let mut generator = DisplayListGenerator::new(
        ctx,
        scroll_offsets,
        &positioned_tree,
        scroll_ids,
        gpu_value_cache,
        renderer_resources,
        id_namespace,
        dom_id,
    );
    generator.patch = patch;

    // Create builder with debug enabled if ctx has debug messages
    let debug_enabled = generator.ctx.debug_messages.is_some();
    let mut builder = DisplayListBuilder::with_debug(debug_enabled);
    if let Some(cache) = gpu_value_cache {
        builder.bind_colors_of(cache);
    }

    // 0. Canvas background propagation (CSS 2.1 § 14.2): "The background of the root element
    //    becomes the background of the canvas." If the root (html) has a transparent background,
    //    propagate from <body> (`body_background_propagated_to`). The canvas background fills
    //    the WHOLE surface (`LayoutContext::canvas_rect`), not just the root's content box -
    //    critical when <html> doesn't have height:100%, and under a safe area: the insets move
    //    where the root is laid out, not what lies behind it. A gradient or an image keeps the
    //    root's box as its tile and repeats from there (CSS Backgrounds 3 s2.11.1: "anchored at
    //    the same point as it would be if it was painted for the root element"). It is painted
    //    ONCE, here: the root's box and a propagating body paint none of it again
    //    (`DisplayListGenerator::canvas_painted`).
    if let Some(root_dom_id) = tree
        .get(LayoutNodeId::new(tree.root))
        .and_then(|root| root.dom_node_id)
    {
        let root_state = generator.get_styled_node_state(root_dom_id);
        let body = crate::solver3::getters::body_background_propagated_to(
            generator.ctx.styled_dom,
            root_dom_id,
            &root_state,
        );
        generator.canvas_painted = [Some(root_dom_id), body];
        let layers = get_background_contents(generator.ctx.styled_dom, root_dom_id, &root_state);
        if !layers.is_empty() {
            // `background-repeat`, `-size` and `-position` belong to the
            // element the layers came from.
            let source = body.unwrap_or(root_dom_id);
            let source_state = generator.get_styled_node_state(source);
            let repeats = crate::solver3::getters::get_background_repeats(
                generator.ctx.styled_dom,
                source,
                &source_state,
            );
            let placement = BackgroundPlacement::of(
                generator.ctx.styled_dom,
                source,
                &source_state,
                &layers,
                generator.ctx.image_cache,
            );
            let canvas_rect = generator.ctx.canvas_rect;
            let root_box = generator.get_paint_rect(tree.root).unwrap_or(canvas_rect);
            for (i, layer) in layers.iter().enumerate() {
                let repeat = layer_value(&repeats, layers.len(), i)
                    .unwrap_or(azul_css::props::style::StyleBackgroundRepeat::PatternRepeat);
                // An image is sized and placed by the root's box as if it
                // were painted for the root alone (CSS Backgrounds 3
                // s2.11.1); a layer without a placement takes the whole box.
                let tile = placement
                    .as_ref()
                    .and_then(|p| p.tile(root_box, layer, i, layers.len()))
                    .map_or(root_box, |(tile, _)| tile);
                builder.push_background_layer_tiled(
                    canvas_rect,
                    tile,
                    repeat,
                    layer,
                    &generator.ctx.resolved_content(),
                );
                if let azul_css::props::style::StyleBackgroundContent::Color(c) = layer {
                    debug_info!(
                        generator.ctx,
                        "[DisplayList] Canvas background: color=({},{},{},{}), rect={:?}",
                        c.r,
                        c.g,
                        c.b,
                        c.a,
                        canvas_rect
                    );
                }
            }
        }
    }

    // +spec:stacking-contexts:33d435 - CSS 2.2 painting order: build stacking context tree then
    // traverse in z-order +spec:stacking-contexts:887766 - CSS2 §9.9 stacking contexts, z-index
    // layering, and painting order
    // 1. Build a tree of stacking contexts, which defines the global paint order.
    // +spec:display-property:9a419c - root element always forms a stacking context (it's the tree
    // root)
    let stacking_context_tree = {
        let _p = crate::probe::Probe::span("dl_collect_stacking");
        let mut root = generator.collect_stacking_contexts(tree.root)?;
        // The popups the page shows over itself are painted over everything it has, whatever the
        // stacking contexts they stand in (a rail with a `z-index`, a card with an `opacity`): the
        // OS window they stand in for was above its parent's whole window.
        root.child_contexts.append(&mut generator.top_layer);
        root
    };

    // 2. Traverse the stacking context tree to generate display items in the correct order.
    debug_info!(
        generator.ctx,
        "Generating display items from stacking context tree"
    );
    generator.generate_for_stacking_context(&mut builder, &stacking_context_tree)?;

    // Build display list and transfer debug messages to context
    let mut display_list = builder.build_with_debug(generator.ctx.debug_messages);
    // The boxes this build took from the list before although a paint would
    // not put their items there to the bit (a tween frame's translated runs,
    // and the ones it found translated and copied as they lay): the next
    // build that is no tween frame paints them anew.
    if let Some(patch) = generator.patch.take() {
        display_list.translated_since_painted = patch.translated;
    }
    debug_info!(
        generator.ctx,
        "[DisplayList] Generated {} display items",
        display_list.items.len()
    );
    Ok(display_list)
}

/// A helper struct that holds all necessary state and context for the generation process.
struct DisplayListGenerator<'a, 'b, T: ParsedFontTrait> {
    ctx: &'a mut LayoutContext<'b, T>,
    scroll_offsets: &'a BTreeMap<NodeId, ScrollPosition>,
    positioned_tree: &'a PositionedTree<'a>,
    scroll_ids: &'a HashMap<LayoutNodeId, u64>,
    gpu_value_cache: Option<&'a GpuValueCache>,
    renderer_resources: &'a RendererResources,
    id_namespace: IdNamespace,
    dom_id: DomId,
    /// DL-PATCHING source (resize-skip passes only): the previous pass's
    /// display list plus per-node deltas. `None` = full generation.
    patch: Option<PatchState<'a>>,
    /// What is open around the point the walk has reached, innermost last:
    /// the clip and scroll frames `push_node_clips` pushed per box, and the
    /// groups no box can be painted outside of. See
    /// [`DisplayListGenerator::enter_scroll_chain`].
    open_clips: Vec<OpenClip>,
    /// The DOM nodes whose background the canvas painted (CSS Backgrounds 3
    /// s2.11): the root, and the `<body>` it took its background from, if it
    /// did. Their boxes paint their borders and shadows but none of that
    /// background again.
    canvas_painted: [Option<NodeId>; 2],
    /// The region whose part of a named flow the walk is painting: the boxes
    /// of the flow are painted there with the parts of them that region
    /// holds ([`DisplayListGenerator::region_part`]). `None` outside regions.
    painting_region: Option<usize>,
    /// Every DOM node's hit-test tag by node index ([`tags_by_node`]), made
    /// at the first lookup ([`DisplayListGenerator::tag_id_of`]): every box
    /// asks for its tag, and each ask used to scan the DOM's whole tag list.
    tags_by_node: core::cell::OnceCell<Vec<Option<u64>>>,
    /// The ids the links of the document point at (`href="#id"`), collected
    /// at the first lookup of a paged list ([`Self::link_target_ids_of`]).
    link_targets: core::cell::OnceCell<std::collections::BTreeSet<String>>,
    /// The fonts the font manager has loaded, asked for once per list
    /// ([`DisplayListGenerator::loaded_fonts`]).
    loaded_fonts: core::cell::OnceCell<Arc<text3::cache::LoadedFonts<T>>>,
    /// The glyph boxes of the faces the list's runs are drawn in, asked for once per face
    /// and glyph per build ([`DisplayListGenerator::run_ink`]): by the face's hash, the face
    /// (`None`: not loaded) and, by glyph id, the box once it was asked for.
    // a record's own types, documented where it is declared
    #[allow(clippy::type_complexity)]
    glyph_boxes: core::cell::RefCell<HashMap<u64, (Option<T>, Vec<Option<Option<[i16; 4]>>>)>>,
    /// The links of a box's [`ScrollChain`](crate::solver3::scroll_chain::ScrollChain)
    /// (their layout indices, outermost first) by the box's parent and how
    /// the box is positioned - all a box's chain depends on
    /// ([`DisplayListGenerator::box_chain_key`]). Every positioned box asks
    /// for its chain; the labels of a map layer share a handful.
    box_chains: BTreeMap<(usize, u8), Vec<usize>>,
    /// The popups the page shows over itself (a `<transient-window>` of a window with one
    /// surface), collected out of the stacking contexts they were found in, in tree order -
    /// what an overlay holds follows the overlay. The root context paints them after everything
    /// else of the window.
    top_layer: Vec<StackingContext>,
    /// The place in [`Self::open_clips`] of the barrier of the stacking context being painted:
    /// a box is painted in a context's own frames when no barrier is open after it.
    context_barrier: Option<usize>,
    /// Whether the document declares an outline that can paint. A list that holds outlines is
    /// built whole: the runs of the list before and the patch of one box carry no outline.
    document_has_outline: bool,
}

/// What the region being painted holds of a box (see
/// [`DisplayListGenerator::region_part`]).
#[derive(Debug, Clone, Copy)]
enum RegionPart<'t> {
    /// Nothing: the box is painted in other regions, or in none (past the
    /// end of a last region of `region-fragment: break`).
    Absent,
    /// The whole box, its subtree with it, placed where it stands: it is
    /// painted as any box is.
    Whole,
    /// The box is no box of a flow, or one inside the part of a broken box
    /// that paints it (the text of a paragraph).
    Inside,
    /// This part of a box broken across regions: it is painted in the
    /// part's rectangle, a paragraph with the part's lines.
    Part(&'t crate::solver3::regions::BoxFragment),
}

/// One entry of [`DisplayListGenerator::open_clips`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenClip {
    /// Something the walk cannot close and reopen around a box painted
    /// inside it: a stacking context with its reference frame, opacity,
    /// filters and image mask; an in-flow child's reference frame or image
    /// mask; a box's clip-path when its overflow clips nothing.
    Barrier,
    /// The clip and scroll frames `push_node_clips` pushed around the
    /// content of the box at this layout index - a
    /// [`ScrollChainLink`](crate::solver3::scroll_chain::ScrollChainLink).
    Owner(usize),
}

/// The frames [`DisplayListGenerator::enter_scroll_chain`] closed and opened
/// around one box, for [`DisplayListGenerator::leave_scroll_chain`] to undo.
#[derive(Debug, Default)]
struct ChainDetour {
    /// Owners closed, outermost first.
    closed: Vec<usize>,
    /// Owners opened, outermost first.
    opened: Vec<usize>,
}

/// State for patched display-list generation. Built by `layout_document`
/// on a resize-skip pass — the tree object and its indices are unchanged,
/// so per-(layout node, phase) item runs from the PREVIOUS list can replace
/// the paint calls of every node that neither re-flowed its inline content
/// nor changed size nor MOVED (`try_copy_cached_run`: a moved node is
/// painted anew, but for the frames of a layout tween; `deltas` says which
/// did).
pub(crate) struct PatchState<'a> {
    prev: &'a DisplayList,
    /// Per (layout idx, phase): queue of item ranges in `prev`, walk order.
    runs: HashMap<(usize, u8), std::collections::VecDeque<(usize, usize)>>,
    /// Per layout idx: (`new_pos` - `old_pos`).
    deltas: Vec<LogicalPosition>,
    /// Nodes that MUST re-emit (re-flowed IFC, size changed).
    reemit: std::collections::BTreeSet<usize>,
    /// Whether this build is a frame of a layout tween that another frame
    /// follows: the one kind of pass that copies the run of a box that MOVED,
    /// shifted by the move (`try_copy_cached_run`).
    translate_moved: bool,
    /// What this build does with the run of a box that moved
    /// ([`crate::settings::SolverSettings::moved_runs`] of the document's cache).
    moved_runs: MovedRunPolicy,
    /// The boxes whose runs this build copied although a paint would not put
    /// them there to the bit: translated now, or found translated in `prev`
    /// and copied as they lay. The built list's
    /// [`DisplayList::translated_since_painted`].
    translated: std::collections::BTreeSet<usize>,
    /// Only when `prev` is the list of ANOTHER tree ([`Self::build_across_trees`]): where
    /// the reconcile carried each box of that tree, by its layout index there
    /// (`usize::MAX`: the box went). The one thing an item of a copied run holds that is an
    /// index of the tree it was built for is a text's `source_node_index`: the copy carries
    /// it here (`try_copy_cached_run`). `None`: `prev` is this tree's own list.
    carried: Option<Vec<usize>>,
}

/// Presentation summary of a patched pass: which single translation moved
/// most of the frame, and which rects must be repainted anyway. Feeds the
/// CPU compositor's translate-aware presentation (blit the retained pixmap
/// by `dominant_delta`, repaint `exceptions` + exposed strips) — the round-3
/// path that makes a drag frame memory-bandwidth instead of rendering.
#[derive(Debug, Clone)]
pub struct PatchMoveSummary {
    /// The translation shared by the largest moved item AREA (logical px).
    pub dominant_delta: LogicalPosition,
    /// OLD rects of the dominant movers, one blit each. Per-rect (not a
    /// union): the union would include the gaps BETWEEN movers — static
    /// backdrop that must not be dragged. A mover qualifies when what its
    /// pixels are blended with moves with it or is one flat colour where it
    /// was and where it is: its own opaque background, or the opaque fill of
    /// the nearest ancestor painting one, if that ancestor stays put (or only
    /// changes size) and holds the mover's old and new rect.
    pub mover_rects_old: Vec<LogicalRect>,
    /// Union of `mover_rects_old` — the region the translated DIFF may
    /// classify as moves.
    pub moved_region_old: LogicalRect,
    /// Rects that must repaint regardless: re-emitted nodes, off-delta
    /// movers, non-opaque movers, and NON-ANCESTOR static nodes overlapping
    /// a mover (ancestors paint BELOW their descendants — the root
    /// background under a page is covered by the opaque page and never
    /// dragged visibly; a static sibling painted ABOVE would be) — each as
    /// old∪new bounds.
    pub exceptions: Vec<LogicalRect>,
    /// NEW rects of the movers that changed height but whose content rides
    /// their top left (a list view growing into the room a closing bar gave
    /// up): what is painted inside them moved with the blit, and the band
    /// they gained or lost the diff repaints.
    pub rider_rects_new: Vec<LogicalRect>,
}

/// Compute a [`PatchMoveSummary`] from the same inputs `PatchState::build`
/// consumes. Returns `None` when the frame has no dominant translation
/// (nothing moved, or the exception list would exceed its cap — at which
/// point a plain full repaint is the better deal).
#[allow(clippy::too_many_lines)]
#[must_use]
pub fn compute_patch_move_summary(
    prev_positions: &[LogicalPosition],
    new_positions: &[LogicalPosition],
    prev_sizes: &[Option<LogicalSize>],
    new_sizes: &[Option<LogicalSize>],
    reemit: &std::collections::BTreeSet<usize>,
    // parents[i] = layout parent of node i (ancestor exclusion);
    // opaque_bg[i] = node i paints a fully opaque background over its own
    // rect (blit eligibility for movers).
    parents: &[Option<usize>],
    opaque_bg: &[bool],
    // riders[i] = node i paints content that rides its box's top left and is
    // clipped by it, and that content did not change (a `VirtualView` whose
    // document stayed): in `reemit` for a new size only.
    riders: &[bool],
    // framed[i] = node i is painted in a reference frame: it has a transform channel of its own
    // (CSS, animated, sticky) or sits inside a node that has. The matrix of the frame places
    // what it paints, so its laid-out delta is no move of pixels by that delta: it is no mover
    // (it does not count for the dominant delta either) and no exception (the display-list diff
    // damages what it changed where the frame paints it).
    framed: &[bool],
    // Print why no summary is made to stderr (`SolverSettings::trace_patch`).
    trace: bool,
) -> Option<PatchMoveSummary> {
    const EPS: f32 = 0.01;
    const MAX_EXCEPTIONS: usize = 64;
    let n = prev_positions
        .len()
        .min(new_positions.len())
        .min(prev_sizes.len())
        .min(new_sizes.len());
    // A rider whose box only changed height (a list under a ribbon that
    // opens) moves the content both boxes show: what its old box showed down
    // to the shorter of the two heights is a mover of its own. Its new band
    // (or the band it gave up) the diff repaints.
    let resized_rider = |i: usize| -> bool {
        riders.get(i).copied().unwrap_or(false)
            && match (prev_sizes[i], new_sizes[i]) {
                (Some(a), Some(b)) => {
                    (a.width - b.width).abs() < EPS && (a.height - b.height).abs() >= EPS
                }
                _ => false,
            }
    };
    let is_framed = |i: usize| -> bool { framed.get(i).copied().unwrap_or(false) };
    let moves_as_is =
        |i: usize| -> bool { (!reemit.contains(&i) || resized_rider(i)) && !is_framed(i) };
    // The size a mover is blitted at: its own, or a resized rider's shared part.
    let mover_size = |i: usize| -> Option<LogicalSize> {
        if resized_rider(i) {
            match (prev_sizes[i], new_sizes[i]) {
                (Some(a), Some(b)) => Some(LogicalSize::new(a.width, a.height.min(b.height))),
                _ => None,
            }
        } else {
            prev_sizes[i]
        }
    };

    // Group movers by exact delta bits, weighted by new area.
    let mut groups: HashMap<(u32, u32), f32> = HashMap::new();
    for i in 0..n {
        if !moves_as_is(i) {
            continue;
        }
        let dx = new_positions[i].x - prev_positions[i].x;
        let dy = new_positions[i].y - prev_positions[i].y;
        if dx.abs() < EPS && dy.abs() < EPS {
            continue;
        }
        let area = new_sizes[i].map_or(1.0, |s| (s.width * s.height).max(1.0));
        *groups.entry((dx.to_bits(), dy.to_bits())).or_insert(0.0) += area;
    }
    let ((dxb, dyb), _) = groups
        .into_iter()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(core::cmp::Ordering::Equal))?;
    let dominant = LogicalPosition {
        x: f32::from_bits(dxb),
        y: f32::from_bits(dyb),
    };

    let rect_of = |pos: LogicalPosition, size: Option<LogicalSize>| -> Option<LogicalRect> {
        let s = size?;
        if s.width <= 0.0 || s.height <= 0.0 || !pos.x.is_finite() || !pos.y.is_finite() {
            return None;
        }
        Some(LogicalRect {
            origin: pos,
            size: s,
        })
    };
    let union = |a: Option<LogicalRect>, b: LogicalRect| -> LogicalRect {
        match a {
            None => b,
            Some(a) => {
                let x0 = a.origin.x.min(b.origin.x);
                let y0 = a.origin.y.min(b.origin.y);
                let x1 = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
                let y1 = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
                LogicalRect {
                    origin: LogicalPosition { x: x0, y: y0 },
                    size: LogicalSize {
                        width: x1 - x0,
                        height: y1 - y0,
                    },
                }
            }
        }
    };
    let intersects = |a: &LogicalRect, b: &LogicalRect| -> bool {
        a.origin.x < b.origin.x + b.size.width
            && b.origin.x < a.origin.x + a.size.width
            && a.origin.y < b.origin.y + b.size.height
            && b.origin.y < a.origin.y + a.size.height
    };

    // Pass 1: dominant movers. Only OPAQUE-background movers may blit;
    // the rest become exceptions in pass 2. Keep only TOP-LEVEL mover
    // rects (drop movers whose ancestor is already a collected mover —
    // the ancestor's blit carries them).
    const MAX_MOVERS: usize = 32;
    let mut is_dominant_mover = vec![false; n];
    for i in 0..n {
        if !moves_as_is(i) {
            continue;
        }
        let dx = new_positions[i].x - prev_positions[i].x;
        let dy = new_positions[i].y - prev_positions[i].y;
        if (dx - dominant.x).abs() < EPS
            && (dy - dominant.y).abs() < EPS
            && (dx.abs() >= EPS || dy.abs() >= EPS)
        {
            is_dominant_mover[i] = true;
        }
    }
    // A mover may blit when what its pixels are blended with moves with it:
    // its own opaque background, or - for a mover without one (a list's rows,
    // a pane's text) - the flat opaque fill of the nearest ancestor that
    // paints one, when that ancestor stays put or only changes size and its
    // box holds the mover where it was and where it is: the drag then moves
    // the mover over the same colour. Requiring the mover's own background
    // let no frame of a pane pushed down by a growing ribbon blit.
    let contains = |outer: &LogicalRect, r: &LogicalRect| {
        r.origin.x >= outer.origin.x - EPS
            && r.origin.y >= outer.origin.y - EPS
            && r.origin.x + r.size.width <= outer.origin.x + outer.size.width + EPS
            && r.origin.y + r.size.height <= outer.origin.y + outer.size.height + EPS
    };
    // The ancestor whose fill backs mover `i`, if one does.
    let backing_fill = |i: usize| -> Option<usize> {
        let (Some(old), Some(new)) = (
            rect_of(prev_positions[i], mover_size(i)),
            rect_of(new_positions[i], mover_size(i)),
        ) else {
            return None;
        };
        let mut cur = parents.get(i).copied().flatten();
        while let Some(p) = cur {
            if p >= n {
                return None;
            }
            if opaque_bg.get(p).copied().unwrap_or(false) {
                let holds = !is_dominant_mover[p]
                    && rect_of(prev_positions[p], prev_sizes[p]).is_some_and(|a| contains(&a, &old))
                    && rect_of(new_positions[p], new_sizes[p]).is_some_and(|a| contains(&a, &new));
                return holds.then_some(p);
            }
            cur = parents.get(p).copied().flatten();
        }
        None
    };
    // Per mover: blitted on its own (`Some(None)`, its own opaque
    // background), as part of its backing fill's region (`Some(Some(a))`),
    // or not at all.
    let blit_as: Vec<Option<Option<usize>>> = (0..n)
        .map(|i| {
            if !is_dominant_mover[i] {
                None
            } else if opaque_bg.get(i).copied().unwrap_or(false) {
                Some(None)
            } else {
                backing_fill(i).map(Some)
            }
        })
        .collect();
    let blittable: Vec<bool> = blit_as.iter().map(Option::is_some).collect();
    let covered_by_mover_ancestor = |i: usize| -> bool {
        let mut cur = parents.get(i).copied().flatten();
        while let Some(p) = cur {
            if blittable.get(p).copied().unwrap_or(false) {
                return true;
            }
            cur = parents.get(p).copied().flatten();
        }
        false
    };
    let mut mover_rects_old: Vec<LogicalRect> = Vec::new();
    let mut moved_region: Option<LogicalRect> = None;
    // Movers over one backing fill move as one region: what lies between
    // them is that fill (and any static box there is an exception below),
    // so a list's rows are one blit, not one per row.
    let mut backed_regions: BTreeMap<usize, LogicalRect> = BTreeMap::new();
    for i in 0..n {
        if !blittable[i] || covered_by_mover_ancestor(i) {
            continue;
        }
        let Some(r) = rect_of(prev_positions[i], mover_size(i)) else {
            continue;
        };
        moved_region = Some(union(moved_region, r));
        match blit_as[i] {
            Some(Some(fill)) => {
                let region = backed_regions.get(&fill).copied();
                backed_regions.insert(fill, union(region, r));
            }
            _ => mover_rects_old.push(r),
        }
    }
    mover_rects_old.extend(backed_regions.into_values());
    if mover_rects_old.len() > MAX_MOVERS {
        #[cfg(feature = "std")]
        if trace {
            eprintln!("[MOVESUMMARY] {} blits, over {MAX_MOVERS}", mover_rects_old.len());
        }
        return None; // too many independent blits — full repaint
    }
    let Some(moved_region_old) = moved_region else {
        #[cfg(feature = "std")]
        if trace {
            let movers = is_dominant_mover.iter().filter(|m| **m).count();
            eprintln!("[MOVESUMMARY] {movers} movers by {dominant:?}, none can blit");
        }
        return None;
    };
    // Descendant-of-blitted-mover test for pass 2: a static (or any) node
    // whose OPAQUE mover ancestor blits is carried by that blit and needs
    // no exception; equally, dominant movers inside a blitted ancestor are
    // fine. Everything else that touches a mover rect must repaint.
    let inside_blit = |i: usize| -> bool { blittable[i] || covered_by_mover_ancestor(i) };
    let rider_rects_new: Vec<LogicalRect> = (0..n)
        .filter(|&i| is_dominant_mover[i] && resized_rider(i) && inside_blit(i))
        .filter_map(|i| rect_of(new_positions[i], new_sizes[i]))
        .collect();

    // Pass 2: exceptions — re-emitted nodes, off-delta movers, non-opaque
    // dominant movers outside any blitted ancestor, and NON-ANCESTOR
    // static nodes overlapping a blitted mover. Ancestors of a mover paint
    // BELOW it (covered by the mover's opaque background) — no exception.
    let is_ancestor_of_any_mover = |i: usize| -> bool {
        // ancestor test via the parent chains of the collected movers is
        // O(movers × depth); movers are ≤32 and depth is small.
        for (j, can) in blittable.iter().enumerate() {
            if !can {
                continue;
            }
            let mut cur = parents.get(j).copied().flatten();
            while let Some(p) = cur {
                if p == i {
                    return true;
                }
                cur = parents.get(p).copied().flatten();
            }
        }
        false
    };
    let mut exceptions: Vec<LogicalRect> = Vec::new();
    for i in 0..n {
        let dx = new_positions[i].x - prev_positions[i].x;
        let dy = new_positions[i].y - prev_positions[i].y;
        let is_static = dx.abs() < EPS && dy.abs() < EPS;
        let old_r = rect_of(prev_positions[i], prev_sizes[i]);
        let new_r = rect_of(new_positions[i], new_sizes[i]);
        let needs_exception = if is_framed(i) {
            // Painted where its frame's matrix puts it, which the laid-out rects do not say:
            // an exception here would repaint a place that is not where it paints. The diff
            // damages what changed (`compute_display_list_damage_impl`), and a frame whose
            // paint reaches the blit refuses the blit there.
            false
        } else if reemit.contains(&i) && !resized_rider(i) {
            // NOT an exception: a re-emitted node's items genuinely differ
            // (fresh content / new size), so the translated DIFF damages
            // them itself — old∪new bounds — which also repaints over any
            // pixels a blit dragged through them. Listing them here
            // double-covered the damage and, for the size-changed ROOT
            // (width:100% on every resize), turned the whole viewport into
            // an exception — the blit was decorative and the NC could not
            // go red.
            false
        } else if inside_blit(i) {
            false
        } else if is_static {
            // Static content BELOW the movers (their ancestors) is covered
            // by the opaque blits; anything else touching a mover rect
            // would be visibly dragged or stamped over — repaint it.
            !is_ancestor_of_any_mover(i)
                && old_r.is_some_and(|r| mover_rects_old.iter().any(|m| intersects(&r, m)))
        } else {
            true // off-delta mover (or non-opaque dominant outside a blit)
        };
        if needs_exception {
            let mut acc: Option<LogicalRect> = None;
            if let Some(r) = old_r {
                acc = Some(union(acc, r));
            }
            if let Some(r) = new_r {
                acc = Some(union(acc, r));
            }
            if let Some(r) = acc {
                if is_static {
                    // A box that stays where it is changes where a blit drags its pixels
                    // only: a page-wide background under a box that slid was repainted whole.
                    // Each mover blits inside the box that holds it where it was and where it
                    // is; nothing of the static box outside those is touched.
                    for m in &mover_rects_old {
                        let blit = union(
                            Some(*m),
                            LogicalRect {
                                origin: LogicalPosition {
                                    x: m.origin.x + dominant.x,
                                    y: m.origin.y + dominant.y,
                                },
                                size: m.size,
                            },
                        );
                        let (x0, y0) = (r.origin.x.max(blit.origin.x), r.origin.y.max(blit.origin.y));
                        let x1 = (r.origin.x + r.size.width).min(blit.origin.x + blit.size.width);
                        let y1 = (r.origin.y + r.size.height).min(blit.origin.y + blit.size.height);
                        if x1 > x0 && y1 > y0 {
                            exceptions.push(LogicalRect {
                                origin: LogicalPosition { x: x0, y: y0 },
                                size: LogicalSize { width: x1 - x0, height: y1 - y0 },
                            });
                        }
                    }
                } else {
                    exceptions.push(r);
                }
                // What of the node's old pixels lies in a mover's old rect is dragged by the
                // blit, to that overlap moved by the delta: a translucent mover shows what is
                // painted under it, a static box beside it (z-index 1 under a box of z-index 2
                // that slides away) had its overlap carried to the mover's new place. The
                // node's own repaint is at its old and new rect; the copy lies elsewhere.
                if let Some(old) = old_r {
                    for m in &mover_rects_old {
                        let (x0, y0) = (old.origin.x.max(m.origin.x), old.origin.y.max(m.origin.y));
                        let x1 = (old.origin.x + old.size.width).min(m.origin.x + m.size.width);
                        let y1 = (old.origin.y + old.size.height).min(m.origin.y + m.size.height);
                        if x1 > x0 && y1 > y0 {
                            exceptions.push(LogicalRect {
                                origin: LogicalPosition { x: x0 + dominant.x, y: y0 + dominant.y },
                                size: LogicalSize { width: x1 - x0, height: y1 - y0 },
                            });
                        }
                    }
                }
                if exceptions.len() > MAX_EXCEPTIONS {
                    #[cfg(feature = "std")]
                    if trace {
                        eprintln!("[MOVESUMMARY] over {MAX_EXCEPTIONS} exceptions");
                    }
                    return None; // too fragmented — full repaint is cheaper
                }
            }
        }
    }

    Some(PatchMoveSummary {
        dominant_delta: dominant,
        mover_rects_old,
        moved_region_old,
        exceptions,
        rider_rects_new,
    })
}

/// Whether two items are of one kind - the same variant, a view's placeholder
/// counting as the view it becomes once its document is laid out (a list keeps
/// the swapped item, the next build emits the placeholder again).
#[must_use]
pub fn same_item_kind(a: &DisplayListItem, b: &DisplayListItem) -> bool {
    use DisplayListItem as I;
    core::mem::discriminant(a) == core::mem::discriminant(b)
        || matches!(
            (a, b),
            (I::VirtualView { .. }, I::VirtualViewPlaceholder { .. })
                | (I::VirtualViewPlaceholder { .. }, I::VirtualView { .. })
        )
}

/// Damage for every scrollbar whose drawing differs between two builds of one
/// DOM: the old AND the new bounds of each such bar.
///
/// A patched build's changed-node damage cannot see a bar. Bars are pushed by
/// the stacking-context walk (`EmitPhase::ScWalk`: re-built on every pass,
/// never spliced), so they carry no layout tag - and they change without
/// their node changing: the VIEWPORT's bar runs along the window, so a taller
/// window lengthens it under a root that did not move, and any thumb follows
/// the content extent under it. A bar outside its node's box (the viewport's
/// is outside the root's whenever the page has margins) then had no rect at
/// all in the damage a frame paints with when the item diff bails. So bars
/// are compared directly, paired by their hit id; one that appeared,
/// vanished or carries no id counts as changed.
#[must_use]
pub fn changed_scrollbar_damage(old: &DisplayList, new: &DisplayList) -> Vec<LogicalRect> {
    fn bars(dl: &DisplayList) -> impl Iterator<Item = &ScrollbarDrawInfo> + '_ {
        dl.items.iter().filter_map(|item| match item {
            DisplayListItem::ScrollBarStyled { info } => Some(&**info),
            _ => None,
        })
    }
    let mut damage = Vec::new();
    for (from, to) in [(old, new), (new, old)] {
        for bar in bars(from) {
            let unchanged = bar.hit_id.is_some()
                && bars(to).any(|other| other.hit_id == bar.hit_id && other == bar);
            if !unchanged {
                damage.push(*bar.bounds.inner());
            }
        }
    }
    damage
}

impl<'a> PatchState<'a> {
    pub(crate) fn build(
        prev: &'a DisplayList,
        prev_positions: &[LogicalPosition],
        new_positions: &[LogicalPosition],
        prev_sizes: &[Option<LogicalSize>],
        new_sizes: &[Option<LogicalSize>],
        reflowed_ifcs: &std::collections::BTreeSet<usize>,
        // Whether the pass is a frame of a layout tween that another frame
        // follows (`Self::translate_moved`).
        translate_moved: bool,
        // What the pass does with the run of a box that moved (`Self::moved_runs`).
        moved_runs: MovedRunPolicy,
    ) -> Option<Self> {
        // The tagging is as old as the patcher — a cached list from before
        // the tagging (or a page slice) cannot be patched.
        if prev.layout_node_mapping.len() != prev.items.len() {
            return None;
        }
        let n = new_positions.len().min(prev_positions.len());

        let mut reemit: std::collections::BTreeSet<usize> = reflowed_ifcs.clone();
        for i in 0..n.min(prev_sizes.len()).min(new_sizes.len()) {
            if prev_sizes[i] != new_sizes[i] {
                reemit.insert(i);
            }
        }

        let mut deltas = vec![LogicalPosition::zero(); new_positions.len()];
        for i in 0..n {
            deltas[i] = LogicalPosition {
                x: new_positions[i].x - prev_positions[i].x,
                y: new_positions[i].y - prev_positions[i].y,
            };
        }

        // Contiguous same-(node,phase) runs, in list order.
        let mut runs: HashMap<(usize, u8), std::collections::VecDeque<(usize, usize)>> =
            HashMap::new();
        let mut i = 0usize;
        while i < prev.items.len() {
            let tag = prev.layout_node_mapping[i];
            let start = i;
            while i < prev.items.len() && prev.layout_node_mapping[i] == tag {
                i += 1;
            }
            if let Some((node, phase)) = tag {
                // A selection run is built from the selection on every pass
                // and is no paint call a cached run could stand in for.
                if !matches!(phase, EmitPhase::ScWalk | EmitPhase::Selection) {
                    if prev.items[start..i].iter().all(patchable_item) {
                        runs.entry((node, phase as u8))
                            .or_default()
                            .push_back((start, i));
                    } else {
                        // The run carries state beyond translatable geometry
                        // (virtual view, filter, …) — this node re-emits.
                        reemit.insert(node);
                    }
                }
            }
        }

        Some(Self {
            prev,
            runs,
            deltas,
            reemit,
            translate_moved,
            moved_runs,
            translated: std::collections::BTreeSet::new(),
            carried: None,
        })
    }

    /// [`Self::build`] for a list whose layout tree is ANOTHER tree than the one `prev`
    /// was built from (a node came or went: the step `tlist` of the diff-first
    /// pipeline). `new_of_old` is where the reconcile carried each box of the old tree
    /// (`ReconciliationResult::carried_indices`: old layout index -> new layout index).
    /// `prev_positions` and `prev_sizes` are indexed as the OLD tree, `new_positions`,
    /// `new_sizes` and `reemit` as the new one, and so is everything the state holds:
    /// the runs of `prev` are re-keyed to the box each was carried to (the run of a box
    /// that went is dropped), a box's move is its place now less the place of the box
    /// it was carried from. A box that came, one whose size is not its old box's, and
    /// one a tween frame had translated in `prev` re-emit. Never a tween frame: a tree
    /// that changed is no frame of a tween.
    pub(crate) fn build_across_trees(
        prev: &'a DisplayList,
        prev_positions: &[LogicalPosition],
        new_positions: &[LogicalPosition],
        prev_sizes: &[Option<LogicalSize>],
        new_sizes: &[Option<LogicalSize>],
        reemit: &std::collections::BTreeSet<usize>,
        new_of_old: &HashMap<usize, usize>,
        moved_runs: MovedRunPolicy,
    ) -> Option<Self> {
        if prev.layout_node_mapping.len() != prev.items.len() {
            return None;
        }
        let new_len = new_positions.len().max(new_sizes.len());
        let mut old_of_new: Vec<Option<usize>> = vec![None; new_len];
        // The same map by OLD index, for what an item of `prev` names by one (a text's
        // `source_node_index`).
        let mut carried = vec![usize::MAX; prev_positions.len().max(prev_sizes.len())];
        for (old, new) in new_of_old {
            if let Some(slot) = old_of_new.get_mut(*new) {
                *slot = Some(*old);
            }
            if let Some(slot) = carried.get_mut(*old) {
                *slot = *new;
            }
        }

        let mut reemit: std::collections::BTreeSet<usize> = reemit.clone();
        let mut deltas = vec![LogicalPosition::zero(); new_positions.len()];
        for (new, old) in old_of_new.iter().enumerate() {
            let Some(old) = *old else {
                // It came with this tree: the list before holds nothing of it.
                reemit.insert(new);
                continue;
            };
            match (prev_sizes.get(old), new_sizes.get(new)) {
                (Some(before), Some(now)) if before == now => {}
                _ => {
                    reemit.insert(new);
                }
            }
            match (prev_positions.get(old), new_positions.get(new), deltas.get_mut(new)) {
                (Some(before), Some(now), Some(delta)) => {
                    *delta = LogicalPosition {
                        x: now.x - before.x,
                        y: now.y - before.y,
                    };
                }
                _ => {
                    reemit.insert(new);
                }
            }
            if prev.translated_since_painted.contains(&old) {
                reemit.insert(new);
            }
        }

        // Contiguous same-(node, phase) runs of the list before, under the index each
        // box has now.
        let mut runs: HashMap<(usize, u8), std::collections::VecDeque<(usize, usize)>> =
            HashMap::new();
        let mut i = 0usize;
        while i < prev.items.len() {
            let tag = prev.layout_node_mapping[i];
            let start = i;
            while i < prev.items.len() && prev.layout_node_mapping[i] == tag {
                i += 1;
            }
            let Some((old_node, phase)) = tag else {
                continue;
            };
            // The box went with the old tree: its run goes with it.
            let Some(node) = new_of_old.get(&old_node).copied() else {
                continue;
            };
            if !matches!(phase, EmitPhase::ScWalk | EmitPhase::Selection) {
                if prev.items[start..i].iter().all(patchable_item) {
                    runs.entry((node, phase as u8))
                        .or_default()
                        .push_back((start, i));
                } else {
                    reemit.insert(node);
                }
            }
        }

        Some(Self {
            prev,
            runs,
            deltas,
            reemit,
            translate_moved: false,
            moved_runs,
            translated: std::collections::BTreeSet::new(),
            carried: Some(carried),
        })
    }
}

// +spec:stacking-contexts:9e85a3 - Stacking context tree: hierarchical, nested, atomic painting
// order
/// Represents a node in the CSS stacking context tree, not the DOM tree.
#[derive(Debug)]
struct StackingContext {
    node_index: usize,
    z_index: i32,
    child_contexts: Vec<Self>,
    /// Children that do not create their own stacking contexts and are painted in DOM order.
    in_flow_children: Vec<usize>,
    /// A positioned box with `z-index: auto` (`node_paints_as_positioned_box`),
    /// not a stacking context: CSS 2.2 Appendix E paints it at step 8 of the
    /// stacking context it is in, in tree order with the stacking contexts of
    /// level 0, "as if it created a new stacking context, but any positioned
    /// descendants and descendants which actually create a new stacking
    /// context [are] part of the parent stacking context". So it has no
    /// `child_contexts` of its own (they follow it in its parent's list) and
    /// pushes no stacking context.
    positioned_box: bool,
    /// The region whose part of a named flow this context's box belongs to
    /// ([`DisplayListGenerator::painting_region`]), `None` outside regions.
    /// A region paints its flow's content in a region of its own.
    region: Option<usize>,
}

impl<'a, 'b, T> DisplayListGenerator<'a, 'b, T>
where
    T: ParsedFontTrait + Sync + 'static,
{
    pub(crate) fn new(
        ctx: &'a mut LayoutContext<'b, T>,
        scroll_offsets: &'a BTreeMap<NodeId, ScrollPosition>,
        positioned_tree: &'a PositionedTree<'a>,
        scroll_ids: &'a HashMap<LayoutNodeId, u64>,
        gpu_value_cache: Option<&'a GpuValueCache>,
        renderer_resources: &'a RendererResources,
        id_namespace: IdNamespace,
        dom_id: DomId,
    ) -> Self {
        let document_has_outline = ctx
            .styled_dom
            .css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .is_none_or(|cc| cc.dom_declared(azul_css::compact_cache::DOM_HAS_OUTLINE));
        Self {
            ctx,
            scroll_offsets,
            positioned_tree,
            scroll_ids,
            gpu_value_cache,
            renderer_resources,
            id_namespace,
            dom_id,
            patch: None,
            open_clips: Vec::new(),
            canvas_painted: [None, None],
            painting_region: None,
            tags_by_node: core::cell::OnceCell::new(),
            link_targets: core::cell::OnceCell::new(),
            loaded_fonts: core::cell::OnceCell::new(),
            glyph_boxes: core::cell::RefCell::new(HashMap::new()),
            box_chains: BTreeMap::new(),
            top_layer: Vec::new(),
            context_barrier: None,
            document_has_outline,
        }
    }

    /// The fonts the font manager has loaded, as of the first ask of this
    /// list build. `FontManager::get_loaded_fonts` takes two locks and folds
    /// a fingerprint over every loaded face per call; an ellipsis and a
    /// placeholder prompt each asked for it again (per clipped line, per
    /// empty field). No font is loaded while a list is built: one answer
    /// serves the build - the one the context's pass holds already, when the
    /// list is built by the pass that laid the page out
    /// ([`LayoutContext::loaded_fonts`], A3-solver-42).
    fn loaded_fonts(&self) -> Arc<text3::cache::LoadedFonts<T>> {
        Arc::clone(self.loaded_fonts.get_or_init(|| self.ctx.loaded_fonts()))
    }

    /// What the scroll chain of the box at `node_index` depends on: its
    /// parent and whether it is `absolute`, `fixed` or neither
    /// (`scroll_chain::box_anchor` reads nothing else of the box itself;
    /// every later step of the chain walk reads its ancestors). `None` for
    /// a box without a parent, whose chain is empty.
    fn box_chain_key(&self, node_index: usize) -> Option<(usize, u8)> {
        let node = self.positioned_tree.tree.get(LayoutNodeId::new(node_index))?;
        let parent = node.parent?;
        let kind = match get_position_type(self.ctx.styled_dom, node.dom_node_id) {
            LayoutPosition::Absolute => 1,
            LayoutPosition::Fixed => 2,
            _ => 0,
        };
        Some((parent, kind))
    }

    /// The layout indices of the links of the box chain of `node_index`
    /// (`ScrollChain::of` with `AncestorsOnly`), outermost first: walked
    /// once per parent and kind of positioning, read from
    /// [`Self::box_chains`] after that.
    ///
    /// Returns the key the links are filed under in [`Self::box_chains`]
    /// (`None`: no parent, no links), so that the caller can read them next
    /// to another field of the generator.
    fn box_chain_links(&mut self, node_index: usize) -> Option<(usize, u8)> {
        let key = self.box_chain_key(node_index)?;
        if !self.box_chains.contains_key(&key) {
            #[cfg(test)]
            SCROLL_CHAIN_WALKS.with(|n| n.set(n.get() + 1));
            let chain = crate::solver3::scroll_chain::ScrollChain::of(
                self.positioned_tree.tree,
                self.ctx.styled_dom,
                self.scroll_ids,
                LayoutNodeId::new(node_index),
                azul_core::spaces::Inclusivity::AncestorsOnly,
            );
            let links = chain
                .links
                .iter()
                .map(|link| link.layout_index.index())
                .collect();
            self.box_chains.insert(key, links);
        }
        Some(key)
    }

    /// The hit-test tag of DOM node `id`, the answer of [`get_tag_id`]: the
    /// node's FIRST entry in the DOM's tag list, read from a table of the
    /// whole list by node index that the first ask makes. A node past the
    /// table (no node of this DOM) is still looked for in the list itself.
    fn tag_id_of(&self, id: Option<NodeId>) -> Option<DisplayListTagId> {
        let node_id = id?;
        let tags = self
            .tags_by_node
            .get_or_init(|| tags_by_node(self.ctx.styled_dom));
        match tags.get(node_id.index()) {
            Some(tag) => tag.map(|tag| (tag, TAG_TYPE_DOM_NODE)),
            None => get_tag_id(self.ctx.styled_dom, id),
        }
    }

    /// What the region being painted holds of the box `index`: every box is
    /// whole outside a region. A box of a named flow carries its parts, or
    /// is hidden; a box without parts of its own (the text of a paragraph,
    /// the boxes inside a box placed whole) goes with the nearest box above
    /// it that has some.
    fn region_part(&self, index: usize) -> RegionPart<'a> {
        let Some(region) = self.painting_region else {
            return RegionPart::Whole;
        };
        let tree = self.positioned_tree.tree;
        let mut at = index;
        loop {
            if let Some(flow) = tree.warm(LayoutNodeId::new(at)).and_then(|w| w.flow.as_deref()) {
                if flow.hidden {
                    return RegionPart::Absent;
                }
                if !flow.fragments.is_empty() {
                    let Some(part) = flow.fragments.iter().find(|f| f.region == region) else {
                        return RegionPart::Absent;
                    };
                    return if part.whole {
                        RegionPart::Whole
                    } else if at == index {
                        RegionPart::Part(part)
                    } else if part.starts {
                        // A box inside a broken one without parts of its own
                        // is painted once, with the broken box's first part.
                        RegionPart::Inside
                    } else {
                        RegionPart::Absent
                    };
                }
                if flow.region.is_some() {
                    return RegionPart::Inside;
                }
            }
            match tree.get(LayoutNodeId::new(at)).and_then(|n| n.parent) {
                Some(parent) => at = parent,
                None => return RegionPart::Inside,
            }
        }
    }

    /// Whether the box `index` paints its own selection and caret here: a
    /// paragraph broken across regions paints them (from its whole layout)
    /// once, with its first part.
    fn paints_its_selection_here(&self, index: usize) -> bool {
        !matches!(self.region_part(index), RegionPart::Part(part) if !part.starts)
    }

    /// The lines the box `index` paints here: its part's in a region, its
    /// own anywhere else.
    fn inline_layout_to_paint(
        &self,
        index: usize,
    ) -> Option<&'a crate::solver3::layout_tree::CachedInlineLayout> {
        match self.region_part(index) {
            RegionPart::Part(part) => part.lines.as_deref(),
            _ => self
                .positioned_tree
                .tree
                .warm(LayoutNodeId::new(index))
                .and_then(|w| w.inline_layout_result.as_deref()),
        }
    }

    /// The content of the named flow the box `index` shows, if it is a
    /// region.
    fn region_content(&self, index: usize) -> Option<&'a [usize]> {
        self.positioned_tree
            .tree
            .warm(LayoutNodeId::new(index))
            .and_then(|w| w.flow.as_deref())
            .and_then(|flow| flow.region.as_ref())
            .map(|region| region.content.as_slice())
    }

    /// The ink of a run of `glyphs` in `face` at `font_size_px` ([`TextInk`],
    /// [`text_ink_of_run`]), from the face's glyph boxes; `None` when the face is not loaded
    /// or cannot say for one of the glyphs (the run then keeps the estimate of
    /// `DisplayListItem::visual_bounds`). A face is looked up once per build and a glyph's
    /// box asked for once per build: `FontManager::get_font_by_hash` is a lock and a search
    /// of the loaded faces, and a map's list has 150,000 glyphs.
    fn run_ink(&self, glyphs: &[GlyphInstance], face: FontHash, font_size_px: f32) -> Option<TextInk> {
        let mut faces = self.glyph_boxes.borrow_mut();
        let (font, boxes) = faces
            .entry(face.font_hash)
            .or_insert_with(|| (self.ctx.font_manager.get_font_by_hash(face.font_hash), Vec::new()));
        let font = font.as_ref()?;
        let units_per_em = f32::from(font.get_font_metrics().units_per_em);
        text_ink_of_run(glyphs, font_size_px, units_per_em, |id| {
            let at = usize::from(id);
            if boxes.len() <= at {
                boxes.resize(at + 1, None);
            }
            *boxes[at].get_or_insert_with(|| font.glyph_ink_box(id))
        })
    }

    /// [`DisplayListBuilder::push_text_run`], with the run's ink ([`Self::run_ink`]).
    #[allow(clippy::too_many_arguments)]
    fn push_run(
        &self,
        builder: &mut DisplayListBuilder,
        glyphs: Vec<GlyphInstance>,
        font_hash: FontHash,
        font_size_px: f32,
        color: ColorU,
        clip_rect: LogicalRect,
        line_box: LogicalRect,
        source_node_index: Option<usize>,
        uniform_bg: Option<(ColorU, WindowLogicalRect)>,
    ) {
        builder.next_text_ink = self.run_ink(&glyphs, font_hash, font_size_px);
        builder.push_text_run(
            glyphs,
            font_hash,
            font_size_px,
            color,
            clip_rect,
            line_box,
            source_node_index,
            uniform_bg,
        );
    }

    /// The face a run is drawn in: `font_hash`, thickened (synthetic bold)
    /// when the run asks for bold and the face has no bold cut, the way
    /// Chrome draws a bold word in a family with only a regular face.
    fn run_face(&self, font_hash: u64, asks_for_bold: bool, asks_for_italic: bool) -> FontHash {
        let face = FontHash::from_hash(font_hash);
        if !asks_for_bold && !asks_for_italic {
            return face;
        }
        let (face_weight, face_has_italic) = self
            .ctx
            .font_manager
            .get_font_by_hash(font_hash)
            .map_or((None, None), |font| {
                (font.weight_class(), font.has_italic_design())
            });
        face.with_synthetic_bold(
            asks_for_bold && text3::cache::needs_synthetic_bold(true, face_weight),
        )
        .with_synthetic_italic(text3::cache::needs_synthetic_italic(
            asks_for_italic,
            face_has_italic,
        ))
    }

    /// The SOLID OPAQUE color a text run inside this IFC PROBABLY sits on, or
    /// `None`: a HINT, not a proof. It claims a background when the nearest
    /// layout ancestor that paints ANY background paints exactly one solid
    /// opaque color (no gradients/images, no translucency) and no selection
    /// touches the node (selection rects paint between background and
    /// glyphs). No claim for canvas-direct text — the clear color is a
    /// renderer detail (`AZ_DEBUG_FILL` can change it).
    ///
    /// What it does NOT look at is everything that is not an ancestor and
    /// is painted between that ancestor's fill and the text: an earlier
    /// positioned sibling or cousin (a map's tile image under a label, a
    /// gradient layer, another label that overlaps this one), a negative
    /// `z-index` box, a float. Finding those here would mean searching the
    /// items painted so far for every text block. The consumer has the
    /// answer for free: the CPU rasteriser stamps its pre-blended tiles only
    /// where every pixel the run covers IS this colour (`backdrop_is_colour`
    /// in `render_single_item`, the one place a hint is read), and blends
    /// against the pixels otherwise; the GPU path does not read the hint.
    /// So a wrong hint costs one scan of the run's pixels up to the first
    /// other colour, never a wrong pixel - and a consumer that trusted the
    /// hint without that check would be wrong.
    fn compute_uniform_text_bg(
        &self,
        source_node_index: usize,
    ) -> Option<(ColorU, WindowLogicalRect)> {
        let tree = self.positioned_tree.tree;
        let block = tree.text_block_at(self.ctx.styled_dom.dom_id, source_node_index);
        if let (Some(sel), Some(block)) = (
            self.ctx.text_selections.get(&self.ctx.styled_dom.dom_id),
            block,
        ) {
            if sel.affected_blocks.contains_key(&block) {
                return None;
            }
        }
        let mut cur = Some(source_node_index);
        while let Some(idx) = cur {
            if let Some(dom_id) = tree.get(LayoutNodeId::new(idx)).and_then(|n| n.dom_node_id) {
                let state = self.get_styled_node_state(dom_id);
                let contents = get_background_contents(self.ctx.styled_dom, dom_id, &state);
                let mut saw_any = false;
                for c in &contents {
                    use azul_css::props::style::StyleBackgroundContent as B;
                    match c {
                        B::Color(col) if col.a == 255 => {
                            // The PROOF's extent: this node's painted rect.
                            // The LCD fringe of a glyph at the very edge of
                            // it spills onto UNPROVEN pixels — the raster
                            // must sweep those glyphs (a pre-blended tile
                            // stamped across the boundary bakes the wrong
                            // neighbour into the fringe; caught by the
                            // round-3 blit gate as an 8-pixel divergence at
                            // the page edge).
                            let rect = self.get_paint_rect(idx)?;
                            return Some((*col, rect.into()));
                        }
                        B::Color(col) if col.a == 0 => {}
                        // translucent color, gradient or image — unprovable
                        _ => return None,
                    }
                    saw_any = true;
                }
                let _ = saw_any;
            }
            cur = tree.get(LayoutNodeId::new(idx)).and_then(|n| n.parent);
        }
        None
    }

    /// DL-PATCHING substitution: if a patch source is armed and this node's
    /// (phase) run can be reused, copy it where it lies and report `true`
    /// (the caller skips painting). `false` = paint normally (no patch, node
    /// in the re-emit set, a node that MOVED or whose run a tween frame had
    /// translated, or no cached run left — the last one falls back to a
    /// fresh paint, which is always correct). A moved node's run is copied,
    /// translated by the node's position delta, only by a frame of a layout
    /// tween that another frame follows ([`MovedRunPolicy`]).
    fn try_copy_cached_run(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
        phase: EmitPhase,
    ) -> bool {
        // An outline waits for the end of its stacking context, outside the run of its box: the
        // run of the list before holds none. A box that has one is painted again, which holds
        // it for the end of the context.
        if self.document_has_outline
            && phase == EmitPhase::BgBorder
            && self.paints_an_outline(node_index)
        {
            return false;
        }
        let Some(patch) = self.patch.as_mut() else {
            return false;
        };
        if patch.reemit.contains(&node_index) {
            self.ctx.pass_memo.patch_counters.runs_painted_by_patched_builds += 1;
            return false;
        }
        let Some(run) = patch
            .runs
            .get_mut(&(node_index, phase as u8))
            .and_then(std::collections::VecDeque::pop_front)
        else {
            // No cached run for this call. For a node that emitted nothing
            // last pass this is the COMMON case — and emitting nothing again
            // is exactly right, so treat it as a successful (empty) copy.
            // A node that DID emit but whose run count changed cannot occur
            // without a reflow/size change (both force re-emit).
            drop(crate::probe::Probe::span("dl_patch_empty"));
            return true;
        };
        let delta = patch
            .deltas
            .get(node_index)
            .copied()
            .unwrap_or_else(LogicalPosition::zero);
        // A run is copied only where it lies. A float translation of a cached
        // item is not what a fresh paint computes - an item lies at
        // `position + k`, a paint makes `fl(new + k)`, a translated copy holds
        // `fl(fl(old + k) + fl(new - old))`: one rounding apart per
        // translation - and it ACCUMULATES: a run translated n times without
        // being painted anew drifts by up to n/2 ulp from its node's laid-out
        // position. The damage diff and the kept surfaces assume that an
        // unchanged item is bit for bit the item a fresh pass makes. So a box
        // whose move is not exactly zero is painted anew (its run above is
        // spent; a delta that is no number is a move).
        //
        // The one exception is a frame of a layout tween that another frame
        // follows (`translate_moved`): painting every box a tween pushes on
        // every frame is the cost a tween must not have, and its drift is
        // bounded by the tween (n frames: n/2 ulp) and ends with it. Such a
        // frame translates and RECORDS the box with the list it builds; the
        // frame that ends the tween, and any pass that is no tween frame,
        // paints every recorded box anew, moved or not. A list at rest is
        // therefore a painted one. Movement that should stay cheap for good
        // is expressed by frames (the move in place, a view's offset), not by
        // translating items.
        let moved = delta.x != 0.0 || delta.y != 0.0;
        let recorded = patch.prev.translated_since_painted.contains(&node_index);
        match patch.moved_runs {
            // Before the audit: translated by every pass, nothing recorded.
            MovedRunPolicy::AlwaysTranslate => {
                if moved {
                    self.ctx.pass_memo.patch_counters.moved_runs_translated += 1;
                }
            }
            MovedRunPolicy::TweenFramesTranslate if patch.translate_moved => {
                if moved {
                    self.ctx.pass_memo.patch_counters.moved_runs_translated += 1;
                }
                if moved || recorded {
                    // Translated now, or still where a translation left it.
                    patch.translated.insert(node_index);
                }
            }
            MovedRunPolicy::TweenFramesTranslate | MovedRunPolicy::NeverTranslate => {
                if moved {
                    self.ctx.pass_memo.patch_counters.moved_runs_painted_anew += 1;
                    self.ctx.pass_memo.patch_counters.runs_painted_by_patched_builds += 1;
                    drop(crate::probe::Probe::span("dl_patch_moved"));
                    return false;
                }
                if recorded {
                    self.ctx.pass_memo.patch_counters.translated_runs_painted_anew += 1;
                    self.ctx.pass_memo.patch_counters.runs_painted_by_patched_builds += 1;
                    drop(crate::probe::Probe::span("dl_patch_settled"));
                    return false;
                }
            }
        }
        // A list of ANOTHER tree (the step `tlist`): a text of the run names the box it
        // came from by its layout index in the tree before. It is copied under the index
        // that box has now; a run with a text whose box was not carried is painted (the
        // run above is spent).
        if let Some(carried) = patch.carried.as_ref() {
            let uncarried = patch.prev.items[run.0..run.1].iter().any(|item| match item {
                DisplayListItem::Text {
                    source_node_index: Some(old),
                    ..
                } => carried.get(*old).is_none_or(|new| *new == usize::MAX),
                _ => false,
            });
            if uncarried {
                self.ctx.pass_memo.patch_counters.runs_painted_by_patched_builds += 1;
                return false;
            }
        }
        self.ctx.pass_memo.patch_counters.cached_runs_copied += 1;
        // The previous list outlives the patch borrow, which ends here: the
        // copy below reads the generator again. The map is taken out for the
        // copy and put back after it for the same reason.
        let prev = patch.prev;
        let carried = patch.carried.take();
        // The index a text's box has in THIS tree (checked above: every one is carried).
        let source_now = |source: usize| match carried.as_deref() {
            Some(carried) => carried.get(source).copied().unwrap_or(source),
            None => source,
        };
        drop(crate::probe::Probe::span("dl_patch_copy"));
        // DOM attribution is PER ITEM, not per run: a content run can switch
        // attribution mid-run (e.g. an IFC root's items ending with a text
        // child's id) — the golden test caught a first-item flattening here.
        builder.set_current_layout(Some((node_index, phase)));
        for i in run.0..run.1 {
            // A copied rect stays bound while its key does. One that lost its key and
            // paints nothing (the see-through rect of a state colour, audit A4-23) is
            // not copied: a build pushes no unbound rect of alpha 0 (`push_rect`).
            let binding = prev
                .color_binding(i)
                .filter(|key| builder.bound_color_ids.contains(&key.id));
            if binding.is_none()
                && prev.color_binding(i).is_some()
                && matches!(&prev.items[i], DisplayListItem::Rect { color, .. } if color.a == 0)
            {
                continue;
            }
            builder.set_current_node(prev.node_mapping.get(i).copied().flatten());
            // The background a text run is proven to sit on is the box of an
            // ANCESTOR (`compute_uniform_text_bg`), which may have moved or
            // resized while this run kept its place - a panel growing around
            // its labels. A run that had a proof gets the one a fresh paint
            // gives it now; one without keeps none (a run's own background or
            // its shift withdrew it, and both would have re-emitted it).
            builder.next_text_bg = match (&prev.items[i], prev.uniform_text_bgs.get(i)) {
                (
                    DisplayListItem::Text {
                        source_node_index: Some(source),
                        ..
                    },
                    Some(Some(_)),
                ) => self.compute_uniform_text_bg(source_now(*source)),
                _ => None,
            };
            builder.next_text_selection_colors =
                prev.text_selection_colors.get(i).copied().flatten();
            // A copied run keeps its ink: the entry is relative to the run's first pen, so
            // the translation below leaves it true.
            builder.next_text_ink = prev.text_ink.get(i).copied().flatten();
            builder.next_color_binding = binding;
            let mut item = translate_item(prev.items[i].clone(), delta);
            if let DisplayListItem::Text {
                source_node_index: Some(source),
                ..
            } = &mut item
            {
                *source = source_now(*source);
            }
            builder.push_item(item);
        }
        builder.set_current_layout(None);
        if let Some(patch) = self.patch.as_mut() {
            patch.carried = carried;
        }
        // The builder is left attributing to the run's LAST item's node, as a
        // fresh paint leaves it: items this node emits outside its cached runs
        // (its scrollbars, a placeholder prompt) take their owner from here.
        // Restoring the node that was current BEFORE the copy handed them to
        // whatever was painted last - a resized parent - so after a resize
        // their hit-tests and damage went to the wrong node.
        true
    }

    /// Helper to get styled node state for a node
    fn get_styled_node_state(&self, dom_id: NodeId) -> azul_core::styled_dom::StyledNodeState {
        self.ctx
            .styled_dom
            .styled_nodes
            .as_container()
            .get(dom_id)
            .map_or_default(|n| n.styled_node_state)
    }

    // +spec:overflow:visibility - CSS 2.2 §11.2: visibility:hidden makes the box invisible
    // but still affects layout. Checked per-node because visibility is inherited and a child
    // with visibility:visible inside a hidden parent must still be painted.
    fn is_node_hidden(&self, node_index: usize) -> bool {
        use azul_css::props::style::effects::StyleVisibility;
        let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(node_index)) else {
            return false;
        };
        let Some(dom_id) = node.dom_node_id else {
            return false;
        };
        let node_state = self.get_styled_node_state(dom_id);
        matches!(
            get_visibility(self.ctx.styled_dom, dom_id, &node_state),
            crate::solver3::getters::MultiValue::Exact(
                StyleVisibility::Hidden | StyleVisibility::Collapse
            )
        )
    }

    /// Gets the cursor type for a text node from its CSS properties.
    /// Defaults to Text (I-beam) cursor if no explicit cursor is set.
    #[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input
                                      // variant (or cross-type bindings that can't merge)
    fn get_cursor_type_for_text_node(&self, node_id: NodeId) -> CursorType {
        use azul_css::props::style::effects::StyleCursor;

        let styled_node_state = self.get_styled_node_state(node_id);
        let node_data_container = self.ctx.styled_dom.node_data.as_container();
        let node_data = node_data_container.get(node_id);

        // Query the cursor CSS property for this text node
        if let Some(node_data) = node_data {
            if let Some(CssPropertyValue::Exact(cursor)) = self
                .ctx
                .styled_dom
                .get_css_property_cache()
                .get_cursor(node_data, &node_id, &styled_node_state)
            {
                return match cursor {
                    StyleCursor::Default => CursorType::Default,
                    StyleCursor::Pointer => CursorType::Pointer,
                    StyleCursor::Text => CursorType::Text,
                    StyleCursor::Crosshair => CursorType::Crosshair,
                    StyleCursor::Move => CursorType::Move,
                    StyleCursor::Help => CursorType::Help,
                    StyleCursor::Wait => CursorType::Wait,
                    StyleCursor::Progress => CursorType::Progress,
                    StyleCursor::NsResize => CursorType::NsResize,
                    StyleCursor::EwResize => CursorType::EwResize,
                    StyleCursor::NeswResize => CursorType::NeswResize,
                    StyleCursor::NwseResize => CursorType::NwseResize,
                    StyleCursor::NResize => CursorType::NResize,
                    StyleCursor::SResize => CursorType::SResize,
                    StyleCursor::EResize => CursorType::EResize,
                    StyleCursor::WResize => CursorType::WResize,
                    StyleCursor::Grab => CursorType::Grab,
                    StyleCursor::Grabbing => CursorType::Grabbing,
                    StyleCursor::RowResize => CursorType::RowResize,
                    StyleCursor::ColResize => CursorType::ColResize,
                    // Map less common cursors to closest available
                    StyleCursor::SeResize | StyleCursor::NeswResize => CursorType::NeswResize,
                    StyleCursor::ZoomIn | StyleCursor::ZoomOut => CursorType::Default,
                    StyleCursor::Copy | StyleCursor::Alias => CursorType::Default,
                    StyleCursor::Cell => CursorType::Crosshair,
                    StyleCursor::AllScroll => CursorType::Move,
                    StyleCursor::ContextMenu => CursorType::Default,
                    StyleCursor::VerticalText => CursorType::Text,
                    StyleCursor::Unset => CursorType::Text, // Default to text for text nodes
                };
            }
        }

        // Default: Text cursor (I-beam) for text nodes
        CursorType::Text
    }

    /// Emits drawing commands for text selections only (not cursor).
    /// The cursor is drawn separately via `paint_cursor()`.
    fn paint_selections(&self, builder: &mut DisplayListBuilder, node_index: usize) -> Result<()> {
        let tree = self.positioned_tree.tree;
        tree.get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        // The text block this node is the IFC root of - named by the SAME
        // rule the editing paths key their selections with, so a range is
        // looked up under exactly the block it was made in.
        let Some(block) = tree.text_block_at(self.ctx.styled_dom.dom_id, node_index) else {
            return Ok(());
        };
        // The element whose style the block's text takes: its own, or an
        // anonymous block's container's (it has no style of its own).
        let dom_id = block.container();

        // The block's lines are read (and, kept dense, made up into a copy:
        // `materialized_inline_layout_for_node`) only once a selection asks
        // for its rects below. Every text block of a display list comes
        // through here; the copy made up front cost each of them its
        // clusters, for the one block (or none) a selection is in. A block
        // without an inline layout paints nothing, as before.
        if tree
            .warm(LayoutNodeId::new(node_index))
            .and_then(|w| w.inline_layout_result.as_ref())
            .is_none()
        {
            return Ok(());
        }

        // Get the absolute position of this node (border-box position)
        let node_pos = self
            .positioned_tree
            .calculated_positions
            .get(node_index)
            .copied()
            .unwrap_or_default();

        // Selection rects from `get_selection_rects` are in the IFC root's content-box
        // coordinate space. For an inline text node, the node's OWN box position is never
        // assigned (stays the `f32::MIN` sentinel), so we must anchor to the IFC root's
        // position + padding/border — exactly the box that owns the inline layout. (The
        // caret avoids this because paint_cursor runs on the IFC-root node directly.)
        let anchor = self.ifc_content_box_origin(node_index, node_pos);
        let content_box_offset_x = anchor.x;
        let content_box_offset_y = anchor.y;

        // Check if text is selectable (respects CSS user-select property)
        let node_state = &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
        let is_selectable =
            super::getters::is_text_selectable(self.ctx.styled_dom, dom_id, node_state);
        if !is_selectable {
            return Ok(());
        }

        // === NEW: Check text_selections first (multi-node selection support) ===
        if let Some(text_selection) = self.ctx.text_selections.get(&self.ctx.styled_dom.dom_id) {
            let local_ranges = text_selection.affected_blocks.get(&block);
            // Remote / seat ranges are keyed by their text block too.
            let remote_ranges: Vec<&(
                azul_core::selection::SelectionOwner,
                azul_core::selection::SelectionRange,
            )> = text_selection
                .remote_ranges
                .get(&block)
                .map_or_default(|ranges| ranges.iter().collect());
            if local_ranges.is_some() || !remote_ranges.is_empty() {
                // Get inline layout using the unified helper that handles IFC membership
                // This is critical: text nodes don't have their own inline_layout_result,
                // but they have ifc_membership pointing to their IFC root
                // (d6h) Materialized: sentinel-safe caret/selection geometry.
                #[cfg(test)]
                INLINE_LAYOUT_COPIES.with(|n| n.set(n.get() + 1));
                let Some(layout) = tree.materialized_inline_layout_for_node(node_index) else {
                    return Ok(());
                };
                let style = get_selection_style(
                    self.ctx.styled_dom,
                    Some(dom_id),
                    self.ctx.system_style.as_ref(),
                );
                let border_radius = BorderRadius {
                    top_left: style.radius,
                    top_right: style.radius,
                    bottom_left: style.radius,
                    bottom_right: style.radius,
                };

                // REMOTE FIRST, so a local selection over the same span stays
                // legible on top of it.
                //
                // Deliberately NOT gated on `is_collapsed`: that flag
                // describes the LOCAL session's anchor and focus, and says
                // nothing about whether another participant has a range. A
                // local caret sitting in a field must not erase everybody
                // else's highlight.
                for (owner, range) in remote_ranges {
                    let color = match self.ctx.owner_colors.get(owner) {
                        Some(c) => remote_selection_tint(*c),
                        // An owner the app never registered a colour for. It
                        // still gets painted - a range nobody can see is
                        // indistinguishable from a bug - just in the node's
                        // own `::selection` colour.
                        None => style.bg_color,
                    };
                    for mut rect in layout.get_selection_rects(range) {
                        rect.origin.x += content_box_offset_x;
                        rect.origin.y += content_box_offset_y;
                        builder.push_selection_rect(rect, color, border_radius);
                    }
                }

                if let Some(ranges) = local_ranges {
                    // Only draw selection highlight if NOT collapsed
                    if !text_selection.is_collapsed() {
                        // A multi-cursor session (Ctrl+D) puts EVERY occurrence
                        // on this one node, so every range gets its own rects.
                        let rects: Vec<LogicalRect> = ranges
                            .iter()
                            .flat_map(|range| layout.get_selection_rects(range))
                            .collect();

                        for mut rect in rects {
                            rect.origin.x += content_box_offset_x;
                            rect.origin.y += content_box_offset_y;
                            builder.push_selection_rect(rect, style.bg_color, border_radius);
                        }

                        // THE HANDLES (U2-a): one teardrop under each end of
                        // the PRIMARY range - the one `anchor`/`focus` name,
                        // which is the one the platform seams and the handle
                        // drag address. Painted after the highlight so they
                        // sit on top of it. Only where the platform lends a
                        // custom view no handles of its own.
                        if self.ctx.paint_selection_handles {
                            paint_selection_handles(
                                builder,
                                &layout,
                                text_selection,
                                content_box_offset_x,
                                content_box_offset_y,
                                style.bg_color,
                            );
                        }
                    }
                }

                return Ok(());
            }
        }

        Ok(())
    }

    /// Selection rects covering this IFC, already translated into the same
    /// space as the offset glyph positions, plus the `::selection` text colour
    /// — or `None` when there is nothing to recolour.
    ///
    /// Resolves the selection by the IFC root's TEXT BLOCK, the key every
    /// selection is stored under (a session's and a cross-block selection's
    /// alike). The `user-select` gate matches `paint_selections` on purpose: the
    /// recolour must cover exactly the glyphs the highlight covers.
    /// The origin of the content box that owns an IFC's inline layout.
    ///
    /// Selection rects come out of `get_selection_rects` in this space. An
    /// inline text node's own box position is never assigned (it keeps the
    /// `f32::MIN` sentinel), so the anchor has to be the IFC ROOT's box — which
    /// is why both the highlight and the recolour resolve it here rather than
    /// each computing its own.
    fn ifc_content_box_origin(
        &self,
        node_index: usize,
        fallback: LogicalPosition,
    ) -> LogicalPosition {
        let ifc_root_index = self
            .positioned_tree
            .tree
            .get_ifc_root_layout_index(node_index);
        let pos = self
            .positioned_tree
            .calculated_positions
            .get(ifc_root_index)
            .copied()
            .unwrap_or(fallback);
        let bp = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(ifc_root_index))
            .map(|n| n.box_props.unpack());
        let (pad_left, pad_top, bor_left, bor_top) = bp.map_or((0.0, 0.0, 0.0, 0.0), |b| {
            (b.padding.left, b.padding.top, b.border.left, b.border.top)
        });
        LogicalPosition::new(pos.x + pad_left + bor_left, pos.y + pad_top + bor_top)
    }

    fn selection_recolour_for_ifc(
        &self,
        source_node_index: usize,
    ) -> Option<(Vec<LogicalRect>, ColorU)> {
        let sel = self.ctx.text_selections.get(&self.ctx.styled_dom.dom_id)?;
        if sel.is_collapsed() {
            return None;
        }
        let block = self
            .positioned_tree
            .tree
            .text_block_at(self.ctx.styled_dom.dom_id, source_node_index)?;
        let ranges = sel.affected_blocks.get(&block)?;
        // An anonymous block has no style of its own: its container's.
        let style_node = block.container();
        let node_state = self.get_styled_node_state(style_node);
        if !super::getters::is_text_selectable(self.ctx.styled_dom, style_node, &node_state) {
            return None;
        }
        let style = get_selection_style(
            self.ctx.styled_dom,
            Some(style_node),
            self.ctx.system_style.as_ref(),
        );
        let text_color = style.text_color?;
        // The SAME geometry the highlight is painted from: the sentinel-safe
        // materialized layout, anchored on the IFC root's content box. Reading
        // the raw cached layout here yielded no rects at all, so the recolour
        // silently never applied.
        let layout = self
            .positioned_tree
            .tree
            .materialized_inline_layout_for_node(source_node_index)?;
        let node_pos = self
            .positioned_tree
            .calculated_positions
            .get(source_node_index)
            .copied()
            .unwrap_or_default();
        let anchor = self.ifc_content_box_origin(source_node_index, node_pos);
        let rects: Vec<LogicalRect> = ranges
            .iter()
            .flat_map(|r| layout.get_selection_rects(r))
            .map(|mut r| {
                r.origin.x += anchor.x;
                r.origin.y += anchor.y;
                r
            })
            .collect();
        if rects.is_empty() {
            return None;
        }
        Some((rects, text_color))
    }

    /// Emits drawing commands for all text cursors (carets).
    ///
    /// Iterates over `ctx.cursor_locations` to support multi-cursor rendering.
    /// An editable with NO text gets the strut caret of
    /// [`empty_editable_caret_rect`].
    /// Preedit underline is only rendered for the primary (last) cursor.
    #[allow(clippy::cast_precision_loss)] // bounded graphics/coord/font/fixed-point/debug-marker
                                          // cast
    fn paint_cursor(&self, builder: &mut DisplayListBuilder, node_index: usize) -> Result<()> {
        // NOTE: we deliberately do NOT early-return in the blink-off phase. Emitting the
        // caret item every frame — with alpha forced to 0 when invisible (see caret_color
        // below) — keeps the display-list item COUNT stable across blink phases, so
        // compute_display_list_damage yields a tiny caret-sized damage rect instead of
        // bailing to a full-window repaint on every ~530ms blink toggle.

        // Early exit if no cursor locations
        if self.ctx.cursor_locations.is_empty() {
            return Ok(());
        }

        let node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        // The text block this node is the IFC root of: a caret is painted
        // here iff it sits in this block.
        let Some(block) = self
            .positioned_tree
            .tree
            .text_block_at(self.ctx.styled_dom.dom_id, node_index)
        else {
            return Ok(());
        };
        // The block's element: the block's own, or an anonymous block's
        // container. An empty editable's strut caret takes its metrics.
        let dom_id = block.container();
        let node_state = &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;

        // A block no caret stands in paints none: the loop below skips the
        // carets of every other block. Said here, before the block's lines
        // are made up into a copy for the caret's geometry - with a caret
        // anywhere in the window, every text block of every display list
        // paid that copy.
        if !self
            .ctx
            .cursor_locations
            .iter()
            .any(|location| location.block == block)
        {
            return Ok(());
        }

        // Get inline layout
        // (d6h) Materialized: sentinel-safe caret/selection geometry.
        #[cfg(test)]
        INLINE_LAYOUT_COPIES.with(|n| n.set(n.get() + 1));
        let Some(layout) = self
            .positioned_tree
            .tree
            .materialized_inline_layout_for_node(node_index)
        else {
            return Ok(());
        };

        // Compute content-box offset once
        let node_pos = self
            .positioned_tree
            .calculated_positions
            .get(node_index)
            .copied()
            .unwrap_or_default();
        let bp = node.box_props.unpack();
        let padding = &bp.padding;
        let border = &bp.border;
        let content_box_offset_x = node_pos.x + padding.left + border.left;
        let content_box_offset_y = node_pos.y + padding.top + border.top;

        // The element a caret STANDS in: the parent of the text its run was
        // laid out from, or the block itself on a blank line. Editability,
        // selectability and `caret-color` are asked of it, not of the block:
        // an inline editing host (`<p>Name: <span contenteditable>`) sits
        // INSIDE its paragraph, and asked of the paragraph its caret was
        // never painted.
        let hierarchy = self.ctx.styled_dom.node_hierarchy.as_container();
        let caret_element = |cursor: &azul_core::selection::TextCursor| -> NodeId {
            layout
                .items
                .iter()
                .find_map(|item| match &item.item {
                    ShapedItem::Cluster(c)
                        if c.source_cluster_id.source_run == cursor.cluster_id.source_run =>
                    {
                        c.source_node_id
                    }
                    _ => None,
                })
                .and_then(|text| {
                    hierarchy
                        .get(text)
                        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
                })
                .unwrap_or(dom_id)
        };

        // Find the index of the last (primary) cursor that belongs to this DOM/node,
        // so preedit underline is only drawn on the actual primary cursor.
        let primary_idx_for_this_node = self
            .ctx
            .cursor_locations
            .iter()
            .enumerate()
            .rev()
            .find(|(_, loc)| loc.block == block)
            .map(|(i, _)| i);

        for (i, location) in self.ctx.cursor_locations.iter().enumerate() {
            let cursor = &location.cursor;
            // Only the carets in THIS block, and none over selected text.
            if location.block != block || location.ends_a_selection {
                continue;
            }
            let element = caret_element(cursor);
            if !super::getters::is_node_contenteditable_inherited(self.ctx.styled_dom, element) {
                continue;
            }
            let element_state =
                &self.ctx.styled_dom.styled_nodes.as_container()[element].styled_node_state;
            if !super::getters::is_text_selectable(self.ctx.styled_dom, element, element_state) {
                continue;
            }
            let style = get_caret_style(self.ctx.styled_dom, Some(element));

            // Get cursor rect from text layout — or, for an EMPTY editable,
            // the strut caret. `get_cursor_rect` anchors the caret to a
            // cluster, and an editable with no text has none, so nothing was
            // painted: a focused, empty TextInput showed no caret at all
            // (and, with the placeholder hidden on focus, nothing else
            // either — the field looked dead). The first character will
            // create a line box at the content-box origin one line-height
            // tall; the caret stands where that line will be.
            let rect = match layout.get_cursor_rect(cursor) {
                Some(rect) => rect,
                None if layout.items.is_empty() => {
                    let font_size = super::getters::get_element_font_size(
                        self.ctx.styled_dom,
                        dom_id,
                        node_state,
                    );
                    let line_height = super::getters::get_used_line_height(
                        self.ctx.styled_dom,
                        dom_id,
                        node_state,
                        font_size,
                        azul_css::props::basic::PhysicalSize::new(
                            self.ctx.viewport_size.width,
                            self.ctx.viewport_size.height,
                        ),
                    )
                    .resolve(font_size, 0.0, 0.0, 0.0, 0);
                    empty_editable_caret_rect(line_height)
                }
                None => continue,
            };
            let mut rect = rect;

            rect.origin.x += content_box_offset_x;
            rect.origin.y += content_box_offset_y;
            rect.size.width = style.width;

            // Blink: keep the caret item present every frame (stable item count for
            // incremental damage) but make it invisible in the off phase by zeroing alpha.
            // PER-PARTICIPANT COLOUR (U1). A shared editing session paints
            // each person's caret in their own colour; `caret-color` answers
            // "what colour is the caret in this field", which is a different
            // question and cannot name a person. An owner the app has not
            // registered - the local caret included - falls back to the CSS
            // value, so a single-user app is unaffected.
            let owner_color = self
                .ctx
                .owner_colors
                .get(&location.owner)
                .copied()
                .unwrap_or(style.color);
            let caret_color = if self.ctx.cursor_is_visible {
                owner_color
            } else {
                ColorU {
                    a: 0,
                    ..owner_color
                }
            };
            builder.push_cursor_rect(rect, caret_color, owner_color);

            // Preedit underline only on the primary cursor for this node
            let is_primary = primary_idx_for_this_node == Some(i);
            // The primary's composition comes from the context; a seat's
            // travels with its location (9b-ii-a-i-d-ii-c).
            // (`is_primary` is "the last location on this node", which a
            // seat's can be when the primary edits elsewhere - only a LOCAL
            // location carries the primary's composition.)
            let composing: Option<(u32, f32)> = if is_primary && location.owner.is_local() {
                self.ctx
                    .preedit_text
                    .as_ref()
                    .filter(|p| !p.is_empty())
                    .map(|p| (p.len() as u32, p.chars().count() as f32))
            } else if location.preedit_bytes > 0 {
                Some((location.preedit_bytes, location.preedit_chars as f32))
            } else {
                None
            };
            {
                if let Some((preedit_bytes, preedit_chars)) = composing {
                    {
                        // The composition IS in this layout: apply_preedit_to_
                        // text_cache splices it into the run at the cursor's
                        // byte offset and re-shapes, so the underline can span
                        // the MEASURED advance of the composed clusters. The
                        // old `char_count × max(caret_width, 8px)` guess was
                        // wrong for every script whose advances aren't ~8px —
                        // a CJK cluster is roughly double that.
                        let run = cursor.cluster_id.source_run;
                        let start_byte = cursor.cluster_id.start_byte_in_run;
                        let end_byte = start_byte.saturating_add(preedit_bytes);
                        // (line_index, min_x, max_x) of the composed clusters.
                        // Clusters on a later line belong to a composition that
                        // wrapped; they would need their own rect, so the span
                        // stays on the line the caret sits on.
                        let mut span: Option<(usize, f32, f32)> = None;
                        for item in &layout.items {
                            let Some(cluster) = item.item.as_cluster() else {
                                continue;
                            };
                            let id = cluster.source_cluster_id;
                            if id.source_run != run
                                || id.start_byte_in_run < start_byte
                                || id.start_byte_in_run >= end_byte
                            {
                                continue;
                            }
                            let edge = item.position.x + cluster.advance;
                            let (lo, hi) = (item.position.x.min(edge), item.position.x.max(edge));
                            span = Some(match span {
                                Some((line, min_x, max_x)) if line == item.line_index => {
                                    (line, min_x.min(lo), max_x.max(hi))
                                }
                                Some(other_line) => other_line,
                                None => (item.line_index, lo, hi),
                            });
                        }
                        let (underline_x, preedit_width) = if let Some((_, lo, hi)) = span {
                            (lo + content_box_offset_x, hi - lo)
                        } else {
                            // Composition not (yet) in the cache — keep the
                            // old estimate rather than drawing nothing.
                            let char_count = preedit_chars;
                            (
                                rect.origin.x + rect.size.width,
                                char_count * style.width.max(8.0),
                            )
                        };
                        let underline_bounds = LogicalRect {
                            origin: LogicalPosition {
                                x: underline_x,
                                y: rect.origin.y + rect.size.height - 2.0,
                            },
                            size: LogicalSize {
                                width: preedit_width,
                                height: 2.0,
                            },
                        };
                        builder.push_underline(underline_bounds, style.color, 2.0);
                    }
                }
            }
        }

        Ok(())
    }

    /// Emits drawing commands for selection and cursor.
    /// Delegates to `paint_selections()` and `paint_cursor()`.
    /// Recursively builds the tree of stacking contexts starting from a given layout node.
    // +spec:writing-modes:a86a28 - preorder depth-first traversal of the rendering tree in logical
    // order
    fn collect_stacking_contexts(&mut self, node_index: usize) -> Result<StackingContext> {
        let node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        let z_index = get_z_index(self.ctx.styled_dom, node.dom_node_id);

        if let Some(dom_id) = node.dom_node_id {
            let node_type = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            debug_info!(
                self.ctx,
                "Collecting stacking context for node {} ({:?}), z-index={}",
                node_index,
                node_type.get_node_type(),
                z_index
            );
        }

        let mut child_contexts = Vec::new();
        let mut in_flow_children = Vec::new();

        // The region its box is painted in; a region shows its flow's content
        // instead of its own children, each box with its part there (CSS
        // Regions 1: a region is a stacking context of the flow's fragments).
        let region = self.painting_region;
        let children = match self.region_content(node_index) {
            Some(content) => {
                self.painting_region = Some(node_index);
                content
            }
            None => self.positioned_tree.tree.children(node_index),
        };
        let mut filed = Ok(());
        for &child_index in children {
            if matches!(self.region_part(child_index), RegionPart::Absent) {
                continue;
            }
            if !self.establishes_stacking_context(child_index)
                && !self.paints_as_positioned_box(child_index)
            {
                in_flow_children.push(child_index);
            }
            filed = self.file_into_context(child_index, &mut child_contexts);
            if filed.is_err() {
                break;
            }
        }
        self.painting_region = region;
        filed?;

        Ok(StackingContext {
            node_index,
            z_index,
            child_contexts,
            in_flow_children,
            positioned_box: false,
            region,
        })
    }

    /// Files the box at `index` - and what its subtree paints outside the
    /// in-flow walk - into the stacking context being collected, in tree
    /// order (CSS 2.2 Appendix E):
    /// - a stacking context of its own goes into `child_contexts` whole;
    /// - a positioned box with `z-index: auto` goes in as a positioned entry
    ///   (painted at step 8, see [`StackingContext::positioned_box`]), and
    ///   the positioned boxes and stacking contexts of its subtree FOLLOW it
    ///   in the same list - they belong to this context, not to it;
    /// - any other box is painted by the in-flow walk of its parent; only the
    ///   positioned boxes and stacking contexts of its subtree are filed.
    fn file_into_context(
        &mut self,
        index: usize,
        child_contexts: &mut Vec<StackingContext>,
    ) -> Result<()> {
        // In a region, a box placed whole is filed as any box is, and one
        // the region holds nothing of is not filed there.
        let region = self.painting_region;
        match self.region_part(index) {
            RegionPart::Absent => return Ok(()),
            RegionPart::Whole => self.painting_region = None,
            RegionPart::Inside | RegionPart::Part(_) => {}
        }
        let filed = self.file_box_into_context(index, child_contexts);
        self.painting_region = region;
        filed
    }

    /// [`Self::file_into_context`] for a box the region being painted holds.
    fn file_box_into_context(
        &mut self,
        index: usize,
        child_contexts: &mut Vec<StackingContext>,
    ) -> Result<()> {
        // A popup the page shows over itself leaves the context it stands in for the top layer of
        // the window. Its place in the list is taken BEFORE its subtree is collected, so a popup
        // opened from inside it (a drop-down in a dialog) is listed after it and painted over it.
        if self.is_top_layer(index) && self.establishes_stacking_context(index) {
            let slot = self.top_layer.len();
            self.top_layer.push(StackingContext {
                node_index: index,
                z_index: 0,
                child_contexts: Vec::new(),
                in_flow_children: Vec::new(),
                positioned_box: false,
                region: self.painting_region,
            });
            let context = self.collect_stacking_contexts(index)?;
            self.top_layer[slot] = context;
            return Ok(());
        }
        if self.establishes_stacking_context(index) {
            child_contexts.push(self.collect_stacking_contexts(index)?);
            return Ok(());
        }
        if self.paints_as_positioned_box(index) {
            child_contexts.push(StackingContext {
                node_index: index,
                z_index: 0,
                child_contexts: Vec::new(),
                in_flow_children: self.positioned_tree.tree.children(index).to_vec(),
                positioned_box: true,
                region: self.painting_region,
            });
        }
        self.find_nested_stacking_contexts(index, child_contexts)
    }

    /// Files every child of `parent_index` (see [`Self::file_into_context`]):
    /// the stacking contexts and positioned boxes of a subtree the in-flow
    /// walk paints are promoted to the nearest ancestor stacking context
    /// (CSS 2.2 Appendix E).
    fn find_nested_stacking_contexts(
        &mut self,
        parent_index: usize,
        child_contexts: &mut Vec<StackingContext>,
    ) -> Result<()> {
        for &child_index in self.positioned_tree.tree.children(parent_index) {
            self.file_into_context(child_index, child_contexts)?;
        }
        Ok(())
    }

    // +spec:box-model:de94ab - stacking context painting order (negative z, in-flow, z=0, positive
    // z) +spec:display-property:337069 - CSS 2.2 E.2 painting order: stacking contexts sorted
    // by z-index, in-flow children in tree order +spec:display-property:7b0a87 - CSS 2.2 E.2
    // painting order: negative z-index, in-flow, z-index 0/auto, positive z-index
    // +spec:stacking-contexts:5cbdfb - full CSS painting order (bg, neg-z, in-flow, z0, pos-z)
    // +spec:stacking-contexts:3ded3a - CSS 2.2 Appendix E painting order: definitions and tree
    // order traversal +spec:stacking-contexts:973368 - CSS 2.2 Appendix E.2 painting order:
    // bg/border, negative z, in-flow, zero z, positive z +spec:stacking-contexts:464bb7 - CSS
    // 2.2 §9.9.1 painting order: negative z-index, in-flow, z-index 0, positive z-index (recursive)
    /// Recursively traverses the stacking context tree, emitting drawing commands to the builder
    /// according to the CSS Painting Algorithm specification.
    // +spec:display-property:39e879 - CSS 2.2 E.2 painting order for block-level and inline-level
    // elements +spec:display-property:de4c66 - CSS 2.2 E.2 stacking context paint order (canvas
    // bg, negative z, in-flow, floats, inline, positive z) +spec:overflow:6e48b4 - CSS 2.2
    // Appendix E painting order: bg/border, negative z-index, in-flow, floats, z-index 0/auto,
    // positive z-index +spec:stacking-contexts:55ca96 - CSS 2.2 E.2 painting order:
    // backgrounds, negative z-index, in-flow, z-index 0/auto, positive z-index
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive:
                                                                   // single-purpose
                                                                   // layout/render/parse routine
                                                                   // (one branch per case)
    fn generate_for_stacking_context(
        &mut self,
        builder: &mut DisplayListBuilder,
        context: &StackingContext,
    ) -> Result<()> {
        // Before painting the node, check if it establishes a new clip or scroll frame.
        let node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(context.node_index))
            .ok_or(LayoutError::InvalidTree)?;

        if let Some(dom_id) = node.dom_node_id {
            let node_type = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            debug_info!(
                self.ctx,
                "Painting stacking context for node {} ({:?}), z-index={}, {} child contexts, {} \
                 in-flow children",
                context.node_index,
                node_type.get_node_type(),
                context.z_index,
                context.child_contexts.len(),
                context.in_flow_children.len()
            );
        }

        // Set current node BEFORE pushing stacking context so that
        // the PushStackingContext item gets the correct node_mapping entry.
        // This is critical for drag visual offset matching.
        builder.set_current_node(node.dom_node_id);

        // Track fixed-position elements for paged media replication (CSS Positioned Layout §2.1)
        let is_fixed_position = node.dom_node_id.is_some_and(|dom_id| {
            get_position_type(self.ctx.styled_dom, Some(dom_id)) == LayoutPosition::Fixed
        });
        if is_fixed_position {
            builder.begin_fixed_position_element();
        }

        // What this context pushes from here on - its reference frame, the
        // stacking context, opacity, filters, its image mask - wraps
        // everything it paints: no box painted inside can be taken out of
        // it (`enter_scroll_chain`).
        self.open_clips.push(OpenClip::Barrier);
        let outer_context_barrier = self.context_barrier.replace(self.open_clips.len() - 1);
        let outlines_from = builder.deferred_outlines.len();

        // Check if this node has a GPU-accelerated transform (CSS transform or drag).
        // If so, wrap in a reference frame so WebRender can animate it on the GPU.
        // CSS transform first, then the ANIMATION channel: an engine-driven
        // transition animates nodes that have no CSS `transform` of their own
        // (`GpuValueCache::reference_frame_of`, the hit tester's rule too).
        // Push a stacking context for WebRender
        // Get the node's bounds for the stacking context
        // The region this context's box is painted in: a box broken across
        // regions is painted there with its part.
        let outer_region = self.painting_region;
        self.painting_region = context.region;
        let node_rect = self.get_paint_rect(context.node_index).unwrap_or_default();
        let node_pos = node_rect.origin;
        let node_size = node_rect.size;
        // A sticky box carries the translation its scroller's offset of THIS pass puts on it. The
        // sticky channel of the cache holds the one of the pass before, until the pass is over and
        // the channel has been written for the boxes it placed: a list built from it showed the
        // value of the old place on the new one, and differed from the list of the same layout
        // built afterwards (`StickyConstraint::transform_at`).
        let sticky_now = self
            .positioned_tree
            .tree
            .warm(LayoutNodeId::new(context.node_index))
            .and_then(|warm| warm.sticky.as_deref())
            .map(|sticky| {
                let offset = sticky
                    .scroller
                    .and_then(|scroller| self.scroll_offsets.get(&scroller))
                    .map_or_default(|position| position.children_rect.origin);
                sticky.transform_at(offset)
            });
        let has_reference_frame = node.dom_node_id.and_then(|dom_id| {
            self.gpu_value_cache.and_then(|cache| {
                cache.reference_frame_with_sticky(
                    self.ctx.styled_dom,
                    dom_id,
                    (node_size.width, node_size.height),
                    sticky_now,
                )
            })
        });
        let node_bounds = LogicalRect {
            origin: node_pos,
            size: node_size,
        };

        // Push reference frame BEFORE stacking context if node has a transform
        if let Some((transform_key, initial_transform)) = has_reference_frame {
            builder.push_reference_frame(
                transform_key,
                initial_transform,
                node_bounds,
                node.dom_node_id,
            );
        }

        // A positioned box with `z-index: auto` is painted as if it were a
        // stacking context, but is none: no group of its own.
        if !context.positioned_box {
            builder.push_stacking_context(context.z_index, node_bounds);
        }

        // Push opacity/filter effects if the node has them
        let mut pushed_opacity = false;
        let mut pushed_filter = false;
        let mut pushed_backdrop_filter = false;

        if let Some(dom_id) = node.dom_node_id {
            let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            let node_state =
                &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;

            // Opacity (GPU: fast path via compact cache)
            let opacity =
                crate::solver3::getters::get_opacity(self.ctx.styled_dom, dom_id, node_state);

            // ANIMATED opacity binds a key from the animation channel — the
            // exact twin of `has_reference_frame` for transforms: the list
            // carries the key, the value flows per tick through the GPU cache,
            // and an enter/exit fade needs a layer even while the BAKED CSS
            // opacity is 1.0.
            let anim_opacity_key = self.gpu_value_cache.and_then(|cache| {
                cache
                    .anim_opacity_keys
                    .get(&dom_id)
                    .zip(cache.anim_current_opacity_values.get(&dom_id))
                    .map(|(k, _)| *k)
            });
            // A layer without an animation key binds the node's CSS opacity
            // key (`GpuValueCache::synchronize` mints it from the cascade),
            // so an `opacity` tween steps by value alone once its layer
            // exists (`GpuValueCache::refresh_opacity_value_of`).
            let css_opacity_key = || {
                self.gpu_value_cache.and_then(|cache| {
                    cache
                        .opacity_keys
                        .get(&dom_id)
                        .zip(cache.current_opacity_values.get(&dom_id))
                        .map(|(k, _)| *k)
                })
            };
            // `mix-blend-mode`: the node's content is one group put onto
            // what is below it with the blend - the same group an opacity
            // makes, so one push carries both.
            let mix_blend_mode = self
                .ctx
                .styled_dom
                .css_property_cache
                .ptr
                .get_mix_blend_mode(node_data, &dom_id, node_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            if opacity < 1.0
                || anim_opacity_key.is_some()
                || mix_blend_mode != StyleMixBlendMode::Normal
            {
                builder.push_item(DisplayListItem::PushOpacity {
                    bounds: node_bounds.into(),
                    opacity,
                    opacity_key: anim_opacity_key.or_else(css_opacity_key),
                    mix_blend_mode,
                });
                pushed_opacity = true;
            }

            // Filter. `flood()` / `drop-shadow()` may carry a `system:`
            // keyword: the renderers get the theme's colour, never the token.
            // A `flood()` may also carry the currentColor token (an icon
            // following the text colour): that one is THIS node's `color`,
            // which only the node knows.
            if let Some(filter_vec_value) = self
                .ctx
                .styled_dom
                .css_property_cache
                .ptr
                .get_filter(node_data, &dom_id, node_state)
            {
                if let Some(filter_vec) = filter_vec_value.get_property() {
                    let current_color = || {
                        let color = self
                            .ctx
                            .styled_dom
                            .css_property_cache
                            .ptr
                            .get_text_color_or_default(node_data, &dom_id, node_state)
                            .inner;
                        super::getters::system_colors_resolved(self.ctx.styled_dom, color)
                    };
                    let filters: Vec<_> = filter_vec
                        .as_ref()
                        .iter()
                        .map(|f| super::getters::system_colors_resolved(self.ctx.styled_dom, *f))
                        .map(|f| match f {
                            StyleFilter::Flood(c)
                                if azul_css::props::basic::color::is_current_color_token(c) =>
                            {
                                StyleFilter::Flood(current_color())
                            }
                            other => other,
                        })
                        .collect();
                    if !filters.is_empty() {
                        builder.push_item(DisplayListItem::PushFilter {
                            bounds: node_bounds.into(),
                            filters,
                        });
                        pushed_filter = true;
                    }
                }
            }

            // Backdrop filter
            if let Some(backdrop_filter_value) = self
                .ctx
                .styled_dom
                .css_property_cache
                .ptr
                .get_backdrop_filter(node_data, &dom_id, node_state)
            {
                if let Some(filter_vec) = backdrop_filter_value.get_property() {
                    let filters: Vec<_> = filter_vec
                        .as_ref()
                        .iter()
                        .map(|f| super::getters::system_colors_resolved(self.ctx.styled_dom, *f))
                        .collect();
                    if !filters.is_empty() {
                        builder.push_item(DisplayListItem::PushBackdropFilter {
                            bounds: node_bounds.into(),
                            filters,
                        });
                        pushed_backdrop_filter = true;
                    }
                }
            }
        }

        // 0b. Push image mask clip if this node has one.
        // This wraps background, border, and all children so the SVG mask clips everything.
        let did_push_image_mask = self.push_image_mask_clip(builder, context.node_index);

        // +spec:box-model:84b238 - CSS 2.2 E.2 painting order: bg/border, negative z, in-flow, z=0,
        // positive z
        // 1. Paint background and borders for the context's root element.
        // This must be BEFORE push_node_clips so the container background
        // is rendered in parent space (stationary), not scroll space.
        // +spec:overflow:40052b - backgrounds paint at border-box, scrollbars overlay on top
        // (scrollbar-extended background positioning area)
        self.paint_node_background_and_border(builder, context.node_index)?;

        // 1b. For scrollable containers, push the hit-test area BEFORE the scroll frame
        // so the hit-test covers the entire container box (including visible area),
        // not just the scrolled content. This ensures scroll wheel events hit the
        // container regardless of scroll position.
        // +spec:overflow:visibility - visibility:hidden scroll containers must not allow
        // interactive scrolling per CSS 2.2 §11.2
        if !self.is_node_hidden(context.node_index) {
            if let Some(dom_id) = node.dom_node_id {
                let styled_node_state = self.get_styled_node_state(dom_id);
                let overflow_x = get_overflow_x(self.ctx.styled_dom, dom_id, &styled_node_state);
                let overflow_y = get_overflow_y(self.ctx.styled_dom, dom_id, &styled_node_state);
                if overflow_x.is_scroll() || overflow_y.is_scroll() {
                    if let Some(tag_id) = self.tag_id_of(node.dom_node_id) {
                        builder.push_hit_test_area(node_bounds, tag_id);
                    }
                }
            }
        }

        // 2. Push clips and scroll frames AFTER painting background
        // +spec:positioning:ddc554 - overflow clips apply to absolutely positioned descendants
        // when this node is their containing block (stacking contexts painted within clip scope)
        // Which of them a descendant is painted in is its `ScrollChain`: every
        // child context below goes through `paint_child_context`.
        let did_push_clip_or_scroll =
            self.open_node_clips(builder, context.node_index, node);

        // A region paints its flow's content, in its own region.
        if self.region_content(context.node_index).is_some() {
            self.painting_region = Some(context.node_index);
        }

        // +spec:display-contents:434de8 - E.2 painting order: negative z-index, in-flow, z-index
        // 0/auto, positive z-index
        // 3. Paint child stacking contexts with negative z-indices.
        let mut negative_z_children: Vec<_> = context
            .child_contexts
            .iter()
            .filter(|c| c.z_index < 0)
            .collect();
        negative_z_children.sort_by_key(|c| c.z_index);
        for child in negative_z_children {
            self.paint_child_context(builder, child)?;
        }

        // 4. Paint the in-flow descendants of the context root.
        self.paint_in_flow_descendants(builder, context.node_index, &context.in_flow_children)?;

        // +spec:stacking-contexts:9a4eb3 - z-index:auto/0 positioned descendants painted in tree
        // order
        // 5. Paint child stacking contexts with z-index: 0 / auto and the
        // positioned boxes with z-index: auto, in tree order (CSS 2.2 E.2
        // step 8) - a box being dragged last, over everything (W3C), as the
        // in-flow walk paints its dragged children.
        let (dragged, resting): (Vec<&StackingContext>, Vec<&StackingContext>) = context
            .child_contexts
            .iter()
            .filter(|c| c.z_index == 0)
            .partition(|c| self.is_being_dragged(c.node_index));
        for child in resting.into_iter().chain(dragged) {
            self.paint_child_context(builder, child)?;
        }

        // +spec:stacking-contexts:198fa4 - positive z-index stacking contexts painted in z-index
        // order then tree order
        // 6. Paint child stacking contexts with positive z-indices.
        let mut positive_z_children: Vec<_> = context
            .child_contexts
            .iter()
            .filter(|c| c.z_index > 0)
            .collect();

        positive_z_children.sort_by_key(|c| c.z_index);

        for child in positive_z_children {
            self.paint_child_context(builder, child)?;
        }

        // The outlines of the boxes of this context, over all it painted (CSS 2.2 E.2 step 10):
        // those of the boxes inside, each in the clips and scroll frames of its box, here
        // inside the clips of this box; its own comes after they are closed.
        let outlines: Vec<DeferredOutline> = builder.deferred_outlines.split_off(outlines_from);
        for held in outlines.iter().filter(|held| held.node_index != context.node_index) {
            self.paint_deferred_outline(builder, held);
        }

        // After painting the node and all its descendants, pop what it pushed,
        // in the reverse order of the pushes: its clips and scroll frames
        // first (they were opened last, inside its opacity, filter and
        // reference frame). Closed after those, the list nested a clip across
        // the group's end, and the incremental raster - which nests its group
        // state on one stack - closed the wrong group: every later item was
        // painted moved by a transform that had already ended.
        // For VirtualView nodes, emit the placeholder INSIDE the clip (before PopClip)
        // so the virtualized view viewport is clipped to the container.
        if did_push_clip_or_scroll {
            // Emit VirtualViewPlaceholder before popping the clip so it's inside PushClip/PopClip
            if let Some(dom_id) = node.dom_node_id {
                if self.is_virtual_view_node(dom_id) {
                    builder.push_virtual_view_placeholder(
                        dom_id,
                        context.node_index,
                        node_bounds,
                        node_bounds,
                    );
                }
                self.maybe_push_webview(builder, dom_id, context.node_index);
            }
            self.close_node_clips(builder, context.node_index, node);
        } else {
            // Even without clips, emit VirtualViewPlaceholder for VirtualView nodes
            if let Some(dom_id) = node.dom_node_id {
                if self.is_virtual_view_node(dom_id) {
                    builder.push_virtual_view_placeholder(
                        dom_id,
                        context.node_index,
                        node_bounds,
                        node_bounds,
                    );
                }
                self.maybe_push_webview(builder, dom_id, context.node_index);
            }
        }

        for held in outlines.iter().filter(|held| held.node_index == context.node_index) {
            self.paint_deferred_outline(builder, held);
        }

        // Pop image mask clip (before filter/opacity since it was pushed after them)
        if did_push_image_mask {
            builder.pop_image_mask_clip();
        }
        // The stroke follows the geometry, not the fill region - it must be
        // outside the mask the fill was painted through.
        self.paint_svg_stroke(builder, context.node_index);

        // Pop filter/opacity effects (in reverse order of push)
        if pushed_backdrop_filter {
            builder.push_item(DisplayListItem::PopBackdropFilter);
        }
        if pushed_filter {
            builder.push_item(DisplayListItem::PopFilter);
        }
        if pushed_opacity {
            builder.push_item(DisplayListItem::PopOpacity);
        }

        // Pop the stacking context for WebRender
        if !context.positioned_box {
            builder.pop_stacking_context();
        }

        // Pop reference frame if we pushed one
        if has_reference_frame.is_some() {
            builder.pop_reference_frame();
        }

        // End fixed-position tracking (records the item range for paged media replication)
        if is_fixed_position {
            builder.end_fixed_position_element();
        }


        // Paint scrollbars AFTER popping the clip, so they appear on top of content
        // and are not clipped by the scroll frame
        self.paint_scrollbars(builder, context.node_index)?;

        // This context's barrier (pushed before its reference frame).
        self.open_clips.pop();
        self.context_barrier = outer_context_barrier;
        self.painting_region = outer_region;

        Ok(())
    }

    /// Paints a child stacking context inside the clip and scroll frames its
    /// [`ScrollChain`] names.
    ///
    /// A stacking context is painted with its parent CONTEXT's children,
    /// after everything in flow - by which time the frames of the boxes
    /// between the two contexts that are not contexts themselves (a plain
    /// `overflow: auto` list around a translucent item) have long been
    /// closed. It sits in their content all the same, scrolled and clipped
    /// with it: the hit tester always said so. This reopens them around it.
    ///
    /// [`ScrollChain`]: crate::solver3::scroll_chain::ScrollChain
    fn paint_child_context(
        &mut self,
        builder: &mut DisplayListBuilder,
        child: &StackingContext,
    ) -> Result<()> {
        let detour = self.enter_scroll_chain(builder, child.node_index);
        let painted = self.generate_for_stacking_context(builder, child);
        self.leave_scroll_chain(builder, detour);
        painted
    }

    /// [`Self::push_node_clips`], remembered in [`Self::open_clips`]: a box
    /// whose clips are a [`ScrollChainLink`] as the box that owns them, any
    /// other push (a clip-path on a box that does not clip its overflow) as
    /// a barrier.
    ///
    /// [`ScrollChainLink`]: crate::solver3::scroll_chain::ScrollChainLink
    fn open_node_clips(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
        node: &LayoutNodeHot,
    ) -> bool {
        let pushed = self.push_node_clips(builder, node_index, node);
        if pushed {
            let is_link = crate::solver3::scroll_chain::chain_link(
                self.positioned_tree.tree,
                self.ctx.styled_dom,
                self.scroll_ids,
                LayoutNodeId::new(node_index),
            )
            .is_some();
            self.open_clips.push(if is_link {
                OpenClip::Owner(node_index)
            } else {
                OpenClip::Barrier
            });
        }
        pushed
    }

    /// Closes what [`Self::open_node_clips`] opened.
    fn close_node_clips(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
        node: &LayoutNodeHot,
    ) {
        self.pop_node_clips(builder, node_index, node);
        self.open_clips.pop();
    }

    /// Makes the clip and scroll frames open at this point of the walk the
    /// ones the box at `node_index` is painted in - its box's
    /// [`ScrollChain`] - before the box is painted: closes the open ones it
    /// is not inside, opens the ones it is inside but that are not open
    /// here. [`Self::leave_scroll_chain`] restores what was open.
    ///
    /// Only what was opened since the last [`OpenClip::Barrier`] can be
    /// closed; the chain rule stops at the same boxes (see
    /// `scroll_chain::box_anchor`), so what it names below one is already
    /// open. A frame reopened here repeats its `PushScrollFrame`, scroll id
    /// and all: every renderer applies an id's offset to each frame that
    /// carries it (the CPU compositor paints such a split frame in place).
    ///
    /// [`ScrollChain`]: crate::solver3::scroll_chain::ScrollChain
    fn enter_scroll_chain(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
    ) -> ChainDetour {
        let movable_from = self
            .open_clips
            .iter()
            .rposition(|entry| *entry == OpenClip::Barrier)
            .map_or(0, |i| i + 1);
        let owner = |entry: &OpenClip| match entry {
            OpenClip::Owner(index) => Some(*index),
            OpenClip::Barrier => None,
        };
        // The three lists this compares - the owners below the barrier,
        // the owners above it, the links of the chain that are not below
        // it - are read where they lie. They used to be copied into a
        // `Vec` each, for every positioned box (a label layer inside one
        // clipping box: an allocation or two per label), and a box that
        // needs no detour, the usual case, now allocates nothing: the two
        // lists below stay empty.
        let chain = self.box_chain_links(node_index);
        let links: &[usize] = chain
            .and_then(|key| self.box_chains.get(&key))
            .map_or(&[][..], Vec::as_slice);
        let (fixed, movable) = self.open_clips.split_at(movable_from);
        let mut open = movable.iter().filter_map(owner);
        let mut wanted = links
            .iter()
            .copied()
            .filter(|index| !fixed.contains(&OpenClip::Owner(*index)));
        // Past their common start, what is open is closed and what is
        // wanted is opened.
        let mut closed: Vec<usize> = Vec::new();
        let mut to_open: Vec<usize> = Vec::new();
        loop {
            match (open.next(), wanted.next()) {
                (Some(a), Some(b)) if a == b => {}
                (a, b) => {
                    closed.extend(a);
                    closed.extend(open);
                    to_open.extend(b);
                    to_open.extend(wanted);
                    break;
                }
            }
        }

        for &index in closed.iter().rev() {
            self.close_owner(builder, index);
        }
        let mut opened = Vec::new();
        for &index in &to_open {
            if self.reopen_owner(builder, index) {
                opened.push(index);
            }
        }
        ChainDetour { closed, opened }
    }

    /// Undoes [`Self::enter_scroll_chain`].
    fn leave_scroll_chain(&mut self, builder: &mut DisplayListBuilder, detour: ChainDetour) {
        for &index in detour.opened.iter().rev() {
            self.close_owner(builder, index);
        }
        for &index in &detour.closed {
            self.reopen_owner(builder, index);
        }
    }

    /// Pops the clips of the owner on top of [`Self::open_clips`].
    fn close_owner(&mut self, builder: &mut DisplayListBuilder, index: usize) {
        if let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(index)) {
            self.pop_node_clips(builder, index, node);
        }
        self.open_clips.pop();
    }

    /// Pushes the clips of an owner again, where the walk is now.
    fn reopen_owner(&mut self, builder: &mut DisplayListBuilder, index: usize) -> bool {
        let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(index)) else {
            return false;
        };
        let pushed = self.push_node_clips(builder, index, node);
        if pushed {
            self.open_clips.push(OpenClip::Owner(index));
        }
        pushed
    }

    /// Paints the content and non-stacking-context children.
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive:
                                                                   // single-purpose
                                                                   // layout/render/parse routine
                                                                   // (one branch per case)
    fn paint_in_flow_descendants(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
        children_indices: &[usize],
    ) -> Result<()> {
        // NOTE: We do NOT paint the node's background here - that was already done by
        // generate_for_stacking_context! Only paint selection, cursor, and content for the
        // current node

        // A paragraph broken across regions paints its selection and caret
        // (from its whole layout) with its first part only.
        let paints_its_selection = self.paints_its_selection_here(node_index);

        // 2. Selection highlights go UNDER the content...
        if paints_its_selection {
            builder.set_current_layout(Some((node_index, EmitPhase::Selection)));
            let painted = self.paint_selections(builder, node_index);
            builder.set_current_layout(None);
            painted?;
        }

        // 3. Paint the node's own content (text, images, hit-test areas).
        self.paint_node_content(builder, node_index)?;

        // 4. ...and the caret goes OVER it. Emitted before the text, the
        // caret was erased wherever an LCD glyph tile (an opaque pre-blended
        // copy, glyph box + FIR pad) landed on it - the caret segment inside
        // the last typed glyph's box vanished (2026-08-31).
        if paints_its_selection {
            self.paint_cursor(builder, node_index)?;
        }

        // +spec:display-property:86a3de - inline-level boxes painted in document order; z-index
        // does not apply +spec:floats:b8c494 - E.2 painting order: non-positioned floats
        // painted after block-level descendants, in tree order
        // 4. Recursively paint the in-flow children in correct CSS painting order:
        //    - First: Non-float, non-dragging block-level children
        //    - Then: Float, non-dragging children (so they appear on top)
        //    - Finally: Dragging children (so they appear on top of everything per W3C spec)

        // Separate children into floats, non-floats, and dragging.
        // Skip children that establish stacking contexts - those are painted
        // separately via generate_for_stacking_context with proper z-ordering.
        let mut non_float_children = Vec::new();
        let mut float_children = Vec::new();
        let mut dragging_children = Vec::new();

        for &child_index in children_indices {
            // Skip stacking context children and positioned boxes - they're
            // painted by the stacking context tree traversal (CSS 2.2 E.2
            // step 8), not by the in-flow descendant path. In a region, so
            // is every box it holds nothing of.
            if self.establishes_stacking_context(child_index)
                || self.paints_as_positioned_box(child_index)
                || matches!(self.region_part(child_index), RegionPart::Absent)
            {
                continue;
            }
            let child_node = self
                .positioned_tree
                .tree
                .get(LayoutNodeId::new(child_index))
                .ok_or(LayoutError::InvalidTree)?;

            // Check if this child is being dragged (paint last for z-order)
            if self.is_being_dragged(child_index) {
                dragging_children.push(child_index);
                continue;
            }

            // Check if this child is a float
            let is_float = if let Some(dom_id) = child_node.dom_node_id {
                use crate::solver3::getters::get_float;
                let styled_node_state = self.get_styled_node_state(dom_id);
                let float_value = get_float(self.ctx.styled_dom, dom_id, &styled_node_state);
                !matches!(
                    float_value.unwrap_or_default(),
                    azul_css::props::layout::LayoutFloat::None
                )
            } else {
                false
            };

            if is_float {
                float_children.push(child_index);
            } else {
                non_float_children.push(child_index);
            }
        }

        // Non-floats first, then the floats over them, then the children being
        // dragged, over everything (W3C). The three groups are painted alike.
        // +spec:positioning:1bcbb5 - floats rendered in front of non-positioned in-flow blocks, but
        // behind in-flow inlines
        for child_index in non_float_children
            .into_iter()
            .chain(float_children)
            .chain(dragging_children)
        {
            // A box a region holds whole is painted as any box is.
            let region = self.painting_region;
            if matches!(self.region_part(child_index), RegionPart::Whole) {
                self.painting_region = None;
            }
            let painted = self.paint_in_flow_child(builder, child_index);
            self.painting_region = region;
            painted?;
        }

        Ok(())
    }

    /// Paints one in-flow (non-stacking-context) child of
    /// [`Self::paint_in_flow_descendants`] and everything under it: its
    /// reference frame and image mask, its background and border (in the
    /// PARENT's space, so a scroll container's background stays put), the
    /// clip and scroll frames it pushes for its own content, its descendants
    /// inside them, and its scrollbars on top once they are closed.
    fn paint_in_flow_child(
        &mut self,
        builder: &mut DisplayListBuilder,
        child_index: usize,
    ) -> Result<()> {
        let child_node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(child_index))
            .ok_or(LayoutError::InvalidTree)?;

        // An absolutely positioned child is painted in the frames of its
        // CONTAINING BLOCK's content, not its parent's: the clip and scroll
        // frames of the boxes in between - the parent's own, when it is not
        // positioned - are closed around it (`scroll_chain::box_anchor`). A
        // child in flow sits in its parent's content, which is what is open.
        let detour = matches!(
            get_position_type(self.ctx.styled_dom, child_node.dom_node_id),
            LayoutPosition::Absolute | LayoutPosition::Fixed
        )
        .then(|| self.enter_scroll_chain(builder, child_index));

        // Check if this child has a GPU transform (CSS transform or drag)
        let child_size = child_node.used_size.unwrap_or(LogicalSize {
            width: 0.0,
            height: 0.0,
        });
        let child_ref_frame = child_node.dom_node_id.and_then(|dom_id| {
            self.gpu_value_cache.and_then(|cache| {
                cache.reference_frame_at(
                    self.ctx.styled_dom,
                    dom_id,
                    (child_size.width, child_size.height),
                )
            })
        });

        // Push reference frame if child has a transform
        if let Some((transform_key, initial_transform)) = child_ref_frame {
            let child_pos = self
                .positioned_tree
                .calculated_positions
                .get(child_index)
                .copied()
                .unwrap_or_default();
            let child_bounds = LogicalRect {
                origin: child_pos,
                size: child_size,
            };
            builder.set_current_node(child_node.dom_node_id);
            builder.push_reference_frame(
                transform_key,
                initial_transform,
                child_bounds,
                child_node.dom_node_id,
            );
            self.open_clips.push(OpenClip::Barrier);
        }

        // Push image mask clip if this child has one (wraps background + children)
        let did_push_child_image_mask = self.push_image_mask_clip(builder, child_index);
        if did_push_child_image_mask {
            self.open_clips.push(OpenClip::Barrier);
        }

        // IMPORTANT: Paint background and border BEFORE pushing clips!
        // This ensures the container's background is in parent space (stationary),
        // not in scroll space. Same logic as generate_for_stacking_context.
        self.paint_node_background_and_border(builder, child_index)?;

        // Push clips and scroll frames AFTER painting background
        let did_push_clip = self.open_node_clips(builder, child_index, child_node);

        // Paint descendants inside the clip/scroll frame
        self.paint_in_flow_descendants(
            builder,
            child_index,
            self.positioned_tree.tree.children(child_index),
        )?;

        // For VirtualView children: emit placeholder INSIDE the clip
        if let Some(dom_id) = child_node.dom_node_id {
            if self.is_virtual_view_node(dom_id) {
                let child_bounds = self.get_paint_rect(child_index).unwrap_or_default();
                builder.push_virtual_view_placeholder(dom_id, child_index, child_bounds, child_bounds);
            }
            // ... and a web view's reserved rect, at the same place.
            self.maybe_push_webview(builder, dom_id, child_index);
        }

        // Pop the child's clips.
        if did_push_clip {
            self.close_node_clips(builder, child_index, child_node);
        }

        // Pop image mask clip
        if did_push_child_image_mask {
            builder.pop_image_mask_clip();
            self.open_clips.pop();
        }
        // The stroke follows the geometry, not the fill region - it must
        // be outside the mask the fill was painted through.
        self.paint_svg_stroke(builder, child_index);

        // Paint scrollbars AFTER popping clips so they appear on top of content
        self.paint_scrollbars(builder, child_index)?;

        // Pop reference frame if we pushed one
        if child_ref_frame.is_some() {
            builder.pop_reference_frame();
            self.open_clips.pop();
        }

        if let Some(detour) = detour {
            self.leave_scroll_chain(builder, detour);
        }

        Ok(())
    }

    /// Returns true if the given DOM node is a `VirtualView` node.
    fn is_virtual_view_node(&self, dom_id: NodeId) -> bool {
        let node_data_container = self.ctx.styled_dom.node_data.as_container();
        node_data_container
            .get(dom_id)
            .is_some_and(|nd| matches!(nd.get_node_type(), NodeType::VirtualView))
    }

    /// Reserve a `<webview>`'s CONTENT box (`DisplayListItem::WebView`) -
    /// where its native view goes, inside its border and padding as an
    /// iframe's page is. Emitted where a view placeholder is, inside the
    /// node's own clips, so every enclosing clip and scroll frame applies to
    /// it. A web view that is not painted (`visibility: hidden`) reserves
    /// nothing, which hides its native view. Nothing for any other node.
    fn maybe_push_webview(
        &self,
        builder: &mut DisplayListBuilder,
        dom_id: NodeId,
        node_index: usize,
    ) {
        let is_webview = self
            .ctx
            .styled_dom
            .node_data
            .as_container()
            .get(dom_id)
            .is_some_and(|nd| matches!(nd.get_node_type(), NodeType::WebView(_)));
        if !is_webview || self.is_node_hidden(node_index) {
            return;
        }
        let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(node_index)) else {
            return;
        };
        let Some(paint_rect) = self.get_paint_rect(node_index) else {
            return;
        };
        let bp = node.box_props.unpack();
        let content_box = BorderBoxRect(paint_rect)
            .to_content_box(&bp.padding, &bp.border)
            .rect();
        // A composited backend's last frame of the page (the content
        // overlay: `LayoutWindow::set_webview_frame`); a native view has none.
        let frame = self.ctx.resolved_content().image_for_paint(dom_id);
        builder.push_webview(dom_id, node_index, content_box, frame);
    }

    /// Paints a `wavy` decoration line as a stroked wave from `x_range.0` to `x_range.1` around
    /// the height `centre_y`, `thickness` thick: a polyline with a wave a thickness high either
    /// way and four thicknesses long, round at its ends and corners. The renderers that stroke
    /// a path (the CPU rasteriser, the PDF writer) draw it as it is and the GPU one through the
    /// mask this makes. `false` when the build has no rasteriser for that mask or the line is
    /// not worth a wave: the caller draws a solid line.
    fn push_wavy_decoration(
        &self,
        builder: &mut DisplayListBuilder,
        x_range: (f32, f32),
        centre_y: f32,
        thickness: f32,
        color: ColorU,
    ) -> bool {
        use azul_core::svg::{
            SvgLine, SvgLineCap, SvgLineJoin, SvgMultiPolygon, SvgPath, SvgPathElement,
            SvgPathElementVec, SvgPathVec,
        };
        use azul_css::props::basic::SvgPoint;

        let (start_x, end_x) = x_range;
        let amplitude = thickness;
        let wavelength = 4.0 * thickness;
        let length = end_x - start_x;
        // eight points to a wave
        let step = wavelength / 8.0;
        if !(thickness > 0.0 && step.is_finite() && length > 0.0)
            || (length / step).ceil() > MAX_DECORATION_PIECES
        {
            return false;
        }
        let point_at = |x: f32| SvgPoint {
            x,
            y: amplitude.mul_add(
                (core::f32::consts::TAU * (x - start_x) / wavelength).sin(),
                centre_y,
            ),
        };
        let mut points: Vec<SvgPoint> = core::iter::successors(Some(start_x), |x| Some(x + step))
            .take_while(|x| *x < end_x)
            .map(point_at)
            .collect();
        points.push(point_at(end_x));
        let items: Vec<SvgPathElement> = points
            .windows(2)
            .map(|pair| {
                SvgPathElement::Line(SvgLine {
                    start: pair[0],
                    end: pair[1],
                })
            })
            .collect();
        let path = SvgMultiPolygon {
            rings: SvgPathVec::from_vec(vec![SvgPath {
                items: SvgPathElementVec::from_vec(items),
            }]),
        };
        // the stroke reaches a thickness past the wave's ends and crests
        let bounds = LogicalRect::new(
            LogicalPosition::new(start_x - thickness, centre_y - amplitude - thickness),
            LogicalSize::new(thickness.mul_add(2.0, length), 2.0 * (amplitude + thickness)),
        );
        let outline = StrokeOutline {
            cap: SvgLineCap::Round,
            join: SvgLineJoin::Round,
            ..StrokeOutline::default()
        };
        #[cfg(feature = "cpurender")]
        let mask = self.ctx.pass_memo.svg_masks.borrow_mut().get_or_rasterise(
            crate::solver3::svg_masks::MaskKind::Stroke,
            &path,
            &bounds,
            None,
            thickness,
            outline.memo_hash(),
            || rasterize_svg_stroke_to_r8(&path, &bounds, None, thickness, &outline),
        );
        #[cfg(not(feature = "cpurender"))]
        let mask: Option<ImageRef> = None;
        let Some(mask) = mask else {
            return false;
        };
        builder.push_item(DisplayListItem::StrokedPath {
            bounds: bounds.into(),
            path,
            view_box: None,
            color,
            width: thickness,
            outline,
            mask: Some(mask),
        });
        true
    }

    /// Checks if a node has an image mask clip and pushes `PushImageMaskClip` if so.
    /// Returns true if a clip was pushed (caller must pop it).
    /// Paint this node's SVG stroke, if it has one.
    ///
    /// Called AFTER the node's own image-mask clip is popped, and that is the
    /// whole point: the mask is the shape's FILL region, and in SVG (and in
    /// PDF) a stroke is not clipped by the fill. An open path - a line, an
    /// arc, a chevron - encloses no area at all, so its fill mask is empty and
    /// a stroke drawn inside it disappears completely. That is exactly how a
    /// 4px rule rendered as nothing.
    fn paint_svg_stroke(&self, builder: &mut DisplayListBuilder, node_index: usize) {
        let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(node_index)) else {
            return;
        };
        let Some(dom_id) = node.dom_node_id else {
            return;
        };
        let styled_node_state = self.get_styled_node_state(dom_id);
        let border_info = get_border_info(self.ctx.styled_dom, dom_id, &styled_node_state);
        let Some((path, color, width)) = self.svg_stroke_for(dom_id, &border_info) else {
            return;
        };
        let outline = StrokeOutline::of(self.ctx.styled_dom, dom_id);
        // Its user space mapped into its `<svg>`'s: the path and the width.
        let user = self.svg_user_transform(dom_id);
        let (path, width, outline) = if user.is_identity() {
            (path, width, outline)
        } else {
            #[allow(clippy::cast_possible_truncation)] // a stroke width in user units
            let scale = user.length_scale() as f32;
            (path.transformed(&user), width * scale, outline.scaled(scale))
        };
        let Some(paint_rect) = self.get_paint_rect(node_index) else {
            return;
        };
        let view_box = self.enclosing_view_box(dom_id);
        #[cfg(feature = "cpurender")]
        let mask = self.ctx.pass_memo.svg_masks.borrow_mut().get_or_rasterise(
            crate::solver3::svg_masks::MaskKind::Stroke,
            &path,
            &paint_rect,
            view_box,
            width,
            outline.memo_hash(),
            || rasterize_svg_stroke_to_r8(&path, &paint_rect, view_box, width, &outline),
        );
        #[cfg(not(feature = "cpurender"))]
        let mask = None;
        builder.push_item(DisplayListItem::StrokedPath {
            bounds: paint_rect.into(),
            path,
            view_box,
            color,
            width,
            outline,
            mask,
        });
    }

    /// This node's STROKE, if it has geometry and a border to stroke it with.
    ///
    /// `stroke`/`stroke-width` are accepted spellings of
    /// `border-color`/`border-width`, so they arrive through the ordinary
    /// cascade and land in `border_info` - one width and one colour are read
    /// back out here (SVG has a single stroke, not four sides; the top slot is
    /// the one the shorthand fills).
    fn svg_stroke_for(
        &self,
        dom_id: NodeId,
        border_info: &BorderInfo,
    ) -> Option<(azul_core::svg::SvgMultiPolygon, ColorU, f32)> {
        let node_data = self.ctx.styled_dom.node_data.as_container();
        let azul_core::dom::SvgNodeData::Path(path) = node_data.get(dom_id)?.get_svg_data()? else {
            return None;
        };
        // `stroke-width` is 1 (a user unit) unless declared (SVG 2 s13.5.1).
        let width = border_info
            .widths
            .top
            .and_then(CssPropertyValue::get_property_owned)
            .map_or(1.0, |w| w.inner.to_pixels_internal(0.0, 16.0, 16.0));
        if !width.is_finite() || width <= 0.0 {
            return None;
        }
        let color = border_info
            .colors
            .top
            .and_then(CssPropertyValue::get_property_owned)
            .map(|c| c.inner)?;
        if color.a == 0 {
            return None;
        }
        Some((path.clone(), color, width))
    }

    /// The `viewBox` of the nearest `<svg>` ancestor of `node` (itself
    /// included), as `(min_x, min_y, width, height)`.
    ///
    /// An SVG shape's geometry is in its `<svg>`'s USER SPACE, and the element
    /// it paints into is sized in CSS px; this is the only place that knows
    /// both. Bounded by the tree depth, and `None` for a clip-path on an
    /// ordinary element - which has no user space and whose geometry is
    /// already window-logical.
    fn enclosing_view_box(&self, node: NodeId) -> Option<(f32, f32, f32, f32)> {
        let svg = super::svg::svg_ancestor(self.ctx.styled_dom, node)?;
        super::svg::view_box_of(self.ctx.styled_dom, svg)
    }

    /// The `transform`s between `node` and its `<svg>` composed
    /// ([`super::svg::user_transform`]).
    fn svg_user_transform(&self, node: NodeId) -> azul_core::svg::SvgAffine {
        super::svg::user_transform(self.ctx.styled_dom, node)
    }

    fn push_image_mask_clip(&self, builder: &mut DisplayListBuilder, node_index: usize) -> bool {
        let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(node_index)) else {
            return false;
        };
        let Some(dom_id) = node.dom_node_id else {
            return false;
        };
        let node_data_container = self.ctx.styled_dom.node_data.as_container();
        let Some(node_data) = node_data_container.get(dom_id) else {
            return false;
        };
        match node_data.get_svg_data() {
            Some(azul_core::dom::SvgNodeData::ImageClipMask(clip_mask)) => {
                let paint_rect = self.get_paint_rect(node_index).unwrap_or_default();
                // Convert mask rect from element-local to window-logical coordinates
                let mask_rect = LogicalRect {
                    origin: LogicalPosition {
                        x: paint_rect.origin.x + clip_mask.rect.origin.x,
                        y: paint_rect.origin.y + clip_mask.rect.origin.y,
                    },
                    size: clip_mask.rect.size,
                };
                // `repeat` tiles the mask across the element. No backend has a
                // repeating image mask - WebRender's `ImageMask` is one image
                // in one rect - so the tiling is resolved HERE, into a single
                // non-repeating mask that covers the paint rect. Every backend
                // then needs no notion of repeat at all.
                let (image, mask_rect) = if clip_mask.repeat { tile_mask(&clip_mask.image, mask_rect, paint_rect)
                .unwrap_or_else(|| (clip_mask.image.clone(), mask_rect)) } else { (clip_mask.image.clone(), mask_rect) };
                builder.push_image_mask_clip(paint_rect, Some(image), mask_rect, None);
                true
            }
            #[cfg(feature = "cpurender")]
            Some(azul_core::dom::SvgNodeData::Path(svg_clip)) => {
                let paint_rect = self.get_paint_rect(node_index).unwrap_or_default();
                // The coordinate system the geometry was authored in: the
                // nearest `<svg>` ancestor's viewBox. Without it a shape drawn
                // at 16 units paints a sixteenth of a 256px slot.
                let view_box = self.enclosing_view_box(dom_id);
                // ... reached through the `transform`s of the shape and its
                // groups.
                let user = self.svg_user_transform(dom_id);
                let transformed;
                let svg_clip = if user.is_identity() {
                    svg_clip
                } else {
                    transformed = svg_clip.transformed(&user);
                    &transformed
                };
                // `fill-rule`, kept on the node (SVG's default is non-zero).
                let even_odd = node_data
                    .layout_attribute(azul_core::layout_inputs::LayoutAttribute::SvgFillRule)
                    .is_some_and(|rule| rule.as_str().trim() == "evenodd");
                self.ctx.pass_memo.svg_masks.borrow_mut().get_or_rasterise(
                    if even_odd {
                        crate::solver3::svg_masks::MaskKind::ClipEvenOdd
                    } else {
                        crate::solver3::svg_masks::MaskKind::Clip
                    },
                    svg_clip,
                    &paint_rect,
                    view_box,
                    0.0,
                    0,
                    || rasterize_svg_clip_to_r8(svg_clip, &paint_rect, view_box, even_odd),
                )
                .is_some_and(|mask_image| {
                    builder.push_image_mask_clip(
                        paint_rect,
                        Some(mask_image),
                        paint_rect,
                        Some(MaskGeometry {
                            path: svg_clip.clone(),
                            view_box,
                            even_odd,
                        }),
                    );
                    true
                })
            }
            #[cfg(not(feature = "cpurender"))]
            Some(azul_core::dom::SvgNodeData::Path(svg_clip)) => {
                // No rasteriser in this build, so there is no mask image. The
                // clip is still emitted, with its geometry: a renderer that
                // clips to a path (PDF) draws the shape; one that needs the
                // image paints unclipped, as before.
                let paint_rect = self.get_paint_rect(node_index).unwrap_or_default();
                let view_box = self.enclosing_view_box(dom_id);
                let user = self.svg_user_transform(dom_id);
                let path = if user.is_identity() {
                    svg_clip.clone()
                } else {
                    svg_clip.transformed(&user)
                };
                let even_odd = node_data
                    .layout_attribute(azul_core::layout_inputs::LayoutAttribute::SvgFillRule)
                    .is_some_and(|rule| rule.as_str().trim() == "evenodd");
                builder.push_image_mask_clip(
                    paint_rect,
                    None,
                    paint_rect,
                    Some(MaskGeometry {
                        path,
                        view_box,
                        even_odd,
                    }),
                );
                true
            }
            // Other SvgNodeData variants (shapes, gradients, etc.) don't produce clip masks
            Some(_) => false,
            None => false,
        }
    }

    // +spec:overflow:531bd2 - ancestor clips accumulate via push_clip/pop_clip stack (cumulative
    // intersection) +spec:overflow:8098ec - overflow clipping/scrolling; abs-pos elements with
    // containing block outside scroller are not scrolled
    /// Checks if a node requires clipping or scrolling and pushes the appropriate commands.
    /// Returns true if any command was pushed.
    ///
    /// // +spec:containing-block:62aa5c - overflow clipping applies to all content except
    /// // descendants whose containing block is the viewport or an ancestor of this element
    /// // (i.e. absolutely positioned elements that escape the overflow container).
    /// // TODO: exempt abs-pos descendants whose containing block is an ancestor of this node.
    ///
    /// For `VirtualView` nodes with `overflow: scroll/auto`, we intentionally skip
    /// `PushScrollFrame` / `PopScrollFrame`. `VirtualView` scroll state is managed by
    /// `ScrollManager`, not `WebRender`'s APZ. Instead we emit only a `PushClip`
    /// and later an `VirtualViewPlaceholder` (see `generate_for_stacking_context`).
    #[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
    fn push_node_clips(
        &self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
        node: &LayoutNodeHot,
    ) -> bool {
        let Some(dom_id) = node.dom_node_id else {
            return false;
        };

        let styled_node_state = self.get_styled_node_state(dom_id);

        // +spec:overflow:833078 - the getters answer the COMPUTED values (visible/clip
        // resolved to auto/hidden per CSS Overflow 3 §3.1)
        let overflow_x = get_overflow_x(self.ctx.styled_dom, dom_id, &styled_node_state);
        let overflow_y = get_overflow_y(self.ctx.styled_dom, dom_id, &styled_node_state);

        let paint_rect = self.get_paint_rect(node_index).unwrap_or_default();
        let element_size = PhysicalSizeImport {
            width: paint_rect.size.width,
            height: paint_rect.size.height,
        };
        let border_radius = get_border_radius(
            self.ctx.styled_dom,
            dom_id,
            &styled_node_state,
            element_size,
            self.ctx.viewport_size,
        );

        // +spec:positioning:9c261b - clip-path (modern replacement for legacy 'clip' property)
        // The legacy CSS 2.2 'clip' property applied only to absolutely positioned elements;
        // clip-path supersedes it and applies to all elements per CSS Masking Level 1.
        // If present, push a clip region derived from the clip-path shape.
        // This is evaluated before overflow clips; both can be active simultaneously.
        let has_clip_path =
            super::getters::get_clip_path(self.ctx.styled_dom, dom_id, &styled_node_state)
                .is_some_and(|clip_path| {
                    if let Some((clip_rect, radius)) = resolve_clip_path(&clip_path, paint_rect) {
                        let br = if radius > 0.0 {
                            BorderRadius {
                                top_left: radius,
                                top_right: radius,
                                bottom_left: radius,
                                bottom_right: radius,
                            }
                        } else {
                            BorderRadius::default()
                        };
                        builder.push_clip(clip_rect, br);
                        true
                    } else {
                        false
                    }
                });

        // +spec:overflow:6890f2 - text-overflow: clip inline content at end line box edge when
        // overflow != visible +spec:overflow:77d7ce - clipping region defines visible
        // portion of border box; default is not clipped
        let needs_clip = overflow_x.is_clipped() || overflow_y.is_clipped();

        // THE VIEWPORT'S FRAME, when this is the root element and the viewport
        // scrolls it - see `viewport_scroll_frame`. Pushed LAST, innermost,
        // after whatever the root's own overflow pushes.
        let viewport_frame = self.viewport_scroll_frame(
            node_index,
            dom_id,
            overflow_x.is_scroll_container() || overflow_y.is_scroll_container(),
        );

        if !needs_clip {
            if let Some((clip, content_size, scroll_id)) = viewport_frame {
                builder.push_scroll_frame(clip, content_size, scroll_id);
                return true;
            }
            return has_clip_path;
        }

        // +spec:overflow:c52f2a - clipping region is rounded to element's border-radius
        // +spec:overflow:913b23 - when both axes are clip, region is rounded per
        // overflow-clip-margin +spec:overflow:449d69 - when one axis is clip and the other
        // is visible, clipping region is not rounded +spec:overflow:449d69 - when one axis
        // is clip and the other is visible, clipping region is not rounded
        let ox_clip =
            overflow_x.is_clipped() && !overflow_x.is_scroll() && !overflow_x.is_auto_overflow();
        let oy_clip =
            overflow_y.is_clipped() && !overflow_y.is_scroll() && !overflow_y.is_auto_overflow();
        let ox_visible = !overflow_x.is_clipped();
        let oy_visible = !overflow_y.is_clipped();
        let border_radius = if (ox_clip && oy_visible) || (oy_clip && ox_visible) {
            BorderRadius::default()
        } else {
            border_radius
        };

        let paint_rect = self.get_paint_rect(node_index).unwrap_or_default();

        let bp = node.box_props.unpack();
        let border = &bp.border;

        // Get scrollbar info to adjust clip rect for content area
        let scrollbar_info = self
            .positioned_tree
            .tree
            .warm(LayoutNodeId::new(node_index))
            .and_then(|w| w.scrollbar_info)
            .unwrap_or_default();

        // +spec:overflow:13cacb - clip rect clamped to 0 so zero-size clips hide all pixels
        // +spec:overflow:9207bc - clip rect computed from border-box edges (analogous to CSS 2.2
        // clip: rect() offsets) +spec:overflow:3d5b53 - overflow clips to padding edge,
        // scroll mechanism for scroll/auto The clip rect for content should exclude the
        // scrollbar area Scrollbars are drawn inside the border-box, on the right/bottom
        // edges +spec:overflow:a825a6 - TODO: abs-pos elements with containing block
        // outside this element should not be clipped (currently all DOM children are
        // clipped)
        let mut clip_rect = LogicalRect {
            origin: LogicalPosition {
                x: paint_rect.origin.x + border.left,
                y: paint_rect.origin.y + border.top,
            },
            size: LogicalSize {
                // Reduce width/height by scrollbar dimensions so content doesn't overlap scrollbar
                width: (paint_rect.size.width
                    - border.left
                    - border.right
                    - scrollbar_info.scrollbar_width)
                    .max(0.0),
                height: (paint_rect.size.height
                    - border.top
                    - border.bottom
                    - scrollbar_info.scrollbar_height)
                    .max(0.0),
            },
        };

        // +spec:overflow:342f47 - overflow-clip-margin expands clip edge for overflow:clip only
        // Per CSS Overflow 3 §3.2: overflow-clip-margin has no effect on overflow:hidden
        // or overflow:scroll. It only expands the overflow clip edge when overflow:clip is used.
        apply_overflow_clip_margin(
            &mut clip_rect,
            &overflow_x,
            &overflow_y,
            self.ctx.styled_dom,
            dom_id,
            &styled_node_state,
        );

        // +spec:overflow:484889 - clip content in unreachable scrollable overflow region
        // +spec:overflow:917dae - scrollable overflow rect is a rectangle in box's own coordinate
        // system Every clipped node pushes a clip (scrollable, hidden, or clip alike).
        builder.push_clip(clip_rect, border_radius);
        // Scroll containers ALSO push a scroll frame: WebRender's APZ manages
        // the offset via define_scroll_frame, CPU renderers translate children
        // by scroll_offset. Every box with a scroll id gets one - an
        // `overflow: hidden` box a program can scroll included: while only
        // `scroll | auto` were framed here, the hit tester and the scroll
        // manager added a hidden box's offset back and the raster painted its
        // content unscrolled. VirtualView scroll state is instead managed by
        // ScrollManager and passed to the callback as scroll_offset, with the
        // VirtualViewPlaceholder emitted after pop_node_clips in
        // generate_for_stacking_context — so VirtualView nodes get only the
        // clip. See `opens_own_scroll_frame`.
        if self.opens_own_scroll_frame(node_index, dom_id, overflow_x, overflow_y) {
            let scroll_id = self
                .scroll_ids
                .get(&LayoutNodeId::new(node_index))
                .copied()
                .unwrap_or(0);
            let content_size = get_scroll_content_size(
                node,
                self.positioned_tree
                    .tree
                    .warm(LayoutNodeId::new(node_index)),
                self.ctx.settings().dense_text == crate::settings::DenseTextMode::Verify,
            );
            builder.push_scroll_frame(clip_rect, content_size, scroll_id);
        }
        // A root that clips an axis of its own (`overflow: clip`) still
        // scrolls the viewport, inside that clip.
        if let Some((clip, content_size, scroll_id)) = viewport_frame {
            builder.push_scroll_frame(clip, content_size, scroll_id);
        }

        true
    }

    /// The VIEWPORT's scroll frame `(clip, content size, scroll id)`, when
    /// `node_index` is the root element and the viewport scrolls it: the root
    /// got a scroll id for it (`LayoutWindow::compute_scroll_ids`, through
    /// [`crate::solver3::scrollbar::is_viewport_scroll_frame`]), and its own
    /// overflow is no scroll container that brings a frame of its own.
    ///
    /// It wraps the root's content like any scroll container's frame - after
    /// the root's own background and border, which stay put the way every
    /// scroll container's do - so both renderers move the page by the offset
    /// they move every frame by: the CPU raster subtracts it, `WebRender`
    /// scrolls the frame's spatial node (`wr_translate2::scroll_all_nodes`),
    /// and the hit tester adds it back along the same chain. The viewport's
    /// bar is painted after the frame closes, so it stays where it is.
    ///
    /// The clip is the whole WINDOW (`LayoutContext::canvas_rect`), not the
    /// root's box, and no `PushClip` goes with it: a `visible` root clips
    /// nothing, so its viewport must not either. The content size is the
    /// extent registration publishes (`LayoutTree::scroll_extent`).
    fn viewport_scroll_frame(
        &self,
        node_index: usize,
        dom_id: NodeId,
        own_scroll_container: bool,
    ) -> Option<(LogicalRect, LogicalSize, LocalScrollId)> {
        let index = LayoutNodeId::new(node_index);
        let scroll_id = *self.scroll_ids.get(&index)?;
        let reqs = self
            .positioned_tree
            .tree
            .warm(index)
            .and_then(|w| w.scrollbar_info);
        crate::solver3::scrollbar::is_viewport_scroll_frame(
            self.ctx.styled_dom.dom_id,
            dom_id,
            own_scroll_container,
            reqs,
        )
        .then(|| {
            (
                self.ctx.canvas_rect,
                self.positioned_tree.tree.scroll_extent(index, true),
                scroll_id,
            )
        })
    }

    /// Does the box at `node_index` open a scroll frame of its OWN (not the
    /// viewport's - see [`Self::viewport_scroll_frame`]) around its content?
    ///
    /// Its own computed overflow makes it a scroll container, it got a
    /// scroll id (`LayoutWindow::compute_scroll_ids`), and it is not a
    /// `VirtualView` ([`crate::solver3::scroll_chain::opens_scroll_frame`],
    /// the rule every `ScrollChain` marks its moving links by).
    /// `push_node_clips` and `pop_node_clips` both ask this, so they cannot
    /// disagree.
    fn opens_own_scroll_frame(
        &self,
        node_index: usize,
        dom_id: NodeId,
        overflow_x: super::getters::MultiValue<LayoutOverflow>,
        overflow_y: super::getters::MultiValue<LayoutOverflow>,
    ) -> bool {
        (overflow_x.is_scroll_container() || overflow_y.is_scroll_container())
            && crate::solver3::scroll_chain::opens_scroll_frame(
                self.ctx.styled_dom,
                self.scroll_ids,
                LayoutNodeId::new(node_index),
                dom_id,
            )
    }

    /// Pops any clip/scroll commands associated with a node - the ones
    /// [`Self::push_node_clips`] pushed for the same `node_index`.
    fn pop_node_clips(
        &self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
        node: &LayoutNodeHot,
    ) {
        let Some(dom_id) = node.dom_node_id else {
            return;
        };

        let styled_node_state = self.get_styled_node_state(dom_id);
        // Mirror push_node_clips EXACTLY: both read the COMPUTED overflow (CSS
        // Overflow 3 §3.1, an axis computes to auto/hidden when the *other* axis
        // is a scroll container), which the getters answer. They once popped
        // from the specified values while pushing from resolved ones:
        // the auto-injected titlebar title has overflow-x:hidden,
        // overflow-y:visible, so push saw y=auto and emitted PushClip +
        // PushScrollFrame while pop saw y=visible and emitted only PopClip - an
        // unbalanced PushScrollFrame that let the titlebar's scroll layer swallow
        // the document body (blank window) and underflowed the clip stack.
        let overflow_x = get_overflow_x(self.ctx.styled_dom, dom_id, &styled_node_state);
        let overflow_y = get_overflow_y(self.ctx.styled_dom, dom_id, &styled_node_state);

        // The index the push was made for. This used to be re-found as the
        // FIRST layout node of the dom node, which for a box split into
        // several layout nodes is not the one that pushed - and whose scroll
        // id, since ids follow the layout node, need not agree.
        let paint_rect = self.get_paint_rect(node_index).unwrap_or_default();

        let element_size = PhysicalSizeImport {
            width: paint_rect.size.width,
            height: paint_rect.size.height,
        };
        let border_radius = get_border_radius(
            self.ctx.styled_dom,
            dom_id,
            &styled_node_state,
            element_size,
            self.ctx.viewport_size,
        );

        let needs_clip = overflow_x.is_clipped() || overflow_y.is_clipped();

        // The viewport's frame was pushed last, innermost: it closes first.
        if self
            .viewport_scroll_frame(
                node_index,
                dom_id,
                overflow_x.is_scroll_container() || overflow_y.is_scroll_container(),
            )
            .is_some()
        {
            builder.pop_scroll_frame();
        }

        if needs_clip {
            // A scroll container with a frame of its own pushed it after the
            // clip; pop it first (LIFO). `clip`, a hidden box with nothing to
            // scroll and a VirtualView only pushed a clip.
            if self.opens_own_scroll_frame(node_index, dom_id, overflow_x, overflow_y) {
                builder.pop_scroll_frame();
            }
            builder.pop_clip();
        }

        // Pop the clip-path clip if one was pushed.
        // This mirrors the push_node_clips logic: if clip-path is set,
        // a PushClip was emitted before any overflow clips.
        // We pop it last (stack order: clip-path pushed first, popped last).
        if let Some(clip_path) =
            super::getters::get_clip_path(self.ctx.styled_dom, dom_id, &styled_node_state)
        {
            if resolve_clip_path(&clip_path, paint_rect).is_some() {
                builder.pop_clip();
            }
        }
    }

    /// Calculates the final paint-time rectangle for a node.
    ///
    /// ## Coordinate Space
    ///
    /// Returns the node's position in **absolute window coordinates** (logical pixels).
    /// This is the coordinate space used throughout the display list:
    ///
    /// - Origin: Top-left corner of the window
    /// - Units: Logical pixels (`HiDPI` scaling happens in compositor2.rs)
    /// - Scroll: NOT applied here - `WebRender` scroll frames handle scroll offset transformation
    ///   internally via `define_scroll_frame()`
    ///
    /// ## Important
    ///
    /// Do NOT manually subtract scroll offset here! `WebRender`'s scroll spatial
    /// transforms handle this. Subtracting here would cause double-offset and
    /// parallax effects (backgrounds and text moving at different speeds).
    fn get_paint_rect(&self, node_index: usize) -> Option<LogicalRect> {
        // The part of a box broken across regions the region being painted
        // holds.
        if let RegionPart::Part(part) = self.region_part(node_index) {
            return Some(part.rect);
        }
        let node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))?;
        let pos = self
            .positioned_tree
            .calculated_positions
            .get(node_index)
            .copied()
            .unwrap_or_default();
        let size = node.used_size.unwrap_or_default();

        // NOTE: Scroll offset is NOT applied here!
        // WebRender scroll frames handle scroll transformation.
        // See compositor2.rs PushScrollFrame for details.

        Some(LogicalRect::new(pos, size))
    }

    /// Emits drawing commands for the background and border of a single node.
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
    /// Does this node's PARENT paint it, as an `InlineShape` of the parent's own
    /// inline formatting context?
    ///
    /// This is the ownership question behind every inline-level box: exactly one
    /// path must emit it. When the parent runs an IFC, the text engine measured
    /// this box, gave it a position on a line, and paints it from that shape —
    /// so `paint_node_background_and_border` must NOT paint it again, or the box
    /// appears twice (once on its line, once at the parent's content origin).
    /// When the parent runs anything else there is no shape and no other painter,
    /// so the box must paint itself or it vanishes entirely.
    ///
    /// Two kinds of parent do NOT build inline shapes:
    ///
    ///  * a **flex or grid container**, which treats an inline-level child as a flex/grid item and
    ///    lays it out directly;
    ///  * a **replaced element** (`<img>`, `<video>`, `<canvas>`, …), whose own content is the
    ///    replaced object. azul lets a replaced element carry children as an overlay (the frontpage
    ///    `opengl` example composits a `Button` over its canvas); they are laid out by an interior
    ///    run and painted by the ordinary node walk, never as inline shapes.
    ///
    /// Both were previously handled by asking only "is the parent flex or grid?",
    /// which silently answered "yes, the parent paints it" for a replaced element
    /// — so a `Button` over an `<img>` had its background painted by nobody.
    ///
    /// And one kind of BOX is on no line whatever its parent runs: an
    /// **absolutely positioned** one (`absolute` or `fixed`). It is taken out of
    /// flow and blockified (CSS Display 3 §2.7), so the parent's inline layout
    /// never sees it and builds no shape for it. Its specified `display` may
    /// still say `inline` - `<span style="position: absolute">` - which is what
    /// this question is asked with, and the answer "the parent paints it" left
    /// the background and border of every such span painted by nobody.
    fn parent_paints_as_inline_shape(&self, node_index: usize) -> bool {
        let tree = &self.positioned_tree.tree;

        let out_of_flow = tree
            .get(LayoutNodeId::new(node_index))
            .and_then(|n| n.dom_node_id)
            .is_some_and(|dom_id| {
                crate::solver3::layout_tree::is_out_of_flow_positioned(self.ctx.styled_dom, dom_id)
            });
        if out_of_flow {
            return false;
        }

        let parent_fc = tree
            .warm(LayoutNodeId::new(node_index))
            .and_then(|w| w.parent_formatting_context);

        if matches!(
            parent_fc,
            Some(FormattingContext::Flex | FormattingContext::Grid)
        ) {
            return false;
        }

        let parent_is_replaced = tree
            .get(LayoutNodeId::new(node_index))
            .and_then(|n| n.parent)
            .and_then(|p| tree.get(LayoutNodeId::new(p)))
            .and_then(|p| p.dom_node_id)
            .is_some_and(|parent_dom_id| {
                let node_data = &self.ctx.styled_dom.node_data.as_container()[parent_dom_id];
                crate::solver3::layout_tree::is_replaced_element(node_data)
            });

        !parent_is_replaced
    }

    /// How `dom_id` sizes, places and repeats its image and gradient layers,
    /// `None` when every layer is a colour (nothing to place).
    fn background_placement(
        &self,
        dom_id: NodeId,
        node_state: &azul_core::styled_dom::StyledNodeState,
        layers: &[azul_css::props::style::StyleBackgroundContent],
    ) -> Option<BackgroundPlacement> {
        BackgroundPlacement::of(self.ctx.styled_dom, dom_id, node_state, layers, self.ctx.image_cache)
    }

    /// The cursor's sheen over a built-in material layer (`builtin(leather)`)
    /// that covers `area`: a radial highlight, cut to the layer's rounded
    /// rect, whose opacity (the sheen's eased amount) and place (the cursor)
    /// are GPU values - the sheen channel of the GPU cache, which the window
    /// keys only where `WebRender` draws it. So the cursor moves it without a
    /// new frame of the material or a new display list. Returns whether the
    /// layer has a sheen.
    #[allow(clippy::too_many_arguments)] // the layer's resolved pieces
    fn push_material_sheen(
        &self,
        builder: &mut DisplayListBuilder,
        dom_id: NodeId,
        node_state: &azul_core::styled_dom::StyledNodeState,
        layer: &azul_css::props::style::StyleBackgroundContent,
        area: LogicalRect,
        radius: BorderRadius,
    ) -> bool {
        #[cfg(feature = "materials")]
        {
            use azul_css::props::style::StyleBackgroundContent;

            use crate::texture::{materials, Material, MaterialLight};

            let StyleBackgroundContent::Image(id) = layer else {
                return false;
            };
            let Some(material) = Material::from_css_name(id.as_str()) else {
                return false;
            };
            let Some(cache) = self.gpu_value_cache else {
                return false;
            };
            let (Some(&transform_key), Some(&opacity_key)) = (
                cache.sheen_transform_keys.get(&dom_id),
                cache.sheen_opacity_keys.get(&dom_id),
            ) else {
                return false;
            };
            let properties = self
                .ctx
                .styled_dom
                .get_css_property_cache()
                .custom_property_envs
                .map_for(dom_id.index(), super::getters::custom_property_state(node_state));
            let params = materials::MaterialParams::from_custom_properties(
                material,
                |name| properties.get(name).map(str::to_string),
                [
                    radius.top_left,
                    radius.top_right,
                    radius.bottom_right,
                    radius.bottom_left,
                ],
            );
            // The highlight takes the colour of the light the material is lit
            // by: the window's, which the sheen channel carries.
            let light = cache
                .sheen_light
                .map_or(MaterialLight::DEFAULT, |(color, intensity)| MaterialLight {
                    color,
                    intensity,
                    ..MaterialLight::DEFAULT
                });
            let Some(sprite) = materials::sheen_sprite(material, &params, &light) else {
                return false;
            };
            // The highlight is laid at the layer's top-left corner, and the
            // transform moves it to the cursor.
            let [rx, ry] = sprite.radius;
            let highlight = LogicalRect::new(
                LogicalPosition::new(area.origin.x - rx, area.origin.y - ry),
                LogicalSize::new(2.0 * rx, 2.0 * ry),
            );
            let transform = cache
                .sheen_current_transform_values
                .get(&dom_id)
                .copied()
                .unwrap_or(ComputedTransform3D::IDENTITY);
            let opacity = cache
                .sheen_current_opacity_values
                .get(&dom_id)
                .copied()
                .unwrap_or(0.0);
            builder.push_clip(area, radius);
            builder.push_item(DisplayListItem::PushOpacity {
                bounds: area.into(),
                opacity,
                opacity_key: Some(opacity_key),
                mix_blend_mode: StyleMixBlendMode::Normal,
            });
            // No owner: the frame moves the highlight, not the node.
            builder.push_reference_frame(transform_key, transform, highlight, None);
            builder.push_radial_gradient(highlight, sprite.gradient(), BorderRadius::default());
            builder.pop_reference_frame();
            builder.push_item(DisplayListItem::PopOpacity);
            builder.pop_clip();
            true
        }
        #[cfg(not(feature = "materials"))]
        {
            let _ = (builder, dom_id, node_state, layer, area, radius);
            false
        }
    }

    /// A box's decoration in its CSS order (CSS Backgrounds 3 s7, CSS 2.2
    /// Appendix E): its OUTER shadows (below everything, around the border
    /// box), its background layers - within its `background-clip` box
    /// (s3.7; the border box unless it says `padding-box` / `content-box`) -,
    /// its INNER (`inset`) shadows - above the background, inside the padding
    /// box, with the padding box's radii - and its border. The one painter of
    /// a box's decoration, for a block box
    /// (`paint_node_background_and_border_inner`) and an atomic inline
    /// (`paint_inline_shape`, which skipped the shadows), so the two cannot
    /// drift again.
    ///
    /// azul stores a shadow in four per-side slots, and `box-shadow` fills all
    /// four with the SAME shadow: each DISTINCT shadow is painted once
    /// (`get_box_shadows`, whose compact-cache fast path skips the cascade
    /// for the many nodes without one).
    #[allow(clippy::too_many_arguments)] // the box's resolved pieces, each needed once
    fn paint_box_decorations(
        &self,
        builder: &mut DisplayListBuilder,
        dom_id: NodeId,
        node_state: &azul_core::styled_dom::StyledNodeState,
        border_box: LogicalRect,
        border: &crate::solver3::geometry::EdgeSizes,
        padding: &crate::solver3::geometry::EdgeSizes,
        background_contents: &[azul_css::props::style::StyleBackgroundContent],
        border_info: &BorderInfo,
        border_radius: BorderRadius,
        style_border_radius: StyleBorderRadius,
    ) {
        use azul_css::props::style::{StyleBackgroundClip, StyleBackgroundOrigin};

        // The padding edge and its curve (the border's inner one).
        let padding_box = inset_rect(border_box, border);
        let padding_radius = inset_radius(border_radius, border);

        // +spec:overflow:bb4308 - box shadows are ink overflow: painted outside
        // border box, not affecting layout.
        let mut shadows = super::getters::get_box_shadows(self.ctx.styled_dom, dom_id, node_state);
        // A shadow that follows the app's light falls away from it (written
        // for a light from straight above), seen from the box's middle.
        if !shadows.is_empty() && super::getters::light_followers(self.ctx.styled_dom, dom_id, node_state).0 {
            let (light, origin) = azul_core::light::current_light_frame();
            let at = [
                origin[0] + border_box.origin.x + border_box.size.width * 0.5,
                origin[1] + border_box.origin.y + border_box.size.height * 0.5,
            ];
            for s in &mut shadows {
                *s = super::getters::shadow_following_light(*s, &light, at, true);
            }
        }
        let is_inset = |s: &StyleBoxShadow| matches!(s.clip_mode, BoxShadowClipMode::Inset);
        for shadow in shadows.iter().filter(|s| !is_inset(s)) {
            builder.push_item(DisplayListItem::BoxShadow {
                bounds: border_box.into(),
                shadow: *shadow,
                border_radius,
            });
        }
        if !background_contents.is_empty() {
            // Each layer within its own clip box: a gradient on the border
            // box under a face on the padding box shows only through the
            // border (a metal edge).
            let clips =
                super::getters::get_background_clips(self.ctx.styled_dom, dom_id, node_state);
            let origins =
                super::getters::get_background_origins(self.ctx.styled_dom, dom_id, node_state);
            let placement = self.background_placement(dom_id, node_state, background_contents);
            let layers = background_contents.len();
            let mut sheen_drawn = false;
            for (i, layer) in background_contents.iter().enumerate() {
                let (area, radius) = match layer_value(&clips, layers, i).unwrap_or_default() {
                    StyleBackgroundClip::BorderBox => (border_box, border_radius),
                    StyleBackgroundClip::PaddingBox => (padding_box, padding_radius),
                    StyleBackgroundClip::ContentBox => (
                        inset_rect(padding_box, padding),
                        inset_radius(padding_radius, padding),
                    ),
                };
                // Images and gradients are positioned and sized in their
                // `background-origin` box, the padding box by default.
                let positioning = match layer_value(&origins, layers, i).unwrap_or_default() {
                    StyleBackgroundOrigin::BorderBox => border_box,
                    StyleBackgroundOrigin::PaddingBox => padding_box,
                    StyleBackgroundOrigin::ContentBox => inset_rect(padding_box, padding),
                };
                match placement.as_ref().and_then(|p| p.tile(positioning, layer, i, layers)) {
                    Some((tile, repeat)) => builder.push_background_layer_placed(
                        area,
                        radius,
                        tile,
                        repeat,
                        layer,
                        &self.ctx.resolved_content(),
                    ),
                    None => {
                        builder.push_background_layer(
                            area,
                            layer,
                            radius,
                            &self.ctx.resolved_content(),
                        );
                    }
                }
                // A material shines under the cursor: its sheen is a layer
                // right over it, under the layers above it.
                if !sheen_drawn {
                    sheen_drawn =
                        self.push_material_sheen(builder, dom_id, node_state, layer, area, radius);
                }
            }
        }
        // CSS Backgrounds 3 s7.2: an inner shadow is cast inside the padding
        // edge, above the background.
        for shadow in shadows.iter().filter(|s| is_inset(s)) {
            builder.push_item(DisplayListItem::BoxShadow {
                bounds: padding_box.into(),
                shadow: *shadow,
                border_radius: padding_radius,
            });
        }
        // The Border item carries the declared widths to the renderer, which
        // resolves them with no zoom: in a zoomed subtree they are resolved
        // here (the radii already are: `get_style_border_radius`). The
        // cascade's `get_border_info` stays declared - the layout zooms it.
        let widths = match super::getters::PaintZoom::of(self.ctx.styled_dom, dom_id, node_state)
        {
            Some(zoom) => zoom.border_widths(border_info.widths),
            None => border_info.widths,
        };
        builder.push_border(
            border_box,
            widths,
            border_info.colors,
            border_info.styles,
            style_border_radius,
        );
        self.paint_outline(builder, dom_id, node_state, border_box, style_border_radius);
    }

    /// Paints the outline of the box `dom_id` (CSS UI 4 s4) around its border box, if it has
    /// one ([`DisplayListBuilder::push_outline`]).
    fn paint_outline(
        &self,
        builder: &mut DisplayListBuilder,
        dom_id: NodeId,
        node_state: &azul_core::styled_dom::StyledNodeState,
        border_box: LogicalRect,
        radius: StyleBorderRadius,
    ) {
        let viewport = azul_css::props::basic::PhysicalSize::new(
            self.ctx.viewport_size.width,
            self.ctx.viewport_size.height,
        );
        if let Some(outline) =
            super::getters::get_outline_info(self.ctx.styled_dom, dom_id, node_state, viewport)
        {
            match builder.defer_outline_of {
                // Over everything of the stacking context, at its end (CSS 2.2 E.2 step 10).
                Some(node_index) => builder.deferred_outlines.push(DeferredOutline {
                    node_index,
                    dom_id: Some(dom_id),
                    border_box,
                    radius,
                    outline,
                }),
                // A box painted by its parent's lines (an inline box) paints it in its line.
                None => builder.push_outline(border_box, radius, &outline),
            }
        }
    }

    /// Whether the box of `node_index` has an outline now (CSS UI 4 s4): one that paints.
    fn paints_an_outline(&self, node_index: usize) -> bool {
        let Some(dom_id) = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .and_then(|node| node.dom_node_id)
        else {
            return false;
        };
        let viewport = azul_css::props::basic::PhysicalSize::new(
            self.ctx.viewport_size.width,
            self.ctx.viewport_size.height,
        );
        super::getters::get_outline_info(
            self.ctx.styled_dom,
            dom_id,
            &self.get_styled_node_state(dom_id),
            viewport,
        )
        .is_some()
    }

    /// Whether the outline of the box painted now waits for the end of its stacking context:
    /// when the walk is in that context's own frames, with no barrier (a frame, a mask) of an
    /// in-flow box open around the box, which the end of the context could not enter again.
    fn can_defer_outline(&self) -> bool {
        self.context_barrier.is_some_and(|barrier| {
            self.open_clips.iter().rposition(|open| *open == OpenClip::Barrier) == Some(barrier)
        })
    }

    /// Paints a held outline in the clips and scroll frames of its box.
    fn paint_deferred_outline(&mut self, builder: &mut DisplayListBuilder, held: &DeferredOutline) {
        let detour = self.enter_scroll_chain(builder, held.node_index);
        builder.set_current_node(held.dom_id);
        builder.push_outline(held.border_box, held.radius, &held.outline);
        self.leave_scroll_chain(builder, detour);
    }

    fn paint_node_background_and_border(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
    ) -> Result<()> {
        let _p = crate::probe::Probe::span("dl_bg_border");
        if self.try_copy_cached_run(builder, node_index, EmitPhase::BgBorder) {
            return Ok(());
        }
        builder.set_current_layout(Some((node_index, EmitPhase::BgBorder)));
        builder.defer_outline_of = self.can_defer_outline().then_some(node_index);
        let result = self.paint_node_background_and_border_inner(builder, node_index);
        builder.defer_outline_of = None;
        builder.set_current_layout(None);
        result
    }

    fn paint_node_background_and_border_inner(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
    ) -> Result<()> {
        let Some(paint_rect) = self.get_paint_rect(node_index) else {
            return Ok(());
        };
        let node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;

        // A `::marker` box carries its LIST ITEM's DOM node (the item's font
        // and colour shape its text): the item's background, border, shadows
        // and page breaks are the item's, painted once by the item. Here they
        // framed the marker's own line a second time (WPT
        // list-style-position-023: an inside marker on a line of its own in
        // the item's silver border).
        if super::fc::is_marker_box(self.positioned_tree.tree, node_index) {
            return Ok(());
        }

        // Set current node for node mapping (for pagination break properties)
        builder.set_current_node(node.dom_node_id);

        // Check for CSS break-before/break-after properties and register forced page breaks
        // This is used by the pagination slicer to insert page breaks at correct positions
        if let Some(dom_id) = node.dom_node_id {
            let break_before = get_break_before(self.ctx.styled_dom, Some(dom_id));
            let break_after = get_break_after(self.ctx.styled_dom, Some(dom_id));

            // For break-before: always, insert a page break at the top of this element
            if is_forced_page_break(break_before) {
                let y_position = paint_rect.origin.y;
                builder.add_forced_page_break(y_position, Some(dom_id));
                debug_info!(
                    self.ctx,
                    "Registered forced page break BEFORE node {} at y={}",
                    node_index,
                    y_position
                );
            }

            // For break-after: always, insert a page break at the bottom of this element
            if is_forced_page_break(break_after) {
                let y_position = paint_rect.origin.y + paint_rect.size.height;
                builder.add_forced_page_break(y_position, Some(dom_id));
                debug_info!(
                    self.ctx,
                    "Registered forced page break AFTER node {} at y={}",
                    node_index,
                    y_position
                );
            }

            // A multi-column container on paged media lays its columns out page
            // by page (`multicol::plan_paged_columns`): every row after its first
            // starts a page, whatever the break analysis would make of the lines
            // it cuts between (widows, orphans, atomic lines).
            if let Some(record) = self.ctx.cache_map.column_pages.flows.get(&dom_id) {
                let bp = node.box_props.unpack();
                let content_top = paint_rect.origin.y + bp.border.top + bp.padding.top;
                for &top in record.row_tops.iter().filter(|top| **top > 0.0) {
                    builder.add_forced_page_break(content_top + top, Some(dom_id));
                }
            }
        }

        // CSS 2.2 §11.2: visibility:hidden — box is invisible but still affects layout.
        // Skip painting background/border for hidden nodes, but traversal continues
        // so visible descendants are still painted.
        if self.is_node_hidden(node_index) {
            return Ok(());
        }

        // An inline-level box is painted by whoever OWNS it: if its parent runs an
        // inline formatting context, the text engine positioned it as an
        // `InlineShape` and paints it from there, and painting it again here
        // would double it at the wrong origin. If the parent runs anything else,
        // nobody else will paint it and it must paint itself. See
        // `parent_paints_as_inline_shape` for what the two cases actually are.
        let warm = self
            .positioned_tree
            .tree
            .warm(LayoutNodeId::new(node_index));
        let parent_paints_me_as_an_inline_shape = self.parent_paints_as_inline_shape(node_index);
        // Whether the box is an item of its parent's inline layout, where its
        // link area is found (`push_inline_link_areas`).
        let mut on_a_line_of_the_parent = false;

        if let Some(dom_id) = node.dom_node_id {
            let display = {
                use crate::solver3::getters::get_display_property;
                get_display_property(self.ctx.styled_dom, Some(dom_id))
                    .unwrap_or(LayoutDisplay::Inline)
            };

            // EVERY atomic inline is represented in its parent's inline layout
            // as an `InlineShape` (fc.rs builds one for each), and
            // `paint_inline_shape` paints it from there. Naming only
            // `InlineBlock` here let an `inline-flex` / `inline-grid` /
            // `inline-table` box paint its own background AS WELL, so it
            // appeared twice — once where the shape put it and once at the
            // parent's content origin. A `Button` (inline-flex) composited
            // over an `<img>` showed both copies on the frontpage screenshot.
            let is_atomic_inline = display.is_atomic_inline();

            if is_atomic_inline || super::getters::is_inline_box_display(display) {
                on_a_line_of_the_parent = parent_paints_me_as_an_inline_shape;
                debug_info!(
                    self.ctx,
                    "[paint_node] node {} has display={:?}, parent_formatting_context={:?}, \
                     parent_paints_me_as_an_inline_shape={}",
                    node_index,
                    display,
                    warm.and_then(|w| w.parent_formatting_context.as_ref()),
                    parent_paints_me_as_an_inline_shape
                );

                if parent_paints_me_as_an_inline_shape {
                    // Normally, text3 handles inline/inline-block backgrounds via
                    // InlineShape (inline-block) or glyph runs (inline). However,
                    // if this inline-block establishes a stacking context (e.g.
                    // position:relative + z-index, opacity < 1, transform), we MUST
                    // paint its background here. generate_for_stacking_context paints
                    // background (step 1) → children (steps 3-6). If we skip the
                    // background, paint_inline_shape in the parent's paint_node_content
                    // would paint it AFTER the children, obscuring them.
                    if is_atomic_inline && self.establishes_stacking_context(node_index) {
                        // Fall through to paint background/border now
                    } else {
                        return Ok(());
                    }
                }
                // Fall through to paint this element - it's a flex/grid item
            }
        }

        // Paged media: a link that is a box of its own, and the start of a
        // link's target that is one.
        if self.ctx.fragmentation_context.is_some() && !on_a_line_of_the_parent {
            if let Some(dom_id) = node.dom_node_id {
                self.push_box_link_areas(builder, dom_id, paint_rect);
            }
        }

        // CSS 2.2 Section 17.5.1: Tables in the visual formatting model
        // Table-internal elements (row groups, rows, columns, column groups) have their
        // backgrounds painted by paint_table_items() in the correct 6-layer order.
        // Skip background painting here to avoid double-painting at wrong positions
        // (calculated_positions for TR elements may not reflect row offsets correctly;
        // paint_table_items computes row rects from cell bounding boxes instead).
        // Table CELLS still need content painting via paint_in_flow_descendants, so
        // we only skip the background/border here — content painting continues normally.
        if matches!(
            node.formatting_context,
            FormattingContext::TableRowGroup
                | FormattingContext::TableRow
                | FormattingContext::TableColumnGroup
        ) {
            return Ok(());
        }

        // A table paints its own background and border like any box (layer
        // 1 of CSS 2.2 17.5.1, with its background images, shadow and
        // radius), then the table layers above it (`paint_table_items`,
        // below). It used to skip the box painting for a bare `push_rect` of
        // its colour, so a table's border was never drawn in the separated
        // model (WPT table-row-group-001: the 2px frame missing). In the
        // collapsing model its border is part of the resolved grid
        // (`paint_collapsed_table_borders`), so the box paints none.
        let is_table = matches!(node.formatting_context, FormattingContext::Table);
        if is_table {
            debug_info!(
                self.ctx,
                "Painting table backgrounds/borders for node {} at {:?}",
                node_index,
                paint_rect
            );
        }

        // CSS 2.2 section 17.5.1: a cell's BACKGROUND belongs to layer 6 of
        // the table paint order and is painted by paint_table_items — never
        // here, or it re-paints ON TOP of whatever the table painted after
        // layer 6 (the resolved collapsed borders). The cell's own BORDER is
        // painted here in the separate-borders model only; in the collapsing
        // model the table paints one resolved border per grid edge
        // (paint_collapsed_table_borders), so the cell contributes nothing.
        let is_table_cell = matches!(node.formatting_context, FormattingContext::TableCell);
        if is_table_cell && self.is_inside_collapsed_table(node_index) {
            return Ok(());
        }
        if is_table_cell && self.cell_is_hidden_empty(node_index) {
            return Ok(());
        }

        if let Some(dom_id) = node.dom_node_id {
            let styled_node_state = self.get_styled_node_state(dom_id);
            // The root's background, and a body's it took over, went to the
            // canvas (step 0 of `generate_display_list`): painting them on
            // the box again would double a translucent colour.
            let painted_on_the_canvas = self.canvas_painted.contains(&Some(dom_id));
            let mut background_contents = if is_table_cell || painted_on_the_canvas {
                Vec::new()
            } else {
                get_background_contents(self.ctx.styled_dom, dom_id, &styled_node_state)
            };
            // Audit A4-23: a box whose background is bound to a colour key always has the
            // rect the key is the colour of, also while it paints nothing - a see-through
            // layer over the box a single colour layer fills (`push_background_layer` binds
            // it, and both renderers draw nothing for a bound rect whose value has alpha
            // 0). A `:hover { background }` that comes is then the key's value, from the
            // first enter on, and the list stays (`LayoutWindow::bind_state_colors`). Not
            // where another painter has the box's background (the canvas, a table).
            if background_contents.is_empty()
                && !is_table_cell
                && !painted_on_the_canvas
                && builder.bound_colors.contains_key(&dom_id)
            {
                background_contents.push(azul_css::props::style::StyleBackgroundContent::Color(
                    ColorU::TRANSPARENT,
                ));
            }
            let border_info = get_border_info(self.ctx.styled_dom, dom_id, &styled_node_state);

            let node_type = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            debug_info!(
                self.ctx,
                "Painting background/border for node {} ({:?}) at {:?}, backgrounds={:?}",
                node_index,
                node_type.get_node_type(),
                paint_rect,
                background_contents.len()
            );

            // Get both versions: simple BorderRadius for rect clipping and StyleBorderRadius for
            // border rendering
            let element_size = PhysicalSizeImport {
                width: paint_rect.size.width,
                height: paint_rect.size.height,
            };
            let simple_border_radius = get_border_radius(
                self.ctx.styled_dom,
                dom_id,
                &styled_node_state,
                element_size,
                self.ctx.viewport_size,
            );
            let style_border_radius =
                get_style_border_radius(self.ctx.styled_dom, dom_id, &styled_node_state);

            // An SVG SHAPE takes its border as a STROKE. A stroke follows the
            // geometry; a border follows the box - and the box is clipped to
            // the geometry, so a rectangular border on a shape leaves a
            // hairline at the corners and nothing anywhere else. The border
            // slots are how `stroke`/`stroke-width` reach the cascade (see
            // `COMBINED_CSS_PROPERTIES_KEY_MAP`), so they are consumed here
            // and NOT handed to the rectangle painter.
            let stroke = self.svg_stroke_for(dom_id, &border_info);
            let border_info = if stroke.is_some()
                || (is_table && self.table_is_border_collapsed(node_index))
            {
                let mut without_border = border_info;
                without_border.widths = StyleBorderWidths {
                    top: None,
                    right: None,
                    bottom: None,
                    left: None,
                };
                without_border
            } else {
                border_info
            };

            // Shadows, backgrounds and the border, in their CSS order.
            let bp = node.box_props.unpack();
            self.paint_box_decorations(
                builder,
                dom_id,
                &styled_node_state,
                paint_rect,
                &bp.border,
                &bp.padding,
                &background_contents,
                &border_info,
                simple_border_radius,
                style_border_radius,
            );

            // The stroke is NOT painted here: it must land OUTSIDE this
            // node's own clip mask. See `paint_svg_stroke`.
            drop(stroke);
        }

        // The table layers 2-6 (column groups, columns, row groups, rows,
        // cells) over the table's own background and border.
        if is_table {
            self.paint_table_items(builder, node_index)?;
        }

        // Seat focus ring (9b-ii-a-i-d-iii, the overlay half). `:focus` and
        // its restyle are the primary's alone (one pseudo-class, one a11y
        // focus), so a NON-primary seat's focused node gets a 2px ring in
        // that seat's colour around its border box - the seat-coloured
        // convention the seat carets already use. Four strips, not a Border
        // item, so every backend paints it the same and no style resolution
        // is involved. The primary is never in `seat_focus_rings`.
        if let Some(dom_node) = node.dom_node_id {
            if !self.ctx.seat_focus_rings.is_empty() {
                let dom_id = self.ctx.styled_dom.dom_id;
                let colors: Vec<ColorU> = self
                    .ctx
                    .seat_focus_rings
                    .iter()
                    .filter(|(n, _)| {
                        n.dom == dom_id && n.node.into_crate_internal() == Some(dom_node)
                    })
                    .map(|(_, c)| *c)
                    .collect();
                for (i, color) in colors.into_iter().enumerate() {
                    // Several seats on one node: concentric rings, 3px apart.
                    let inset = 1.0 + 3.0 * i as f32;
                    let thickness = 2.0;
                    let x = paint_rect.origin.x - inset;
                    let y = paint_rect.origin.y - inset;
                    let w = paint_rect.size.width + 2.0 * inset;
                    let h = paint_rect.size.height + 2.0 * inset;
                    use azul_core::geom::{LogicalPosition, LogicalSize};
                    let strip = |sx: f32, sy: f32, sw: f32, sh: f32| {
                        LogicalRect::new(LogicalPosition::new(sx, sy), LogicalSize::new(sw, sh))
                    };
                    let vertical = h - 2.0 * thickness;
                    builder.push_rect(strip(x, y, w, thickness), color, BorderRadius::default());
                    builder.push_rect(
                        strip(x, y + h - thickness, w, thickness),
                        color,
                        BorderRadius::default(),
                    );
                    builder.push_rect(
                        strip(x, y + thickness, thickness, vertical),
                        color,
                        BorderRadius::default(),
                    );
                    builder.push_rect(
                        strip(x + w - thickness, y + thickness, thickness, vertical),
                        color,
                        BorderRadius::default(),
                    );
                }
            }
        }
        Ok(())
    }

    //   backgrounds are invisible, allowing table background to show through
    // +spec:box-model:124815 - Table layer background painting order (6 layers: table, col-group,
    // col, row-group, row, cell) +spec:positioning:702985 - Table background painting in 6
    // layers (17.5.1) +spec:table-layout:7370dc - Table layers and transparency: 6-layer
    // background painting order +spec:table-layout:7a5909 - table layers: 6-layer background
    // paint order (table/colgroup/col/rowgroup/row/cell)
    /// CSS 2.2 Section 17.5.1: Table background painting in 6 layers
    ///
    /// Implements the CSS 2.2 specification for table background painting order.
    /// Unlike regular block elements, tables paint backgrounds in layers from back to front:
    ///
    /// 1. Table background (lowest layer)
    /// 2. Column group backgrounds
    /// 3. Column backgrounds
    /// 4. Row group backgrounds
    /// 5. Row backgrounds
    /// 6. Cell backgrounds (topmost layer)
    ///
    /// Then borders are painted (respecting border-collapse mode).
    /// Finally, cell content is painted on top of everything.
    ///
    /// This function generates simple display list items (Rect, Border) in the correct
    /// CSS paint order, making `WebRender` integration trivial.
    fn paint_table_items(
        &self,
        builder: &mut DisplayListBuilder,
        table_index: usize,
    ) -> Result<()> {
        let table_node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(table_index))
            .ok_or(LayoutError::InvalidTree)?;

        // Layer 1 (the table's own background and border) is the table box's
        // ordinary painting in `paint_node_background_and_border_inner`.
        if table_node.dom_node_id.is_none() && self.get_paint_rect(table_index).is_none() {
            return Ok(());
        }
        let collapsed = self.table_is_border_collapsed(table_index);

        // The grid as the layout placed it (one placement for both).
        let grid =
            crate::solver3::fc::analyze_table_structure(self.positioned_tree.tree, table_index, self.ctx)
                .ok();

        // Layer 2: column group backgrounds; layer 3: column backgrounds.
        if let Some(grid) = &grid {
            self.paint_table_column_backgrounds(builder, grid, true);
            self.paint_table_column_backgrounds(builder, grid, false);
        }

        // Layer 4: Row group backgrounds (tbody, thead, tfoot)
        // Layer 5: Row backgrounds
        // Layer 6: Cell backgrounds
        for &child_idx in self.positioned_tree.tree.children(table_index) {
            let child_node = self.positioned_tree.tree.get(LayoutNodeId::new(child_idx));
            if let Some(node) = child_node {
                match node.formatting_context {
                    FormattingContext::TableRowGroup => {
                        // Paint row group background
                        self.paint_element_background(builder, child_idx);

                        // Paint rows within this group
                        for &row_idx in self.positioned_tree.tree.children(child_idx) {
                            self.paint_table_row_and_cells(builder, row_idx);
                        }
                    }
                    FormattingContext::TableRow => {
                        // Direct row child (no row group wrapper)
                        self.paint_table_row_and_cells(builder, child_idx);
                    }
                    _ => {}
                }
            }
        }

        // Borders: separate model cells paint their own borders in the normal
        // flow; the collapsing model paints ONE resolved border per grid edge
        // here, on top of all table backgrounds (cell borders are suppressed
        // in paint_node_background_and_border for collapsed tables).
        if collapsed {
            if let Some(grid) = &grid {
                self.paint_collapsed_table_borders(builder, table_index, grid);
            }
        }

        Ok(())
    }

    /// Whether `table_index` (a `FormattingContext::Table` node) uses the
    /// collapsing border model. Anonymous wrapper tables have no DOM node and
    /// keep the initial value (separate).
    fn table_is_border_collapsed(&self, table_index: usize) -> bool {
        use azul_css::props::layout::table::StyleBorderCollapse;
        let Some(node) = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(table_index))
        else {
            return false;
        };
        let Some(dom_id) = node.dom_node_id else {
            return false;
        };
        if let Some(ref cc) = self.ctx.styled_dom.css_property_cache.ptr.compact_cache {
            return cc.get_border_collapse(dom_id.index()) == StyleBorderCollapse::Collapse;
        }
        let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
        let node_state = self.get_styled_node_state(dom_id);
        self.ctx
            .styled_dom
            .css_property_cache
            .ptr
            .get_border_collapse(node_data, &dom_id, &node_state)
            .and_then(|prop| prop.get_property().copied())
            .unwrap_or(StyleBorderCollapse::Separate)
            == StyleBorderCollapse::Collapse
    }

    /// `empty-cells: hide` (CSS 2.2 17.6.1.1): in the separated borders
    /// model an empty cell paints neither its border nor its background.
    fn cell_is_hidden_empty(&self, node_index: usize) -> bool {
        use azul_css::props::layout::StyleEmptyCells;
        let Some(node) = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
        else {
            return false;
        };
        matches!(node.formatting_context, FormattingContext::TableCell)
            && crate::solver3::fc::get_empty_cells_property(self.ctx, node) == StyleEmptyCells::Hide
            && !self.is_inside_collapsed_table(node_index)
            && crate::solver3::fc::is_cell_empty(self.positioned_tree.tree, node_index)
    }

    /// Whether a node lives inside a `border-collapse: collapse` table
    /// (walks the layout-tree parent chain to the nearest Table node).
    fn is_inside_collapsed_table(&self, node_index: usize) -> bool {
        let mut cur = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .and_then(|n| n.parent);
        while let Some(idx) = cur {
            let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(idx)) else {
                return false;
            };
            if matches!(node.formatting_context, FormattingContext::Table) {
                return self.table_is_border_collapsed(idx);
            }
            cur = node.parent;
        }
        false
    }

    /// The grid lines of a laid-out table, read off its cells' border boxes:
    /// the x of column lines `0..=columns`, the y of row lines `0..=rows`,
    /// and each cell's paint rect. A line no cell starts or ends on (one
    /// that runs inside spanning cells only, or between two empty rows) is
    /// interpolated between its known neighbours.
    fn table_grid_lines(
        &self,
        grid: &crate::solver3::fc::TableLayoutContext,
    ) -> (Vec<f32>, Vec<f32>, Vec<Option<LogicalRect>>) {
        let cols = grid.columns.len();
        let rows = grid.num_rows;
        let mut xs: Vec<Option<f32>> = vec![None; cols + 1];
        let mut ys: Vec<Option<f32>> = vec![None; rows + 1];
        let rects: Vec<Option<LogicalRect>> = grid
            .cells
            .iter()
            .map(|cell| self.get_paint_rect(cell.node_index))
            .collect();
        for (cell, rect) in grid.cells.iter().zip(&rects) {
            let Some(r) = rect else { continue };
            let col_end = (cell.column + cell.colspan).min(cols);
            let row_end = (cell.row + cell.rowspan).min(rows);
            let set = |line: &mut Option<f32>, v: f32| {
                if line.is_none() {
                    *line = Some(v);
                }
            };
            // Column line `c` is the start edge of column `c`: its left edge,
            // or its right edge in a right-to-left table (the columns run
            // from the right, `fc::position_table_cells`).
            let (start_x, end_x) = if grid.rtl {
                (r.origin.x + r.size.width, r.origin.x)
            } else {
                (r.origin.x, r.origin.x + r.size.width)
            };
            if let Some(line) = xs.get_mut(cell.column) {
                set(line, start_x);
            }
            if let Some(line) = xs.get_mut(col_end) {
                set(line, end_x);
            }
            if let Some(line) = ys.get_mut(cell.row) {
                set(line, r.origin.y);
            }
            if let Some(line) = ys.get_mut(row_end) {
                set(line, r.origin.y + r.size.height);
            }
        }
        (fill_grid_lines(&xs), fill_grid_lines(&ys), rects)
    }

    /// Column group (`groups`) or column backgrounds: layers 2 and 3 of CSS
    /// 2.2 17.5.1. A column box has no box of its own; its background shows
    /// under the cells of its columns - each cell's border box cut to the
    /// columns' extent, so none shows in the border spacing.
    fn paint_table_column_backgrounds(
        &self,
        builder: &mut DisplayListBuilder,
        grid: &crate::solver3::fc::TableLayoutContext,
        groups: bool,
    ) {
        let boxes: Vec<(usize, usize, usize)> = if groups {
            grid.column_groups
                .iter()
                .map(|g| (g.node_index, g.start, g.span))
                .collect()
        } else {
            // A column group without columns stands for its columns itself;
            // its background is the group layer's.
            grid.column_boxes
                .iter()
                .filter(|c| c.group != Some(c.node_index))
                .map(|c| (c.node_index, c.start, c.span))
                .collect()
        };
        let painted: Vec<(ColorU, usize, usize)> = boxes
            .into_iter()
            .filter_map(|(node_index, start, span)| {
                let dom_id = self
                    .positioned_tree
                    .tree
                    .get(LayoutNodeId::new(node_index))?
                    .dom_node_id?;
                let state = self.get_styled_node_state(dom_id);
                let color = get_background_color(self.ctx.styled_dom, dom_id, &state);
                let end = (start + span).min(grid.columns.len());
                (color.a > 0 && start < end).then_some((color, start, end))
            })
            .collect();
        if painted.is_empty() {
            return;
        }
        let (xs, _, rects) = self.table_grid_lines(grid);
        for (color, start, end) in painted {
            // The columns' extent, whichever way they run.
            let (x0, x1) = (xs[start].min(xs[end]), xs[start].max(xs[end]));
            for (cell, rect) in grid.cells.iter().zip(&rects) {
                let Some(r) = rect else { continue };
                if cell.column >= end || cell.column + cell.colspan <= start {
                    continue;
                }
                let left = r.origin.x.max(x0);
                let right = (r.origin.x + r.size.width).min(x1);
                if right <= left {
                    continue;
                }
                builder.push_rect(
                    LogicalRect::new(
                        LogicalPosition::new(left, r.origin.y),
                        LogicalSize::new(right - left, r.size.height),
                    ),
                    color,
                    BorderRadius::default(),
                );
            }
        }
    }

    /// CSS 2.2 section 17.6.2: paint the collapsing-border grid - ONE
    /// border per grid edge, the winner `fc::resolve_collapsed_borders`
    /// picked (the resolution the layout halved into the cells' and the
    /// table's boxes), as a strip centred on its grid line. Runs of edges
    /// with the same winner are one strip. Vertical strips run between the
    /// row lines; the horizontal ones are painted after them and reach over
    /// each joint by half the widest vertical edge meeting there, so the
    /// corners are filled.
    fn paint_collapsed_table_borders(
        &self,
        builder: &mut DisplayListBuilder,
        table_index: usize,
        grid: &crate::solver3::fc::TableLayoutContext,
    ) {
        let borders = crate::solver3::fc::resolve_collapsed_borders(
            self.ctx,
            self.positioned_tree.tree,
            table_index,
            grid,
        );
        let (rows, cols) = (borders.num_rows, borders.num_cols);
        if rows == 0 || cols == 0 {
            return;
        }
        let (xs, ys, _) = self.table_grid_lines(grid);

        // Vertical edges: column line `c` (at `x`), runs of rows.
        for (c, &x) in xs.iter().enumerate().take(cols + 1) {
            let mut r = 0;
            while r < rows {
                let Some(edge) = borders.vertical_at(r, c) else {
                    r += 1;
                    continue;
                };
                let mut end = r + 1;
                while end < rows
                    && borders
                        .vertical_at(end, c)
                        .is_some_and(|e| same_collapsed_border(&e, &edge))
                {
                    end += 1;
                }
                let rect = LogicalRect::new(
                    LogicalPosition::new(edge.width.mul_add(-0.5, x), ys[r]),
                    LogicalSize::new(edge.width, ys[end] - ys[r]),
                );
                Self::paint_collapsed_edge(builder, rect, &edge, false);
                r = end;
            }
        }

        // The widest vertical edge meeting row line `r` at column line `c`.
        let joint = |r: usize, c: usize| -> f32 {
            let above = if r > 0 {
                borders.vertical_at(r - 1, c)
            } else {
                None
            };
            let below = if r < rows {
                borders.vertical_at(r, c)
            } else {
                None
            };
            above
                .map_or(0.0, |e| e.width)
                .max(below.map_or(0.0, |e| e.width))
        };

        // Horizontal edges: row line `r` (at `y`), runs of columns.
        for (r, &y) in ys.iter().enumerate().take(rows + 1) {
            let mut c = 0;
            while c < cols {
                let Some(edge) = borders.horizontal_at(r, c) else {
                    c += 1;
                    continue;
                };
                let mut end = c + 1;
                while end < cols
                    && borders
                        .horizontal_at(r, end)
                        .is_some_and(|e| same_collapsed_border(&e, &edge))
                {
                    end += 1;
                }
                // From the left line of the run to its right one (in a
                // right-to-left table line `c` is the right one), each end
                // reaching over its joint by half the widest vertical edge.
                let (left_line, right_line) = if xs[c] <= xs[end] { (c, end) } else { (end, c) };
                let x0 = joint(r, left_line).mul_add(-0.5, xs[left_line]);
                let x1 = joint(r, right_line).mul_add(0.5, xs[right_line]);
                let rect = LogicalRect::new(
                    LogicalPosition::new(x0, edge.width.mul_add(-0.5, y)),
                    LogicalSize::new(x1 - x0, edge.width),
                );
                Self::paint_collapsed_edge(builder, rect, &edge, true);
                c = end;
            }
        }
    }

    /// One collapsed border strip. A solid border is a rect; any other
    /// style becomes a one-sided border item across the strip (the top side
    /// of a horizontal strip, the left side of a vertical one), so the
    /// renderer draws its dashes, dots, double lines or bevels.
    fn paint_collapsed_edge(
        builder: &mut DisplayListBuilder,
        rect: LogicalRect,
        edge: &crate::solver3::fc::BorderInfo,
        horizontal: bool,
    ) {
        if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
            return;
        }
        if edge.style == BorderStyle::Solid {
            builder.push_rect(rect, edge.color, BorderRadius::default());
            return;
        }
        let width = PixelValue::px(edge.width);
        let mut widths = StyleBorderWidths {
            top: None,
            right: None,
            bottom: None,
            left: None,
        };
        let mut colors = StyleBorderColors {
            top: None,
            right: None,
            bottom: None,
            left: None,
        };
        let mut styles = StyleBorderStyles {
            top: None,
            right: None,
            bottom: None,
            left: None,
        };
        if horizontal {
            widths.top = Some(CssPropertyValue::Exact(LayoutBorderTopWidth { inner: width }));
            colors.top = Some(CssPropertyValue::Exact(StyleBorderTopColor { inner: edge.color }));
            styles.top = Some(CssPropertyValue::Exact(StyleBorderTopStyle { inner: edge.style }));
        } else {
            widths.left = Some(CssPropertyValue::Exact(LayoutBorderLeftWidth { inner: width }));
            colors.left = Some(CssPropertyValue::Exact(StyleBorderLeftColor { inner: edge.color }));
            styles.left = Some(CssPropertyValue::Exact(StyleBorderLeftStyle { inner: edge.style }));
        }
        builder.push_border(
            rect,
            widths,
            colors,
            styles,
            StyleBorderRadius {
                top_left: PixelValue::zero(),
                top_right: PixelValue::zero(),
                bottom_left: PixelValue::zero(),
                bottom_right: PixelValue::zero(),
            },
        );
    }

    /// Helper function to paint a table row's background and then its cells' backgrounds
    /// Layer 5: Row background
    /// Layer 6: Cell backgrounds (painted after row, so they appear on top)
    fn paint_table_row_and_cells(&self, builder: &mut DisplayListBuilder, row_idx: usize) {
        // Layer 5: the row's background, over the row's box (a row spans the
        // grid's columns, fc.rs `place_table_grid_boxes`).
        self.paint_element_background(builder, row_idx);

        // Layer 6: Paint cell backgrounds (topmost layer)
        if let Some(_node) = self.positioned_tree.tree.get(LayoutNodeId::new(row_idx)) {
            for &cell_idx in self.positioned_tree.tree.children(row_idx) {
                self.paint_element_background(builder, cell_idx);
            }
        }
    }

    /// Helper function to paint an element's background (used for all table elements)
    /// Reads background-color and border-radius from CSS properties and emits `push_rect()`
    fn paint_element_background(&self, builder: &mut DisplayListBuilder, node_index: usize) {
        if self.cell_is_hidden_empty(node_index) {
            return;
        }
        let Some(paint_rect) = self.get_paint_rect(node_index) else {
            return;
        };

        let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(node_index)) else {
            return;
        };
        let Some(dom_id) = node.dom_node_id else {
            return;
        };

        let styled_node_state = self.get_styled_node_state(dom_id);
        let bg_color = get_background_color(self.ctx.styled_dom, dom_id, &styled_node_state);

        // Only paint if background color has alpha > 0 (optimization)
        if bg_color.a == 0 {
            return;
        }

        let element_size = PhysicalSizeImport {
            width: paint_rect.size.width,
            height: paint_rect.size.height,
        };
        let border_radius = get_border_radius(
            self.ctx.styled_dom,
            dom_id,
            &styled_node_state,
            element_size,
            self.ctx.viewport_size,
        );

        builder.push_rect(paint_rect, bg_color, border_radius);
    }

    /// Emits drawing commands for the foreground content, including hit-test areas and scrollbars.
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse
                                     // routine (one branch per case)
    fn paint_node_content(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
    ) -> Result<()> {
        let _p = crate::probe::Probe::span("dl_content");
        // ENGINE-LEVEL PLACEHOLDER (`placeholder` attribute): painted here,
        // never modelled as a DOM node, so it cannot intercept clicks, own
        // clusters an editing consumer could seat a caret in, or latch a
        // stale visibility override - (empty && unfocused) is recomputed
        // from scratch on every build.
        //
        // Emitted OUTSIDE the cached content run, and BEFORE the copy: the
        // run recorded while the host was empty carries the prompt item, and
        // `try_copy_cached_run` replays a run wholesale - so a cached copy
        // re-emitted the prompt over text the user had just typed (device
        // report, 2026-08-31). Kept out of the cache, the prompt is decided
        // fresh on every emission, cached run or not.
        if let Some(rect) = self.get_paint_rect(node_index) {
            self.maybe_paint_placeholder_prompt(builder, node_index, &rect);
        }
        if self.try_copy_cached_run(builder, node_index, EmitPhase::Content) {
            return Ok(());
        }
        builder.set_current_layout(Some((node_index, EmitPhase::Content)));
        let result = self.paint_node_content_inner(builder, node_index);
        builder.set_current_layout(None);
        result
    }

    fn paint_node_content_inner(
        &mut self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
    ) -> Result<()> {
        // CSS 2.2 §11.2: visibility:hidden — skip painting content for hidden nodes.
        if self.is_node_hidden(node_index) {
            return Ok(());
        }

        let node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        let node_warm = self
            .positioned_tree
            .tree
            .warm(LayoutNodeId::new(node_index));

        // Set current node for node mapping (for pagination break properties)
        builder.set_current_node(node.dom_node_id);

        let Some(mut paint_rect) = self.get_paint_rect(node_index) else {
            return Ok(());
        };

        // The lines this box paints: a paragraph broken across regions
        // paints the lines of its part in the region being painted.
        let inline_layout = self.inline_layout_to_paint(node_index);

        // For text nodes (with inline layout), the used_size might be 0x0.
        // In this case, compute the bounds from the inline layout result.
        if paint_rect.size.width == 0.0 || paint_rect.size.height == 0.0 {
            if let Some(cached_layout) = inline_layout {
                let content_bounds = cached_layout.layout.bounds();
                paint_rect.size.width = content_bounds.width;
                paint_rect.size.height = content_bounds.height;
            }
        }

        // Add a hit-test area for this node if it's interactive.
        // NOTE: For scrollable containers (overflow: scroll/auto), the hit-test area
        // was already pushed in generate_for_stacking_context BEFORE the scroll frame,
        // so we skip it here to avoid duplicate hit-test areas that would scroll with content.
        if let Some(tag_id) = self.tag_id_of(node.dom_node_id) {
            let is_scrollable = if let Some(dom_id) = node.dom_node_id {
                let styled_node_state = self.get_styled_node_state(dom_id);
                let overflow_x = get_overflow_x(self.ctx.styled_dom, dom_id, &styled_node_state);
                let overflow_y = get_overflow_y(self.ctx.styled_dom, dom_id, &styled_node_state);
                overflow_x.is_scroll() || overflow_y.is_scroll()
            } else {
                false
            };

            // Push hit-test area for this node ONLY if it's not a scrollable container.
            // Scrollable containers already have their hit-test area pushed BEFORE the scroll frame
            // in generate_for_stacking_context, ensuring the hit-test stays stationary in parent
            // space while content scrolls. Pushing it again here would create a
            // duplicate that scrolls with content, causing hit-test failures when
            // scrolled to the bottom.
            if !is_scrollable {
                builder.push_hit_test_area(paint_rect, tag_id);
            }
        }

        // Paint the node's visible content.
        if let Some(cached_layout) = inline_layout {
            let inline_layout = &cached_layout.layout;
            // (d6h) Dense-aware count: the stored sparse may be the
            // retirement sentinel; logs should report the real content.
            let logged_item_count = cached_layout
                .dense
                .as_deref()
                .filter(|d| !d.clusters.is_empty())
                .map_or(inline_layout.items.len(), |d| d.clusters.len());
            debug_info!(
                self.ctx,
                "[paint_node] node {} has inline_layout with {} items",
                node_index,
                logged_item_count
            );

            if let Some(dom_id) = node.dom_node_id {
                let node_type = &self.ctx.styled_dom.node_data.as_container()[dom_id];
                debug_info!(
                    self.ctx,
                    "Painting inline content for node {} ({:?}) at {:?}, {} layout items",
                    node_index,
                    node_type.get_node_type(),
                    paint_rect,
                    logged_item_count
                );
            }

            // paint_rect is the border-box, but inline layout positions are relative to
            // content-box. Use type-safe conversion to make this clear and avoid manual
            // calculations.
            let border_box = BorderBoxRect(paint_rect);
            let nbp = node.box_props.unpack();
            let mut content_box_rect = border_box.to_content_box(&nbp.padding, &nbp.border).rect();

            // Save the viewport-sized content box for clipping BEFORE expanding
            // to full scroll content size. Text must be clipped to the viewport
            // when overflow is hidden/scroll/auto, not to the full content size.
            let mut viewport_clip_rect = content_box_rect;
            let own_content_width = content_box_rect.size.width;

            // `position: relative` on an inline box moves the runs of its
            // text (CSS 2.2 9.4.3) - percentages against this content box,
            // the IFC root's own box being the containing block.
            let run_shifts = self.inline_run_shifts(
                node_index,
                &cached_layout.glyph_runs,
                content_box_rect.size,
            );

            // For scrollable containers, extend the content rect to the full content size.
            // The scroll frame handles clipping - we need to paint ALL content, not just
            // what fits in the viewport. Otherwise glyphs beyond the viewport are not rendered.
            // The part of a paragraph a region holds reaches as far as its own
            // lines, not as far as the whole paragraph does.
            let content_size = if let RegionPart::Part(_) = self.region_part(node_index) {
                let lines = cached_layout.materialized().bounds();
                LogicalSize::new(lines.x + lines.width, lines.y + lines.height)
            } else {
                get_scroll_content_size(
                    node,
                    node_warm,
                    self.ctx.settings().dense_text == crate::settings::DenseTextMode::Verify,
                )
            };
            if content_size.height > content_box_rect.size.height {
                content_box_rect.size.height = content_size.height;
            }
            if content_size.width > content_box_rect.size.width {
                content_box_rect.size.width = content_size.width;
            }

            // An overflow-VISIBLE axis does not clip its own inline content:
            // the ink paints past the box and only the nearest clipping
            // ANCESTOR (scroll frame / overflow clip) bounds it. The tight
            // box here was wrong twice over for such a node — the renderer
            // paints those glyphs anyway, and `Text::visual_bounds()` clamps
            // its DAMAGE into this rect. After a text edit grew an IFC past
            // its stale box (`used_size` only catches up on the next
            // relayout), every moved line's pixels lay outside the clamp and
            // the incremental present never repainted them — the TextArea's
            // garbled-lines-below-the-Enter bug. Per axis: only an axis that
            // actually clips (hidden/scroll/auto) keeps the viewport bound;
            // a visible axis takes the full content extent computed above,
            // which `reshape_text_node` keeps fresh between relayouts.
            // The lines, for pagination: `viewport_clip_rect` as it leaves the
            // block below, before the vertical ink allowance.
            let line_box_rect: LogicalRect;
            {
                // Per axis: does this box clip its inline content? An
                // ANONYMOUS box (the wrapper of text beside blocks) has no
                // DOM node and `overflow` keeps its initial `visible` there:
                // it clips nothing. It used to skip everything below - the
                // ink allowance, a hanging marker, a grown IFC - and cut the
                // anti-aliased left edge of its first glyph at the box (WPT
                // text-decoration-propagation-04: "dolor" one pixel short of
                // the same line in a div).
                let (clips_x, clips_y) = node.dom_node_id.map_or((false, false), |dom_id| {
                    let st = self.get_styled_node_state(dom_id);
                    let clips = |ov: crate::solver3::getters::MultiValue<LayoutOverflow>| {
                        matches!(
                            ov,
                            crate::solver3::getters::MultiValue::Exact(
                                LayoutOverflow::Hidden
                                    | LayoutOverflow::Scroll
                                    | LayoutOverflow::Auto
                            )
                        )
                    };
                    (
                        clips(get_overflow_x(self.ctx.styled_dom, dom_id, &st)),
                        clips(get_overflow_y(self.ctx.styled_dom, dom_id, &st)),
                    )
                });
                // `content_box_rect` was extended to `get_scroll_content_size`,
                // which floors at the node's own BORDER box (`used_size`): for
                // a padded box with nothing overflowing it is padding-box tall
                // while its origin stays at the content box, so the clip ran
                // `padding-top` pixels past the box. A box's own padding and
                // border are not overflow — only an extent beyond the border
                // box is (the grown IFC above); otherwise the tight content
                // box stands. (azul#478: every `td { padding: 3px }` clip
                // reached into the next row, the rows' page-break avoid-ranges
                // overlapped, and the break climbed a third of the page.)
                let own_box = node.used_size.unwrap_or_default();
                if !clips_x
                    && content_size.width > own_box.width + 0.01
                {
                    viewport_clip_rect.size.width = content_box_rect.size.width;
                }
                if !clips_y
                    && content_size.height > own_box.height + 0.01
                {
                    viewport_clip_rect.size.height = content_box_rect.size.height;
                }
                // Ink BEFORE the start edges, on a visible axis: an OUTSIDE
                // list marker hangs in the padding gutter at a negative inline
                // offset (`position_one_line`'s `marker_pen`), and the growth
                // above only reaches toward the end edges. Every text item of
                // this IFC carries this clip, so the marker lay outside its
                // own item's clip: WebRender clipped it away, and so did the
                // CPU's pre-blended LCD tile path - except where the digit's
                // and the dot's tiles overlapped and the run fell back to the
                // unclipped sweep ("2." painted, "1." and every bullet did
                // not: AzMail samples 02 and 08). `unclipped_bounds` is
                // content-box relative and encloses every positioned item.
                // Read from the CACHED layout's own record: under dense-text
                // retention `cached_layout.layout` is the shared empty
                // sentinel, whose overflow is the default - read there, the
                // ink began at 0 and this never fired (the marker of every
                // `<li>` stayed clipped in the default build).
                let ink = cached_layout.overflow.unclipped_bounds;
                if !clips_x && ink.x < 0.0 {
                    viewport_clip_rect.origin.x += ink.x;
                    viewport_clip_rect.size.width -= ink.x;
                }
                if !clips_y && ink.y < 0.0 {
                    viewport_clip_rect.origin.y += ink.y;
                    viewport_clip_rect.size.height -= ink.y;
                }
                // Glyph INK reaches past the advances the layout measures -
                // a side bearing, the anti-aliased edge of the last glyph,
                // an italic overhang - and a box shrink-wrapped to its text
                // (a table cell, an inline-block) ends exactly at the last
                // advance: on a visible x axis the run was cut there, the
                // right edge of a cell's last "b" one pixel short (WPT
                // anonymous-table-ws-001, table-width-s). One em of the
                // largest run each side, the allowance the text damage
                // (`visual_bounds`) pads with. Horizontal only: a text
                // clip's VERTICAL extent is its lines', which the page
                // breaks read (azul#478 above).
                if !clips_x {
                    let em = cached_layout
                        .glyph_runs
                        .iter()
                        .map(|run| run.font_size_px)
                        .fold(0.0f32, f32::max);
                    if em.is_finite() && em > 0.0 {
                        viewport_clip_rect.origin.x -= em;
                        viewport_clip_rect.size.width += em * 2.0;
                    }
                }
                // The runs a relatively positioned inline box moves paint as
                // far past that ink as it moved them (a visible axis only).
                if let Some(shifts) = run_shifts.as_deref() {
                    let (lo, hi) = shifts.iter().fold(
                        (LogicalPosition::zero(), LogicalPosition::zero()),
                        |(lo, hi), s| {
                            (
                                LogicalPosition::new(lo.x.min(s.x), lo.y.min(s.y)),
                                LogicalPosition::new(hi.x.max(s.x), hi.y.max(s.y)),
                            )
                        },
                    );
                    if !clips_x {
                        viewport_clip_rect.origin.x += lo.x;
                        viewport_clip_rect.size.width += hi.x - lo.x;
                    }
                    if !clips_y {
                        viewport_clip_rect.origin.y += lo.y;
                        viewport_clip_rect.size.height += hi.y - lo.y;
                    }
                }
                // Everything above describes where the LINES are, which is what
                // the page breaks read off a text item (azul#478).
                line_box_rect = viewport_clip_rect;
                // Glyph ink reaches past the line box as well as past the
                // advances: with `line-height: 1` the descent of most faces lies
                // below it, and a glyph taller than its line (a display face, a
                // music symbol, stacked marks) above and below. On a visible y
                // axis nothing of that may be cut; the CPU renderer cut it at
                // the line box, the descenders of `g j p q y` first. The same
                // 1.5em as `visual_bounds` allows above the baseline, on both
                // sides. This is the PAINT clip only - the lines keep their box.
                if !clips_y {
                    let em = cached_layout
                        .glyph_runs
                        .iter()
                        .map(|run| run.font_size_px)
                        .fold(0.0f32, f32::max);
                    if em.is_finite() && em > 0.0 {
                        viewport_clip_rect.origin.y -= em * 1.5;
                        viewport_clip_rect.size.height += em * 3.0;
                    }
                }
            }

            // Check for text-shadow and wrap inline content with push/pop shadow
            let mut pushed_text_shadow = false;
            if let Some(dom_id) = node.dom_node_id {
                let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
                let node_state =
                    &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
                if let Some(shadow_val) = self
                    .ctx
                    .styled_dom
                    .css_property_cache
                    .ptr
                    .get_text_shadow(node_data, &dom_id, node_state)
                {
                    if let Some(shadow) = shadow_val.get_property() {
                        // A `system:` shadow colour resolved against the
                        // cascade's theme, like every other colour handed on.
                        let mut shadow =
                            super::getters::system_colors_resolved(self.ctx.styled_dom, **shadow);
                        // Pressed text catches the light on the side away
                        // from it: its 1px highlight turns with the light.
                        if super::getters::light_followers(self.ctx.styled_dom, dom_id, node_state).1 {
                            let (light, origin) = azul_core::light::current_light_frame();
                            let at = [
                                origin[0] + content_box_rect.origin.x + content_box_rect.size.width * 0.5,
                                origin[1] + content_box_rect.origin.y + content_box_rect.size.height * 0.5,
                            ];
                            shadow = super::getters::shadow_following_light(shadow, &light, at, false);
                        }
                        builder.push_item(DisplayListItem::PushTextShadow { shadow });
                        pushed_text_shadow = true;
                    }
                }
            }

            // `text-overflow: ellipsis`: cut at the box's own content edge
            // (`content_box_rect` may have grown to the scrolled extent).
            let ellipsis = node.dom_node_id.and_then(|dom_id| {
                self.text_overflow_ellipsis(
                    dom_id,
                    inline_layout,
                    cached_layout.dense.as_deref(),
                    cached_layout.overflow.line_clamped,
                    own_content_width,
                )
            });

            self.paint_inline_content(
                builder,
                content_box_rect,
                viewport_clip_rect,
                line_box_rect,
                inline_layout,
                cached_layout.dense.as_deref(),
                &cached_layout.payload,
                &cached_layout.glyph_runs,
                run_shifts.as_deref(),
                node_index,
                ellipsis.as_ref(),
            );

            if pushed_text_shadow {
                builder.push_item(DisplayListItem::PopTextShadow);
            }
        } else if let Some(dom_id) = node.dom_node_id {
            // +spec:replaced-elements:edd21b - block-level replaced element painted atomically per
            // E.2 +spec:replaced-elements:516b2a - replaced content painted atomically
            // in painting order This node might be a simple replaced element, like an
            // <img> tag. Content resolves overlay→DOM: a runtime-swapped image or
            // produced callback frame (overlay) wins over the immutable DOM's ImageRef.
            let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            let svg_image = matches!(node_data.get_node_type(), NodeType::SvgImage(_));
            if svg_image || matches!(node_data.get_node_type(), NodeType::Image(_)) {
                if let Some(image_ref) = self.ctx.resolved_content().image_for_paint(dom_id) {
                    // An SVG `<image>` draws where its attributes put it in
                    // its `<svg>` (`solver3::svg::image_rect`); its box is the
                    // `<svg>`'s viewport.
                    let paint_rect = if svg_image {
                        let size = image_ref.get_size();
                        match super::svg::image_rect(
                            self.ctx.styled_dom,
                            dom_id,
                            paint_rect,
                            (size.width, size.height),
                        ) {
                            Some(rect) => rect,
                            None => return Ok(()),
                        }
                    } else {
                        paint_rect
                    };
                    debug_info!(
                        self.ctx,
                        "Painting image for node {} at {:?}",
                        node_index,
                        paint_rect
                    );
                    // Get border-radius so the compositor can clip the image to rounded corners
                    let styled_node_state = self.get_styled_node_state(dom_id);
                    let element_size = PhysicalSizeImport {
                        width: paint_rect.size.width,
                        height: paint_rect.size.height,
                    };
                    let border_radius = get_border_radius(
                        self.ctx.styled_dom,
                        dom_id,
                        &styled_node_state,
                        element_size,
                        self.ctx.viewport_size,
                    );
                    // Store the ImageRef directly in the display list
                    builder.push_image(paint_rect, image_ref, border_radius);
                }
            }
        }

        Ok(())
    }

    /// Paints the `placeholder` attribute's prompt for an EMPTY, unfocused
    /// contenteditable host: the host's own resolved style at half alpha,
    /// one line at the content-box origin, clipped to the content box.
    ///
    /// Deliberately NOT a DOM node: no hit area, no clusters, no focus
    /// participation, no show/hide state - the overlay-`<p>` design this
    /// replaces intercepted clicks meant for the editable and its
    /// imperative visibility toggles latched (`TextArea`'s prompt never
    /// returned after blur, 2026-08-31).
    #[cfg(feature = "text_layout")]
    #[allow(clippy::cast_precision_loss)]
    fn maybe_paint_placeholder_prompt(
        &self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
        paint_rect: &LogicalRect,
    ) {
        let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(node_index)) else {
            return;
        };
        let Some(dom_id) = node.dom_node_id else {
            return;
        };
        let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
        let Some(text) = node_data.get_placeholder() else {
            return;
        };

        if text.trim().is_empty() {
            return;
        }
        if !super::getters::is_node_contenteditable_inherited(self.ctx.styled_dom, dom_id) {
            return;
        }

        // Only an EMPTY host shows its prompt, and "empty" is asked of the
        // CONTENT, not of the layout: an earlier version read
        // `inline_layout_result` and treated its ABSENCE as emptiness, so a
        // filled but defocused field painted the prompt UNDER its own text.
        //
        // The question is asked of the EDITING HOST, not of the node holding
        // the attribute. A live edit is recorded against the host (the
        // focused contenteditable container), while the attribute rides on
        // the value line inside it - so a check that only looked at the
        // attribute's node and its descendants never saw the text the user
        // had just typed, and the prompt painted over it (device report,
        // 2026-08-31). Walk UP to the host, then check the host and its
        // whole subtree, resolving overlay-then-DOM the way the a11y tree
        // and the exporters do, so an uncommitted edit counts immediately.
        let resolved = self.ctx.resolved_content();
        let hierarchy = self.ctx.styled_dom.node_hierarchy.as_container();
        let node_data = self.ctx.styled_dom.node_data.as_container();
        let host = {
            let mut h = dom_id;
            loop {
                if node_data
                    .get(h)
                    .is_some_and(azul_core::dom::NodeData::is_contenteditable)
                {
                    break h;
                }
                match hierarchy
                    .get(h)
                    .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
                {
                    Some(p) => h = p,
                    None => break dom_id,
                }
            }
        };
        let has_text = |n: NodeId| {
            resolved
                .text_for_node(n)
                .is_some_and(|t| !t.trim().is_empty())
        };
        let mut content_empty = !has_text(host);
        if content_empty {
            let mut stack = hierarchy
                .get(host)
                .and_then(|h| h.first_child_id(host))
                .into_iter()
                .collect::<Vec<_>>();
            while let Some(n) = stack.pop() {
                if has_text(n) {
                    content_empty = false;
                    break;
                }
                if let Some(h) = hierarchy.get(n) {
                    if let Some(c) = h.first_child_id(n) {
                        stack.push(c);
                    }
                    if let Some(sib) = h.next_sibling_id() {
                        stack.push(sib);
                    }
                }
            }
        }
        if !content_empty {
            return;
        }

        // Focus can sit ABOVE the prompt line (on the editable container) or
        // INSIDE the host (on the very line the pointer hit); either means the
        // field is being edited and the prompt stays hidden.
        if super::getters::is_focus_within_or_above(self.ctx.styled_dom, dom_id)
            || super::getters::is_focus_within_subtree(self.ctx.styled_dom, host)
        {
            return;
        }

        let bp = node.box_props.unpack();
        let content_box = BorderBoxRect(*paint_rect)
            .to_content_box(&bp.padding, &bp.border)
            .rect();
        if content_box.size.width <= 0.0 || content_box.size.height <= 0.0 {
            return;
        }

        // THE PROMPT'S OWN STYLE, through the real cascade: resolve the node
        // with `::placeholder` turned on, so author rules
        // (`.field::placeholder { color: ... }`) and the widgets' inline
        // `on_placeholder(...)` declarations both land here. Everything the
        // rule does not set falls back to the host's own value, which is why
        // an unstyled prompt still inherits the field's font.
        let style = Arc::new(super::getters::get_style_properties_for_state(
            self.ctx.styled_dom,
            dom_id,
            self.ctx.system_style.as_ref(),
            azul_css::props::basic::PhysicalSize {
                width: self.ctx.viewport_size.width,
                height: self.ctx.viewport_size.height,
            },
            &{
                let mut st = self.get_styled_node_state(dom_id);
                st.placeholder = true;
                st
            },
        ));
        // Whether the cascade actually said anything about the prompt's
        // colour. If it did not, the engine keeps its own default (the
        // host's colour at half alpha) rather than painting the value's
        // full-strength colour on top of nothing.
        let prompt_color_declared = self
            .ctx
            .styled_dom
            .css_property_cache
            .ptr
            .get_text_color(
                &self.ctx.styled_dom.node_data.as_container()[dom_id],
                &dom_id,
                &{
                    let mut st = self.get_styled_node_state(dom_id);
                    st.placeholder = true;
                    st
                },
            )
            .is_some();

        let loaded_fonts = self.loaded_fonts();
        let glyphs = text3::cache::shape_placeholder_text(
            text,
            &style,
            &self.ctx.font_manager.font_chain_cache,
            &self.ctx.font_manager.fc_cache,
            &loaded_fonts,
            self.ctx.font_manager.settings,
        );

        if glyphs.is_empty() {
            return;
        }

        // A declared `::placeholder` colour is used verbatim. With none, the
        // default is the host's own colour at half alpha - readable on any
        // theme, with no second colour channel to keep in sync.
        let color = if prompt_color_declared {
            style.color
        } else {
            ColorU {
                a: style.color.a / 2,
                ..style.color
            }
        };

        // One line at the content-box origin: baseline = origin + scaled
        // ascent of the first glyph's face.
        let first = &glyphs[0];
        let upem = f32::from(first.font_metrics.units_per_em.max(1));
        let baseline_y =
            content_box.origin.y + first.font_metrics.ascent / upem * style.font_size_px;

        // The prompt is this node's paint: attribute it to the node (the
        // display list's per-item DOM attribution - hit-testing, damage, a
        // later patch). It is emitted between the node's two cached runs, so
        // it cannot inherit the attribution from the background run: on a
        // PATCHED build (the resize fast path) that run is spliced, and the
        // splice leaves the builder's current node at whatever painted before
        // it - AzMeet's centring div, not the join field's value `<p>`.
        let saved_node = builder.current_node;
        builder.set_current_node(Some(dom_id));

        // Split into per-font runs (fallback can mix faces).
        let mut pen_x = content_box.origin.x;
        let mut run: Vec<GlyphInstance> = Vec::with_capacity(glyphs.len());
        let mut run_hash = first.font_hash;
        for g in &glyphs {
            if g.font_hash != run_hash && !run.is_empty() {
                self.push_run(builder, 
                    core::mem::take(&mut run),
                    self.run_face(
                        run_hash,
                        style.asks_for_synthetic_bold(),
                        style.asks_for_synthetic_italic(),
                    ),
                    style.font_size_px,
                    color,
                    content_box,
                    content_box,
                    None,
                    None,
                );
                run_hash = g.font_hash;
            }
            run.push(GlyphInstance {
                index: u32::from(g.glyph_id),
                point: LogicalPosition {
                    x: pen_x + g.offset.x,
                    y: baseline_y - g.offset.y,
                },
                size: LogicalSize::zero(),
            });
            pen_x += g.advance + g.kerning;
        }
        if !run.is_empty() {
            self.push_run(builder, 
                run,
                self.run_face(
                        run_hash,
                        style.asks_for_synthetic_bold(),
                        style.asks_for_synthetic_italic(),
                    ),
                style.font_size_px,
                color,
                content_box,
                content_box,
                None,
                None,
            );
        }
        builder.set_current_node(saved_node);
    }

    #[cfg(not(feature = "text_layout"))]
    fn maybe_paint_placeholder_prompt(
        &self,
        _builder: &mut DisplayListBuilder,
        _node_index: usize,
        _paint_rect: &LogicalRect,
    ) {
    }

    /// Emits drawing commands for scrollbars. This is called AFTER popping the scroll frame
    /// clip so scrollbars appear on top of content and are not clipped.
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse
                                     // routine (one branch per case)
    /// A scroll container's scrollbars, attributed to the container itself.
    ///
    /// They are painted AFTER the container's children, so without naming
    /// their node they took whatever the builder attributed last: the last
    /// child on a fresh paint, the node before a copied run on the resize fast
    /// path (DL patching) - one scrollbar, two owners, and hit-tests and damage
    /// aimed at a child.
    fn paint_scrollbars(&self, builder: &mut DisplayListBuilder, node_index: usize) -> Result<()> {
        let saved_node = builder.current_node;
        if let Some(node) = self.positioned_tree.tree.get(LayoutNodeId::new(node_index)) {
            builder.set_current_node(node.dom_node_id);
        }
        let result = self.paint_scrollbars_inner(builder, node_index);
        builder.set_current_node(saved_node);
        result
    }

    fn paint_scrollbars_inner(
        &self,
        builder: &mut DisplayListBuilder,
        node_index: usize,
    ) -> Result<()> {
        // CSS 2.2 §11.2: visibility:hidden scroll containers must not paint scrollbars,
        // but their layout space is preserved (already handled by layout).
        if self.is_node_hidden(node_index) {
            return Ok(());
        }

        let node = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;

        let Some(paint_rect) = self.get_paint_rect(node_index) else {
            return Ok(());
        };

        // Check if we need to draw scrollbars for this node.
        let mut scrollbar_info = self
            .positioned_tree
            .tree
            .warm(LayoutNodeId::new(node_index))
            .and_then(|w| w.scrollbar_info)
            .unwrap_or_default();

        // Get node_id for GPU cache lookup and CSS style lookup
        let node_id = node.dom_node_id;

        // THE VIEWPORT'S BAR. CSS Overflow 3 §3.3 gives the root element's
        // overflow to the viewport, so the root's bar belongs to the WINDOW:
        // it runs along the viewport's edge - not along the root's box, which
        // sits inside the page's margins and is as tall as the page - it is
        // an overlay without arrow buttons, and it measures the viewport
        // against the root's margin box. That is the scrollport and extent
        // `register_scroll_nodes` publishes, which is where the pointer finds
        // and drags the bar, and what `update_scrollbar_transforms` moves the
        // thumb along.
        let is_viewport = node_id
            .is_some_and(|nid| crate::solver3::scrollbar::is_viewport_scroller(self.dom_id, nid));

        // A VirtualView is a replaced element with NO flow content, so the
        // layout-side necessity test (`check_scrollbar_necessity`: laid-out
        // content > container) can never fire for it and `overflow: auto` would
        // stay bar-less no matter how large the virtualized document is. The
        // virtual size does reach the display list — the ScrollManager puts the
        // callback's `virtual_scroll_size` into `ScrollPosition::children_rect`,
        // which the thumb geometry below already prefers — so decide from that,
        // through the one function that owns the rule.
        //
        // The answer cannot simply be read off `warm.scrollbar_info` here:
        // `register_scroll_nodes` writes the same amendment back into the tree
        // for the GPU/hit-test consumers, but it runs AFTER this display list is
        // built, and the layout pass that precedes this one has already
        // recomputed `warm.scrollbar_info` from the laid-out sizes.
        if let Some(nid) = node_id {
            if self.ctx.settings().trace_virtual_view_bars
                && self
                    .ctx
                    .styled_dom
                    .node_data
                    .as_container()
                    .get(nid)
                    .is_some_and(azul_core::dom::NodeData::is_virtual_view_node)
            {
                eprintln!(
                    "[vv-bar] nid={nid:?} offsets_hit={} n_offsets={} \
                     reqs_before={scrollbar_info:?}",
                    self.scroll_offsets.contains_key(&nid),
                    self.scroll_offsets.len(),
                );
            }
            if let Some(pos) = self.scroll_offsets.get(&nid) {
                let bp = node.box_props.unpack();
                let border = &bp.border;
                let padding_box_size = LogicalSize::new(
                    (paint_rect.size.width - border.left - border.right).max(0.0),
                    (paint_rect.size.height - border.top - border.bottom).max(0.0),
                );
                let raised = crate::solver3::cache::apply_virtual_scroll_necessity(
                    self.ctx.styled_dom,
                    nid,
                    pos.children_rect.size,
                    padding_box_size,
                    &mut scrollbar_info,
                );
                if self.ctx.settings().trace_virtual_view_bars {
                    eprintln!(
                        "[vv-bar] nid={nid:?} raised={raised} virt={:?} \
                         padbox={padding_box_size:?} reqs_after={scrollbar_info:?}",
                        pos.children_rect.size,
                    );
                }
            }
        }

        // Get CSS scrollbar style for this node (cached per LayoutContext).
        let scrollbar_style = node_id
            .map_or_default(|nid| {
                let node_state =
                    &self.ctx.styled_dom.styled_nodes.as_container()[nid].styled_node_state;
                crate::solver3::getters::get_scrollbar_style_cached(self.ctx, nid, node_state)
            });

        // Skip if scrollbar-width: none - no gutter to paint either. (The bars
        // themselves need no special case: `presence` below is `None` on
        // every axis of such a node, which is how the scroll manager knows
        // there is nothing to press.)
        if matches!(
            scrollbar_style.width_mode,
            azul_css::props::style::scrollbar::LayoutScrollbarWidth::None
        ) {
            return Ok(());
        }

        // +spec:overflow:3dfb2c - when scrollbar gutter is present but scrollbar is not,
        // paint the gutter background as an extension of the padding
        let scrollbar_gutter = node_id
            .and_then(|nid| {
                let node_state =
                    &self.ctx.styled_dom.styled_nodes.as_container()[nid].styled_node_state;
                get_scrollbar_gutter_property(self.ctx.styled_dom, nid, node_state).exact()
            })
            .unwrap_or_default();
        let gutter_is_stable = matches!(
            scrollbar_gutter,
            azul_css::props::layout::overflow::StyleScrollbarGutter::Stable
                | azul_css::props::layout::overflow::StyleScrollbarGutter::StableBothEdges
        );
        let gutter_both_edges = matches!(
            scrollbar_gutter,
            azul_css::props::layout::overflow::StyleScrollbarGutter::StableBothEdges
        );

        if gutter_is_stable {
            let gbp = node.box_props.unpack();
            let border = &gbp.border;
            let gutter_width = scrollbar_style.visual_width_px;
            // Paint gutter as padding extension when scrollbar is absent
            let bg_color = node_id.map_or(ColorU::TRANSPARENT, |nid| {
                let node_state =
                    &self.ctx.styled_dom.styled_nodes.as_container()[nid].styled_node_state;
                get_background_color(self.ctx.styled_dom, nid, node_state)
            });

            if !scrollbar_info.needs_vertical && gutter_width > 0.0 {
                // Right-side gutter (inline-end)
                let gutter_rect = LogicalRect {
                    origin: LogicalPosition::new(
                        paint_rect.origin.x + paint_rect.size.width - border.right - gutter_width,
                        paint_rect.origin.y + border.top,
                    ),
                    size: LogicalSize::new(
                        gutter_width,
                        (paint_rect.size.height - border.top - border.bottom).max(0.0),
                    ),
                };
                builder.push_rect(gutter_rect, bg_color, BorderRadius::default());

                // Both-edges: also paint left-side gutter (inline-start)
                if gutter_both_edges {
                    let left_gutter_rect = LogicalRect {
                        origin: LogicalPosition::new(
                            paint_rect.origin.x + border.left,
                            paint_rect.origin.y + border.top,
                        ),
                        size: LogicalSize::new(
                            gutter_width,
                            (paint_rect.size.height - border.top - border.bottom).max(0.0),
                        ),
                    };
                    builder.push_rect(left_gutter_rect, bg_color, BorderRadius::default());
                }
            }
        }

        // Get border dimensions to position scrollbar inside the border-box
        let sbp = node.box_props.unpack();
        let border = &sbp.border;

        // Get border-radius for potential clipping. The viewport has none:
        // the root's radius rounds the root's box, not the window.
        let container_border_radius = if is_viewport {
            BorderRadius::default()
        } else {
            node_id
                .map_or_default(|nid| {
                    let node_state =
                        &self.ctx.styled_dom.styled_nodes.as_container()[nid].styled_node_state;
                    let element_size = PhysicalSizeImport {
                        width: paint_rect.size.width,
                        height: paint_rect.size.height,
                    };
                    let viewport_size = LogicalSize::new(
                        self.ctx.viewport_size.width,
                        self.ctx.viewport_size.height,
                    );
                    get_border_radius(
                        self.ctx.styled_dom,
                        nid,
                        node_state,
                        element_size,
                        viewport_size,
                    )
                })
        };

        // Calculate the inner rect (content-box) where scrollbars should be placed
        // Scrollbars are positioned inside the border, at the right/bottom edges.
        // The viewport's scrollport is the viewport itself - at the window
        // origin, like the canvas background - the same rect
        // `register_scroll_nodes` publishes as the root's container.
        let inner_rect = if is_viewport {
            LogicalRect::new(LogicalPosition::zero(), self.ctx.viewport_size)
        } else {
            LogicalRect {
                origin: LogicalPosition::new(
                    paint_rect.origin.x + border.left,
                    paint_rect.origin.y + border.top,
                ),
                size: LogicalSize::new(
                    (paint_rect.size.width - border.left - border.right).max(0.0),
                    (paint_rect.size.height - border.top - border.bottom).max(0.0),
                ),
            }
        };

        // Get scroll position for thumb calculation.
        // `children_rect.origin` IS the scroll offset (see
        // `ScrollManager::get_scroll_states_for_dom`); `parent_rect.origin` is
        // an ABSOLUTE window coordinate, so subtracting it here mixed two
        // spaces and started the thumb `container.y` px down its own track for
        // any scroller not at the window origin. The GPU-only scroll path
        // (`GpuStateManager::update_scrollbar_transforms`) feeds the raw
        // `current_offset` into the same geometry fn — these two MUST agree,
        // because the transform written here is the initial value of the key
        // that path later overwrites.
        let (scroll_offset_x, scroll_offset_y) = node_id
            .and_then(|nid| {
                self.scroll_offsets
                    .get(&nid)
                    .map(|pos| (pos.children_rect.origin.x, pos.children_rect.origin.y))
            })
            .unwrap_or((0.0, 0.0));

        // Get content size for thumb proportional sizing
        // Use the node's get_content_size() method which returns the actual content size
        // from overflow_content_size (set during layout) or computes it from text/children.
        // For VirtualView nodes, the virtual_scroll_size (propagated through
        // ScrollPosition.children_rect) is more accurate than the layout-computed content
        // size.
        //
        // NOT for the viewport. `scroll_offsets` is the ScrollManager snapshot
        // taken BEFORE this pass, so it holds what the PREVIOUS layout
        // published - and for the viewport that is the root's margin box at
        // the previous window size - or nothing at all on a window's first
        // pass, where this fell back to the bare content (no margin box). A
        // relayout and a fresh window of the same size painted two different
        // thumbs: real_ribbon_resize_sweep diverged by 6 px at 705, the first
        // width after the root was first published. The viewport's extent is
        // read off THIS layout, by the function registration publishes.
        //
        // Nor for any other box: the snapshot sized the thumb of the pass
        // that GREW a box's content for the content before it, while the
        // press router measured the new one right after this pass - the
        // thumb was drawn one layout late. Every box's extent is read off
        // this layout too, by the rule registration publishes
        // (`LayoutTree::scroll_extent` and the caret gutter,
        // `caret_scroll_extent`). Only a `VirtualView`'s extent is not
        // layout's: its callback publishes it, and the snapshot is where it
        // is (the builder re-runs when a callback changes it mid-pass).
        let is_virtual_view = node_id.is_some_and(|nid| {
            self.ctx
                .styled_dom
                .node_data
                .as_container()
                .get(nid)
                .is_some_and(azul_core::dom::NodeData::is_virtual_view_node)
        });
        let virtual_size = node_id
            .filter(|_| is_virtual_view)
            .and_then(|nid| self.scroll_offsets.get(&nid))
            .map(|pos| pos.children_rect.size);
        let content_size = if let Some(size) = virtual_size {
            size
        } else {
            let extent = self
                .positioned_tree
                .tree
                .scroll_extent(LayoutNodeId::new(node_index), is_viewport);
            match node_id {
                Some(nid) => crate::managers::scroll_registration::caret_scroll_extent(
                    crate::managers::scroll_registration::caret_scroll_node(
                        &self.ctx.cursor_locations,
                    ),
                    self.dom_id,
                    nid,
                    extent,
                ),
                None => extent,
            }
        };

        // The HANDLE's own width, which is not the groove's: Breeze centres a
        // 6px handle in a 21px groove, and Adwaita/macOS inset theirs too.
        // Filling the groove made every azul scrollbar read as a fat pill next
        // to a native one. `None` keeps the old fill-the-groove behaviour.
        let handle_width = scrollbar_style
            .handle_width_px
            .unwrap_or(scrollbar_style.visual_width_px)
            .min(scrollbar_style.visual_width_px)
            .max(1.0);
        // How far in from each side the handle sits, so it stays centred.
        let handle_inset = ((scrollbar_style.visual_width_px - handle_width) / 2.0).max(0.0);
        // Radius comes from the platform; a capsule is the fallback, not a law.
        let thumb_radius = scrollbar_style
            .handle_radius_px
            .unwrap_or(handle_width / 2.0)
            .max(0.0);
        let thumb_border_radius = BorderRadius {
            top_left: thumb_radius,
            top_right: thumb_radius,
            bottom_left: thumb_radius,
            bottom_right: thumb_radius,
        };
        // WHICH bars, how thick, with or without arrow buttons: the one
        // per-axis answer layout resolved from the axis's overflow and this
        // node's style (`ScrollbarRequirements::presence`, amended above for
        // a VirtualView). The scroll manager hit-tests and the GPU updater
        // moves exactly these bars, so a thumb is painted where the pointer
        // grabs it. The viewport's bar is an overlay without buttons: painted
        // with them, its thumb started a button's length below where the
        // pointer grabs it.
        let v_bar = scrollbar_info.presence(ScrollbarOrientation::Vertical);
        let h_bar = scrollbar_info.presence(ScrollbarOrientation::Horizontal);

        if v_bar.is_present() {
            // Look up opacity key from GPU cache for GPU-animated opacity.
            // If a key already exists in the cache from a previous frame, reuse it.
            // Otherwise, create a new unique key. The key will be registered
            // in the GPU cache after layout_document returns (same pattern as
            // transform keys). This ensures the display list ALWAYS has an
            // opacity binding, so GPU-only scroll updates can animate it.
            let opacity_key = node_id.map(|nid| {
                self.gpu_value_cache
                    .and_then(|cache| {
                        cache
                            .scrollbar_v_opacity_keys
                            .get(&(self.dom_id, nid))
                            .copied()
                    })
                    .unwrap_or_else(OpacityKey::unique)
            });

            // Vertical scrollbar: use shared geometry computation
            let v_geom = compute_scrollbar_geometry_with_button_size(
                ScrollbarOrientation::Vertical,
                inner_rect,
                content_size,
                scroll_offset_y,
                v_bar.thickness(),
                h_bar.is_present(),
                v_bar.button_size(),
            );

            // Position thumb after the top button; GPU transform moves it within usable track
            // Inset horizontally so the handle is CENTRED in the groove
            // rather than filling it (Breeze: 6px handle, 21px groove).
            let thumb_bounds = LogicalRect {
                origin: LogicalPosition::new(
                    v_geom.track_rect.origin.x + handle_inset,
                    v_geom.track_rect.origin.y + v_geom.button_size,
                ),
                size: LogicalSize::new(
                    (v_geom.width_px - 2.0 * handle_inset).max(1.0),
                    v_geom.thumb_length,
                ),
            };

            // Look up transform key from GPU cache for GPU-animated thumb positioning.
            // If a key already exists in the cache from a previous frame, reuse it.
            // Otherwise, create a new unique key. The key will be registered
            // in the GPU cache after layout_document returns.
            let thumb_transform_key = node_id.map(|nid| {
                self.gpu_value_cache
                    .and_then(|cache| cache.transform_keys.get(&nid).copied())
                    .unwrap_or_else(TransformKey::unique)
            });

            // Initial transform: translate thumb within usable region.
            // Quantised — see `quantize_thumb_offset`; the GPU updater that
            // overwrites this value rounds identically.
            let thumb_initial_transform = ComputedTransform3D::new_translation(
                0.0,
                crate::solver3::scrollbar::quantize_thumb_offset(v_geom.thumb_offset),
                0.0,
            );

            // Generate hit-test ID for vertical scrollbar thumb
            let hit_id = node_id
                .map(|nid| azul_core::hit_test::ScrollbarHitId::VerticalThumb(self.dom_id, nid));

            // Buttons at top/bottom of track (only a classic bar has them)
            let (button_decrement_bounds, button_increment_bounds) =
                if v_geom.button_size > 0.0 {
                    (
                        Some(LogicalRect {
                            origin: v_geom.track_rect.origin,
                            size: LogicalSize::new(v_geom.button_size, v_geom.button_size),
                        }),
                        Some(LogicalRect {
                            origin: LogicalPosition::new(
                                v_geom.track_rect.origin.x,
                                v_geom.track_rect.origin.y + v_geom.track_rect.size.height
                                    - v_geom.button_size,
                            ),
                            size: LogicalSize::new(v_geom.button_size, v_geom.button_size),
                        }),
                    )
                } else {
                    (None, None)
                };
            builder.push_scrollbar_styled(ScrollbarDrawInfo {
                bounds: v_geom.track_rect.into(),
                orientation: ScrollbarOrientation::Vertical,
                track_bounds: v_geom.track_rect.into(),
                track_color: scrollbar_style.track_color,
                thumb_bounds: thumb_bounds.into(),
                thumb_color: scrollbar_style.thumb_color,
                thumb_border_radius,
                button_decrement_bounds: button_decrement_bounds.map(Into::into),
                button_increment_bounds: button_increment_bounds.map(Into::into),
                button_color: scrollbar_style.button_color,
                opacity_key,
                thumb_transform_key,
                thumb_initial_transform,
                hit_id,
                clip_to_container_border: scrollbar_style.clip_to_container_border,
                container_border_radius,
                visibility: scrollbar_style.visibility,
            });
        }

        if h_bar.is_present() {
            // Look up horizontal opacity key from GPU cache (same pattern as vertical).
            let opacity_key = node_id.map(|nid| {
                self.gpu_value_cache
                    .and_then(|cache| {
                        cache
                            .scrollbar_h_opacity_keys
                            .get(&(self.dom_id, nid))
                            .copied()
                    })
                    .unwrap_or_else(OpacityKey::unique)
            });

            // Horizontal scrollbar: use shared geometry computation
            let h_geom = compute_scrollbar_geometry_with_button_size(
                ScrollbarOrientation::Horizontal,
                inner_rect,
                content_size,
                scroll_offset_x,
                h_bar.thickness(),
                v_bar.is_present(),
                h_bar.button_size(),
            );

            // Position thumb after the left button; GPU transform moves it within usable track
            // Same inset on the other axis: the handle is centred in the groove.
            let thumb_bounds = LogicalRect {
                origin: LogicalPosition::new(
                    h_geom.track_rect.origin.x + h_geom.button_size,
                    h_geom.track_rect.origin.y + handle_inset,
                ),
                size: LogicalSize::new(
                    h_geom.thumb_length,
                    (h_geom.width_px - 2.0 * handle_inset).max(1.0),
                ),
            };

            // Look up horizontal transform key from GPU cache for GPU-animated thumb positioning.
            let thumb_transform_key = node_id.map(|nid| {
                self.gpu_value_cache
                    .and_then(|cache| cache.h_transform_keys.get(&nid).copied())
                    .unwrap_or_else(TransformKey::unique)
            });
            let thumb_initial_transform = ComputedTransform3D::new_translation(
                crate::solver3::scrollbar::quantize_thumb_offset(h_geom.thumb_offset),
                0.0,
                0.0,
            );

            // Generate hit-test ID for horizontal scrollbar thumb
            let hit_id = node_id
                .map(|nid| azul_core::hit_test::ScrollbarHitId::HorizontalThumb(self.dom_id, nid));

            // Buttons at left/right of track (only a classic bar has them)
            let (button_decrement_bounds, button_increment_bounds) =
                if h_geom.button_size > 0.0 {
                    (
                        Some(LogicalRect {
                            origin: h_geom.track_rect.origin,
                            size: LogicalSize::new(h_geom.button_size, h_geom.button_size),
                        }),
                        Some(LogicalRect {
                            origin: LogicalPosition::new(
                                h_geom.track_rect.origin.x + h_geom.track_rect.size.width
                                    - h_geom.button_size,
                                h_geom.track_rect.origin.y,
                            ),
                            size: LogicalSize::new(h_geom.button_size, h_geom.button_size),
                        }),
                    )
                } else {
                    (None, None)
                };
            builder.push_scrollbar_styled(ScrollbarDrawInfo {
                bounds: h_geom.track_rect.into(),
                orientation: ScrollbarOrientation::Horizontal,
                track_bounds: h_geom.track_rect.into(),
                track_color: scrollbar_style.track_color,
                thumb_bounds: thumb_bounds.into(),
                thumb_color: scrollbar_style.thumb_color,
                thumb_border_radius,
                button_decrement_bounds: button_decrement_bounds.map(Into::into),
                button_increment_bounds: button_increment_bounds.map(Into::into),
                button_color: scrollbar_style.button_color,
                opacity_key,
                thumb_transform_key,
                thumb_initial_transform,
                hit_id,
                clip_to_container_border: scrollbar_style.clip_to_container_border,
                container_border_radius,
                visibility: scrollbar_style.visibility,
            });
        }

        Ok(())
    }

    /// How far `position: relative` moves each glyph run of the inline
    /// layout of IFC root `node_index`, parallel to `glyph_runs`: the
    /// `positioning::inline_relative_offset` of the run's text node, the
    /// percentages against `cb_size` (the IFC root's content box). `None`
    /// when no run moves - the common case, no allocation. The relative pass
    /// moves boxes; the text of an inline box is painted from these runs and
    /// the line layout, which it never reaches (pdfocr engine issue 2).
    fn inline_run_shifts(
        &self,
        node_index: usize,
        glyph_runs: &[text3::glyphs::CompactGlyphRun],
        cb_size: LogicalSize,
    ) -> Option<Vec<LogicalPosition>> {
        let ifc_root = super::fc::ifc_root_style_dom_id(self.positioned_tree.tree, node_index)?;
        let mut shifts: Option<Vec<LogicalPosition>> = None;
        // Consecutive runs of one text node (a line break, a font fallback)
        // share its shift: resolved once.
        let mut last: Option<(NodeId, LogicalPosition)> = None;
        for (i, run) in glyph_runs.iter().enumerate() {
            let Some(source) = run.source_node_id else {
                continue;
            };
            let shift = match last {
                Some((node, shift)) if node == source => shift,
                _ => {
                    let shift = super::positioning::inline_relative_offset(
                        self.ctx.styled_dom,
                        source,
                        ifc_root,
                        cb_size,
                        self.ctx.viewport_size,
                    );
                    last = Some((source, shift));
                    shift
                }
            };
            if shift.x != 0.0 || shift.y != 0.0 {
                shifts.get_or_insert_with(|| vec![LogicalPosition::zero(); glyph_runs.len()])[i] =
                    shift;
            }
        }
        shifts
    }

    /// The ellipses of the IFC rooted at `dom_id`, whose content box is
    /// `content_width` wide: the ellipsis, shaped in the root's style, and
    /// the lines it ends. Two rules put one there:
    ///
    /// - `text-overflow: ellipsis` (CSS Overflow 3 §3.1) on every line that runs past the end edge
    ///   - where the root asks for it (decided without a cascade walk wherever no node of the DOM
    ///   declares the property) and its inline axis clips (`overflow-x: visible` has no end edge to
    ///   cut at);
    /// - `line-clamp` on the last line it keeps, where it dropped lines after it (CSS Overflow 4
    ///   `block-ellipsis: auto`, as Chrome's `-webkit-line-clamp` draws it).
    ///
    /// `clamped` comes from the cached layout's own overflow record: under
    /// dense-text retention `layout` is the shared empty sentinel, whose
    /// overflow never says the lines were clamped.
    ///
    /// `None` when neither applies, or the lines are not left-to-right
    /// horizontal ones.
    fn text_overflow_ellipsis(
        &self,
        dom_id: NodeId,
        layout: &UnifiedLayout,
        dense: Option<&text3::dense::DenseText>,
        clamped: bool,
        content_width: f32,
    ) -> Option<TextOverflowEllipsis> {
        use azul_css::props::{
            layout::{overflow::StyleTextOverflow, wrapping::LayoutWritingMode},
            style::text::StyleDirection,
        };

        use crate::solver3::getters::{
            get_direction_property, get_text_overflow_property, get_writing_mode, MultiValue,
        };

        let sd = self.ctx.styled_dom;
        let state = self.get_styled_node_state(dom_id);
        let declared = sd
            .css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .is_none_or(|cc| {
                cc.dom_declared_flags & azul_css::compact_cache::DOM_HAS_TEXT_OVERFLOW != 0
            });
        let text_overflow = declared
            && matches!(
                get_text_overflow_property(sd, dom_id, &state),
                MultiValue::Exact(StyleTextOverflow::Ellipsis)
            )
            && matches!(
                get_overflow_x(sd, dom_id, &state),
                MultiValue::Exact(
                    LayoutOverflow::Hidden
                        | LayoutOverflow::Scroll
                        | LayoutOverflow::Auto
                        | LayoutOverflow::Clip
                )
            );
        if !text_overflow && !clamped {
            return None;
        }
        if matches!(
            get_direction_property(sd, dom_id, &state),
            MultiValue::Exact(StyleDirection::Rtl)
        ) || matches!(
            get_writing_mode(sd, dom_id, &state),
            MultiValue::Exact(mode) if mode != LayoutWritingMode::HorizontalTb
        ) {
            return None;
        }
        // Under dense-text retention the stored items are the empty sentinel.
        let expanded;
        let items: &[PositionedItem] = if layout.items.is_empty() {
            expanded = dense?.to_unified_items();
            &expanded
        } else {
            &layout.items
        };
        // Most clipped boxes fit their text: nothing to shape. (The same edge
        // `ellipsis_cuts` cuts by: a line it would not cut is not shaped for.)
        if !clamped && !items.iter().any(|item| pen_after(item) > content_width + 0.5) {
            return None;
        }
        // (No memo of the font stacks: a clamped box's ellipsis is no hot path.)
        let style = Arc::new(super::getters::get_style_properties_with(
            None,
            sd,
            dom_id,
            self.ctx.system_style.as_ref(),
            azul_css::props::basic::PhysicalSize {
                width: self.ctx.viewport_size.width,
                height: self.ctx.viewport_size.height,
            },
        ));
        let loaded_fonts = self.loaded_fonts();
        let glyphs = text3::cache::shape_ellipsis(
            &style,
            &self.ctx.font_manager.font_chain_cache,
            &self.ctx.font_manager.fc_cache,
            &loaded_fonts,
            self.ctx.font_manager.settings,
        );
        if glyphs.is_empty() {
            return None;
        }
        let advance: f32 = glyphs.iter().map(|g| g.advance + g.kerning).sum();
        let mut cuts = if text_overflow {
            ellipsis_cuts(items, content_width, advance)
        } else {
            Vec::new()
        };
        if let Some(last) = clamped
            .then(|| line_clamp_cut(items, content_width, advance))
            .flatten()
        {
            // The clamp's cut of the last line replaces a text-overflow one:
            // either ends the line in the one ellipsis.
            cuts.retain(|cut| cut.bottom < last.top + 0.5 || cut.top > last.bottom - 0.5);
            cuts.push(last);
        }
        if cuts.is_empty() {
            return None;
        }
        Some(TextOverflowEllipsis {
            glyphs,
            font_size_px: style.font_size_px,
            asks_for_bold: style.asks_for_synthetic_bold(),
            asks_for_italic: style.asks_for_synthetic_italic(),
            color: super::getters::get_used_text_color(sd, dom_id, &state),
            cuts,
        })
    }

    /// Paints the ellipsis at the end of every line `ellipsis` cuts (the
    /// glyphs it replaces are left out of the runs), the content box's top
    /// left at `origin`.
    fn paint_ellipses(
        &self,
        builder: &mut DisplayListBuilder,
        ellipsis: &TextOverflowEllipsis,
        origin: LogicalPosition,
        clip_rect: LogicalRect,
        source_node_index: usize,
        uniform_bg: Option<(ColorU, WindowLogicalRect)>,
    ) {
        for cut in &ellipsis.cuts {
            let mut pen_x = origin.x + cut.x;
            let baseline_y = origin.y + cut.baseline;
            // One run per face (the ellipsis may come from a fallback face).
            let mut run: Vec<GlyphInstance> = Vec::with_capacity(ellipsis.glyphs.len());
            let mut run_hash = ellipsis.glyphs.first().map_or(0, |g| g.font_hash);
            for g in &ellipsis.glyphs {
                if g.font_hash != run_hash && !run.is_empty() {
                    self.push_run(builder, 
                        core::mem::take(&mut run),
                        self.run_face(
                            run_hash,
                            ellipsis.asks_for_bold,
                            ellipsis.asks_for_italic,
                        ),
                        ellipsis.font_size_px,
                        ellipsis.color,
                        clip_rect,
                        clip_rect,
                        Some(source_node_index),
                        uniform_bg,
                    );
                    run_hash = g.font_hash;
                }
                run.push(GlyphInstance {
                    index: u32::from(g.glyph_id),
                    point: LogicalPosition::new(pen_x + g.offset.x, baseline_y - g.offset.y),
                    size: LogicalSize::zero(),
                });
                pen_x += g.advance + g.kerning;
            }
            if !run.is_empty() {
                self.push_run(builder, 
                    run,
                    self.run_face(
                            run_hash,
                            ellipsis.asks_for_bold,
                            ellipsis.asks_for_italic,
                        ),
                    ellipsis.font_size_px,
                    ellipsis.color,
                    clip_rect,
                    clip_rect,
                    Some(source_node_index),
                    uniform_bg,
                );
            }
        }
    }

    /// The `href` of `node` when it is a link: an `<a>` whose `href` is not
    /// empty, without the white space around it (which a URL drops).
    fn hyperlink_of(&self, node: NodeId) -> Option<AzString> {
        let nodes = self.ctx.styled_dom.node_data.as_container();
        let data = nodes.get(node)?;
        if !matches!(data.get_node_type(), NodeType::A) {
            return None;
        }
        let href = data.layout_attribute(azul_core::layout_inputs::LayoutAttribute::Href)?;
        let href = href.as_str().trim();
        (!href.is_empty()).then(|| AzString::from(href))
    }

    /// The ids of `node` that a link of the document points at (`href="#id"`).
    fn link_target_ids_of(&self, node: NodeId) -> Vec<AzString> {
        let targets = self
            .link_targets
            .get_or_init(|| link_targets_of(self.ctx.styled_dom));
        if targets.is_empty() {
            return Vec::new();
        }
        let nodes = self.ctx.styled_dom.node_data.as_container();
        let Some(data) = nodes.get(node) else {
            return Vec::new();
        };
        data.layout_attributes(azul_core::layout_inputs::LayoutAttribute::Id)
            .filter_map(azul_core::dom::AttributeType::as_id)
            .filter(|id| targets.contains(*id))
            .map(AzString::from)
            .collect()
    }

    /// Paged media: the area of a link that is a box of its own (its border
    /// box `border_box`), and where the targets that `node` is of the links
    /// of the document begin. A link or a target that is an item of an inline
    /// layout is found there instead ([`Self::push_inline_link_areas`]).
    fn push_box_link_areas(
        &self,
        builder: &mut DisplayListBuilder,
        node: NodeId,
        border_box: LogicalRect,
    ) {
        if let Some(href) = self.hyperlink_of(node) {
            if border_box.size.width > 0.0 && border_box.size.height > 0.0 {
                builder.push_item(DisplayListItem::Hyperlink {
                    bounds: border_box.into(),
                    href,
                });
            }
        }
        for id in self.link_target_ids_of(node) {
            builder.push_item(DisplayListItem::LinkTarget {
                bounds: border_box.into(),
                id,
            });
        }
    }

    /// What an item of an inline layout belongs to: the link it is part of
    /// and the link targets it may begin. `source` is the item's node: a
    /// text, whose parents are walked, or an atomic inline (`is_box`: an
    /// `<img>`, an `inline-block`), which is walked from itself.
    ///
    /// The walk goes up through the inline boxes and through the blocks
    /// inside them (a link may hold a block), and takes the nearest link and
    /// every link target on the way that is an inline box, or the atomic
    /// inline itself. A link or a target that is a box of its own is not
    /// taken: its area is its border box ([`Self::push_box_link_areas`]). The
    /// walk ends at an atomic inline it enters from inside: that box is an
    /// item of its parent's layout, and its links are found there.
    fn inline_link_owners(&self, source: NodeId, is_box: bool) -> InlineLinkOwners {
        use crate::solver3::getters::get_display_property;

        let hierarchy = self.ctx.styled_dom.node_hierarchy.as_container();
        let parent_of = |n: NodeId| {
            hierarchy
                .get(n)
                .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
        };
        let mut owners = InlineLinkOwners::default();
        let mut link_found = false;
        let mut node = if is_box { Some(source) } else { parent_of(source) };
        while let Some(n) = node {
            let display = get_display_property(self.ctx.styled_dom, Some(n)).unwrap_or_default();
            let is_the_item = is_box && n == source;
            // An absolutely positioned box is a box of its own whatever
            // `display` it was given (see `inline_ancestors`).
            let in_this_layout = is_the_item
                || (super::getters::is_inline_box_display(display)
                    && !matches!(
                        get_position_type(self.ctx.styled_dom, Some(n)),
                        LayoutPosition::Absolute | LayoutPosition::Fixed
                    ));
            if !link_found && self.hyperlink_of(n).is_some() {
                link_found = true;
                if in_this_layout {
                    owners.link = Some(n);
                }
            }
            if in_this_layout {
                owners
                    .targets
                    .extend(self.link_target_ids_of(n).into_iter().map(|id| (id, n)));
            }
            if !is_the_item && display.is_atomic_inline() {
                break;
            }
            node = parent_of(n);
        }
        owners
    }

    /// Paged media: the parts of the links in one inline layout and where
    /// the link targets in it begin ([`DisplayListItem::Hyperlink`],
    /// [`DisplayListItem::LinkTarget`]).
    ///
    /// A link that is an inline box is in the layout as the items of its
    /// content: its text and its atomic inlines, a block inside it included
    /// ([`Self::inline_link_owners`]). Its area on a line is the union of
    /// the boxes of those items there (each as tall as its inline box), so
    /// a link that wraps has one area per line. A target begins at the box
    /// of its first item. `origin` is the layout's content box and `shifts`
    /// how far `position: relative` moves the runs of a text node.
    fn push_inline_link_areas(
        &self,
        builder: &mut DisplayListBuilder,
        items: &[PositionedItem],
        origin: LogicalPosition,
        shifts: &BTreeMap<NodeId, LogicalPosition>,
    ) {
        let mut owners: BTreeMap<NodeId, InlineLinkOwners> = BTreeMap::new();
        // The areas in the order they begin: (link, line) -> index.
        let mut areas: Vec<(NodeId, LogicalRect)> = Vec::new();
        let mut area_of: BTreeMap<(NodeId, usize), usize> = BTreeMap::new();
        let mut targets: Vec<(AzString, NodeId, LogicalRect)> = Vec::new();
        for item in items {
            let (source, is_box) = match &item.item {
                ShapedItem::Cluster(c) => (c.source_node_id, false),
                ShapedItem::Object { content, .. } => (inline_content_node(content), true),
                _ => continue,
            };
            let Some(source) = source else {
                continue;
            };
            let owner = owners
                .entry(source)
                .or_insert_with(|| self.inline_link_owners(source, is_box));
            if owner.link.is_none() && owner.targets.is_empty() {
                continue;
            }
            let size = item.item.bounds();
            let shift = shifts.get(&source).copied().unwrap_or_else(LogicalPosition::zero);
            let rect = LogicalRect::new(
                LogicalPosition::new(
                    origin.x + shift.x + item.position.x,
                    origin.y + shift.y + item.position.y,
                ),
                LogicalSize::new(size.width.max(0.0), size.height.max(0.0)),
            );
            if !(rect.origin.x.is_finite() && rect.origin.y.is_finite()) {
                continue;
            }
            if let Some(link) = owner.link {
                match area_of.get(&(link, item.line_index)) {
                    Some(&i) => areas[i].1 = rect_union(areas[i].1, rect),
                    None => {
                        area_of.insert((link, item.line_index), areas.len());
                        areas.push((link, rect));
                    }
                }
            }
            for (id, element) in &owner.targets {
                if !targets.iter().any(|(seen, ..)| seen == id) {
                    targets.push((id.clone(), *element, rect));
                }
            }
        }
        if areas.is_empty() && targets.is_empty() {
            return;
        }
        let layout_root = builder.current_node();
        for (link, rect) in areas {
            if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
                continue;
            }
            let Some(href) = self.hyperlink_of(link) else {
                continue;
            };
            builder.set_current_node(Some(link));
            builder.push_item(DisplayListItem::Hyperlink {
                bounds: rect.into(),
                href,
            });
        }
        for (id, element, rect) in targets {
            builder.set_current_node(Some(element));
            builder.push_item(DisplayListItem::LinkTarget {
                bounds: rect.into(),
                id,
            });
        }
        builder.set_current_node(layout_root);
    }

    /// The inline boxes (spans) around the text node `text`, the outermost
    /// first: its parents up to the IFC root `root` (`None` for an anonymous
    /// one) or the first one that is no inline box.
    fn inline_ancestors(&self, text: NodeId, root: Option<NodeId>) -> Vec<NodeId> {
        use crate::solver3::getters::get_display_property;

        let hierarchy = self.ctx.styled_dom.node_hierarchy.as_container();
        let mut out = Vec::new();
        let mut node = hierarchy
            .get(text)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        while let Some(n) = node {
            // An absolutely positioned element is a block whatever
            // `display` it was specified with (CSS 2.1 9.7): its box paints
            // its background, it is no inline box around its text. Taken
            // for one, an absolutely positioned `<span>` whose text stands
            // in an anonymous box (beside a `display: none` child) painted
            // its background a second time under that text.
            if Some(n) == root
                || !super::getters::is_inline_box_display(
                    get_display_property(self.ctx.styled_dom, Some(n)).unwrap_or_default(),
                )
                || matches!(
                    get_position_type(self.ctx.styled_dom, Some(n)),
                    LayoutPosition::Absolute | LayoutPosition::Fixed
                )
            {
                break;
            }
            out.push(n);
            node = hierarchy
                .get(n)
                .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        }
        out.reverse();
        out
    }

    /// What the inline box `node` paints, looked up once per IFC paint.
    fn inline_box_paint<'m>(
        &self,
        node: NodeId,
        paints: &'m mut BTreeMap<NodeId, Option<super::getters::InlineBoxPaint>>,
    ) -> Option<&'m super::getters::InlineBoxPaint> {
        paints
            .entry(node)
            .or_insert_with(|| {
                let state = self.get_styled_node_state(node);
                super::getters::get_inline_box_paint(
                    self.ctx.styled_dom,
                    node,
                    &state,
                    azul_css::props::basic::PhysicalSize::new(
                        self.ctx.viewport_size.width,
                        self.ctx.viewport_size.height,
                    ),
                )
            })
            .as_ref()
    }

    /// Paints the background and the border of every inline box (span) of
    /// one IFC that has one, one rectangle per box per line (CSS 2.2 s9.4.2,
    /// s10.8), the outer boxes first, before the text. A box's fragment on a
    /// line runs from its first to its last cluster there, all of its
    /// descendants' text included, widened by the margins, borders and
    /// paddings of the spans inside it that begin or end there, and by its
    /// own border and padding where it begins (its first cluster's
    /// neighbour is outside it) or ends; at a split by the wrap it has
    /// none. Its height is its own font's content area plus its vertical
    /// padding and border. Returns the text nodes whose runs it painted
    /// for: their own run backgrounds are not painted again.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_lines)] // one walk: the fragments, then their rectangles
    fn paint_inline_box_fragments(
        &self,
        builder: &mut DisplayListBuilder,
        items: &[PositionedItem],
        root: Option<NodeId>,
        origin: LogicalPosition,
        shifts: &BTreeMap<NodeId, LogicalPosition>,
        ancestors: &mut BTreeMap<NodeId, Vec<NodeId>>,
        paints: &mut BTreeMap<NodeId, Option<super::getters::InlineBoxPaint>>,
    ) {
        use crate::text3::cache::get_item_vertical_metrics_approx;

        /// One box on one line: its first and last cluster (indices into
        /// `clusters`) and the baselines its height hangs from.
        struct Fragment {
            node: NodeId,
            line: usize,
            first: usize,
            last: usize,
            /// The baseline of the box's own text on the line, if it has any.
            own_baseline: Option<f32>,
            /// The baseline of its first cluster, the fallback.
            baseline: f32,
        }

        // The clusters in paint order (item index, text node): a cluster's
        // neighbours here are the ones the line layout compared.
        let clusters: Vec<(usize, NodeId)> = items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match &item.item {
                ShapedItem::Cluster(c) => c.source_node_id.map(|t| (i, t)),
                _ => None,
            })
            .collect();
        for &(_, text) in &clusters {
            ancestors
                .entry(text)
                .or_insert_with(|| self.inline_ancestors(text, root));
        }
        let anc = |text: NodeId| ancestors.get(&text).map_or(&[][..], Vec::as_slice);

        let mut fragments: Vec<Fragment> = Vec::new();
        let mut open: BTreeMap<(NodeId, usize), usize> = BTreeMap::new();
        for (j, &(i, text)) in clusters.iter().enumerate() {
            let item = &items[i];
            let baseline = item.position.y + get_item_vertical_metrics_approx(&item.item).0;
            let boxes = anc(text).to_vec();
            for (depth, &node) in boxes.iter().enumerate() {
                if self.inline_box_paint(node, paints).is_none() {
                    continue;
                }
                let key = (node, item.line_index);
                let f = if let Some(&f) = open.get(&key) {
                    fragments[f].last = j;
                    f
                } else {
                    fragments.push(Fragment {
                        node,
                        line: item.line_index,
                        first: j,
                        last: j,
                        own_baseline: None,
                        baseline,
                    });
                    open.insert(key, fragments.len() - 1);
                    fragments.len() - 1
                };
                if depth + 1 == boxes.len() && fragments[f].own_baseline.is_none() {
                    fragments[f].own_baseline = Some(baseline);
                }
            }
        }
        // Outer boxes first: a DOM node's index comes before its children's.
        fragments.sort_by_key(|f| (f.node.index(), f.line));

        let chain_of = |j: usize| match clusters.get(j).map(|&(i, _)| &items[i].item) {
            Some(ShapedItem::Cluster(c)) => &c.style.inline_boxes[..],
            _ => &[][..],
        };
        for f in &fragments {
            let Some(paint) = paints.get(&f.node).and_then(Option::as_ref) else {
                continue;
            };
            let (i0, t0) = clusters[f.first];
            let (i1, t1) = clusters[f.last];
            let before = f.first.checked_sub(1);
            let after = (f.last + 1 < clusters.len()).then_some(f.last + 1);
            // A box broken around a block it holds has its start edge on
            // its first part only and its end edge on its last.
            let (goes_on_before, _) = crate::solver3::layout_tree::inline_box_split_around(
                self.ctx.styled_dom,
                f.node,
                t0,
            );
            let (_, goes_on_after) = crate::solver3::layout_tree::inline_box_split_around(
                self.ctx.styled_dom,
                f.node,
                t1,
            );
            let opens =
                !goes_on_before && !before.is_some_and(|b| anc(clusters[b].1).contains(&f.node));
            let closes =
                !goes_on_after && !after.is_some_and(|a| anc(clusters[a].1).contains(&f.node));
            // The spans inside this box that begin at its first cluster (end
            // at its last) put their edges inside this box.
            let inner = |j: usize, text: NodeId, neighbour: Option<usize>, left: bool| -> f32 {
                let boxes = anc(text);
                let deeper = boxes
                    .iter()
                    .position(|n| *n == f.node)
                    .map_or(&[][..], |p| &boxes[p + 1..]);
                let other = neighbour.map_or(&[][..], |n| chain_of(n));
                chain_of(j)
                    .iter()
                    .filter(|e| deeper.contains(&e.node) && !other.iter().any(|o| o.node == e.node))
                    .map(|e| if left { e.left } else { e.right })
                    .sum()
            };
            let inner_left = inner(f.first, t0, before, true);
            let inner_right = inner(f.last, t1, after, false);
            let border = paint.border.map(|mut b| {
                b.is_first_fragment = opens;
                b.is_last_fragment = closes;
                b.is_rtl = false;
                b
            });
            let (left_inset, right_inset, top_inset, bottom_inset) =
                border.as_ref().map_or((0.0, 0.0, 0.0, 0.0), |b| {
                    (b.left_inset(), b.right_inset(), b.top_inset(), b.bottom_inset())
                });
            let x0 = items[i0].position.x - inner_left - left_inset;
            let x1 = items[i1].position.x + items[i1].item.bounds().width + inner_right + right_inset;
            if x1.is_nan() || x0.is_nan() || x1 <= x0 {
                continue;
            }
            let shift = shifts.get(&t0).copied().unwrap_or_else(LogicalPosition::zero);
            let baseline = f.own_baseline.unwrap_or(f.baseline);
            let ascent = paint.font_size_px * APPROX_ASCENT_RATIO;
            let rect = LogicalRect::new(
                LogicalPosition::new(
                    origin.x + shift.x + x0,
                    origin.y + shift.y + baseline - ascent - top_inset,
                ),
                LogicalSize::new(x1 - x0, paint.font_size_px + top_inset + bottom_inset),
            );
            builder.push_inline_backgrounds_and_border(
                rect,
                paint.background_color,
                &paint.background_content,
                border.as_ref(),
                &self.ctx.resolved_content(),
            );
            // The ring of the span's fragment on this line, around its border box.
            if let Some(outline) = &paint.outline {
                builder.push_outline(
                    rect,
                    StyleBorderRadius {
                        top_left: PixelValue::zero(),
                        top_right: PixelValue::zero(),
                        bottom_left: PixelValue::zero(),
                        bottom_right: PixelValue::zero(),
                    },
                    outline,
                );
            }
        }
    }

    /// Converts the rich layout information from `text3` into drawing commands.
    ///
    /// `ellipsis`: the root's `text-overflow: ellipsis`, where it cuts lines
    /// ([`Self::text_overflow_ellipsis`]): the glyphs past a cut are left out
    /// of their runs, their decorations end at it, and the ellipsis is painted
    /// after the text.
    ///
    /// `run_shifts` (parallel to `glyph_runs`, `None` when nothing moves):
    /// how far `position: relative` on an inline box moves each run - its
    /// background and border, its glyphs, its decorations and hit-test area,
    /// and in a paged list the clusters of the `TextLayout` payload.
    #[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse
                                     // routine (one branch per case)
    fn paint_inline_content(
        &self,
        builder: &mut DisplayListBuilder,
        container_rect: LogicalRect,
        viewport_clip_rect: LogicalRect,
        line_box_rect: LogicalRect,
        layout: &Arc<UnifiedLayout>,
        dense_view: Option<&text3::dense::DenseText>,
        payload: &Arc<dyn std::any::Any + Send + Sync>,
        glyph_runs: &[text3::glyphs::CompactGlyphRun],
        run_shifts: Option<&[LogicalPosition]>,
        source_node_index: usize,
        ellipsis: Option<&TextOverflowEllipsis>,
    ) {
        let shift_of_run = |i: usize| {
            run_shifts
                .and_then(|s| s.get(i).copied())
                .unwrap_or_else(LogicalPosition::zero)
        };
        let _p = crate::probe::Probe::span("dl_inline_text");
        // TODO: This will always paint images over the glyphs
        // TODO: Handle z-index within inline content (e.g. background images)
        // NOTE: Text decorations (underline, strikethrough, overline) are handled in
        // push_text_layout_to_display_list TODO: Text shadows not yet implemented
        // NOTE: `text-overflow: ellipsis` is paint, from `ellipsis` (the root's,
        // see `text_overflow_ellipsis`): the glyphs past each cut are not
        // painted, the ellipsis is painted after what stays. The layout keeps
        // every glyph (selection, hit-testing and copying see the whole text).
        // +spec:overflow:7807b1 - text-overflow ellipsis side depends on direction (RTL clips left,
        // LTR clips right); only LTR lines are cut so far +spec:overflow:bbf9c1 - text-overflow
        // ellipsis should only truncate content that is actually clipped; as content
        // scrolls into view, show it instead of ellipsis (the cut is at the box's unscrolled
        // end edge)

        // Calculate actual content bounds from the layout
        // Use these bounds instead of container_rect to avoid inflated bounds
        // that extend beyond actual text content
        // (d6h) Sentinel-aware: bounds() over the empty retirement
        // sentinel gated EVERY TextLayout DL item off — textless PDF
        // export and missing a11y metadata (caught by
        // dom_to_pdf_embeds_text_fonts under the d7 default flip). The
        // dense extent is the same math as the scroll-extent arm.
        let layout_bounds = if layout.items.is_empty() {
            match dense_view.filter(|d| !d.clusters.is_empty()) {
                Some(d) => {
                    let w = d
                        .clusters
                        .iter()
                        .map(|c| c.x + c.advance)
                        .fold(0.0f32, f32::max);
                    let h = d
                        .lines
                        .iter()
                        .map(|l| l.top_y + l.height)
                        .fold(0.0f32, f32::max);
                    text3::cache::Rect {
                        x: 0.0,
                        y: 0.0,
                        width: w,
                        height: h,
                    }
                }
                None => layout.bounds(),
            }
        } else {
            layout.bounds()
        };
        let actual_bounds = if layout_bounds.width > 0.0 && layout_bounds.height > 0.0 {
            LogicalRect {
                origin: container_rect.origin,
                size: LogicalSize {
                    width: layout_bounds.width,
                    height: layout_bounds.height,
                },
            }
        } else {
            // If layout has no content, don't push TextLayout item at all
            // This prevents 0x0 TextLayout items that pollute height calculation
            LogicalRect {
                origin: container_rect.origin,
                size: LogicalSize::default(),
            }
        };
        // Lines ABOVE the box: a paragraph continuing at the top of the
        // next column of a multi-column container (`text3::cache::
        // ColumnFlow`). The PDF bridge draws every glyph at `bounds.origin`
        // plus its item position, so `bounds` stays anchored at the box -
        // and then reaches a whole layout height below the box's top while
        // missing the lines above it, for the page slicer and the paged
        // extent alike. Such a layout's TextLayout carries its own copy of
        // the layout moved down to start at 0, under an origin moved up by
        // as much: every glyph stays where it is, `bounds` holds the lines.
        let lines_above = layout_bounds.y < 0.0 && !layout.items.is_empty();

        // Only push TextLayout if layout has actual content
        // This prevents empty TextLayout items with 0x0 bounds at various Y positions
        // from affecting pagination height calculations
        //
        // (#25 / user ruling 2026-08-12) AND only for PAGED (PDF-export)
        // display lists: `TextLayout` is the type-erased shaped-layout
        // payload printpdf's bridge and the font-embedding walk consume.
        // The screen renderers all no-op it (raster: "metadata for
        // PDF/accessibility — skip"; compositor2: logs and moves on), so
        // a screen DL was carrying one dead item + payload-Arc clone per
        // painted IFC. `fragmentation_context.is_some()` IS the
        // screen-vs-paged discriminator (paged entries own it; the window
        // path never sets it) — no new target input needed.
        let is_paged_target = self.ctx.fragmentation_context.is_some();
        if is_paged_target && (layout_bounds.width > 0.0 || layout_bounds.height > 0.0) {
            // The item-level font is the layout's PRIMARY font: the first
            // shaped glyph that resolved one. This used to be a hardcoded
            // `FontHash::from_hash(0)` placeholder ("will be updated per
            // glyph run" — nothing ever did), so every TextLayout shipped
            // `font_hash: 0`, and once `push_item` began dropping hash-0
            // TextLayouts as unresolved, ALL of them vanished — text
            // disappeared from the PDF export and a11y metadata. Per-glyph
            // consumers still read each glyph's own hash; staying at 0 here
            // is now reserved for a layout in which NO glyph resolved, which
            // is exactly the case the drop guard exists for.
            // §3.2 (d3): from the dense runs when retained (runs carry
            // font_hash + style directly; hash-0 runs = unresolved, skipped
            // exactly like the sparse scan). Falls back to the sparse walk
            // for mixed layouts or when no dense view is retained.
            let mut primary: Option<(u64, f32)> = None;
            if let Some(d) = dense_view {
                // (d6h) Sentinel-aware: empty stored items + non-empty
                // dense = the retirement form, dense is authoritative.
                if !d.clusters.is_empty()
                    && (layout.items.is_empty() || d.clusters.len() == layout.items.len())
                {
                    primary = d
                        .runs
                        .iter()
                        .find(|r| r.font_hash != 0)
                        .map(|r| (r.font_hash, r.style.font_size_px));
                }
            }
            if primary.is_none() {
                for positioned in &layout.items {
                    let (glyphs, arm_style) = match &positioned.item {
                        ShapedItem::Cluster(c) => (&c.glyphs, &c.style),
                        ShapedItem::CombinedBlock { glyphs, style, .. } => (glyphs, style),
                        _ => continue,
                    };
                    if let Some(g) = glyphs.iter().find(|g| g.font_hash != 0) {
                        primary = Some((g.font_hash, arm_style.font_size_px));
                        break;
                    }
                }
            }
            let (primary_hash, primary_size) = primary.unwrap_or((0, 12.0));
            // Clone the CACHED Arc, do not re-wrap a deep clone: TextLayout
            // damage diffing is Arc::ptr_eq, so a fresh Arc per rebuild made
            // every blink / tween tick repaint the whole text run (and deep-
            // cloned all shaped glyphs per frame). Real text changes replace
            // the cached Arc, so ptr_eq still fires damage then. (A layout
            // with lines above its box is the one exception, see
            // `lines_above`: paged-only, a split multi-column paragraph.)
            //
            // The other exception: the clusters a relatively positioned inline
            // box moves (`run_shifts`), which the PDF bridge draws from here
            // (it skips the `Text` runs of a shaped font) - moved in the copy
            // as their runs are below. Its items are the sparse ones, expanded
            // from the dense view when the stored form is the retirement
            // sentinel.
            let moved_nodes: Vec<(NodeId, LogicalPosition)> = run_shifts
                .map_or_default(|shifts| {
                    glyph_runs
                        .iter()
                        .zip(shifts)
                        .filter_map(|(run, s)| {
                            let node = run.source_node_id?;
                            (s.x != 0.0 || s.y != 0.0).then_some((node, *s))
                        })
                        .collect()
                });
            let (text_payload, text_bounds) = if lines_above || !moved_nodes.is_empty() {
                let dy = if lines_above { layout_bounds.y } else { 0.0 };
                let mut moved = UnifiedLayout {
                    items: if layout.items.is_empty() {
                        dense_view
                            .map_or_default(text3::dense::DenseText::to_unified_items)
                    } else {
                        layout.items.clone()
                    },
                    overflow: layout.overflow.clone(),
                };
                for item in &mut moved.items {
                    item.position.y -= dy;
                    let source = match &item.item {
                        ShapedItem::Cluster(c) => c.source_node_id,
                        _ => None,
                    };
                    let shift = source
                        .and_then(|n| moved_nodes.iter().find(|(m, _)| *m == n))
                        .map(|&(_, s)| s);
                    if let Some(s) = shift {
                        item.position.x += s.x;
                        item.position.y += s.y;
                    }
                }
                let moved: Arc<dyn std::any::Any + Send + Sync> = Arc::new(moved);
                let origin =
                    LogicalPosition::new(container_rect.origin.x, container_rect.origin.y + dy);
                (moved, LogicalRect::new(origin, actual_bounds.size))
            } else {
                (payload.clone(), actual_bounds)
            };
            // A line box that holds only boxes (an inline-block, an inline
            // `<svg>`, an image) has no text and so no font: there is nothing
            // for a `TextLayout` to describe. It used to be built with
            // `FontHash::invalid()` and dropped by `push_item` as "its font
            // never resolved", which read as a font failure in every document
            // with an inline box on a line of its own. Text whose font really
            // did not resolve still has glyph runs and is still reported.
            if !glyph_runs.is_empty() {
                builder.push_text_layout(
                    // (d5) The CACHED payload Arc — TextPayload{dense,sparse}
                    // when the dense view is retained, the bare layout Arc
                    // otherwise. Cloned from the cache entry, so ptr_eq damage
                    // diffing sees the same allocation across paints exactly
                    // as before.
                    text_payload,
                    text_bounds,
                    FontHash::from_hash(primary_hash),
                    primary_size,
                    ColorU {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 255,
                    }, // Default color
                );
            }
        }

        // Paged media: the links of the layout, line by line, and where the
        // targets of links in it begin. Before its text: an area paints
        // nothing, and a reader of the page finds it with the text it covers.
        if is_paged_target {
            let expanded;
            let items: &[PositionedItem] = if layout.items.is_empty() {
                expanded = dense_view.map_or_default(text3::dense::DenseText::to_unified_items);
                &expanded
            } else {
                &layout.items
            };
            let shifts: BTreeMap<NodeId, LogicalPosition> = glyph_runs
                .iter()
                .enumerate()
                .filter_map(|(i, run)| Some((run.source_node_id?, shift_of_run(i))))
                .collect();
            self.push_inline_link_areas(builder, items, container_rect.origin, &shifts);
        }

        // Precomputed at CachedInlineLayout store time — the run-grouping
        // walk used to re-run here on EVERY paint of every IFC.

        // FIRST PASS: the backgrounds and borders of the inline boxes, BEFORE
        // the text. A span that paints is painted per line around all of
        // its text, its nested spans' text included
        // (`paint_inline_box_fragments`); a run whose own style carries a
        // background no span around it explains (a synthesized run) paints
        // it under itself.
        let ifc_root = self
            .positioned_tree
            .tree
            .get(LayoutNodeId::new(source_node_index))
            .and_then(|n| n.dom_node_id);
        let mut ancestors: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        let mut box_paints: BTreeMap<NodeId, Option<super::getters::InlineBoxPaint>> =
            BTreeMap::new();
        // Text node -> whether a span around it paints. A text without an
        // inline box around it (the text of a label, straight in its block)
        // is in neither map: nothing around it paints, which is what a
        // missing entry says below, and its (empty) list of boxes is made
        // again by whoever asks (`paint_inline_box_fragments`). Entering it
        // cost every text block of a list two map nodes: 12,400 allocations
        // for the 6,200 labels of a map.
        let mut in_painting_box: BTreeMap<NodeId, bool> = BTreeMap::new();
        // The text of the run before: the runs of one text come in a row.
        let mut last_text: Option<NodeId> = None;
        for run in glyph_runs {
            let Some(text) = run.source_node_id else {
                continue;
            };
            if last_text == Some(text) || in_painting_box.contains_key(&text) {
                continue;
            }
            last_text = Some(text);
            let boxes = self.inline_ancestors(text, ifc_root);
            if boxes.is_empty() {
                continue;
            }
            let paints = boxes
                .iter()
                .any(|&b| self.inline_box_paint(b, &mut box_paints).is_some());
            #[cfg(test)]
            INLINE_BOX_MEMO_ENTRIES.with(|n| n.set(n.get() + 1));
            ancestors.insert(text, boxes);
            in_painting_box.insert(text, paints);
        }
        if in_painting_box.values().any(|p| *p) {
            let expanded;
            let items: &[PositionedItem] = if layout.items.is_empty() {
                expanded = dense_view
                    .map_or_default(text3::dense::DenseText::to_unified_items);
                &expanded
            } else {
                &layout.items
            };
            let shifts: BTreeMap<NodeId, LogicalPosition> = glyph_runs
                .iter()
                .enumerate()
                .filter_map(|(i, run)| Some((run.source_node_id?, shift_of_run(i))))
                .collect();
            self.paint_inline_box_fragments(
                builder,
                items,
                ifc_root,
                container_rect.origin,
                &shifts,
                &mut ancestors,
                &mut box_paints,
            );
        }
        for (i, glyph_run) in glyph_runs.iter().enumerate() {
            if glyph_run
                .source_node_id
                .is_some_and(|text| in_painting_box.get(&text).copied().unwrap_or(false))
            {
                continue;
            }
            // The run's origin: the IFC's content box, moved by the
            // relatively positioned inline boxes around its text.
            let shift = shift_of_run(i);
            let run_origin = LogicalPosition::new(
                container_rect.origin.x + shift.x,
                container_rect.origin.y + shift.y,
            );
            // Calculate the bounding box for this glyph run
            if let (Some(first_glyph), Some(last_glyph)) =
                (glyph_run.glyphs.first(), glyph_run.glyphs.last())
            {
                // Calculate run bounds from glyph positions
                let run_start_x = run_origin.x + first_glyph.point.x;
                // The pen AFTER the last glyph (`end_x`), not the last pen:
                // a run's extent covers its last letter.
                let run_end_x = run_origin.x + glyph_run.end_x.max(last_glyph.point.x);
                let run_width = (run_end_x - run_start_x).max(0.0);

                // Skip if run has no width
                if run_width <= 0.0 {
                    continue;
                }

                // Approximate height based on font size (baseline is at glyph.point.y)
                let baseline_y = run_origin.y + first_glyph.point.y;
                let font_size = glyph_run.font_size_px;
                let ascent = font_size * APPROX_ASCENT_RATIO;

                let mut run_bounds = LogicalRect::new(
                    LogicalPosition::new(run_start_x, baseline_y - ascent),
                    LogicalSize::new(run_width, font_size),
                );

                // Expand run_bounds by padding + border so the background/border
                // rect covers the full inline box, not just the glyph area.
                if let Some(border) = &glyph_run.border {
                    let left_inset = border.left_inset();
                    let right_inset = border.right_inset();
                    let top_inset = border.top_inset();
                    let bottom_inset = border.bottom_inset();

                    run_bounds.origin.x -= left_inset;
                    run_bounds.origin.y -= top_inset;
                    run_bounds.size.width += left_inset + right_inset;
                    run_bounds.size.height += top_inset + bottom_inset;
                }

                builder.push_inline_backgrounds_and_border(
                    run_bounds,
                    glyph_run.background_color,
                    &glyph_run.background_content,
                    glyph_run.border.as_ref(),
                    &self.ctx.resolved_content(),
                );
            }
        }

        // The IFC-level background proof, refined per run below (a run
        // carrying its OWN background paints it directly underneath).
        let ifc_uniform_bg = self.compute_uniform_text_bg(source_node_index);

        // The `::selection` recolour band, resolved once for the whole IFC.
        let selection_recolour = self.selection_recolour_for_ifc(source_node_index);

        // SECOND PASS: Render text runs
        for (i, glyph_run) in glyph_runs.iter().enumerate() {
            // The run's origin: the IFC's content box, moved by the
            // relatively positioned inline boxes around its text.
            let shift = shift_of_run(i);
            let run_origin = LogicalPosition::new(
                container_rect.origin.x + shift.x,
                container_rect.origin.y + shift.y,
            );
            // Clip text to the viewport-sized content box, not the full scroll
            // content area. This prevents text from overflowing outside the
            // container when overflow is hidden/scroll/auto.
            let clip_rect = viewport_clip_rect;

            // Offset glyph positions by the container origin (text layout is
            // relative to (0,0) of the IFC). (#25) The runs are stored
            // compact; this expansion builds the same Vec the pre-#25 code
            // built by copy-then-offset — construct instead of memcpy.
            let mut offset_glyphs: Vec<GlyphInstance> =
                glyph_run.glyphs.to_vec_offset(run_origin.x, run_origin.y);
            // What the ellipsis replaces is not painted (it is still laid
            // out: hit-testing, selection and copying see it).
            if let Some(ellipsis) = ellipsis {
                offset_glyphs.retain(|g| {
                    !ellipsis.hides(g.point.x - run_origin.x, g.point.y - run_origin.y)
                });
                if offset_glyphs.is_empty() {
                    continue;
                }
            }

            // Store only the font hash in the display list to keep it lean
            let uniform_bg = if glyph_run.background_content.is_empty() {
                match glyph_run.background_color {
                    // A span's own opaque background covers only the run —
                    // no cheap proven-RECT for the fringe boundary here, so
                    // the run takes the sweep. (The common body-text case is
                    // "no span background" → the ancestor proof below.)
                    Some(c) if c.a == 255 => {
                        let _ = c;
                        None
                    }
                    Some(c) if c.a > 0 => None, // translucent span bg
                    _ => ifc_uniform_bg,
                }
            } else {
                None // gradient/image span background — unprovable
            };
            // A moved run may leave the background the IFC proved.
            let uniform_bg = uniform_bg.filter(|_| shift.x == 0.0 && shift.y == 0.0);
            // Colour is paint-only and deliberately excluded from the text
            // layout hash, so a cached run can outlive the cascade that
            // resolved its colour (the deactivated-ribbon-tab KNOWN GAP:
            // a colour-only change never re-lays the IFC owner, and the
            // baked value painted stale). Re-resolve against the CURRENT
            // cascade at build time; the baked colour only serves runs
            // without a source node (markers, synthesized content).
            let live_color = glyph_run
                .source_node_id
                .and_then(|nid| {
                    let sd = self.ctx.styled_dom;
                    let styled_nodes = sd.styled_nodes.as_container();
                    // The one resolution of the used colour - the ancestors'
                    // runtime overrides (a colour transition on a container),
                    // the cascade, the themed UA default, `system:` tokens -
                    // shared with `currentcolor` borders.
                    styled_nodes.get(nid).map(|styled| {
                        super::getters::get_used_text_color(sd, nid, &styled.styled_node_state)
                    })
                })
                // A run without a source node (a marker, synthesized
                // content) keeps its baked colour, `system:` resolved.
                .unwrap_or_else(|| {
                    super::getters::system_colors_resolved(self.ctx.styled_dom, glyph_run.color)
                });
            match &selection_recolour {
                Some((rects, selected_color)) => {
                    // A glyph's `point` is its pen position ON THE BASELINE at
                    // the left edge of its advance. A selection rect covers
                    // [start_x, end_x) of the clusters it spans and the whole
                    // line box vertically, so the origin of a selected glyph
                    // falls inside it while the origin of the first glyph
                    // AFTER the selection sits exactly on its right edge —
                    // hence the half-open x test. (A zero-advance mark sitting
                    // exactly on the right edge stays unselected; it is one
                    // combining mark at the very end of a selection.)
                    // The selection rects are where the LINES put the text:
                    // a moved run's glyph is tested where it was laid out.
                    let inside = |g: &GlyphInstance| {
                        let (x, y) = (g.point.x - shift.x, g.point.y - shift.y);
                        rects.iter().any(|r| {
                            x >= r.min_x() - 0.5
                                && x < r.max_x() - 0.5
                                && y >= r.min_y()
                                && y <= r.max_y()
                        })
                    };
                    let (selected, normal): (Vec<GlyphInstance>, Vec<GlyphInstance>) =
                        offset_glyphs.into_iter().partition(inside);
                    if !normal.is_empty() {
                        builder.next_text_selection_colors = Some((live_color, *selected_color));
                        self.push_run(builder, 
                            normal,
                            self.run_face(
                                glyph_run.font_hash,
                                glyph_run.asks_for_bold,
                                glyph_run.asks_for_italic,
                            ),
                            glyph_run.font_size_px,
                            live_color,
                            clip_rect,
                            line_box_rect,
                            Some(source_node_index),
                            uniform_bg,
                        );
                    }
                    if !selected.is_empty() {
                        builder.next_text_selection_colors = Some((live_color, *selected_color));
                        self.push_run(builder, 
                            selected,
                            self.run_face(
                                glyph_run.font_hash,
                                glyph_run.asks_for_bold,
                                glyph_run.asks_for_italic,
                            ),
                            glyph_run.font_size_px,
                            *selected_color,
                            clip_rect,
                            line_box_rect,
                            Some(source_node_index),
                            // The proven background under a selected glyph is
                            // the HIGHLIGHT, not the ancestor's colour.
                            None,
                        );
                    }
                }
                None => {
                    self.push_run(builder, 
                        offset_glyphs,
                        self.run_face(
                                glyph_run.font_hash,
                                glyph_run.asks_for_bold,
                                glyph_run.asks_for_italic,
                            ),
                        glyph_run.font_size_px,
                        live_color,
                        clip_rect,
                        line_box_rect,
                        Some(source_node_index),
                        uniform_bg,
                    );
                }
            }

            // Render text decorations if present OR if this is IME composition preview
            let ime_underline = glyph_run.is_ime_preview && !glyph_run.text_decoration.underline();
            if glyph_run.text_decoration.has_lines() || ime_underline {
                // Calculate the bounding box for this glyph run
                if let (Some(first_glyph), Some(last_glyph)) =
                    (glyph_run.glyphs.first(), glyph_run.glyphs.last())
                {
                    let decoration_start_x = run_origin.x + first_glyph.point.x;
                    // Under the last letter too (`end_x`: the pen after it) -
                    // and not under what an ellipsis replaces.
                    let mut decoration_end_x =
                        run_origin.x + glyph_run.end_x.max(last_glyph.point.x);
                    if let Some(cut) = ellipsis.and_then(|e| e.cut_at(first_glyph.point.y)) {
                        decoration_end_x = decoration_end_x.min(run_origin.x + cut.x);
                    }
                    let decoration_width = decoration_end_x - decoration_start_x;

                    // The font size of the run and its baseline (at glyph.point.y): where the
                    // lines of the box of the run's own text stand. The lines of a box around
                    // stand on the baseline of that box and are parts of its font size.
                    let font_size = glyph_run.font_size_px;
                    let baseline_y = run_origin.y + first_glyph.point.y;

                    // What each line is painted with: the paint of the box that sets it
                    // (`text-decoration-color`, `-thickness`). A colour the box does not
                    // set is its `currentcolor`, read now - the colour a line follows is the
                    // colour it has when it is painted - and a line no box sets (the
                    // composition of an input method) is in the colour of the text.
                    let sd = self.ctx.styled_dom;
                    let colour_of = |paint: &LinePaint| match paint.color {
                        DecorationColor::Text => live_color,
                        DecorationColor::CurrentOf(index) => usize::try_from(index)
                            .ok()
                            .map(NodeId::new)
                            .and_then(|box_id| {
                                // the colour is read inside the closure: a reference to the node's
                                // state must not outlive the temporary container it comes from
                                sd.styled_nodes.as_container().get(box_id).map(|styled| {
                                    super::getters::get_used_text_color(
                                        sd,
                                        box_id,
                                        &styled.styled_node_state,
                                    )
                                })
                            })
                            .unwrap_or(live_color),
                        DecorationColor::Color(color) => {
                            super::getters::system_colors_resolved(sd, color)
                        }
                    };

                    // The composition of an input method is underlined whatever the boxes say.
                    let plain_underline = DecorationLine::plain(LineKind::Underline);
                    let composition = ime_underline.then_some(&plain_underline);
                    // The lines of the boxes, the outermost box's first: each is painted over
                    // the one before. A line that two boxes both draw, in one place and one
                    // colour, is one line.
                    let mut drawn: Vec<(LineKind, DecorationStyle, f32, f32, ColorU)> = Vec::new();
                    // The face the run is set in, asked only for a line that reads the metrics
                    // of the face (`from-font`).
                    let reads_face = glyph_run.text_decoration.lines().iter().any(|line| {
                        line.paint.thickness == LineThickness::FromFont
                            || line.place.base == UnderlineBase::FromFont
                    });
                    let face = if reads_face {
                        self.ctx.font_manager.get_font_by_hash(glyph_run.font_hash)
                    } else {
                        None
                    };
                    for line in glyph_run
                        .text_decoration
                        .lines()
                        .iter()
                        .chain(composition)
                    {
                        let (size, baseline) = match line.stand {
                            LineStand::Run => (font_size, baseline_y),
                            LineStand::Around { drop, .. } => {
                                let boxed = line.font_size.get();
                                (
                                    if boxed > 0.0 { boxed } else { font_size },
                                    baseline_y + drop.get(),
                                )
                            }
                        };
                        let font_thickness = (size * APPROX_UNDERLINE_THICKNESS_RATIO).max(1.0);
                        // What the face names for this kind of line: `(position, thickness)` as
                        // fractions of the em, from the face of the run in the size of the box
                        // that sets the line.
                        let face_metrics = face.as_ref().and_then(|face| match line.kind {
                            LineKind::Strikethrough => face.strikeout_metrics(),
                            LineKind::Underline | LineKind::Overline => face.underline_metrics(),
                        });
                        let thickness = match line.paint.thickness {
                            LineThickness::Px(px) => px.get().max(0.0),
                            // `from-font` is the thickness the face names, `auto` where it names
                            // none
                            LineThickness::FromFont => face_metrics
                                .map_or(font_thickness, |(_, thickness)| (thickness * size).max(1.0)),
                            LineThickness::Auto => font_thickness,
                        };
                        let y = match line.kind {
                            // The top edge of the line is where the font puts it - or, `under`,
                            // where the em box ends - moved by `text-underline-offset`: a
                            // thicker line grows downwards.
                            LineKind::Underline => {
                                let initial = match line.place.base {
                                    UnderlineBase::Under => size * APPROX_UNDER_POSITION_RATIO,
                                    // `from-font` is the place the face names, `auto` where it
                                    // names none
                                    UnderlineBase::FromFont => face_metrics.map_or(
                                        size * APPROX_UNDERLINE_OFFSET_RATIO,
                                        |(position, _)| position * size,
                                    ),
                                    UnderlineBase::Auto => size * APPROX_UNDERLINE_OFFSET_RATIO,
                                };
                                let offset = match line.place.offset {
                                    LineOffset::Px(px) => px.get(),
                                    LineOffset::Auto => 0.0,
                                };
                                baseline + initial + offset
                            }
                            // The middle of the line is where the font puts it (about 30% of the
                            // font size above the baseline): a thicker line grows both ways.
                            LineKind::Strikethrough => {
                                baseline - (size * APPROX_STRIKETHROUGH_OFFSET_RATIO)
                                    + (font_thickness - thickness) / 2.0
                            }
                            // The top edge of the line is where the font puts it (at the height of
                            // the capitals, 85% of the font size above the baseline).
                            LineKind::Overline => baseline - (size * APPROX_OVERLINE_OFFSET_RATIO),
                        };
                        let color = colour_of(&line.paint);
                        // `double` is two lines as thick as the one, a thickness apart: the
                        // second of an underline below the first, of an overline above it, and
                        // one on each side of the place of the single line-through. The other
                        // styles are one line at the place of the single one.
                        let (tops, count) = match (line.paint.style, line.kind) {
                            (DecorationStyle::Double, LineKind::Underline) => {
                                ([y, y + 2.0 * thickness], 2)
                            }
                            (DecorationStyle::Double, LineKind::Overline) => {
                                ([y - 2.0 * thickness, y], 2)
                            }
                            (DecorationStyle::Double, LineKind::Strikethrough) => {
                                ([y - thickness, y + thickness], 2)
                            }
                            _ => ([y, y], 1),
                        };
                        for &top in tops.iter().take(count) {
                            let this = (line.kind, line.paint.style, top, thickness, color);
                            if drawn.contains(&this) {
                                continue;
                            }
                            drawn.push(this);
                            // A wave is a stroked path; where the build cannot stroke it for
                            // the renderers that need the stroke raster it, the line is solid.
                            if line.paint.style == DecorationStyle::Wavy {
                                let amplitude = thickness;
                                let centre = if line.kind == LineKind::Strikethrough {
                                    top + thickness / 2.0
                                } else {
                                    top + amplitude + thickness / 2.0
                                };
                                if self.push_wavy_decoration(
                                    builder,
                                    (decoration_start_x, decoration_end_x),
                                    centre,
                                    thickness,
                                    color,
                                ) {
                                    continue;
                                }
                            }
                            // Dotted and dashed lines are rows of rectangles, a solid line is one.
                            let pieces = dash_pieces(
                                line.paint.style,
                                thickness,
                                (decoration_start_x, decoration_end_x),
                            )
                            .unwrap_or_else(|| vec![(decoration_start_x, decoration_width)]);
                            for (x, width) in pieces {
                                let bounds = LogicalRect::new(
                                    LogicalPosition::new(x, top),
                                    LogicalSize::new(width, thickness),
                                );
                                match line.kind {
                                    LineKind::Underline => {
                                        builder.push_underline(bounds, color, thickness);
                                    }
                                    LineKind::Strikethrough => {
                                        builder.push_strikethrough(bounds, color, thickness);
                                    }
                                    LineKind::Overline => {
                                        builder.push_overline(bounds, color, thickness);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // The ellipses, after the text they end (in the root's colour, on the
        // background the IFC proved).
        if let Some(ellipsis) = ellipsis {
            self.paint_ellipses(
                builder,
                ellipsis,
                container_rect.origin,
                viewport_clip_rect,
                source_node_index,
                ifc_uniform_bg,
            );
        }

        // THIRD PASS: Generate hit-test areas for text runs
        // This enables cursor resolution directly on text nodes instead of their containers
        for (i, glyph_run) in glyph_runs.iter().enumerate() {
            // The run's origin: the IFC's content box, moved by the
            // relatively positioned inline boxes around its text.
            let shift = shift_of_run(i);
            let run_origin = LogicalPosition::new(
                container_rect.origin.x + shift.x,
                container_rect.origin.y + shift.y,
            );
            // Only generate hit-test areas for runs with a source node id
            let Some(source_node_id) = glyph_run.source_node_id else {
                continue;
            };

            // Calculate the bounding box for this glyph run
            if let (Some(first_glyph), Some(last_glyph)) =
                (glyph_run.glyphs.first(), glyph_run.glyphs.last())
            {
                let run_start_x = run_origin.x + first_glyph.point.x;
                // The pen AFTER the last glyph (`end_x`), not the last pen:
                // a run's extent covers its last letter.
                let run_end_x = run_origin.x + glyph_run.end_x.max(last_glyph.point.x);
                let run_width = (run_end_x - run_start_x).max(0.0);

                // Skip if run has no width
                if run_width <= 0.0 {
                    continue;
                }

                // Calculate run bounds using font metrics
                let baseline_y = run_origin.y + first_glyph.point.y;
                let font_size = glyph_run.font_size_px;
                let ascent = font_size * APPROX_ASCENT_RATIO;

                let run_bounds = LogicalRect::new(
                    LogicalPosition::new(run_start_x, baseline_y - ascent),
                    LogicalSize::new(run_width, font_size),
                );

                // Query the cursor type for this text node from the CSS property cache
                // Default to Text cursor (I-beam) for text nodes
                let cursor_type = self.get_cursor_type_for_text_node(source_node_id);

                // Construct the hit-test tag for cursor resolution
                // tag.0 = DomId (upper 32 bits) | NodeId (lower 32 bits)
                // tag.1 = TAG_TYPE_CURSOR | cursor_type
                let tag_value =
                    ((self.dom_id.inner as u64) << 32) | (source_node_id.index() as u64);
                let tag_type = TAG_TYPE_CURSOR | (cursor_type as u16);
                let tag_id = (tag_value, tag_type);

                builder.push_hit_test_area(run_bounds, tag_id);
            }
        }

        // Render inline objects (images, shapes/inline-blocks, etc.)
        // These are positioned by the text3 engine and need to be rendered at their calculated
        // positions. §3.2 (d3): a pure-cluster layout (dense len == items
        // len) has no objects BY CONSTRUCTION — skip the walk entirely.
        // (d6h) Sentinel-aware: the retirement form (empty items, dense
        // non-empty) is pure-cluster by construction.
        let pure_clusters = dense_view.is_some_and(|d| {
            !d.clusters.is_empty()
                && (layout.items.is_empty() || d.clusters.len() == layout.items.len())
        });
        if !pure_clusters {
            for positioned_item in &layout.items {
                self.paint_inline_object(builder, container_rect.origin, positioned_item);
            }
        }
    }

    /// Paints a single inline object (image, shape, or inline-block)
    fn paint_inline_object(
        &self,
        builder: &mut DisplayListBuilder,
        base_pos: LogicalPosition,
        positioned_item: &PositionedItem,
    ) {
        let ShapedItem::Object {
            content, bounds, ..
        } = &positioned_item.item
        else {
            // Other item types (e.g., breaks) don't produce painted output.
            return;
        };

        // Calculate the absolute position of this object
        // positioned_item.position is relative to the container
        let object_bounds = LogicalRect::new(
            LogicalPosition::new(
                base_pos.x + positioned_item.position.x,
                base_pos.y + positioned_item.position.y,
            ),
            LogicalSize::new(bounds.width, bounds.height),
        );

        match content {
            InlineContent::Image(image) => {
                if let ImageSource::Node(image_node) = &image.source {
                    // Live overlay→DOM resolution: the IFC snapshotted only the
                    // NODE (see fc.rs), so a runtime image swap is visible on
                    // every DL build. Attribute the item to the image node —
                    // not the IFC root — so the chokepoint's in-place patch
                    // (`DisplayList::patch_node_image`) finds it.
                    if let Some(image_ref) =
                        self.ctx.resolved_content().image_for_paint(*image_node)
                    {
                        let prev_node = builder.current_node();
                        builder.set_current_node(Some(*image_node));
                        builder.push_image(object_bounds, image_ref, BorderRadius::default());
                        builder.set_current_node(prev_node);
                    }
                } else if let Some(image_ref) = get_image_ref_for_image_source(
                    &image.source,
                    self.ctx.image_cache,
                    object_bounds.size,
                ) {
                    builder.push_image(object_bounds, image_ref, BorderRadius::default());
                }
            }
            InlineContent::Shape(shape) => {
                self.paint_inline_shape(builder, object_bounds, shape, bounds);
            }
            _ => {}
        }
    }

    // +spec:inline-block:a60a89 - inline-block painted atomically as pseudo-stacking-context per
    // E.2
    /// Paints an inline shape (inline-block background and border), mapped to
    /// the inline-block's OWN node: it is painted while its line's block is
    /// being painted, and the block's attribution made the box's paint the
    /// block's in the list - no face of its own for a button in a row to fade
    /// or patch, and its damage the block's. Only the node changes: the items
    /// stay in the block's content run (`current_layout`), which is where a
    /// cached copy of the run replays them.
    fn paint_inline_shape(
        &self,
        builder: &mut DisplayListBuilder,
        object_bounds: LogicalRect,
        shape: &InlineShape,
        bounds: &text3::cache::Rect,
    ) {
        let Some(node_id) = shape.source_node_id else {
            return;
        };
        let block = builder.current_node();
        builder.set_current_node(Some(node_id));
        self.paint_inline_shape_of(builder, object_bounds, shape, bounds, node_id);
        builder.set_current_node(block);
    }

    /// [`Self::paint_inline_shape`] for the inline-block `node_id`.
    fn paint_inline_shape_of(
        &self,
        builder: &mut DisplayListBuilder,
        object_bounds: LogicalRect,
        shape: &InlineShape,
        bounds: &text3::cache::Rect,
        node_id: NodeId,
    ) {
        // Render inline-block backgrounds and borders using their CSS styling
        // The text3 engine positions these correctly in the inline flow

        // If this inline-block establishes a stacking context, its background was
        // already painted by paint_node_background_and_border (called from
        // generate_for_stacking_context). Painting again here would cause
        // double-rendering. Skip it.
        if let Some(indices) = self.positioned_tree.tree.dom_to_layout.get(&node_id) {
            if let Some(&idx) = indices.first() {
                if self.establishes_stacking_context(idx.index()) {
                    return;
                }
            }
        }

        let styled_node_state =
            &self.ctx.styled_dom.styled_nodes.as_container()[node_id].styled_node_state;

        // Get all background layers (colors, gradients, images)
        let background_contents =
            get_background_contents(self.ctx.styled_dom, node_id, styled_node_state);

        // Get border information
        let border_info = get_border_info(self.ctx.styled_dom, node_id, styled_node_state);

        // An inline TABLE (CSS 2.2 17.5.1): its own box here is layer 1; the
        // layers above it - column, row and cell backgrounds, the resolved
        // collapsed borders - are `paint_table_items`, below, which a block
        // table's box painting calls and this one did not (an inline table
        // painted no cell background and no collapsed border at all). In the
        // collapsing model the table's border is part of the resolved grid,
        // so its box paints none, as a block table's.
        let inline_table = self
            .positioned_tree
            .tree
            .dom_to_layout
            .get(&node_id)
            .and_then(|indices| indices.first())
            .map(|idx| idx.index())
            .filter(|&index| {
                self.positioned_tree
                    .tree
                    .get(LayoutNodeId::new(index))
                    .is_some_and(|n| matches!(n.formatting_context, FormattingContext::Table))
            });
        let border_info = if inline_table.is_some_and(|t| self.table_is_border_collapsed(t)) {
            let mut without_border = border_info;
            without_border.widths = StyleBorderWidths {
                top: None,
                right: None,
                bottom: None,
                left: None,
            };
            without_border
        } else {
            border_info
        };

        // FIX: object_bounds is the margin-box position from text3.
        // We need to convert to border-box for painting backgrounds/borders.
        let (margins, border, padding) = self
            .positioned_tree
            .tree
            .dom_to_layout
            .get(&node_id)
            .and_then(|indices| indices.first())
            .map(|&idx| {
                self.positioned_tree.tree.nodes[idx.index()]
                    .box_props
                    .unpack()
            })
            .map_or_else(
                || {
                    (
                        crate::solver3::geometry::EdgeSizes::default(),
                        crate::solver3::geometry::EdgeSizes::default(),
                        crate::solver3::geometry::EdgeSizes::default(),
                    )
                },
                |bp| (bp.margin, bp.border, bp.padding),
            );

        // Convert margin-box bounds to border-box bounds
        let border_box_bounds = LogicalRect {
            origin: LogicalPosition {
                x: object_bounds.origin.x + margins.left,
                y: object_bounds.origin.y + margins.top,
            },
            size: LogicalSize {
                width: (object_bounds.size.width - margins.left - margins.right).max(0.0),
                height: (object_bounds.size.height - margins.top - margins.bottom).max(0.0),
            },
        };

        let element_size = PhysicalSizeImport {
            width: border_box_bounds.size.width,
            height: border_box_bounds.size.height,
        };

        // Get border radius for background clipping
        let simple_border_radius = get_border_radius(
            self.ctx.styled_dom,
            node_id,
            styled_node_state,
            element_size,
            self.ctx.viewport_size,
        );

        // Get style border radius for border rendering
        let style_border_radius =
            get_style_border_radius(self.ctx.styled_dom, node_id, styled_node_state);

        // Shadows, backgrounds and the border with border-box bounds - the
        // box painter's own sequence (an inline-block's shadow used to be
        // skipped here).
        self.paint_box_decorations(
            builder,
            node_id,
            styled_node_state,
            border_box_bounds,
            &border,
            &padding,
            &background_contents,
            &border_info,
            simple_border_radius,
            style_border_radius,
        );

        // The table layers 2-6 over the inline table's own box (see above).
        // A grid that cannot be analysed leaves the box as painted.
        if let Some(table) = inline_table {
            drop(self.paint_table_items(builder, table));
        }

        // Push hit-test area for this inline-block element
        // This is critical for buttons and other inline-block elements to receive
        // mouse events and display the correct cursor (e.g., cursor: pointer)
        if let Some(tag_id) = self.tag_id_of(Some(node_id)) {
            builder.push_hit_test_area(border_box_bounds, tag_id);
        }
    }

    // +spec:overflow:d1d5f6 - CSS 2.2 §9.9.1 stacking context creation and 7-layer paint order
    /// Determines if a node establishes a new stacking context based on CSS rules.
    // +spec:overflow:47b791 - z-index applies to positioned boxes; z-index:auto does not establish
    // stacking context +spec:positioning:8c6efd - Stacking contexts: positioned elements with
    // z-index != auto establish new stacking context +spec:positioning:b84cfa - z-index
    // stacking context creation: integer z-index on positioned elements creates SC; auto on
    // fixed/root creates SC +spec:positioning:d06368 - relative/absolute with z-index:auto do
    // not form stacking context but are painted as if they did
    fn establishes_stacking_context(&self, node_index: usize) -> bool {
        node_establishes_stacking_context(
            self.ctx.styled_dom,
            self.positioned_tree.tree,
            node_index,
        ) || node_slides_on_the_animation_channel(
            self.gpu_value_cache,
            self.positioned_tree.tree,
            node_index,
        )
    }

    /// Is the box at `node_index` a popup the page shows over itself: a `<transient-window>` of
    /// the default dock that is laid out in this window at all? A window that opens windows lays
    /// its popups out nowhere (they are `display: none` here), an inline panel is content of the
    /// page; what is left is the overlay of a window with one surface, which is over everything.
    fn is_top_layer(&self, node_index: usize) -> bool {
        node_is_top_layer(self.ctx.styled_dom, self.positioned_tree.tree, node_index)
    }

    /// Is the box at `node_index` a positioned box painted at step 8 of its
    /// stacking context without being one (see
    /// [`node_paints_as_positioned_box`])?
    fn paints_as_positioned_box(&self, node_index: usize) -> bool {
        node_paints_as_positioned_box(
            self.ctx.styled_dom,
            self.positioned_tree.tree,
            node_index,
        ) && !node_slides_on_the_animation_channel(
            self.gpu_value_cache,
            self.positioned_tree.tree,
            node_index,
        )
    }

    /// Is the box at `node_index` being dragged? Painted last among what its
    /// walk paints at its level, over everything (W3C).
    fn is_being_dragged(&self, node_index: usize) -> bool {
        self.positioned_tree
            .tree
            .get(LayoutNodeId::new(node_index))
            .and_then(|node| node.dom_node_id)
            .is_some_and(|dom_id| self.get_styled_node_state(dom_id).dragging)
    }
}

/// Is the box at `node_index` moved by the animation channel right now - a
/// rebuild's slide (`animation: move`), an entrance or exit track?
///
/// Such a box is painted through a reference frame, exactly like a box with a
/// CSS `transform`, and a transformed box is a stacking context and the
/// containing block of its positioned descendants (CSS Transforms 1 §2). So
/// it is one while it moves: its `position: absolute` children are painted
/// inside its frame and move with it, instead of jumping to their new place
/// while the box slides. The key population this reads is part of the
/// display list's cache key (`GpuValueCache::dl_emission_fingerprint`), so a
/// slide that starts or ends rebuilds the list.
pub(crate) fn node_slides_on_the_animation_channel(
    gpu_value_cache: Option<&GpuValueCache>,
    tree: &LayoutTree,
    node_index: usize,
) -> bool {
    let Some(cache) = gpu_value_cache else {
        return false;
    };
    tree.get(LayoutNodeId::new(node_index))
        .and_then(|node| node.dom_node_id)
        .is_some_and(|dom_id| {
            cache.anim_transform_keys.contains_key(&dom_id)
                && cache.anim_current_transform_values.contains_key(&dom_id)
        })
}

/// Is the box at `node_index` a positioned box with `z-index: auto` that is
/// not a stacking context - `position: relative` or `absolute` and nothing
/// else that makes one (opacity, a transform, a filter)?
///
/// CSS 2.2 Appendix E paints such a box at step 8 of its stacking context, in
/// tree order with the stacking contexts of level 0 (a transformed or
/// translucent box) and after every in-flow box of the context - not where
/// the in-flow walk reaches it. (Fixed and sticky boxes are always stacking
/// contexts: `node_establishes_stacking_context`.)
pub(crate) fn node_paints_as_positioned_box(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    node_index: usize,
) -> bool {
    let Some(dom_id) = tree
        .get(LayoutNodeId::new(node_index))
        .and_then(|node| node.dom_node_id)
    else {
        return false;
    };
    matches!(
        get_position_type(styled_dom, Some(dom_id)),
        LayoutPosition::Relative | LayoutPosition::Absolute
    ) && crate::solver3::getters::is_z_index_auto(styled_dom, Some(dom_id))
        && !node_establishes_stacking_context(styled_dom, tree, node_index)
}

/// Is the box at `node_index` a popup the page shows over itself: a `<transient-window>` of the
/// default dock that is laid out in this window at all? A window that opens windows lays its popups
/// out nowhere (they are `display: none` here), an inline panel is content of the page; what is
/// left is the overlay of a window with one surface. It is painted in the TOP LAYER of the window -
/// over everything the page has, in none of the page's frames - as the OS window it stands in for
/// was above its parent's whole window (`DisplayListGenerator::file_box_into_context`,
/// `scroll_chain::box_anchor`).
pub(crate) fn node_is_top_layer(styled_dom: &StyledDom, tree: &LayoutTree, node_index: usize) -> bool {
    tree.get(LayoutNodeId::new(node_index))
        .and_then(|node| node.dom_node_id)
        .is_some_and(|dom_id| {
            matches!(
                styled_dom.node_data.as_container()[dom_id].get_node_type(),
                NodeType::TransientWindow(config)
                    if config.dock == azul_core::transient::TransientDock::Popup
            )
        })
}

/// Does the box at `node_index` paint as a stacking context of its own?
///
/// The display list's answer (`DisplayListGenerator::establishes_stacking_context`),
/// shared with `scroll_chain::box_anchor`: a stacking context wraps
/// everything painted inside it in groups the walk cannot close around a
/// descendant, so no descendant's containing block can take it out of one.
pub(crate) fn node_establishes_stacking_context(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    node_index: usize,
) -> bool {
    let Some(node) = tree.get(LayoutNodeId::new(node_index)) else {
        return false;
    };
    let Some(dom_id) = node.dom_node_id else {
        return false;
    };

    // CSS Regions 1: a region is a stacking context, the one the fragments
    // of its flow's content are painted in.
    if tree
        .warm(LayoutNodeId::new(node_index))
        .and_then(|w| w.flow.as_deref())
        .is_some_and(|flow| flow.region.is_some())
    {
        return true;
    }

    let position = get_position_type(styled_dom, Some(dom_id));
    let z_auto = crate::solver3::getters::is_z_index_auto(styled_dom, Some(dom_id));

    // +spec:position-sticky:66ba22 - fixed and sticky positioned boxes form a stacking context
    if position == LayoutPosition::Fixed || position == LayoutPosition::Sticky {
        return true;
    }

    // +spec:positioning:d06368 - relative/absolute with z-index:auto do not form stacking
    // context BY THEIR Z-INDEX. They still form one for every other reason below
    // (opacity < 1, a transform): returning here for `z-index: auto` skipped those
    // checks, so an absolutely positioned element with `opacity: 0` painted fully
    // opaque (the Tooltip widget's hidden tip was always visible).
    if position == LayoutPosition::Absolute && !z_auto {
        return true;
    }

    // position:relative with explicit z-index integer establishes stacking context
    if position == LayoutPosition::Relative && !z_auto {
        return true;
    }

    if let Some(styled_node) = styled_dom.styled_nodes.as_container().get(dom_id) {
        let node_state = &styled_node.styled_node_state;

        // Opacity < 1 (GPU: fast path via compact cache)
        if crate::solver3::getters::get_opacity(styled_dom, dom_id, node_state) < 1.0 {
            return true;
        }

        // Transform != none (GPU: has_transform bit check, then slow walk only if set)
        if let Some(t) = crate::solver3::getters::get_transform(styled_dom, dom_id, node_state) {
            if !t.is_empty() {
                return true;
            }
        }

        // `filter` other than `none` (Filter Effects 1, section 5): the filter
        // applies to the element and its descendants as ONE group, and the
        // display list paints a filter only around a stacking context. Without
        // this a filter on an ordinary box was silently dropped - an icon's
        // tint above all (ledger E15). Fast path: the compact cache's bit.
        if crate::solver3::getters::get_filter(styled_dom, dom_id, node_state)
            .is_some_and(|f| !f.as_ref().is_empty())
        {
            return true;
        }
    }

    false
}

/// Helper struct to pass layout results to the display list generator.
///
/// Combines the layout tree with pre-calculated absolute positions for each node.
/// The positions are stored separately because they are computed in a final
/// positioning pass after layout is complete.
#[derive(Debug)]
pub struct PositionedTree<'a> {
    /// The layout tree containing all nodes with their computed sizes
    pub tree: &'a LayoutTree,
    /// Map from node index to its absolute position in the document
    pub calculated_positions: &'a super::PositionVec,
}

/// Expands `clip_rect` outward by the `overflow-clip-margin` value on axes that use `overflow:
/// clip`.
///
/// Per CSS Overflow 3 §3.2, `overflow-clip-margin` only applies to `overflow: clip` —
/// it has no effect on `overflow: hidden`, `scroll`, or `auto`.
#[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                             // pixel/coord path or to avoid churning call sites for
                                             // a perf-neutral change)
fn apply_overflow_clip_margin(
    clip_rect: &mut LogicalRect,
    overflow_x: &super::getters::MultiValue<LayoutOverflow>,
    overflow_y: &super::getters::MultiValue<LayoutOverflow>,
    styled_dom: &StyledDom,
    dom_id: NodeId,
    styled_node_state: &azul_core::styled_dom::StyledNodeState,
) {
    if !overflow_x.is_clip() && !overflow_y.is_clip() {
        return;
    }
    let clip_margin = get_overflow_clip_margin_property(styled_dom, dom_id, styled_node_state);
    let Some(margin_val) = clip_margin.exact() else {
        return;
    };
    let m = margin_val.inner.to_pixels_internal(0.0, 0.0, 0.0).max(0.0);
    if m <= 0.0 {
        return;
    }
    if overflow_x.is_clip() {
        clip_rect.origin.x -= m;
        clip_rect.size.width += m * 2.0;
    }
    if overflow_y.is_clip() {
        clip_rect.origin.y -= m;
        clip_rect.size.height += m * 2.0;
    }
}

fn get_scroll_id(id: Option<NodeId>) -> LocalScrollId {
    id.map_or(0, |i| i.index() as u64)
}

/// Calculates the actual content size of a node, including all children and text.
/// This is used to determine if scrollbars should appear for overflow: auto.
// +spec:overflow:c2ed94 - replaced element overflow is ink overflow (not scrollable);
// replaced elements (images) don't contribute scrollable overflow here
fn get_scroll_content_size(
    node: &LayoutNodeHot,
    warm: Option<&LayoutNodeWarm>,
    // Compare the dense extent with the sparse walk (`DenseTextMode::Verify`).
    verify_dense: bool,
) -> LogicalSize {
    // The stored `overflow_content_size` participates but does NOT
    // early-return: it is a snapshot from some earlier pass, and for a node
    // whose IFC laid out after it was written (the absolutely positioned
    // placeholder <p> on the first device frame) it can be a few pixels
    // tall. The per-axis overflow-visible clip rescue takes THIS value as
    // the live extent, so the early return collapsed the placeholder's clip
    // to a strip of glyph tops until the next full restyle rebuilt it
    // (2026-08-31 first-draw report). Union it with the node size and the
    // live inline extent below - a cached scroll extent is not authoritative
    // for a node whose inline content is fresher.
    let stored = warm.and_then(|w| w.overflow_content_size);

    // Start with the node's own size
    let mut content_size = node.used_size.unwrap_or_default();
    if let Some(st) = stored {
        content_size.width = content_size.width.max(st.width);
        content_size.height = content_size.height.max(st.height);
    }

    // If this node has text layout, calculate the bounds of all text items
    if let Some(cached_layout) = warm.and_then(|w| w.inline_layout_result.as_ref()) {
        let text_layout = &cached_layout.layout;
        // §3.2 (d3): the extent from the DENSE arrays when retained and the
        // layout is pure clusters — width from base advances (== the sparse
        // bounds().width since d2), height from the d3-filled line heights.
        // Mixed layouts (objects/tabs) keep the sparse walk.
        let dense_extent = cached_layout.dense.as_ref().and_then(|d| {
            // (d6h) Sentinel-aware: post-retirement the stored items are
            // EMPTY and dense IS the content — the old equality guard
            // read n != 0 and rejected the dense arm, zeroing the
            // extent (no scrollbar, dead caret-reveal; caught by
            // caret_scroll_glide under the d7 default flip). Mixed
            // layouts (flag-off with objects/tabs) still fall back.
            if d.clusters.is_empty() {
                return None;
            }
            if !text_layout.items.is_empty() && d.clusters.len() != text_layout.items.len() {
                return None;
            }
            let max_x = d
                .clusters
                .iter()
                .map(|c| c.x + c.advance)
                .fold(0.0f32, f32::max);
            let max_y = d
                .lines
                .iter()
                .map(|l| l.top_y + l.height)
                .fold(0.0f32, f32::max);
            Some((max_x, max_y))
        });
        let (max_x, max_y) = if let Some((dx, dy)) = dense_extent {
            if verify_dense {
                let mut sx: f32 = 0.0;
                let mut sy: f32 = 0.0;
                for positioned_item in &text_layout.items {
                    let item_bounds = positioned_item.item.bounds();
                    sx = sx.max(positioned_item.position.x + item_bounds.width);
                    sy = sy.max(positioned_item.position.y + item_bounds.height);
                }
                assert!(
                    (sx - dx).abs() < 0.01 && (sy - dy).abs() < 0.01,
                    "d3 verify: scroll extent diverged (sparse {sx}x{sy} vs dense {dx}x{dy})"
                );
            }
            (dx, dy)
        } else {
            let mut max_x: f32 = 0.0;
            let mut max_y: f32 = 0.0;
            for positioned_item in &text_layout.items {
                let item_bounds = positioned_item.item.bounds();
                let item_right = positioned_item.position.x + item_bounds.width;
                let item_bottom = positioned_item.position.y + item_bounds.height;
                max_x = max_x.max(item_right);
                max_y = max_y.max(item_bottom);
            }
            (max_x, max_y)
        };

        // Use the maximum extent as content size if it's larger
        content_size.width = content_size.width.max(max_x);
        content_size.height = content_size.height.max(max_y);
    }

    content_size
}

/// How often the display lists of this thread walked a box's scroll chain
/// (`ScrollChain::of`) for `DisplayListGenerator::enter_scroll_chain`: what
/// the tests read to say the positioned boxes of one parent share one walk.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static SCROLL_CHAIN_WALKS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// How many texts the inline content painter entered into its per-block
    /// maps of inline boxes on this thread (texts with a box around them).
    pub(crate) static INLINE_BOX_MEMO_ENTRIES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// How often the selection and caret painters of this thread asked for a
/// text block's lines as a copy (`materialized_inline_layout_for_node`): what
/// the tests read to say a block without a selection or a caret costs none.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static INLINE_LAYOUT_COPIES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// How many entries of a DOM's tag list the tag lookups of this thread read
/// ([`get_tag_id`], [`tags_by_node`]): what the size sweep of the tests reads
/// to say a display list looks at the list once, not once per box.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static TAG_LIST_READS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The hit-test tag of DOM node `id`: its first entry in the DOM's tag list,
/// found by reading the list from the front. One ask costs the list, so a
/// pass that asks for every box goes through
/// [`DisplayListGenerator::tag_id_of`] instead.
fn get_tag_id(dom: &StyledDom, id: Option<NodeId>) -> Option<DisplayListTagId> {
    let node_id = id?;
    let tag_mapping = dom
        .tag_ids_to_node_ids
        .as_ref()
        .iter()
        .find(|m| {
            #[cfg(test)]
            TAG_LIST_READS.with(|n| n.set(n.get() + 1));
            m.node_id.into_crate_internal() == Some(node_id)
        })?;
    Some((tag_mapping.tag_id.inner, TAG_TYPE_DOM_NODE))
}

/// Every node's hit-test tag by node index, `None` for a node without one:
/// for each node the FIRST of its entries in the DOM's tag list, the one
/// [`get_tag_id`] finds. One read of the list.
fn tags_by_node(dom: &StyledDom) -> Vec<Option<u64>> {
    let mut tags = vec![None; dom.node_data.as_ref().len()];
    for mapping in dom.tag_ids_to_node_ids.as_ref() {
        #[cfg(test)]
        TAG_LIST_READS.with(|n| n.set(n.get() + 1));
        let Some(node) = mapping.node_id.into_crate_internal() else {
            continue;
        };
        if let Some(slot) = tags.get_mut(node.index()) {
            if slot.is_none() {
                *slot = Some(mapping.tag_id.inner);
            }
        }
    }
    tags
}

/// The ids the links of `dom` point at: the fragment of every `<a>` whose
/// `href` is `#id` with a non-empty `id`. One read of the DOM.
fn link_targets_of(dom: &StyledDom) -> std::collections::BTreeSet<String> {
    dom.node_data
        .as_ref()
        .iter()
        .filter(|data| matches!(data.get_node_type(), NodeType::A))
        .filter_map(|data| {
            let href = data.layout_attribute(azul_core::layout_inputs::LayoutAttribute::Href)?;
            href.as_str()
                .trim()
                .strip_prefix('#')
                .filter(|id| !id.is_empty())
                .map(String::from)
        })
        .collect()
}

/// The node of an atomic inline of an inline layout: the `<img>` of an
/// image, the box of an inline-block. `None` for anything else.
fn inline_content_node(content: &InlineContent) -> Option<NodeId> {
    match content {
        InlineContent::Image(image) => match &image.source {
            ImageSource::Node(node) => Some(*node),
            _ => None,
        },
        InlineContent::Shape(shape) => shape.source_node_id,
        _ => None,
    }
}

/// What an item of an inline layout belongs to
/// ([`DisplayListGenerator::inline_link_owners`]).
#[derive(Debug, Default)]
struct InlineLinkOwners {
    /// The link (`<a href>`) whose area the item is part of.
    link: Option<NodeId>,
    /// The ids, with their elements, of the link targets the item may begin.
    targets: Vec<(AzString, NodeId)>,
}

/// Resolve an [`ImageSource`] (as carried by an inline `InlineContent::Image`)
/// to a concrete [`ImageRef`] ready for `push_image`.
///
/// `target_size` is the object's logical box size, used only to size the raster
/// when rasterizing an SVG source.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded graphics/coord/font/
                                                                   // fixed-point/debug-marker cast
fn get_image_ref_for_image_source(
    source: &ImageSource,
    image_cache: &azul_core::resources::ImageCache,
    target_size: LogicalSize,
) -> Option<ImageRef> {
    match source {
        ImageSource::Ref(image_ref) => Some(image_ref.clone()),
        // Node-scoped content resolves through the overlay→DOM resolver, which
        // needs the LayoutContext — `paint_inline_object` handles that arm
        // BEFORE calling here. A caller without a resolver cannot paint it.
        ImageSource::Node(_) => None,
        ImageSource::Url(url) => {
            // CSS url() image — resolved exactly like `background-image`: look it
            // up in the ImageCache by its CSS id (see DisplayListBuilder::push_background_layer).
            let css_id: AzString = url.clone().into();
            image_cache.get_css_image_id(&css_id).cloned()
        }
        ImageSource::Data(bytes) => {
            // Encoded image bytes (PNG/JPEG/…): decode to a RawImage, then build
            // an ImageRef. The `decode` module is gated on `std` and the decoder
            // itself needs the `image` crate (`image_decoding`).
            #[cfg(all(feature = "std", feature = "image_decoding"))]
            {
                use crate::image::decode::{
                    decode_raw_image_from_any_bytes, ResultRawImageDecodeImageError,
                };
                if let ResultRawImageDecodeImageError::Ok(raw) =
                    decode_raw_image_from_any_bytes(bytes)
                {
                    return ImageRef::new_rawimage(raw);
                }
                None
            }
            #[cfg(not(all(feature = "std", feature = "image_decoding")))]
            {
                // The document handed us encoded image bytes and this build
                // cannot decode them — the image just vanishes. Say so once.
                report_once("image-decoding-missing", || {
                    String::from(
                        "[azul][image] encoded image data present, but this build lacks the \
                         `image_decoding` (+`std`) feature — images from encoded bytes will NOT \
                         appear",
                    )
                });
                let _ = bytes;
                None
            }
        }
        ImageSource::Svg(svg) => {
            // Rasterize the SVG source to the object's box size using the CPU SVG
            // renderer. Needs the `cpurender` feature.
            #[cfg(feature = "cpurender")]
            {
                let w = (target_size.width.round() as u32).max(1);
                let h = (target_size.height.round() as u32).max(1);
                crate::cpurender::render_svg_to_imageref(svg.as_bytes(), w, h).ok()
            }
            #[cfg(not(feature = "cpurender"))]
            {
                // Inline SVG images rasterize through the CPU renderer; without
                // it they silently vanish from the frame. Say so once.
                report_once("svg-image-source-without-cpurender", || {
                    String::from(
                        "[azul][svg] an SVG image source is present, but this build has no \
                         `cpurender` feature — SVG images will NOT appear",
                    )
                });
                let _ = (svg, target_size);
                None
            }
        }
        ImageSource::Placeholder(_) => {
            // Layout-only placeholder: reserves space, paints nothing.
            None
        }
    }
}

/// Get the bounds of a display list item in window-logical coordinates.
fn get_display_item_bounds(item: &DisplayListItem) -> Option<WindowLogicalRect> {
    item.bounds().map(WindowLogicalRect::from)
}

/// Clip a display list item to page bounds and offset to page-relative coordinates.
/// Returns None if the item is completely outside the page bounds.
#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn clip_and_offset_display_item(
    item: &DisplayListItem,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    match item {
        // Pagination moves items between pages by translating their bounds.
        // A stroked path carries its geometry in USER SPACE and is mapped
        // into `bounds` by the renderer, so translating the box translates
        // the drawing with it - nothing else has to move.
        DisplayListItem::StrokedPath {
            bounds,
            path,
            view_box,
            color,
            width,
            outline,
            mask,
        } => {
            let b = bounds.into_inner();
            if b.origin.y + b.size.height < page_top || b.origin.y > page_bottom {
                return None;
            }
            Some(DisplayListItem::StrokedPath {
                bounds: offset_rect_y(b, -page_top).into(),
                path: path.clone(),
                view_box: *view_box,
                color: *color,
                width: *width,
                outline: outline.clone(),
                mask: mask.clone(),
            })
        }
        DisplayListItem::Rect {
            bounds,
            color,
            border_radius,
        } => clip_rect_item(
            bounds.into_inner(),
            *color,
            *border_radius,
            page_top,
            page_bottom,
        ),

        DisplayListItem::Border {
            bounds,
            widths,
            colors,
            styles,
            border_radius,
        } => clip_border_item(
            bounds.into_inner(),
            *widths,
            *colors,
            *styles,
            *border_radius,
            page_top,
            page_bottom,
        ),

        DisplayListItem::SelectionRect {
            bounds,
            border_radius,
            color,
        } => clip_selection_rect_item(
            bounds.into_inner(),
            *border_radius,
            *color,
            page_top,
            page_bottom,
        ),

        DisplayListItem::CursorRect { bounds, color } => {
            clip_cursor_rect_item(bounds.into_inner(), *color, page_top, page_bottom)
        }

        DisplayListItem::Image {
            bounds,
            image,
            border_radius,
        } => clip_image_item(
            bounds.into_inner(),
            image.clone(),
            *border_radius,
            page_top,
            page_bottom,
        ),

        DisplayListItem::TextLayout {
            layout,
            bounds,
            font_hash,
            font_size_px,
            color,
        } => clip_text_layout_item(
            layout,
            bounds.into_inner(),
            *font_hash,
            *font_size_px,
            *color,
            page_top,
            page_bottom,
        ),

        DisplayListItem::Text {
            glyphs,
            font_hash,
            font_size_px,
            color,
            clip_rect,
            line_box,
            ..
        } => clip_text_item(
            glyphs,
            *font_hash,
            *font_size_px,
            *color,
            clip_rect.into_inner(),
            line_box.into_inner(),
            page_top,
            page_bottom,
        ),

        DisplayListItem::Underline {
            bounds,
            color,
            thickness,
        } => clip_text_decoration_item(
            bounds.into_inner(),
            *color,
            *thickness,
            TextDecorationType::Underline,
            page_top,
            page_bottom,
        ),

        DisplayListItem::Strikethrough {
            bounds,
            color,
            thickness,
        } => clip_text_decoration_item(
            bounds.into_inner(),
            *color,
            *thickness,
            TextDecorationType::Strikethrough,
            page_top,
            page_bottom,
        ),

        DisplayListItem::Overline {
            bounds,
            color,
            thickness,
        } => clip_text_decoration_item(
            bounds.into_inner(),
            *color,
            *thickness,
            TextDecorationType::Overline,
            page_top,
            page_bottom,
        ),

        DisplayListItem::ScrollBar {
            bounds,
            color,
            orientation,
            opacity_key,
            hit_id,
        } => clip_scrollbar_item(
            bounds.into_inner(),
            *color,
            *orientation,
            *opacity_key,
            *hit_id,
            page_top,
            page_bottom,
        ),

        DisplayListItem::HitTestArea { bounds, tag } => {
            clip_hit_test_area_item(bounds.into_inner(), *tag, page_top, page_bottom)
        }

        // A link is on every page it reaches, cut to the page.
        DisplayListItem::Hyperlink { bounds, href } => {
            clip_rect_bounds(bounds.into_inner(), page_top, page_bottom).map(|clipped| {
                DisplayListItem::Hyperlink {
                    bounds: clipped.into(),
                    href: href.clone(),
                }
            })
        }

        // A link target is where its element begins: on the page its top
        // edge is on, and on no other (a tall section is not the target of a
        // link on every page it fills). It may be empty (`<div id>`).
        DisplayListItem::LinkTarget { bounds, id } => {
            let b = bounds.into_inner();
            (b.origin.y >= page_top && b.origin.y < page_bottom).then(|| {
                DisplayListItem::LinkTarget {
                    bounds: LogicalRect::new(
                        LogicalPosition::new(b.origin.x, b.origin.y - page_top),
                        LogicalSize::new(
                            b.size.width,
                            b.size.height.min(page_bottom - b.origin.y),
                        ),
                    )
                    .into(),
                    id: id.clone(),
                }
            })
        }

        DisplayListItem::VirtualView {
            child_dom_id,
            bounds,
            clip_rect,
            content_offset,
        } => clip_virtual_view_item(
            *child_dom_id,
            bounds.into_inner(),
            clip_rect.into_inner(),
            *content_offset,
            page_top,
            page_bottom,
        ),

        // ScrollBarStyled - clip based on overall bounds
        DisplayListItem::ScrollBarStyled { info } => {
            let bounds = info.bounds;
            if bounds.0.origin.y + bounds.0.size.height < page_top
                || bounds.0.origin.y > page_bottom
            {
                None
            } else {
                // Clone and offset all the internal bounds
                let mut clipped_info = (**info).clone();
                let y_offset = -page_top;
                clipped_info.bounds =
                    offset_rect_y(clipped_info.bounds.into_inner(), y_offset).into();
                clipped_info.track_bounds =
                    offset_rect_y(clipped_info.track_bounds.into_inner(), y_offset).into();
                clipped_info.thumb_bounds =
                    offset_rect_y(clipped_info.thumb_bounds.into_inner(), y_offset).into();
                if let Some(b) = clipped_info.button_decrement_bounds {
                    clipped_info.button_decrement_bounds =
                        Some(offset_rect_y(b.into_inner(), y_offset).into());
                }
                if let Some(b) = clipped_info.button_increment_bounds {
                    clipped_info.button_increment_bounds =
                        Some(offset_rect_y(b.into_inner(), y_offset).into());
                }
                Some(DisplayListItem::ScrollBarStyled {
                    info: Box::new(clipped_info),
                })
            }
        }

        // State management items - skip for now (would need proper per-page tracking)
        DisplayListItem::PushClip { .. }
        | DisplayListItem::PopClip
        | DisplayListItem::PushScrollFrame { .. }
        | DisplayListItem::PopScrollFrame
        | DisplayListItem::PushStackingContext { .. }
        | DisplayListItem::PopStackingContext
        | DisplayListItem::VirtualViewPlaceholder { .. }
        // A live web page has no printed form: a page of paged output shows
        // what the box itself paints (its fallback content, if any).
        | DisplayListItem::WebView { .. } => None,

        // Gradient items - simple bounds check
        DisplayListItem::LinearGradient {
            bounds,
            gradient,
            border_radius,
        } => {
            if bounds.0.origin.y + bounds.0.size.height < page_top
                || bounds.0.origin.y > page_bottom
            {
                None
            } else {
                Some(DisplayListItem::LinearGradient {
                    bounds: offset_rect_y(bounds.into_inner(), -page_top).into(),
                    gradient: gradient.clone(),
                    border_radius: *border_radius,
                })
            }
        }
        DisplayListItem::RadialGradient {
            bounds,
            gradient,
            border_radius,
        } => {
            if bounds.0.origin.y + bounds.0.size.height < page_top
                || bounds.0.origin.y > page_bottom
            {
                None
            } else {
                Some(DisplayListItem::RadialGradient {
                    bounds: offset_rect_y(bounds.into_inner(), -page_top).into(),
                    gradient: gradient.clone(),
                    border_radius: *border_radius,
                })
            }
        }
        DisplayListItem::ConicGradient {
            bounds,
            gradient,
            border_radius,
        } => {
            if bounds.0.origin.y + bounds.0.size.height < page_top
                || bounds.0.origin.y > page_bottom
            {
                None
            } else {
                Some(DisplayListItem::ConicGradient {
                    bounds: offset_rect_y(bounds.into_inner(), -page_top).into(),
                    gradient: gradient.clone(),
                    border_radius: *border_radius,
                })
            }
        }

        // BoxShadow - simple bounds check
        DisplayListItem::BoxShadow {
            bounds,
            shadow,
            border_radius,
        } => {
            if bounds.0.origin.y + bounds.0.size.height < page_top
                || bounds.0.origin.y > page_bottom
            {
                None
            } else {
                Some(DisplayListItem::BoxShadow {
                    bounds: offset_rect_y(bounds.into_inner(), -page_top).into(),
                    shadow: *shadow,
                    border_radius: *border_radius,
                })
            }
        }

        // Filter effects - skip for now (would need proper per-page tracking)
        DisplayListItem::PushFilter { .. }
        | DisplayListItem::PopFilter
        | DisplayListItem::PushBackdropFilter { .. }
        | DisplayListItem::PopBackdropFilter
        | DisplayListItem::PushOpacity { .. }
        | DisplayListItem::PopOpacity
        | DisplayListItem::PushReferenceFrame { .. }
        | DisplayListItem::PopReferenceFrame
        | DisplayListItem::PushTextShadow { .. }
        | DisplayListItem::PopTextShadow
        | DisplayListItem::PushImageMaskClip { .. }
        | DisplayListItem::PopImageMaskClip => None,
    }
}

// Helper functions for clip_and_offset_display_item

/// Internal enum for text decoration type dispatch
#[derive(Debug, Clone, Copy)]
enum TextDecorationType {
    Underline,
    Strikethrough,
    Overline,
}

/// Clips a filled rectangle to page bounds.
fn clip_rect_item(
    bounds: LogicalRect,
    color: ColorU,
    border_radius: BorderRadius,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| DisplayListItem::Rect {
        bounds: clipped.into(),
        color,
        border_radius,
    })
}

/// Clips a border to page bounds, hiding top/bottom borders when clipped.
fn clip_border_item(
    bounds: LogicalRect,
    widths: StyleBorderWidths,
    colors: StyleBorderColors,
    styles: StyleBorderStyles,
    border_radius: StyleBorderRadius,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    let original_bounds = bounds;
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| {
        let new_widths = adjust_border_widths_for_clipping(
            widths,
            original_bounds,
            clipped,
            page_top,
            page_bottom,
        );
        DisplayListItem::Border {
            bounds: clipped.into(),
            widths: new_widths,
            colors,
            styles,
            border_radius,
        }
    })
}

/// Adjusts border widths when a border is clipped at page boundaries.
/// Hides top border if clipped at top, bottom border if clipped at bottom.
fn adjust_border_widths_for_clipping(
    mut widths: StyleBorderWidths,
    original_bounds: LogicalRect,
    clipped: LogicalRect,
    page_top: f32,
    page_bottom: f32,
) -> StyleBorderWidths {
    // Hide top border if we clipped the top
    if clipped.origin.y > 0.0 && original_bounds.origin.y < page_top {
        widths.top = None;
    }

    // Hide bottom border if we clipped the bottom
    let original_bottom = original_bounds.origin.y + original_bounds.size.height;
    let clipped_bottom = clipped.origin.y + clipped.size.height;
    if original_bottom > page_bottom && clipped_bottom >= page_bottom - page_top - 1.0 {
        widths.bottom = None;
    }

    widths
}

/// Clips a selection rectangle to page bounds.
fn clip_selection_rect_item(
    bounds: LogicalRect,
    border_radius: BorderRadius,
    color: ColorU,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| DisplayListItem::SelectionRect {
        bounds: clipped.into(),
        border_radius,
        color,
    })
}

/// Clips a cursor rectangle to page bounds.
fn clip_cursor_rect_item(
    bounds: LogicalRect,
    color: ColorU,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| DisplayListItem::CursorRect {
        bounds: clipped.into(),
        color,
    })
}

/// Clips an image to page bounds if it overlaps the page.
fn clip_image_item(
    bounds: LogicalRect,
    image: ImageRef,
    border_radius: BorderRadius,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    if !rect_intersects(&bounds, page_top, page_bottom) {
        return None;
    }
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| DisplayListItem::Image {
        bounds: clipped.into(),
        image,
        border_radius,
    })
}

/// Draws the part `fragment` of a footnote onto a page, its top at `page_y`:
/// the note's own display items (and, around those drawn, its own clips and
/// stacking contexts), moved from where the note is parked on the canvas. A
/// whole note is moved as it is; a part of one that is split over pages is
/// cut out of it like a page is cut out of the canvas
/// ([`clip_and_offset_display_item`]): the lines of the part, the slice of
/// its backgrounds and borders.
fn push_note_fragment(
    full_display_list: &DisplayList,
    footnotes: &crate::solver3::footnotes::Footnotes,
    fragment: crate::solver3::footnotes::NoteFragment,
    page_y: f32,
    page_items: &mut Vec<DisplayListItem>,
    page_node_mapping: &mut Vec<Option<NodeId>>,
) {
    let (Some(note), Some((first, last))) = (
        footnotes.notes.get(fragment.note),
        footnotes.item_range(fragment.note),
    ) else {
        return;
    };
    let whole = fragment.from <= 0.01 && fragment.to >= note.height - 0.01;
    let (band_start, band_end) = (note.top + fragment.from, note.top + fragment.to);
    let moved = |item: &DisplayListItem| -> Option<DisplayListItem> {
        if whole {
            Some(offset_display_item_y(item, page_y - note.top))
        } else {
            clip_and_offset_display_item(item, band_start, band_end)
                .map(|clipped| offset_display_item_y(&clipped, page_y))
        }
    };
    let moved_marker = |item: &DisplayListItem| -> DisplayListItem {
        if whole {
            offset_display_item_y(item, page_y - note.top)
        } else {
            rebase_marker_into_band(item, band_start, band_end, page_y)
        }
    };
    let mut open: Vec<(usize, bool)> = Vec::new();
    for item_idx in first..=last {
        let Some(item) = full_display_list.items.get(item_idx) else {
            break;
        };
        if item.is_push_marker() {
            open.push((item_idx, false));
            continue;
        }
        if item.is_pop_marker() {
            if let Some((_, true)) = open.pop() {
                page_items.push(item.clone());
                page_node_mapping.push(None);
            }
            continue;
        }
        if footnotes.owner(item_idx) != Some(fragment.note) {
            continue;
        }
        let Some(drawn) = moved(item) else {
            continue;
        };
        for (marker_idx, emitted) in &mut open {
            if !*emitted && footnotes.owner(*marker_idx) == Some(fragment.note) {
                page_items.push(moved_marker(&full_display_list.items[*marker_idx]));
                page_node_mapping.push(None);
                *emitted = true;
            }
        }
        page_items.push(drawn);
        page_node_mapping.push(
            full_display_list
                .node_mapping
                .get(item_idx)
                .copied()
                .flatten(),
        );
    }
    for (marker_idx, emitted) in open.iter().rev() {
        if *emitted {
            if let Some(pop) = full_display_list.items[*marker_idx].matching_pop() {
                page_items.push(pop);
                page_node_mapping.push(None);
            }
        }
    }
}

/// A clip, stacking-context or scroll-frame marker cut to the band of the
/// canvas from `band_start` to `band_end` and moved so that the band's top
/// stands at `page_y` on the page - what the slicer does with the markers
/// of a page's own slice, for a part of a footnote.
fn rebase_marker_into_band(
    item: &DisplayListItem,
    band_start: f32,
    band_end: f32,
    page_y: f32,
) -> DisplayListItem {
    let rebase = |r: LogicalRect| -> LogicalRect {
        let top = r.origin.y.max(band_start);
        let bottom = (r.origin.y + r.size.height).min(band_end);
        LogicalRect {
            origin: LogicalPosition {
                x: r.origin.x,
                y: (top - band_start) + page_y,
            },
            size: LogicalSize {
                width: r.size.width,
                height: (bottom - top).max(0.0),
            },
        }
    };
    match item {
        DisplayListItem::PushClip {
            bounds,
            border_radius,
        } => DisplayListItem::PushClip {
            bounds: rebase(bounds.0).into(),
            border_radius: *border_radius,
        },
        DisplayListItem::PushStackingContext { z_index, bounds } => {
            DisplayListItem::PushStackingContext {
                z_index: *z_index,
                bounds: rebase(bounds.0).into(),
            }
        }
        DisplayListItem::PushScrollFrame {
            clip_bounds,
            content_size,
            scroll_id,
        } => DisplayListItem::PushScrollFrame {
            clip_bounds: rebase(clip_bounds.0).into(),
            content_size: *content_size,
            scroll_id: *scroll_id,
        },
        DisplayListItem::PushImageMaskClip {
            bounds,
            mask_image,
            mask_rect,
            geometry,
        } => DisplayListItem::PushImageMaskClip {
            bounds: rebase(bounds.0).into(),
            mask_image: mask_image.clone(),
            mask_rect: rebase(mask_rect.0).into(),
            geometry: geometry.clone(),
        },
        other => other.clone(),
    }
}

/// Puts the text of a page's `TextLayout` item into the form the consumers
/// of a page read: a bare `UnifiedLayout` holding its shaped items.
///
/// The master display list carries each text block's CACHED payload - under
/// the dense text model (the default) a `TextPayload` whose sparse half is
/// the empty sentinel. A page's own slice of the canvas goes through
/// [`clip_text_layout_item`], which expands it; everything else a page is
/// given - a repeated table head, a footnote, a fixed-position box - is
/// copied from the master list as it is, and kept the cached form. A PDF
/// backend draws a page's text from the `UnifiedLayout` its `TextLayout`
/// items hold and skips any other payload, so that text was laid out, had
/// its room on the page, and was in no page of the PDF.
#[cfg(feature = "text_layout")]
fn materialize_text_payload(item: &mut DisplayListItem) {
    let DisplayListItem::TextLayout { layout, .. } = item else {
        return;
    };
    let Some(payload) = layout.downcast_ref::<crate::solver3::layout_tree::TextPayload>() else {
        return;
    };
    let unified: Arc<dyn std::any::Any + Send + Sync> =
        if payload.sparse.items.is_empty() && !payload.dense.clusters.is_empty() {
            Arc::new(UnifiedLayout {
                items: payload.dense.to_unified_items(),
                overflow: payload.sparse.overflow.clone(),
            })
        } else {
            payload.sparse.clone()
        };
    *layout = unified;
}

#[cfg(not(feature = "text_layout"))]
fn materialize_text_payload(_: &mut DisplayListItem) {}

/// Clips a text layout block to page bounds, filtering individual text items.
fn clip_text_layout_item(
    layout: &Arc<dyn std::any::Any + Send + Sync>,
    bounds: LogicalRect,
    font_hash: FontHash,
    font_size_px: f32,
    color: ColorU,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    if !rect_intersects(&bounds, page_top, page_bottom) {
        return None;
    }

    // (d5/d6h) TextPayload carries both forms. Post-retirement the
    // sparse half is the EMPTY sentinel — the clipper materializes the
    // items from the dense arrays on demand (transient, export-time
    // only; exactness pinned by the d6h expansion gate).
    #[cfg(feature = "text_layout")]
    if let Some(p) = layout.downcast_ref::<crate::solver3::layout_tree::TextPayload>() {
        if p.sparse.items.is_empty() && !p.dense.clusters.is_empty() {
            let expanded = UnifiedLayout {
                items: p.dense.to_unified_items(),
                overflow: p.sparse.overflow.clone(),
            };
            return clip_unified_layout(
                &expanded,
                bounds,
                font_hash,
                font_size_px,
                color,
                page_top,
                page_bottom,
            );
        }
        return clip_unified_layout(
            &p.sparse,
            bounds,
            font_hash,
            font_size_px,
            color,
            page_top,
            page_bottom,
        );
    }

    // Try to downcast and filter UnifiedLayout items
    #[cfg(feature = "text_layout")]
    if let Some(unified_layout) = layout.downcast_ref::<UnifiedLayout>() {
        return clip_unified_layout(
            unified_layout,
            bounds,
            font_hash,
            font_size_px,
            color,
            page_top,
            page_bottom,
        );
    }

    // Fallback: simple bounds offset (legacy behavior)
    Some(DisplayListItem::TextLayout {
        layout: layout.clone(),
        bounds: offset_rect_y(bounds, -page_top).into(),
        font_hash,
        font_size_px,
        color,
    })
}

/// Clips a `UnifiedLayout` by filtering items to those on the current page.
#[cfg(feature = "text_layout")]
fn clip_unified_layout(
    unified_layout: &UnifiedLayout,
    bounds: LogicalRect,
    font_hash: FontHash,
    font_size_px: f32,
    color: ColorU,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    let layout_origin_y = bounds.origin.y;
    let layout_origin_x = bounds.origin.x;

    // Filter items whose center falls within this page
    let filtered_items: Vec<_> = unified_layout
        .items
        .iter()
        .filter(|item| item_center_on_page(item, layout_origin_y, page_top, page_bottom))
        .cloned()
        .collect();

    if filtered_items.is_empty() {
        return None;
    }

    // Calculate new origin for page-relative positioning
    let new_origin_y = (layout_origin_y - page_top).max(0.0);

    // Transform items to page-relative coordinates and calculate bounds
    let (offset_items, min_y, max_y, max_width) =
        transform_items_to_page_coords(filtered_items, layout_origin_y, page_top, new_origin_y);

    let new_layout = UnifiedLayout {
        items: offset_items,
        overflow: unified_layout.overflow.clone(),
    };

    let new_bounds = LogicalRect {
        origin: LogicalPosition {
            x: layout_origin_x,
            y: new_origin_y,
        },
        size: LogicalSize {
            width: max_width.max(bounds.size.width),
            height: (max_y - min_y.min(0.0)).max(0.0),
        },
    };

    Some(DisplayListItem::TextLayout {
        layout: Arc::new(new_layout),
        bounds: new_bounds.into(),
        font_hash,
        font_size_px,
        color,
    })
}

/// Checks if an item's center point falls within the page bounds.
#[cfg(feature = "text_layout")]
fn item_center_on_page(
    item: &PositionedItem,
    layout_origin_y: f32,
    page_top: f32,
    page_bottom: f32,
) -> bool {
    let item_y_absolute = layout_origin_y + item.position.y;
    let item_height = item.item.bounds().height;
    let item_center_y = item_y_absolute + (item_height / 2.0);
    item_center_y >= page_top && item_center_y < page_bottom
}

/// Transforms filtered items to page-relative coordinates.
/// Returns (items, `min_y`, `max_y`, `max_width`).
#[cfg(feature = "text_layout")]
fn transform_items_to_page_coords(
    items: Vec<PositionedItem>,
    layout_origin_y: f32,
    page_top: f32,
    new_origin_y: f32,
) -> (Vec<PositionedItem>, f32, f32, f32) {
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    let mut max_width = 0.0f32;

    let offset_items: Vec<_> = items
        .into_iter()
        .map(|mut item| {
            let abs_y = layout_origin_y + item.position.y;
            let page_y = abs_y - page_top;
            let new_item_y = page_y - new_origin_y;

            let item_bounds = item.item.bounds();
            min_y = min_y.min(new_item_y);
            max_y = max_y.max(new_item_y + item_bounds.height);
            max_width = max_width.max(item.position.x + item_bounds.width);

            item.position.y = new_item_y;
            item
        })
        .collect();

    (offset_items, min_y, max_y, max_width)
}

/// Clips a text glyph run to page bounds, filtering individual glyphs.
fn clip_text_item(
    glyphs: &[GlyphInstance],
    font_hash: FontHash,
    font_size_px: f32,
    color: ColorU,
    clip_rect: LogicalRect,
    line_box: LogicalRect,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    // By its lines, as before the paint clip was widened for ink: a run is on
    // the pages its lines are on.
    if !rect_intersects(&line_box, page_top, page_bottom) {
        return None;
    }

    // Filter glyphs using center-point decision (baseline position)
    let page_glyphs: Vec<_> = glyphs
        .iter()
        .filter(|g| g.point.y >= page_top && g.point.y < page_bottom)
        .map(|g| GlyphInstance {
            index: g.index,
            point: LogicalPosition {
                x: g.point.x,
                y: g.point.y - page_top,
            },
            size: g.size,
        })
        .collect();

    if page_glyphs.is_empty() {
        return None;
    }

    Some(DisplayListItem::Text {
        glyphs: page_glyphs,
        font_hash,
        font_size_px,
        color,
        clip_rect: offset_rect_y(clip_rect, -page_top).into(),
        line_box: offset_rect_y(line_box, -page_top).into(),
        source_node_index: None,
    })
}

/// Clips a text decoration (underline, strikethrough, or overline) to page bounds.
fn clip_text_decoration_item(
    bounds: LogicalRect,
    color: ColorU,
    thickness: f32,
    decoration_type: TextDecorationType,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| match decoration_type {
        TextDecorationType::Underline => DisplayListItem::Underline {
            bounds: clipped.into(),
            color,
            thickness,
        },
        TextDecorationType::Strikethrough => DisplayListItem::Strikethrough {
            bounds: clipped.into(),
            color,
            thickness,
        },
        TextDecorationType::Overline => DisplayListItem::Overline {
            bounds: clipped.into(),
            color,
            thickness,
        },
    })
}

/// Clips a scrollbar to page bounds.
fn clip_scrollbar_item(
    bounds: LogicalRect,
    color: ColorU,
    orientation: ScrollbarOrientation,
    opacity_key: Option<OpacityKey>,
    hit_id: Option<azul_core::hit_test::ScrollbarHitId>,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| DisplayListItem::ScrollBar {
        bounds: clipped.into(),
        color,
        orientation,
        opacity_key,
        hit_id,
    })
}

/// Clips a hit test area to page bounds.
fn clip_hit_test_area_item(
    bounds: LogicalRect,
    tag: DisplayListTagId,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| DisplayListItem::HitTestArea {
        bounds: clipped.into(),
        tag,
    })
}

/// Clips a virtualized view to page bounds.
fn clip_virtual_view_item(
    child_dom_id: DomId,
    bounds: LogicalRect,
    clip_rect: LogicalRect,
    content_offset: LogicalPosition,
    page_top: f32,
    page_bottom: f32,
) -> Option<DisplayListItem> {
    clip_rect_bounds(bounds, page_top, page_bottom).map(|clipped| DisplayListItem::VirtualView {
        child_dom_id,
        bounds: clipped.into(),
        clip_rect: offset_rect_y(clip_rect, -page_top).into(),
        // A page break moves the BOX, not the window the content sits in.
        content_offset,
    })
}

/// Clip a rectangle to page bounds and offset to page-relative coordinates.
/// Returns None if the rectangle is completely outside the page.
fn clip_rect_bounds(bounds: LogicalRect, page_top: f32, page_bottom: f32) -> Option<LogicalRect> {
    let item_top = bounds.origin.y;
    let item_bottom = bounds.origin.y + bounds.size.height;

    // Check if completely outside page
    if item_bottom <= page_top || item_top >= page_bottom {
        return None;
    }

    // Calculate clipped bounds
    let clipped_top = item_top.max(page_top);
    let clipped_bottom = item_bottom.min(page_bottom);
    let clipped_height = clipped_bottom - clipped_top;

    // Offset to page-relative coordinates
    let page_relative_y = clipped_top - page_top;

    Some(LogicalRect {
        origin: LogicalPosition {
            x: bounds.origin.x,
            y: page_relative_y,
        },
        size: LogicalSize {
            width: bounds.size.width,
            height: clipped_height,
        },
    })
}

/// Check if a rectangle intersects the page bounds.
fn rect_intersects(bounds: &LogicalRect, page_top: f32, page_bottom: f32) -> bool {
    let item_top = bounds.origin.y;
    let item_bottom = bounds.origin.y + bounds.size.height;
    item_bottom > page_top && item_top < page_bottom
}

/// Paint the two draggable selection handles of the primary range (U2-a).
///
/// The geometry is the same rule `LayoutWindow::selection_handle_geometry`
/// hit-tests against - a circle of `SELECTION_HANDLE_RADIUS` hanging under
/// the bottom corner of the caret rect at each end - so the thing the user
/// sees is the thing the press finds. The rects come from
/// `get_selection_rects`, whose first rect starts at the range's first
/// character and whose last rect ends at its last, in document order
/// whichever way the range was dragged.
///
/// The colour is the `::selection` background at full alpha: the handle is
/// a solid object the finger targets, and a translucent one over text reads
/// as more highlight.
fn paint_selection_handles(
    builder: &mut DisplayListBuilder,
    layout: &UnifiedLayout,
    text_selection: &azul_core::selection::TextSelection,
    content_box_offset_x: f32,
    content_box_offset_y: f32,
    selection_color: ColorU,
) {
    use azul_core::selection::SelectionRange;

    use crate::managers::text_edit::{SelectionHandleEnd, SelectionHandleGeometry};

    let primary = SelectionRange {
        start: text_selection.anchor.cursor,
        end: text_selection.focus.cursor,
    };
    let rects = layout.get_selection_rects(&primary);
    let (Some(first), Some(last)) = (rects.first(), rects.last()) else {
        return;
    };
    let color = ColorU {
        a: 255,
        ..selection_color
    };
    let radius = crate::managers::text_edit::SELECTION_HANDLE_RADIUS;
    let border_radius = BorderRadius {
        top_left: radius,
        top_right: radius,
        bottom_left: radius,
        bottom_right: radius,
    };
    for handle in [
        SelectionHandleGeometry::under(
            SelectionHandleEnd::Start,
            first.origin.x + content_box_offset_x,
            first.origin.y + first.size.height + content_box_offset_y,
        ),
        SelectionHandleGeometry::under(
            SelectionHandleEnd::End,
            last.origin.x + last.size.width + content_box_offset_x,
            last.origin.y + last.size.height + content_box_offset_y,
        ),
    ] {
        builder.push_selection_rect(handle.circle(), color, border_radius);
    }
}

/// The alpha a remote participant's selection fill is drawn at.
///
/// An owner colour is picked to be legible as a CARET - a 1px opaque bar - so
/// it is saturated and fully opaque. Filling a text run with that same colour
/// would hide the text behind it, which defeats the point of showing where
/// somebody else is working. 40% is the range every desktop editor's
/// collaborator highlight lands in, and leaves dark text readable through it.
pub const REMOTE_SELECTION_ALPHA: u8 = 0x66;

/// A remote participant's owner colour, turned into a fill that text stays
/// readable through.
///
/// Takes the MINIMUM of the two alphas rather than assigning
/// `REMOTE_SELECTION_ALPHA` outright: an app that deliberately picked a faint
/// colour for a participant asked for it to be faint, and this must not make
/// it louder.
#[must_use]
pub fn remote_selection_tint(owner_color: ColorU) -> ColorU {
    ColorU {
        a: owner_color.a.min(REMOTE_SELECTION_ALPHA),
        ..owner_color
    }
}

/// Offset a rectangle's Y coordinate.
fn offset_rect_y(bounds: LogicalRect, offset_y: f32) -> LogicalRect {
    LogicalRect {
        origin: LogicalPosition {
            x: bounds.origin.x,
            y: bounds.origin.y + offset_y,
        },
        size: bounds.size,
    }
}

// Slicer based pagination: "Infinite Canvas with Clipping"
//
// This approach treats pages as "viewports" into a single infinite canvas:
//
// 1. Layout generates ONE display list on an infinite vertical strip
// 2. Each page is a clip rectangle that "views" a portion of that strip
// 3. Items that span page boundaries are clipped and appear on BOTH pages

use azul_css::props::layout::fragmentation::{BreakInside, PageBreak};

use crate::solver3::{
    page_breaks::{self, BreakPolicy},
    pagination::{
        HeaderFooterConfig, MarginBoxContent, PageInfo, TableHeaderInfo, TableHeaderTracker,
    },
};

/// Configuration for the slicer-based pagination.
#[derive(Debug, Clone, Default)]
pub struct SlicerConfig {
    /// Height of each page's content area (excludes margins, headers, footers)
    pub page_content_height: f32,
    /// Height of "dead zone" between pages (for margins, headers, footers)
    /// This represents space that content should NOT overlap with
    pub page_gap: f32,
    /// Whether to clip items that span page boundaries (true) or push them to next page (false)
    pub allow_clipping: bool,
    /// Header and footer configuration
    pub header_footer: HeaderFooterConfig,
    /// Width of the page content area (for centering headers/footers)
    pub page_width: f32,
    /// Table headers that need repetition across pages
    pub table_headers: TableHeaderTracker,
    /// Break-awareness policy (all-off default = plain interval slicing).
    pub break_policy: BreakPolicy,
    /// office-suite-style per-page setup (default + overrides + parity). `None`
    /// = every page uses `header_footer` / `page_content_height` uniformly.
    pub page_sequence: Option<crate::solver3::pagination::PageSequence>,
    /// The footnotes of the canvas (`float: footnote`), from the SAME
    /// display list the pages are sliced from
    /// (`footnotes::collect_footnotes`): each is drawn at the bottom of the
    /// page its anchor lands on. Empty = no footnotes.
    pub footnotes: crate::solver3::footnotes::Footnotes,
    /// The most pages the slicing produces (`0` = no limit; `simple` and
    /// `with_gap` set [`crate::solver3::pagination::DEFAULT_MAX_PAGES`]): the
    /// break analysis stops looking for breaks after that many pages
    /// (`page_breaks::needs_more_pages`), and the slicer drops the pages after
    /// them.
    pub max_pages: usize,
}

impl SlicerConfig {
    /// How many breaks the analysis looks for under [`Self::max_pages`].
    pub(crate) const fn max_breaks(&self) -> usize {
        page_breaks::max_breaks_for(self.max_pages)
    }

    /// Set the most pages the slicing produces (`0` = no limit).
    #[must_use]
    pub const fn with_max_pages(mut self, max_pages: usize) -> Self {
        self.max_pages = max_pages;
        self
    }

    /// Create a simple slicer config with no gaps between pages.
    #[must_use]
    pub fn simple(page_height: f32) -> Self {
        Self {
            page_content_height: page_height,
            page_gap: 0.0,
            allow_clipping: true,
            header_footer: HeaderFooterConfig::default(),
            page_width: DEFAULT_A4_WIDTH_PT, // Default A4 width in points
            table_headers: TableHeaderTracker::default(),
            break_policy: BreakPolicy::default(),
            page_sequence: None,
            footnotes: crate::solver3::footnotes::Footnotes::default(),
            max_pages: crate::solver3::pagination::DEFAULT_MAX_PAGES as usize,
        }
    }

    /// Create a slicer config with margins/gaps between pages.
    #[must_use]
    pub fn with_gap(page_height: f32, gap: f32) -> Self {
        Self {
            page_content_height: page_height,
            page_gap: gap,
            allow_clipping: true,
            header_footer: HeaderFooterConfig::default(),
            page_width: DEFAULT_A4_WIDTH_PT,
            table_headers: TableHeaderTracker::default(),
            break_policy: BreakPolicy::default(),
            page_sequence: None,
            footnotes: crate::solver3::footnotes::Footnotes::default(),
            max_pages: crate::solver3::pagination::DEFAULT_MAX_PAGES as usize,
        }
    }

    /// Set the break-awareness policy.
    #[must_use]
    pub const fn with_break_policy(mut self, policy: BreakPolicy) -> Self {
        self.break_policy = policy;
        self
    }

    /// Add header/footer configuration.
    #[must_use]
    pub fn with_header_footer(mut self, config: HeaderFooterConfig) -> Self {
        self.header_footer = config;
        self
    }

    /// Set the page width (for header/footer positioning).
    #[must_use]
    pub const fn with_page_width(mut self, width: f32) -> Self {
        self.page_width = width;
        self
    }

    /// Add table headers for repetition.
    #[must_use]
    pub fn with_table_headers(mut self, tracker: TableHeaderTracker) -> Self {
        self.table_headers = tracker;
        self
    }

    /// Register a single table header.
    pub fn register_table_header(&mut self, info: TableHeaderInfo) {
        self.table_headers.register_table_header(info);
    }

    /// The total height of a page "slot" including the gap.
    #[must_use]
    pub fn page_slot_height(&self) -> f32 {
        self.page_content_height + self.page_gap
    }

    /// Calculate which page a Y coordinate falls on.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded graphics/coord/font/fixed-point/debug-marker cast
    #[must_use]
    pub fn page_for_y(&self, y: f32) -> usize {
        if self.page_slot_height() <= 0.0 {
            return 0;
        }
        (y / self.page_slot_height()).floor() as usize
    }

    /// Get the Y range for a specific page (in infinite canvas coordinates).
    #[allow(clippy::cast_precision_loss)] // bounded graphics/coord/font/fixed-point/debug-marker cast
    #[must_use]
    pub fn page_bounds(&self, page_index: usize) -> (f32, f32) {
        let start = page_index as f32 * self.page_slot_height();
        let end = start + self.page_content_height;
        (start, end)
    }
}

/// Paginate with CSS break property support.
///
/// This function calculates page boundaries based on CSS break-before, break-after,
/// and break-inside properties, then clips content to those boundaries.
///
/// **Key insight**: Items are NEVER shifted. Instead, page boundaries are adjusted
/// to honor break properties.
///
/// The text of the pages' headers and footers (`config.header_footer`) is
/// drawn with a font registered in `renderer_resources`; a paged layout
/// (`layout_document_paged_v2`) draws it with the document's font manager.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Errors
///
/// Returns a `LayoutError` if paginating the display list fails.
pub fn paginate_display_list_with_slicer_and_breaks(
    full_display_list: DisplayList,
    config: &SlicerConfig,
    renderer_resources: &RendererResources,
) -> Result<Vec<DisplayList>> {
    if config.page_content_height <= 0.0 || config.page_content_height >= f32::MAX {
        return Ok(vec![full_display_list]);
    }

    // Step 1: Calculate page break positions based on CSS properties
    // (forced break-before/after positions + regular interval breaks).
    let constraints = page_breaks::PageConstraints::from_slicer_config(config);
    let breaks = page_breaks::compute_page_breaks_from_display_list_capped(
        &full_display_list,
        &constraints,
        config.max_breaks(),
    );
    if page_breaks::needs_more_pages(&breaks, config.max_pages) {
        report_once("page-cap-slicer", || {
            format!(
                "[azul][pagination] the document needs more than the {} pages a paged layout \
                 may produce: the pages end there (SlicerConfig::max_pages)",
                config.max_pages
            )
        });
    }

    paginate_display_list_with_breaks(full_display_list, config, &breaks, renderer_resources)
}

/// Paginate against a PRE-COMPUTED break analysis (see
/// [`page_breaks::compute_page_breaks_from_display_list`]).
///
/// The sibling of [`paginate_display_list_with_slicer_and_breaks`], which
/// computes the breaks itself and delegates here. Lets embedders analyze
/// pagination once and materialize pages separately. The text of headers and
/// footers is drawn as there: with a font registered in `renderer_resources`.
/// # Errors
///
/// Returns a `LayoutError` if paginating the display list fails.
pub fn paginate_display_list_with_breaks(
    full_display_list: DisplayList,
    config: &SlicerConfig,
    breaks: &[page_breaks::PageBreakPosition],
    renderer_resources: &RendererResources,
) -> Result<Vec<DisplayList>> {
    let mut pages = Vec::new();
    paginate_pages_impl(
        full_display_list,
        config,
        breaks,
        &mut RegisteredFontText(renderer_resources),
        None,
        |page| {
            pages.push(page);
            Ok(())
        },
    )?;
    Ok(pages)
}

/// [`paginate_display_list_with_breaks`], handing each page to `on_page` as
/// soon as it is materialized instead of collecting them.
///
/// The streaming sibling: peak memory is the master display list plus ONE
/// page, not one page per page. `on_page` is called in page order; returning
/// `Err` stops pagination and propagates the error.
/// # Errors
///
/// Returns a `LayoutError` if paginating the display list fails, or whatever
/// `on_page` returns.
pub fn paginate_display_list_with_breaks_streaming(
    full_display_list: DisplayList,
    config: &SlicerConfig,
    breaks: &[page_breaks::PageBreakPosition],
    renderer_resources: &RendererResources,
    on_page: impl FnMut(DisplayList) -> Result<()>,
) -> Result<()> {
    paginate_pages_impl(
        full_display_list,
        config,
        breaks,
        &mut RegisteredFontText(renderer_resources),
        None,
        on_page,
    )
    .map(|_| ())
}

/// [`paginate_display_list_with_breaks_streaming`] with the text of the pages'
/// headers and footers set by `running_text` instead of drawn from the fonts
/// registered in `RendererResources`: what a paged layout calls, with the
/// font manager the document's own text was shaped with.
pub(crate) fn paginate_streaming_with_running_text(
    full_display_list: DisplayList,
    config: &SlicerConfig,
    breaks: &[page_breaks::PageBreakPosition],
    running_text: &mut dyn RunningTextSetter,
    on_page: impl FnMut(DisplayList) -> Result<()>,
) -> Result<PageSlicingReport> {
    paginate_pages_impl(
        full_display_list,
        config,
        breaks,
        running_text,
        None,
        on_page,
    )
}

/// Materialize ONE page of a paginated document — the lazy-viewer entry.
///
/// A document editor computes breaks once (`compute_page_breaks*`), then
/// materializes only the visible pages. Headers/footers still show the
/// correct "page N of TOTAL" because the total comes from `breaks`, not from
/// how many pages were materialized. The text of headers and footers is drawn
/// with a font registered in `renderer_resources`.
///
/// Returns an empty display list when `page_index` is out of range.
/// # Errors
///
/// Returns a `LayoutError` if paginating the display list fails.
pub fn paginate_single_page(
    full_display_list: DisplayList,
    config: &SlicerConfig,
    breaks: &[page_breaks::PageBreakPosition],
    renderer_resources: &RendererResources,
    page_index: usize,
) -> Result<DisplayList> {
    let mut page = DisplayList::default();
    paginate_pages_impl(
        full_display_list,
        config,
        breaks,
        &mut RegisteredFontText(renderer_resources),
        Some(page_index),
        |p| {
            page = p;
            Ok(())
        },
    )?;
    Ok(page)
}

#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn paginate_pages_impl(
    full_display_list: DisplayList,
    config: &SlicerConfig,
    breaks: &[page_breaks::PageBreakPosition],
    running_text: &mut dyn RunningTextSetter,
    only_page: Option<usize>,
    mut on_page: impl FnMut(DisplayList) -> Result<()>,
) -> Result<PageSlicingReport> {
    let mut report = PageSlicingReport::default();
    if config.page_content_height <= 0.0 || config.page_content_height >= f32::MAX {
        on_page(full_display_list)?;
        return Ok(report);
    }

    // The pages are cut from the flow; the footnotes are drawn onto them.
    let total_height = paged_flow_height(&full_display_list, &config.footnotes);
    let mut page_spans = page_breaks::page_spans(breaks, total_height);
    if page_spans.is_empty() {
        // An empty/zero-height document still produces one page tall enough
        // for the first page, so headers/footers render on it.
        let constraints = page_breaks::PageConstraints::from_slicer_config(config);
        page_spans.push((0.0, total_height.max(constraints.first_page_content_height)));
    }

    // How tall the content area of page `page_idx` is: what the break
    // analysis cut it for.
    let area_height_of = |page_idx: usize| -> f32 {
        config.page_sequence.as_ref().map_or_else(
            || {
                let constraints = page_breaks::PageConstraints::from_slicer_config(config);
                if page_idx == 0 {
                    constraints.first_page_content_height
                } else {
                    constraints.normal_page_content_height
                }
            },
            |s| s.setup_for_page(page_idx).content_height(),
        )
    };

    // The page cap (`SlicerConfig::max_pages`): the analysis stops looking for
    // breaks after that many pages, with the break that ends the last of them;
    // what follows it is the span of a page that is not made.
    let cap = config.max_pages;
    if cap > 0 && page_spans.len() > cap {
        page_spans.truncate(cap);
        report.truncated = true;
    }

    // The parts of footnotes every page draws (`Footnotes::fragments_for_page`):
    // a note that does not fit goes on on the next page, so the pages are
    // planned in order, whichever of them is asked for. What is left over
    // after the last page of the flow gets pages of its own - pages of
    // footnotes only (CSS Generated Content for Paged Media, "Size of the
    // footnote area": "as may happen on the last page of a document"),
    // spans of no height at the end of the canvas.
    let mut note_plan: Vec<Vec<crate::solver3::footnotes::NoteFragment>> = Vec::new();
    if !config.footnotes.is_empty() {
        let mut rest = Vec::new();
        let flow_pages = page_spans.len();
        for (page_idx, &(start, end)) in page_spans.iter().enumerate() {
            let heads: f32 = config
                .table_headers
                .straddling_tables_for_page(page_idx, start, end)
                .iter()
                .map(|t| t.thead_height)
                .sum();
            // The last page of the flow takes every note that is left; the last
            // page of a document cut at the cap is not that.
            let notes_end = if page_idx + 1 == flow_pages && !report.truncated {
                f32::INFINITY
            } else {
                end
            };
            note_plan.push(config.footnotes.fragments_for_page(
                start,
                notes_end,
                (end - start + heads).max(0.1),
                area_height_of(page_idx),
                &mut rest,
            ));
        }
        // Bounded: a page of footnotes only always takes a piece, and the pages
        // of the cap are the last pages there are.
        while !rest.is_empty()
            && note_plan.len() < flow_pages + 10_000
            && (cap == 0 || page_spans.len() < cap)
        {
            let page_idx = note_plan.len();
            let before = rest.clone();
            let fragments = config.footnotes.fragments_for_page(
                total_height,
                total_height,
                0.0,
                area_height_of(page_idx),
                &mut rest,
            );
            if fragments.is_empty() || rest == before {
                break;
            }
            note_plan.push(fragments);
            page_spans.push((total_height, total_height));
        }
    }

    let num_pages = page_spans.len();

    // Where the canvas has anything to draw: a page of the canvas where it has
    // not, and which has no header, footer, repeated table head, footnote or
    // fixed-position box either, is an empty page, and is handed on as one
    // (a page like any other: the page count is the same) without the slicing
    // pass over every item of the canvas.
    //
    // The hit-test areas of the canvas do not count as something to draw: they
    // paint nothing, and the one of `<body>` spans every page of the document.
    // So a page that only hit-test areas reach is an empty page too, and the
    // hit-test areas it would have had are not drawn onto it. Nothing reads them
    // from a paged layout (a PDF has no hit testing, and a raster of the page
    // paints nothing for them); `paginate_single_page` - what a document editor
    // asks for - slices the page whatever it holds.
    let content_index = (num_pages > 1
        && only_page.is_none()
        && full_display_list.fixed_position_item_ranges.is_empty())
    .then(|| ContentRows::of(&full_display_list));
    let empty_page = || DisplayList {
        items: Vec::new(),
        node_mapping: Vec::new(),
        forced_page_breaks: Vec::new(),
        fixed_position_item_ranges: Vec::new(),
        layout_node_mapping: Vec::new(),
        uniform_text_bgs: Vec::new(),
        text_ink: Vec::new(),
        text_selection_colors: Vec::new(),
        color_bindings: Vec::new(),
        carets: Vec::new(),
        frame_index: FrameIndexCell::default(),
        translated_since_painted: std::collections::BTreeSet::new(),
    };

    // Pages are handed to `on_page` as they are built, so nothing accumulates
    // here. `emitted` only drives the "always at least one page" fallback.
    let mut emitted = 0usize;

    for (page_idx, &(content_start_y, content_end_y)) in page_spans.iter().enumerate() {
        // Lazy single-page materialization: skip every other span. PageInfo
        // below still receives the TRUE total (num_pages).
        if only_page.is_some_and(|p| p != page_idx) {
            continue;
        }
        // Generate page info for header/footer content
        let page_info = PageInfo::new(page_idx + 1, num_pages);

        // Calculate per-page header/footer space. With a page SEQUENCE the
        // decoration comes from THIS page's setup (override/first/parity/
        // default) — the classic office suites model.
        let hf = config
            .page_sequence
            .as_ref()
            .map_or(&config.header_footer, |s| {
                &s.setup_for_page(page_idx).header_footer
            });
        let skip_this_page = hf.skip_first_page && page_info.is_first;
        let header_space = if hf.show_header && !skip_this_page {
            hf.header_height
        } else {
            0.0
        };
        let footer_space = if hf.show_footer && !skip_this_page {
            hf.footer_height
        } else {
            0.0
        };

        let _ = footer_space; // Currently unused but reserved for future

        if let Some(rows) = &content_index {
            let says_something = (hf.show_header
                && !skip_this_page
                && !hf.header_text(page_info).is_empty())
                || (hf.show_footer && !skip_this_page && !hf.footer_text(page_info).is_empty());
            if !says_something
                && note_plan.get(page_idx).is_none_or(Vec::is_empty)
                && config
                    .table_headers
                    .straddling_tables_for_page(page_idx, content_start_y, content_end_y)
                    .is_empty()
                && !rows.reach(content_start_y, content_end_y)
            {
                report.skipped += 1;
                on_page(empty_page())?;
                emitted += 1;
                continue;
            }
        }
        report.sliced += 1;

        let mut page_items = Vec::new();
        let mut page_node_mapping = Vec::new();

        // 1. Add header if enabled
        if hf.show_header && !skip_this_page {
            let header_text = hf.header_text(page_info);
            if !header_text.is_empty() {
                let header_items = running_text.set_text(
                    &header_text,
                    LogicalRect {
                        origin: LogicalPosition { x: 0.0, y: 0.0 },
                        size: LogicalSize {
                            width: config.page_width,
                            height: hf.header_height,
                        },
                    },
                    hf,
                    TextAlignment::Center,
                );
                for item in header_items {
                    page_items.push(item);
                    page_node_mapping.push(None);
                }
            }
        }

        // 2. Inject repeated table headers (if any). Placement is X-AWARE:
        // two sibling tables can only both straddle a page top when they sit
        // SIDE BY SIDE (columns) — each repeated thead then stays in its own
        // x-band at the page top, and each table's continued rows shift down
        // by the summed heights of the theads whose x-band OVERLAPS theirs
        // (side-by-side: their own thead only; nested tables: outer + inner
        // stack). The old code stacked every thead vertically AND shifted
        // ALL content by max(height) — two straddling tables overlapped.
        struct TheadBand {
            x_start: f32,
            x_end: f32,
            /// Cumulative shift for content whose x overlaps this band
            /// (this table's thead + every x-overlapping one injected
            /// above it).
            shift: f32,
            /// Rebased end of the table's content on this page (below it
            /// the SUM of all thead heights applies — matching the break
            /// pass's per-page reservation).
            table_end_page_local: f32,
        }
        let straddlers = config.table_headers.straddling_tables_for_page(
            page_idx,
            content_start_y,
            content_end_y,
        );
        let mut bands: Vec<TheadBand> = Vec::new();
        let mut sum_all_theads = 0.0f32;
        for table in &straddlers {
            // The table's x-extent, from its thead's own geometry.
            let (mut x_start, mut x_end) = (f32::MAX, f32::MIN);
            for item in &table.thead_items {
                if let Some(b) = item.visual_bounds() {
                    x_start = x_start.min(b.origin.x);
                    x_end = x_end.max(b.origin.x + b.size.width);
                }
            }
            if x_start > x_end {
                (x_start, x_end) = (f32::MIN, f32::MAX); // no geometry: full width
            }
            // Stack below previously injected theads whose x-band overlaps
            // (nested tables); disjoint (side-by-side) theads sit at the top.
            let stacked_above: f32 = bands
                .iter()
                .filter(|b| b.x_start < x_end && x_start < b.x_end)
                .map(|b| b.shift)
                .fold(0.0, f32::max);
            let thead_y = header_space + stacked_above;
            for item in &table.thead_items {
                page_items.push(offset_display_item_y(item, thead_y));
                page_node_mapping.push(None);
            }
            bands.push(TheadBand {
                x_start,
                x_end,
                shift: stacked_above + table.thead_height,
                table_end_page_local: table.table_end_y - content_start_y,
            });
            sum_all_theads += table.thead_height;
        }

        // 3. Band-dependent shift for content items: inside a straddling
        // table's x-band and y-range → that band's shift; below EVERY
        // straddling table → the full sum (the break pass reserved it).
        let below_all_y = bands
            .iter()
            .map(|b| b.table_end_page_local)
            .fold(0.0f32, f32::max);
        let thead_shift_for = |b: LogicalRect| -> f32 {
            if bands.is_empty() {
                return 0.0;
            }
            if b.origin.y >= below_all_y {
                return sum_all_theads;
            }
            let x_center = b.size.width.mul_add(0.5, b.origin.x);
            bands
                .iter()
                .filter(|band| x_center >= band.x_start && x_center < band.x_end)
                .map(|band| band.shift)
                .fold(0.0, f32::max)
        };

        // 4. Slice and offset content items (skip fixed-position items, they are added in step 4b)
        //
        // E17: the clip / stacking / scroll-frame / text-shadow / image-mask
        // STRUCTURE is re-derived per page. Push/Pop markers are tracked in
        // a live stack and emitted LAZILY: a marker chain materializes only
        // when the first content item UNDER it survives this page's Y-band
        // (so pages without a subtree's content carry none of its markers,
        // and marker-free lists produce byte-identical output to before).
        // Balancing Pops are appended at the page end. Marker bounds get the
        // same rebase as the content they wrap (clip rects intersected with
        // the page band, so a partially-on-page clip keeps clipping).
        //
        // Previously EVERY marker was dropped at the page boundary: exports
        // showed unclipped overflow bleed and flattened z-order / opacity on
        // pages after the first affected one.
        struct OpenMarker {
            item_idx: usize,
            /// Already emitted into `page_items`?
            emitted: bool,
        }
        let mut marker_stack: Vec<OpenMarker> = Vec::new();

        // Rebase a MARKER item into page-local space: intersect its rect
        // with the page band (a clip partially on this page keeps clipping;
        // an off-page clip collapses to an empty rect — its content is
        // off-page anyway), rebase to page-local Y, apply the header offset.
        let rebase_band = |r: LogicalRect| -> LogicalRect {
            let top = r.origin.y.max(content_start_y);
            let bottom = (r.origin.y + r.size.height).min(content_end_y);
            LogicalRect {
                origin: LogicalPosition {
                    x: r.origin.x,
                    y: (top - content_start_y) + header_space,
                },
                size: LogicalSize {
                    width: r.size.width,
                    height: (bottom - top).max(0.0),
                },
            }
        };
        let rebase_marker = |item: &DisplayListItem| -> DisplayListItem {
            match item {
                DisplayListItem::PushClip {
                    bounds,
                    border_radius,
                } => DisplayListItem::PushClip {
                    bounds: rebase_band(bounds.0).into(),
                    border_radius: *border_radius,
                },
                DisplayListItem::PushStackingContext { z_index, bounds } => {
                    DisplayListItem::PushStackingContext {
                        z_index: *z_index,
                        bounds: rebase_band(bounds.0).into(),
                    }
                }
                DisplayListItem::PushScrollFrame {
                    clip_bounds,
                    content_size,
                    scroll_id,
                } => DisplayListItem::PushScrollFrame {
                    clip_bounds: rebase_band(clip_bounds.0).into(),
                    content_size: *content_size,
                    scroll_id: *scroll_id,
                },
                DisplayListItem::PushImageMaskClip {
                    bounds,
                    mask_image,
                    mask_rect,
                    geometry,
                } => DisplayListItem::PushImageMaskClip {
                    bounds: rebase_band(bounds.0).into(),
                    mask_image: mask_image.clone(),
                    mask_rect: rebase_band(mask_rect.0).into(),
                    // In the user space of its `<svg>`: moves with `bounds`.
                    geometry: geometry.clone(),
                },
                // PushTextShadow carries only the shadow definition.
                other => other.clone(),
            }
        };

        // A page of footnotes only (a span of no height after the end of
        // the flow) has no slice of the canvas.
        let content_items: &[DisplayListItem] = if content_end_y > content_start_y {
            &full_display_list.items
        } else {
            &[]
        };
        for (item_idx, item) in content_items.iter().enumerate() {
            // Maintain the live marker stack for EVERY item, retained or not.
            if item.is_push_marker() {
                marker_stack.push(OpenMarker {
                    item_idx,
                    emitted: false,
                });
                continue;
            }
            if item.is_pop_marker() {
                if let Some(open) = marker_stack.pop() {
                    if open.emitted {
                        page_items.push(item.clone());
                        page_node_mapping.push(None);
                    }
                }
                continue;
            }

            // Skip items that belong to fixed-position elements (they are replicated separately)
            let is_fixed = full_display_list
                .fixed_position_item_ranges
                .iter()
                .any(|&(start, end)| item_idx >= start && item_idx < end);
            if is_fixed {
                continue;
            }
            // A footnote's items are not drawn where the note is parked on
            // the canvas: step 4a draws them at the bottom of its page.
            if config.footnotes.owner(item_idx).is_some() {
                continue;
            }
            if let Some(clipped_item) =
                clip_and_offset_display_item(item, content_start_y, content_end_y)
            {
                // The item survives this page: materialize its (not yet
                // emitted) enclosing marker chain, outermost first.
                for open in &mut marker_stack {
                    if !open.emitted {
                        page_items.push(rebase_marker(&full_display_list.items[open.item_idx]));
                        page_node_mapping.push(None);
                        open.emitted = true;
                    }
                }
                // Page-local y of the clipped item decides which thead band
                // shifts it (items without geometry keep the base offset).
                let item_shift = clipped_item.visual_bounds().map_or(0.0, thead_shift_for);
                let content_y_offset = header_space + item_shift;
                let final_item = if content_y_offset > 0.0 {
                    offset_display_item_y(&clipped_item, content_y_offset)
                } else {
                    clipped_item
                };
                page_items.push(final_item);
                let node_mapping = full_display_list
                    .node_mapping
                    .get(item_idx)
                    .copied()
                    .flatten();
                page_node_mapping.push(node_mapping);
            }
        }

        // Balance: close every marker still open AND emitted at the page end
        // (innermost first).
        for open in marker_stack.iter().rev() {
            if open.emitted {
                if let Some(pop) = full_display_list.items[open.item_idx].matching_pop() {
                    page_items.push(pop);
                    page_node_mapping.push(None);
                }
            }
        }

        // 4a. The page's footnotes (CSS Generated Content for Paged Media,
        // "Footnotes": the footnote area is at the bottom of the page; "The
        // bottom margin edge of the footnote area is positioned so that it
        // touches the bottom of the page area"): what goes on from the page
        // before, then the notes whose anchor is on this page, in document
        // order, the last one ending at the bottom edge of the page's
        // content area. The break analysis took their heights from the
        // page's flow (`Footnotes::room_for_page`), so they start where it
        // ends at the earliest.
        if let Some(fragments) = note_plan.get(page_idx).filter(|f| !f.is_empty()) {
            let notes_height: f32 = fragments.iter().map(super::footnotes::NoteFragment::height).sum();
            let flow_bottom = header_space + sum_all_theads + (content_end_y - content_start_y);
            // The footnote area's box (`@page { @footnote }`): its bottom
            // margin edge at the bottom of the page area, its margin, rule
            // and padding above the first note - on this page, which has
            // notes ("The separator (and the entire footnote area) cannot
            // be rendered on a page with no footnotes").
            let area = config.footnotes.area;
            let mut note_top = (header_space + area_height_of(page_idx)
                - area.padding_bottom
                - notes_height)
                .max(flow_bottom + area.above());
            if area.border_top > 0.0 {
                let rule = config.footnotes.rule;
                let rule_top = note_top - area.padding_top - area.border_top;
                page_items.push(DisplayListItem::Border {
                    bounds: LogicalRect::new(
                        LogicalPosition::new(0.0, rule_top),
                        LogicalSize::new(
                            config.page_width,
                            area.border_top + area.padding_top + notes_height + area.padding_bottom,
                        ),
                    )
                    .into(),
                    widths: StyleBorderWidths {
                        top: rule.width.or_else(|| {
                            Some(CssPropertyValue::Exact(LayoutBorderTopWidth::default()))
                        }),
                        right: None,
                        bottom: None,
                        left: None,
                    },
                    colors: StyleBorderColors {
                        top: rule.color,
                        right: None,
                        bottom: None,
                        left: None,
                    },
                    styles: StyleBorderStyles {
                        top: rule.style,
                        right: None,
                        bottom: None,
                        left: None,
                    },
                    border_radius: StyleBorderRadius {
                        top_left: PixelValue::zero(),
                        top_right: PixelValue::zero(),
                        bottom_left: PixelValue::zero(),
                        bottom_right: PixelValue::zero(),
                    },
                });
                page_node_mapping.push(None);
            }
            for fragment in fragments {
                push_note_fragment(
                    &full_display_list,
                    &config.footnotes,
                    *fragment,
                    note_top,
                    &mut page_items,
                    &mut page_node_mapping,
                );
                note_top += fragment.height();
            }
        }

        // 4b. Replicate fixed-position items on every page (CSS Positioned Layout §2.1)
        // Fixed-position boxes are fixed relative to the page box, so they appear
        // at the same position on every page without Y-offset adjustment.
        for &(start, end) in &full_display_list.fixed_position_item_ranges {
            for item_idx in start..end {
                if let Some(item) = full_display_list.items.get(item_idx) {
                    // Fixed-position boxes anchor to the PAGE box: offset by
                    // the page header only, never by content thead shifts.
                    let final_item = if header_space > 0.0 {
                        offset_display_item_y(item, header_space)
                    } else {
                        item.clone()
                    };
                    page_items.push(final_item);
                    let node_mapping = full_display_list
                        .node_mapping
                        .get(item_idx)
                        .copied()
                        .flatten();
                    page_node_mapping.push(node_mapping);
                }
            }
        }

        // 5. Add footer if enabled
        if hf.show_footer && !skip_this_page {
            let footer_text = hf.footer_text(page_info);
            if !footer_text.is_empty() {
                // THIS page's content height: under a PageSequence pages
                // differ (first/parity/override); the uniform config height
                // is only the no-sequence fallback.
                let page_h = config
                    .page_sequence
                    .as_ref()
                    .map_or(config.page_content_height, |s| {
                        s.setup_for_page(page_idx).content_height()
                    });
                let footer_y = page_h - hf.footer_height;
                let footer_items = running_text.set_text(
                    &footer_text,
                    LogicalRect {
                        origin: LogicalPosition {
                            x: 0.0,
                            y: footer_y,
                        },
                        size: LogicalSize {
                            width: config.page_width,
                            height: hf.footer_height,
                        },
                    },
                    hf,
                    TextAlignment::Center,
                );
                for item in footer_items {
                    page_items.push(item);
                    page_node_mapping.push(None);
                }
            }
        }

        // What a page gets besides its slice of the canvas - repeated table
        // heads, footnotes, fixed-position boxes - is copied from the master
        // list, cached text payload and all.
        for item in &mut page_items {
            materialize_text_payload(item);
        }

        // (`fixed_position_item_ranges`: already handled during pagination.
        // Page slices are consumed by renderers only - patching operates on
        // the WINDOWED cached DL, never on page slices.)
        on_page(DisplayList {
            items: page_items,
            node_mapping: page_node_mapping,
            ..empty_page()
        })?;
        emitted += 1;
    }

    // Ensure at least one page
    if emitted == 0 {
        on_page(DisplayList::default())?;
    }

    Ok(report)
}

/// What a slicing pass did: how many pages it cut from the canvas, how many it
/// handed on as empty without cutting, and whether it stopped at the page cap
/// (`SlicerConfig::max_pages`) with the document going on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageSlicingReport {
    /// Pages cut from the canvas: every item of it was clipped against the page.
    pub sliced: usize,
    /// Empty pages handed on without that pass: no item that paints reaches
    /// them (a hit-test area that spans them does not count, it is not drawn
    /// onto them).
    pub skipped: usize,
    /// The document needs more pages than the cap allows.
    pub truncated: bool,
}

/// The vertical extents of what the canvas draws, to tell a page that shows
/// none of it without clipping every item against that page.
///
/// Conservative: every item is clipped against a page by its `bounds()` first
/// (`clip_and_offset_display_item`), so a page that no item's bounds reach has
/// no item on it (a text run: by its glyphs' baselines, which cut it).
/// Left out are the push/pop markers (a marker is only emitted
/// with an item under it), the items clipping drops whatever the page and the
/// hit-test areas (`is_no_fragment_of_a_page`): a page they alone reach shows
/// nothing and is handed on empty. An item whose bounds are NaN, or that has
/// none, is reached by every page.
struct ContentRows {
    /// `(top, bottom)` sorted by top.
    rows: Vec<(f32, f32)>,
    /// `reach_below[i]`: the largest bottom of `rows[..=i]`.
    reach_below: Vec<f32>,
    /// An item that every page reaches.
    everywhere: bool,
}

/// Items that are no fragment of a page's content: clipping never puts them on
/// a page (`clip_and_offset_display_item` returns `None` for them whatever the
/// page: the state of the renderer the slicer does not carry over, a web view,
/// the placeholder of a virtual view), or they paint nothing (the hit-test area
/// of a box: the one of `<body>` spans every page of the document, and a page
/// that shows nothing else is an empty page; the area of a link and the start
/// of a link's target, which lie over content of their own).
const fn is_no_fragment_of_a_page(item: &DisplayListItem) -> bool {
    matches!(
        item,
        DisplayListItem::HitTestArea { .. }
            | DisplayListItem::Hyperlink { .. }
            | DisplayListItem::LinkTarget { .. }
            | DisplayListItem::PushFilter { .. }
            | DisplayListItem::PopFilter
            | DisplayListItem::PushBackdropFilter { .. }
            | DisplayListItem::PopBackdropFilter
            | DisplayListItem::PushOpacity { .. }
            | DisplayListItem::PopOpacity
            | DisplayListItem::PushReferenceFrame { .. }
            | DisplayListItem::PopReferenceFrame
            | DisplayListItem::VirtualViewPlaceholder { .. }
            | DisplayListItem::WebView { .. }
    )
}

impl ContentRows {
    fn of(list: &DisplayList) -> Self {
        let mut rows = Vec::new();
        let mut everywhere = false;
        for item in &list.items {
            if item.is_push_marker() || item.is_pop_marker() || is_no_fragment_of_a_page(item) {
                continue;
            }
            if let DisplayListItem::Text { glyphs, .. } = item {
                // A run is cut by the baselines of its glyphs (`clip_text_item`),
                // and its line box can be as tall as the paragraph it is in.
                let (mut first, mut last) = (f32::INFINITY, f32::NEG_INFINITY);
                for glyph in glyphs {
                    // A glyph with no position is on no page.
                    if !glyph.point.y.is_nan() {
                        first = first.min(glyph.point.y);
                        last = last.max(glyph.point.y);
                    }
                }
                if first <= last {
                    rows.push((first, last));
                }
                continue;
            }
            match item.bounds() {
                Some(b) => {
                    let (top, bottom) = (b.origin.y, b.origin.y + b.size.height);
                    if top.is_nan() || bottom.is_nan() {
                        everywhere = true;
                    } else {
                        rows.push((top, bottom));
                    }
                }
                None => everywhere = true,
            }
        }
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut largest = f32::NEG_INFINITY;
        let reach_below = rows
            .iter()
            .map(|&(_, bottom)| {
                largest = largest.max(bottom);
                largest
            })
            .collect();
        Self {
            rows,
            reach_below,
            everywhere,
        }
    }

    /// Whether any item of the canvas may show on a page that takes the canvas
    /// from `page_top` to `page_bottom`.
    fn reach(&self, page_top: f32, page_bottom: f32) -> bool {
        if self.everywhere || page_top.is_nan() || page_bottom.is_nan() {
            return true;
        }
        let tops_above = self.rows.partition_point(|&(top, _)| top <= page_bottom);
        tops_above > 0 && self.reach_below[tops_above - 1] >= page_top
    }
}

/// Calculate page break positions respecting CSS forced page breaks.
///
/// Returns a vector of (`start_y`, `end_y`) tuples representing each page's content bounds.
///
/// Shim over [`page_breaks::compute_page_breaks_from_display_list`] +
/// [`page_breaks::page_spans`], kept so the pre-extraction tests keep pinning
/// the observable spans through the same signature.
#[cfg(test)]
fn calculate_page_break_positions(
    display_list: &DisplayList,
    first_page_height: f32,
    normal_page_height: f32,
) -> Vec<(f32, f32)> {
    let total_height = calculate_display_list_height(display_list);

    if total_height <= 0.0 || first_page_height <= 0.0 {
        return vec![(0.0, total_height.max(first_page_height))];
    }

    let constraints = page_breaks::PageConstraints {
        first_page_content_height: first_page_height,
        normal_page_content_height: normal_page_height,
    };
    let breaks = page_breaks::compute_page_breaks_from_display_list(display_list, &constraints);
    let mut spans = page_breaks::page_spans(&breaks, total_height);
    if spans.is_empty() {
        spans.push((0.0, total_height.max(first_page_height)));
    }
    spans
}

/// Text alignment for generated header/footer text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextAlignment {
    Left,
    Center,
    Right,
}

/// Sets the text of a page's header or footer.
///
/// The slicer knows what each page says and where it goes (the band, the
/// page-numbering text, the alignment); which font the words are set in, and
/// how, is the setter's. A paged layout sets them with the font manager the
/// document's own text was shaped with (`solver3::running_text`); the slicing
/// entry points that have none draw them from the fonts registered in
/// `RendererResources` ([`RegisteredFontText`]).
pub(crate) trait RunningTextSetter {
    /// The display list items of `text` set in `band` (page coordinates) the
    /// way `style` asks for (font family, size, color), `alignment` along the
    /// band. Empty when nothing can be drawn: the setter says why where it
    /// reports. Blank text and a size that is no size ([`is_drawable_size`])
    /// are nothing to draw, and nothing to say.
    fn set_text(
        &mut self,
        text: &str,
        band: LogicalRect,
        style: &HeaderFooterConfig,
        alignment: TextAlignment,
    ) -> Vec<DisplayListItem>;
}

/// Whether text can be set at `font_size`: a positive, finite size in px.
/// Zero and a negative size set nothing, and NaN or infinity would make every
/// coordinate of the text NaN.
pub(crate) const fn is_drawable_size(font_size: f32) -> bool {
    font_size.is_finite() && font_size > 0.0
}

/// Report a finding of the page furniture once per process through
/// `azul_core::diagnostics::emit_once`, keyed by `tag`. The tag names the KIND
/// of finding (not the page that saw it: a document of a thousand pages has
/// one finding; and not the family, the face or the text it was about: the
/// table of once-only keys is bounded, and a key made of what a caller passes
/// in lets the callers fill it). `message` is built only when it is printed.
/// Returns whether it was.
pub(crate) fn report_once(tag: &str, message: impl FnOnce() -> String) -> bool {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tag.hash(&mut hasher);
    azul_core::diagnostics::emit_once(hasher.finish(), message)
}

/// The [`RunningTextSetter`] of the slicing entry points that take no font
/// manager (`paginate_display_list_with_breaks` and its siblings): the text is
/// drawn from the font registered in the `RendererResources` they are given
/// ([`generate_text_display_items`]), which is the font the renderer that
/// reads those resources resolves the items' hashes against.
///
/// It says so when the text cannot be drawn for want of a registered font,
/// where a paged layout (`layout_document_paged_v2` and its siblings) draws it
/// from the document's font manager and needs no registration.
struct RegisteredFontText<'a>(&'a RendererResources);

impl RunningTextSetter for RegisteredFontText<'_> {
    fn set_text(
        &mut self,
        text: &str,
        band: LogicalRect,
        style: &HeaderFooterConfig,
        alignment: TextAlignment,
    ) -> Vec<DisplayListItem> {
        // Nothing to draw, and nothing to say: blank text, or a size that is no size.
        if text.trim().is_empty() || !is_drawable_size(style.font_size) {
            return Vec::new();
        }
        let items = generate_text_display_items(
            text,
            band,
            style.font_size,
            style.text_color,
            alignment,
            self.0,
        );
        if items.is_empty() {
            report_once("paginate: page text without a registered font", || {
                "[azul][paginate] a page's header or footer text was not drawn: this slicing \
                 entry point draws it with a font registered in `RendererResources` and none \
                 is. `layout_document_paged_v2` and its siblings draw it with the document's \
                 own font manager and need no registration."
                    .to_string()
            });
        }
        items
    }
}

/// Helper to offset all Y coordinates of a display item.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
pub(crate) fn offset_display_item_y(item: &DisplayListItem, y_offset: f32) -> DisplayListItem {
    if y_offset == 0.0 {
        return item.clone();
    }

    match item {
        DisplayListItem::StrokedPath {
            bounds,
            path,
            view_box,
            color,
            width,
            outline,
            mask,
        } => DisplayListItem::StrokedPath {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            path: path.clone(),
            view_box: *view_box,
            color: *color,
            width: *width,
            outline: outline.clone(),
            mask: mask.clone(),
        },
        DisplayListItem::Rect {
            bounds,
            color,
            border_radius,
        } => DisplayListItem::Rect {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            color: *color,
            border_radius: *border_radius,
        },
        DisplayListItem::Border {
            bounds,
            widths,
            colors,
            styles,
            border_radius,
        } => DisplayListItem::Border {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            widths: *widths,
            colors: *colors,
            styles: *styles,
            border_radius: *border_radius,
        },
        DisplayListItem::Text {
            glyphs,
            font_hash,
            font_size_px,
            color,
            clip_rect,
            line_box,
            ..
        } => {
            let offset_glyphs: Vec<GlyphInstance> = glyphs
                .iter()
                .map(|g| GlyphInstance {
                    index: g.index,
                    point: LogicalPosition {
                        x: g.point.x,
                        y: g.point.y + y_offset,
                    },
                    size: g.size,
                })
                .collect();
            DisplayListItem::Text {
                glyphs: offset_glyphs,
                font_hash: *font_hash,
                font_size_px: *font_size_px,
                color: *color,
                clip_rect: offset_rect_y(clip_rect.into_inner(), y_offset).into(),
                line_box: offset_rect_y(line_box.into_inner(), y_offset).into(),
                source_node_index: None,
            }
        }
        DisplayListItem::TextLayout {
            layout,
            bounds,
            font_hash,
            font_size_px,
            color,
        } => DisplayListItem::TextLayout {
            layout: layout.clone(),
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            font_hash: *font_hash,
            font_size_px: *font_size_px,
            color: *color,
        },
        DisplayListItem::Image {
            bounds,
            image,
            border_radius,
        } => DisplayListItem::Image {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            image: image.clone(),
            border_radius: *border_radius,
        },
        // Pass through other items with their bounds offset
        DisplayListItem::SelectionRect {
            bounds,
            border_radius,
            color,
        } => DisplayListItem::SelectionRect {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            border_radius: *border_radius,
            color: *color,
        },
        DisplayListItem::CursorRect { bounds, color } => DisplayListItem::CursorRect {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            color: *color,
        },
        DisplayListItem::Underline {
            bounds,
            color,
            thickness,
        } => DisplayListItem::Underline {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            color: *color,
            thickness: *thickness,
        },
        DisplayListItem::Strikethrough {
            bounds,
            color,
            thickness,
        } => DisplayListItem::Strikethrough {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            color: *color,
            thickness: *thickness,
        },
        DisplayListItem::Overline {
            bounds,
            color,
            thickness,
        } => DisplayListItem::Overline {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            color: *color,
            thickness: *thickness,
        },
        DisplayListItem::ScrollBar {
            bounds,
            color,
            orientation,
            opacity_key,
            hit_id,
        } => DisplayListItem::ScrollBar {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            color: *color,
            orientation: *orientation,
            opacity_key: *opacity_key,
            hit_id: *hit_id,
        },
        DisplayListItem::HitTestArea { bounds, tag } => DisplayListItem::HitTestArea {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            tag: *tag,
        },
        DisplayListItem::Hyperlink { bounds, href } => DisplayListItem::Hyperlink {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            href: href.clone(),
        },
        DisplayListItem::LinkTarget { bounds, id } => DisplayListItem::LinkTarget {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            id: id.clone(),
        },
        DisplayListItem::PushClip {
            bounds,
            border_radius,
        } => DisplayListItem::PushClip {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            border_radius: *border_radius,
        },
        DisplayListItem::PushScrollFrame {
            clip_bounds,
            content_size,
            scroll_id,
        } => DisplayListItem::PushScrollFrame {
            clip_bounds: offset_rect_y(clip_bounds.into_inner(), y_offset).into(),
            content_size: *content_size,
            scroll_id: *scroll_id,
        },
        DisplayListItem::PushStackingContext { bounds, z_index } => {
            DisplayListItem::PushStackingContext {
                bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
                z_index: *z_index,
            }
        }
        DisplayListItem::VirtualView {
            child_dom_id,
            bounds,
            clip_rect,
            content_offset,
        } => DisplayListItem::VirtualView {
            child_dom_id: *child_dom_id,
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            clip_rect: offset_rect_y(clip_rect.into_inner(), y_offset).into(),
            // Paginating shifts the box down the page; the content's position
            // WITHIN its window is unrelated and must not move.
            content_offset: *content_offset,
        },
        DisplayListItem::VirtualViewPlaceholder {
            node_id,
            bounds,
            clip_rect,
        } => DisplayListItem::VirtualViewPlaceholder {
            node_id: *node_id,
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            clip_rect: offset_rect_y(clip_rect.into_inner(), y_offset).into(),
        },
        DisplayListItem::WebView { node_id, bounds } => DisplayListItem::WebView {
            node_id: *node_id,
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
        },
        // Pass through stateless items
        DisplayListItem::PopClip => DisplayListItem::PopClip,
        DisplayListItem::PopScrollFrame => DisplayListItem::PopScrollFrame,
        DisplayListItem::PopStackingContext => DisplayListItem::PopStackingContext,

        // Gradient items
        DisplayListItem::LinearGradient {
            bounds,
            gradient,
            border_radius,
        } => DisplayListItem::LinearGradient {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            gradient: gradient.clone(),
            border_radius: *border_radius,
        },
        DisplayListItem::RadialGradient {
            bounds,
            gradient,
            border_radius,
        } => DisplayListItem::RadialGradient {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            gradient: gradient.clone(),
            border_radius: *border_radius,
        },
        DisplayListItem::ConicGradient {
            bounds,
            gradient,
            border_radius,
        } => DisplayListItem::ConicGradient {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            gradient: gradient.clone(),
            border_radius: *border_radius,
        },

        // BoxShadow
        DisplayListItem::BoxShadow {
            bounds,
            shadow,
            border_radius,
        } => DisplayListItem::BoxShadow {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            shadow: *shadow,
            border_radius: *border_radius,
        },

        // Filter effects
        DisplayListItem::PushFilter { bounds, filters } => DisplayListItem::PushFilter {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            filters: filters.clone(),
        },
        DisplayListItem::PopFilter => DisplayListItem::PopFilter,
        DisplayListItem::PushBackdropFilter { bounds, filters } => {
            DisplayListItem::PushBackdropFilter {
                bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
                filters: filters.clone(),
            }
        }
        DisplayListItem::PopBackdropFilter => DisplayListItem::PopBackdropFilter,
        DisplayListItem::PushOpacity {
            bounds,
            opacity,
            opacity_key,
            mix_blend_mode,
        } => DisplayListItem::PushOpacity {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            opacity: *opacity,
            opacity_key: *opacity_key,
            mix_blend_mode: *mix_blend_mode,
        },
        DisplayListItem::PopOpacity => DisplayListItem::PopOpacity,
        DisplayListItem::ScrollBarStyled { info } => {
            let mut offset_info = (**info).clone();
            offset_info.bounds = offset_rect_y(offset_info.bounds.into_inner(), y_offset).into();
            offset_info.track_bounds =
                offset_rect_y(offset_info.track_bounds.into_inner(), y_offset).into();
            offset_info.thumb_bounds =
                offset_rect_y(offset_info.thumb_bounds.into_inner(), y_offset).into();
            if let Some(b) = offset_info.button_decrement_bounds {
                offset_info.button_decrement_bounds =
                    Some(offset_rect_y(b.into_inner(), y_offset).into());
            }
            if let Some(b) = offset_info.button_increment_bounds {
                offset_info.button_increment_bounds =
                    Some(offset_rect_y(b.into_inner(), y_offset).into());
            }
            DisplayListItem::ScrollBarStyled {
                info: Box::new(offset_info),
            }
        }

        // Reference frames - offset the bounds
        DisplayListItem::PushReferenceFrame {
            transform_key,
            initial_transform,
            bounds,
        } => DisplayListItem::PushReferenceFrame {
            transform_key: *transform_key,
            initial_transform: *initial_transform,
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
        },
        DisplayListItem::PopReferenceFrame => DisplayListItem::PopReferenceFrame,
        DisplayListItem::PushTextShadow { shadow } => {
            DisplayListItem::PushTextShadow { shadow: *shadow }
        }
        DisplayListItem::PopTextShadow => DisplayListItem::PopTextShadow,
        DisplayListItem::PushImageMaskClip {
            bounds,
            mask_image,
            mask_rect,
            geometry,
        } => DisplayListItem::PushImageMaskClip {
            bounds: offset_rect_y(bounds.into_inner(), y_offset).into(),
            mask_image: mask_image.clone(),
            mask_rect: offset_rect_y(mask_rect.into_inner(), y_offset).into(),
            // In the user space of its `<svg>`: moves with `bounds`.
            geometry: geometry.clone(),
        },
        DisplayListItem::PopImageMaskClip => DisplayListItem::PopImageMaskClip,
    }
}

/// Generate display list items for simple text (the header and footer of the
/// slicing entry points that have no font manager, [`RegisteredFontText`]).
///
/// Shapes `text` against a registered font (chosen from `renderer_resources`)
/// and emits a single [`DisplayListItem::Text`] whose glyph indices are the
/// font's real GIDs and whose `font_hash` is the font's registered hash, so the
/// renderer (`cpurender::render_text`) can resolve and paint it.
///
/// This is a deliberately simple shaper for short, single-line running
/// headers/footers (e.g. "Page 1 of 3"): per-character cmap lookup + horizontal
/// advance, no complex shaping / kerning / bidi. A paged layout does not come
/// here: it has the document's font manager and sets the text through the text
/// layout (`solver3::running_text`).
///
/// History: a previous stub fabricated glyphs whose `index` was the Unicode
/// *codepoint* and whose `font_hash` was `0`, which matched no registered font
/// (the renderer logged "Font hash 0 not found" and painted nothing). A later
/// revision returned an empty list. Both rendered no header/footer text; this
/// emits real glyphs.
///
/// Returns an empty list only when `text` is empty, no font is registered, or
/// the chosen font has degenerate metrics (`units_per_em == 0`).
fn generate_text_display_items(
    text: &str,
    bounds: LogicalRect,
    font_size: f32,
    color: ColorU,
    alignment: TextAlignment,
    renderer_resources: &RendererResources,
) -> Vec<DisplayListItem> {
    if text.is_empty() || font_size <= 0.0 {
        return Vec::new();
    }

    // Pick the first registered font. Running headers/footers do not carry a
    // styled run, so there is no per-node font family to resolve; the document's
    // registered font is a reasonable choice for the page furniture.
    let Some((_font_key, (font_ref, _instances))) =
        renderer_resources.currently_registered_fonts.iter().next()
    else {
        return Vec::new();
    };

    let parsed = crate::font_ref_to_parsed_font(font_ref);
    let units_per_em = f32::from(parsed.font_metrics.units_per_em);
    if units_per_em <= 0.0 {
        return Vec::new();
    }
    let scale = font_size / units_per_em;
    let font_hash = parsed.hash;

    // First pass: shape (cmap lookup + advance) and accumulate total width.
    let mut shaped: Vec<(u16, f32)> = Vec::new(); // (glyph_id, advance_px)
    let mut total_width = 0.0f32;
    for c in text.chars() {
        let gid = parsed.lookup_glyph_index(c as u32).unwrap_or(0);
        let advance = f32::from(parsed.get_horizontal_advance(gid)) * scale;
        shaped.push((gid, advance));
        total_width += advance;
    }

    if shaped.is_empty() {
        return Vec::new();
    }

    // Horizontal placement within the box.
    let start_x = match alignment {
        TextAlignment::Center => (bounds.size.width - total_width).mul_add(0.5, bounds.origin.x),
        TextAlignment::Right => bounds.origin.x + (bounds.size.width - total_width),
        TextAlignment::Left => bounds.origin.x,
    };

    // Vertical placement: center the text's em-box in the header/footer band and
    // place the baseline accordingly (point.y is the glyph baseline).
    let ascent_px = parsed.font_metrics.ascent * scale;
    let descent_px = parsed.font_metrics.descent * scale; // hhea descender, usually negative
    let text_height = ascent_px - descent_px;
    let baseline_y = bounds.origin.y + (bounds.size.height - text_height).mul_add(0.5, ascent_px);

    let mut pen_x = start_x;
    let mut glyphs: Vec<GlyphInstance> = Vec::with_capacity(shaped.len());
    for (gid, advance) in shaped {
        let size = parsed
            .get_glyph_size(gid, font_size)
            .unwrap_or(LogicalSize {
                width: advance,
                height: font_size,
            });
        glyphs.push(GlyphInstance {
            index: u32::from(gid),
            point: LogicalPosition {
                x: pen_x,
                y: baseline_y,
            },
            size,
        });
        pen_x += advance;
    }

    vec![DisplayListItem::Text {
        glyphs,
        font_hash: FontHash::from_hash(font_hash),
        font_size_px: font_size,
        color,
        clip_rect: bounds.into(),
        line_box: bounds.into(),
        source_node_index: None,
    }]
}

/// The paged extent of a display list: the bottom of the lowest content
/// that can be PAINTED.
///
/// Every item counts with the part of its bounds the clips it is painted in
/// leave visible (`PushClip`, `PushScrollFrame`, `PushImageMaskClip`; nested
/// ones intersect, their pops close them). Content an `overflow: hidden` box
/// clips away shows on no page, so it must not make one - an abspos block's
/// text running past a fixed-height clipped page box made empty pages. A
/// clip marker's own rect counts like an item (it is the clipping box),
/// within the clips around it. Items under 0.1px tall are no visible
/// content; the result is never negative or NaN.
pub(crate) fn calculate_display_list_height(display_list: &DisplayList) -> f32 {
    display_list_height_of(display_list, |_| true)
}

/// The extent of the FLOW of a paged canvas with `footnotes`: the pages are
/// cut from it. [`calculate_display_list_height`] without the items of the
/// footnotes, which are parked on the canvas where they were taken out of
/// the flow (a note anchored in the last line reaches below it) and drawn
/// at the bottom of their pages instead.
#[must_use]
pub fn paged_flow_height(
    display_list: &DisplayList,
    footnotes: &crate::solver3::footnotes::Footnotes,
) -> f32 {
    if footnotes.is_empty() {
        return calculate_display_list_height(display_list);
    }
    display_list_height_of(display_list, |i| footnotes.owner(i).is_none())
}

/// [`calculate_display_list_height`] over the items `counts` says yes to
/// (by index); the clips of the others still clip.
fn display_list_height_of(display_list: &DisplayList, counts: impl Fn(usize) -> bool) -> f32 {
    // The clips open at each item: no entry = unclipped, `None` = an empty
    // clip (nothing inside it is painted).
    let mut clips: Vec<Option<LogicalRect>> = Vec::new();
    let mut max_bottom = 0.0f32;

    for (item_index, item) in display_list.items.iter().enumerate() {
        if matches!(
            item,
            DisplayListItem::PopClip
                | DisplayListItem::PopScrollFrame
                | DisplayListItem::PopImageMaskClip
        ) {
            clips.pop();
            continue;
        }
        let Some(bounds) = get_display_item_bounds(item) else {
            continue;
        };
        let visible = match clips.last().copied() {
            None => Some(bounds.0),
            Some(clip) => clip.and_then(|c| intersect_rects(c, bounds.0)),
        };
        if matches!(
            item,
            DisplayListItem::PushClip { .. }
                | DisplayListItem::PushScrollFrame { .. }
                | DisplayListItem::PushImageMaskClip { .. }
        ) {
            clips.push(visible);
        }
        let Some(visible) = visible else {
            continue;
        };
        if visible.size.height < 0.1 || !counts(item_index) {
            continue;
        }
        let item_bottom = visible.origin.y + visible.size.height;
        if item_bottom > max_bottom {
            max_bottom = item_bottom;
        }
    }

    max_bottom
}

/// Break property information for pagination decisions.
#[derive(Debug, Clone, Copy, Default)]
// fields mirror the CSS break-before / break-after / break-inside properties
#[allow(clippy::struct_field_names)]
struct BreakProperties {
    break_before: PageBreak,
    break_after: PageBreak,
    break_inside: BreakInside,
}

// ============================================================================
// TEXT-OVERFLOW STUB
// ============================================================================

/// Where `text-overflow: ellipsis` cuts one line of an inline formatting
/// context (CSS Overflow 3 §3.1), in the IFC's own coordinates (its content
/// box's top left at 0, 0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EllipsisCut {
    /// The line's band on the block axis: a glyph whose baseline lies in it is
    /// one of the line's.
    pub top: f32,
    pub bottom: f32,
    /// The end edge of what stays, where the ellipsis starts: everything the
    /// line holds from here on is hidden.
    pub x: f32,
    /// The baseline the ellipsis sits on: the last kept character's (the
    /// one its glyph run is painted on).
    pub baseline: f32,
}

impl EllipsisCut {
    /// Whether the glyph with its pen at (`x`, `baseline`) is one the cut
    /// hides: on this line, at or past where the ellipsis starts.
    fn hides(&self, x: f32, baseline: f32) -> bool {
        baseline >= self.top - 0.5 && baseline <= self.bottom + 0.5 && x >= self.x - 0.01
    }
}

/// Where the pen of a line stands after `item`, as the layout counted it: the
/// item's start plus its measure with the kerning of its glyphs and the letter-
/// and word-spacing around it ([`text3::cache::get_item_measure_with_spacing`],
/// what the line breaker fits a line by and `position_one_line` moves the next
/// item by).
///
/// The end edge of what an ellipsis leaves in place is this, not
/// `position.x + bounds().width`: the width of a cluster is its advance alone,
/// so an edge taken from it lies right of where the next item starts by what
/// the pair was kerned (or the text spaced) closer. The next item, the first
/// one the cut hides, then began left of the edge, was not hidden, and was
/// painted under the ellipsis.
fn pen_after(item: &PositionedItem) -> f32 {
    item.position.x + text3::cache::get_item_measure_with_spacing(&item.item, false)
}

/// The lines of `items` (a laid-out IFC, in line order) that run past the end
/// edge `end_x`, each cut for an ellipsis `advance` wide: CSS Overflow 3 §3.1,
/// "implementations must hide characters and atomic inline-level elements at
/// the end edge of the line as necessary to fit the ellipsis, and place the
/// ellipsis immediately adjacent to the end edge of the remaining inline
/// content. The first character or atomic inline-level element on a line must
/// be clipped rather than ellipsed." Only the lines that overflow are cut; a
/// line that fits keeps everything. Left-to-right lines: the end edge is the
/// right one.
pub(crate) fn ellipsis_cuts(
    items: &[PositionedItem],
    end_x: f32,
    advance: f32,
) -> Vec<EllipsisCut> {
    let mut cuts = Vec::new();
    let mut start = 0;
    while start < items.len() {
        let line_index = items[start].line_index;
        let end = items[start..]
            .iter()
            .position(|item| item.line_index != line_index)
            .map_or(items.len(), |n| start + n);
        let line = &items[start..end];
        start = end;
        if !line.iter().any(|item| pen_after(item) > end_x + 0.5) {
            continue;
        }
        let mut order: Vec<&PositionedItem> = line.iter().collect();
        order.sort_by(|a, b| a.position.x.total_cmp(&b.position.x));
        let fits = end_x - advance + 0.01;
        let kept = 1 + order[1..].iter().take_while(|item| pen_after(item) <= fits).count();
        let last = order[kept - 1];
        let on_baseline = order[..kept]
            .iter()
            .rev()
            .find(|item| matches!(item.item, ShapedItem::Cluster(_)))
            .copied()
            .unwrap_or(last);
        let (ascent, _) = text3::cache::get_item_vertical_metrics_approx(&on_baseline.item);
        let top = line.iter().map(|item| item.position.y).fold(f32::INFINITY, f32::min);
        let bottom = line
            .iter()
            .map(|item| item.position.y + item.item.bounds().height)
            .fold(f32::NEG_INFINITY, f32::max);
        cuts.push(EllipsisCut {
            top,
            bottom,
            x: pen_after(last),
            baseline: on_baseline.position.y + ascent,
        });
    }
    cuts
}

/// The cut that ends the last line `line-clamp` keeps (CSS Overflow 4
/// `block-ellipsis: auto`, as Chrome draws `-webkit-line-clamp`): the line
/// stays as it was broken and aligned, keeps what fits in front of an
/// ellipsis `advance` wide - its trailing spaces left out - and gives up
/// characters from its end until the ellipsis fits before `end_x`; the first
/// character always stays. `None` for a layout with no line.
pub(crate) fn line_clamp_cut(
    items: &[PositionedItem],
    end_x: f32,
    advance: f32,
) -> Option<EllipsisCut> {
    let last_line = items.iter().map(|item| item.line_index).max()?;
    let line: Vec<&PositionedItem> = items
        .iter()
        .filter(|item| item.line_index == last_line)
        .collect();
    let mut order = line.clone();
    order.sort_by(|a, b| a.position.x.total_cmp(&b.position.x));
    while order.len() > 1
        && order
            .last()
            .is_some_and(|item| text3::cache::is_word_separator(&item.item))
    {
        order.pop();
    }
    let fits = end_x - advance + 0.01;
    let kept = 1 + order[1..].iter().take_while(|item| pen_after(item) <= fits).count();
    let last = order[kept - 1];
    let on_baseline = order[..kept]
        .iter()
        .rev()
        .find(|item| matches!(item.item, ShapedItem::Cluster(_)))
        .copied()
        .unwrap_or(last);
    let (ascent, _) = text3::cache::get_item_vertical_metrics_approx(&on_baseline.item);
    let top = line.iter().map(|item| item.position.y).fold(f32::INFINITY, f32::min);
    let bottom = line
        .iter()
        .map(|item| item.position.y + item.item.bounds().height)
        .fold(f32::NEG_INFINITY, f32::max);
    Some(EllipsisCut {
        top,
        bottom,
        x: pen_after(last),
        baseline: on_baseline.position.y + ascent,
    })
}

/// The ellipsis of an IFC whose root asks for `text-overflow: ellipsis`, and
/// the lines it ends: the glyphs, shaped in the root's style, and its paint.
struct TextOverflowEllipsis {
    glyphs: Vec<text3::cache::Glyph>,
    font_size_px: f32,
    /// The root's text asks for bold: the ellipsis is thickened like the
    /// text it ends when its face has no bold cut.
    asks_for_bold: bool,
    /// And for italic: the ellipsis is slanted like the text it ends when its face has no italic
    /// design.
    asks_for_italic: bool,
    color: ColorU,
    cuts: Vec<EllipsisCut>,
}

impl TextOverflowEllipsis {
    /// The cut of the line a glyph with its baseline at `baseline` is on.
    fn cut_at(&self, baseline: f32) -> Option<&EllipsisCut> {
        self.cuts
            .iter()
            .find(|cut| baseline >= cut.top - 0.5 && baseline <= cut.bottom + 0.5)
    }

    /// Whether a glyph with its pen at (`x`, `baseline`), IFC-local, is hidden.
    fn hides(&self, x: f32, baseline: f32) -> bool {
        self.cuts.iter().any(|cut| cut.hides(x, baseline))
    }
}

// ============================================================================
// CLIP-PATH STUB
// ============================================================================

/// Resolves a CSS clip-path shape to a clipping rectangle.
///
/// CSS Masking Module Level 1, section 3 (clip-path):
/// The clip-path property creates a clipping region that determines which parts
/// of an element are visible. Content outside the clipping region is hidden.
///
/// Currently supported clip-path values:
/// - `inset()` - rectangular clip with optional rounding
/// - `circle()` - approximated as bounding box rectangle
/// - `ellipse()` - approximated as bounding box rectangle
/// - `polygon()` - approximated as axis-aligned bounding box
/// - `none` - no clipping (returns None)
///
/// # Parameters
/// - `clip_path`: The resolved clip-path CSS property value
/// - `node_bounds`: The reference box for resolving clip-path values
///
/// # Returns
/// A `(LogicalRect, f32)` tuple: the clip rectangle and border radius,
/// or `None` if no clipping should be applied.
///
/// Note: Circle, ellipse, and polygon shapes are approximated as axis-aligned
/// bounding boxes. A full implementation would use path-based clipping in the
/// renderer, but rectangular clips work for the most common use cases.
#[allow(clippy::many_single_char_names)] // domain-standard coordinate/geometry/short-lived names
pub(crate) fn resolve_clip_path(
    clip_path: &azul_css::props::layout::shape::ClipPath,
    node_bounds: LogicalRect,
) -> Option<(LogicalRect, f32)> {
    use azul_css::{
        props::layout::shape::ClipPath,
        shape::{ResolvedShape, ShapeReference},
    };

    let ClipPath::Shape(shape) = clip_path else {
        return None;
    };
    let reference = ShapeReference::of_box(node_bounds.size.width, node_bounds.size.height);
    let at = |x: f32, y: f32| LogicalPosition::new(node_bounds.origin.x + x, node_bounds.origin.y + y);
    match shape.resolve(&reference) {
        ResolvedShape::Inset {
            x,
            y,
            width,
            height,
            radius,
        } => Some((
            LogicalRect {
                origin: at(x, y),
                size: LogicalSize::new(width.max(0.0), height.max(0.0)),
            },
            radius.unwrap_or(0.0).max(0.0),
        )),
        // A circle as its bounding square with the circle's radius.
        ResolvedShape::Circle {
            center: (cx, cy),
            radius,
        } => {
            let r = radius.max(0.0);
            Some((
                LogicalRect {
                    origin: at(cx - r, cy - r),
                    size: LogicalSize::new(r * 2.0, r * 2.0),
                },
                r,
            ))
        }
        // An ellipse as its bounding box with its smaller radius.
        ResolvedShape::Ellipse {
            center: (cx, cy),
            radius_x,
            radius_y,
        } => {
            let (rx, ry) = (radius_x.max(0.0), radius_y.max(0.0));
            Some((
                LogicalRect {
                    origin: at(cx - rx, cy - ry),
                    size: LogicalSize::new(rx * 2.0, ry * 2.0),
                },
                rx.min(ry),
            ))
        }
        // A polygon as its bounding box.
        ResolvedShape::Polygon { points, .. } => {
            let finite: Vec<(f32, f32)> = points
                .into_iter()
                .filter(|(x, y)| x.is_finite() && y.is_finite())
                .collect();
            if finite.is_empty() {
                return None;
            }
            let (min_x, min_y, max_x, max_y) = finite.iter().fold(
                (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY),
                |(a, b, c, d), &(x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
            );
            Some((
                LogicalRect {
                    origin: at(min_x, min_y),
                    size: LogicalSize::new((max_x - min_x).max(0.0), (max_y - min_y).max(0.0)),
                },
                0.0,
            ))
        }
        // A path does not clip yet: the box is painted whole.
        ResolvedShape::Path { .. } => None,
    }
}

/// Applies a CSS clip-path to the display list by inserting PushClip/PopClip.
///
/// This is a post-processing step that wraps all items between `start_index`
/// and the current end of the display list in a clip region derived from
/// the clip-path shape.
///
/// # Parameters
/// - `display_list`: The display list to modify
/// - `start_index`: The index of the first item belonging to this node
/// - `clip_rect`: The resolved clip rectangle
/// - `border_radius`: The border radius for the clip (from inset round, or circle)
pub(crate) fn apply_clip_path(
    display_list: &mut DisplayList,
    start_index: usize,
    clip_rect: LogicalRect,
    border_radius: f32,
) {
    let br = if border_radius > 0.0 {
        BorderRadius {
            top_left: border_radius,
            top_right: border_radius,
            bottom_left: border_radius,
            bottom_right: border_radius,
        }
    } else {
        BorderRadius::default()
    };

    // Insert PushClip at start_index
    display_list.items.insert(
        start_index,
        DisplayListItem::PushClip {
            bounds: clip_rect.into(),
            border_radius: br,
        },
    );
    // Insert a corresponding None in node_mapping
    if display_list.node_mapping.len() >= start_index {
        display_list.node_mapping.insert(start_index, None);
    }

    // Append PopClip at the end
    display_list.items.push(DisplayListItem::PopClip);
    display_list.node_mapping.push(None);
}

/// The STROKE of a path, rasterised as an R8 coverage mask over `paint_rect`.
///
/// The GPU backend's half of `DisplayListItem::StrokedPath`: `WebRender` has no
/// vector rasteriser, so the stroke is painted as a colour through this mask.
/// The CPU backend does not use it - it strokes the outline directly, which
/// stays sharp at any zoom.
///
/// Rasterised at 2x the logical box for the same reason an icon is: the mask
/// is scaled to the element on screen, and a 1x mask is visibly soft on a
/// `HiDPI` display.
#[cfg(feature = "cpurender")]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)] // bounded graphics/coord/font/fixed-point/debug-marker cast
fn rasterize_svg_stroke_to_r8(
    path: &azul_core::svg::SvgMultiPolygon,
    paint_rect: &LogicalRect,
    view_box: Option<(f32, f32, f32, f32)>,
    width: f32,
    outline: &StrokeOutline,
) -> Option<ImageRef> {
    use agg_rust::{
        basics::FillingRule, color::Rgba8, pixfmt_rgba::PixfmtRgba32,
        rasterizer_scanline_aa::RasterizerScanlineAa, renderer_base::RendererBase,
        renderer_scanline::render_scanlines_aa_solid, rendering_buffer::RowAccessor,
        scanline_u::ScanlineU8,
    };
    if !width.is_finite() || width <= 0.0 {
        return None;
    }
    let raster = SvgMaskRaster::over(paint_rect)?;

    // The viewBox mapping at one mask pixel per logical px, scaled per axis
    // to the mask's own resolution.
    let (sx, sy, tx, ty) =
        crate::cpurender::pixmap::svg_user_space_mapping(paint_rect, view_box, 1.0);
    let (sx, sy) = (sx * raster.scale_x, sy * raster.scale_y);
    let mx = |x: f32| f64::from((x + tx) * sx);
    let my = |y: f32| f64::from((y + ty) * sy);
    let mut geometry = crate::cpurender::pixmap::svg_path_to_agg(path, &mx, &my, false);

    let scale = f64::from(f32::midpoint(sx, sy));
    let mut stroke = crate::cpurender::pixmap::svg_stroke_outline(
        &mut geometry,
        outline,
        (f64::from(width) * scale).max(1.0),
        scale,
    );

    let mut rgba_buf = raster.rgba_scratch()?;
    {
        // SAFETY: `rgba_scratch` holds `height` rows of `stride` bytes, and
        // outlives `ra`.
        let mut ra = unsafe {
            RowAccessor::new_with_buf(
                rgba_buf.as_mut_ptr(),
                raster.width,
                raster.height,
                raster.stride(),
            )
        };
        let pf = PixfmtRgba32::new(&mut ra);
        let mut rb = RendererBase::new(pf);
        let mut ras = RasterizerScanlineAa::new();
        ras.filling_rule(FillingRule::NonZero);
        crate::cpurender::pixmap::add_path_for_target(
            &mut ras,
            &mut stroke,
            raster.width,
            raster.height,
            None,
        );
        let mut sl = ScanlineU8::new();
        let white = Rgba8 {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        };
        render_scanlines_aa_solid(&mut ras, &mut sl, &mut rb, &white);
    }
    raster.r8_image(&rgba_buf)
}

/// The pixel grid an SVG clip or stroke mask is rasterised on.
///
/// Twice the logical box per axis, oversampled for the same reason an icon
/// is, unless that would make a side longer than `MAX_SIDE` or the mask
/// larger than `MAX_PIXELS`: then the scale drops, on its own axis for a
/// side and on both for the area. A mask is uploaded as one texture and
/// rasterised through an RGBA scratch four times its size; an SVG of
/// `width="1e9"` would ask for more bytes than a u32 holds, and a byte
/// count that wrapped would leave the rasteriser writing rows past the end
/// of its buffer. The backends stretch the mask over the paint rect, so a
/// coarser one only loses detail.
#[cfg(feature = "cpurender")]
#[derive(Debug, Clone, Copy, PartialEq)]
struct SvgMaskRaster {
    /// The mask's size in pixels, each in `1..=MAX_SIDE`.
    width: u32,
    height: u32,
    /// Mask pixels per logical px on each axis, at most `OVERSAMPLE`.
    scale_x: f32,
    scale_y: f32,
}

#[cfg(feature = "cpurender")]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // sizes bounded to 1..=MAX_SIDE above
impl SvgMaskRaster {
    /// Mask pixels per logical px wherever the caps leave room.
    const OVERSAMPLE: f32 = 2.0;
    /// The longest side of a mask: the texture size every GPU backend takes.
    const MAX_SIDE: f32 = 16384.0;
    /// The most pixels in one mask (4096 x 4096): 64 MB of RGBA scratch.
    const MAX_PIXELS: f32 = 16_777_216.0;

    /// The grid for a mask over `paint_rect`; `None` for a box with no area
    /// or a non-finite size.
    fn over(paint_rect: &LogicalRect) -> Option<Self> {
        let (w, h) = (paint_rect.size.width, paint_rect.size.height);
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return None;
        }
        let mut scale_x = Self::OVERSAMPLE.min(Self::MAX_SIDE / w);
        let mut scale_y = Self::OVERSAMPLE.min(Self::MAX_SIDE / h);
        let pixels = (w * scale_x) * (h * scale_y);
        if pixels > Self::MAX_PIXELS {
            let shrink = (Self::MAX_PIXELS / pixels).sqrt();
            scale_x *= shrink;
            scale_y *= shrink;
        }
        let side = |logical: f32, scale: f32| (logical * scale).ceil().clamp(1.0, Self::MAX_SIDE);
        Some(Self {
            width: side(w, scale_x) as u32,
            height: side(h, scale_y) as u32,
            scale_x,
            scale_y,
        })
    }

    /// Bytes per row of the RGBA scratch.
    const fn stride(&self) -> i32 {
        (self.width * 4) as i32
    }

    /// A zeroed RGBA scratch of `height` rows of `stride` bytes.
    fn rgba_scratch(&self) -> Option<Vec<u8>> {
        let len = (self.width as usize)
            .checked_mul(self.height as usize)?
            .checked_mul(4)?;
        Some(vec![0_u8; len])
    }

    /// The scratch's coverage (its alpha) as the R8 mask image.
    fn r8_image(&self, rgba: &[u8]) -> Option<ImageRef> {
        use azul_core::resources::{RawImage, RawImageData, RawImageFormat};

        let r8_data: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|px| px[3]).collect();
        ImageRef::new_rawimage(RawImage {
            pixels: RawImageData::U8(r8_data.into()),
            width: self.width as usize,
            height: self.height as usize,
            premultiplied_alpha: false,
            data_format: RawImageFormat::R8,
            tag: Vec::new().into(),
        })
    }
}

/// One mask image repeated across `area`, as a single image and the rect that
/// holds it.
///
/// `ImageMask::repeat` asks for a tiled mask, and nothing downstream can tile:
/// the display-list item carries one image and one rect, and `WebRender`'s
/// `ImageMask` is the same shape. So the tiles are laid out here, at the
/// SOURCE mask's own resolution (`src_w` px per tile, not one screen pixel per
/// tile) - the mask is authored in logical px and applied in device px, so a
/// tile sheet built at logical size would be resampled up and arrive blurred.
///
/// Returns `None` - and the caller then draws the mask once, unrepeated -
/// when the mask's pixels are not reachable on the CPU (a GL texture, an
/// image callback), when a tile is degenerate, or when the sheet would be
/// larger than `MAX_TILED_MASK_PX`: a 1x1 tile over a full-screen element is
/// millions of tiles, and silently allocating that is worse than not
/// repeating.
fn tile_mask(
    mask: &ImageRef,
    tile_rect: LogicalRect,
    area: LogicalRect,
) -> Option<(ImageRef, LogicalRect)> {
    use azul_core::resources::{
        DecodedImage, ImageData, RawImage, RawImageData, RawImageFormat,
    };

    /// The most pixels a generated tile sheet may hold (4096x4096).
    const MAX_TILED_MASK_PX: usize = 4096 * 4096;

    if tile_rect.size.width <= 0.0 || tile_rect.size.height <= 0.0 {
        return None;
    }

    // The tiles start at the mask rect and run to the far edge of the element.
    let span_w = area.origin.x + area.size.width - tile_rect.origin.x;
    let span_h = area.origin.y + area.size.height - tile_rect.origin.y;
    if span_w <= tile_rect.size.width && span_h <= tile_rect.size.height {
        return None; // one tile already covers it
    }
    let cols = (span_w / tile_rect.size.width).ceil().max(1.0) as usize;
    let rows = (span_h / tile_rect.size.height).ceil().max(1.0) as usize;

    let (src, src_w, src_h) = mask_pixels_r8(mask)?;
    let (out_w, out_h) = (src_w.checked_mul(cols)?, src_h.checked_mul(rows)?);
    if out_w.checked_mul(out_h)? > MAX_TILED_MASK_PX {
        return None;
    }

    let mut out = vec![0u8; out_w * out_h];
    for row in 0..rows {
        for y in 0..src_h {
            let dst_y = row * src_h + y;
            for col in 0..cols {
                let dst = dst_y * out_w + col * src_w;
                out[dst..dst + src_w].copy_from_slice(&src[y * src_w..y * src_w + src_w]);
            }
        }
    }

    let image = ImageRef::new_rawimage(RawImage {
        pixels: RawImageData::U8(out.into()),
        width: out_w,
        height: out_h,
        premultiplied_alpha: false,
        data_format: RawImageFormat::R8,
        tag: Vec::new().into(),
    })?;
    let rect = LogicalRect {
        origin: tile_rect.origin,
        size: LogicalSize::new(
            tile_rect.size.width * cols as f32,
            tile_rect.size.height * rows as f32,
        ),
    };
    Some((image, rect))
}

/// A mask image's coverage as one byte per pixel, or `None` when the pixels
/// do not live on the CPU. Mirrors what the CPU rasteriser reads from a mask:
/// R8 verbatim, BGRA8's alpha, and otherwise the first channel.
fn mask_pixels_r8(mask: &ImageRef) -> Option<(Vec<u8>, usize, usize)> {
    use azul_core::resources::{DecodedImage, ImageData, RawImageFormat};

    let DecodedImage::Raw((descriptor, data)) = mask.get_data() else {
        return None;
    };
    let (w, h) = (descriptor.width, descriptor.height);
    if w == 0 || h == 0 {
        return None;
    }
    let ImageData::Raw(bytes) = data else {
        return None;
    };
    let bytes = bytes.as_ref();
    let px = w.checked_mul(h)?;
    let out = match descriptor.format {
        RawImageFormat::R8 if bytes.len() >= px => bytes[..px].to_vec(),
        RawImageFormat::BGRA8 if bytes.len() >= px * 4 => {
            bytes.as_chunks::<4>().0.iter().take(px).map(|c| c[3]).collect()
        }
        _ => {
            let channels = bytes.len().checked_div(px)?;
            if channels == 0 {
                return None;
            }
            (0..px).map(|i| bytes[i * channels]).collect()
        }
    };
    Some((out, w, h))
}

/// Rasterize an `SvgMultiPolygon` clip path into an R8 image mask at the given
/// paint rect size.
///
/// Returns `None` for a rect with no area or a non-finite size.
///
/// Gated on `cpurender`, the feature that owns the `agg-rust` rasteriser this
/// body is written against (`layout/Cargo.toml`: `cpurender = ["dep:agg-rust",
/// ...]`), and the same gate its ONLY caller (`push_image_mask_clip`) already
/// carries. Without `cpurender` a build has no vector rasteriser, so an SVG
/// `clip-path` does not clip - the caller's `#[cfg(not(feature =
/// "cpurender"))]` arm already says so on stderr, once.
#[cfg(feature = "cpurender")]
fn rasterize_svg_clip_to_r8(
    svg_clip: &azul_core::svg::SvgMultiPolygon,
    paint_rect: &LogicalRect,
    view_box: Option<(f32, f32, f32, f32)>,
    even_odd: bool,
) -> Option<ImageRef> {
    use agg_rust::{
        basics::FillingRule, color::Rgba8, pixfmt_rgba::PixfmtRgba32,
        rasterizer_scanline_aa::RasterizerScanlineAa, renderer_base::RendererBase,
        renderer_scanline::render_scanlines_aa_solid, rendering_buffer::RowAccessor,
        scanline_u::ScanlineU8,
    };

    // OVERSAMPLED, for the same reason the stroke mask is: the mask is
    // rasterised here in LOGICAL pixels and applied in DEVICE pixels, so on a
    // HiDPI display it is scaled UP. A 1x mask has no detail to scale, and a
    // circle arrives with a staircase edge no matter how it is resampled.
    // `SvgMaskRaster` holds the size to what can be allocated and uploaded.
    let raster = SvgMaskRaster::over(paint_rect)?;

    // USER SPACE -> MASK PIXELS.
    //
    // With a viewBox the geometry is in the `<svg>`'s own coordinate system
    // and has to be SCALED into the box the element ended up with: an icon
    // drawn at 16 units in a 64px slot must fill the slot, not a sixteenth of
    // it. Without one (a bare clip-path on an ordinary element) the geometry
    // is already in window-logical px, and only the paint rect's origin is
    // subtracted - the behaviour every existing clip mask relies on.
    let (sx, sy, tx, ty) = match view_box {
        Some((min_x, min_y, vb_w, vb_h)) if vb_w > 0.0 && vb_h > 0.0 => (
            paint_rect.size.width * raster.scale_x / vb_w,
            paint_rect.size.height * raster.scale_y / vb_h,
            -min_x,
            -min_y,
        ),
        _ => (
            raster.scale_x,
            raster.scale_y,
            -paint_rect.origin.x,
            -paint_rect.origin.y,
        ),
    };
    let mx = |x: f32| f64::from((x + tx) * sx);
    let my = |y: f32| f64::from((y + ty) * sy);
    // The fill region: every ring closed, as a fill closes it.
    let mut path = crate::cpurender::pixmap::svg_path_to_agg(svg_clip, &mx, &my, true);

    let mut rgba_buf = raster.rgba_scratch()?;
    {
        // SAFETY: `rgba_scratch` holds `height` rows of `stride` bytes, and
        // outlives `ra`.
        let mut ra = unsafe {
            RowAccessor::new_with_buf(
                rgba_buf.as_mut_ptr(),
                raster.width,
                raster.height,
                raster.stride(),
            )
        };
        let pf = PixfmtRgba32::new(&mut ra);
        let mut rb = RendererBase::new(pf);

        let mut ras = RasterizerScanlineAa::new();
        ras.filling_rule(if even_odd {
            FillingRule::EvenOdd
        } else {
            FillingRule::NonZero
        });
        // FLATTENED first. `PathStorage` stores curve3/curve4 as COMMANDS;
        // the rasteriser does not subdivide them, so feeding it the raw
        // storage draws straight lines between the curve endpoints - a circle
        // built from four cubics came out as a four-sided blob. `ConvCurve` is
        // the adaptor that turns those commands into line segments.
        let mut flattened = agg_rust::conv_curve::ConvCurve::new(&mut path);
        crate::cpurender::pixmap::add_path_for_target(
            &mut ras,
            &mut flattened,
            raster.width,
            raster.height,
            None,
        );

        let mut sl = ScanlineU8::new();
        let white = Rgba8 {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        };
        render_scanlines_aa_solid(&mut ras, &mut sl, &mut rb, &white);
    }
    raster.r8_image(&rgba_buf)
}

#[cfg(test)]
mod pagination_text_tests {
    use azul_core::resources::{FontKey, IdNamespace};

    use super::*;
    use crate::font::parsed::ParsedFont;

    /// Loads a system font for testing, retaining source bytes so advances work.
    fn load_test_font() -> Option<ParsedFont> {
        let candidates = [
            "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "C:/Windows/Fonts/arial.ttf",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                let arc = Arc::new(rust_fontconfig::FontBytes::Owned(Arc::from(
                    bytes.as_slice(),
                )));
                if let Some(font) = ParsedFont::from_bytes(&bytes, 0, &mut Vec::new())
                    .map(|f| f.with_source_bytes(arc))
                {
                    return Some(font);
                }
            }
        }
        None
    }

    fn renderer_resources_with(font: ParsedFont) -> RendererResources {
        let mut rr = RendererResources::default();
        let font_ref = crate::parsed_font_to_font_ref(font);
        let key = FontKey::unique(IdNamespace(0));
        let hash = crate::font_ref_to_parsed_font(&font_ref).hash;
        rr.font_hash_map.insert(hash, key);
        rr.currently_registered_fonts
            .insert(key, (font_ref, BTreeMap::default()));
        rr
    }

    /// The pagination header/footer text path must emit real glyph display items
    /// (the audit flagged it as a no-op rendering nothing).
    #[test]
    fn generate_text_display_items_emits_glyphs() {
        let Some(font) = load_test_font() else {
            eprintln!("[skip] no system font available");
            return;
        };
        let expected_hash = font.hash;
        let rr = renderer_resources_with(font);

        let bounds = LogicalRect {
            origin: LogicalPosition { x: 0.0, y: 0.0 },
            size: LogicalSize {
                width: 400.0,
                height: 30.0,
            },
        };
        let items = generate_text_display_items(
            "Page 1 of 3",
            bounds,
            14.0,
            ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            TextAlignment::Center,
            &rr,
        );

        assert_eq!(items.len(), 1, "expected exactly one Text item");
        match &items[0] {
            DisplayListItem::Text {
                glyphs,
                font_hash,
                color,
                ..
            } => {
                assert_eq!(glyphs.len(), "Page 1 of 3".chars().count());
                assert_eq!(
                    font_hash.font_hash, expected_hash,
                    "must use registered font hash"
                );
                assert_ne!(font_hash.font_hash, 0, "hash 0 resolves no font");
                assert_eq!(color.a, 255);
                // Glyph IDs must be real (cmap-resolved), not raw codepoints.
                let p_gid = glyphs[0].index;
                assert_ne!(
                    p_gid, 'P' as u32,
                    "glyph index must be a GID, not a codepoint"
                );
                // Pen must advance: x coordinates strictly increase across the run.
                assert!(glyphs[1].point.x > glyphs[0].point.x, "pen did not advance");
            }
            other => panic!("expected DisplayListItem::Text, got {other:?}"),
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use super::*;

    // ---------------------------------------------------------------------
    // Construction helpers
    // ---------------------------------------------------------------------

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
    }

    fn opaque() -> ColorU {
        ColorU {
            r: 10,
            g: 20,
            b: 30,
            a: 255,
        }
    }

    fn glyph(index: u32, x: f32, y: f32) -> GlyphInstance {
        GlyphInstance {
            index,
            point: LogicalPosition::new(x, y),
            size: LogicalSize::new(8.0, 12.0),
        }
    }

    fn no_widths() -> StyleBorderWidths {
        StyleBorderWidths {
            top: None,
            right: None,
            bottom: None,
            left: None,
        }
    }

    fn all_widths() -> StyleBorderWidths {
        StyleBorderWidths {
            top: Some(CssPropertyValue::Exact(LayoutBorderTopWidth::default())),
            right: Some(CssPropertyValue::Exact(LayoutBorderRightWidth::default())),
            bottom: Some(CssPropertyValue::Exact(LayoutBorderBottomWidth::default())),
            left: Some(CssPropertyValue::Exact(LayoutBorderLeftWidth::default())),
        }
    }

    fn no_colors() -> StyleBorderColors {
        StyleBorderColors {
            top: None,
            right: None,
            bottom: None,
            left: None,
        }
    }

    fn no_styles() -> StyleBorderStyles {
        StyleBorderStyles {
            top: None,
            right: None,
            bottom: None,
            left: None,
        }
    }

    /// Every side `Some(none)` — the default style, and what the compact
    /// cache answers for an unset border.
    fn all_styles() -> StyleBorderStyles {
        StyleBorderStyles {
            top: Some(CssPropertyValue::Exact(StyleBorderTopStyle::default())),
            right: Some(CssPropertyValue::Exact(StyleBorderRightStyle::default())),
            bottom: Some(CssPropertyValue::Exact(StyleBorderBottomStyle::default())),
            left: Some(CssPropertyValue::Exact(StyleBorderLeftStyle::default())),
        }
    }

    fn all_solid_styles() -> StyleBorderStyles {
        StyleBorderStyles {
            top: Some(CssPropertyValue::Exact(StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            })),
            right: Some(CssPropertyValue::Exact(StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            })),
            bottom: Some(CssPropertyValue::Exact(StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            })),
            left: Some(CssPropertyValue::Exact(StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            })),
        }
    }

    /// Every side `Some(0px)` — what the compact cache answers for an unset
    /// border width.
    fn zero_widths() -> StyleBorderWidths {
        StyleBorderWidths {
            top: Some(CssPropertyValue::Exact(LayoutBorderTopWidth {
                inner: PixelValue::px(0.0),
            })),
            right: Some(CssPropertyValue::Exact(LayoutBorderRightWidth {
                inner: PixelValue::px(0.0),
            })),
            bottom: Some(CssPropertyValue::Exact(LayoutBorderBottomWidth {
                inner: PixelValue::px(0.0),
            })),
            left: Some(CssPropertyValue::Exact(LayoutBorderLeftWidth {
                inner: PixelValue::px(0.0),
            })),
        }
    }

    fn zero_style_radius() -> StyleBorderRadius {
        StyleBorderRadius {
            top_left: PixelValue::zero(),
            top_right: PixelValue::zero(),
            bottom_left: PixelValue::zero(),
            bottom_right: PixelValue::zero(),
        }
    }

    fn test_image() -> ImageRef {
        ImageRef::null_image(
            4,
            4,
            azul_core::resources::RawImageFormat::RGBA8,
            Vec::new(),
        )
    }

    fn text_item(
        src: Option<usize>,
        clip: LogicalRect,
        glyphs: Vec<GlyphInstance>,
    ) -> DisplayListItem {
        DisplayListItem::Text {
            glyphs,
            font_hash: FontHash::from_hash(7),
            font_size_px: 16.0,
            color: opaque(),
            clip_rect: clip.into(),
            line_box: clip.into(),
            source_node_index: src,
        }
    }

    fn list_of(items: Vec<DisplayListItem>) -> DisplayList {
        let node_mapping = vec![None; items.len()];
        DisplayList {
            items,
            node_mapping,
            ..DisplayList::default()
        }
    }

    #[cfg(feature = "text_layout")]
    fn positioned(line_index: usize, x: f32, y: f32, w: f32, h: f32) -> PositionedItem {
        PositionedItem {
            item: ShapedItem::Tab {
                source: azul_core::selection::ContentIndex {
                    run_index: 0,
                    item_index: 0,
                },
                bounds: text3::cache::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: w,
                    height: h,
                },
            },
            position: text3::cache::Point { x, y },
            line_index,
        }
    }

    // ---------------------------------------------------------------------
    // WindowLogicalRect / BorderBoxRect / ContentBoxRect
    // ---------------------------------------------------------------------

    #[test]
    fn window_logical_rect_accessors_roundtrip() {
        let origin = LogicalPosition::new(-3.5, 12.25);
        let size = LogicalSize::new(100.0, 40.0);
        let w = WindowLogicalRect::new(origin, size);

        assert_eq!(w.origin(), origin);
        assert_eq!(w.size(), size);
        assert_eq!(*w.inner(), LogicalRect::new(origin, size));
        assert_eq!(w.into_inner(), LogicalRect::new(origin, size));
        // From/Into must be the identity on the wrapped rect.
        assert_eq!(WindowLogicalRect::from(w.into_inner()), w);
        assert_eq!(LogicalRect::from(w), w.into_inner());
    }

    #[test]
    fn window_logical_rect_zero_is_neutral() {
        let z = WindowLogicalRect::zero();
        assert_eq!(z, WindowLogicalRect::default());
        assert_eq!(z.origin(), LogicalPosition::zero());
        assert_eq!(z.size(), LogicalSize::zero());
        assert_eq!(z.into_inner(), LogicalRect::zero());
    }

    #[test]
    fn window_logical_rect_extreme_values_do_not_panic() {
        for (x, y, w, h) in [
            (f32::MAX, f32::MAX, f32::MAX, f32::MAX),
            (f32::MIN, f32::MIN, 0.0, 0.0),
            (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, 0.0),
            (f32::NAN, f32::NAN, f32::NAN, f32::NAN),
        ] {
            let r = WindowLogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h));
            // Accessors must round-trip the raw bits regardless of how odd they are.
            assert_eq!(r.origin().x.to_bits(), x.to_bits());
            assert_eq!(r.size().height.to_bits(), h.to_bits());
            let _ = format!("{r:?}");
        }
    }

    #[test]
    fn border_box_to_content_box_subtracts_padding_and_border() {
        let bb = BorderBoxRect(rect(10.0, 20.0, 100.0, 50.0));
        let padding = crate::solver3::geometry::EdgeSizes {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0,
        };
        let border = crate::solver3::geometry::EdgeSizes {
            top: 5.0,
            right: 6.0,
            bottom: 7.0,
            left: 8.0,
        };

        let cb = bb.to_content_box(&padding, &border);
        assert_eq!(cb.rect(), rect(22.0, 26.0, 80.0, 34.0));
        assert_eq!(
            bb.rect(),
            rect(10.0, 20.0, 100.0, 50.0),
            "receiver copy is unchanged"
        );
    }

    #[test]
    fn border_box_to_content_box_zero_edges_is_identity() {
        let bb = BorderBoxRect(rect(1.0, 2.0, 3.0, 4.0));
        let zero = crate::solver3::geometry::EdgeSizes::default();
        assert_eq!(bb.to_content_box(&zero, &zero).rect(), bb.rect());
    }

    #[test]
    fn border_box_to_content_box_overinset_yields_negative_size_not_a_panic() {
        // padding + border exceed the box: the result is a NEGATIVE content box.
        // Nothing clamps it, so downstream code must tolerate it. Pin that here so
        // a future clamp is a deliberate, visible change.
        let bb = BorderBoxRect(rect(0.0, 0.0, 10.0, 10.0));
        let big = crate::solver3::geometry::EdgeSizes {
            top: 50.0,
            right: 50.0,
            bottom: 50.0,
            left: 50.0,
        };
        let cb = bb.to_content_box(&big, &big);
        assert!(cb.rect().size.width < 0.0);
        assert!(cb.rect().size.height < 0.0);
    }

    #[test]
    fn border_box_to_content_box_nan_and_inf_do_not_panic() {
        let bb = BorderBoxRect(rect(0.0, 0.0, f32::MAX, f32::MAX));
        let nan = crate::solver3::geometry::EdgeSizes {
            top: f32::NAN,
            right: f32::NAN,
            bottom: f32::NAN,
            left: f32::NAN,
        };
        let inf = crate::solver3::geometry::EdgeSizes {
            top: f32::INFINITY,
            right: f32::INFINITY,
            bottom: f32::INFINITY,
            left: f32::INFINITY,
        };
        assert!(bb.to_content_box(&nan, &nan).rect().size.width.is_nan());
        // MAX - inf - inf ... = -inf (defined, not a trap)
        assert!(bb
            .to_content_box(&inf, &inf)
            .rect()
            .size
            .width
            .is_infinite());
    }

    #[test]
    fn content_box_rect_getter_returns_wrapped_rect() {
        let r = rect(-1.0, -2.0, 0.0, 0.0);
        assert_eq!(ContentBoxRect(r).rect(), r);
        assert_eq!(
            ContentBoxRect(LogicalRect::zero()).rect(),
            LogicalRect::zero()
        );
    }

    // ---------------------------------------------------------------------
    // BorderRadius::is_zero
    // ---------------------------------------------------------------------

    #[test]
    fn border_radius_is_zero_basic() {
        assert!(BorderRadius::default().is_zero());
        assert!(!BorderRadius {
            top_left: 1.0,
            ..BorderRadius::default()
        }
        .is_zero());
        assert!(!BorderRadius {
            bottom_right: 0.001,
            ..BorderRadius::default()
        }
        .is_zero());
    }

    #[test]
    fn border_radius_is_zero_edge_floats() {
        // -0.0 == 0.0 in IEEE-754, so a negative zero radius still counts as zero.
        assert!(BorderRadius {
            top_left: -0.0,
            top_right: -0.0,
            bottom_left: -0.0,
            bottom_right: -0.0
        }
        .is_zero());
        // NaN != 0.0, so a NaN radius is (conservatively) *not* zero — no panic.
        assert!(!BorderRadius {
            top_left: f32::NAN,
            ..BorderRadius::default()
        }
        .is_zero());
        assert!(!BorderRadius {
            top_right: f32::INFINITY,
            ..BorderRadius::default()
        }
        .is_zero());
        // A negative radius is not zero either.
        assert!(!BorderRadius {
            bottom_left: -5.0,
            ..BorderRadius::default()
        }
        .is_zero());
    }

    // ---------------------------------------------------------------------
    // DisplayListItem predicates / getters
    // ---------------------------------------------------------------------

    #[test]
    fn is_state_management_true_for_push_pop_only() {
        let state = [
            DisplayListItem::PushClip {
                bounds: rect(0.0, 0.0, 1.0, 1.0).into(),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::PopClip,
            DisplayListItem::PopImageMaskClip,
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopStackingContext,
            DisplayListItem::PopReferenceFrame,
            DisplayListItem::PopFilter,
            DisplayListItem::PopBackdropFilter,
            DisplayListItem::PopOpacity,
            DisplayListItem::PopTextShadow,
            DisplayListItem::PushStackingContext {
                z_index: 0,
                bounds: WindowLogicalRect::zero(),
            },
            DisplayListItem::PushOpacity {
                bounds: WindowLogicalRect::zero(),
                opacity: 0.5,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            DisplayListItem::PushTextShadow {
                shadow: StyleBoxShadow::default(),
            },
        ];
        for item in &state {
            assert!(
                item.is_state_management(),
                "{item:?} must be state management"
            );
        }

        let drawing = [
            DisplayListItem::Rect {
                bounds: WindowLogicalRect::zero(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::CursorRect {
                bounds: WindowLogicalRect::zero(),
                color: opaque(),
            },
            // HitTestArea paints nothing but is NOT a stack command — it must not be forced
            // through.
            DisplayListItem::HitTestArea {
                bounds: WindowLogicalRect::zero(),
                tag: (0, TAG_TYPE_DOM_NODE),
            },
            text_item(None, LogicalRect::zero(), Vec::new()),
        ];
        for item in &drawing {
            assert!(
                !item.is_state_management(),
                "{item:?} must NOT be state management"
            );
        }
    }

    #[test]
    fn bounds_reports_none_only_for_pop_and_text_shadow() {
        let r = rect(1.0, 2.0, 3.0, 4.0);
        assert_eq!(
            DisplayListItem::Rect {
                bounds: r.into(),
                color: opaque(),
                border_radius: BorderRadius::default()
            }
            .bounds(),
            Some(r)
        );
        // Text reports its CLIP rect as its bounds, not a glyph hull.
        assert_eq!(
            text_item(Some(0), r, vec![glyph(1, 999.0, 999.0)]).bounds(),
            Some(r)
        );
        assert_eq!(
            DisplayListItem::PushScrollFrame {
                clip_bounds: r.into(),
                content_size: LogicalSize::new(9.0, 9.0),
                scroll_id: 3,
            }
            .bounds(),
            Some(r)
        );
        assert_eq!(DisplayListItem::PopClip.bounds(), None);
        assert_eq!(DisplayListItem::PopOpacity.bounds(), None);
        assert_eq!(
            DisplayListItem::PushTextShadow {
                shadow: StyleBoxShadow::default()
            }
            .bounds(),
            None,
            "a text shadow has no bounds of its own"
        );
    }

    #[test]
    fn bounds_on_degenerate_rects_does_not_panic() {
        for r in [
            LogicalRect::zero(),
            rect(f32::NAN, f32::NAN, f32::NAN, f32::NAN),
            rect(f32::MIN, f32::MIN, f32::MAX, f32::MAX),
            rect(0.0, 0.0, -10.0, -10.0),
        ] {
            let item = DisplayListItem::Rect {
                bounds: r.into(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            };
            assert!(item.bounds().is_some());
            assert!(item.visual_bounds().is_some());
        }
    }

    #[test]
    fn visual_bounds_matches_bounds_for_non_shadow_items() {
        let r = rect(5.0, 6.0, 7.0, 8.0);
        let item = DisplayListItem::Rect {
            bounds: r.into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        assert_eq!(item.visual_bounds(), item.bounds());
        assert_eq!(DisplayListItem::PopClip.visual_bounds(), None);
    }

    #[test]
    fn visual_bounds_expands_box_shadow_by_offset_blur_and_spread() {
        use azul_css::props::basic::pixel::PixelValueNoPercent;
        let shadow = StyleBoxShadow {
            offset_x: PixelValueNoPercent {
                inner: PixelValue::const_px(2),
            },
            offset_y: PixelValueNoPercent {
                inner: PixelValue::const_px(3),
            },
            blur_radius: PixelValueNoPercent {
                inner: PixelValue::const_px(4),
            },
            spread_radius: PixelValueNoPercent {
                inner: PixelValue::const_px(5),
            },
            clip_mode: BoxShadowClipMode::default(),
            color: ColorU::BLACK,
        };
        let item = DisplayListItem::BoxShadow {
            bounds: rect(100.0, 100.0, 50.0, 50.0).into(),
            shadow,
            border_radius: BorderRadius::default(),
        };
        // expand = |2| + |3| + |4| + |5| = 14, applied on every side.
        let vb = item.visual_bounds().expect("box shadow has visual bounds");
        assert_eq!(vb, rect(86.0, 86.0, 78.0, 78.0));
        // The visual bounds must strictly contain the paint bounds.
        let b = item.bounds().unwrap();
        assert!(vb.origin.x < b.origin.x && vb.size.width > b.size.width);
    }

    #[test]
    fn visual_bounds_box_shadow_with_negative_offsets_uses_absolute_values() {
        use azul_css::props::basic::pixel::PixelValueNoPercent;
        let shadow = StyleBoxShadow {
            offset_x: PixelValueNoPercent {
                inner: PixelValue::const_px(-10),
            },
            offset_y: PixelValueNoPercent {
                inner: PixelValue::const_px(-10),
            },
            blur_radius: PixelValueNoPercent {
                inner: PixelValue::const_px(0),
            },
            spread_radius: PixelValueNoPercent {
                inner: PixelValue::const_px(0),
            },
            clip_mode: BoxShadowClipMode::default(),
            color: ColorU::BLACK,
        };
        let item = DisplayListItem::BoxShadow {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            shadow,
            border_radius: BorderRadius::default(),
        };
        // .abs() is applied, so the shadow expands symmetrically by 20 in each direction.
        assert_eq!(
            item.visual_bounds().unwrap(),
            rect(-20.0, -20.0, 50.0, 50.0)
        );
    }

    // ---------------------------------------------------------------------
    // DisplayListItem::is_visually_equal
    // ---------------------------------------------------------------------

    #[test]
    fn is_visually_equal_reflexive_and_discriminant_guarded() {
        let a = DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        assert!(a.is_visually_equal(&a));
        assert!(
            !a.is_visually_equal(&DisplayListItem::PopClip),
            "different variants are never equal"
        );
        assert!(!DisplayListItem::PopClip.is_visually_equal(&a));
    }

    #[test]
    fn is_visually_equal_detects_field_changes() {
        let base = DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        let moved = DisplayListItem::Rect {
            bounds: rect(1.0, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        let recolored = DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            color: ColorU {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
            border_radius: BorderRadius::default(),
        };
        let rounded = DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius {
                top_left: 4.0,
                ..BorderRadius::default()
            },
        };
        assert!(!base.is_visually_equal(&moved));
        assert!(!base.is_visually_equal(&recolored));
        assert!(!base.is_visually_equal(&rounded));
    }

    #[test]
    fn is_visually_equal_pops_are_always_equal() {
        for (a, b) in [
            (DisplayListItem::PopClip, DisplayListItem::PopClip),
            (
                DisplayListItem::PopScrollFrame,
                DisplayListItem::PopScrollFrame,
            ),
            (DisplayListItem::PopOpacity, DisplayListItem::PopOpacity),
            (
                DisplayListItem::PopTextShadow,
                DisplayListItem::PopTextShadow,
            ),
        ] {
            assert!(a.is_visually_equal(&b));
        }
        assert!(!DisplayListItem::PopClip.is_visually_equal(&DisplayListItem::PopOpacity));
    }

    #[test]
    fn is_visually_equal_hit_test_areas_never_damage() {
        // Documented: hit-test areas paint no pixels, so ANY two are visually equal
        // (regression guard for issue #12 — a moved hit region must not force a repaint).
        let a = DisplayListItem::HitTestArea {
            bounds: rect(0.0, 0.0, 1.0, 1.0).into(),
            tag: (1, TAG_TYPE_DOM_NODE),
        };
        let b = DisplayListItem::HitTestArea {
            bounds: rect(500.0, 900.0, 7.0, 7.0).into(),
            tag: (99, TAG_TYPE_CURSOR),
        };
        assert!(a.is_visually_equal(&b));
    }

    #[test]
    fn is_visually_equal_text_layout_uses_arc_pointer_identity() {
        let shared: Arc<dyn std::any::Any + Send + Sync> = Arc::new(42u32);
        let other: Arc<dyn std::any::Any + Send + Sync> = Arc::new(42u32);
        let make = |layout: Arc<dyn std::any::Any + Send + Sync>| DisplayListItem::TextLayout {
            layout,
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            font_hash: FontHash::from_hash(1),
            font_size_px: 16.0,
            color: opaque(),
        };
        assert!(
            make(shared.clone()).is_visually_equal(&make(shared)),
            "same Arc => reuse => no damage"
        );
        assert!(
            !make(Arc::new(42u32)).is_visually_equal(&make(other)),
            "distinct allocations => conservatively different"
        );
    }

    #[test]
    fn is_visually_equal_image_uses_pointer_identity_not_content() {
        let img = test_image();
        let a = DisplayListItem::Image {
            bounds: rect(0.0, 0.0, 4.0, 4.0).into(),
            image: img.clone(),
            border_radius: BorderRadius::default(),
        };
        let same_alloc = DisplayListItem::Image {
            bounds: rect(0.0, 0.0, 4.0, 4.0).into(),
            image: img,
            border_radius: BorderRadius::default(),
        };
        assert!(a.is_visually_equal(&same_alloc));

        // A byte-identical but separately allocated image is conservatively "different".
        let b = DisplayListItem::Image {
            bounds: rect(0.0, 0.0, 4.0, 4.0).into(),
            image: test_image(),
            border_radius: BorderRadius::default(),
        };
        assert!(!a.is_visually_equal(&b));
    }

    #[test]
    fn is_visually_equal_text_compares_glyph_ids_and_positions() {
        let clip = rect(0.0, 0.0, 100.0, 20.0);
        let a = text_item(
            Some(1),
            clip,
            vec![glyph(5, 0.0, 10.0), glyph(6, 8.0, 10.0)],
        );
        let same = text_item(
            Some(999),
            clip,
            vec![glyph(5, 0.0, 10.0), glyph(6, 8.0, 10.0)],
        );
        let diff_gid = text_item(
            Some(1),
            clip,
            vec![glyph(5, 0.0, 10.0), glyph(7, 8.0, 10.0)],
        );
        let diff_pos = text_item(
            Some(1),
            clip,
            vec![glyph(5, 0.0, 10.0), glyph(6, 9.0, 10.0)],
        );
        let shorter = text_item(Some(1), clip, vec![glyph(5, 0.0, 10.0)]);
        let empty = text_item(Some(1), clip, Vec::new());

        assert!(
            a.is_visually_equal(&same),
            "source_node_index is not a visual property"
        );
        assert!(!a.is_visually_equal(&diff_gid));
        assert!(!a.is_visually_equal(&diff_pos));
        assert!(
            !a.is_visually_equal(&shorter),
            "glyph count mismatch => different"
        );
        assert!(!a.is_visually_equal(&empty));
        assert!(
            empty.is_visually_equal(&empty),
            "empty glyph runs are equal to each other"
        );
    }

    #[test]
    fn is_visually_equal_nan_thickness_is_conservatively_unequal() {
        // Raw f32 `==` on thickness: NaN != NaN, so even a self-comparison of a NaN
        // thickness reports "changed". That is the SAFE direction (forces a repaint),
        // and it must not panic.
        let a = DisplayListItem::Underline {
            bounds: rect(0.0, 0.0, 10.0, 1.0).into(),
            color: opaque(),
            thickness: f32::NAN,
        };
        assert!(!a.is_visually_equal(&a));
    }

    #[test]
    fn is_visually_equal_bounds_are_quantized_to_a_thousandth_of_a_pixel() {
        // LogicalRect equality is fixed-point (1/1000 px). Sub-quantum jitter is
        // deliberately treated as "no visual change" so float noise cannot damage.
        let a = DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        let jittered = DisplayListItem::Rect {
            bounds: rect(0.000_01, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        assert!(a.is_visually_equal(&jittered));

        // A whole-pixel move is above the quantum and *is* reported.
        let moved = DisplayListItem::Rect {
            bounds: rect(1.0, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        assert!(!a.is_visually_equal(&moved));
    }

    // ---------------------------------------------------------------------
    // DisplayListBuilder
    // ---------------------------------------------------------------------

    #[test]
    fn builder_new_is_empty_and_matches_with_debug_false() {
        let b = DisplayListBuilder::new();
        assert!(b.items.is_empty());
        assert!(b.node_mapping.is_empty());
        assert!(!b.debug_enabled);
        assert!(b.forced_page_breaks.is_empty());
        assert!(b.fixed_position_item_ranges.is_empty());
        assert!(b.fixed_position_start.is_none());

        let dl = DisplayListBuilder::new().build();
        assert!(dl.items.is_empty());
        assert!(dl.node_mapping.is_empty());
    }

    #[test]
    fn builder_with_debug_toggles_message_collection() {
        let mut off = DisplayListBuilder::with_debug(false);
        off.debug_log("dropped".to_string());
        assert!(off.debug_messages.is_empty());

        let mut on = DisplayListBuilder::with_debug(true);
        on.debug_log(String::new());
        on.debug_log("x".repeat(100_000)); // huge message must not panic
        on.debug_log("🦀 unicode \u{0}\u{FFFD} nul".to_string());
        assert_eq!(on.debug_messages.len(), 3);
    }

    #[test]
    fn builder_push_item_keeps_node_mapping_in_lockstep() {
        let mut b = DisplayListBuilder::new();
        b.set_current_node(Some(NodeId::new(4)));
        b.push_rect(rect(0.0, 0.0, 1.0, 1.0), opaque(), BorderRadius::default());
        b.set_current_node(None);
        b.pop_clip();

        let dl = b.build();
        assert_eq!(dl.items.len(), 2);
        assert_eq!(
            dl.items.len(),
            dl.node_mapping.len(),
            "node_mapping must parallel items"
        );
        assert_eq!(dl.node_mapping[0], Some(NodeId::new(4)));
        assert_eq!(dl.node_mapping[1], None);
    }

    #[test]
    fn builder_skips_fully_transparent_fills() {
        let mut b = DisplayListBuilder::new();
        b.push_rect(
            rect(0.0, 0.0, 10.0, 10.0),
            ColorU::TRANSPARENT,
            BorderRadius::default(),
        );
        b.push_selection_rect(
            rect(0.0, 0.0, 10.0, 10.0),
            ColorU::TRANSPARENT,
            BorderRadius::default(),
        );
        b.push_scrollbar(
            rect(0.0, 0.0, 10.0, 10.0),
            ColorU::TRANSPARENT,
            ScrollbarOrientation::Vertical,
            None,
            None,
        );
        assert!(
            b.items.is_empty(),
            "alpha == 0 with no opacity key paints nothing"
        );

        // An opacity key means the alpha is animated on the GPU — it must still be pushed.
        b.push_scrollbar(
            rect(0.0, 0.0, 10.0, 10.0),
            ColorU::TRANSPARENT,
            ScrollbarOrientation::Vertical,
            Some(OpacityKey::unique()),
            None,
        );
        assert_eq!(b.items.len(), 1);
    }

    #[test]
    fn builder_cursor_rect_is_emitted_even_when_invisible() {
        // Blink-off carets MUST still emit an item so the item count stays stable
        // across blink phases (otherwise damage falls back to a full-window repaint).
        let mut b = DisplayListBuilder::new();
        b.push_cursor_rect(rect(0.0, 0.0, 1.0, 16.0), ColorU::TRANSPARENT, ColorU::TRANSPARENT);
        assert_eq!(b.items.len(), 1);
        assert!(matches!(b.items[0], DisplayListItem::CursorRect { .. }));
    }

    #[test]
    fn builder_text_decorations_require_positive_thickness_and_alpha() {
        let bounds = rect(0.0, 0.0, 10.0, 2.0);
        for thickness in [0.0, -1.0, f32::NAN, f32::NEG_INFINITY] {
            let mut b = DisplayListBuilder::new();
            b.push_underline(bounds, opaque(), thickness);
            b.push_strikethrough(bounds, opaque(), thickness);
            b.push_overline(bounds, opaque(), thickness);
            assert!(b.items.is_empty(), "thickness {thickness} must not paint");
        }

        // +inf is > 0.0, so it *is* pushed (defined, no panic).
        let mut b = DisplayListBuilder::new();
        b.push_underline(bounds, opaque(), f32::INFINITY);
        assert_eq!(b.items.len(), 1);

        // Transparent decorations are skipped regardless of thickness.
        let mut b = DisplayListBuilder::new();
        b.push_overline(bounds, ColorU::TRANSPARENT, 3.0);
        assert!(b.items.is_empty());
    }

    #[test]
    fn builder_text_run_skips_empty_glyphs_and_transparent_color() {
        let clip = rect(0.0, 0.0, 100.0, 20.0);
        let mut b = DisplayListBuilder::new();
        b.push_text_run(
            Vec::new(),
            FontHash::invalid(),
            16.0,
            opaque(),
            clip,
            clip,
            Some(0),
            None,
        );
        b.push_text_run(
            vec![glyph(1, 0.0, 0.0)],
            FontHash::invalid(),
            16.0,
            ColorU::TRANSPARENT,
            clip,
            clip,
            Some(0),
            None,
        );
        assert!(b.items.is_empty());

        // NaN / huge font sizes are pass-through values, not a panic.
        b.push_text_run(
            vec![glyph(1, 0.0, 0.0)],
            FontHash::invalid(),
            f32::NAN,
            opaque(),
            clip,
            clip,
            None,
            None,
        );
        b.push_text_run(
            vec![glyph(2, 0.0, 0.0)],
            FontHash::invalid(),
            f32::MAX,
            opaque(),
            clip,
            clip,
            None,
            None,
        );
        assert_eq!(b.items.len(), 2);
    }

    #[test]
    fn builder_border_requires_a_positive_width_and_a_drawing_style() {
        let bounds = rect(0.0, 0.0, 10.0, 10.0);

        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            no_widths(),
            no_colors(),
            no_styles(),
            zero_style_radius(),
        );
        assert!(
            b.items.is_empty(),
            "no widths + no styles => nothing to draw"
        );

        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            all_widths(),
            no_colors(),
            no_styles(),
            zero_style_radius(),
        );
        assert!(b.items.is_empty(), "width without style => nothing to draw");

        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            no_widths(),
            no_colors(),
            all_solid_styles(),
            zero_style_radius(),
        );
        assert!(b.items.is_empty(), "style without width => nothing to draw");

        // THE CLASS: the compact cache's answer for an UNSET border — every
        // side `Some(0px)` with style `Some(none)` — must not become an item,
        // or every normal-state node carries a phantom Border that its
        // hovered/focused self (slow path: `None`) does not.
        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            zero_widths(),
            no_colors(),
            all_styles(),
            zero_style_radius(),
        );
        assert!(
            b.items.is_empty(),
            "0px + style none (the unset encoding) => nothing to draw"
        );

        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            all_widths(),
            no_colors(),
            all_styles(),
            zero_style_radius(),
        );
        assert!(
            b.items.is_empty(),
            "3px + style none paints nothing (CSS: none zeroes the width)"
        );

        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            zero_widths(),
            no_colors(),
            all_solid_styles(),
            zero_style_radius(),
        );
        assert!(b.items.is_empty(), "0px solid => nothing to draw");

        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            all_widths(),
            no_colors(),
            all_solid_styles(),
            zero_style_radius(),
        );
        assert_eq!(b.items.len(), 1, "3px solid paints");

        // One painting side is enough.
        let mut one_side = zero_widths();
        one_side.left = Some(CssPropertyValue::Exact(LayoutBorderLeftWidth {
            inner: PixelValue::px(1.0),
        }));
        let mut b = DisplayListBuilder::new();
        b.push_border(
            bounds,
            one_side,
            no_colors(),
            all_solid_styles(),
            zero_style_radius(),
        );
        assert_eq!(b.items.len(), 1, "a single 1px solid side paints");
    }

    #[test]
    fn builder_forced_page_breaks_are_deduped_and_sorted() {
        let mut b = DisplayListBuilder::new();
        b.add_forced_page_break(300.0, None);
        b.add_forced_page_break(100.0, None);
        b.add_forced_page_break(300.0, None); // exact duplicate
        b.add_forced_page_break(200.0, None);
        b.add_forced_page_break(0.0, None);
        b.add_forced_page_break(-50.0, None); // negative is accepted verbatim
        b.add_forced_page_break(f32::INFINITY, None);
        b.add_forced_page_break(f32::NEG_INFINITY, None);
        assert_eq!(
            b.forced_page_breaks
                .iter()
                .map(|fb| fb.y)
                .collect::<Vec<_>>(),
            vec![
                f32::NEG_INFINITY,
                -50.0,
                0.0,
                100.0,
                200.0,
                300.0,
                f32::INFINITY
            ]
        );
    }

    #[test]
    fn builder_forced_page_break_nan_is_never_deduped() {
        // `contains(&NaN)` is always false (NaN != NaN), so NaN breaks are NOT deduped —
        // repeated calls accumulate. The sort uses partial_cmp().unwrap_or(Equal), so it
        // survives the non-total order rather than panicking on an `unwrap`.
        let mut b = DisplayListBuilder::new();
        b.add_forced_page_break(f32::NAN, None);
        b.add_forced_page_break(f32::NAN, None);
        b.add_forced_page_break(100.0, None);
        assert_eq!(
            b.forced_page_breaks.len(),
            3,
            "a NaN break is never deduped"
        );
        assert_eq!(
            b.forced_page_breaks.iter().filter(|v| v.y.is_nan()).count(),
            2
        );
    }

    #[test]
    fn builder_fixed_position_ranges_need_a_begin_and_at_least_one_item() {
        // end without begin: no-op, no panic.
        let mut b = DisplayListBuilder::new();
        b.end_fixed_position_element();
        assert!(b.fixed_position_item_ranges.is_empty());

        // begin + end with zero items in between: nothing recorded (end > start is false).
        let mut b = DisplayListBuilder::new();
        b.begin_fixed_position_element();
        b.end_fixed_position_element();
        assert!(b.fixed_position_item_ranges.is_empty());

        // begin + items + end: the half-open [start, end) range is recorded.
        let mut b = DisplayListBuilder::new();
        b.pop_clip(); // one pre-existing item at index 0
        b.begin_fixed_position_element();
        b.push_rect(rect(0.0, 0.0, 1.0, 1.0), opaque(), BorderRadius::default());
        b.push_rect(rect(0.0, 0.0, 2.0, 2.0), opaque(), BorderRadius::default());
        b.end_fixed_position_element();
        assert_eq!(b.fixed_position_item_ranges, vec![(1, 3)]);

        // A second end() without a matching begin() must not re-record.
        b.end_fixed_position_element();
        assert_eq!(b.fixed_position_item_ranges.len(), 1);
    }

    #[test]
    fn builder_build_with_debug_transfers_messages() {
        let mut b = DisplayListBuilder::with_debug(true);
        b.debug_log("hello".to_string());
        b.push_rect(rect(0.0, 0.0, 1.0, 1.0), opaque(), BorderRadius::default());

        let mut sink = Some(vec![LayoutDebugMessage::info("pre-existing".to_string())]);
        let dl = b.build_with_debug(&mut sink);
        let msgs = sink.expect("sink stays Some");
        assert_eq!(msgs.len(), 2, "messages are appended, not replaced");
        assert_eq!(dl.items.len(), 1);

        // A None sink must swallow the messages rather than panic.
        let mut b = DisplayListBuilder::with_debug(true);
        b.debug_log("dropped".to_string());
        let mut none_sink: Option<Vec<LayoutDebugMessage>> = None;
        let dl = b.build_with_debug(&mut none_sink);
        assert!(none_sink.is_none());
        assert!(dl.items.is_empty());
    }

    #[test]
    fn a_virtual_views_place_in_the_list_is_its_hosts() {
        // The placeholder is pushed after the host's descendants painted; it
        // inherited the last one's attribution, so hit testing ranked the
        // host by a later item and put it over its own page.
        let mut b = DisplayListBuilder::new();
        b.current_node = Some(NodeId::new(5));
        b.current_layout = Some((5, EmitPhase::Content));
        b.push_virtual_view_placeholder(NodeId::new(2), 2, LogicalRect::zero(), LogicalRect::zero());
        let list = b.build();
        assert_eq!(list.node_mapping.last(), Some(&Some(NodeId::new(2))), "the host's node");
        assert_eq!(
            list.layout_node_mapping.last(),
            Some(&Some((2, EmitPhase::Content))),
            "the host's layout node"
        );
    }

    #[test]
    fn builder_stack_pushes_accept_extreme_arguments() {
        let mut b = DisplayListBuilder::new();
        // i32 extremes for z-index, degenerate bounds, and an all-NaN clip.
        b.push_stacking_context(i32::MIN, rect(f32::NAN, f32::NAN, f32::NAN, f32::NAN));
        b.push_stacking_context(i32::MAX, rect(0.0, 0.0, -1.0, -1.0));
        b.pop_stacking_context();
        b.push_clip(
            rect(f32::MIN, f32::MIN, f32::MAX, f32::MAX),
            BorderRadius {
                top_left: f32::INFINITY,
                ..BorderRadius::default()
            },
        );
        b.pop_clip();
        b.push_scroll_frame(
            LogicalRect::zero(),
            LogicalSize::new(f32::MAX, f32::MAX),
            u64::MAX,
        );
        b.pop_scroll_frame();
        b.push_image_mask_clip(
            LogicalRect::zero(),
            Some(test_image()),
            rect(0.0, 0.0, -5.0, -5.0),
            None,
        );
        b.pop_image_mask_clip();
        b.push_reference_frame(
            TransformKey::unique(),
            ComputedTransform3D::IDENTITY,
            LogicalRect::zero(),
            None,
        );
        b.pop_reference_frame();
        b.push_virtual_view_placeholder(NodeId::ZERO, 0, LogicalRect::zero(), LogicalRect::zero());
        b.push_hit_test_area(rect(0.0, 0.0, 1.0, 1.0), (u64::MAX, TAG_TYPE_CURSOR));
        b.push_image(LogicalRect::zero(), test_image(), BorderRadius::default());
        b.push_linear_gradient(
            LogicalRect::zero(),
            LinearGradient::default(),
            BorderRadius::default(),
        );
        b.push_radial_gradient(
            LogicalRect::zero(),
            RadialGradient::default(),
            BorderRadius::default(),
        );
        b.push_conic_gradient(
            LogicalRect::zero(),
            ConicGradient::default(),
            BorderRadius::default(),
        );

        let dl = b.build();
        // 17 until push_item started dropping items at the unassigned-position
        // sentinel. Two pushes above use NaN / f32::MIN ORIGINS — the NaN
        // stacking context and the f32::MIN clip — and those are exactly what
        // the drop exists to remove, so they no longer reach the list. The
        // point of this test is that extreme arguments do not PANIC and do not
        // desync the node mapping; both still hold.
        assert_eq!(
            dl.items.len(),
            15,
            "expected the NaN-origin stacking context and the f32::MIN-origin clip to be dropped \
             as unassigned positions; everything else is real geometry and must survive"
        );
        assert_eq!(dl.items.len(), dl.node_mapping.len());
        // The mapping must stay in lockstep — dropping an item without dropping
        // its node entry would misattribute every later item to the wrong node.
        assert!(
            !dl.items.is_empty(),
            "the drop must not swallow well-formed items"
        );
    }

    // ---------------------------------------------------------------------
    // Free geometry helpers: rect_intersects / clip_rect_bounds / offset_rect_y
    // ---------------------------------------------------------------------

    #[test]
    fn rect_intersects_uses_a_half_open_page_interval() {
        let page = (100.0f32, 200.0f32);
        // Fully inside.
        assert!(rect_intersects(
            &rect(0.0, 120.0, 10.0, 10.0),
            page.0,
            page.1
        ));
        // Straddling both edges.
        assert!(rect_intersects(
            &rect(0.0, 50.0, 10.0, 300.0),
            page.0,
            page.1
        ));
        // Entirely above / below.
        assert!(!rect_intersects(
            &rect(0.0, 0.0, 10.0, 10.0),
            page.0,
            page.1
        ));
        assert!(!rect_intersects(
            &rect(0.0, 500.0, 10.0, 10.0),
            page.0,
            page.1
        ));
        // Touching exactly: bottom edge == page_top is NOT an intersection...
        assert!(!rect_intersects(
            &rect(0.0, 90.0, 10.0, 10.0),
            page.0,
            page.1
        ));
        // ...and top edge == page_bottom is NOT either.
        assert!(!rect_intersects(
            &rect(0.0, 200.0, 10.0, 10.0),
            page.0,
            page.1
        ));
        // A zero-height rect strictly inside DOES intersect (its single edge is in range).
        assert!(rect_intersects(
            &rect(0.0, 150.0, 10.0, 0.0),
            page.0,
            page.1
        ));
        // ...but a zero-height rect sitting exactly on either page edge does not.
        assert!(!rect_intersects(
            &rect(0.0, 100.0, 10.0, 0.0),
            page.0,
            page.1
        ));
        assert!(!rect_intersects(
            &rect(0.0, 200.0, 10.0, 0.0),
            page.0,
            page.1
        ));
    }

    #[test]
    fn rect_intersects_with_nan_is_false_not_a_panic() {
        assert!(!rect_intersects(
            &rect(0.0, f32::NAN, 10.0, 10.0),
            0.0,
            100.0
        ));
        assert!(!rect_intersects(
            &rect(0.0, 10.0, 10.0, f32::NAN),
            0.0,
            100.0
        ));
        assert!(!rect_intersects(
            &rect(0.0, 10.0, 10.0, 10.0),
            f32::NAN,
            f32::NAN
        ));
        // Infinite page bounds cover everything finite.
        assert!(rect_intersects(
            &rect(0.0, 10.0, 10.0, 10.0),
            f32::NEG_INFINITY,
            f32::INFINITY
        ));
    }

    #[test]
    fn clip_rect_bounds_clips_and_rebases_to_page_relative_coords() {
        // Item straddles the top of page [100, 200): keep the visible slice, rebase to y=0.
        let clipped = clip_rect_bounds(rect(5.0, 50.0, 20.0, 100.0), 100.0, 200.0).unwrap();
        assert_eq!(clipped, rect(5.0, 0.0, 20.0, 50.0));

        // Item straddles the bottom: kept slice starts at its own offset into the page.
        let clipped = clip_rect_bounds(rect(5.0, 180.0, 20.0, 100.0), 100.0, 200.0).unwrap();
        assert_eq!(clipped, rect(5.0, 80.0, 20.0, 20.0));

        // Item strictly inside: only rebased, never resized.
        let clipped = clip_rect_bounds(rect(5.0, 120.0, 20.0, 30.0), 100.0, 200.0).unwrap();
        assert_eq!(clipped, rect(5.0, 20.0, 20.0, 30.0));

        // Item larger than the page on both sides: clamped to exactly the page height.
        let clipped = clip_rect_bounds(rect(0.0, 0.0, 20.0, 10_000.0), 100.0, 200.0).unwrap();
        assert_eq!(clipped, rect(0.0, 0.0, 20.0, 100.0));
    }

    #[test]
    fn clip_rect_bounds_rejects_off_page_and_edge_touching_rects() {
        assert_eq!(
            clip_rect_bounds(rect(0.0, 0.0, 10.0, 10.0), 100.0, 200.0),
            None
        );
        assert_eq!(
            clip_rect_bounds(rect(0.0, 300.0, 10.0, 10.0), 100.0, 200.0),
            None
        );
        // bottom == page_top -> outside (half-open interval).
        assert_eq!(
            clip_rect_bounds(rect(0.0, 90.0, 10.0, 10.0), 100.0, 200.0),
            None
        );
        // top == page_bottom -> outside.
        assert_eq!(
            clip_rect_bounds(rect(0.0, 200.0, 10.0, 10.0), 100.0, 200.0),
            None
        );
    }

    #[test]
    fn clip_rect_bounds_zero_height_rects() {
        // A zero-height rect sitting exactly on page_top is rejected (bottom <= top).
        assert_eq!(
            clip_rect_bounds(rect(0.0, 100.0, 10.0, 0.0), 100.0, 200.0),
            None
        );
        // A zero-height rect strictly inside survives as a zero-height slice.
        assert_eq!(
            clip_rect_bounds(rect(0.0, 150.0, 10.0, 0.0), 100.0, 200.0),
            Some(rect(0.0, 50.0, 10.0, 0.0))
        );
    }

    #[test]
    fn clip_rect_bounds_with_an_inverted_page_produces_a_degenerate_rect_not_a_panic() {
        // page_top > page_bottom is never produced by calculate_page_break_positions,
        // but nothing rejects it here: the height goes NEGATIVE. Pinned so the missing
        // guard is visible rather than silently feeding a negative rect downstream.
        let out = clip_rect_bounds(rect(0.0, 0.0, 10.0, 500.0), 200.0, 100.0)
            .expect("an inverted page is not rejected");
        assert!(
            out.size.height < 0.0,
            "no clamp: an inverted page yields a negative height"
        );
    }

    #[test]
    fn clip_rect_bounds_with_extreme_pages_does_not_panic() {
        // An unbounded page keeps the item intact (no clipping).
        let full = clip_rect_bounds(
            rect(0.0, 10.0, 10.0, 10.0),
            f32::NEG_INFINITY,
            f32::INFINITY,
        )
        .expect("an infinite page contains everything");
        assert_eq!(full.size, LogicalSize::new(10.0, 10.0));

        // NaN page bounds: every comparison is false, so the rect is kept. f32::max/min
        // drop the NaN operand, so the SIZE stays clean and only the rebased origin goes
        // NaN. Defined, total, and crucially NOT a panic.
        let nan_page = clip_rect_bounds(rect(0.0, 10.0, 10.0, 10.0), f32::NAN, f32::NAN)
            .expect("NaN bounds fail both rejection tests");
        assert!(
            nan_page.origin.y.is_nan(),
            "the page-relative rebase propagates NaN"
        );
        assert_eq!(
            nan_page.size.height, 10.0,
            "min/max ignore NaN, so the height survives"
        );

        // f32::MAX height must not overflow into a panic.
        assert_eq!(
            clip_rect_bounds(rect(0.0, 0.0, 10.0, f32::MAX), 0.0, 100.0),
            Some(rect(0.0, 0.0, 10.0, 100.0))
        );
    }

    #[test]
    fn offset_rect_y_only_moves_y_and_preserves_size() {
        assert_eq!(
            offset_rect_y(rect(1.0, 2.0, 3.0, 4.0), 0.0),
            rect(1.0, 2.0, 3.0, 4.0)
        );
        assert_eq!(
            offset_rect_y(rect(1.0, 2.0, 3.0, 4.0), 10.0),
            rect(1.0, 12.0, 3.0, 4.0)
        );
        assert_eq!(
            offset_rect_y(rect(1.0, 2.0, 3.0, 4.0), -10.0),
            rect(1.0, -8.0, 3.0, 4.0)
        );

        // Non-finite offsets are propagated, never trapped.
        assert!(offset_rect_y(rect(0.0, 0.0, 1.0, 1.0), f32::INFINITY)
            .origin
            .y
            .is_infinite());
        assert!(offset_rect_y(rect(0.0, 0.0, 1.0, 1.0), f32::NAN)
            .origin
            .y
            .is_nan());
        // MAX + MAX saturates to +inf under IEEE-754, not a wrap.
        assert!(offset_rect_y(rect(0.0, f32::MAX, 1.0, 1.0), f32::MAX)
            .origin
            .y
            .is_infinite());
        // The size is untouched in every case.
        assert_eq!(
            offset_rect_y(rect(0.0, 0.0, 3.0, 4.0), f32::NAN).size,
            LogicalSize::new(3.0, 4.0)
        );
    }

    // ---------------------------------------------------------------------
    // Per-item page clipping
    // ---------------------------------------------------------------------

    #[test]
    fn clip_rect_item_drops_off_page_and_rebases_on_page() {
        assert!(clip_rect_item(
            rect(0.0, 0.0, 10.0, 10.0),
            opaque(),
            BorderRadius::default(),
            100.0,
            200.0
        )
        .is_none());

        let item = clip_rect_item(
            rect(0.0, 150.0, 10.0, 100.0),
            opaque(),
            BorderRadius::default(),
            100.0,
            200.0,
        )
        .expect("overlaps the page");
        match item {
            DisplayListItem::Rect { bounds, color, .. } => {
                assert_eq!(bounds.into_inner(), rect(0.0, 50.0, 10.0, 50.0));
                assert_eq!(color, opaque());
            }
            other => panic!("expected Rect, got {other:?}"),
        }
    }

    #[test]
    fn clip_cursor_selection_hittest_and_scrollbar_items_share_the_page_test() {
        let off = rect(0.0, 0.0, 10.0, 10.0);
        let on = rect(0.0, 120.0, 10.0, 10.0);
        let (top, bottom) = (100.0, 200.0);

        assert!(clip_cursor_rect_item(off, opaque(), top, bottom).is_none());
        assert!(clip_cursor_rect_item(on, opaque(), top, bottom).is_some());

        assert!(
            clip_selection_rect_item(off, BorderRadius::default(), opaque(), top, bottom).is_none()
        );
        assert!(
            clip_selection_rect_item(on, BorderRadius::default(), opaque(), top, bottom).is_some()
        );

        assert!(clip_hit_test_area_item(off, (1, TAG_TYPE_DOM_NODE), top, bottom).is_none());
        assert!(clip_hit_test_area_item(on, (1, TAG_TYPE_DOM_NODE), top, bottom).is_some());

        assert!(clip_scrollbar_item(
            off,
            opaque(),
            ScrollbarOrientation::Vertical,
            None,
            None,
            top,
            bottom
        )
        .is_none());
        assert!(clip_scrollbar_item(
            on,
            opaque(),
            ScrollbarOrientation::Vertical,
            None,
            None,
            top,
            bottom
        )
        .is_some());

        assert!(clip_image_item(off, test_image(), BorderRadius::default(), top, bottom).is_none());
        assert!(clip_image_item(on, test_image(), BorderRadius::default(), top, bottom).is_some());

        let no_shift = LogicalPosition::zero();
        assert!(clip_virtual_view_item(DomId::ROOT_ID, off, off, no_shift, top, bottom).is_none());
        assert!(clip_virtual_view_item(DomId::ROOT_ID, on, on, no_shift, top, bottom).is_some());
    }

    #[test]
    fn clip_text_decoration_item_preserves_the_decoration_kind() {
        let on = rect(0.0, 120.0, 10.0, 2.0);
        let (top, bottom) = (100.0, 200.0);

        assert!(matches!(
            clip_text_decoration_item(
                on,
                opaque(),
                1.0,
                TextDecorationType::Underline,
                top,
                bottom
            ),
            Some(DisplayListItem::Underline { .. })
        ));
        assert!(matches!(
            clip_text_decoration_item(
                on,
                opaque(),
                1.0,
                TextDecorationType::Strikethrough,
                top,
                bottom
            ),
            Some(DisplayListItem::Strikethrough { .. })
        ));
        assert!(matches!(
            clip_text_decoration_item(on, opaque(), 1.0, TextDecorationType::Overline, top, bottom),
            Some(DisplayListItem::Overline { .. })
        ));
        // Off-page decorations are dropped even with a NaN thickness.
        assert!(clip_text_decoration_item(
            rect(0.0, 0.0, 10.0, 2.0),
            opaque(),
            f32::NAN,
            TextDecorationType::Underline,
            top,
            bottom
        )
        .is_none());
    }

    #[test]
    fn clip_text_item_filters_glyphs_by_baseline_into_a_half_open_page() {
        let clip = rect(0.0, 90.0, 200.0, 120.0);
        let glyphs = vec![
            glyph(1, 0.0, 99.0),   // above page  -> dropped
            glyph(2, 8.0, 100.0),  // exactly page_top -> KEPT (>= top)
            glyph(3, 16.0, 150.0), // inside -> kept
            glyph(4, 24.0, 200.0), // exactly page_bottom -> dropped (< bottom)
            glyph(5, 32.0, 250.0), // below -> dropped
        ];

        let item = clip_text_item(
            &glyphs,
            FontHash::from_hash(9),
            16.0,
            opaque(),
            clip,
            clip,
            100.0,
            200.0,
        )
        .expect("some glyphs are on the page");
        match item {
            DisplayListItem::Text {
                glyphs: kept,
                clip_rect,
                source_node_index,
                ..
            } => {
                assert_eq!(kept.iter().map(|g| g.index).collect::<Vec<_>>(), vec![2, 3]);
                // Kept glyphs are rebased to page-relative Y.
                assert_eq!(kept[0].point.y, 0.0);
                assert_eq!(kept[1].point.y, 50.0);
                // X is never touched.
                assert_eq!(kept[0].point.x, 8.0);
                assert_eq!(clip_rect.into_inner().origin.y, -10.0);
                assert_eq!(
                    source_node_index, None,
                    "the paginated copy loses its source node"
                );
            }
            other => panic!("expected Text, got {other:?}"),
        }
    }

    #[test]
    fn clip_text_item_returns_none_when_nothing_survives() {
        let clip = rect(0.0, 90.0, 200.0, 120.0);
        // The clip rect overlaps the page but no glyph baseline does.
        let outside = vec![glyph(1, 0.0, 95.0), glyph(2, 8.0, 400.0)];
        assert!(clip_text_item(
            &outside,
            FontHash::from_hash(1),
            16.0,
            opaque(),
            clip,
            clip,
            100.0,
            200.0
        )
        .is_none());

        // An empty glyph run is dropped too.
        assert!(clip_text_item(
            &[],
            FontHash::from_hash(1),
            16.0,
            opaque(),
            clip,
            clip,
            100.0,
            200.0
        )
        .is_none());

        // A clip rect entirely off the page short-circuits before glyph filtering.
        assert!(clip_text_item(
            &[glyph(1, 0.0, 150.0)],
            FontHash::from_hash(1),
            16.0,
            opaque(),
            rect(0.0, 0.0, 10.0, 10.0),
            rect(0.0, 0.0, 10.0, 10.0),
            100.0,
            200.0
        )
        .is_none());

        // NaN glyph baselines never satisfy either bound -> filtered out -> None.
        let nan_glyphs = vec![glyph(1, 0.0, f32::NAN)];
        assert!(clip_text_item(
            &nan_glyphs,
            FontHash::from_hash(1),
            16.0,
            opaque(),
            clip,
            clip,
            100.0,
            200.0
        )
        .is_none());
    }

    #[test]
    fn clip_border_item_hides_the_bottom_border_when_clipped_at_the_bottom() {
        let (top, bottom) = (100.0f32, 200.0f32);
        // Spans past the bottom of the page.
        let original = rect(0.0, 50.0, 100.0, 200.0);
        let item = clip_border_item(
            original,
            all_widths(),
            no_colors(),
            all_styles(),
            zero_style_radius(),
            top,
            bottom,
        )
        .expect("overlaps the page");
        match item {
            DisplayListItem::Border { widths, .. } => {
                assert!(
                    widths.bottom.is_none(),
                    "a border cut by the page edge must not draw its bottom rule"
                );
                assert!(
                    widths.left.is_some() && widths.right.is_some(),
                    "side borders survive"
                );
            }
            other => panic!("expected Border, got {other:?}"),
        }
    }

    #[test]
    fn adjust_border_widths_keeps_every_side_for_a_fully_contained_border() {
        let (top, bottom) = (100.0f32, 200.0f32);
        let original = rect(0.0, 110.0, 100.0, 50.0); // strictly inside the page
        let clipped = clip_rect_bounds(original, top, bottom).unwrap();
        assert_eq!(
            clipped,
            rect(0.0, 10.0, 100.0, 50.0),
            "unclipped => only rebased"
        );

        let widths =
            adjust_border_widths_for_clipping(all_widths(), original, clipped, top, bottom);
        assert!(widths.top.is_some());
        assert!(widths.bottom.is_some());
        assert!(widths.left.is_some());
        assert!(widths.right.is_some());
    }

    #[test]
    fn adjust_border_widths_with_nan_page_bounds_does_not_panic() {
        let original = rect(0.0, 0.0, 10.0, 10.0);
        let clipped = rect(0.0, 0.0, 10.0, 10.0);
        let w =
            adjust_border_widths_for_clipping(all_widths(), original, clipped, f32::NAN, f32::NAN);
        // Every NaN comparison is false, so nothing is hidden — defined and total.
        assert!(w.top.is_some() && w.bottom.is_some());
    }

    #[test]
    fn clip_and_offset_display_item_drops_state_management_commands() {
        // Pagination cannot re-derive a clip/scroll/stacking stack per page, so those
        // items are deliberately dropped. Pin it so a change is visible.
        for item in [
            DisplayListItem::PushClip {
                bounds: rect(0.0, 120.0, 10.0, 10.0).into(),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::PopClip,
            DisplayListItem::PushScrollFrame {
                clip_bounds: rect(0.0, 120.0, 10.0, 10.0).into(),
                content_size: LogicalSize::new(10.0, 10.0),
                scroll_id: 1,
            },
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PushStackingContext {
                z_index: 0,
                bounds: rect(0.0, 120.0, 10.0, 10.0).into(),
            },
            DisplayListItem::PopStackingContext,
            DisplayListItem::PopOpacity,
            DisplayListItem::PopTextShadow,
            DisplayListItem::VirtualViewPlaceholder {
                node_id: NodeId::ZERO,
                bounds: rect(0.0, 120.0, 10.0, 10.0).into(),
                clip_rect: rect(0.0, 120.0, 10.0, 10.0).into(),
            },
        ] {
            assert!(
                clip_and_offset_display_item(&item, 100.0, 200.0).is_none(),
                "{item:?} must be dropped by the paginator"
            );
        }
    }

    #[test]
    fn clip_and_offset_display_item_dispatches_drawing_items() {
        let on_page = DisplayListItem::Rect {
            bounds: rect(0.0, 150.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        let clipped = clip_and_offset_display_item(&on_page, 100.0, 200.0).expect("on page");
        assert_eq!(clipped.bounds(), Some(rect(0.0, 50.0, 10.0, 10.0)));

        let off_page = DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        assert!(clip_and_offset_display_item(&off_page, 100.0, 200.0).is_none());

        // Gradients use a plain bounds test (no sub-item filtering).
        let grad = DisplayListItem::LinearGradient {
            bounds: rect(0.0, 150.0, 10.0, 10.0).into(),
            gradient: LinearGradient::default(),
            border_radius: BorderRadius::default(),
        };
        assert!(clip_and_offset_display_item(&grad, 100.0, 200.0).is_some());
        assert!(clip_and_offset_display_item(&grad, 1000.0, 2000.0).is_none());
    }

    // ---------------------------------------------------------------------
    // get_display_item_bounds / offset_display_item_y / heights
    // ---------------------------------------------------------------------

    #[test]
    fn get_display_item_bounds_mirrors_item_bounds() {
        let r = rect(1.0, 2.0, 3.0, 4.0);
        let item = DisplayListItem::Rect {
            bounds: r.into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        assert_eq!(
            get_display_item_bounds(&item),
            Some(WindowLogicalRect::from(r))
        );
        assert_eq!(get_display_item_bounds(&DisplayListItem::PopClip), None);
    }

    #[test]
    fn offset_display_item_y_zero_offset_is_a_pure_clone() {
        let item = text_item(
            Some(3),
            rect(0.0, 10.0, 100.0, 20.0),
            vec![glyph(1, 5.0, 15.0)],
        );
        let same = offset_display_item_y(&item, 0.0);
        assert!(item.is_visually_equal(&same));
        assert_eq!(same.bounds(), item.bounds());
    }

    #[test]
    fn offset_display_item_y_moves_glyphs_and_clip_together() {
        let item = text_item(
            Some(3),
            rect(0.0, 10.0, 100.0, 20.0),
            vec![glyph(1, 5.0, 15.0), glyph(2, 13.0, 15.0)],
        );
        match offset_display_item_y(&item, -10.0) {
            DisplayListItem::Text {
                glyphs, clip_rect, ..
            } => {
                assert_eq!(clip_rect.into_inner(), rect(0.0, 0.0, 100.0, 20.0));
                assert_eq!(glyphs[0].point.y, 5.0);
                assert_eq!(glyphs[1].point.y, 5.0);
                assert_eq!(glyphs[0].point.x, 5.0, "X must not move");
            }
            other => panic!("expected Text, got {other:?}"),
        }
    }

    #[test]
    fn offset_display_item_y_with_nonfinite_offsets_does_not_panic() {
        let item = DisplayListItem::Rect {
            bounds: rect(0.0, 10.0, 5.0, 5.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        assert!(offset_display_item_y(&item, f32::NAN)
            .bounds()
            .unwrap()
            .origin
            .y
            .is_nan());
        assert!(offset_display_item_y(&item, f32::INFINITY)
            .bounds()
            .unwrap()
            .origin
            .y
            .is_infinite());
        assert!(offset_display_item_y(&item, f32::MIN)
            .bounds()
            .unwrap()
            .origin
            .y
            .is_finite());
    }

    #[test]
    fn calculate_display_list_height_ignores_hairline_items() {
        assert_eq!(calculate_display_list_height(&DisplayList::default()), 0.0);

        // Items thinner than 0.1px do not contribute (they are not "visible content").
        let dl = list_of(vec![
            DisplayListItem::Rect {
                bounds: rect(0.0, 5000.0, 10.0, 0.05).into(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::Rect {
                bounds: rect(0.0, 10.0, 10.0, 40.0).into(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            },
        ]);
        assert_eq!(calculate_display_list_height(&dl), 50.0);
    }

    #[test]
    fn calculate_display_list_height_never_returns_negative_or_nan() {
        // Negative and NaN geometry must floor at 0.0 rather than poison the height
        // (a NaN height would panic the paginator's `partial_cmp().unwrap()` sort).
        let dl = list_of(vec![
            DisplayListItem::Rect {
                bounds: rect(0.0, -500.0, 10.0, 100.0).into(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::Rect {
                bounds: rect(0.0, f32::NAN, 10.0, f32::NAN).into(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::PopClip, // no bounds at all
        ]);
        let h = calculate_display_list_height(&dl);
        assert!(
            !h.is_nan(),
            "a NaN total height would panic the page-break sort"
        );
        assert_eq!(h, 0.0);
    }

    #[test]
    fn calculate_display_list_height_ends_where_the_enclosing_clip_ends() {
        // A 300px `overflow: hidden` box whose text runs on to y=900: what is
        // painted ends at the clip, and so does the extent the page count is
        // measured by. Content wholly below the clip adds nothing; content
        // after the clip is closed counts again.
        let bg = |y: f32, h: f32| DisplayListItem::Rect {
            bounds: rect(0.0, y, 400.0, h).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        let clipped = list_of(vec![
            bg(0.0, 300.0),
            DisplayListItem::PushClip {
                bounds: rect(0.0, 0.0, 400.0, 300.0).into(),
                border_radius: BorderRadius::default(),
            },
            bg(200.0, 700.0),
            bg(1000.0, 50.0),
            DisplayListItem::PopClip,
        ]);
        assert_eq!(calculate_display_list_height(&clipped), 300.0);

        let after = list_of(vec![
            DisplayListItem::PushClip {
                bounds: rect(0.0, 0.0, 400.0, 300.0).into(),
                border_radius: BorderRadius::default(),
            },
            bg(200.0, 700.0),
            DisplayListItem::PopClip,
            bg(300.0, 100.0),
        ]);
        assert_eq!(calculate_display_list_height(&after), 400.0);
    }

    #[test]
    fn calculate_display_list_height_clips_by_scroll_frames_and_nested_clips() {
        // `overflow: hidden` with content to scroll opens a scroll frame
        // instead of a plain clip; it clips just the same. Nested clips
        // intersect: the inner one cannot reach past the outer one.
        let text = |y: f32, h: f32| DisplayListItem::Rect {
            bounds: rect(20.0, y, 200.0, h).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        };
        let dl = list_of(vec![
            DisplayListItem::PushScrollFrame {
                clip_bounds: rect(0.0, 0.0, 400.0, 300.0).into(),
                content_size: LogicalSize::new(400.0, 900.0),
                scroll_id: 7,
            },
            DisplayListItem::PushClip {
                bounds: rect(20.0, 200.0, 200.0, 500.0).into(),
                border_radius: BorderRadius::default(),
            },
            text(200.0, 700.0),
            DisplayListItem::PopClip,
            DisplayListItem::PopScrollFrame,
        ]);
        assert_eq!(calculate_display_list_height(&dl), 300.0);
    }

    // ---------------------------------------------------------------------
    // get_scroll_id
    // ---------------------------------------------------------------------

    #[test]
    fn get_scroll_id_maps_node_index_and_collides_none_with_node_zero() {
        assert_eq!(get_scroll_id(None), 0);
        assert_eq!(get_scroll_id(Some(NodeId::new(5))), 5);
        assert_eq!(
            get_scroll_id(Some(NodeId::new(usize::MAX))),
            usize::MAX as u64
        );
        // NOTE: the "no node" sentinel and the root node both map to 0.
        assert_eq!(get_scroll_id(Some(NodeId::ZERO)), get_scroll_id(None));
    }

    // ---------------------------------------------------------------------
    // SlicerConfig
    // ---------------------------------------------------------------------

    #[test]
    fn slicer_config_builders_set_the_fields_they_name() {
        let simple = SlicerConfig::simple(800.0);
        assert_eq!(simple.page_content_height, 800.0);
        assert_eq!(simple.page_gap, 0.0);
        assert!(simple.allow_clipping);
        assert_eq!(simple.page_width, DEFAULT_A4_WIDTH_PT);
        assert_eq!(simple.page_slot_height(), 800.0);

        let gapped = SlicerConfig::with_gap(800.0, 40.0);
        assert_eq!(gapped.page_gap, 40.0);
        assert_eq!(gapped.page_slot_height(), 840.0);

        let wide = SlicerConfig::simple(800.0).with_page_width(1000.0);
        assert_eq!(wide.page_width, 1000.0);
        assert_eq!(
            wide.page_content_height, 800.0,
            "with_page_width must not disturb the height"
        );
    }

    #[test]
    fn slicer_config_builders_accept_extreme_values() {
        for h in [0.0, -100.0, f32::MAX, f32::INFINITY, f32::NAN] {
            let c = SlicerConfig::simple(h);
            assert_eq!(c.page_content_height.to_bits(), h.to_bits());
            let _ = c.page_slot_height();
            let _ = c.page_for_y(10.0);
            let _ = c.page_bounds(0);
        }
        // NaN gap propagates into the slot height without panicking.
        assert!(SlicerConfig::with_gap(100.0, f32::NAN)
            .page_slot_height()
            .is_nan());
    }

    #[test]
    fn page_for_y_basic_and_boundary() {
        let c = SlicerConfig::simple(100.0);
        assert_eq!(c.page_for_y(0.0), 0);
        assert_eq!(c.page_for_y(99.999), 0);
        assert_eq!(
            c.page_for_y(100.0),
            1,
            "the page boundary belongs to the next page"
        );
        assert_eq!(c.page_for_y(250.0), 2);

        // The gap counts towards the slot: page 1 starts at 120, not 100.
        let g = SlicerConfig::with_gap(100.0, 20.0);
        assert_eq!(g.page_for_y(119.0), 0);
        assert_eq!(g.page_for_y(120.0), 1);
    }

    #[test]
    fn page_for_y_saturates_instead_of_wrapping_or_trapping() {
        let c = SlicerConfig::simple(100.0);
        // Negative Y floors to a negative page; the f32->usize cast SATURATES to 0
        // (Rust >= 1.45), it does not wrap to usize::MAX.
        assert_eq!(c.page_for_y(-1.0), 0);
        assert_eq!(c.page_for_y(-1e30), 0);
        assert_eq!(c.page_for_y(f32::NEG_INFINITY), 0);
        // NaN saturates to 0 as well.
        assert_eq!(c.page_for_y(f32::NAN), 0);
        // Enormous Y saturates to usize::MAX rather than overflowing.
        assert_eq!(c.page_for_y(f32::INFINITY), usize::MAX);
        assert_eq!(c.page_for_y(f32::MAX), usize::MAX);
    }

    #[test]
    fn page_for_y_with_a_nonpositive_slot_is_always_page_zero() {
        // Guard against a division by zero / infinite page index.
        assert_eq!(SlicerConfig::default().page_for_y(f32::MAX), 0);
        assert_eq!(SlicerConfig::simple(0.0).page_for_y(500.0), 0);
        assert_eq!(
            SlicerConfig::with_gap(100.0, -100.0).page_for_y(500.0),
            0,
            "slot == 0"
        );
        assert_eq!(
            SlicerConfig::with_gap(100.0, -500.0).page_for_y(500.0),
            0,
            "slot < 0"
        );
        // A NaN slot is not > 0.0, but it also fails the `<= 0.0` guard; the cast still
        // saturates NaN to 0 rather than trapping.
        assert_eq!(SlicerConfig::simple(f32::NAN).page_for_y(500.0), 0);
    }

    #[test]
    fn page_bounds_are_contiguous_without_a_gap_and_spaced_with_one() {
        let c = SlicerConfig::simple(100.0);
        assert_eq!(c.page_bounds(0), (0.0, 100.0));
        assert_eq!(c.page_bounds(1), (100.0, 200.0));
        assert_eq!(c.page_bounds(3), (300.0, 400.0));

        let g = SlicerConfig::with_gap(100.0, 20.0);
        assert_eq!(g.page_bounds(0), (0.0, 100.0));
        assert_eq!(
            g.page_bounds(2),
            (240.0, 340.0),
            "the gap is dead space between pages"
        );

        // page_for_y and page_bounds must agree.
        for page in 0..5usize {
            let (start, _end) = g.page_bounds(page);
            assert_eq!(g.page_for_y(start), page);
        }
    }

    #[test]
    fn page_bounds_at_extreme_indices_do_not_panic() {
        let c = SlicerConfig::simple(100.0);
        let (start, end) = c.page_bounds(usize::MAX);
        assert!(
            start.is_finite() && end.is_finite(),
            "usize::MAX as f32 * 100 stays in f32 range"
        );
        assert!(start > 0.0);

        // A zero-height config collapses every page onto (0, 0).
        assert_eq!(SlicerConfig::default().page_bounds(9999), (0.0, 0.0));
    }

    // ---------------------------------------------------------------------
    // calculate_page_break_positions
    // ---------------------------------------------------------------------

    #[test]
    fn page_breaks_for_an_empty_or_zero_height_list_is_a_single_page() {
        let pages = calculate_page_break_positions(&DisplayList::default(), 100.0, 100.0);
        assert_eq!(
            pages,
            vec![(0.0, 100.0)],
            "an empty document still has one page"
        );

        // first_page_height <= 0 short-circuits to a single page too.
        let dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);
        assert_eq!(
            calculate_page_break_positions(&dl, 0.0, 100.0),
            vec![(0.0, 250.0)]
        );
        assert_eq!(
            calculate_page_break_positions(&dl, -50.0, 100.0),
            vec![(0.0, 250.0)]
        );
    }

    #[test]
    fn page_breaks_split_at_regular_intervals() {
        let dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);
        let pages = calculate_page_break_positions(&dl, 100.0, 100.0);
        assert_eq!(pages, vec![(0.0, 100.0), (100.0, 200.0), (200.0, 250.0)]);

        // Pages must tile the document with no gaps and no overlaps.
        for w in pages.windows(2) {
            assert_eq!(w[0].1, w[1].0);
        }
        assert_eq!(pages.first().unwrap().0, 0.0);
        assert_eq!(pages.last().unwrap().1, 250.0);
    }

    #[test]
    fn page_breaks_honour_forced_breaks_and_merge_near_duplicates() {
        let mut dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);
        dl.forced_page_breaks = vec![ForcedBreak {
            y: 50.0,
            causing_node: None,
        }];
        assert_eq!(
            calculate_page_break_positions(&dl, 100.0, 100.0),
            vec![(0.0, 50.0), (50.0, 100.0), (100.0, 200.0), (200.0, 250.0)]
        );

        // A forced break within 1px of a regular break is merged, not duplicated
        // (a duplicate would emit a zero-height page) — and the FORCED break's
        // position wins the merge (CSS Fragmentation: forced breaks always
        // apply; before the page_breaks extraction the interval break at 100.0
        // silently swallowed the author's break at 100.5).
        dl.forced_page_breaks = vec![ForcedBreak {
            y: 100.5,
            causing_node: None,
        }];
        let pages = calculate_page_break_positions(&dl, 100.0, 100.0);
        assert_eq!(pages, vec![(0.0, 100.5), (100.5, 200.0), (200.0, 250.0)]);
        assert!(pages.iter().all(|(s, e)| e > s), "no zero-height pages");
    }

    #[test]
    fn page_breaks_ignore_out_of_range_and_nan_forced_breaks() {
        // A NaN forced break is filtered by the range check (NaN fails both
        // comparisons); the sort itself is total_cmp since the page_breaks
        // extraction, so even an unfiltered NaN could no longer panic.
        let mut dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);
        dl.forced_page_breaks = [f32::NAN, -10.0, 0.0, 250.0, 9999.0, f32::INFINITY]
            .into_iter()
            .map(|y| ForcedBreak {
                y,
                causing_node: None,
            })
            .collect();
        let pages = calculate_page_break_positions(&dl, 100.0, 100.0);
        // Only the regular interval breaks survive.
        assert_eq!(pages, vec![(0.0, 100.0), (100.0, 200.0), (200.0, 250.0)]);
    }

    #[test]
    fn page_breaks_with_a_nan_first_page_height_still_yields_one_page() {
        let dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);
        // `while NaN < total` is immediately false, so no regular breaks are produced
        // and the whole document lands on one page. Defined, and NOT a hang.
        let pages = calculate_page_break_positions(&dl, f32::NAN, 100.0);
        assert_eq!(pages, vec![(0.0, 250.0)]);
    }

    // ---------------------------------------------------------------------
    // paginate_display_list_with_slicer_and_breaks (public entry point)
    // ---------------------------------------------------------------------

    #[test]
    fn paginate_with_a_degenerate_page_height_returns_the_list_unsliced() {
        let rr = RendererResources::default();
        let dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);

        for h in [0.0, -1.0, f32::MAX, f32::INFINITY] {
            let pages = paginate_display_list_with_slicer_and_breaks(
                dl.clone(),
                &SlicerConfig::simple(h),
                &rr,
            )
            .expect("degenerate page height must not error");
            assert_eq!(pages.len(), 1, "page height {h} => no slicing");
            assert_eq!(pages[0].items.len(), 1);
        }
    }

    #[test]
    fn paginate_single_page_matches_the_full_pagination_page_for_page() {
        let rr = RendererResources::default();
        let mut dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);
        dl.forced_page_breaks = vec![ForcedBreak {
            y: 50.0,
            causing_node: None,
        }];
        let cfg = SlicerConfig::simple(100.0);
        let constraints = page_breaks::PageConstraints::from_slicer_config(&cfg);
        let breaks = page_breaks::compute_page_breaks_from_display_list(&dl, &constraints);

        let all = paginate_display_list_with_breaks(dl.clone(), &cfg, &breaks, &rr)
            .expect("full pagination");
        assert_eq!(all.len(), 4);
        for (idx, expected_page) in all.iter().enumerate() {
            let single =
                paginate_single_page(dl.clone(), &cfg, &breaks, &rr, idx).expect("single page");
            assert_eq!(
                single.items.len(),
                expected_page.items.len(),
                "page {idx}: lazy materialization must produce the same page"
            );
            let bounds = |p: &DisplayList| p.items.iter().find_map(DisplayListItem::bounds);
            assert_eq!(
                bounds(&single),
                bounds(expected_page),
                "page {idx} geometry"
            );
        }

        // Out of range: empty, not a panic and not page 0.
        let oob = paginate_single_page(dl, &cfg, &breaks, &rr, 99).expect("oob");
        assert!(oob.items.is_empty());
    }

    #[test]
    fn paginate_slices_content_into_pages() {
        let rr = RendererResources::default();
        let dl = list_of(vec![DisplayListItem::Rect {
            bounds: rect(0.0, 0.0, 10.0, 250.0).into(),
            color: opaque(),
            border_radius: BorderRadius::default(),
        }]);
        let pages =
            paginate_display_list_with_slicer_and_breaks(dl, &SlicerConfig::simple(100.0), &rr)
                .expect("pagination succeeds");
        assert_eq!(pages.len(), 3);
        // The tall rect is clipped onto every page it crosses, always rebased to y=0.
        for page in &pages {
            let r = page
                .items
                .iter()
                .find_map(DisplayListItem::bounds)
                .expect("each page keeps a slice");
            assert_eq!(r.origin.y, 0.0);
            assert!(r.size.height > 0.0 && r.size.height <= 100.0);
        }
    }

    // ---------------------------------------------------------------------
    // DisplayList::patch_text_glyphs
    // ---------------------------------------------------------------------

    #[test]
    fn patch_text_glyphs_replaces_matching_runs_and_returns_their_damage() {
        let clip = rect(10.0, 20.0, 100.0, 30.0);
        let mut dl = list_of(vec![text_item(Some(7), clip, vec![glyph(1, 0.0, 0.0)])]);

        let damage = dl.patch_text_glyphs(7, &[vec![glyph(42, 5.0, 6.0), glyph(43, 13.0, 6.0)]]);
        assert_eq!(damage, Some(clip), "damage covers the run's clip rect");
        match &dl.items[0] {
            DisplayListItem::Text { glyphs, .. } => {
                assert_eq!(
                    glyphs.iter().map(|g| g.index).collect::<Vec<_>>(),
                    vec![42, 43]
                );
            }
            other => panic!("expected Text, got {other:?}"),
        }
    }

    #[test]
    fn patch_text_glyphs_unions_damage_across_runs() {
        let a = rect(0.0, 0.0, 50.0, 10.0);
        let b = rect(100.0, 200.0, 50.0, 10.0);
        let mut dl = list_of(vec![
            text_item(Some(3), a, vec![glyph(1, 0.0, 0.0)]),
            text_item(Some(3), b, vec![glyph(2, 0.0, 0.0)]),
        ]);

        let damage = dl
            .patch_text_glyphs(3, &[vec![glyph(9, 0.0, 0.0)], vec![glyph(10, 0.0, 0.0)]])
            .expect("both runs matched");
        // The union spans from a's top-left to b's bottom-right.
        assert_eq!(damage, rect(0.0, 0.0, 150.0, 210.0));
    }

    #[test]
    fn patch_text_glyphs_returns_none_when_nothing_matches() {
        let clip = rect(0.0, 0.0, 10.0, 10.0);
        let mut dl = list_of(vec![
            text_item(Some(7), clip, vec![glyph(1, 0.0, 0.0)]),
            text_item(None, clip, vec![glyph(2, 0.0, 0.0)]), // no source node => never patched
            DisplayListItem::PopClip,
        ]);

        assert_eq!(
            dl.patch_text_glyphs(8, &[vec![glyph(9, 0.0, 0.0)]]),
            None,
            "wrong node index"
        );
        assert_eq!(
            dl.patch_text_glyphs(usize::MAX, &[vec![glyph(9, 0.0, 0.0)]]),
            None
        );
        assert_eq!(
            dl.patch_text_glyphs(7, &[]),
            None,
            "no replacement runs => nothing to do"
        );

        // Nothing was mutated by any of the failed patches.
        match &dl.items[0] {
            DisplayListItem::Text { glyphs, .. } => assert_eq!(glyphs[0].index, 1),
            other => panic!("expected Text, got {other:?}"),
        }
    }

    #[test]
    fn patch_text_glyphs_stops_when_it_runs_out_of_replacement_runs() {
        let clip = rect(0.0, 0.0, 10.0, 10.0);
        let mut dl = list_of(vec![
            text_item(Some(1), clip, vec![glyph(100, 0.0, 0.0)]),
            text_item(Some(1), clip, vec![glyph(200, 0.0, 0.0)]),
            text_item(Some(1), clip, vec![glyph(300, 0.0, 0.0)]),
        ]);

        // Only one replacement run for three matching items: patch the first, leave the rest.
        assert!(dl
            .patch_text_glyphs(1, &[vec![glyph(999, 0.0, 0.0)]])
            .is_some());
        let ids: Vec<u32> = dl
            .items
            .iter()
            .map(|i| match i {
                DisplayListItem::Text { glyphs, .. } => glyphs[0].index,
                other => panic!("expected Text, got {other:?}"),
            })
            .collect();
        assert_eq!(ids, vec![999, 200, 300]);
    }

    #[test]
    fn patch_text_glyphs_accepts_an_empty_replacement_run() {
        let clip = rect(0.0, 0.0, 10.0, 10.0);
        let mut dl = list_of(vec![text_item(Some(0), clip, vec![glyph(1, 0.0, 0.0)])]);
        // An empty run erases the glyphs but still reports damage over the old area.
        assert_eq!(dl.patch_text_glyphs(0, &[Vec::new()]), Some(clip));
        match &dl.items[0] {
            DisplayListItem::Text { glyphs, .. } => assert!(glyphs.is_empty()),
            other => panic!("expected Text, got {other:?}"),
        }
    }

    // ---------------------------------------------------------------------
    // DisplayList::compute_text_damage_rect (text_layout)
    // ---------------------------------------------------------------------

    #[cfg(feature = "text_layout")]
    #[test]
    fn compute_text_damage_rect_empty_inputs_yield_the_zero_rect() {
        let r =
            DisplayList::compute_text_damage_rect(&[], &[], LogicalPosition::new(100.0, 200.0), 0);
        assert_eq!(
            r,
            LogicalRect::zero(),
            "no items => no damage (not a MAX..MIN garbage rect)"
        );
    }

    #[cfg(feature = "text_layout")]
    #[test]
    fn compute_text_damage_rect_translates_by_the_container_origin() {
        let old = vec![positioned(0, 10.0, 20.0, 30.0, 40.0)];
        let r =
            DisplayList::compute_text_damage_rect(&old, &[], LogicalPosition::new(100.0, 200.0), 0);
        assert_eq!(r, rect(110.0, 220.0, 30.0, 40.0));
    }

    #[cfg(feature = "text_layout")]
    #[test]
    fn compute_text_damage_rect_unions_old_and_new() {
        let old = vec![positioned(0, 0.0, 0.0, 10.0, 10.0)];
        let new = vec![positioned(0, 90.0, 190.0, 10.0, 10.0)];
        let r = DisplayList::compute_text_damage_rect(&old, &new, LogicalPosition::zero(), 0);
        assert_eq!(
            r,
            rect(0.0, 0.0, 100.0, 200.0),
            "damage must cover both the before and after ink"
        );
    }

    #[cfg(feature = "text_layout")]
    #[test]
    fn compute_text_damage_rect_skips_lines_before_the_affected_line() {
        let items = vec![
            positioned(0, 0.0, 0.0, 1000.0, 10.0), // line 0 — untouched, must be excluded
            positioned(5, 10.0, 50.0, 20.0, 10.0), // line 5 — the reflowed line
        ];
        let r = DisplayList::compute_text_damage_rect(&items, &items, LogicalPosition::zero(), 5);
        assert_eq!(r, rect(10.0, 50.0, 20.0, 10.0));

        // An affected_line past every line damages nothing.
        let none = DisplayList::compute_text_damage_rect(
            &items,
            &items,
            LogicalPosition::zero(),
            usize::MAX,
        );
        assert_eq!(none, LogicalRect::zero());
    }

    #[cfg(feature = "text_layout")]
    #[test]
    fn compute_text_damage_rect_nan_positions_are_ignored_not_propagated() {
        // f32::min/max drop NaN operands, so a NaN-positioned item contributes nothing.
        let nan_only = vec![positioned(0, f32::NAN, f32::NAN, 10.0, 10.0)];
        let r = DisplayList::compute_text_damage_rect(&nan_only, &[], LogicalPosition::zero(), 0);
        assert_eq!(
            r,
            LogicalRect::zero(),
            "an all-NaN run must not produce a NaN damage rect"
        );

        // Mixed: min/max are applied PER AXIS, so the half-NaN item is not dropped
        // wholesale -- its NaN x contributes nothing, but its finite y=0.0 still
        // widens the union. The result is a safe non-NaN superset: y spans [0,15].
        let mixed = vec![
            positioned(0, f32::NAN, 0.0, 10.0, 10.0),
            positioned(0, 5.0, 5.0, 10.0, 10.0),
        ];
        let r = DisplayList::compute_text_damage_rect(&mixed, &[], LogicalPosition::zero(), 0);
        assert!(!r.origin.x.is_nan() && !r.size.width.is_nan());
        assert_eq!(r, rect(5.0, 0.0, 10.0, 15.0));
    }

    // ---------------------------------------------------------------------
    // item_center_on_page / transform_items_to_page_coords (text_layout)
    // ---------------------------------------------------------------------

    #[cfg(feature = "text_layout")]
    #[test]
    fn item_center_on_page_uses_the_item_midpoint_half_open() {
        let item = positioned(0, 0.0, 0.0, 10.0, 20.0); // height 20 => center at +10
                                                        // layout_origin_y 90 => absolute y 90,
                                                        // center 100 == page_top => on page.
        assert!(item_center_on_page(&item, 90.0, 100.0, 200.0));
        // center 99.99 => just above the page.
        assert!(!item_center_on_page(&item, 89.99, 100.0, 200.0));
        // center exactly page_bottom => OFF page (half-open interval).
        assert!(!item_center_on_page(&item, 190.0, 100.0, 200.0));
        assert!(item_center_on_page(&item, 189.0, 100.0, 200.0));
    }

    #[cfg(feature = "text_layout")]
    #[test]
    fn item_center_on_page_with_nonfinite_values_is_false_not_a_panic() {
        let item = positioned(0, 0.0, f32::NAN, 10.0, 20.0);
        assert!(!item_center_on_page(&item, 0.0, 100.0, 200.0));

        let inf = positioned(0, 0.0, f32::INFINITY, 10.0, 20.0);
        assert!(!item_center_on_page(&inf, 0.0, 100.0, 200.0));

        let ok = positioned(0, 0.0, 150.0, 10.0, 20.0);
        assert!(!item_center_on_page(&ok, 0.0, f32::NAN, f32::NAN));
    }

    #[cfg(feature = "text_layout")]
    #[test]
    fn transform_items_to_page_coords_rebases_and_reports_extents() {
        let items = vec![
            positioned(0, 0.0, 10.0, 30.0, 20.0),
            positioned(1, 5.0, 40.0, 50.0, 20.0),
        ];
        // layout starts at y=100; the page starts at y=100, so new_origin_y = 0.
        let (out, min_y, max_y, max_width) =
            transform_items_to_page_coords(items, 100.0, 100.0, 0.0);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].position.y, 10.0);
        assert_eq!(out[1].position.y, 40.0);
        assert_eq!(out[0].position.x, 0.0, "X is never rebased");
        assert_eq!(min_y, 10.0);
        assert_eq!(max_y, 60.0);
        assert_eq!(max_width, 55.0, "max_width is position.x + item width");
    }

    #[cfg(feature = "text_layout")]
    #[test]
    fn transform_items_to_page_coords_on_an_empty_input_returns_sentinel_extents() {
        let (out, min_y, max_y, max_width) =
            transform_items_to_page_coords(Vec::new(), 0.0, 0.0, 0.0);
        assert!(out.is_empty());
        // The seeds are returned untouched — callers MUST NOT treat these as real bounds.
        assert_eq!(min_y, f32::MAX);
        assert_eq!(max_y, f32::MIN);
        assert_eq!(max_width, 0.0);
    }

    // ---------------------------------------------------------------------
    // DisplayList::to_debug_json
    // ---------------------------------------------------------------------

    #[test]
    fn to_debug_json_on_an_empty_list_reports_a_balanced_zero_item_list() {
        let json = DisplayList::default().to_debug_json();
        assert!(json.contains("\"total_items\": 0"));
        assert!(json.contains("\"balanced\": true"));
        assert!(json.contains("\"final_clip_depth\": 0"));
    }

    #[test]
    fn to_debug_json_flags_an_unbalanced_clip_stack() {
        // A PushClip with no PopClip must be reported as unbalanced.
        let dl = list_of(vec![DisplayListItem::PushClip {
            bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
            border_radius: BorderRadius::default(),
        }]);
        let json = dl.to_debug_json();
        assert!(json.contains("\"final_clip_depth\": 1"));
        assert!(json.contains("\"balanced\": false"));

        // A stray PopClip drives the depth negative — also unbalanced, not a panic.
        let json = list_of(vec![DisplayListItem::PopClip]).to_debug_json();
        assert!(json.contains("\"final_clip_depth\": -1"));
        assert!(json.contains("\"balanced\": false"));
    }

    #[test]
    fn to_debug_json_survives_a_truncated_node_mapping_and_extreme_values() {
        // node_mapping shorter than items must not index out of bounds.
        let dl = DisplayList {
            items: vec![
                DisplayListItem::PushClip {
                    bounds: rect(f32::NAN, f32::INFINITY, f32::MAX, -1.0).into(),
                    border_radius: BorderRadius {
                        top_left: f32::NAN,
                        ..BorderRadius::default()
                    },
                },
                DisplayListItem::PopClip,
                DisplayListItem::PushStackingContext {
                    z_index: i32::MIN,
                    bounds: WindowLogicalRect::zero(),
                },
                DisplayListItem::PopStackingContext,
                DisplayListItem::PushScrollFrame {
                    clip_bounds: WindowLogicalRect::zero(),
                    content_size: LogicalSize::new(f32::MAX, f32::MAX),
                    scroll_id: u64::MAX,
                },
                DisplayListItem::PopScrollFrame,
                DisplayListItem::PopTextShadow, // exercises the `_ =>` fallback arm
            ],
            node_mapping: Vec::new(), // deliberately desynced
            ..DisplayList::default()
        };
        let json = dl.to_debug_json();
        assert!(json.contains("\"total_items\": 7"));
        assert!(
            json.contains("\"balanced\": true"),
            "every push is matched by a pop"
        );
    }

    // ---------------------------------------------------------------------
    // ellipsis_cuts (text-overflow: ellipsis)
    // ---------------------------------------------------------------------

    /// A line of `n` items 10 wide and 20 tall from x = 0, at `y`.
    #[cfg(feature = "text_layout")]
    fn line_of(line_index: usize, n: usize, y: f32) -> Vec<PositionedItem> {
        (0..n)
            .map(|i| positioned(line_index, i as f32 * 10.0, y, 10.0, 20.0))
            .collect()
    }

    #[test]
    #[cfg(feature = "text_layout")]
    fn a_line_that_fits_is_not_cut() {
        assert!(ellipsis_cuts(&line_of(0, 5, 0.0), 50.0, 12.0).is_empty());
        assert!(ellipsis_cuts(&line_of(0, 5, 0.0), 50.4, 12.0).is_empty());
    }

    #[test]
    #[cfg(feature = "text_layout")]
    fn an_overflowing_line_keeps_what_fits_beside_the_ellipsis() {
        // Ten items to x = 100 in a box 50 wide, an ellipsis 12 wide: what
        // ends by x = 38 stays (three items), the ellipsis starts at 30.
        let cuts = ellipsis_cuts(&line_of(0, 10, 4.0), 50.0, 12.0);
        assert_eq!(cuts.len(), 1);
        let cut = cuts[0];
        assert_eq!(cut.x, 30.0);
        assert_eq!((cut.top, cut.bottom), (4.0, 24.0));
        assert_eq!(cut.baseline, 4.0 + 16.0, "the last kept item's baseline");
        assert!(cut.hides(30.0, cut.baseline), "the first hidden item");
        assert!(cut.hides(90.0, cut.baseline));
        assert!(!cut.hides(20.0, cut.baseline), "the last kept item");
        assert!(!cut.hides(40.0, 60.0), "a glyph of another line");
    }

    #[test]
    #[cfg(feature = "text_layout")]
    fn the_first_item_of_a_line_is_clipped_rather_than_ellipsed() {
        let cuts = ellipsis_cuts(&line_of(0, 10, 0.0), 5.0, 12.0);
        assert_eq!(cuts.len(), 1);
        assert_eq!(cuts[0].x, 10.0, "the first item stays, the ellipsis after it");
    }

    #[test]
    #[cfg(feature = "text_layout")]
    fn every_line_is_cut_on_its_own() {
        let mut items = line_of(0, 10, 0.0);
        items.extend(line_of(1, 3, 20.0));
        items.extend(line_of(2, 8, 40.0));
        let cuts = ellipsis_cuts(&items, 50.0, 12.0);
        assert_eq!(cuts.len(), 2, "the line that fits is not cut: {cuts:?}");
        assert_eq!((cuts[0].top, cuts[0].x), (0.0, 30.0));
        assert_eq!((cuts[1].top, cuts[1].x), (40.0, 30.0));
    }

    // ---------------------------------------------------------------------
    // resolve_clip_path
    // ---------------------------------------------------------------------

    #[test]
    fn resolve_clip_path_none_is_no_clip() {
        use azul_css::props::layout::shape::ClipPath;
        assert_eq!(
            resolve_clip_path(&ClipPath::None, rect(0.0, 0.0, 100.0, 100.0)),
            None
        );
        assert_eq!(
            resolve_clip_path(&ClipPath::default(), rect(0.0, 0.0, 100.0, 100.0)),
            None
        );
    }

    #[test]
    fn resolve_clip_path_inset_shrinks_from_every_edge() {
        use azul_css::{
            props::{basic::PixelValue, layout::shape::ClipPath},
            shape::CssShape,
        };
        let path = ClipPath::Shape(CssShape::inset_rounded(
            PixelValue::px(10.0),
            PixelValue::px(20.0),
            PixelValue::percent(7.5),
            PixelValue::px(40.0),
            PixelValue::px(6.0),
        ));
        let (r, radius) =
            resolve_clip_path(&path, rect(100.0, 200.0, 300.0, 400.0)).expect("inset clips");
        assert_eq!(r, rect(140.0, 210.0, 240.0, 360.0), "7.5% of the 400px height");
        assert_eq!(radius, 6.0);
    }

    #[test]
    fn resolve_clip_path_over_inset_clamps_the_size_to_zero() {
        use azul_css::{
            props::{basic::PixelValue, layout::shape::ClipPath},
            shape::CssShape,
        };
        let big = PixelValue::px(500.0);
        let path = ClipPath::Shape(CssShape::inset(big, big, big, big));
        let (r, radius) =
            resolve_clip_path(&path, rect(0.0, 0.0, 100.0, 100.0)).expect("still returns a rect");
        assert_eq!(
            r.size,
            LogicalSize::zero(),
            "insets larger than the box collapse, they do not go negative"
        );
        assert_eq!(radius, 0.0, "no round radius => radius 0");
    }

    #[test]
    fn resolve_clip_path_circle_and_ellipse_use_their_bounding_box() {
        use azul_css::{
            props::{basic::PixelValue, layout::shape::ClipPath},
            shape::{CssShape, ShapePosition, ShapeRadius},
        };

        let circle = ClipPath::Shape(CssShape::circle(
            ShapePosition::px(50.0, 50.0),
            ShapeRadius::Length(PixelValue::px(20.0)),
        ));
        let (r, radius) =
            resolve_clip_path(&circle, rect(100.0, 100.0, 200.0, 200.0)).expect("circle clips");
        assert_eq!(
            r,
            rect(130.0, 130.0, 40.0, 40.0),
            "centre is relative to the node origin"
        );
        assert_eq!(radius, 20.0);

        let ellipse = ClipPath::Shape(CssShape::ellipse(
            ShapePosition::center(),
            ShapeRadius::Length(PixelValue::px(10.0)),
            ShapeRadius::Length(PixelValue::percent(30.0)),
        ));
        let (r, radius) =
            resolve_clip_path(&ellipse, rect(0.0, 0.0, 100.0, 100.0)).expect("ellipse clips");
        assert_eq!(r, rect(40.0, 20.0, 20.0, 60.0));
        assert_eq!(
            radius, 10.0,
            "the rounding uses the SMALLER of the two radii"
        );
    }

    #[test]
    fn resolve_clip_path_circle_takes_the_closest_side_by_default() {
        use azul_css::{
            props::layout::shape::ClipPath,
            shape::{CssShape, ShapePosition, ShapeRadius},
        };
        let path = ClipPath::Shape(CssShape::circle(
            ShapePosition::center(),
            ShapeRadius::ClosestSide,
        ));
        let (r, radius) =
            resolve_clip_path(&path, rect(0.0, 0.0, 100.0, 60.0)).expect("circle clips");
        assert_eq!(radius, 30.0, "the closer sides are the top and the bottom");
        assert_eq!(r, rect(20.0, 0.0, 60.0, 60.0));
    }

    #[test]
    fn resolve_clip_path_polygon_bbox_and_empty_polygon() {
        use azul_css::{
            props::layout::shape::ClipPath,
            shape::{CssShape, ShapeFillRule, ShapePoint},
        };

        // An empty polygon has no bounding box => no clip.
        let empty = ClipPath::Shape(CssShape::polygon(ShapeFillRule::NonZero, Vec::new().into()));
        assert_eq!(
            resolve_clip_path(&empty, rect(0.0, 0.0, 100.0, 100.0)),
            None
        );

        // A real polygon collapses to its axis-aligned bounding box.
        let tri = ClipPath::Shape(CssShape::polygon(
            ShapeFillRule::NonZero,
            vec![
                ShapePoint::px(10.0, 90.0),
                ShapePoint::px(50.0, 10.0),
                ShapePoint::px(90.0, 90.0),
            ]
            .into(),
        ));
        let (r, radius) =
            resolve_clip_path(&tri, rect(1000.0, 2000.0, 100.0, 100.0)).expect("polygon clips");
        assert_eq!(r, rect(1010.0, 2010.0, 80.0, 80.0));
        assert_eq!(radius, 0.0, "a polygon bbox is never rounded");
    }

    #[test]
    fn resolve_clip_path_svg_path_is_unsupported_and_does_not_clip() {
        use azul_css::{
            props::layout::shape::ClipPath,
            shape::{CssShape, ShapeFillRule},
        };
        let path = ClipPath::Shape(CssShape::path(ShapeFillRule::NonZero, "M 0 0 L 10 10 Z"));
        assert_eq!(
            resolve_clip_path(&path, rect(0.0, 0.0, 100.0, 100.0)),
            None,
            "path() clip-paths are not implemented => no clipping (rather than a wrong clip)"
        );
    }

    // ---------------------------------------------------------------------
    // apply_clip_path
    // ---------------------------------------------------------------------

    #[test]
    fn apply_clip_path_wraps_the_tail_of_the_list_and_keeps_the_mapping_in_sync() {
        let mut dl = list_of(vec![
            DisplayListItem::Rect {
                bounds: rect(0.0, 0.0, 10.0, 10.0).into(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::Rect {
                bounds: rect(0.0, 0.0, 20.0, 20.0).into(),
                color: opaque(),
                border_radius: BorderRadius::default(),
            },
        ]);

        apply_clip_path(&mut dl, 1, rect(5.0, 5.0, 50.0, 50.0), 8.0);

        assert_eq!(dl.items.len(), 4, "PushClip inserted + PopClip appended");
        assert_eq!(
            dl.items.len(),
            dl.node_mapping.len(),
            "node_mapping must stay parallel to items"
        );
        assert!(matches!(dl.items[1], DisplayListItem::PushClip { .. }));
        assert!(matches!(dl.items[3], DisplayListItem::PopClip));
        assert_eq!(dl.node_mapping[1], None);
        assert_eq!(dl.node_mapping[3], None);

        match &dl.items[1] {
            DisplayListItem::PushClip {
                bounds,
                border_radius,
            } => {
                assert_eq!(bounds.into_inner(), rect(5.0, 5.0, 50.0, 50.0));
                // A positive radius is applied uniformly to all four corners.
                assert_eq!(border_radius.top_left, 8.0);
                assert_eq!(border_radius.bottom_right, 8.0);
            }
            other => panic!("expected PushClip, got {other:?}"),
        }
    }

    #[test]
    fn apply_clip_path_with_a_nonpositive_radius_uses_square_corners() {
        for radius in [0.0, -5.0, f32::NAN] {
            let mut dl = list_of(vec![DisplayListItem::PopClip]);
            apply_clip_path(&mut dl, 0, rect(0.0, 0.0, 10.0, 10.0), radius);
            match &dl.items[0] {
                DisplayListItem::PushClip { border_radius, .. } => {
                    assert!(
                        border_radius.is_zero(),
                        "radius {radius} must not round the clip"
                    );
                }
                other => panic!("expected PushClip, got {other:?}"),
            }
        }
    }

    #[test]
    fn apply_clip_path_at_the_end_index_appends_rather_than_panicking() {
        let mut dl = list_of(vec![DisplayListItem::PopClip]);
        // start_index == items.len() is the boundary case and must be accepted.
        apply_clip_path(&mut dl, 1, rect(0.0, 0.0, 10.0, 10.0), 0.0);
        assert_eq!(dl.items.len(), 3);
        assert_eq!(dl.items.len(), dl.node_mapping.len());
        assert!(matches!(dl.items[1], DisplayListItem::PushClip { .. }));
        assert!(matches!(dl.items[2], DisplayListItem::PopClip));
    }

    #[test]
    #[should_panic(expected = "insertion index")]
    fn apply_clip_path_past_the_end_panics_on_the_vec_insert() {
        // BUG: `start_index` is not validated against `items.len()`, so an out-of-range
        // index panics inside `Vec::insert` instead of being rejected. Pinned so the
        // panic is a deliberate, visible contract rather than a latent crash.
        let mut dl = DisplayList::default();
        apply_clip_path(&mut dl, 3, rect(0.0, 0.0, 10.0, 10.0), 0.0);
    }

    // ======================================================================
    // E18: repeated theads for MULTIPLE straddling tables (side-by-side)
    // ======================================================================

    fn plain_rect(x: f32, y: f32, w: f32, h: f32) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: rect(x, y, w, h).into(),
            color: ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            border_radius: BorderRadius::default(),
        }
    }

    fn item_y(item: &DisplayListItem) -> f32 {
        item.visual_bounds().map(|b| b.origin.y).unwrap_or(f32::NAN)
    }
    fn item_x(item: &DisplayListItem) -> f32 {
        item.visual_bounds().map(|b| b.origin.x).unwrap_or(f32::NAN)
    }

    /// Two side-by-side tables (columns) straddling the same page top: each
    /// repeated thead stays in its own x-band AT the page top, each table's
    /// continued rows shift by ITS OWN thead height, and content below both
    /// shifts by the SUM (the break pass reserves the sum per page).
    #[test]
    fn side_by_side_straddling_tables_keep_their_own_thead_offsets() {
        use crate::solver3::pagination::{TableHeaderInfo, TableHeaderTracker};

        // Table A: x 0..280, thead 20 tall. Table B: x 320..600, thead 30.
        // Both span content y 0..350 over 200-tall pages: page 1 (y 200..400)
        // is a continuation page for both.
        let thead_a = vec![plain_rect(0.0, 0.0, 280.0, 20.0)];
        let thead_b = vec![plain_rect(320.0, 0.0, 280.0, 30.0)];
        let mut tracker = TableHeaderTracker::new();
        tracker.register_table_header(TableHeaderInfo {
            table_node_index: 1,
            table_start_y: 0.0,
            table_end_y: 350.0,
            thead_items: thead_a,
            thead_height: 20.0,
            thead_offset_y: 0.0,
        });
        tracker.register_table_header(TableHeaderInfo {
            table_node_index: 2,
            table_start_y: 0.0,
            table_end_y: 350.0,
            thead_items: thead_b,
            thead_height: 30.0,
            thead_offset_y: 0.0,
        });

        // Content: one row of each table living on page 1 (content y
        // 200..240), plus a full-width paragraph BELOW both tables
        // (content y 360..380).
        let full = DisplayList {
            items: vec![
                plain_rect(0.0, 200.0, 280.0, 40.0),   // A's continued row
                plain_rect(320.0, 200.0, 280.0, 40.0), // B's continued row
                plain_rect(0.0, 360.0, 600.0, 20.0),   // below both
            ],
            node_mapping: vec![None, None, None],
            ..DisplayList::default()
        };

        let config = SlicerConfig {
            table_headers: tracker,
            ..SlicerConfig::simple(200.0)
        };
        let pages = paginate_display_list_with_slicer_and_breaks(
            full,
            &config,
            &RendererResources::default(),
        )
        .expect("paginate");
        assert!(
            pages.len() >= 2,
            "content spans two pages, got {}",
            pages.len()
        );
        let page1 = &pages[1];

        // Both theads sit AT the page top, in their own x-bands.
        let thead_a_y = page1
            .items
            .iter()
            .filter(|i| {
                item_x(i) < 300.0 && i.visual_bounds().is_some_and(|b| b.size.height == 20.0)
            })
            .map(item_y)
            .fold(f32::NAN, f32::min);
        let thead_b_y = page1
            .items
            .iter()
            .filter(|i| {
                item_x(i) >= 300.0 && i.visual_bounds().is_some_and(|b| b.size.height == 30.0)
            })
            .map(item_y)
            .fold(f32::NAN, f32::min);
        assert_eq!(thead_a_y, 0.0, "thead A at its column's page top");
        assert_eq!(
            thead_b_y, 0.0,
            "thead B at its OWN column's page top - NOT stacked below A"
        );

        // Each table's continued row shifts by ITS OWN thead height.
        let row_a = page1
            .items
            .iter()
            .find(|i| item_x(i) < 300.0 && i.visual_bounds().is_some_and(|b| b.size.height == 40.0))
            .expect("A's row on page 1");
        let row_b = page1
            .items
            .iter()
            .find(|i| {
                item_x(i) >= 300.0 && i.visual_bounds().is_some_and(|b| b.size.height == 40.0)
            })
            .expect("B's row on page 1");
        assert_eq!(item_y(row_a), 20.0, "A's row below A's 20px thead only");
        assert_eq!(
            item_y(row_b),
            30.0,
            "B's row below B's 30px thead only - the old max() collapse shifted both by 30 and \
             overlapped A"
        );

        // Content below BOTH tables shifts by the SUM (matches the break
        // pass's per-page reservation).
        let below = page1
            .items
            .iter()
            .find(|i| i.visual_bounds().is_some_and(|b| b.size.width == 600.0))
            .expect("below-both paragraph on page 1");
        assert_eq!(item_y(below), 160.0 + 50.0, "sum of both thead heights");
    }

    // ======================================================================
    // E17: clip / stacking structure is re-derived per page slice
    // ======================================================================

    /// A clipped, stacked subtree spanning pages 0-1: BOTH pages re-open the
    /// chain around the content that lands on them, balanced; a page without
    /// any of the subtree's content carries none of its markers.
    #[test]
    fn clip_and_stacking_chain_is_rederived_on_every_page_it_touches() {
        // Subtree: PushStackingContext > PushClip(y 50..350) > rect(60..340),
        // then a plain rect on page 2 (y 450..470) OUTSIDE the subtree.
        let full = DisplayList {
            items: vec![
                DisplayListItem::PushStackingContext {
                    z_index: 3,
                    bounds: rect(0.0, 50.0, 600.0, 300.0).into(),
                },
                DisplayListItem::PushClip {
                    bounds: rect(0.0, 50.0, 600.0, 300.0).into(),
                    border_radius: BorderRadius::default(),
                },
                plain_rect(0.0, 60.0, 600.0, 280.0),
                DisplayListItem::PopClip,
                DisplayListItem::PopStackingContext,
                plain_rect(0.0, 450.0, 600.0, 20.0),
            ],
            node_mapping: vec![None; 6],
            ..DisplayList::default()
        };
        let config = SlicerConfig::simple(200.0);
        let pages = paginate_display_list_with_slicer_and_breaks(
            full,
            &config,
            &RendererResources::default(),
        )
        .expect("paginate");
        assert!(pages.len() >= 3, "3 pages of content, got {}", pages.len());

        let structure = |page: &DisplayList| -> Vec<&'static str> {
            page.items
                .iter()
                .map(|i| match i {
                    DisplayListItem::PushStackingContext { .. } => "push_sc",
                    DisplayListItem::PopStackingContext => "pop_sc",
                    DisplayListItem::PushClip { .. } => "push_clip",
                    DisplayListItem::PopClip => "pop_clip",
                    DisplayListItem::Rect { .. } => "rect",
                    _ => "other",
                })
                .collect()
        };

        // Page 0: chain opens before the rect slice, closes after.
        assert_eq!(
            structure(&pages[0]),
            vec!["push_sc", "push_clip", "rect", "pop_clip", "pop_sc"],
            "page 0: {:?}",
            structure(&pages[0])
        );
        // Page 1: the SAME chain re-opens for the continued slice — this is
        // what the slicer used to drop entirely (unclipped bleed, flattened
        // z-order on continuation pages).
        assert_eq!(
            structure(&pages[1]),
            vec!["push_sc", "push_clip", "rect", "pop_clip", "pop_sc"],
            "page 1: {:?}",
            structure(&pages[1])
        );
        // The re-opened clip is INTERSECTED with page 1's band and rebased:
        // original clip 50..350 ∩ page [200, 400) → page-local 0..150.
        let clip_bounds = pages[1]
            .items
            .iter()
            .find_map(|i| match i {
                DisplayListItem::PushClip { bounds, .. } => Some(bounds.0),
                _ => None,
            })
            .expect("clip on page 1");
        assert_eq!(
            (clip_bounds.origin.y, clip_bounds.size.height),
            (0.0, 150.0),
            "clip clipped to the page band and rebased"
        );
        // Page 2: no subtree content — NO markers, just the plain rect.
        assert_eq!(
            structure(&pages[2]),
            vec!["rect"],
            "a page without the subtree's content carries none of its markers"
        );
        // The stacking context keeps its z-index on every page it touches.
        for page in &pages[..2] {
            let z = page.items.iter().find_map(|i| match i {
                DisplayListItem::PushStackingContext { z_index, .. } => Some(*z_index),
                _ => None,
            });
            assert_eq!(z, Some(3));
        }
    }

    /// One straddling table: everything shifts by exactly its thead height —
    /// the pre-E18 behavior, unchanged.
    #[test]
    fn single_straddling_table_keeps_the_uniform_shift() {
        use crate::solver3::pagination::{TableHeaderInfo, TableHeaderTracker};

        let mut tracker = TableHeaderTracker::new();
        tracker.register_table_header(TableHeaderInfo {
            table_node_index: 1,
            table_start_y: 0.0,
            table_end_y: 350.0,
            thead_items: vec![plain_rect(0.0, 0.0, 600.0, 25.0)],
            thead_height: 25.0,
            thead_offset_y: 0.0,
        });
        let full = DisplayList {
            items: vec![
                plain_rect(0.0, 200.0, 600.0, 40.0), // continued row
                plain_rect(0.0, 360.0, 600.0, 20.0), // below the table
            ],
            node_mapping: vec![None, None],
            ..DisplayList::default()
        };
        let config = SlicerConfig {
            table_headers: tracker,
            ..SlicerConfig::simple(200.0)
        };
        let pages = paginate_display_list_with_slicer_and_breaks(
            full,
            &config,
            &RendererResources::default(),
        )
        .expect("paginate");
        let page1 = &pages[1];
        let row = page1
            .items
            .iter()
            .find(|i| i.visual_bounds().is_some_and(|b| b.size.height == 40.0))
            .expect("row");
        let below = page1
            .items
            .iter()
            .find(|i| {
                i.visual_bounds()
                    .is_some_and(|b| b.size.height == 20.0 && b.size.width == 600.0)
            })
            .expect("below");
        assert_eq!(item_y(row), 25.0);
        assert_eq!(item_y(below), 160.0 + 25.0);
    }
}

#[cfg(test)]
mod dense_scroll_extent_tests {
    use alloc::sync::Arc;

    use super::*;
    use crate::text3::{
        cache::{
            BidiDirection, ClusterFlags, ContentIndex, GraphemeClusterId, LayoutFontMetrics,
            OverflowInfo, Point, PositionedItem, ShapedCluster, ShapedGlyph, ShapedItem,
            StyleProperties, UnifiedLayout,
        },
        dense::DenseText,
    };

    /// One real cluster with real metrics so the dense extent is NON-zero
    /// and the sparse-vs-dense A/B is meaningful (an empty layout passes
    /// the guard vacuously at 0x0 — that is exactly the coverage hole the
    /// d3 NC exposed: no lib/corpus test reached this path with a dense
    /// view, so the verify assert could not fire).
    fn one_cluster_layout() -> UnifiedLayout {
        let metrics = LayoutFontMetrics {
            ascent: 800.0,
            descent: -200.0,
            cap_height: None,
            browser_ascent_boost: false,
            x_height: None,
            line_gap: 0.0,
            units_per_em: 1000,
        };
        let glyph = ShapedGlyph {
            kind: text3::cache::GlyphKind::Character,
            glyph_id: 7,
            cluster_offset: 0,
            advance: 10.0,
            kerning: 0.0,
            offset: Point::default(),
            vertical_advance: 0.0,
            vertical_offset: Point::default(),
            script: text3::script::Script::Latin,
            font_hash: 42,
            font_metrics: metrics,
        };
        let cluster = ShapedCluster {
            flags: ClusterFlags::classify("a"),
            source_text: std::sync::Arc::from("a"),
            source_byte_len: 1,
            source_cluster_id: GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: 0,
            },
            source_content_index: ContentIndex {
                run_index: 0,
                item_index: 0,
            },
            source_node_id: None,
            glyphs: smallvec::smallvec![glyph],
            advance: 10.0,
            direction: BidiDirection::Ltr,
            bidi_level: crate::text3::cache::BidiLevel::paragraph(BidiDirection::Ltr),
            style: Arc::new(StyleProperties {
                font_size_px: 16.0,
                ..StyleProperties::default()
            }),
            marker_position_outside: None,
            is_first_fragment: true,
            is_last_fragment: true,
        };
        UnifiedLayout {
            items: vec![PositionedItem {
                item: ShapedItem::Cluster(cluster),
                position: Point { x: 5.0, y: 3.0 },
                line_index: 0,
            }],
            overflow: OverflowInfo::default(),
        }
    }

    /// (d5) The pagination clipper must treat a TextPayload payload
    /// EXACTLY like a bare UnifiedLayout payload — same clip decision,
    /// same output bounds. This is the only coverage the TextPayload
    /// arm has (it activates under AZ_DENSE_TEXT only, and no verify
    /// run paginates), so its NC is required to go red here.
    #[test]
    fn clip_text_layout_item_reads_through_the_text_payload() {
        use crate::solver3::layout_tree::TextPayload;
        let layout = Arc::new(one_cluster_layout());
        let dense = Arc::new(DenseText::from_unified(&layout));
        let bounds = LogicalRect::new(
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(100.0, 40.0),
        );
        let bare: Arc<dyn std::any::Any + Send + Sync> = layout.clone();
        let wrapped: Arc<dyn std::any::Any + Send + Sync> = Arc::new(TextPayload {
            dense,
            sparse: layout,
        });
        let via_bare = clip_text_layout_item(
            &bare,
            bounds,
            FontHash::from_hash(42),
            16.0,
            ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            0.0,
            1000.0,
        );
        let via_payload = clip_text_layout_item(
            &wrapped,
            bounds,
            FontHash::from_hash(42),
            16.0,
            ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            0.0,
            1000.0,
        );
        match (via_bare, via_payload) {
            (
                Some(DisplayListItem::TextLayout { bounds: a, .. }),
                Some(DisplayListItem::TextLayout { bounds: b, .. }),
            ) => {
                assert_eq!(a, b, "payload route must produce identical clip bounds");
            }
            other => panic!("both routes must clip to TextLayout items, got {other:?}"),
        }
    }

    #[test]
    fn scroll_extent_from_dense_matches_the_sparse_walk() {
        let layout = one_cluster_layout();
        let dense = DenseText::from_unified(&layout);
        assert_eq!(
            dense.clusters.len(),
            layout.items.len(),
            "pure-cluster guard"
        );

        // Sparse reference extent.
        let mut sx: f32 = 0.0;
        let mut sy: f32 = 0.0;
        for it in &layout.items {
            let b = it.item.bounds();
            sx = sx.max(it.position.x + b.width);
            sy = sy.max(it.position.y + b.height);
        }
        assert!(sx > 14.0 && sy > 10.0, "non-trivial extent ({sx}x{sy})");

        // Dense extent — the exact computation get_scroll_content_size uses.
        let dx = dense
            .clusters
            .iter()
            .map(|c| c.x + c.advance)
            .fold(0.0f32, f32::max);
        let dy = dense
            .lines
            .iter()
            .map(|l| l.top_y + l.height)
            .fold(0.0f32, f32::max);
        assert!((sx - dx).abs() < 0.01, "width: sparse {sx} vs dense {dx}");
        assert!((sy - dy).abs() < 0.01, "height: sparse {sy} vs dense {dy}");
    }
}

/// The display list's INSERTION contract: `items` has three arrays parallel to
/// it plus index ranges pointing into it, and only an append can ignore them.
#[cfg(test)]
mod insert_item_tests {
    use super::*;

    /// A MID-LIST insert must keep every array parallel to `items` aligned and
    /// slide the index ranges that point into it.
    ///
    /// The focus ring is the first item the engine inserts anywhere but the
    /// end: it has to go INSIDE the focused node's scroll frame so it travels
    /// with the page. The first version used a bare `items.insert`, which left
    /// `uniform_text_bgs` and `layout_node_mapping` reading one item to the
    /// left of where they belong from the insertion point onwards, and every
    /// `fixed_position_item_ranges` entry pointing one item short.
    #[test]
    fn inserting_an_item_keeps_the_parallel_arrays_aligned() {
        let mut dl = DisplayList::default();
        for i in 0..4 {
            dl.items.push(DisplayListItem::PopClip);
            dl.node_mapping.push(Some(NodeId::new(i)));
            dl.uniform_text_bgs.push(None);
            dl.layout_node_mapping.push(Some((i, EmitPhase::Content)));
        }
        // A fixed-position range over items 2..4, i.e. the two after the
        // insertion point.
        dl.fixed_position_item_ranges.push((2, 4));

        dl.insert_item(1, DisplayListItem::PopClip, None);

        assert_eq!(dl.items.len(), 5);
        for len in [
            dl.node_mapping.len(),
            dl.uniform_text_bgs.len(),
            dl.layout_node_mapping.len(),
        ] {
            assert_eq!(len, dl.items.len(), "a side table fell out of step");
        }
        // The item that WAS at index 1 is now at 2, and its side entries moved
        // with it.
        assert_eq!(dl.node_mapping[2], Some(NodeId::new(1)));
        assert_eq!(dl.layout_node_mapping[2], Some((1, EmitPhase::Content)));
        // The inserted item owns index 1 and belongs to no node.
        assert_eq!(dl.node_mapping[1], None);
        assert_eq!(dl.layout_node_mapping[1], None);
        // The fixed-position range still covers the same two ITEMS.
        assert_eq!(dl.fixed_position_item_ranges[0], (3, 5));
    }

    /// A side table shorter than `items` (older code appended without growing
    /// them) must not make the insert panic or misplace the new entry.
    #[test]
    fn inserting_into_a_short_side_table_pads_it_first() {
        let mut dl = DisplayList::default();
        for _ in 0..3 {
            dl.items.push(DisplayListItem::PopClip);
        }
        // node_mapping is deliberately left empty.
        dl.insert_item(3, DisplayListItem::PopClip, None);
        assert_eq!(dl.items.len(), 4);
        assert_eq!(dl.node_mapping.len(), 4, "the table was padded to fit");
        assert!(dl.node_mapping.iter().all(Option::is_none));
    }
}

#[cfg(test)]
mod tiled_mask_tests {
    use azul_core::resources::{ImageRef, RawImage, RawImageData, RawImageFormat};

    use super::*;

    fn r8(w: usize, h: usize, bytes: Vec<u8>) -> ImageRef {
        ImageRef::new_rawimage(RawImage {
            pixels: RawImageData::U8(bytes.into()),
            width: w,
            height: h,
            premultiplied_alpha: false,
            data_format: RawImageFormat::R8,
            tag: Vec::new().into(),
        })
        .expect("R8 RawImage must build")
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition::new(x, y),
            size: LogicalSize::new(w, h),
        }
    }

    fn pixels(image: &ImageRef) -> (Vec<u8>, usize, usize) {
        mask_pixels_r8(image).expect("the tiled mask must be CPU-readable")
    }

    /// The whole point: `ImageMask::repeat` used to be dropped between the DOM
    /// and the display list, so a repeating mask masked one tile and left the
    /// rest of the element unmasked.
    #[test]
    fn a_repeating_mask_covers_the_whole_element() {
        // A 1x2 tile: top row opaque, bottom row clipped.
        let mask = r8(1, 2, vec![255, 0]);
        let (image, area) =
            tile_mask(&mask, rect(0.0, 0.0, 10.0, 10.0), rect(0.0, 0.0, 10.0, 30.0))
                .expect("a 10x10 tile over a 10x30 element must tile");

        // Three rows of tiles, one column, and the rect grew to match.
        assert_eq!(area.size.height, 30.0);
        assert_eq!(area.size.width, 10.0);

        let (px, w, h) = pixels(&image);
        assert_eq!((w, h), (1, 6), "one column, three 2px-tall tiles");
        assert_eq!(px, vec![255, 0, 255, 0, 255, 0], "the tile repeats verbatim");
    }

    /// The tile sheet is built at the SOURCE mask's resolution, not the
    /// element's: a mask authored in logical px is applied in device px, and a
    /// sheet built one screen pixel per tile pixel arrives blurred on HiDPI.
    #[test]
    fn tiles_keep_the_source_resolution() {
        let mask = r8(8, 8, vec![255; 64]);
        let (image, _) = tile_mask(&mask, rect(0.0, 0.0, 4.0, 4.0), rect(0.0, 0.0, 8.0, 12.0))
            .expect("must tile");
        let (_, w, h) = pixels(&image);
        assert_eq!((w, h), (16, 24), "2x3 tiles of an 8x8 source");
    }

    #[test]
    fn a_mask_that_already_covers_the_element_is_not_tiled() {
        let mask = r8(2, 2, vec![255; 4]);
        assert!(
            tile_mask(&mask, rect(0.0, 0.0, 10.0, 10.0), rect(0.0, 0.0, 10.0, 10.0)).is_none(),
            "one tile is enough - tiling it would allocate a copy for nothing"
        );
    }

    #[test]
    fn a_degenerate_tile_does_not_divide_by_zero() {
        let mask = r8(2, 2, vec![255; 4]);
        assert!(tile_mask(&mask, rect(0.0, 0.0, 0.0, 4.0), rect(0.0, 0.0, 40.0, 40.0)).is_none());
        assert!(tile_mask(&mask, rect(0.0, 0.0, 4.0, 0.0), rect(0.0, 0.0, 40.0, 40.0)).is_none());
    }

    /// A 1px tile over a large element is millions of tiles. Refusing is the
    /// answer; allocating it silently is not.
    #[test]
    fn an_absurd_tile_count_is_refused_rather_than_allocated() {
        let mask = r8(64, 64, vec![255; 64 * 64]);
        assert!(
            tile_mask(&mask, rect(0.0, 0.0, 1.0, 1.0), rect(0.0, 0.0, 4000.0, 4000.0)).is_none(),
            "4000x4000 tiles of a 64x64 source is a 256000px-wide sheet"
        );
    }

    /// The pixels of a GL-backed mask do not live on the CPU, so there is
    /// nothing to tile and the caller falls back to drawing it once.
    #[test]
    fn a_mask_without_cpu_pixels_is_left_alone() {
        let null = ImageRef::null_image(4, 4, RawImageFormat::R8, Vec::new());
        assert!(tile_mask(&null, rect(0.0, 0.0, 2.0, 2.0), rect(0.0, 0.0, 20.0, 20.0)).is_none());
    }
}

#[cfg(all(test, feature = "cpurender"))]
mod svg_mask_memo_tests {
    use azul_core::{dom::DomId, geom::LogicalSize, resources::RendererResources};
    use rust_fontconfig::FcFontCache;

    use super::*;
    use crate::{
        callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
    };

    /// The SVG masks of the display list `lw` holds for its root DOM:
    /// (the clip masks of its shapes, the stroke masks of its strokes).
    fn masks_in(lw: &LayoutWindow) -> (Vec<ImageRef>, Vec<Option<ImageRef>>) {
        let items = items_in(lw);
        let mut clips = Vec::new();
        let mut strokes = Vec::new();
        for item in &items {
            match item {
                DisplayListItem::PushImageMaskClip {
                    mask_image: Some(mask_image),
                    ..
                } => {
                    clips.push(mask_image.clone());
                }
                DisplayListItem::StrokedPath { mask, .. } => strokes.push(mask.clone()),
                _ => {}
            }
        }
        (clips, strokes)
    }

    /// The items of the display list `lw` holds for its root DOM.
    fn items_in(lw: &LayoutWindow) -> Vec<DisplayListItem> {
        lw.get_layout_result(&DomId::ROOT_ID)
            .expect("the root DOM is laid out")
            .display_list
            .items
            .clone()
    }

    /// `document` laid out in a fresh 100 x 100 window.
    ///
    /// Through the TREE loader (`parse_xml` + `dom_from_parsed_xml`), the
    /// one that turns an SVG shape into geometry, a fill and a stroke (core
    /// `apply_xml_node_attributes`), as `layout/tests/svg_paint.rs` does.
    /// The document loader (`parse_xml_to_styled_dom`, the arena path) builds
    /// none of that: its `<path>` had no `SvgNodeData::Path`, so no mask was
    /// ever drawn and the premises of the tests below failed.
    fn laid_out(document: &str) -> LayoutWindow {
        let parsed = crate::xml::parse_xml(document).expect("the document parses");
        let styled = azul_core::styled_dom::StyledDom::create_from_dom(
            crate::xml::dom_from_parsed_xml(parsed),
        );
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(100.0, 100.0);
        lw.current_window_state = ws.clone();
        let rr = RendererResources::default();
        let sc = ExternalSystemCallbacks::rust_internal();
        let mut dbg = None;
        lw.layout_and_generate_display_list(styled, &ws, &rr, &sc, &mut dbg)
            .expect("the document lays out");
        lw
    }

    /// The display list of `document`, laid out as [`laid_out`] describes.
    pub(super) fn items_of(document: &str) -> Vec<DisplayListItem> {
        items_in(&laid_out(document))
    }

    /// A mask is a picture at one resolution. A renderer that clips to paths (a
    /// PDF writer) needs the path the mask was made from, or the fill of an SVG
    /// shape comes out as its whole box: the clip item of a filled path carries
    /// that path, the view box it is in and its fill rule.
    #[test]
    fn the_clip_of_a_filled_svg_path_carries_its_geometry() {
        let geometry_of = |document: &str| {
            items_of(document)
                .into_iter()
                .find_map(|item| match item {
                    DisplayListItem::PushImageMaskClip { geometry, .. } => Some(geometry),
                    _ => None,
                })
                .expect("the filled path paints through a clip")
                .expect("the clip carries the path it was made from")
        };
        let doc = |fill_rule: &str| {
            format!(
                "<html><head><style>body {{ margin: 0; }}</style></head><body>\
                 <svg viewBox=\"0 0 10 10\" width=\"40\" height=\"40\">\
                 <path d=\"M0 0 L10 0 L10 10 Z\" fill=\"red\"{fill_rule}/></svg></body></html>"
            )
        };

        let geometry = geometry_of(&doc(""));
        assert_eq!(geometry.view_box, Some((0.0, 0.0, 10.0, 10.0)));
        assert!(!geometry.even_odd, "non-zero unless the shape says otherwise");
        let rings = geometry.path.rings.as_ref();
        assert_eq!(rings.len(), 1, "one closed triangle");
        assert!(
            rings[0].items.as_ref().len() >= 2,
            "the triangle's sides, in user units: {:?}",
            rings[0]
        );

        assert!(geometry_of(&doc(" fill-rule=\"evenodd\"")).even_odd);
    }

    /// Every display-list build rasterised every SVG clip mask and stroke
    /// mask again (CHART7): a chart's 2x-oversampled masks, per frame, for
    /// geometry that had not changed. An unchanged shape in an unchanged box
    /// gets the SAME mask image back from the next build of its window's list
    /// (the memo is its layout cache's, not the thread's: another window of
    /// the same document draws its own).
    #[test]
    fn a_rebuilt_display_list_reuses_its_unchanged_svg_masks() {
        let doc = "<html><head><style>body { margin: 0; }</style></head><body>\
                   <svg viewBox=\"0 0 10 10\" width=\"40\" height=\"40\">\
                   <path d=\"M0 0 L10 0 L10 10 Z\" fill=\"red\" stroke=\"blue\" \
                   stroke-width=\"1\"/></svg></body></html>";
        let mut lw = laid_out(doc);
        let (clips_a, strokes_a) = masks_in(&lw);
        // The list built again from the layout it has (the caret's blink, a write
        // that paints), as the window does it.
        lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
        let (clips_b, strokes_b) = masks_in(&lw);
        // Another window of the same document draws masks of its own.
        let (clips_other, _) = masks_in(&laid_out(doc));
        assert!(
            !clips_a.is_empty(),
            "the filled path paints through its clip mask"
        );
        assert!(
            strokes_a.iter().any(Option::is_some),
            "the stroke carries its mask"
        );
        assert_eq!(
            clips_a, clips_b,
            "the second build reuses the first build's clip mask images"
        );
        assert_eq!(strokes_a, strokes_b, "and its stroke mask images");
        assert_ne!(
            clips_a, clips_other,
            "another window shares no mask with this one: they are drawn by its own builds"
        );
    }
}

/// Who paints an inline-level box, and what a line without text leaves in the
/// display list.
#[cfg(all(test, feature = "cpurender"))]
mod inline_box_ownership_tests {
    use azul_css::props::basic::ColorU;

    use super::{svg_mask_memo_tests::items_of, DisplayListItem};

    fn page(body: &str) -> String {
        format!(
            "<html><head><style>body {{ margin: 0; }}</style></head><body>{body}</body></html>"
        )
    }

    const GREEN: ColorU = ColorU {
        r: 0,
        g: 255,
        b: 0,
        a: 255,
    };

    fn paints_green(items: &[DisplayListItem]) -> bool {
        items
            .iter()
            .any(|item| matches!(item, DisplayListItem::Rect { color, .. } if *color == GREEN))
    }

    /// `<span style="position: absolute">` is taken out of flow and blockified,
    /// so it is on no line of its parent. Its specified `display` is still
    /// `inline`, and the background of every such span was left to a parent
    /// line that never held it: painted by nobody.
    #[test]
    fn an_absolutely_positioned_span_paints_its_own_background() {
        let items = items_of(&page(
            "<div style=\"position: relative; height: 50px;\">\
             <span style=\"position: absolute; left: 5px; top: 5px; width: 10px; \
             height: 10px; background: #00ff00;\"></span></div>",
        ));
        assert!(paints_green(&items), "the span's background: {items:#?}");
    }

    /// The control: the same box as a `div` always painted.
    #[test]
    fn an_absolutely_positioned_div_paints_its_own_background() {
        let items = items_of(&page(
            "<div style=\"position: relative; height: 50px;\">\
             <div style=\"position: absolute; left: 5px; top: 5px; width: 10px; \
             height: 10px; background: #00ff00;\"></div></div>",
        ));
        assert!(paints_green(&items));
    }

    /// A line that holds only a box has no text and no font, and the display
    /// list has no `TextLayout` for it.
    ///
    /// This pins the outcome, not the path to it: before, the item was built
    /// with `FontHash::invalid()` and `push_item` dropped it again, reporting a
    /// font that never resolved. The list was the same; only the false report
    /// is gone, which a test of the list cannot see.
    #[test]
    fn a_line_of_boxes_only_builds_no_text_layout() {
        let items = items_of(&page(
            "<div><span style=\"display: inline-block; width: 10px; height: 10px; \
             background: #00ff00;\"></span></div>",
        ));
        assert!(paints_green(&items), "the inline-block is still painted");
        assert!(
            !items
                .iter()
                .any(|item| matches!(item, DisplayListItem::TextLayout { .. })),
            "no text, so no text layout"
        );
    }
}

/// An `inline-table` is painted from its parent's line (`paint_inline_shape`,
/// like every atomic inline) - all of its table layers too.
#[cfg(test)]
mod inline_table_paint_tests {
    use azul_core::{
        dom::{Dom, DomId, IdOrClass},
        geom::LogicalSize,
        resources::RendererResources,
        styled_dom::StyledDom,
    };
    use azul_css::props::basic::ColorU;
    use rust_fontconfig::FcFontCache;

    use super::DisplayListItem;
    use crate::{
        callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
    };

    /// The colours of every `Rect` item the page `css` paints:
    /// `body(0) > div.t(1) > div.r(2) > div.c(3)`.
    fn rect_colours(css: &str) -> Vec<ColorU> {
        let div = |c: &'static str| {
            Dom::create_div().with_ids_and_classes(vec![IdOrClass::Class(c.into())].into())
        };
        let mut dom = Dom::create_body()
            .with_child(div("t").with_child(div("r").with_child(div("c"))));
        let (css, _) = azul_css::parser2::new_from_str(css);
        let styled = StyledDom::create(&mut dom, css);
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
        lw.layout_results[&DomId::ROOT_ID]
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayListItem::Rect { color, .. } => Some(*color),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_inline_table_paints_its_cells_and_its_collapsed_borders() {
        // WPT css/CSS2/tables/border-collapse-empty-row (test AND reference):
        // the `td { border: 10px solid black }` of its `display: inline-table`
        // tables were never drawn. An inline table is an atomic inline: its
        // parent's line paints it (`paint_inline_shape`), which painted the
        // table's own box only - the table layers above it (cell
        // backgrounds, the resolved collapsed borders: `paint_table_items`)
        // are painted by a block table's own box painting alone. Its cells
        // paint neither themselves (layer 6 belongs to the table).
        let colours = rect_colours(
            "body { margin: 0; } .t { display: inline-table; border-collapse: collapse; } .r { \
             display: table-row; } .c { display: table-cell; width: 20px; height: 20px; \
             background: rgb(255, 0, 0); border: 4px solid rgb(0, 0, 255); }",
        );
        let red = ColorU { r: 255, g: 0, b: 0, a: 255 };
        let blue = ColorU { r: 0, g: 0, b: 255, a: 255 };
        assert!(
            colours.contains(&red),
            "the cell's background is painted: {colours:?}"
        );
        assert!(
            colours.contains(&blue),
            "the cell's collapsed border is painted (solid: one rect per edge): {colours:?}"
        );
    }
}

/// What clips a run of text: its IFC's box, widened on a visible axis.
#[cfg(test)]
mod text_clip_tests {
    use azul_core::{
        dom::{Dom, DomId, IdOrClass, NodeId},
        geom::LogicalSize,
        resources::RendererResources,
        styled_dom::StyledDom,
    };
    use rust_fontconfig::FcFontCache;

    use super::DisplayListItem;
    use crate::{
        callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
    };

    #[test]
    fn text_in_an_anonymous_block_gets_the_same_ink_allowance_as_text_in_a_div() {
        // WPT css/css-text-decor/text-decoration-propagation-04: "dolor"
        // beside a block child is wrapped in an anonymous block, which has no
        // DOM node - and the visible-axis clip logic ran only for boxes with
        // one, so its run kept the bare content box as its clip and the
        // anti-aliased left edge of the "d" was cut (4 pixels against the
        // same line in a div).
        let xml = "<html><head><style>body { margin: 8px; font-size: 16px; }</style></head>\
                   <body><div>dolor<div>sit</div></div></body></html>";
        let styled = crate::xml::parse_xml_to_styled_dom(xml).expect("the page parses");
        let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
        let clips: Vec<f32> = lw.layout_results[&DomId::ROOT_ID]
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayListItem::Text { clip_rect, .. } => Some(clip_rect.0.origin.x),
                _ => None,
            })
            .collect();
        assert_eq!(clips.len(), 2, "two runs: {clips:?}");
        assert!(
            clips.iter().all(|x| *x < 8.0),
            "every run's clip reaches past the content box's left edge (x 8): {clips:?}"
        );
    }

    #[test]
    fn text_on_a_visible_axis_is_not_cut_at_the_edge_of_its_shrink_wrapped_box() {
        // WPT css/css-tables/anonymous-table-ws-001 and html/rendering/non-
        // replaced-elements/tables/table-width-s: the anti-aliased right
        // edge of a table cell's last glyph ("b") was missing - 2 and 4
        // pixels against the same text in a block. A box shrink-wrapped to
        // its text ends at the last ADVANCE, the glyph's ink reaches a
        // little past it, and every text run carries its IFC's content box
        // as its clip: on an `overflow: visible` axis the ink was cut there
        // (the renderer clips to whole pixels inside the clip). Chrome
        // clips nothing on a visible axis. The run's clip reaches at least
        // half an em (8px) past the inline-block's content box.
        // `body(0) > div.ib(1) > span(2) > "a b"(3)`.
        let mut dom = Dom::create_body().with_child(
            Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("ib".into())].into())
                .with_child(Dom::create_span_with_text("a b")),
        );
        let (css, _) = azul_css::parser2::new_from_str(
            "body { margin: 0; font-size: 16px; } .ib { display: inline-block; }",
        );
        let styled = StyledDom::create(&mut dom, css);
        let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
        let result = &lw.layout_results[&DomId::ROOT_ID];
        let ib = *result
            .layout_tree
            .dom_to_layout
            .get(&NodeId::new(1))
            .and_then(|v| v.first())
            .expect("the inline-block is laid out");
        let width = result
            .layout_tree
            .get(ib)
            .and_then(|n| n.used_size)
            .expect("the inline-block has a size")
            .width;
        let clips: Vec<f32> = result
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayListItem::Text {
                    glyphs, clip_rect, ..
                } if !glyphs.is_empty() => {
                    let c = clip_rect.inner();
                    Some(c.origin.x + c.size.width)
                }
                _ => None,
            })
            .collect();
        assert!(!clips.is_empty(), "harness: the text is painted");
        for right in clips {
            assert!(
                right >= width + 8.0,
                "the run's clip ends {right}, the {width}px box's text must not be cut at its \
                 edge"
            );
        }
    }
}

#[cfg(test)]
mod a_list_marker_paints_no_box_of_its_items_tests {
    use azul_core::{dom::DomId, geom::LogicalSize, resources::RendererResources};
    use rust_fontconfig::FcFontCache;

    use super::DisplayListItem;
    use crate::{
        callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
    };

    /// WPT css/CSS2/lists/list-style-position-023: an INSIDE marker of an
    /// item whose content starts with a block has no line of the item's own
    /// to ride - it is a line of its own (an anonymous box carrying the
    /// ITEM's DOM node). That box painted the item's background and border
    /// as if it were the item: a second silver frame around the "1." line.
    #[test]
    fn an_inside_marker_on_a_line_of_its_own_is_not_framed_by_the_items_border() {
        let xml = "<html><head><style>\
                   ol, li { margin: 0; padding: 0; } \
                   li { border: solid silver 4px; padding: 8px 8px 8px 48px; \
                        list-style-position: inside; }\
                   </style></head><body><ol><li><div>Text</div></li></ol></body></html>";
        let styled = crate::xml::parse_xml_to_styled_dom(xml).expect("the page parses");
        let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(800.0, 600.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
        let borders: Vec<_> = lw.layout_results[&DomId::ROOT_ID]
            .display_list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayListItem::Border { bounds, .. } => Some(*bounds),
                _ => None,
            })
            .collect();
        assert_eq!(borders.len(), 1, "the item's border, once: {borders:?}");
    }
}

#[cfg(test)]
mod per_layer_list_tests {
    use super::layer_value;

    /// A list as long as the layers pairs up index by index (paint order on
    /// both sides); a shorter one repeats from the TOP layer down, as CSS
    /// lists it: `a, b` over three layers (top to bottom) is `a, b, a`.
    #[test]
    fn a_per_layer_list_is_aligned_with_the_top_layer() {
        // Paint order: the bottom layer's value first.
        assert_eq!(layer_value(&['z', 'y', 'x'], 3, 0), Some('z'));
        assert_eq!(layer_value(&['z', 'y', 'x'], 3, 2), Some('x'));
        // CSS `a, b` is stored `b, a`: top layer a, then b, then a again.
        let short = ['b', 'a'];
        assert_eq!(layer_value(&short, 3, 2), Some('a'), "the top layer");
        assert_eq!(layer_value(&short, 3, 1), Some('b'));
        assert_eq!(layer_value(&short, 3, 0), Some('a'), "the list repeats");
        // One value is every layer's.
        for layer in 0..4 {
            assert_eq!(layer_value(&['p'], 4, layer), Some('p'));
        }
        // CSS `a, b, c` over two layers drops `c`, the bottom-most value.
        let long = ['c', 'b', 'a'];
        assert_eq!(layer_value(&long, 2, 1), Some('a'));
        assert_eq!(layer_value(&long, 2, 0), Some('b'));
        // No list, or no such layer: the property's initial value.
        assert_eq!(layer_value::<char>(&[], 2, 0), None);
        assert_eq!(layer_value(&['p'], 2, 2), None);
    }
}

#[cfg(test)]
mod audit_a1_text_ink_tests {
    use super::*;

    fn pen(index: u32, x: f32, y: f32) -> GlyphInstance {
        GlyphInstance {
            index,
            point: LogicalPosition { x, y },
            size: LogicalSize { width: 0.0, height: 0.0 },
        }
    }

    fn run(glyphs: Vec<GlyphInstance>, clip: LogicalRect) -> DisplayListItem {
        DisplayListItem::Text {
            glyphs,
            font_hash: FontHash::from_hash(1),
            font_size_px: 20.0,
            color: ColorU { r: 0, g: 0, b: 0, a: 255 },
            clip_rect: clip.into(),
            line_box: clip.into(),
            source_node_index: None,
        }
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition { x, y },
            size: LogicalSize { width: w, height: h },
        }
    }

    /// A 1000-unit face: glyph 1 is a letter (box 50 .. 550, -200 .. 700), glyph 2 a wide
    /// swash that reaches 2.4 em right of its pen (box 0 .. 2400, 0 .. 700), glyph 3 a
    /// space (no outline), glyph 4 a mark 1.9 em above the baseline; glyph 9 is not known.
    fn boxes(id: u16) -> Option<[i16; 4]> {
        match id {
            1 => Some([50, -200, 550, 700]),
            2 => Some([0, 0, 2400, 700]),
            3 => Some([0; 4]),
            4 => Some([100, 1500, 400, 1900]),
            _ => None,
        }
    }

    /// A3-core-26: the ink of a run is the union of its glyphs' boxes at their pens, grown
    /// by a pixel and a tenth of the em, relative to the first pen. Hand-computed at 20 px
    /// (scale 0.02, pad 3) for the pens (100, 50) and (112, 50):
    /// - letter, letter: x 101 .. 123, y 36 .. 54 -> 98 .. 126, 33 .. 57: min (-2, -17),
    ///   max (26, 7);
    /// - letter, swash: the swash reaches x = 112 + 48 = 160 -> max.x = 160 + 3 - 100 = 63
    ///   (the estimate of `visual_bounds` ends an em right of the last pen: 132);
    /// - letter, mark: the mark's top is 50 - 38 = 12 -> min.y = 12 - 3 - 50 = -41 (the
    ///   estimate begins 1.5 em above the pens: 20);
    /// - a run of spaces: the pad around the first pen; a glyph the face does not know, an
    ///   empty run, a face without an em: no ink is claimed.
    /// Mutation: `+ by1 x scale` (y up taken for y down) puts the letter's ink below the
    /// baseline: min.y -1 instead of -17.
    #[test]
    fn the_ink_of_a_run_is_its_glyphs_boxes_at_their_pens() {
        let two = |second: u32| vec![pen(1, 100.0, 50.0), pen(second, 112.0, 50.0)];
        let ink = |glyphs: &[GlyphInstance]| text_ink_of_run(glyphs, 20.0, 1000.0, boxes);
        assert_eq!(ink(&two(1)), Some(TextInk { min: (-2.0, -17.0), max: (26.0, 7.0), glyphs: 2 }));
        assert_eq!(ink(&two(2)), Some(TextInk { min: (-2.0, -17.0), max: (63.0, 7.0), glyphs: 2 }));
        assert_eq!(ink(&two(4)), Some(TextInk { min: (-2.0, -41.0), max: (23.0, 7.0), glyphs: 2 }));
        assert_eq!(
            ink(&[pen(3, 10.0, 10.0), pen(3, 16.0, 10.0)]),
            Some(TextInk { min: (-3.0, -3.0), max: (3.0, 3.0), glyphs: 2 })
        );
        assert_eq!(ink(&two(9)), None, "a glyph the face cannot say for");
        assert_eq!(ink(&[]), None);
        assert_eq!(text_ink_of_run(&two(1), 20.0, 0.0, boxes), None);
        assert_eq!(text_ink_of_run(&[pen(70_000, 0.0, 0.0)], 20.0, 1000.0, boxes), None, "no such glyph id");
    }

    /// A3-core-26: what a list answers for a text run. With the ink of a run that ends in
    /// the wide swash, `visual_bounds_of` holds the swash (x up to 163) where the item's own
    /// estimate ends at 132; cut to the run's clip like the estimate; the same for the run
    /// moved as a whole (the entry is relative to the first pen); and an entry that is not
    /// the run's - another number of glyphs, as after an insert that left the table out of
    /// step - is not used: the estimate is the answer. A table shorter than the list, and
    /// any item that is no run, answer `visual_bounds`.
    /// Mutations: an absolute rect in the table leaves the moved run's ink where it was;
    /// without the glyph count the three-glyph run is given the two-glyph run's ink.
    #[test]
    fn a_list_answers_with_the_ink_it_knows_and_with_the_estimate_otherwise() {
        let wide = rect(0.0, 0.0, 400.0, 100.0);
        let glyphs = vec![pen(1, 100.0, 50.0), pen(2, 112.0, 50.0)];
        let ink = text_ink_of_run(&glyphs, 20.0, 1000.0, boxes);
        let fill = DisplayListItem::Rect {
            bounds: rect(5.0, 5.0, 10.0, 10.0).into(),
            color: ColorU { r: 1, g: 2, b: 3, a: 255 },
            border_radius: BorderRadius::default(),
        };
        let mut list = DisplayList {
            items: vec![fill.clone(), run(glyphs.clone(), wide)],
            text_ink: vec![None, ink],
            ..Default::default()
        };
        let estimate = list.items[1].visual_bounds().expect("a run has bounds");
        assert_eq!(estimate.origin.x + estimate.size.width, 132.0, "premise: an em right of the last pen");
        assert_eq!(list.visual_bounds_of(1), Some(rect(98.0, 33.0, 65.0, 24.0)), "the swash is held");
        assert_eq!(list.visual_bounds_of(0), list.items[0].visual_bounds(), "no run: its own bounds");
        assert_eq!(list.visual_bounds_of(7), None);
        // Cut to the run's clip.
        list.items[1] = run(glyphs.clone(), rect(0.0, 0.0, 150.0, 100.0));
        assert_eq!(list.visual_bounds_of(1), Some(rect(98.0, 33.0, 52.0, 24.0)));
        // Moved as a whole by (30, -10): the ink moves with it.
        let moved: Vec<GlyphInstance> = glyphs.iter().map(|g| pen(g.index, g.point.x + 30.0, g.point.y - 10.0)).collect();
        list.items[1] = run(moved, wide);
        assert_eq!(list.visual_bounds_of(1), Some(rect(128.0, 23.0, 65.0, 24.0)));
        // Another run under the entry: the estimate.
        let three = run(vec![pen(1, 100.0, 50.0), pen(1, 112.0, 50.0), pen(1, 124.0, 50.0)], wide);
        list.items[1] = three.clone();
        assert_eq!(list.text_ink_at(1), None);
        assert_eq!(list.visual_bounds_of(1), three.visual_bounds());
        // A table shorter than the list.
        list.text_ink.clear();
        assert_eq!(list.visual_bounds_of(1), three.visual_bounds());
    }

    /// A3-core-26: the table stays in step where items are inserted and split. An item
    /// inserted before a run moves the run's entry with it; a run split in two pieces (the
    /// selection's split) gives each piece the run's ink, taken from the piece's own first
    /// pen, so both pieces answer with the box of the whole run.
    /// Mutation: `insert_item` without the table's insert leaves the entry at the old index
    /// (the run then answers with its estimate, the fill before it with nothing of its own).
    #[test]
    fn the_ink_table_follows_an_insert_and_a_split() {
        let wide = rect(0.0, 0.0, 400.0, 100.0);
        let glyphs = vec![pen(1, 100.0, 50.0), pen(2, 112.0, 50.0)];
        let ink = text_ink_of_run(&glyphs, 20.0, 1000.0, boxes);
        let fill = DisplayListItem::Rect {
            bounds: rect(5.0, 5.0, 10.0, 10.0).into(),
            color: ColorU { r: 1, g: 2, b: 3, a: 255 },
            border_radius: BorderRadius::default(),
        };
        let mut list = DisplayList {
            items: vec![run(glyphs.clone(), wide)],
            text_ink: vec![ink],
            ..Default::default()
        };
        let whole = rect(98.0, 33.0, 65.0, 24.0);
        assert_eq!(list.visual_bounds_of(0), Some(whole));
        list.insert_item(0, fill, None);
        assert_eq!(list.text_ink, vec![None, ink]);
        assert_eq!(list.visual_bounds_of(1), Some(whole));
        list.splice_item(
            1,
            vec![
                (run(vec![pen(1, 100.0, 50.0)], wide), None),
                (run(vec![pen(2, 112.0, 50.0)], wide), None),
            ],
        );
        assert_eq!(list.items.len(), 3);
        assert_eq!(list.visual_bounds_of(1), Some(whole), "the first piece");
        assert_eq!(list.visual_bounds_of(2), Some(whole), "the second piece, from its own pen");
        assert_eq!(list.text_ink[2].map(|ink| ink.glyphs), Some(1));
    }
}

#[cfg(test)]
mod audit_a1_hull_tests {
    use super::*;

    fn turn(degrees: f32) -> [[f32; 4]; 4] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [
            [cos, sin, 0.0, 0.0],
            [-sin, cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }

    /// The rule of `hull_through`, by hand (the example of its doc): the corner (16, 16)
    /// about the origin, a reach of 2, through `rotate(45 deg)` goes to (0, 22.63) with the
    /// radius 2 x 1.4142 = 2.83; through a second one to (-16, 16) with (2.83 + 2.83) =
    /// 5.66; its box is -21.66 .. -10.34, 10.34 .. 21.66. Through `scale(3)` about (10, 0)
    /// the point (12, 5) goes to (16, 15) and a radius of 1 becomes (1 + 2.83) x 3 = 11.49.
    /// A move leaves the radius alone and says "not composited"; a matrix with a
    /// perspective part is refused and the points stay.
    /// Mutations: the radius not stretched by the matrix (`scale(3)`: 3.83); the reach
    /// added at a frame that only moves (the last block: 2.83 instead of 0).
    #[test]
    fn a_hull_point_goes_through_a_frame_with_what_is_painted_around_it() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        let origin = LogicalPosition { x: 0.0, y: 0.0 };
        let mut points: Vec<HullPoint> = vec![(16.0, 16.0, 0.0)];
        assert_eq!(hull_through(&mut points, origin, &turn(45.0), 2.0), Some(true));
        assert!(near(points[0].0, 0.0) && near(points[0].1, 22.627) && near(points[0].2, 2.828), "{points:?}");
        assert_eq!(hull_through(&mut points, origin, &turn(45.0), 2.0), Some(true));
        assert!(near(points[0].0, -16.0) && near(points[0].1, 16.0) && near(points[0].2, 5.657), "{points:?}");
        let around = hull_box(&points).expect("one point has a box");
        assert!(near(around.origin.x, -21.657) && near(around.origin.y, 10.343), "{around:?}");
        assert!(near(around.size.width, 11.314) && near(around.size.height, 11.314), "{around:?}");

        let scale = [
            [3.0, 0.0, 0.0, 0.0],
            [0.0, 3.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut points: Vec<HullPoint> = vec![(12.0, 5.0, 1.0)];
        assert_eq!(hull_through(&mut points, LogicalPosition { x: 10.0, y: 0.0 }, &scale, 2.0), Some(true));
        assert!(near(points[0].0, 16.0) && near(points[0].1, 15.0) && near(points[0].2, 11.485), "{points:?}");

        let mut moved = turn(0.0);
        moved[3][0] = 7.0;
        moved[3][1] = -3.0;
        let mut points: Vec<HullPoint> = vec![(12.0, 5.0, 0.0)];
        assert_eq!(hull_through(&mut points, origin, &moved, 2.0), Some(false), "a move is not composited");
        assert_eq!(points, vec![(19.0, 2.0, 0.0)]);

        let mut tilted = turn(0.0);
        tilted[0][3] = 0.001;
        assert_eq!(hull_through(&mut points, origin, &tilted, 2.0), None);
        assert_eq!(points, vec![(19.0, 2.0, 0.0)], "refused: the points stay");
        assert_eq!(hull_box(&[]), None);
        assert_eq!(hull_of_rect(LogicalRect {
            origin: LogicalPosition { x: 1.0, y: 2.0 },
            size: LogicalSize { width: 3.0, height: 4.0 },
        }), [(1.0, 2.0, 0.0), (4.0, 2.0, 0.0), (1.0, 6.0, 0.0), (4.0, 6.0, 0.0)]);
    }

    fn frame(key: usize, x: f32, y: f32, w: f32, h: f32) -> DisplayListItem {
        DisplayListItem::PushReferenceFrame {
            transform_key: TransformKey { id: key },
            initial_transform: ComputedTransform3D::IDENTITY,
            bounds: LogicalRect {
                origin: LogicalPosition { x, y },
                size: LogicalSize { width: w, height: h },
            }
            .into(),
        }
    }

    /// The hull of a frame is the corners of its own box and those of the frames inside it
    /// through their matrices, and its box is never larger than `extent_with`'s: equal while
    /// the frames inside only move (a card moved by (-100, 0) in a column: (-100, 0) 300 x
    /// 400, the example of `extent_with`), and smaller for a turn in a turn - a 32 px box
    /// turned by 45 degrees about its centre in a frame turned by 45 degrees stands turned
    /// by 90 degrees: its hull's box is the 32 px box again (16 from the centre) where the
    /// box around the box around it is 16 x 1.4142 x 1.4142 = 32 from the centre.
    /// Mutation: `hull_into` taking the box of a child's points before the child's matrix
    /// gives 32 for the turn in a turn.
    #[test]
    fn the_hull_of_a_frame_takes_no_box_between_the_frames_inside_it() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        let fill = |x: f32, y: f32, w: f32, h: f32| DisplayListItem::Rect {
            bounds: LogicalRect {
                origin: LogicalPosition { x, y },
                size: LogicalSize { width: w, height: h },
            }
            .into(),
            color: ColorU { r: 9, g: 9, b: 9, a: 255 },
            border_radius: BorderRadius::default(),
        };
        // A column and its card.
        let column = DisplayList {
            items: vec![
                frame(1, 0.0, 0.0, 200.0, 400.0),
                frame(2, 0.0, 0.0, 200.0, 80.0),
                fill(0.0, 0.0, 200.0, 80.0),
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopReferenceFrame,
            ],
            ..Default::default()
        };
        let mut moved = turn(0.0);
        moved[3][0] = -100.0;
        let live: std::collections::HashMap<usize, ComputedTransform3D> =
            [(2, ComputedTransform3D { m: moved })].into_iter().collect();
        let index = column.frame_index();
        let hull = index.hull_with(&column.items, 0, &live, 2.0).expect("affine");
        assert_eq!(hull.len(), 8);
        assert!(hull.iter().all(|p| p.2 == 0.0), "a move paints nothing past its content: {hull:?}");
        assert_eq!(hull_box(&hull), index.extent_with(&column.items, 0, &live));
        assert_eq!(hull_box(&hull).map(|b| (b.origin.x, b.size.width)), Some((-100.0, 300.0)));

        // A turn in a turn in a frame: about the centre (16, 16) of the 32 px box at (0, 0).
        let about_centre = |degrees: f32| {
            let mut m = turn(degrees);
            let (sin, cos) = degrees.to_radians().sin_cos();
            m[3][0] = 16.0 - 16.0 * cos + 16.0 * sin;
            m[3][1] = 16.0 - 16.0 * sin - 16.0 * cos;
            ComputedTransform3D { m }
        };
        let nest = DisplayList {
            items: vec![
                frame(1, 0.0, 0.0, 32.0, 32.0),
                frame(2, 0.0, 0.0, 32.0, 32.0),
                frame(3, 0.0, 0.0, 32.0, 32.0),
                fill(0.0, 0.0, 32.0, 32.0),
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopReferenceFrame,
            ],
            ..Default::default()
        };
        let live: std::collections::HashMap<usize, ComputedTransform3D> =
            [(2, about_centre(45.0)), (3, about_centre(45.0))].into_iter().collect();
        let index = nest.frame_index();
        let reach_of = |b: LogicalRect| (16.0 - b.origin.x).max(b.origin.x + b.size.width - 16.0);
        let boxed = index.extent_with(&nest.items, 0, &live).expect("affine");
        assert!(near(reach_of(boxed), 32.0), "premise: a box around a box around the box: {boxed:?}");
        let hull = index.hull_with(&nest.items, 0, &live, 0.0).expect("affine");
        assert_eq!(hull.len(), 12, "the frame's corners, the first turn's, the second's");
        let tight = hull_box(&hull).expect("points");
        assert!(near(reach_of(tight), 16.0 * core::f32::consts::SQRT_2), "the first turn's box stands at 45 degrees: {tight:?}");
        // The innermost box alone (the last four points) stands turned by 90 degrees.
        let innermost = hull_box(&hull[8..]).expect("points");
        assert!(near(reach_of(innermost), 16.0), "{innermost:?}");
        // With a reach, the points carry what the two composites paint around them.
        let hull = index.hull_with(&nest.items, 0, &live, 2.0).expect("affine");
        assert!(near(hull[4].2, 2.828) && near(hull[8].2, 5.657), "{hull:?}");
        assert!(hull[..4].iter().all(|p| p.2 == 0.0));
    }
}

#[cfg(all(test, feature = "text_layout"))]
#[path = "display_list_test.rs"]
mod display_list_test;

#[cfg(all(test, feature = "text_layout"))]
#[path = "ellipsis_cut_test.rs"]
mod ellipsis_cut_test;

#[cfg(test)]
#[path = "patch_move_test.rs"]
mod patch_move_test;
